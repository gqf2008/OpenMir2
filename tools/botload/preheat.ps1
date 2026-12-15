#requires -Version 5
<#
.SYNOPSIS
  preheat.ps1 — RF-3 统一预热入口：只建角（StopAfterCharCreated）不切进世界，输出预热 JSON + 内存护栏。

.DESCRIPTION
  替代 D M1 期间的散落一次性脚本（E:/OPC/evidence/d-prep-20261215/preheat2.ps1 / preheat3.ps1 /
  mem-sampler.ps1）。本工具：
    1) 调 `run_bots.ps1 -WriteConfigOnly` 生成 AppSetting.json（唯一配置生成点；禁止手改；
       写入 StopAfterCharCreated=true / ConnectStaggerMs / ChrCount / LoginAccount 等）；
    2) 回读 AppSetting 校验关键字段一致（fail-closed）；
    3) 用 BotGuard.psm1 注入进程级 GC 堆上限 + 内存看门狗（-BotHeapLimitGB/-MemKillThresholdGB
       /-MemKillThresholdCeilingGB；零护栏拒绝启动）；
    4) 直接起 BotSrv.exe 到 detached（Start-Process -WindowStyle Hidden + 重定向 stdout/err），
       轮询日志「创建角色」计数与 load_stats.ndjson 的 login_ok，采样 max_priv/max_ws；
    5) 写 JSON：prefix/count/expect_new_chars/char_created/login_ok/in_world/elapsed_s/timed_out/
       max_priv_bytes/max_priv_gib/max_ws_bytes/max_ws_gib/mem_guard_breach/ConnectStaggerMs/...
  退出码：0 = login_ok>=Count 且 char_created>=expect_new_chars 且未超时且未触发内存护栏；
          1 = 未达标/超时/护栏触发（JSON 如实写）；2 = 参数/配置/护栏拒跑。

  参数：
    -Prefix（默认 dbot） / -Count（默认 5000） / -TimeoutSec（默认 900）
    -ConnectStaggerMs（默认 20；旧 preheat2/3 用 20；范围 0..3600000）
    -ExpectNewChars（默认 -1 => 等于 Count；重复预热已有角色模具时显式给较小小值，D preheat4=2）
    -Port（默认 7000；alt 剖面窗口传 17000） / -Address / -ServerName / -NewAccount
    -BotHeapLimitGB（默认 4） / -MemKillThresholdGB（别名 -MemGuardGB/-MemGuard，默认 8）
    -MemKillThresholdCeilingGB（默认 0=机推上界）
    -LogFile（默认 <Repo>/tests/botload/preheat-<时间戳>.log；统计目录=同路径去扩展名）
    -Summary（默认 <LogFile 去扩展名>.summary.json）
    -RepoRoot（默认本脚本上溯两级） / -SelfCheckNoStack（离线自检，不起进程）

.DETACHED 启动说明（避免 PowerShell 排水重定向等孙进程 EOF 挂住）：
  推荐由调用方用 Start-Process 分离启动（短命轮询结束即返回）：
    $p = Start-Process powershell -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File',
         '<repo>\tools\botload\preheat.ps1','-Prefix','dbot','-Count','50','-Port','17000',
         '-ConnectStaggerMs','20','-TimeoutSec','900','-LogFile','<out>.log' -PassThru -WindowStyle Hidden
  或直接前台跑（本脚本有 -TimeoutSec 有界墙钟，结束会杀 BotSrv）。不要用 `& script.ps1 > out.log`
  包持久孙进程（BotSrv 自己由本脚本 Stop-Process 收尾，但外部管道仍建议 Start-Process 重定向）。

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools/botload/preheat.ps1 -SelfCheckNoStack
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools/botload/preheat.ps1 -Prefix dbot -Count 50 -Port 17000 -ConnectStaggerMs 20 -TimeoutSec 300 -LogFile E:/UserTemp/preheat50.log
#>
param(
  [string]$Prefix = "dbot",
  [int]$Count = 5000,
  [int]$TimeoutSec = 900,
  [int]$ConnectStaggerMs = 20,
  [int]$ExpectNewChars = -1,
  [string]$ServerName = "热血传奇",
  [string]$Address = "127.0.0.1",
  [int]$Port = 7000,
  [switch]$NewAccount,
  [string]$LogFile = "",
  [string]$Summary = "",
  [string]$RepoRoot = "",
  [int]$BotHeapLimitGB = 4,
  [Alias('MemGuardGB', 'MemGuard')][double]$MemKillThresholdGB = 8,
  [double]$MemKillThresholdCeilingGB = 0,
  [switch]$SelfCheckNoStack
)

