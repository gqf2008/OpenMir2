# tier1000 op-run independent host selftest (PS5.1 compatible; no real stack/ports/DB).
param([switch]$KeepTemp)
$ErrorActionPreference = 'Continue'
$here = [System.IO.Path]::GetDirectoryName([System.IO.Path]::GetFullPath($MyInvocation.MyCommand.Path))
$lib = Join-Path $here 'tier1000-master-oprun-hostlib.ps1'
$hostScript = Join-Path $here 'tier1000-master-run-host.ps1'
$launcher = Join-Path $here 'op-run.ps1'
. $lib

$script:Pass = 0
$script:Fail = 0
function Check {
    param([string]$Name, [bool]$Cond, [string]$Detail = '')
    if ($Cond) { $script:Pass++; Write-Output ('PASS ' + $Name) }
    else { $script:Fail++; Write-Output ('FAIL ' + $Name + ' ' + $Detail) }
}
function Wait-Condition {
    param([scriptblock]$Condition, [int]$TimeoutSec = 30)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt $TimeoutSec) {
        if (& $Condition) { return $true }
        Start-Sleep -Milliseconds 200
    }
    return $false
}
function Stop-PidIfAlive {
    param([int]$ProcessId)
    if ($ProcessId -le 0) { return }
    $p = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if ($null -ne $p) { try { Stop-Process -Id $ProcessId -Force -ErrorAction SilentlyContinue } catch { } }
}
function Stop-StubWatchdog {
    param($Run)
    try {
        $stop = Join-Path $Run.Td 'watch.stop'
        Set-Content -LiteralPath $stop -Value (Get-Date).ToString('o') -Encoding ASCII
        $wpidFile = Join-Path $Run.Td 'watchdog.stub.pid'
        if (Test-Path -LiteralPath $wpidFile -PathType Leaf) {
            $wpid = 0
            try { $wpid = [int]((Get-Content -LiteralPath $wpidFile -Raw).Trim()) } catch { $wpid = 0 }
            if ($wpid -gt 0) {
                $sw = [System.Diagnostics.Stopwatch]::StartNew()
                while ($sw.Elapsed.TotalSeconds -lt 5) {
                    if ($null -eq (Get-Process -Id $wpid -ErrorAction SilentlyContinue)) { break }
                    Start-Sleep -Milliseconds 100
                }
                if ($null -ne (Get-Process -Id $wpid -ErrorAction SilentlyContinue)) { Stop-PidIfAlive -ProcessId $wpid }
            }
        }
    } catch { }
}
function Read-TextRaw {
    param([string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return '' }
    return [System.IO.File]::ReadAllText($Path)
}
function Bytes-Hex {
    param([byte[]]$Bytes)
    if ($null -eq $Bytes) { return '' }
    return (($Bytes | ForEach-Object { $_.ToString('x2') }) -join '')
}

# clean MIR2_* from this selftest process only (inherited from operator shell must not affect tests)
foreach ($e in @(Get-ChildItem Env: | Where-Object { $_.Name -like 'MIR2_*' })) {
    Remove-Item ('Env:' + $e.Name) -ErrorAction SilentlyContinue
}
$env:OPRUN_TEST_SENTINEL = 'SENTINEL-OPRUN-LEAK-CHECK-7f3a9c'
$env:OPRUN_STUB_LOAD_GATE_SLEEP_MS = '1200'
$tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('f2-oprun-selftest-' + [Guid]::NewGuid().ToString('N'))
$stubDir = Join-Path $tmpRoot 'stubs'
[void](New-Item -ItemType Directory -Force -Path $stubDir)
$spaceRoot = Join-Path $tmpRoot ('space 空格 测试 ' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
[void](New-Item -ItemType Directory -Force -Path $spaceRoot)

function Write-TestFile {
    param([string]$Path, [string]$Text)
    $enc = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Text, $enc)
}

# ---- 1. Parser: PS5.1 + pwsh ----
$scriptFiles = @(
    (Join-Path $here 'op-run.ps1'),
    (Join-Path $here 'tier1000-master-run.ps1'),
    (Join-Path $here 'tier1000-master-run-host.ps1'),
    (Join-Path $here 'tier1000-master-oprun-hostlib.ps1'),
    $PSCommandPath
)
$ps51 = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
foreach ($interp in @($ps51, 'pwsh')) {
    $bad = @()
    foreach ($f in $scriptFiles) {
        if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { $bad += ($f + ':missing'); continue }
        $esc = $f.Replace("'", "''")
        $out = & $interp -NoProfile -Command ("`$e=`$null; [void][System.Management.Automation.Language.Parser]::ParseFile('" + $esc + "',[ref]`$null,[ref]`$e); if (`$e.Count) { Write-Output ('ERR ' + `$e.Count) } else { Write-Output 'OK' }") 2>&1
        $txt = (($out | ForEach-Object { [string]$_ }) -join ' ').Trim()
        if ($txt -ne 'OK') { $bad += ($f + ':' + $txt) }
    }
    Check ('parser-' + [System.IO.Path]::GetFileName($interp)) ($bad.Count -eq 0) ($bad -join ';')
}

# ---- 2. helpers/stubs ----
$stubOk = Join-Path $stubDir 'stub-ok.ps1'
Write-TestFile $stubOk "exit 0`n"
$stubP0Red = Join-Path $stubDir 'stub-p0-red.ps1'
Write-TestFile $stubP0Red "exit 2`n"
$stubColdPause = Join-Path $stubDir 'stub-cold-pause.ps1'
Write-TestFile $stubColdPause "exit 3`n"
$stubColdRed = Join-Path $stubDir 'stub-cold-red.ps1'
Write-TestFile $stubColdRed "exit 2`n"
$stubWatchdog = Join-Path $stubDir 'stub-watchdog.ps1'
Write-TestFile $stubWatchdog @'
$rest = @($args); $outFile = ''; $stopFile = ''
for ($i = 0; $i -lt $rest.Count; $i++) {
    if ($rest[$i] -eq '-OutFile' -and ($i + 1) -lt $rest.Count) { $outFile = [string]$rest[$i + 1] }
    if ($rest[$i] -eq '-StopFile' -and ($i + 1) -lt $rest.Count) { $stopFile = [string]$rest[$i + 1] }
}
$td = [System.IO.Path]::GetDirectoryName($outFile)
Set-Content -LiteralPath (Join-Path $td 'watchdog.stub.pid') -Value $PID -Encoding ASCII
Set-Content -LiteralPath (Join-Path $td 'watchdog.stub.alive') -Value (Get-Date).ToString('o') -Encoding ASCII
$sw = [System.Diagnostics.Stopwatch]::StartNew()
while ($sw.Elapsed.TotalSeconds -lt 60) {
    if (Test-Path -LiteralPath $stopFile) { break }
    Start-Sleep -Milliseconds 100
}
exit 0
'@
$stubStart = Join-Path $stubDir 'stub-start-stack.ps1'
Write-TestFile $stubStart "Write-Output 'START game-svr'`nWrite-Output 'MIR2_SERVER_STACK_OK'`nexit 0`n"
$stubStartRed = Join-Path $stubDir 'stub-start-stack-red.ps1'
Write-TestFile $stubStartRed "Write-Output 'START game-svr'`nexit 1`n"
$stubLoad = Join-Path $stubDir 'stub-load-gate.ps1'
Write-TestFile $stubLoad @'
$rest = @($args); $outDir = ''
for ($i = 0; $i -lt ($rest.Count - 1); $i++) { if ($rest[$i] -eq '-OutDir') { $outDir = [string]$rest[$i + 1]; break } }
if ($outDir -eq '') { exit 2 }
$tierDir = Join-Path $outDir 'tier-1000'
if (-not (Test-Path -LiteralPath $tierDir)) { [void](New-Item -ItemType Directory -Force -Path $tierDir) }
$ms = 1200
if ($env:OPRUN_STUB_LOAD_GATE_SLEEP_MS) { try { $ms = [int]$env:OPRUN_STUB_LOAD_GATE_SLEEP_MS } catch { } }
Start-Sleep -Milliseconds $ms
$verdict = 'GREEN'
if ($env:OPRUN_STUB_LOAD_GATE_VERDICT) { $verdict = [string]$env:OPRUN_STUB_LOAD_GATE_VERDICT }
Set-Content -LiteralPath (Join-Path $tierDir 'report.json') -Value ('{"verdict":"' + $verdict + '"}') -Encoding UTF8
$ec = 0
if ($env:OPRUN_STUB_LOAD_GATE_EXIT) { try { $ec = [int]$env:OPRUN_STUB_LOAD_GATE_EXIT } catch { $ec = 0 } }
exit $ec
'@
$stubDriver = Join-Path $stubDir 'stub-driver.ps1'
Write-TestFile $stubDriver "Start-Sleep -Milliseconds 300`nexit 0`n"
$stubCounters = Join-Path $stubDir 'stub-counters.ps1'
Write-TestFile $stubCounters @'
$rest = @($args); $td = ''
for ($i = 0; $i -lt ($rest.Count - 1); $i++) { if ($rest[$i] -eq '-Td') { $td = [string]$rest[$i + 1]; break } }
if ($td -ne '') { Set-Content -LiteralPath (Join-Path $td 'bot_counters.csv') -Value 'Timestamp,Provider,Counter Name' -Encoding UTF8 }
exit 0
'@
$pinStub = Join-Path $stubDir 'pin-frozen-stub.json'
Write-TestFile $pinStub '{"botsrv":{"sha256":"0000000000000000000000000000000000000000000000000000000000000000"}}'
$botStub = Join-Path $stubDir 'BotSrv.stub.exe'
Write-TestFile $botStub 'stub'
$script:StubWatchdogSha = Get-OpRunSha256Lower -Path $stubWatchdog

function New-TestRun {
    param([string]$Name, [string]$ColdStub = $stubOk, [string]$P0Stub = $stubOk, [string]$WatchdogSha = '', [string]$ColdReleaseText = '', [string]$StartStub = '')
    $out = Join-Path $tmpRoot $Name
    $td = Join-Path $out 'tier1000'
    [void](New-Item -ItemType Directory -Force -Path $out, $td)
    Write-TestFile (Join-Path $out 'quiet-since.txt') ((Get-Date).AddMinutes(-10).ToString('o'))
    $attempt = $Name + '-' + (Get-Date).ToString('HHmmssfff') + '-' + (Get-Random -Minimum 1000 -Maximum 9999)
    $lockRes = Initialize-OpRunLock -Td $td -AttemptId $attempt -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
    if (-not $lockRes.Ok) { throw ('lock init failed for ' + $Name + ': ' + [string]$lockRes.Code + ' ' + [string]$lockRes.Message) }
    if ([string]::IsNullOrWhiteSpace($WatchdogSha)) { $WatchdogSha = $script:StubWatchdogSha }
    if ([string]::IsNullOrWhiteSpace($StartStub)) { $StartStub = $stubStart }
    $config = [ordered]@{
        schema = 'tier1000-oprun-host-config/1'
        out = $out
        attempt_id = $attempt
        go_confirmed = $true
        expected_dbot_db = 0
        expected_dbot_db_r = 1000
        cold_margin_release_text = $ColdReleaseText
        cold_margin_release_source = 'Leader'
        launcher_pid = $PID
        launcher_started_at = (Get-OpRunProcessStartIso -ProcessId $PID)
        scripts = [ordered]@{
            p0_rest = $P0Stub
            cold_measure = $ColdStub
            external_check = $stubOk
            watchdog = $stubWatchdog
            watchdog_sha = $WatchdogSha
            start_stack = $StartStub
            load_gate = $stubLoad
            driver = $stubDriver
            bot_exe = $botStub
            pin_frozen = $pinStub
            counters_mode = 'stub'
            counters_exe = ''
            counters_stub = $stubCounters
        }
    }
    $cfgPath = Join-Path $td 'run-host.config.json'
    Write-OpRunJsonFileAtomic -Path $cfgPath -Object $config
    return [pscustomobject]@{
        Out = $out; Td = $td; Attempt = $attempt; ConfigPath = $cfgPath
        StatusPath = (Join-Path $td 'run-host.status.json'); LockPath = (Join-Path $td 'run-host.lock')
        QuietPath = (Join-Path $out 'quiet-since.txt'); GateLog = (Join-Path $out 'gate.log')
    }
}

function Wait-HostTerminal {
    param($Run, [int]$TimeoutSec = 30)
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt $TimeoutSec) {
        $st = Read-OpRunJsonFile -Path $Run.StatusPath
        if ($null -ne $st -and [string]$st.attempt_id -eq $Run.Attempt -and $st.terminal -eq $true) {
            $lk = Read-OpRunJsonFile -Path $Run.LockPath
            if ($null -ne $lk -and $lk.released -eq $true) { return $st }
        }
        Start-Sleep -Milliseconds 200
    }
    return $null
}

