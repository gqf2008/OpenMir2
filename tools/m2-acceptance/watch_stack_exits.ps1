#requires -Version 5
<#
.SYNOPSIS
  watch_stack_exits.ps1 — 监视 mir2-server 各角色进程的退出，把「角色 / pid / 启动时刻 / 终止时刻 /
  ExitCode / 是否像被 TerminateProcess 语义杀掉的判定」追加到 exit-codes.jsonl（一行一条 JSONL）。

.DESCRIPTION
  动机（2026-12-05 20:23:21.372 现网 db-srv 静默消失）：启动器不记 ExitCode，进程是别人的子进程、
  父启动器早已退出，Windows 对普通退出也不写事件 ⇒ 事后无法分辨「正常退出 / 错误退出 / 被外部终止」。
  本 watcher 只补这一格证据；它不改产品代码、不需要管理员、只以
  PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE 打开目标进程（拿不到写权限，杀不了谁）。

  用法（通常由 start_mir2_server.ps1 在起栈成功后自动拉起；也可手工跑）：
      pwsh -NoProfile -File watch_stack_exits.ps1 -PidFile E:\MirServer\logs\mir2-server\mir2-server.pid.json

  判定口径（写进 JSONL 的 terminate_semantics / reason）：
      exit 0                              -> normal              （不判为外部终止）
      0xFFFFFFFF                          -> terminated          （TerminateProcess(-1) 经典码；自测 Stop-Process -Force 命中）
      0xC000013A (STATUS_CONTROL_C_EXIT)  -> ctrl_c_or_console_close（控制台 Ctrl+C / 控制台关闭类）
      其它 0xC0000xxx NTSTATUS             -> ntstatus_crash      （0xC000013A/0xFFFFFFFF 除外；同时查 E:\Dumps\CrashDumps\*.<pid>.dmp）
      1 且 <role>.err.log 有增长            -> product_error_path  （产品 Err 路径：run_with_args 必写 "Error: …"）
      1 且 stderr 无增长                    -> likely_terminated   （TerminateProcess(1) 类；见 reason）
      0xFFFFFFFF / 其它非零                 -> terminated          （非 0/1 的终止码，TerminateProcess 类）
  拿不到进程（watcher 启动前就没了）      -> already_gone

  已知边界（写清楚，免得被误用）：
      · 只覆盖 watcher 启动之后的退出；watcher 自身被杀则无记录（应与 launcher 一起部署、常驻）。
      · TerminateProcess 的退出码由杀进程者决定（Stop-Process -Force / taskkill /F / 任务管理器各不相同），
        所以本文件只给「可疑」等级，**不能回答「谁杀的」**——「谁」要 Sysmon EventID 10。
      · pid 复用不会污染本文件：句柄一旦打开就钉在原进程对象上，直到该对象退出。
      · 不对日志文件加写权限；读 stderr 用 FileShare.ReadWrite（写方还活着）。

.PARAMETER PidFile   launcher 写的 mir2-server.pid.json（必需）
.PARAMETER ExitLog   输出 JSONL；缺省 <PidFile 目录>\exit-codes.jsonl
.PARAMETER LogDir    角色 out/err 日志目录；缺省 <PidFile 目录>（用于算 stderr 增量）
.PARAMETER DumpDir   崩溃转储目录；缺省 E:\Dumps\CrashDumps（只查不写）
.PARAMETER MaxHours  最长守候（小时，缺省 24）；到期给未退出的角色写 watch_timeout 一条后退出
#>
[CmdletBinding()]
param(
  [Parameter(Mandatory = $true)][string]$PidFile,
  [string]$ExitLog = '',
  [string]$LogDir = '',
  [string]$DumpDir = 'E:\Dumps\CrashDumps',
  [double]$MaxHours = 24
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $PidFile)) {
  Write-Output ("RED: pid 文件不存在：{0}" -f $PidFile)
  exit 2
}
$pidDir = Split-Path -Parent (Resolve-Path -LiteralPath $PidFile).Path
if ([string]::IsNullOrWhiteSpace($ExitLog)) { $ExitLog = Join-Path $pidDir 'exit-codes.jsonl' }
if ([string]::IsNullOrWhiteSpace($LogDir))  { $LogDir  = $pidDir }