$ErrorActionPreference = "Stop"
if ($args.Count -gt 0) {
  [Console]::Error.WriteLine('拒绝执行：未识别的参数 [' + (@($args | ForEach-Object { [string]$_ }) -join ' ') + ']（fail-closed）。')
  exit 2
}
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
if ([string]::IsNullOrWhiteSpace($RepoRoot)) { $RepoRoot = (Resolve-Path (Join-Path $Here "..\..")).Path }
$RunBots = Join-Path $Here "run_bots.ps1"
$GuardModule = Join-Path $Here "BotGuard.psm1"
$BotBinDir = Join-Path $RepoRoot "src\BotSrv\bin\Release"
$BotExe = Join-Path $BotBinDir "BotSrv.exe"
$AppSetting = Join-Path $BotBinDir "AppSetting.json"

function Test-ConnectStaggerMsValue {
  param([int]$Ms)
  return ($Ms -ge 0 -and $Ms -le 3600000)
}
function Resolve-ExpectNewChars {
  param([int]$Count, [int]$ExpectNewChars)
  if ($ExpectNewChars -lt 0) { return $Count }
  if ($ExpectNewChars -gt $Count) {
    throw ("-ExpectNewChars " + $ExpectNewChars + " > -Count " + $Count + "（非法）")
  }
  return $ExpectNewChars
}

function New-PreheatSummaryDoc {
  param([hashtable]$Values)
  return [pscustomobject]@{
    prefix = $Values.prefix; count = $Values.count; expect_new_chars = $Values.expect_new_chars
    char_created = $Values.char_created; login_ok = $Values.login_ok; in_world = $Values.in_world
    elapsed_s = $Values.elapsed_s; timed_out = $Values.timed_out
    max_priv_bytes = $Values.max_priv_bytes; max_priv_gib = $Values.max_priv_gib
    max_ws_bytes = $Values.max_ws_bytes; max_ws_gib = $Values.max_ws_gib
    mem_guard_breach = $Values.mem_guard_breach
    bot_heap_limit_gb = $Values.bot_heap_limit_gb; mem_kill_threshold_gb = $Values.mem_kill_threshold_gb
    protection_level = $Values.protection_level; protection_missing = $Values.protection_missing
    refuse_start = $Values.refuse_start; threshold_ceiling_gb = $Values.threshold_ceiling_gb
    machine_commit_limit_gb = $Values.machine_commit_limit_gb; ceiling_clamped = $Values.ceiling_clamped
    connect_stagger_ms = $Values.connect_stagger_ms; address = $Values.address; port = $Values.port
    server_name = $Values.server_name; new_account = $Values.new_account
    log = $Values.log; stats = $Values.stats; appsetting = $Values.appsetting; summary = $Values.summary
  }
}