# ---- 3. WMI marker positive (space/Chinese path + env forwarding + PS5.1 + no ExecutionPolicy) ----
$markerConfigPath = Join-Path $spaceRoot 'marker config 配置.json'
$markerOutPath = Join-Path $spaceRoot 'marker 输出.json'
$markerHost = Join-Path $spaceRoot 'marker host 宿主.ps1'
Write-TestFile $markerHost @'
param([string]$Config)
$cfg = Get-Content -LiteralPath $Config -Raw -Encoding UTF8 | ConvertFrom-Json
$self = Get-CimInstance Win32_Process -Filter ('ProcessId=' + $PID)
$parentName = ''
if ($self) { $pp = Get-Process -Id ([int]$self.ParentProcessId) -ErrorAction SilentlyContinue; if ($pp) { $parentName = [string]$pp.ProcessName } }
$cmdLine = ''
if ($self) { $cmdLine = [string]$self.CommandLine }
$obj = [ordered]@{
    pid = $PID
    parent_name = $parentName
    parent_pid = if ($self) { [int]$self.ParentProcessId } else { 0 }
    ps_version = $PSVersionTable.PSVersion.ToString()
    sentinel = [string]$env:OPRUN_TEST_SENTINEL
    systemroot = [string]$env:SystemRoot
    path_set = (-not [string]::IsNullOrEmpty([string]$env:PATH))
    policy_pref = [string]$env:PSExecutionPolicyPreference
    command_line = $cmdLine
    ok = $true
}
[System.IO.File]::WriteAllText([string]$cfg.marker_out, (($obj | ConvertTo-Json -Depth 5) + "`n"), (New-Object System.Text.UTF8Encoding($false)))
Start-Sleep -Milliseconds 1500
'@
$env:OPRUN_DUP_TEST = 'orig'
$pairList = Get-OpRunFullEnvPairs -Overrides @{ oprun_dup_test = 'override' }
$dupPairs = @($pairList | Where-Object { $_ -like 'OPRUN_DUP_TEST=*' })
$policyPairs = @($pairList | Where-Object { $_ -like 'PSExecutionPolicyPreference=*' })
Check 'env-pairs-dedupe-policy-systemroot' ($dupPairs.Count -eq 1 -and $dupPairs[0] -eq 'OPRUN_DUP_TEST=override' -and $policyPairs.Count -eq 1 -and $policyPairs[0] -eq 'PSExecutionPolicyPreference=Bypass' -and @($pairList | Where-Object { $_ -like 'SystemRoot=*' }).Count -eq 1 -and @($pairList | Where-Object { $_ -like 'PATH=*' -or $_ -like 'Path=*' }).Count -eq 1) ('dup=' + ($dupPairs -join ',') + ' policy=' + ($policyPairs -join ','))
Remove-Item Env:OPRUN_DUP_TEST -ErrorAction SilentlyContinue
Write-OpRunJsonFileAtomic -Path $markerConfigPath -Object ([ordered]@{ marker_out = $markerOutPath })
$markerRes = Start-OpRunHostDetached -HostScript $markerHost -ConfigPath $markerConfigPath -WorkingDirectory $spaceRoot -ImmediateExitMs 200
Check 'wmi-marker-spawn-ok' ([bool]$markerRes.Ok) ([string]$markerRes.Message)
$markerSeen = Wait-Condition -Condition { Test-Path -LiteralPath $markerOutPath -PathType Leaf } -TimeoutSec 15
Check 'wmi-marker-file-written' $markerSeen ('marker_out=' + $markerOutPath)
if ($markerSeen) {
    $m = Read-OpRunJsonFile -Path $markerOutPath
    Check 'wmi-marker-parent-wmiprvse' ([string]$m.parent_name -match 'WmiPrvSE') ('parent=' + [string]$m.parent_name)
    Check 'wmi-marker-ps51' ([string]$m.ps_version -match '^5\.1') ('ps=' + [string]$m.ps_version)
    Check 'wmi-marker-env-forward' ([string]$m.sentinel -eq 'SENTINEL-OPRUN-LEAK-CHECK-7f3a9c' -and [bool]$m.path_set -and -not [string]::IsNullOrEmpty([string]$m.systemroot)) ('sentinel=' + [string]$m.sentinel)
    Check 'wmi-marker-policy-pref' ([string]$m.policy_pref -eq 'Bypass') ('policy=' + [string]$m.policy_pref)
    Check 'wmi-marker-no-executionpolicy-flag' ([string]$m.command_line -notmatch '-ExecutionPolicy') ('cmd=' + [string]$m.command_line)
    Check 'wmi-marker-space-chinese-config' ([string]$m.command_line -match 'marker config') ('cmd=' + [string]$m.command_line)
}
if ($markerRes.Ok -and [int]$markerRes.Pid -gt 0) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.Elapsed.TotalSeconds -lt 5) { if ($null -eq (Get-Process -Id ([int]$markerRes.Pid) -ErrorAction SilentlyContinue)) { break }; Start-Sleep -Milliseconds 100 }
}
# WMI fail-closed stub invoker (must not fall back to Start-Process/marker)
$failOutPath = Join-Path $tmpRoot 'wmi-fail-marker.json'
$failCfg = Join-Path $tmpRoot 'wmi-fail-config.json'
Write-OpRunJsonFileAtomic -Path $failCfg -Object ([ordered]@{ marker_out = $failOutPath })
$failRes = Start-OpRunHostDetached -HostScript $markerHost -ConfigPath $failCfg -WorkingDirectory $tmpRoot -WmiInvoker { param($c, $e, $w) [pscustomobject]@{ ReturnValue = 5; ProcessId = 0 } }
Check 'wmi-unavailable-failclosed' ((-not [bool]$failRes.Ok) -and [string]$failRes.Code -eq 'OPRUN_LAUNCH_RED') ('code=' + [string]$failRes.Code + ' msg=' + [string]$failRes.Message)
Start-Sleep -Milliseconds 300
Check 'wmi-unavailable-no-fallback' (-not (Test-Path -LiteralPath $failOutPath)) 'marker unexpectedly written'