$script:utf8 = [System.Text.UTF8Encoding]::new($false)

function Write-JsonLine {
  param([string]$Path, [hashtable]$Obj)
  $line = (ConvertTo-Json -InputObject $Obj -Compress -Depth 6) + "`n"
  $bytes = $script:utf8.GetBytes($line)
  $fs = [System.IO.FileStream]::new($Path, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, [System.IO.FileShare]::ReadWrite)
  try { $fs.Write($bytes, 0, $bytes.Length); $fs.Flush() } finally { $fs.Dispose() }
}

function Get-FileLength {
  param([string]$Path)
  if (-not (Test-Path -LiteralPath $Path)) { return [long]-1 }
  try {
    $share = ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete)
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, $share)
    try { return [long]$fs.Length } finally { $fs.Dispose() }
  } catch { return [long]-1 }
}

# 只读句柄面：QUERY_LIMITED_INFORMATION | SYNCHRONIZE。C# 源用单引号多行字符串承载（不用 PowerShell here-string）。
$cs = 'using System;
using System.Runtime.InteropServices;
public static class Mir2ExitWatchWin32 {
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern IntPtr OpenProcess(uint dwDesiredAccess, bool bInheritHandle, uint dwProcessId);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool GetExitCodeProcess(IntPtr hProcess, out uint lpExitCode);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool GetProcessTimes(IntPtr hProcess, out long lpCreationTime, out long lpExitTime, out long lpKernelTime, out long lpUserTime);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern uint WaitForSingleObject(IntPtr hHandle, uint dwMilliseconds);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool CloseHandle(IntPtr hObject);
}
'
if (-not ('Mir2ExitWatchWin32' -as [type])) { Add-Type -TypeDefinition $cs }

$PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
$SYNCHRONIZE = 0x00100000
$WAIT_TIMEOUT = 0x102

function ConvertTo-U32([object]$v) {
  # PowerShell 的 [uint32] 拒绝负 int32（Stop-Process 一类会给 0xC000013A，回来常是 int32 负数），
  # 这里按 32 位补码回绕。
  if ($null -eq $v) { return [uint32]0 }
  $n = [int64]$v
  if ($n -lt 0) { $n = $n + 4294967296 }
  return [uint32]($n -band [int64]4294967295)
}