if ($SelfCheckNoStack) {
  $fail = @()
  if (-not (Test-ConnectStaggerMsValue -Ms 20)) { $fail += 'stagger_20' }
  if (-not (Test-ConnectStaggerMsValue -Ms 0)) { $fail += 'stagger_0' }
  if (-not (Test-ConnectStaggerMsValue -Ms 3600000)) { $fail += 'stagger_max' }
  if (Test-ConnectStaggerMsValue -Ms -1) { $fail += 'stagger_neg' }
  if (Test-ConnectStaggerMsValue -Ms 3600001) { $fail += 'stagger_over' }
  if ((Resolve-ExpectNewChars -Count 50 -ExpectNewChars -1) -ne 50) { $fail += 'expect_default_count' }
  if ((Resolve-ExpectNewChars -Count 50 -ExpectNewChars 0) -ne 0) { $fail += 'expect_zero' }
  if ((Resolve-ExpectNewChars -Count 50 -ExpectNewChars 25) -ne 25) { $fail += 'expect_explicit' }
  $threw = $false
  try { Resolve-ExpectNewChars -Count 50 -ExpectNewChars 51 | Out-Null } catch { $threw = $true }
  if (-not $threw) { $fail += 'expect_over_count_throws' }
  $required = @('prefix','count','expect_new_chars','char_created','login_ok','in_world','elapsed_s','timed_out','max_priv_bytes','max_priv_gib','max_ws_bytes','max_ws_gib','mem_guard_breach','connect_stagger_ms','log','stats','appsetting','summary')
  $sampleDoc = New-PreheatSummaryDoc -Values @{}
  $docKeys = @($sampleDoc.PSObject.Properties.Name)
  foreach ($k in $required) { if ($docKeys -notcontains $k) { $fail += ('schema_missing_' + $k) } }
  # 负牙：自检必须能在删掉输出字段时红（required 列表与 summary helper 键集独立）
  if ((@($docKeys | Where-Object { $required -contains $_ }).Count) -ne $required.Count) { $fail += 'schema_required_not_subset' }
  if ($fail.Count -gt 0) {
    Write-Output ("RED: preheat SelfCheckNoStack: " + ($fail -join ', '))
    exit 1
  }
  Write-Output 'PREHEAT_SELFCHECK GREEN: ConnectStaggerMs(20/0/max/-1/over) + ExpectNewChars(default=Count/0/explicit/>Count throws) + JSON schema fields'
  exit 0
}