# ---- 4. full dry-run via WMI (host survives; old-format lines/bytes) ----
$runA = New-TestRun -Name 'dryrun-green'
$env:OPRUN_STUB_LOAD_GATE_SLEEP_MS = '1200'
$spawnA = Start-OpRunHostDetached -HostScript $hostScript -ConfigPath $runA.ConfigPath -WorkingDirectory $tmpRoot -ImmediateExitMs 200
Check 'dryrun-spawn-ok' ([bool]$spawnA.Ok) ([string]$spawnA.Message)
$stA = $null
if ($spawnA.Ok) { $stA = Wait-HostTerminal -Run $runA -TimeoutSec 30 }
Check 'dryrun-terminal' ($null -ne $stA) 'status terminal not seen'
if ($null -ne $stA) {
    Check 'dryrun-status-fields' ($stA.terminal -eq $true -and [int]$stA.rc -eq 0 -and [string]$stA.verdict -eq 'GREEN' -and [int]$stA.load_gate_exit_code -eq 0 -and $stA.exit_code_observable -eq $true -and -not [string]::IsNullOrWhiteSpace([string]$stA.load_gate_exited_at)) ('status=' + ($stA | ConvertTo-Json -Compress -Depth 5))
    Check 'dryrun-parent-wmiprvse' ([string]$stA.parent_name -match 'WmiPrvSE') ('parent=' + [string]$stA.parent_name)
}
$exitBytes = @()
if (Test-Path -LiteralPath (Join-Path $runA.Td 'load_gate.exit') -PathType Leaf) { $exitBytes = [System.IO.File]::ReadAllBytes((Join-Path $runA.Td 'load_gate.exit')) }
Check 'dryrun-load-gate-exit-bytes' ((Bytes-Hex $exitBytes) -eq '300d0a') ('hex=' + (Bytes-Hex $exitBytes))
$gateA = Read-TextRaw $runA.GateLog
$linesA = @($gateA -split "`r?`n")
$idxPre = -1; $idxW = -1; $idxS = -1; $idxL = -1; $endLine = ''; $tierLine = ''; $hostEndLine = ''
for ($i = 0; $i -lt $linesA.Count; $i++) {
    if ($linesA[$i] -like 'ENV_SNAPSHOT stage=op-run *') { $idxPre = $i }
    if ($linesA[$i] -like 'WATCHDOG_START *') { $idxW = $i }
    if ($linesA[$i] -like 'STACK_START rc=0 *') { $idxS = $i }
    if ($linesA[$i] -like 'LOAD_GATE_START *') { $idxL = $i }
    if ($linesA[$i] -like 'LOAD_GATE_END *') { $endLine = $linesA[$i] }
    if ($linesA[$i] -like 'TIER1000_RUN_SCRIPT_DONE *') { $tierLine = $linesA[$i] }
    if ($linesA[$i] -like 'RUN_HOST_END *') { $hostEndLine = $linesA[$i] }
}
Check 'dryrun-order' ($idxPre -ge 0 -and $idxW -gt $idxPre -and $idxS -gt $idxW -and $idxL -gt $idxS) ('idx pre=' + $idxPre + ' w=' + $idxW + ' s=' + $idxS + ' l=' + $idxL)
Check 'dryrun-load-gate-end-format' ($endLine -match '^LOAD_GATE_END rc=0 verdict=GREEN t=\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d+[+-]\d\d:\d\d$') ('line=' + $endLine)
Check 'dryrun-tier-line-format' ($tierLine -eq 'TIER1000_RUN_SCRIPT_DONE rc=0 verdict=GREEN') ('line=' + $tierLine)
Check 'dryrun-host-end-has-host-info' ($hostEndLine -match ('^RUN_HOST_END host_pid=' + [int]$spawnA.Pid + ' attempt_id=' + [regex]::Escape($runA.Attempt) + ' rc=0 verdict=GREEN t=')) ('line=' + $hostEndLine)
Check 'dryrun-host-end-no-old-line-pollution' ($endLine -notmatch 'host_pid' -and $tierLine -notmatch 'host_pid' -and $tierLine -notmatch ' t=') ''
Check 'dryrun-run-host-step-lines' ($gateA -match '(?m)^RUN_HOST_STEP state=preflight_green ' -and $gateA -match '(?m)^RUN_HOST_STEP state=watchdog_started ' -and $gateA -match '(?m)^RUN_HOST_STEP state=stack_started ' -and $gateA -match '(?m)^RUN_HOST_STEP state=load_gate_started ') ''
Check 'dryrun-exit-no-tmp' (@(Get-ChildItem -LiteralPath $runA.Td -Filter 'load_gate.exit.tmp*' -ErrorAction SilentlyContinue).Count -eq 0) ''
$lockA = Read-OpRunJsonFile -Path $runA.LockPath
Check 'dryrun-lock-released' ($null -ne $lockA -and $lockA.released -eq $true -and [string]$lockA.state -eq 'terminal' -and [string]$lockA.released_by -eq 'host') ('lock=' + ($lockA | ConvertTo-Json -Compress -Depth 4))
# redaction: sentinel must not appear in evidence/config/status/lock
$leak = ''
foreach ($f in @($runA.GateLog, (Join-Path $runA.Td 'env.txt'), $runA.ConfigPath, $runA.StatusPath, $runA.LockPath)) {
    if ((Read-TextRaw $f) -match 'SENTINEL-OPRUN-LEAK-CHECK-7f3a9c') { $leak += $f + ';' }
}
Check 'dryrun-env-sentinel-not-persisted' ($leak -eq '') ('leaked=' + $leak)
Stop-StubWatchdog -Run $runA

# ---- 5. dry-run red / COLD pause / COLD release ----
$runRed = New-TestRun -Name 'dryrun-p0-red' -P0Stub $stubP0Red
$spawnR = Start-OpRunHostDetached -HostScript $hostScript -ConfigPath $runRed.ConfigPath -WorkingDirectory $tmpRoot -ImmediateExitMs 200
$stR = $null
if ($spawnR.Ok) { $stR = Wait-HostTerminal -Run $runRed -TimeoutSec 20 }
$gateR = Read-TextRaw $runRed.GateLog
Check 'dryrun-p0-red-terminal' ($null -ne $stR -and $stR.terminal -eq $true -and [int]$stR.rc -eq 2) ('rc=' + $(if ($stR) { [string]$stR.rc } else { 'null' }))
Check 'dryrun-p0-red-lines' ($gateR -match 'OP_RUN_PREFLIGHT p0_rest_rc=2 expected_db=0 expected_db_r=1000' -and $gateR -match 'PREP_INVALID op_run_preflight_p0_red' -and $gateR -match 'QUIET_RESET reason=op_run_preflight_p0_red') ''
Check 'dryrun-p0-red-quiet-reset-file' ((Read-TextRaw $runRed.QuietPath) -like 'RESET:op_run_preflight_p0_red:*') ((Read-TextRaw $runRed.QuietPath))
Stop-StubWatchdog -Run $runRed

$runPause = New-TestRun -Name 'dryrun-cold-pause' -ColdStub $stubColdPause
$spawnP = Start-OpRunHostDetached -HostScript $hostScript -ConfigPath $runPause.ConfigPath -WorkingDirectory $tmpRoot -ImmediateExitMs 200
$stP = $null
if ($spawnP.Ok) { $stP = Wait-HostTerminal -Run $runPause -TimeoutSec 20 }
$gateP = Read-TextRaw $runPause.GateLog
Check 'dryrun-cold-pause-terminal' ($null -ne $stP -and $stP.terminal -eq $true -and [int]$stP.rc -eq 3) ('rc=' + $(if ($stP) { [string]$stP.rc } else { 'null' }))
Check 'dryrun-cold-pause-lines' ($gateP -match 'OP_RUN_PREFLIGHT cold_rc=3' -and $gateP -match 'OP_RUN_PAUSED COLD_MARGIN_LOW') ''
Stop-StubWatchdog -Run $runPause

$runRel = New-TestRun -Name 'dryrun-cold-release' -ColdStub $stubColdPause -ColdReleaseText 'Leader release text'
$spawnRel = Start-OpRunHostDetached -HostScript $hostScript -ConfigPath $runRel.ConfigPath -WorkingDirectory $tmpRoot -ImmediateExitMs 200
$stRel = $null
if ($spawnRel.Ok) { $stRel = Wait-HostTerminal -Run $runRel -TimeoutSec 30 }
$gateRel = Read-TextRaw $runRel.GateLog
Check 'dryrun-cold-release-continues' ($null -ne $stRel -and $stRel.terminal -eq $true -and [int]$stRel.rc -eq 0 -and $gateRel -match 'COLD_MARGIN_LOW_RELEASE source=Leader text=Leader release text') ''
Stop-StubWatchdog -Run $runRel

