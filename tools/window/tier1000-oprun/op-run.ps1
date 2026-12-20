param(
    [string]$Out = 'E:/OPC/evidence/tier1000-master-freeze-20261221',
    [switch]$GoConfirmed,
    [int]$ExpectedDbotDb = 0,
    [int]$ExpectedDbotDbR = 1000,
    [string]$ColdMarginReleaseText = '',
    [string]$ColdMarginReleaseSource = 'Leader',
    [int]$LaunchWaitSec = 30
)
$ErrorActionPreference = 'Continue'
$lib = Join-Path $PSScriptRoot 'tier1000-master-oprun-hostlib.ps1'
if (-not (Test-Path -LiteralPath $lib -PathType Leaf)) {
    [Console]::Error.WriteLine('OPRUN_LAUNCH_RED missing hostlib: ' + $lib)
    exit 2
}
. $lib

function Fail-PreLock {
    param([string]$Code, [string]$Message, [int]$Rc)
    [Console]::Error.WriteLine($Code + ' ' + $Message)
    exit $Rc
}

function Complete-LauncherRed {
    param([string]$Code, [string]$Message, [int]$Rc, [int]$HostPid, [bool]$ResetQuiet = $true)
    try { Add-OpRunGateLine -Out $outFull -Line ('OPRUN_LAUNCH_RED code=' + $Code + ' host_pid=' + $HostPid + ' msg=' + ($Message -replace "[\r\n]+", ' ') + ' t=' + (Get-OpRunNowIso)) } catch { }
    if ($ResetQuiet) { try { Reset-OpRunQuietState -Out $outFull -Reason 'op_run_launch_red' } catch { } }
    $now = Get-OpRunNowIso
    $status = [ordered]@{
        schema = 'tier1000-oprun-host-status/1'
        attempt_id = $attemptId
        host_pid = $HostPid
        host_ppid = 0
        parent_name = ''
        host_started_at = ''
        state = 'launcher_red'
        updated_at = $now
        heartbeat_at = $now
        load_gate_pid = $null
        load_gate_started_at = ''
        load_gate_exited_at = ''
        load_gate_exit_code = $null
        exit_code_observable = $false
        verdict = ''
        rc = $Rc
        terminal = $true
        recovered = $false
        needs_closeout = $false
        last_error = $Message
    }
    try { Write-OpRunJsonFileAtomic -Path $statusPath -Object $status } catch { }
    try {
        [void](Update-OpRunLockFromFile -LockPath $lockPath -AttemptId $attemptId -Updates @{
            state = 'launcher_red'; released = $true; released_at = $now; released_by = 'launcher'; updated_at = $now
        })
    } catch { }
    [Console]::Error.WriteLine($Code + ' ' + $Message)
    exit $Rc
}

# --- pre-lock read-only validation (no gate.log/lock writes) ---
if (-not $GoConfirmed) { Fail-PreLock 'RUN_RED' 'missing -GoConfirmed' 5 }
try { $outFull = [System.IO.Path]::GetFullPath($Out) } catch { Fail-PreLock 'OPRUN_LAUNCH_RED' ('bad Out: ' + $_.Exception.Message) 4 }
$td = Join-Path $outFull 'tier1000'
$qsPath = Join-Path $outFull 'quiet-since.txt'
if (-not (Test-Path -LiteralPath $qsPath -PathType Leaf)) { Fail-PreLock 'RUN_RED' 'quiet-since missing' 4 }
try { $qs = [datetime]::Parse((Get-Content -LiteralPath $qsPath -Raw).Trim()) } catch { Fail-PreLock 'RUN_RED' 'quiet-since parse failed' 4 }
$elapsed = ((Get-Date) - $qs).TotalSeconds
if ($elapsed -lt 300) { Fail-PreLock 'RUN_RED' ('quiet_elapsed=' + [math]::Round($elapsed, 1)) 4 }

if (-not (Test-Path -LiteralPath $td)) { [void](New-Item -ItemType Directory -Force -Path $td) }
$lockPath = Join-Path $td 'run-host.lock'
$statusPath = Join-Path $td 'run-host.status.json'
$attemptId = (Get-Date).ToString('yyyyMMddTHHmmssfff') + '-' + $PID
$launcherStartIso = Get-OpRunProcessStartIso -ProcessId $PID
$lockRes = Initialize-OpRunLock -Td $td -AttemptId $attemptId -LauncherPid $PID -LauncherStartIso $launcherStartIso
if (-not $lockRes.Ok) {
    [Console]::Error.WriteLine(([string]$lockRes.Code) + ' ' + ([string]$lockRes.Message))
    exit ([int]$lockRes.Rc)
}
Add-OpRunGateLine -Out $outFull -Line ('RUN_HOST_LOCK attempt_id=' + $attemptId + ' launcher_pid=' + $PID + ' state=launching t=' + (Get-OpRunNowIso))

# --- op-run-pre snapshot: read-only on env; no clear/set in launcher ---
$winAllowed = Get-OpRunWindowEnvAllowlist
$envOk = Write-OpRunEnvSnapshot -Out $outFull -Td $td -Phase 'op-run-pre' -Allowed $winAllowed
if (-not $envOk) {
    Reset-OpRunQuietState -Out $outFull -Reason 'op_run_env_unexpected'
    Add-OpRunGateLine -Out $outFull -Line 'RUN_RED env_unexpected'
    Complete-LauncherRed -Code 'RUN_RED' -Message 'env_unexpected' -Rc 2 -HostPid 0 -ResetQuiet $false
}