if ([string]::IsNullOrWhiteSpace($Prefix)) { Write-Output 'RED: -Prefix 非法（不能为空）'; exit 2 }
if ($Count -le 0) { Write-Output ("RED: -Count 非法：" + $Count + "（需 >0）"); exit 2 }
if ($TimeoutSec -le 0) { Write-Output ("RED: -TimeoutSec 非法：" + $TimeoutSec + "（需 >0）"); exit 2 }
if (-not (Test-ConnectStaggerMsValue -Ms $ConnectStaggerMs)) {
  Write-Output ("RED: -ConnectStaggerMs 非法：" + $ConnectStaggerMs + "（需 0..3600000 的 int）")
  exit 2
}
try { $expectNew = Resolve-ExpectNewChars -Count $Count -ExpectNewChars $ExpectNewChars } catch {
  Write-Output ("RED: " + $_.Exception.Message); exit 2
}
if (-not (Test-Path -LiteralPath $RunBots -PathType Leaf)) { Write-Output ("RED: 缺 run_bots.ps1：" + $RunBots); exit 2 }
if (-not (Test-Path -LiteralPath $BotExe -PathType Leaf)) { Write-Output ("RED: 缺 BotSrv.exe：" + $BotExe + "（先用正常构建/run_bots 构建，不在预热路径隐式构建）"); exit 1 }
Import-Module $GuardModule -Force
$guardProtection = Get-BotGuardProtection -HeapLimitGb $BotHeapLimitGB -MemKillThresholdGb $MemKillThresholdGB `
    -ThresholdCeilingGb $MemKillThresholdCeilingGB
Write-Output (Format-BotGuardProtectionAudit -Protection $guardProtection)
if ($guardProtection.refuse_start) {
  Write-Output ("RED: BotGuard 拒绝启动 —— heap_limit 与 watchdog 同时缺失（bot_heap_limit_gb=" + $BotHeapLimitGB +
                " mem_kill_threshold_gb=" + $MemKillThresholdGB + " 机推上限=" + $guardProtection.threshold_ceiling_gb + "GiB）")
  exit 2
}

if ([string]::IsNullOrWhiteSpace($LogFile)) {
  $outDir = Join-Path $RepoRoot "tests\botload"
  New-Item -ItemType Directory -Force -Path $outDir | Out-Null
  $LogFile = Join-Path $outDir ("preheat-" + (Get-Date -Format "yyyyMMdd-HHmmss") + ".log")
}
if ([string]::IsNullOrWhiteSpace($Summary)) {
  $Summary = [System.IO.Path]::ChangeExtension($LogFile, ".summary.json")
}
$logDir = Split-Path -Parent $LogFile
if (-not [string]::IsNullOrWhiteSpace($logDir)) { New-Item -ItemType Directory -Force -Path $logDir | Out-Null }
$statsDir = Join-Path $logDir ([System.IO.Path]::GetFileNameWithoutExtension($LogFile))
New-Item -ItemType Directory -Force -Path $statsDir | Out-Null
$statsPath = Join-Path $statsDir "load_stats.ndjson"

# ---- 1. 配置只由 run_bots.ps1 -WriteConfigOnly 生成（禁止手改 AppSetting）----
$cfgArgs = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $RunBots, '-WriteConfigOnly', '-SkipBuild',
             '-Count', [string]$Count, '-Prefix', $Prefix, '-ServerName', $ServerName,
             '-Address', $Address, '-Port', [string]$Port, '-StopAfterCharCreated',
             '-ConnectStaggerMs', [string]$ConnectStaggerMs, '-LogFile', $LogFile)
if ($NewAccount) { $cfgArgs += '-NewAccount' }
& powershell @cfgArgs
if ($LASTEXITCODE -ne 0) { Write-Output ("RED: run_bots -WriteConfigOnly 失败 rc=" + $LASTEXITCODE); exit 1 }
$cfgObj = Get-Content -LiteralPath $AppSetting -Raw | ConvertFrom-Json
$bp = $cfgObj.BotPlay
if ($null -eq $bp -or [int]$bp.ConnectStaggerMs -ne $ConnectStaggerMs -or $bp.StopAfterCharCreated -ne $true -or
    [int]$bp.ChrCount -ne $Count -or [string]$bp.LoginAccount -ne $Prefix) {
  Write-Output ("RED: AppSetting 与参数不符：ConnectStaggerMs=" + $bp.ConnectStaggerMs + " StopAfterCharCreated=" + $bp.StopAfterCharCreated +
                " ChrCount=" + $bp.ChrCount + " LoginAccount=" + $bp.LoginAccount)
  exit 1
}

# ---- 2. 内存护栏 env + detached 起 BotSrv ----
$envOverrides = New-BotGuardEnvOverrides -HeapLimitGb $BotHeapLimitGB
Set-BotGuardEnv -Overrides $envOverrides
Write-Output (Format-BotGuardEnvAudit -Exe $BotExe -Overrides $envOverrides -HeapLimitGb $BotHeapLimitGB)
$MemKillThresholdBytes = if ($MemKillThresholdGB -gt 0) { [int64]($MemKillThresholdGB * 1GB) } else { [int64]0 }
$env:MIR2_BOT_OUT = $statsDir
$t0 = Get-Date
$proc = Start-Process -FilePath $BotExe -WorkingDirectory $BotBinDir -PassThru -WindowStyle Hidden `
  -RedirectStandardOutput $LogFile -RedirectStandardError "$LogFile.err"
Write-Output ("PREHEAT_START pid=" + $proc.Id + " log=" + $LogFile + " stats=" + $statsPath + " summary=" + $Summary +
              " count=" + $Count + " expect_new_chars=" + $expectNew + " connect_stagger_ms=" + $ConnectStaggerMs +
              " timeout_sec=" + $TimeoutSec + " port=" + $Port + " start=" + $t0.ToString("o"))
Write-Output ("PREHEAT_DETACHED_HINT caller: Start-Process powershell -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','" + $PSCommandPath + "' ... -RedirectStandardOutput <file> -RedirectStandardError <file>")

function Read-SharedText([string]$Path) {
  if (-not (Test-Path -LiteralPath $Path)) { return "" }
  try {
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try {
      $sr = New-Object System.IO.StreamReader($fs)
      return $sr.ReadToEnd()
    } finally { $fs.Close() }
  } catch { return "" }
}