$runLgRed = New-TestRun -Name 'dryrun-load-gate-exit3'
$env:OPRUN_STUB_LOAD_GATE_SLEEP_MS = '500'
$env:OPRUN_STUB_LOAD_GATE_EXIT = '3'
$env:OPRUN_STUB_LOAD_GATE_VERDICT = 'RED'
$lgRedProc = Start-Process pwsh -ArgumentList @('-NoProfile','-File',$hostScript,'-Config',$runLgRed.ConfigPath) -WindowStyle Hidden -PassThru
$null = $lgRedProc.Handle
$lgRedProc.WaitForExit()
$hostExit3 = $lgRedProc.ExitCode
Remove-Item Env:OPRUN_STUB_LOAD_GATE_EXIT -ErrorAction SilentlyContinue
Remove-Item Env:OPRUN_STUB_LOAD_GATE_VERDICT -ErrorAction SilentlyContinue
$env:OPRUN_STUB_LOAD_GATE_SLEEP_MS = '1200'
$stLgR = Read-OpRunJsonFile -Path $runLgRed.StatusPath
$gateLgR = Read-TextRaw $runLgRed.GateLog
$lgRBytes = @()
if (Test-Path -LiteralPath (Join-Path $runLgRed.Td 'load_gate.exit') -PathType Leaf) { $lgRBytes = [System.IO.File]::ReadAllBytes((Join-Path $runLgRed.Td 'load_gate.exit')) }
Check 'dryrun-load-gate-exit3-terminal' ($null -ne $stLgR -and $stLgR.terminal -eq $true -and [int]$stLgR.rc -eq 3 -and [int]$stLgR.load_gate_exit_code -eq 3 -and [string]$stLgR.verdict -eq 'RED' -and $hostExit3 -eq 3) ('status=' + $(if ($stLgR) { ($stLgR | ConvertTo-Json -Compress -Depth 4) } else { 'null' }) + ' hostExit=' + $hostExit3)
Check 'dryrun-load-gate-exit3-evidence' ((Bytes-Hex $lgRBytes) -eq '330d0a' -and $gateLgR -match '(?m)^LOAD_GATE_END rc=3 verdict=RED t=' -and $gateLgR -match '(?m)^TIER1000_RUN_SCRIPT_DONE rc=3 verdict=RED' -and $gateLgR -match 'RUN_HOST_END host_pid=.* rc=3 verdict=RED' -and @(Get-ChildItem -LiteralPath $runLgRed.Td -Filter 'load_gate.exit.tmp*' -ErrorAction SilentlyContinue).Count -eq 0) ('hex=' + (Bytes-Hex $lgRBytes) + ' hostExit=' + $hostExit3)
Stop-StubWatchdog -Run $runLgRed

# ---- 6. watchdog sha red before start / stack ----
$runWsha = New-TestRun -Name 'dryrun-watchdog-sha-red' -WatchdogSha '0000000000000000000000000000000000000000000000000000000000000000'
$spawnW = Start-OpRunHostDetached -HostScript $hostScript -ConfigPath $runWsha.ConfigPath -WorkingDirectory $tmpRoot -ImmediateExitMs 200
$stW = $null
if ($spawnW.Ok) { $stW = Wait-HostTerminal -Run $runWsha -TimeoutSec 20 }
$gateW = Read-TextRaw $runWsha.GateLog
Check 'watchdog-sha-red' ($null -ne $stW -and $stW.terminal -eq $true -and [int]$stW.rc -eq 2 -and $gateW -match 'WATCHDOG_SHA_RED' -and $gateW -notmatch 'WATCHDOG_START' -and $gateW -notmatch 'STACK_START') ''
Stop-StubWatchdog -Run $runWsha

# ---- 6b. stack-red after watchdog started => terminal needs_closeout=true; Recover after stop clears ----
$runSr = New-TestRun -Name 'dryrun-stack-red' -StartStub $stubStartRed
$spawnSr = Start-OpRunHostDetached -HostScript $hostScript -ConfigPath $runSr.ConfigPath -WorkingDirectory $tmpRoot -ImmediateExitMs 200
$stSr = $null
if ($spawnSr.Ok) { $stSr = Wait-HostTerminal -Run $runSr -TimeoutSec 20 }
$lockSr = Read-OpRunJsonFile -Path $runSr.LockPath
Check 'stack-red-terminal-needs-closeout' ($null -ne $stSr -and $stSr.terminal -eq $true -and [int]$stSr.rc -eq 3 -and $stSr.needs_closeout -eq $true -and $lockSr.released -eq $true -and $lockSr.needs_closeout -eq $true) ('status=' + $(if ($stSr) { ($stSr | ConvertTo-Json -Compress -Depth 4) } else { 'null' }))
Stop-StubWatchdog -Run $runSr
$recSrOut = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $runSr.Out 2>&1
$recSrRc = $LASTEXITCODE
$lockSr2 = Read-OpRunJsonFile -Path $runSr.LockPath
$stSr2 = Read-OpRunJsonFile -Path $runSr.StatusPath
Check 'stack-red-recover-clears-needs-closeout' ($recSrRc -eq 0 -and $lockSr2.needs_closeout -eq $false -and $stSr2.needs_closeout -eq $false -and (Read-TextRaw $runSr.GateLog) -match 'RECOVER_RECHECK_CLEAR') ('rc=' + $recSrRc)
$lkSrNew = Initialize-OpRunLock -Td $runSr.Td -AttemptId ('stackred-new-' + (Get-Date).ToString('HHmmssfff')) -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
Check 'stack-red-after-clear-new-attempt-allowed' ([bool]$lkSrNew.Ok) ('code=' + [string]$lkSrNew.Code)

# ---- 7. parent tree kill while host in load_gate ----
$runKill = New-TestRun -Name 'dryrun-parent-kill'
$env:OPRUN_STUB_LOAD_GATE_SLEEP_MS = '4000'
$outer = Join-Path $tmpRoot 'outer-parent.ps1'
$outerPidFile = Join-Path $tmpRoot 'outer-host.pid'
Write-TestFile $outer @'
param([string]$Lib, [string]$HostScript, [string]$ConfigPath, [string]$WorkingDirectory, [string]$PidFile)
. $Lib
$r = Start-OpRunHostDetached -HostScript $HostScript -ConfigPath $ConfigPath -WorkingDirectory $WorkingDirectory
Set-Content -LiteralPath $PidFile -Value ([string]$r.Pid) -Encoding ASCII
if ($r.Ok) { Start-Sleep -Seconds 60 }
exit 0
'@
$outerProc = Start-Process pwsh -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$outer,'-Lib',$lib,'-HostScript',$hostScript,'-ConfigPath',$runKill.ConfigPath,'-WorkingDirectory',$tmpRoot,'-PidFile',$outerPidFile) -WindowStyle Hidden -PassThru
$pidFileSeen = Wait-Condition -Condition { Test-Path -LiteralPath $outerPidFile -PathType Leaf } -TimeoutSec 20
$hostPidK = 0
if ($pidFileSeen) { try { $hostPidK = [int]((Get-Content -LiteralPath $outerPidFile -Raw).Trim()) } catch { $hostPidK = 0 } }
Check 'parent-kill-host-spawned' ($hostPidK -gt 0) ('hostPid=' + $hostPidK)
$reachedLg = Wait-Condition -Condition { $s = Read-OpRunJsonFile -Path $runKill.StatusPath; ($null -ne $s -and [string]$s.attempt_id -eq $runKill.Attempt -and [string]$s.state -eq 'load_gate_started') } -TimeoutSec 20
Check 'parent-kill-reached-load-gate' $reachedLg ''
if ($outerProc -and -not $outerProc.HasExited) {
    & taskkill /T /F /PID $outerProc.Id 2>&1 | Out-Null
    Start-Sleep -Milliseconds 500
}
$outerDead = ($null -eq (Get-Process -Id $outerProc.Id -ErrorAction SilentlyContinue))
Check 'parent-kill-outer-dead' $outerDead ('outerPid=' + $outerProc.Id)
$stK = Wait-HostTerminal -Run $runKill -TimeoutSec 30
Check 'parent-kill-host-completed' ($null -ne $stK -and $stK.terminal -eq $true -and [int]$stK.rc -eq 0 -and [string]$stK.verdict -eq 'GREEN') ('status=' + $(if ($stK) { ($stK | ConvertTo-Json -Compress -Depth 4) } else { 'null' }))
$gateK = Read-TextRaw $runKill.GateLog
$gateKLines = @($gateK -split "`r?`n")
$hasEndK = (@($gateKLines | Where-Object { $_ -match '^LOAD_GATE_END rc=0 verdict=GREEN t=' })).Count -ge 1
$hasTierK = (@($gateKLines | Where-Object { $_ -eq 'TIER1000_RUN_SCRIPT_DONE rc=0 verdict=GREEN' })).Count -ge 1
$hasHostEndK = (@($gateKLines | Where-Object { $_ -like 'RUN_HOST_END host_pid=*' })).Count -ge 1
Check 'parent-kill-lines-persisted' ($hasEndK -and $hasTierK -and $hasHostEndK) ('end=' + $hasEndK + ' tier=' + $hasTierK + ' hostend=' + $hasHostEndK)
$exitKBytes = @()
if (Test-Path -LiteralPath (Join-Path $runKill.Td 'load_gate.exit') -PathType Leaf) { $exitKBytes = [System.IO.File]::ReadAllBytes((Join-Path $runKill.Td 'load_gate.exit')) }
Check 'parent-kill-exit-bytes' ((Bytes-Hex $exitKBytes) -eq '300d0a') ('hex=' + (Bytes-Hex $exitKBytes))
Stop-StubWatchdog -Run $runKill

