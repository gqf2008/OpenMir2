#requires -Version 5
<#
.SYNOPSIS
  selftest_exit_watch.ps1 — watch_stack_exits.ps1 的可复跑自测（4 用例，不需要现网栈、不需要管理员）。

.DESCRIPTION
  起 4 个陪练进程（都是本 PowerShell 的可执行文件）：
      dummyA-stop      用 Stop-Process -Force 杀      -> 期望 0xFFFFFFFF / terminated
      dummyB-normal    自己 exit 0（5 秒后）           -> 期望 0 / normal
      dummyC-taskkill  用 taskkill /F 杀               -> 期望 1 / exit1_stderr_unknown（stderr 文件不存在）
      ghostD           一个不存在的 pid                 -> 期望 already_gone
  用假的 pid.json 拉起 watcher，等它自己退出后逐条断言 JSONL。**不删**自测目录，打印路径供留证。
  退出码：全部通过 0；任一不符 1。

.PARAMETER TempRoot  自测目录（缺省 %TEMP%\exitwatch-selftest-<随机>）
#>
[CmdletBinding()]
param([string]$TempRoot = '')

$ErrorActionPreference = 'Stop'
if ([string]::IsNullOrWhiteSpace($TempRoot)) { $TempRoot = Join-Path $env:TEMP ('exitwatch-selftest-' + [guid]::NewGuid().ToString('N').Substring(0, 8)) }
New-Item -ItemType Directory -Path $TempRoot -Force | Out-Null
$watcher = Join-Path $PSScriptRoot 'watch_stack_exits.ps1'
if (-not (Test-Path -LiteralPath $watcher)) { Write-Output ("RED: 找不到 watcher：{0}" -f $watcher); exit 2 }
$hostExe = (Get-Process -Id $PID).Path
if ([string]::IsNullOrWhiteSpace($hostExe)) { Write-Output 'RED: 取不到宿主 exe 路径'; exit 2 }

$a = Start-Process $hostExe -ArgumentList '-NoProfile', '-Command', 'Start-Sleep -Seconds 600' -WindowStyle Hidden -PassThru
$b = Start-Process $hostExe -ArgumentList '-NoProfile', '-Command', 'Start-Sleep -Seconds 5; exit 0' -WindowStyle Hidden -PassThru
$c = Start-Process $hostExe -ArgumentList '-NoProfile', '-Command', 'Start-Sleep -Seconds 600' -WindowStyle Hidden -PassThru
$pf = Join-Path $TempRoot 'fake.pid.json'
$roles = @(
  @{ role = 'dummyA-stop';     pid = $a.Id; exe = 'pwsh' },
  @{ role = 'dummyB-normal';   pid = $b.Id; exe = 'pwsh' },
  @{ role = 'dummyC-taskkill'; pid = $c.Id; exe = 'pwsh' },
  @{ role = 'ghostD';          pid = 999999999; exe = 'none' }
)
@{ generated_at = (Get-Date).ToString('o'); server_exe = 'pwsh'; roles = $roles } | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $pf -Encoding UTF8
$log = Join-Path $TempRoot 'exit-codes.jsonl'
$w = Start-Process $hostExe -ArgumentList '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', $watcher, '-PidFile', $pf, '-ExitLog', $log, '-LogDir', $TempRoot -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $TempRoot 'watcher.err.txt')
Start-Sleep -Seconds 2
Stop-Process -Id $a.Id -Force
& "$env:SystemRoot\System32\taskkill.exe" /F /PID $c.Id | Out-Null
$deadline = (Get-Date).AddSeconds(40)
while (-not $w.HasExited -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 300 }
if (-not $w.HasExited) { Write-Output 'RED: watcher 超时未退出'; Stop-Process -Id $w.Id -Force -ErrorAction SilentlyContinue; exit 1 }

$records = @(Get-Content -LiteralPath $log | ForEach-Object { $_ | ConvertFrom-Json })
$byRole = @{}
foreach ($r in $records) { if ($r.kind -eq 'role_exit') { $byRole[$r.role] = $r } }
$fail = 0
function Check([string]$name, [bool]$ok, [string]$detail) {
  if ($ok) { Write-Output ("PASS {0} :: {1}" -f $name, $detail) }
  else { Write-Output ("FAIL {0} :: {1}" -f $name, $detail); $script:fail++ }
}
Check 'watch_start' (@($records | Where-Object { $_.kind -eq 'watch_start' }).Count -eq 1) 'watch_start 恰一条'
Check 'watch_end' (@($records | Where-Object { $_.kind -eq 'watch_end' }).Count -eq 1) 'watch_end 恰一条'
Check 'dummyA-stop' ($byRole.ContainsKey('dummyA-stop') -and $byRole['dummyA-stop'].exit_code_hex -eq '0xFFFFFFFF' -and $byRole['dummyA-stop'].terminate_semantics -eq 'terminated') ("exit={0} semantics={1}" -f $byRole['dummyA-stop'].exit_code_hex, $byRole['dummyA-stop'].terminate_semantics)
Check 'dummyB-normal' ($byRole.ContainsKey('dummyB-normal') -and $byRole['dummyB-normal'].exit_code -eq 0 -and $byRole['dummyB-normal'].terminate_semantics -eq 'normal') ("exit={0} semantics={1}" -f $byRole['dummyB-normal'].exit_code, $byRole['dummyB-normal'].terminate_semantics)
Check 'dummyC-taskkill' ($byRole.ContainsKey('dummyC-taskkill') -and $byRole['dummyC-taskkill'].exit_code -eq 1 -and $byRole['dummyC-taskkill'].terminate_semantics -eq 'exit1_stderr_unknown') ("exit={0} semantics={1}" -f $byRole['dummyC-taskkill'].exit_code, $byRole['dummyC-taskkill'].terminate_semantics)
Check 'ghostD' ($byRole.ContainsKey('ghostD') -and $byRole['ghostD'].terminate_semantics -eq 'already_gone') ("semantics={0}" -f $byRole['ghostD'].terminate_semantics)
Check 'start/exit times' ($byRole['dummyA-stop'].start_local -and $byRole['dummyA-stop'].exit_local) ("start={0} exit={1}" -f $byRole['dummyA-stop'].start_local, $byRole['dummyA-stop'].exit_local)
Write-Output ("SELFTEST_DIR {0}" -f (Resolve-Path -LiteralPath $TempRoot).Path)
if ($fail -gt 0) { Write-Output ("RED: {0} 项不符" -f $fail); exit 1 }
Write-Output 'PASS: exit watcher 自测 4/4'
exit 0