function ConvertTo-LocalIso([long]$fileTime) {
  if ($fileTime -le 0) { return $null }
  try { return ([datetime]::FromFileTimeUtc($fileTime)).ToLocalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffzzz') }
  catch { return $null }
}

function Get-RoleExitVerdict {
  param([uint32]$Code, [long]$ErrDelta, [string]$Role, [int]$ProcId)
  $hex = ('0x{0:X8}' -f $Code)
  if ($Code -eq 0) { return [pscustomobject]@{ semantics = 'normal'; reason = 'exit 0' } }
  if ($Code -eq [uint32]4294967295) { return [pscustomobject]@{ semantics = 'terminated'; reason = 'exit 0xFFFFFFFF（TerminateProcess(-1) 经典码；2026-12-05 自测：Stop-Process -Force 命中此码）' } }
  if ($Code -eq ([uint32]3221225786)) { return [pscustomobject]@{ semantics = 'ctrl_c_or_console_close'; reason = 'STATUS_CONTROL_C_EXIT：控制台 Ctrl+C / 控制台关闭类（自测里 Stop-Process 走的是 0xFFFFFFFF，不是这个码）' } }
  if (($Code -band ([uint32]4294963200)) -eq ([uint32]3221225472)) {
    $dmp = $null
    if (-not [string]::IsNullOrWhiteSpace($DumpDir) -and (Test-Path -LiteralPath $DumpDir)) {
      $hit = Get-ChildItem -LiteralPath $DumpDir -Filter ('*.' + $ProcId + '.dmp') -ErrorAction SilentlyContinue | Select-Object -First 1
      if ($null -ne $hit) { $dmp = $hit.FullName }
    }
    return [pscustomobject]@{ semantics = 'ntstatus_crash'; reason = ("NTSTATUS crash " + $hex); dump = $dmp }
  }
  if ($Code -eq 1) {
    if ($ErrDelta -gt 0) { return [pscustomobject]@{ semantics = 'product_error_path'; reason = ("exit 1 且 stderr 增长 " + $ErrDelta + " 字节（产品 Err 路径）") } }
    if ($ErrDelta -lt 0) { return [pscustomobject]@{ semantics = 'exit1_stderr_unknown'; reason = 'exit 1 且 stderr 文件不可读/不存在（增量=-1），无法区分产品 Err 路径与 TerminateProcess(1)（自测：taskkill /F 命中此码）' } }
    return [pscustomobject]@{ semantics = 'likely_terminated'; reason = 'exit 1 且 stderr 无增长（TerminateProcess(1) 类；本仓 run_with_args 的 Err 路径必写 stderr，故优先按外部终止处理）' }
  }
  return [pscustomobject]@{ semantics = 'terminated'; reason = ("exit " + $hex + "（非 0/1 终止码，TerminateProcess 类）") }
}

# ---- 读 pid.json（launcher 写完才会拉起本脚本；读到空 roles 属硬错误，不猜）----
$doc = Get-Content -LiteralPath $PidFile -Raw | ConvertFrom-Json
$roles = @($doc.roles)
if ($roles.Count -eq 0) {
  Write-Output ("RED: pid 文件里没有角色记录：{0}" -f $PidFile)
  exit 2
}

Write-JsonLine -Path $ExitLog -Obj @{
  kind         = 'watch_start'
  ts           = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss.fffzzz')
  watcher_pid  = $PID
  host         = $env:COMPUTERNAME
  pidfile      = (Resolve-Path -LiteralPath $PidFile).Path
  generated_at = $doc.generated_at
  server_exe   = $doc.server_exe
  roles        = @($roles | ForEach-Object { [pscustomobject]@{ role = $_.role; pid = [int]$_.pid } })
}

$watch = @()
foreach ($r in $roles) {
  $role = [string]$r.role
  $procId = [int]$r.pid
  $errPath = Join-Path $LogDir ($role + '.err.log')
  $outPath = Join-Path $LogDir ($role + '.out.log')
  $errStart = Get-FileLength $errPath
  $outStart = Get-FileLength $outPath
  $h = [Mir2ExitWatchWin32]::OpenProcess(($PROCESS_QUERY_LIMITED_INFORMATION -bor $SYNCHRONIZE), $false, [uint32]$procId)
  if ($h -eq [IntPtr]::Zero) {
    Write-JsonLine -Path $ExitLog -Obj @{
      kind                = 'role_exit'
      role                = $role
      pid                 = $procId
      exit_code           = $null
      exit_code_hex       = $null
      terminate_semantics = 'already_gone'
      reason              = 'OpenProcess 失败：进程在 watcher 打开句柄前已不存在（或无权打开）'
      ts                  = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss.fffzzz')
    }
    continue
  }
  $ct = [long]0; $xt = [long]0; $kt = [long]0; $ut = [long]0
  $null = [Mir2ExitWatchWin32]::GetProcessTimes($h, [ref]$ct, [ref]$xt, [ref]$kt, [ref]$ut)
  $watch += [pscustomobject]@{
    role     = $role
    pid      = $procId
    handle   = $h
    created  = (ConvertTo-LocalIso $ct)
    createdDt = $(if ($ct -gt 0) { ([datetime]::FromFileTimeUtc($ct)).ToLocalTime() } else { $null })
    errStart = $errStart
    outStart = $outStart
    errPath  = $errPath
    outPath  = $outPath
    exe      = [string]$r.exe
  }
}

# ---- 守候：每个角色一个只读句柄钉住原进程对象；退出即取 ExitCode / 终止时刻 ----
$deadline = (Get-Date).AddHours($MaxHours)
while (@($watch).Count -gt 0 -and (Get-Date) -lt $deadline) {
  foreach ($w in @($watch)) {
    $rc = [Mir2ExitWatchWin32]::WaitForSingleObject($w.handle, 500)
    if ($rc -eq $WAIT_TIMEOUT) { continue }
    if ($rc -ne 0) { continue }   # 只认 WAIT_OBJECT_0；WAIT_FAILED 等其它码不当「已退出」（MaxHours 兜底）
    $code = [uint32]0
    $ok = [Mir2ExitWatchWin32]::GetExitCodeProcess($w.handle, [ref]$code)
    $ct2 = [long]0; $xt2 = [long]0; $kt2 = [long]0; $ut2 = [long]0
    $null = [Mir2ExitWatchWin32]::GetProcessTimes($w.handle, [ref]$ct2, [ref]$xt2, [ref]$kt2, [ref]$ut2)
    $errNow = Get-FileLength $w.errPath
    $errDelta = if ($w.errStart -ge 0 -and $errNow -ge 0) { $errNow - $w.errStart } else { [long]-1 }
    $u32 = ConvertTo-U32 $code
    $signed = if ($u32 -ge [uint32]2147483648) { [int64]$u32 - 4294967296 } else { [int64]$u32 }
    $verdict = Get-RoleExitVerdict -Code $u32 -ErrDelta $errDelta -Role $w.role -ProcId $w.pid
    $watchSeconds = $null
    if ($null -ne $w.createdDt) { $watchSeconds = [math]::Round(((Get-Date) - $w.createdDt).TotalSeconds, 1) }
    $outNow = Get-FileLength $w.outPath
    Write-JsonLine -Path $ExitLog -Obj @{
      kind                = 'role_exit'
      role                = $w.role
      pid                 = $w.pid
      exe                 = $w.exe
      start_local         = $w.created
      exit_local          = (ConvertTo-LocalIso $xt2)
      ts                  = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss.fffzzz')
      exit_code           = $(if ($ok) { $signed } else { $null })
      exit_code_hex       = $(if ($ok) { ('0x{0:X8}' -f $u32) } else { $null })
      terminate_semantics = $verdict.semantics
      reason              = $verdict.reason
      dump                = $(if ($verdict.PSObject.Properties.Name -contains 'dump') { $verdict.dump } else { $null })
      stderr_delta_bytes  = $errDelta
      stderr_file         = $w.errPath
      stdout_delta_bytes  = $(if ($w.outStart -ge 0 -and $outNow -ge 0) { $outNow - $w.outStart } else { [long]-1 })
      process_age_seconds = $watchSeconds
    }
    $null = [Mir2ExitWatchWin32]::CloseHandle($w.handle)
    $watch = @($watch | Where-Object { -not ($_.pid -eq $w.pid -and $_.role -eq $w.role) })
  }
}

foreach ($w in @($watch)) {
  Write-JsonLine -Path $ExitLog -Obj @{
    kind    = 'watch_timeout'
    role    = $w.role
    pid     = $w.pid
    reason  = ('超过 MaxHours=' + $MaxHours + ' 仍未退出；watcher 退出，不再跟踪')
    ts      = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss.fffzzz')
  }
  $null = [Mir2ExitWatchWin32]::CloseHandle($w.handle)
}

Write-JsonLine -Path $ExitLog -Obj @{
  kind        = 'watch_end'
  ts          = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss.fffzzz')
  watcher_pid = $PID
}
exit 0