# ---- 7b. job object KILL_ON_JOB_CLOSE: job-holder exits/closes job; WMI host survives ----
$jobCs = Join-Path $tmpRoot 'jobprobe.cs'
Write-TestFile $jobCs @'
using System;
using System.Runtime.InteropServices;
public static class JobProbe {
    [StructLayout(LayoutKind.Sequential)] public struct IO_COUNTERS { public ulong ReadOperationCount; public ulong WriteOperationCount; public ulong OtherOperationCount; public ulong ReadTransferCount; public ulong WriteTransferCount; public ulong OtherTransferCount; }
    [StructLayout(LayoutKind.Sequential)] public struct JOBOBJECT_BASIC_LIMIT_INFORMATION { public long PerProcessUserTimeLimit; public long PerJobUserTimeLimit; public uint LimitFlags; public UIntPtr MinimumWorkingSetSize; public UIntPtr MaximumWorkingSetSize; public uint ActiveProcessLimit; public UIntPtr Affinity; public uint PriorityClass; public uint SchedulingClass; }
    [StructLayout(LayoutKind.Sequential)] public struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION { public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation; public IO_COUNTERS IoInfo; public UIntPtr ProcessMemoryLimit; public UIntPtr JobMemoryLimit; public UIntPtr PeakProcessMemoryUsed; public UIntPtr PeakJobMemoryUsed; }
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateJobObject(IntPtr lpJobAttributes, string lpName);
    [DllImport("kernel32.dll")] static extern bool SetInformationJobObject(IntPtr hJob, int infoType, IntPtr lpJobObjectInfo, uint cbJobObjectInfoLength);
    [DllImport("kernel32.dll")] static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
    static IntPtr job = IntPtr.Zero;
    public static string AssignSelfKillOnClose() {
        job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) return "CreateJobObject failed " + Marshal.GetLastWin32Error();
        var info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        info.BasicLimitInformation.LimitFlags = 0x2000;
        int len = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
        IntPtr ptr = Marshal.AllocHGlobal(len);
        try {
            Marshal.StructureToPtr(info, ptr, false);
            if (!SetInformationJobObject(job, 9, ptr, (uint)len)) return "SetInformationJobObject failed " + Marshal.GetLastWin32Error();
        } finally { Marshal.FreeHGlobal(ptr); }
        if (!AssignProcessToJobObject(job, GetCurrentProcess())) return "AssignProcessToJobObject failed " + Marshal.GetLastWin32Error();
        return "OK";
    }
}
'@
$runJob = New-TestRun -Name 'dryrun-job-kill'
$env:OPRUN_STUB_LOAD_GATE_SLEEP_MS = '2500'
$outerJob = Join-Path $tmpRoot 'outer-job-parent.ps1'
$outerJobPidFile = Join-Path $tmpRoot 'outer-job-host.pid'
$outerJobResult = Join-Path $tmpRoot 'outer-job-result.txt'
Write-TestFile $outerJob @'
param([string]$JobCs, [string]$Lib, [string]$HostScript, [string]$ConfigPath, [string]$WorkingDirectory, [string]$PidFile, [string]$ResultFile)
Add-Type -Path $JobCs
$jr = [JobProbe]::AssignSelfKillOnClose()
Set-Content -LiteralPath $ResultFile -Value $jr -Encoding ASCII
if ($jr -ne 'OK') { exit 4 }
. $Lib
$r = Start-OpRunHostDetached -HostScript $HostScript -ConfigPath $ConfigPath -WorkingDirectory $WorkingDirectory
Set-Content -LiteralPath $PidFile -Value ([string]$r.Pid) -Encoding ASCII
exit 0
'@
$outerJobProc = Start-Process pwsh -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$outerJob,'-JobCs',$jobCs,'-Lib',$lib,'-HostScript',$hostScript,'-ConfigPath',$runJob.ConfigPath,'-WorkingDirectory',$tmpRoot,'-PidFile',$outerJobPidFile,'-ResultFile',$outerJobResult) -WindowStyle Hidden -PassThru
$outerJobDone = Wait-Condition -Condition { $outerJobProc.HasExited } -TimeoutSec 20
$jobAssign = ''
if (Test-Path -LiteralPath $outerJobResult -PathType Leaf) { $jobAssign = (Read-TextRaw $outerJobResult).Trim() }
Check 'job-kill-assign-self-ok' ($outerJobDone -and $jobAssign -eq 'OK') ('done=' + $outerJobDone + ' result=' + $jobAssign)
$stJob = Wait-HostTerminal -Run $runJob -TimeoutSec 30
Check 'job-kill-host-survives-terminal' ($null -ne $stJob -and $stJob.terminal -eq $true -and [int]$stJob.rc -eq 0 -and [string]$stJob.verdict -eq 'GREEN') ('status=' + $(if ($stJob) { ($stJob | ConvertTo-Json -Compress -Depth 4) } else { 'null' }))
$gateJob = Read-TextRaw $runJob.GateLog
Check 'job-kill-lines-persisted' ($gateJob -match '(?m)^LOAD_GATE_END rc=0 verdict=GREEN t=' -and $gateJob -match 'TIER1000_RUN_SCRIPT_DONE rc=0 verdict=GREEN') ''
Stop-StubWatchdog -Run $runJob

# ---- 8. host killed after watchdog started: watchdog stub still alive; Recover unobservable ----
$runHk = New-TestRun -Name 'dryrun-host-kill'
$env:OPRUN_STUB_LOAD_GATE_SLEEP_MS = '3500'
$spawnHk = Start-OpRunHostDetached -HostScript $hostScript -ConfigPath $runHk.ConfigPath -WorkingDirectory $tmpRoot -ImmediateExitMs 200
$reachedLg2 = Wait-Condition -Condition { $s = Read-OpRunJsonFile -Path $runHk.StatusPath; ($null -ne $s -and [string]$s.attempt_id -eq $runHk.Attempt -and [string]$s.state -eq 'load_gate_started') } -TimeoutSec 20
Check 'host-kill-reached-load-gate' $reachedLg2 ''
$wpidFileHk = Join-Path $runHk.Td 'watchdog.stub.pid'
$wpidHk = 0
if (Test-Path -LiteralPath $wpidFileHk -PathType Leaf) { try { $wpidHk = [int]((Get-Content -LiteralPath $wpidFileHk -Raw).Trim()) } catch { $wpidHk = 0 } }
if ($spawnHk.Ok) { Stop-PidIfAlive -ProcessId ([int]$spawnHk.Pid) }
Start-Sleep -Milliseconds 400
$wAliveAfterHostKill = ($wpidHk -gt 0 -and $null -ne (Get-Process -Id $wpidHk -ErrorAction SilentlyContinue))
Check 'host-kill-watchdog-still-running' $wAliveAfterHostKill ('watchdogPid=' + $wpidHk)
$stopHk = Join-Path $runHk.Td 'watch.stop'
Set-Content -LiteralPath $stopHk -Value (Get-Date).ToString('o') -Encoding ASCII
$sw = [System.Diagnostics.Stopwatch]::StartNew()
while ($sw.Elapsed.TotalSeconds -lt 5) { if ($wpidHk -le 0 -or $null -eq (Get-Process -Id $wpidHk -ErrorAction SilentlyContinue)) { break }; Start-Sleep -Milliseconds 100 }
if ($wpidHk -gt 0 -and $null -ne (Get-Process -Id $wpidHk -ErrorAction SilentlyContinue)) { Stop-PidIfAlive -ProcessId $wpidHk }
$recHkOut = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $runHk.Out 2>&1
$recHkRc = $LASTEXITCODE
$gateHk = Read-TextRaw $runHk.GateLog
$stHk = Read-OpRunJsonFile -Path $runHk.StatusPath
$lockHk = Read-OpRunJsonFile -Path $runHk.LockPath
Check 'host-kill-recover-unobservable' ($recHkRc -eq 0 -and $gateHk -match 'RECOVERED_AFTER_HOST_LOSS .*exit_code=unobservable' -and -not (Test-Path -LiteralPath (Join-Path $runHk.Td 'load_gate.exit')) -and $stHk.recovered -eq $true -and $stHk.terminal -eq $false -and $lockHk.released_by -eq 'recover' -and $lockHk.released -eq $true) ('rc=' + $recHkRc + ' out=' + (($recHkOut | ForEach-Object { [string]$_ }) -join ' '))