$scripts = [ordered]@{
    p0_rest = Join-Path $PSScriptRoot 'tier1000-master-p0-rest.ps1'
    cold_measure = Join-Path $PSScriptRoot 'cold-measure-v4.ps1'
    external_check = Join-Path $PSScriptRoot 'tier1000-master-external-check.ps1'
    watchdog = 'E:/OPC/evidence/p01-20261215/d-watch-r7.ps1'
    watchdog_sha = '2f7b8a3cb34e541bd9751e804c2b3b365962e59cc5ac378c76e5e6975ea1b2c2'
    start_stack = 'E:/Users/gxh/Documents/GitHub/OpenMir2/tools/m2-acceptance/start_mir2_server.ps1'
    load_gate = 'E:/Users/gxh/Documents/GitHub/OpenMir2/tools/botload/load_gate.ps1'
    driver = 'E:/Users/gxh/Documents/GitHub/OpenMir2/tools/botload/p01_sentinel_driver.ps1'
    bot_exe = 'E:/Users/gxh/Documents/GitHub/OpenMir2/src/BotSrv/bin/Release/BotSrv.exe'
    pin_frozen = 'E:/OPC/docs/tier1000-master-freeze-20261221.pin-frozen.json'
    counters_mode = 'dotnet-counters'
    counters_exe = ''
    counters_stub = ''
}
$configPath = Join-Path $td 'run-host.config.json'
$config = [ordered]@{
    schema = 'tier1000-oprun-host-config/1'
    out = $outFull
    attempt_id = $attemptId
    go_confirmed = $true
    expected_dbot_db = [int]$ExpectedDbotDb
    expected_dbot_db_r = [int]$ExpectedDbotDbR
    cold_margin_release_text = [string]$ColdMarginReleaseText
    cold_margin_release_source = [string]$ColdMarginReleaseSource
    launcher_pid = $PID
    launcher_started_at = $launcherStartIso
    scripts = $scripts
}
try { Write-OpRunJsonFileAtomic -Path $configPath -Object $config } catch {
    Complete-LauncherRed -Code 'OPRUN_LAUNCH_RED' -Message ('config_write_failed: ' + $_.Exception.Message) -Rc 2 -HostPid 0
}

$hostPath = Join-Path $PSScriptRoot 'tier1000-master-run-host.ps1'
$spawn = Start-OpRunHostDetached -HostScript $hostPath -ConfigPath $configPath -WorkingDirectory $PSScriptRoot
if (-not $spawn.Ok) {
    Complete-LauncherRed -Code ([string]$spawn.Code) -Message ([string]$spawn.Message) -Rc ([int]$spawn.Rc) -HostPid ([int]$spawn.Pid)
}
$hostPid = [int]$spawn.Pid
Add-OpRunGateLine -Out $outFull -Line ('RUN_HOST_LAUNCH attempt_id=' + $attemptId + ' host_pid=' + $hostPid + ' launcher_pid=' + $PID + ' env_count=' + [int]$spawn.EnvCount + ' t=' + (Get-OpRunNowIso))

$deadline = (Get-Date).AddSeconds($LaunchWaitSec)
$seen = $false
while ((Get-Date) -lt $deadline) {
    $st = Read-OpRunJsonFile -Path $statusPath
    if ($null -ne $st -and [string]$st.attempt_id -eq $attemptId -and [int]$st.host_pid -eq $hostPid) { $seen = $true; break }
    $proc = Get-Process -Id $hostPid -ErrorAction SilentlyContinue
    if ($null -eq $proc) { break }
    Start-Sleep -Milliseconds 250
}
if (-not $seen) {
    $proc = Get-Process -Id $hostPid -ErrorAction SilentlyContinue
    if ($null -eq $proc) {
        $st = Read-OpRunJsonFile -Path $statusPath
        if ($null -ne $st -and [string]$st.attempt_id -eq $attemptId -and $st.terminal -eq $true) { exit ([int]$st.rc) }
        Complete-LauncherRed -Code 'OPRUN_LAUNCH_RED' -Message 'host_exited_before_status' -Rc 2 -HostPid $hostPid
    }
    Add-OpRunGateLine -Out $outFull -Line ('RUN_HOST_STATUS_LATE attempt_id=' + $attemptId + ' host_pid=' + $hostPid + ' t=' + (Get-OpRunNowIso))
}

while ($true) {
    $st = Read-OpRunJsonFile -Path $statusPath
    if ($null -ne $st -and [string]$st.attempt_id -eq $attemptId -and [int]$st.host_pid -eq $hostPid -and $st.terminal -eq $true) {
        exit ([int]$st.rc)
    }
    $proc = Get-Process -Id $hostPid -ErrorAction SilentlyContinue
    if ($null -eq $proc) {
        Start-Sleep -Milliseconds 300
        $st = Read-OpRunJsonFile -Path $statusPath
        if ($null -ne $st -and [string]$st.attempt_id -eq $attemptId -and $st.terminal -eq $true) { exit ([int]$st.rc) }
        try { Add-OpRunGateLine -Out $outFull -Line ('RUN_RED host_exited_without_terminal host_pid=' + $hostPid + ' attempt_id=' + $attemptId + ' t=' + (Get-OpRunNowIso)) } catch { }
        try { Reset-OpRunQuietState -Out $outFull -Reason 'op_run_host_exited_without_terminal' } catch { }
        [Console]::Error.WriteLine('OPRUN_LAUNCH_RED host_exited_without_terminal host_pid=' + $hostPid)
        exit 3
    }
    Start-Sleep -Milliseconds 1000
}