$deadline = $t0.AddSeconds($TimeoutSec)
$charCreated = 0; $loginOk = 0; $inWorld = 0
$maxPriv = [int64]0; $maxWs = [int64]0
$timedOut = $false; $guardBreachAny = $false
while ((Get-Date) -lt $deadline) {
  if ($proc.HasExited) { break }
  $raw = Read-SharedText $LogFile
  if ($raw) { $charCreated = ([regex]::Matches($raw, '创建角色')).Count }
  $statsRaw = Read-SharedText $statsPath
  if ($statsRaw) {
    $lines = @($statsRaw -split "`n" | Where-Object { $_.Trim() -ne "" })
    if ($lines.Count -gt 0) {
      try {
        $st = $lines[-1] | ConvertFrom-Json
        if ($null -ne $st.login_ok) { $loginOk = [int]$st.login_ok }
        if ($null -ne $st.in_world) { $inWorld = [int]$st.in_world }
      } catch { }
    }
  }
  $sample = Get-ProcMemSample -Name 'BotSrv' -Pid $proc.Id
  if ($null -ne $sample) {
    if ([int64]$sample.priv_bytes -gt $maxPriv) { $maxPriv = [int64]$sample.priv_bytes }
    if ([int64]$sample.ws_bytes -gt $maxWs) { $maxWs = [int64]$sample.ws_bytes }
    $bq = Find-MemBreach -Samples @($sample) -ThresholdBytes $MemKillThresholdBytes
    if ($bq) {
      Write-Output (Format-BotGuardBreachRed -Breach $bq)
      foreach ($kid in @(Stop-BotSrvForBreach -Breach $bq -BotPids @($proc.Id))) { Write-Output ("BOTGUARD_KILL pid=" + $kid) }
      $guardBreachAny = $true
      break
    }
  }
  if ($charCreated -ge $expectNew -and $loginOk -ge $Count) { break }
  Start-Sleep -Milliseconds 2000
}
if (-not $proc.HasExited) {
  if ((Get-Date) -ge $deadline) { $timedOut = $true }
  Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
}
$t1 = Get-Date
$raw = Read-SharedText $LogFile
if ($raw) { $charCreated = ([regex]::Matches($raw, '创建角色')).Count }
$doc = New-PreheatSummaryDoc -Values @{
  prefix = $Prefix; count = $Count; expect_new_chars = $expectNew
  char_created = $charCreated; login_ok = $loginOk; in_world = $inWorld
  elapsed_s = [math]::Round(($t1 - $t0).TotalSeconds, 1); timed_out = $timedOut
  max_priv_bytes = $maxPriv; max_priv_gib = [math]::Round($maxPriv / 1GB, 3)
  max_ws_bytes = $maxWs; max_ws_gib = [math]::Round($maxWs / 1GB, 3)
  mem_guard_breach = $guardBreachAny
  bot_heap_limit_gb = $BotHeapLimitGB; mem_kill_threshold_gb = $MemKillThresholdGB
  protection_level = $guardProtection.level; protection_missing = @($guardProtection.missing)
  refuse_start = [bool]$guardProtection.refuse_start
  threshold_ceiling_gb = [double]$guardProtection.threshold_ceiling_gb
  machine_commit_limit_gb = [double]$guardProtection.machine_commit_limit_gb
  ceiling_clamped = [bool]$guardProtection.ceiling_clamped
  connect_stagger_ms = $ConnectStaggerMs; address = $Address; port = $Port; server_name = $ServerName
  new_account = [bool]$NewAccount
  log = $LogFile; stats = $statsPath; appsetting = $AppSetting; summary = $Summary
}
$summaryDir = Split-Path -Parent $Summary
if (-not [string]::IsNullOrWhiteSpace($summaryDir)) { New-Item -ItemType Directory -Force -Path $summaryDir | Out-Null }
[System.IO.File]::WriteAllText($Summary, ($doc | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding($false)))
Write-Output ("PREHEAT_RESULT char_created=" + $charCreated + "/" + $expectNew + " login_ok=" + $loginOk + "/" + $Count +
              " elapsed_s=" + $doc.elapsed_s + " timeout=" + $timedOut + " max_priv_gib=" + $doc.max_priv_gib +
              " max_ws_gib=" + $doc.max_ws_gib + " mem_guard_breach=" + $guardBreachAny + " summary=" + $Summary)
if (-not $timedOut -and -not $guardBreachAny -and $loginOk -ge $Count -and $charCreated -ge $expectNew) { exit 0 }
exit 1