# ---- 9. lock state machine tests ----
$lockRoot = Join-Path $tmpRoot 'lock-tests'
[void](New-Item -ItemType Directory -Force -Path $lockRoot)
$lkRes1 = Initialize-OpRunLock -Td $lockRoot -AttemptId 'att-a' -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
Check 'lock-create-ok' ([bool]$lkRes1.Ok) ([string]$lkRes1.Code)
$lkRes2 = Initialize-OpRunLock -Td $lockRoot -AttemptId 'att-b' -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
Check 'lock-busy-refused' ((-not [bool]$lkRes2.Ok) -and [string]$lkRes2.Code -eq 'OPRUN_LAUNCH_BUSY') ('code=' + [string]$lkRes2.Code)
# released lock archives old lock/status and allows new attempt
$lockT = ConvertTo-OpRunMap (Read-OpRunJsonFile -Path (Join-Path $lockRoot 'run-host.lock'))
$lockT['released'] = $true; $lockT['state'] = 'terminal'; $lockT['released_by'] = 'host'; $lockT['released_at'] = Get-OpRunNowIso
Write-OpRunJsonFileAtomic -Path (Join-Path $lockRoot 'run-host.lock') -Object $lockT
Write-TestFile (Join-Path $lockRoot 'run-host.status.json') '{"attempt_id":"att-a","terminal":true}'
$lkRes3 = Initialize-OpRunLock -Td $lockRoot -AttemptId 'att-c' -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
Check 'lock-released-archive-new' ([bool]$lkRes3.Ok -and (Test-Path -LiteralPath $lkRes3.ArchiveLock -PathType Leaf) -and (Test-Path -LiteralPath $lkRes3.ArchiveStatus -PathType Leaf)) ('code=' + [string]$lkRes3.Code)
# stale lock
$staleDir = Join-Path $tmpRoot 'lock-stale'
[void](New-Item -ItemType Directory -Force -Path $staleDir)
Write-OpRunJsonFileAtomic -Path (Join-Path $staleDir 'run-host.lock') -Object ([ordered]@{
    schema = 'tier1000-oprun-lock/1'; attempt_id = 'stale-1'; launcher_pid = 999998; launcher_started_at = ''; host_pid = 999999; host_started_at = ''; state = 'running'; released = $false; released_at = ''; released_by = ''; recovered = $false; needs_closeout = $false; updated_at = (Get-OpRunNowIso)
})
$lkStale = Initialize-OpRunLock -Td $staleDir -AttemptId 'stale-2' -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
Check 'lock-stale-refused' ((-not [bool]$lkStale.Ok) -and [string]$lkStale.Code -eq 'OPRUN_LAUNCH_STALE_LOCK') ('code=' + [string]$lkStale.Code)
# corrupt lock
$corruptDir = Join-Path $tmpRoot 'lock-corrupt'
[void](New-Item -ItemType Directory -Force -Path $corruptDir)
Write-TestFile (Join-Path $corruptDir 'run-host.lock') 'not-json'
$lkCorrupt = Initialize-OpRunLock -Td $corruptDir -AttemptId 'corrupt-2' -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
Check 'lock-corrupt-refused' ((-not [bool]$lkCorrupt.Ok) -and [string]$lkCorrupt.Code -eq 'OPRUN_LAUNCH_LOCK_CORRUPT') ('code=' + [string]$lkCorrupt.Code)
# needs_closeout lock
$ncDir = Join-Path $tmpRoot 'lock-needs-closeout'
[void](New-Item -ItemType Directory -Force -Path $ncDir)
Write-OpRunJsonFileAtomic -Path (Join-Path $ncDir 'run-host.lock') -Object ([ordered]@{
    schema = 'tier1000-oprun-lock/1'; attempt_id = 'nc-1'; launcher_pid = 0; launcher_started_at = ''; host_pid = 999999; host_started_at = ''; state = 'recovered'; released = $true; released_at = (Get-OpRunNowIso); released_by = 'recover'; recovered = $true; needs_closeout = $true; updated_at = (Get-OpRunNowIso)
})
$lkNc = Initialize-OpRunLock -Td $ncDir -AttemptId 'nc-2' -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
Check 'lock-needs-closeout-refused' ((-not [bool]$lkNc.Ok) -and [string]$lkNc.Code -eq 'OPRUN_LAUNCH_NEEDS_CLOSEOUT') ('code=' + [string]$lkNc.Code)

$curIso = Get-OpRunProcessStartIso -ProcessId $PID
Check 'pid-start-match-current' (Test-OpRunPidMatchesStart -ProcessId $PID -StartIso $curIso) ('iso=' + $curIso)
Check 'pid-start-mismatch-old' (-not (Test-OpRunPidMatchesStart -ProcessId $PID -StartIso ((Get-Date).AddHours(-2).ToString('o')))) ''

# ---- 10. launcher pre-lock failures (no gate.log writes) ----
$lpOut1 = Join-Path $tmpRoot 'launcher-no-quiet'
[void](New-Item -ItemType Directory -Force -Path $lpOut1)
& pwsh -NoProfile -ExecutionPolicy Bypass -File $launcher -Out $lpOut1 -GoConfirmed 2>&1 | Out-Null
$lpRc1 = $LASTEXITCODE
Check 'launcher-quiet-missing-exit4-no-gate' ($lpRc1 -eq 4 -and -not (Test-Path -LiteralPath (Join-Path $lpOut1 'gate.log'))) ('rc=' + $lpRc1)
$lpOut2 = Join-Path $tmpRoot 'launcher-no-go'
[void](New-Item -ItemType Directory -Force -Path $lpOut2)
Write-TestFile (Join-Path $lpOut2 'quiet-since.txt') ((Get-Date).AddMinutes(-10).ToString('o'))
& pwsh -NoProfile -ExecutionPolicy Bypass -File $launcher -Out $lpOut2 2>&1 | Out-Null
$lpRc2 = $LASTEXITCODE
Check 'launcher-go-missing-exit5-no-gate' ($lpRc2 -eq 5 -and -not (Test-Path -LiteralPath (Join-Path $lpOut2 'gate.log'))) ('rc=' + $lpRc2)
# launcher env unexpected after lock -> reset quiet, launcher_red/released
$lpOut3 = Join-Path $tmpRoot 'launcher-env-unexpected'
[void](New-Item -ItemType Directory -Force -Path $lpOut3)
Write-TestFile (Join-Path $lpOut3 'quiet-since.txt') ((Get-Date).AddMinutes(-10).ToString('o'))
$env:MIR2_FOO = '1'
& pwsh -NoProfile -ExecutionPolicy Bypass -File $launcher -Out $lpOut3 -GoConfirmed 2>&1 | Out-Null
$lpRc3 = $LASTEXITCODE
Remove-Item Env:MIR2_FOO -ErrorAction SilentlyContinue
$lpGate3 = Read-TextRaw (Join-Path $lpOut3 'gate.log')
$lpSt3 = Read-OpRunJsonFile -Path (Join-Path $lpOut3 'tier1000\run-host.status.json')
$lpLk3 = Read-OpRunJsonFile -Path (Join-Path $lpOut3 'tier1000\run-host.lock')
$lpGate3Lines = @($lpGate3 -split "`r?`n")
$envResetCount = (@($lpGate3Lines | Where-Object { $_ -match '^QUIET_RESET reason=op_run_env_unexpected ' })).Count
$launchResetCount = (@($lpGate3Lines | Where-Object { $_ -match '^QUIET_RESET reason=op_run_launch_red ' })).Count
$lpQuiet3 = Read-TextRaw (Join-Path $lpOut3 'quiet-since.txt')
Check 'launcher-env-unexpected-reset-red' ($lpRc3 -eq 2 -and $lpGate3 -match 'RUN_HOST_LOCK' -and $envResetCount -eq 1 -and $launchResetCount -eq 0 -and $lpQuiet3 -match '^RESET:op_run_env_unexpected:' -and $lpGate3 -match 'RUN_RED env_unexpected' -and $lpSt3.state -eq 'launcher_red' -and $lpSt3.terminal -eq $true -and $lpLk3.released -eq $true -and $lpLk3.released_by -eq 'launcher') ('rc=' + $lpRc3 + ' envReset=' + $envResetCount + ' launchReset=' + $launchResetCount + ' quiet=' + $lpQuiet3.Trim())

# launcher WMI launch-red path (temp copy without host script => missing host -> OPRUN_LAUNCH_RED)
$lpDir4 = Join-Path $tmpRoot 'launcher-red-copy'
[void](New-Item -ItemType Directory -Force -Path $lpDir4)
Copy-Item -LiteralPath $launcher -Destination (Join-Path $lpDir4 'op-run.ps1')
Copy-Item -LiteralPath $lib -Destination (Join-Path $lpDir4 'tier1000-master-oprun-hostlib.ps1')
$lpOut4 = Join-Path $tmpRoot 'launcher-launch-red'
[void](New-Item -ItemType Directory -Force -Path $lpOut4)
Write-TestFile (Join-Path $lpOut4 'quiet-since.txt') ((Get-Date).AddMinutes(-10).ToString('o'))
& pwsh -NoProfile -ExecutionPolicy Bypass -File (Join-Path $lpDir4 'op-run.ps1') -Out $lpOut4 -GoConfirmed 2>&1 | Out-Null
$lpRc4 = $LASTEXITCODE
$lpGate4 = Read-TextRaw (Join-Path $lpOut4 'gate.log')
$lpSt4 = Read-OpRunJsonFile -Path (Join-Path $lpOut4 'tier1000\run-host.status.json')
$lpLk4 = Read-OpRunJsonFile -Path (Join-Path $lpOut4 'tier1000\run-host.lock')
Check 'launcher-launch-red-reset-released' ($lpRc4 -eq 2 -and $lpGate4 -match 'OPRUN_LAUNCH_RED' -and $lpGate4 -match 'QUIET_RESET reason=op_run_launch_red' -and $lpSt4.state -eq 'launcher_red' -and $lpSt4.terminal -eq $true -and $lpLk4.released -eq $true -and $lpLk4.released_by -eq 'launcher') ('rc=' + $lpRc4)
# launcher stale lock refused before any gate write
$lpOut5 = Join-Path $tmpRoot 'launcher-stale-lock'
$lpTd5 = Join-Path $lpOut5 'tier1000'
[void](New-Item -ItemType Directory -Force -Path $lpOut5, $lpTd5)
Write-TestFile (Join-Path $lpOut5 'quiet-since.txt') ((Get-Date).AddMinutes(-10).ToString('o'))
Write-OpRunJsonFileAtomic -Path (Join-Path $lpTd5 'run-host.lock') -Object ([ordered]@{ schema = 'tier1000-oprun-lock/1'; attempt_id = 'stale-l'; launcher_pid = 0; launcher_started_at = ''; host_pid = 999999; host_started_at = ''; state = 'running'; released = $false; released_at = ''; released_by = ''; recovered = $false; needs_closeout = $false; updated_at = (Get-OpRunNowIso) })
& pwsh -NoProfile -ExecutionPolicy Bypass -File $launcher -Out $lpOut5 -GoConfirmed 2>&1 | Out-Null
$lpRc5 = $LASTEXITCODE
Check 'launcher-stale-lock-exit4-no-gate' ($lpRc5 -eq 4 -and -not (Test-Path -LiteralPath (Join-Path $lpOut5 'gate.log'))) ('rc=' + $lpRc5)

# concurrent Initialize lock via two OS processes (named mutex guard)
$concTd = Join-Path $tmpRoot 'lock-concurrent'
[void](New-Item -ItemType Directory -Force -Path $concTd)
$concScript = Join-Path $tmpRoot 'init-lock-child.ps1'
Write-TestFile $concScript @'
param([string]$Lib, [string]$Td, [string]$Attempt, [string]$OutFile)
. $Lib
$r = Initialize-OpRunLock -Td $Td -AttemptId $Attempt -LauncherPid $PID -LauncherStartIso (Get-OpRunProcessStartIso -ProcessId $PID)
$o = [ordered]@{ ok = [bool]$r.Ok; code = [string]$r.Code; attempt = $Attempt }
[System.IO.File]::WriteAllText($OutFile, ($o | ConvertTo-Json -Compress), (New-Object System.Text.UTF8Encoding($false)))
Start-Sleep -Seconds 2
exit 0
'@
$cOutA = Join-Path $tmpRoot 'conc-a.json'; $cOutB = Join-Path $tmpRoot 'conc-b.json'
$cA = Start-Process pwsh -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$concScript,'-Lib',$lib,'-Td',$concTd,'-Attempt','conc-a','-OutFile',$cOutA) -WindowStyle Hidden -PassThru
$cB = Start-Process pwsh -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$concScript,'-Lib',$lib,'-Td',$concTd,'-Attempt','conc-b','-OutFile',$cOutB) -WindowStyle Hidden -PassThru
$cA.WaitForExit(); $cB.WaitForExit()
$rA = Read-OpRunJsonFile -Path $cOutA; $rB = Read-OpRunJsonFile -Path $cOutB
$lockC = Read-OpRunJsonFile -Path (Join-Path $concTd 'run-host.lock')
$okCount = @(@($rA, $rB) | Where-Object { $null -ne $_ -and $_.ok -eq $true }).Count
$winAttempt = ''
if ($null -ne $rA -and $rA.ok -eq $true) { $winAttempt = 'conc-a' } elseif ($null -ne $rB -and $rB.ok -eq $true) { $winAttempt = 'conc-b' }
Check 'lock-concurrent-one-winner' ($okCount -eq 1 -and $null -ne $lockC -and [string]$lockC.attempt_id -eq $winAttempt) ('ok=' + $okCount + ' lock=' + [string]$lockC.attempt_id + ' win=' + $winAttempt + ' A=' + ($rA | ConvertTo-Json -Compress) + ' B=' + ($rB | ConvertTo-Json -Compress))
# concurrent Initialize over released old lock (archive race)
$concTd2 = Join-Path $tmpRoot 'lock-concurrent-released'
[void](New-Item -ItemType Directory -Force -Path $concTd2)
Write-OpRunJsonFileAtomic -Path (Join-Path $concTd2 'run-host.lock') -Object ([ordered]@{ schema = 'tier1000-oprun-lock/1'; attempt_id = 'old-released'; launcher_pid = 0; launcher_started_at = ''; host_pid = 999999; host_started_at = ''; state = 'terminal'; released = $true; released_at = (Get-OpRunNowIso); released_by = 'host'; recovered = $false; needs_closeout = $false; updated_at = (Get-OpRunNowIso) })
Write-TestFile (Join-Path $concTd2 'run-host.status.json') '{"attempt_id":"old-released","terminal":true}'
$c2OutA = Join-Path $tmpRoot 'conc2-a.json'; $c2OutB = Join-Path $tmpRoot 'conc2-b.json'
$c2A = Start-Process pwsh -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$concScript,'-Lib',$lib,'-Td',$concTd2,'-Attempt','conc2-a','-OutFile',$c2OutA) -WindowStyle Hidden -PassThru
$c2B = Start-Process pwsh -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File',$concScript,'-Lib',$lib,'-Td',$concTd2,'-Attempt','conc2-b','-OutFile',$c2OutB) -WindowStyle Hidden -PassThru
$c2A.WaitForExit(); $c2B.WaitForExit()
$r2A = Read-OpRunJsonFile -Path $c2OutA; $r2B = Read-OpRunJsonFile -Path $c2OutB
$lockC2 = Read-OpRunJsonFile -Path (Join-Path $concTd2 'run-host.lock')
$okCount2 = @(@($r2A, $r2B) | Where-Object { $null -ne $_ -and $_.ok -eq $true }).Count
$win2 = ''
if ($null -ne $r2A -and $r2A.ok -eq $true) { $win2 = 'conc2-a' } elseif ($null -ne $r2B -and $r2B.ok -eq $true) { $win2 = 'conc2-b' }
$archived2 = @(Get-ChildItem -LiteralPath $concTd2 -Filter 'run-host.lock.old-released*.json' -ErrorAction SilentlyContinue).Count
Check 'lock-concurrent-released-archive-one-winner' ($okCount2 -eq 1 -and $archived2 -ge 1 -and $null -ne $lockC2 -and [string]$lockC2.attempt_id -eq $win2) ('ok=' + $okCount2 + ' archived=' + $archived2 + ' lock=' + [string]$lockC2.attempt_id + ' win=' + $win2 + ' A=' + ($r2A | ConvertTo-Json -Compress) + ' B=' + ($r2B | ConvertTo-Json -Compress))
# Recover lock exists + config exists + status missing => launch state unobservable recovered/released
$rmOut = Join-Path $tmpRoot 'recover-missing-status'
$rmTd = Join-Path $rmOut 'tier1000'
[void](New-Item -ItemType Directory -Force -Path $rmTd)
$rmAttempt = 'rec-missing-status'
Write-OpRunJsonFileAtomic -Path (Join-Path $rmTd 'run-host.config.json') -Object ([ordered]@{ schema = 'tier1000-oprun-host-config/1'; attempt_id = $rmAttempt; out = $rmOut })
Write-OpRunJsonFileAtomic -Path (Join-Path $rmTd 'run-host.lock') -Object ([ordered]@{ schema = 'tier1000-oprun-lock/1'; attempt_id = $rmAttempt; launcher_pid = 0; launcher_started_at = ''; host_pid = 999999; host_started_at = ''; state = 'launching'; released = $false; released_at = ''; released_by = ''; recovered = $false; needs_closeout = $false; updated_at = (Get-OpRunNowIso) })
$rmOutText = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $rmOut 2>&1
$rmRc = $LASTEXITCODE
$rmGate = Read-TextRaw (Join-Path $rmOut 'gate.log')
$rmStatus = Read-OpRunJsonFile -Path (Join-Path $rmTd 'run-host.status.json')
$rmLock = Read-OpRunJsonFile -Path (Join-Path $rmTd 'run-host.lock')
Check 'recover-missing-status-launching-released' ($rmRc -eq 0 -and $rmGate -match 'RECOVERED_AFTER_HOST_LOSS .*state=launching .*exit_code=unobservable' -and -not (Test-Path -LiteralPath (Join-Path $rmTd 'load_gate.exit')) -and $null -ne $rmStatus -and $rmStatus.recovered -eq $true -and $rmStatus.terminal -eq $false -and $rmLock.released -eq $true -and $rmLock.released_by -eq 'recover') ('rc=' + $rmRc + ' out=' + (($rmOutText | ForEach-Object { [string]$_ }) -join ' '))

# ---- 11. Recover matrix (unobservable / backfill / mismatch / attempt mismatch / needs_closeout) ----
function New-RecoverCase {
    param([string]$Name, [bool]$Observable, $StatusRc, [string]$ExistingExitText = 'NONE')
    $out = Join-Path $tmpRoot ('recover-' + $Name)
    $td = Join-Path $out 'tier1000'
    [void](New-Item -ItemType Directory -Force -Path $td)
    $attempt = 'rec-' + $Name
    Write-OpRunJsonFileAtomic -Path (Join-Path $td 'run-host.config.json') -Object ([ordered]@{ schema = 'tier1000-oprun-host-config/1'; attempt_id = $attempt; out = $out })
    Write-OpRunJsonFileAtomic -Path (Join-Path $td 'run-host.lock') -Object ([ordered]@{ schema = 'tier1000-oprun-lock/1'; attempt_id = $attempt; launcher_pid = 0; launcher_started_at = ''; host_pid = 999999; host_started_at = ''; state = 'running'; released = $false; released_at = ''; released_by = ''; recovered = $false; needs_closeout = $false; updated_at = (Get-OpRunNowIso) })
    Write-OpRunJsonFileAtomic -Path (Join-Path $td 'run-host.status.json') -Object ([ordered]@{ schema = 'tier1000-oprun-host-status/1'; attempt_id = $attempt; host_pid = 999999; host_ppid = 0; parent_name = ''; host_started_at = ''; state = 'load_gate_started'; updated_at = (Get-OpRunNowIso); heartbeat_at = (Get-OpRunNowIso); load_gate_pid = 999998; load_gate_started_at = ''; load_gate_exited_at = ''; load_gate_exit_code = $StatusRc; exit_code_observable = $Observable; verdict = ''; rc = $null; terminal = $false; recovered = $false; needs_closeout = $false; last_error = '' })
    if ($ExistingExitText -ne 'NONE') {
        [void](New-Item -ItemType Directory -Force -Path (Join-Path $td 'out-t1000\tier-1000'))
        [System.IO.File]::WriteAllText((Join-Path $td 'out-t1000\tier-1000\report.json'), '{"verdict":"GREEN"}', (New-Object System.Text.UTF8Encoding($false)))
        Write-TestFile (Join-Path $td 'load_gate.exit') $ExistingExitText
    }
    return [pscustomobject]@{ Out = $out; Td = $td; Attempt = $attempt; Gate = (Join-Path $out 'gate.log'); Status = (Join-Path $td 'run-host.status.json'); Lock = (Join-Path $td 'run-host.lock') }
}
$rcU = New-RecoverCase -Name 'unobservable' -Observable $false -StatusRc $null -ExistingExitText 'NONE'
$ro = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $rcU.Out 2>&1
$rrc = $LASTEXITCODE
$gU = Read-TextRaw $rcU.Gate; $sU = Read-OpRunJsonFile -Path $rcU.Status; $lU = Read-OpRunJsonFile -Path $rcU.Lock
Check 'recover-unobservable-no-exit' ($rrc -eq 0 -and $gU -match 'RECOVERED_AFTER_HOST_LOSS .*exit_code=unobservable' -and -not (Test-Path -LiteralPath (Join-Path $rcU.Td 'load_gate.exit')) -and $sU.recovered -eq $true -and $sU.terminal -eq $false -and $lU.released -eq $true -and $lU.released_by -eq 'recover' -and $lU.state -eq 'recovered') ('rc=' + $rrc)
Check 'recover-status-snapshot-kept' (Test-Path -LiteralPath (Join-Path $rcU.Td ('run-host.status.recovered.' + $rcU.Attempt + '.json')) -PathType Leaf) ''
$rcB = New-RecoverCase -Name 'backfill' -Observable $true -StatusRc 0 -ExistingExitText 'NONE'
$ro2 = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $rcB.Out 2>&1
$rrc2 = $LASTEXITCODE
$gB = Read-TextRaw $rcB.Gate
$bBytes = @()
if (Test-Path -LiteralPath (Join-Path $rcB.Td 'load_gate.exit') -PathType Leaf) { $bBytes = [System.IO.File]::ReadAllBytes((Join-Path $rcB.Td 'load_gate.exit')) }
Check 'recover-observable-backfill' ($rrc2 -eq 0 -and $gB -match 'RECOVERED_AFTER_HOST_LOSS .*action=backfill_load_gate_exit rc=0' -and (Bytes-Hex $bBytes) -eq '300d0a' -and @(Get-ChildItem -LiteralPath $rcB.Td -Filter 'load_gate.exit.tmp*' -ErrorAction SilentlyContinue).Count -eq 0) ('rc=' + $rrc2 + ' hex=' + (Bytes-Hex $bBytes))
$rcM = New-RecoverCase -Name 'mismatch' -Observable $true -StatusRc 0 -ExistingExitText "1`r`n"
$ro3 = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $rcM.Out 2>&1
$rrc3 = $LASTEXITCODE
$gM = Read-TextRaw $rcM.Gate
$mBytes = @()
if (Test-Path -LiteralPath (Join-Path $rcM.Td 'load_gate.exit') -PathType Leaf) { $mBytes = [System.IO.File]::ReadAllBytes((Join-Path $rcM.Td 'load_gate.exit')) }
Check 'recover-existing-exit-mismatch-no-overwrite' ($rrc3 -eq 0 -and $gM -match 'RECOVER_EXIT_MISMATCH' -and (Bytes-Hex $mBytes) -eq '310d0a') ('rc=' + $rrc3 + ' hex=' + (Bytes-Hex $mBytes))
$rcP = New-RecoverCase -Name 'present-unverified' -Observable $false -StatusRc $null -ExistingExitText "0`r`n"
$ro4 = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $rcP.Out 2>&1
$rrc4 = $LASTEXITCODE
$gP = Read-TextRaw $rcP.Gate
Check 'recover-present-unverified-no-overwrite' ($rrc4 -eq 0 -and $gP -match 'RECOVER_EXIT_PRESENT_UNVERIFIED' -and (Read-TextRaw (Join-Path $rcP.Td 'load_gate.exit')) -eq "0`r`n") ('rc=' + $rrc4)
# attempt mismatch: no evidence writes (gate.log must stay absent)
$rcA = New-RecoverCase -Name 'attempt-mismatch' -Observable $false -StatusRc $null -ExistingExitText 'NONE'
$cfgA = Read-OpRunJsonFile -Path (Join-Path $rcA.Td 'run-host.config.json')
$cfgAMap = ConvertTo-OpRunMap $cfgA; $cfgAMap['attempt_id'] = 'other-attempt'
Write-OpRunJsonFileAtomic -Path (Join-Path $rcA.Td 'run-host.config.json') -Object $cfgAMap
$ro5 = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $rcA.Out 2>&1
$rrc5 = $LASTEXITCODE
Check 'recover-attempt-mismatch-refused' ($rrc5 -eq 4 -and -not (Test-Path -LiteralPath $rcA.Gate)) ('rc=' + $rrc5 + ' out=' + (($ro5 | ForEach-Object { [string]$_ }) -join ' '))
# needs_closeout: live watchdog pid => recover sets true; recheck after dead clears
$rcN = New-RecoverCase -Name 'needs-closeout' -Observable $false -StatusRc $null -ExistingExitText 'NONE'
Write-TestFile (Join-Path $rcN.Td 'watchdog.pid') ([string]$PID)
$ro6 = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $rcN.Out 2>&1
$rrc6 = $LASTEXITCODE
$lN = Read-OpRunJsonFile -Path $rcN.Lock; $sN = Read-OpRunJsonFile -Path $rcN.Status
Check 'recover-needs-closeout-set' ($rrc6 -eq 0 -and $lN.needs_closeout -eq $true -and $sN.needs_closeout -eq $true) ('rc=' + $rrc6)
Write-TestFile (Join-Path $rcN.Td 'watchdog.pid') '999999'
$ro7 = & pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Recover -Out $rcN.Out 2>&1
$rrc7 = $LASTEXITCODE
$lN2 = Read-OpRunJsonFile -Path $rcN.Lock; $sN2 = Read-OpRunJsonFile -Path $rcN.Status
Check 'recover-recheck-clears-closeout' ($rrc7 -eq 0 -and $lN2.needs_closeout -eq $false -and $sN2.needs_closeout -eq $false -and (Read-TextRaw $rcN.Gate) -match 'RECOVER_RECHECK_CLEAR') ('rc=' + $rrc7)

# ---- 12. host fail-closed on lock attempt mismatch (no gate/status writes) ----
$fmOut = Join-Path $tmpRoot 'lock-mismatch-host'
$fmTd = Join-Path $fmOut 'tier1000'
[void](New-Item -ItemType Directory -Force -Path $fmTd)
Write-TestFile (Join-Path $fmOut 'quiet-since.txt') ((Get-Date).AddMinutes(-10).ToString('o'))
$fmAttempt = 'fm-' + (Get-Date).ToString('HHmmssfff')
Write-OpRunJsonFileAtomic -Path (Join-Path $fmTd 'run-host.lock') -Object ([ordered]@{ schema = 'tier1000-oprun-lock/1'; attempt_id = 'other-lock-attempt'; launcher_pid = 0; launcher_started_at = ''; host_pid = $null; host_started_at = ''; state = 'launching'; released = $false; released_at = ''; released_by = ''; recovered = $false; needs_closeout = $false; updated_at = (Get-OpRunNowIso) })
Write-OpRunJsonFileAtomic -Path (Join-Path $fmTd 'run-host.config.json') -Object ([ordered]@{ schema = 'tier1000-oprun-host-config/1'; out = $fmOut; attempt_id = $fmAttempt; go_confirmed = $true; expected_dbot_db = 0; expected_dbot_db_r = 1000; cold_margin_release_text = ''; cold_margin_release_source = 'Leader'; launcher_pid = 0; launcher_started_at = ''; scripts = [ordered]@{} })
& pwsh -NoProfile -ExecutionPolicy Bypass -File $hostScript -Config (Join-Path $fmTd 'run-host.config.json') 2>&1 | Out-Null
$fmRc = $LASTEXITCODE
Check 'host-lock-mismatch-failclosed-no-evidence' ($fmRc -eq 3 -and -not (Test-Path -LiteralPath (Join-Path $fmOut 'gate.log')) -and -not (Test-Path -LiteralPath (Join-Path $fmTd 'run-host.status.json'))) ('rc=' + $fmRc)

Write-Output ('SELFTEST_SUMMARY pass=' + $script:Pass + ' fail=' + $script:Fail + ' temp=' + $tmpRoot + ' keep=' + [bool]$KeepTemp)
if (-not $KeepTemp) {
    # best effort cleanup of temp tests (never touch repo/evidence)
    try { Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue } catch { }
}
if ($script:Fail -eq 0) { exit 0 } else { exit 1 }
