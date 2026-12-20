# tier1000 op-run independent host helper library (PS5.1 compatible).
# 卡 openmir2-tier1000-oprun-independent-host-20261221；设计 R2 bb105b4e。
# 仅被 tools/window/tier1000-oprun/ 下的 launcher/host/selftest 使用；不改旧 pre/旧冻件。

function Get-OpRunNowIso {
    return (Get-Date).ToString('o')
}

function Get-OpRunProcessStartIso {
    param([int]$ProcessId)
    if ($ProcessId -le 0) { return '' }
    try {
        $p = Get-Process -Id $ProcessId -ErrorAction Stop
        return $p.StartTime.ToString('o')
    } catch { return '' }
}

function ConvertTo-OpRunMap {
    param($Object)
    $m = [ordered]@{}
    if ($null -eq $Object) { return $m }
    foreach ($p in $Object.PSObject.Properties) { $m[$p.Name] = $p.Value }
    return $m
}

function Read-OpRunJsonFile {
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($Path) -or -not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    $fs = $null; $sr = $null
    try {
        $share = [System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete
        $fs = New-Object System.IO.FileStream($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, $share)
        $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8)
        $txt = $sr.ReadToEnd()
        return ($txt | ConvertFrom-Json)
    } catch { return $null } finally {
        if ($null -ne $sr) { try { $sr.Dispose() } catch { } }
        if ($null -ne $fs) { try { $fs.Dispose() } catch { } }
    }
}

function Write-OpRunTextFileAtomic {
    param([string]$Path, [string]$Text)
    $dir = [System.IO.Path]::GetDirectoryName($Path)
    if ($dir -and -not (Test-Path -LiteralPath $dir)) { [void](New-Item -ItemType Directory -Force -Path $dir) }
    $tmp = $Path + '.tmp.' + $PID + '.' + [Guid]::NewGuid().ToString('N')
    $enc = New-Object System.Text.UTF8Encoding($false)
    $bytes = $enc.GetBytes($Text)
    $fs = New-Object System.IO.FileStream($tmp, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
    try {
        $fs.Write($bytes, 0, $bytes.Length)
        $fs.Flush($true)
    } finally { $fs.Close() }
    $done = $false
    $lastErr = $null
    for ($i = 0; $i -lt 10; $i++) {
        try {
            if (Test-Path -LiteralPath $Path -PathType Leaf) {
                $bak = $tmp + '.bak'
                [System.IO.File]::Replace($tmp, $Path, $bak)
                if (Test-Path -LiteralPath $bak) { Remove-Item -LiteralPath $bak -Force -ErrorAction SilentlyContinue }
            } else {
                [System.IO.File]::Move($tmp, $Path)
            }
            $done = $true
            break
        } catch {
            $lastErr = $_
            Start-Sleep -Milliseconds 50
        }
    }
    if (-not $done) {
        try { if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue } } catch { }
        throw $lastErr
    }
}

function Write-OpRunJsonFileAtomic {
    param([string]$Path, $Object)
    $json = ($Object | ConvertTo-Json -Depth 8) + "`n"
    Write-OpRunTextFileAtomic -Path $Path -Text $json
}

function Write-OpRunAsciiExitAtomic {
    param([string]$Path, [int]$ExitCode)
    Write-OpRunTextFileAtomic -Path $Path -Text ([string]$ExitCode + "`r`n")
}

function Add-OpRunGateLine {
    param([string]$Out, [string]$Line)
    $log = Join-Path $Out 'gate.log'
    $last = $null
    for ($i = 0; $i -lt 5; $i++) {
        try { Add-Content -LiteralPath $log -Value $Line -Encoding UTF8 -ErrorAction Stop; return } catch { $last = $_; Start-Sleep -Milliseconds 50 }
    }
    throw $last
}

function Reset-OpRunQuietState {
    param([string]$Out, [string]$Reason)
    $now = (Get-Date).ToString('o')
    $path = Join-Path $Out 'quiet-since.txt'
    Set-Content -LiteralPath $path -Value ('RESET:' + $Reason + ':' + $now) -Encoding UTF8
    Add-OpRunGateLine -Out $Out -Line ('QUIET_RESET reason=' + $Reason + ' time=' + $now + ' path=' + $path)
}

function Write-OpRunEnvSnapshot {
    param([string]$Out, [string]$Td, [string]$Phase, [string[]]$Allowed)
    $all = @(Get-ChildItem Env: | Where-Object { $_.Name -like 'MIR2_*' } | Sort-Object Name)
    $snap = Join-Path $Td 'env.txt'
    Add-Content -LiteralPath $snap -Value ('# phase=' + $Phase + ' time=' + (Get-Date).ToString('o')) -Encoding UTF8
    foreach ($e in $all) { Add-Content -LiteralPath $snap -Value ($e.Name + '=' + $e.Value) -Encoding UTF8 }
    $unexpected = @($all | Where-Object { $Allowed -notcontains $_.Name } | ForEach-Object { $_.Name })
    $ok = ($unexpected.Count -eq 0)
    $line = ('ENV_SNAPSHOT stage=' + $Phase + ' phase=' + $Phase + ' path=' + $snap +
        ' count=' + $all.Count + ' names=[' + (($all | ForEach-Object { $_.Name }) -join ',') +
        '] unexpected=' + ($unexpected -join ',') + ' allowlist=[' + ($Allowed -join ',') + '] ok=' + $ok)
    Add-OpRunGateLine -Out $Out -Line $line
    return [bool]$ok
}

function Get-OpRunWindowEnvAllowlist {
    return @('MIR2_LOGIN_DB','MIR2_TICK_PROFILE','MIR2_BOT_MEM_GAUGE','MIR2_DB6000_PROBE','MIR2_DB6000_SQLCOUNT','MIR2_DB6000_PROBE_EVERY','MIR2_DB6000_PROBE_SLOW_MS','MIR2_BOT_MEM_GC_DUMP','MIR2_BOT_MEM_GC_DUMP_AT_MS','MIR2_BOT_MEM_GC_DUMP_DIR','MIR2_BOT_MEM_EXC_TOP')
}

function Get-OpRunSha256Lower {
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($Path) -or -not (Test-Path -LiteralPath $Path -PathType Leaf)) { return 'MISSING' }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $fs = [System.IO.File]::OpenRead($Path)
    try {
        $h = $sha.ComputeHash($fs)
        return ((($h | ForEach-Object { $_.ToString('x2') }) -join '').ToLowerInvariant())
    } finally { $fs.Dispose(); $sha.Dispose() }
}

function Test-OpRunQuietReady {
    param([string]$Out, [int]$QuietMinSec = 300)
    $qsPath = Join-Path $Out 'quiet-since.txt'
    if (-not (Test-Path -LiteralPath $qsPath -PathType Leaf)) { return @{ Ok = $false; Code = 'missing'; Elapsed = 0 } }
    try { $qs = [datetime]::Parse((Get-Content -LiteralPath $qsPath -Raw).Trim()) } catch { return @{ Ok = $false; Code = 'parse_failed'; Elapsed = 0 } }
    $elapsed = ((Get-Date) - $qs).TotalSeconds
    if ($elapsed -lt $QuietMinSec) { return @{ Ok = $false; Code = 'too_early'; Elapsed = $elapsed } }
    return @{ Ok = $true; Code = 'ok'; Elapsed = $elapsed }
}

function Test-OpRunPidMatchesStart {
    param([int]$ProcessId, [string]$StartIso)
    if ($ProcessId -le 0) { return $false }
    $p = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if ($null -eq $p) { return $false }
    if ([string]::IsNullOrWhiteSpace($StartIso)) { return $true }
    try {
        $rec = [datetime]::Parse($StartIso)
        $diff = [Math]::Abs(($p.StartTime - $rec).TotalSeconds)
        return ($diff -le 5.0)
    } catch { return $true }
}

function Test-OpRunLockProcessesAlive {
    param($Lock)
    $hostPid = 0
    if ($null -ne $Lock -and $null -ne $Lock.host_pid) { try { $hostPid = [int]$Lock.host_pid } catch { $hostPid = 0 } }
    if ($hostPid -gt 0) {
        $hs = ''
        if ($null -ne $Lock.host_started_at) { $hs = [string]$Lock.host_started_at }
        if (Test-OpRunPidMatchesStart -ProcessId $hostPid -StartIso $hs) { return $true }
    }
    $launcherPid = 0
    if ($null -ne $Lock -and $null -ne $Lock.launcher_pid) { try { $launcherPid = [int]$Lock.launcher_pid } catch { $launcherPid = 0 } }
    if ($launcherPid -gt 0) {
        $ls = ''
        if ($null -ne $Lock.launcher_started_at) { $ls = [string]$Lock.launcher_started_at }
        if (Test-OpRunPidMatchesStart -ProcessId $launcherPid -StartIso $ls) { return $true }
    }
    return $false
}

function New-OpRunLockFileExclusive {
    param([string]$Path, $LockMap)
    $json = ($LockMap | ConvertTo-Json -Depth 8) + "`n"
    $enc = New-Object System.Text.UTF8Encoding($false)
    $bytes = $enc.GetBytes($json)
    $fs = $null
    try {
        $fs = New-Object System.IO.FileStream($Path, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
    } catch {
        return $false
    }
    try { $fs.Write($bytes, 0, $bytes.Length); $fs.Flush($true) } finally { $fs.Close() }
    return $true
}

function Get-OpRunUniqueArchivePath {
    param([string]$BasePath)
    if (-not (Test-Path -LiteralPath $BasePath)) { return $BasePath }
    $dir = [System.IO.Path]::GetDirectoryName($BasePath)
    $name = [System.IO.Path]::GetFileNameWithoutExtension($BasePath)
    $ext = [System.IO.Path]::GetExtension($BasePath)
    $ts = (Get-Date).ToString('yyyyMMddTHHmmssfff')
    $n = 0
    while ($true) {
        $cand = Join-Path $dir ($name + '.' + $ts + '.' + $n + $ext)
        if (-not (Test-Path -LiteralPath $cand)) { return $cand }
        $n++
    }
}

function Get-OpRunLockGuardName {
    param([string]$Td)
    $full = [System.IO.Path]::GetFullPath($Td).ToLowerInvariant()
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $h = $sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($full))
        $hex = (($h | ForEach-Object { $_.ToString('x2') }) -join '')
        return ('Local\OpenMir2-oprun-lock-' + $hex.Substring(0, 24))
    } finally { $sha.Dispose() }
}

function Invoke-OpRunLockGuard {
    param([string]$Td, [scriptblock]$Action, [hashtable]$ActionArgs = @{}, [int]$TimeoutMs = 15000)
    $name = ''
    $m = $null
    $acquired = $false
    try {
        $name = Get-OpRunLockGuardName -Td $Td
        try { $m = New-Object System.Threading.Mutex -ArgumentList @($false, $name) } catch {
            return [pscustomobject]@{ Ok = $false; Code = 'OPRUN_LAUNCH_BUSY'; Rc = 4; Message = ('mutex init failed: ' + $_.Exception.Message) }
        }
        try {
            try { $acquired = $m.WaitOne($TimeoutMs, $false) } catch [System.Threading.AbandonedMutexException] { $acquired = $true }
            if (-not $acquired) { return [pscustomobject]@{ Ok = $false; Code = 'OPRUN_LAUNCH_BUSY'; Rc = 4; Message = ('lock guard busy name=' + $name) } }
            return (& $Action $ActionArgs)
        } finally {
            if ($acquired) { try { $m.ReleaseMutex() } catch { } }
        }
    } finally {
        if ($null -ne $m) { try { $m.Dispose() } catch { } }
    }
}

function Initialize-OpRunLockCore {
    param([string]$Td, [string]$AttemptId, [int]$LauncherPid, [string]$LauncherStartIso)
    $lockPath = Join-Path $Td 'run-host.lock'
    $statusPath = Join-Path $Td 'run-host.status.json'
    $archiveLock = ''
    $archiveStatus = ''
    if (Test-Path -LiteralPath $lockPath -PathType Leaf) {
        $rawLock = Read-OpRunJsonFile -Path $lockPath
        if ($null -eq $rawLock -or $null -eq $rawLock.schema -or [string]$rawLock.schema -ne 'tier1000-oprun-lock/1' -or [string]::IsNullOrWhiteSpace([string]$rawLock.attempt_id)) {
            return @{ Ok = $false; Code = 'OPRUN_LAUNCH_LOCK_CORRUPT'; Rc = 4; Message = 'existing run-host.lock is corrupt/unrecognized' }
        }
        $oldLock = ConvertTo-OpRunMap $rawLock
        if ($oldLock['released'] -eq $true) {
            if ($oldLock['needs_closeout'] -eq $true) {
                return @{ Ok = $false; Code = 'OPRUN_LAUNCH_NEEDS_CLOSEOUT'; Rc = 4; Message = 'previous attempt lock is released but needs_closeout=true; run Recover after closeout and migrate/archive old lock explicitly' }
            }
            $safeOld = ([string]$oldLock['attempt_id']) -replace '[^A-Za-z0-9._-]', '_'
            $al = Join-Path $Td ('run-host.lock.' + $safeOld + '.json')
            if (Test-Path -LiteralPath $al) { $al = Get-OpRunUniqueArchivePath -BasePath $al }
            try { Move-Item -LiteralPath $lockPath -Destination $al -ErrorAction Stop; $archiveLock = $al } catch {
                return @{ Ok = $false; Code = 'OPRUN_LAUNCH_BUSY'; Rc = 4; Message = ('cannot archive released lock: ' + $_.Exception.Message) }
            }
            if (Test-Path -LiteralPath $statusPath -PathType Leaf) {
                $as = Join-Path $Td ('run-host.status.' + $safeOld + '.json')
                if (Test-Path -LiteralPath $as) { $as = Get-OpRunUniqueArchivePath -BasePath $as }
                try { Copy-Item -LiteralPath $statusPath -Destination $as -ErrorAction Stop; $archiveStatus = $as } catch {
                    return @{ Ok = $false; Code = 'OPRUN_LAUNCH_BUSY'; Rc = 4; Message = ('cannot archive old status: ' + $_.Exception.Message); ArchiveLock = $archiveLock }
                }
            }
        } else {
            if (Test-OpRunLockProcessesAlive -Lock $oldLock) {
                return @{ Ok = $false; Code = 'OPRUN_LAUNCH_BUSY'; Rc = 4; Message = ('existing lock attempt_id=' + [string]$oldLock['attempt_id'] + ' host_pid=' + [string]$oldLock['host_pid'] + ' released=false; live host/launcher') }
            }
            return @{ Ok = $false; Code = 'OPRUN_LAUNCH_STALE_LOCK'; Rc = 4; Message = ('stale lock attempt_id=' + [string]$oldLock['attempt_id'] + ' host_pid=' + [string]$oldLock['host_pid'] + ' released=false host dead; run -Recover explicitly (do not delete/overwrite)') }
        }
    }
    $now = Get-OpRunNowIso
    $lock = [ordered]@{
        schema = 'tier1000-oprun-lock/1'
        attempt_id = $AttemptId
        launcher_pid = $LauncherPid
        launcher_started_at = $LauncherStartIso
        host_pid = $null
        host_started_at = ''
        state = 'launching'
        released = $false
        released_at = ''
        released_by = ''
        recovered = $false
        needs_closeout = $false
        updated_at = $now
    }
    if (-not (New-OpRunLockFileExclusive -Path $lockPath -LockMap $lock)) {
        return @{ Ok = $false; Code = 'OPRUN_LAUNCH_BUSY'; Rc = 4; Message = 'CreateNew lock race/existing lock' }
    }
    return @{ Ok = $true; Code = 'ok'; Rc = 0; LockPath = $lockPath; Lock = $lock; ArchiveLock = $archiveLock; ArchiveStatus = $archiveStatus }
}

function Initialize-OpRunLock {
    param([string]$Td, [string]$AttemptId, [int]$LauncherPid, [string]$LauncherStartIso)
    $a = @{ Td = $Td; AttemptId = $AttemptId; LauncherPid = $LauncherPid; LauncherStartIso = $LauncherStartIso }
    $r = Invoke-OpRunLockGuard -Td $Td -Action { param($p) Initialize-OpRunLockCore -Td $p.Td -AttemptId $p.AttemptId -LauncherPid $p.LauncherPid -LauncherStartIso $p.LauncherStartIso } -ActionArgs $a
    return $r
}

function Update-OpRunLockFromFile {
    param([string]$LockPath, [string]$AttemptId, [hashtable]$Updates)
    $td = [System.IO.Path]::GetDirectoryName($LockPath)
    $a = @{ LockPath = $LockPath; AttemptId = $AttemptId; Updates = $Updates }
    $r = Invoke-OpRunLockGuard -Td $td -Action {
        param($p)
        $raw = Read-OpRunJsonFile -Path $p.LockPath
        if ($null -eq $raw) { return $false }
        $m = ConvertTo-OpRunMap $raw
        if ([string]$m['attempt_id'] -ne $p.AttemptId) { return $false }
        foreach ($k in $p.Updates.Keys) { $m[$k] = $p.Updates[$k] }
        $m['updated_at'] = Get-OpRunNowIso
        Write-OpRunJsonFileAtomic -Path $p.LockPath -Object $m
        return $true
    } -ActionArgs $a
    if ($r -is [pscustomobject] -and $null -ne $r.Code) { return $false }
    return [bool]$r
}

function Get-OpRunFullEnvPairs {
    param([hashtable]$Overrides = @{})
    $map = New-Object 'System.Collections.Generic.Dictionary[string,string]' ([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($e in Get-ChildItem Env:) {
        $n = [string]$e.Name
        $v = [string]$e.Value
        if ($n -eq '' -or $n -match '[=\r\n\0]' -or $v -match '[\r\n\0]') { throw ('unsafe env entry name=' + $n) }
        $map[$n] = $v
    }
    foreach ($k in $Overrides.Keys) {
        $n = [string]$k
        $v = [string]$Overrides[$k]
        if ($n -eq '' -or $n -match '[=\r\n\0]' -or $v -match '[\r\n\0]') { throw ('unsafe override env name=' + $n) }
        $map[$n] = $v
    }
    if ($map.ContainsKey('PSExecutionPolicyPreference')) { [void]$map.Remove('PSExecutionPolicyPreference') }
    $map['PSExecutionPolicyPreference'] = 'Bypass'
    foreach ($req in @('SystemRoot','PATH')) {
        if (-not $map.ContainsKey($req) -or [string]::IsNullOrEmpty($map[$req])) { throw ('missing required env ' + $req) }
    }
    $pairs = @()
    foreach ($k in ($map.Keys | Sort-Object)) { $pairs += ($k + '=' + $map[$k]) }
    return ,$pairs
}

function Format-OpRunWmiHostCommandLine {
    param([string]$HostScript, [string]$ConfigPath)
    $psExe = 'powershell.exe'
    if ($env:SystemRoot) {
        $cand = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
        if (Test-Path -LiteralPath $cand -PathType Leaf) { $psExe = $cand }
    }
    foreach ($p in @($psExe, $HostScript, $ConfigPath)) {
        if ([string]::IsNullOrWhiteSpace($p) -or $p -match '"' -or $p -match '[\r\n\0]') { throw ('unsafe path for WMI command line: ' + $p) }
    }
    return ('"' + $psExe + '" -NoProfile -File "' + $HostScript + '" -Config "' + $ConfigPath + '"')
}

function Start-OpRunHostDetached {
    param(
        [string]$HostScript,
        [string]$ConfigPath,
        [string]$WorkingDirectory,
        [hashtable]$ExtraEnv = @{},
        [scriptblock]$WmiInvoker = $null,
        [int]$ImmediateExitMs = 200
    )
    try {
        $cmd = Format-OpRunWmiHostCommandLine -HostScript $HostScript -ConfigPath $ConfigPath
        $pairs = Get-OpRunFullEnvPairs -Overrides $ExtraEnv
    } catch {
        return [pscustomobject]@{ Ok = $false; Code = 'OPRUN_LAUNCH_RED'; Rc = 2; Pid = 0; Message = $_.Exception.Message }
    }
    try {
        if ($null -ne $WmiInvoker) {
            $res = & $WmiInvoker $cmd $pairs $WorkingDirectory
        } else {
            $wmiProc = [wmiclass]'Win32_Process'
            $wmiArgs = $wmiProc.GetMethodParameters('Create')
            $wmiArgs['CommandLine'] = $cmd
            $wmiArgs['CurrentDirectory'] = $WorkingDirectory
            $startup = ([wmiclass]'Win32_ProcessStartup').CreateInstance()
            $startup.EnvironmentVariables = [string[]]$pairs
            $wmiArgs['ProcessStartupInformation'] = $startup
            $res = $wmiProc.InvokeMethod('Create', $wmiArgs, $null)
            $res = [pscustomobject]@{ ReturnValue = [int]$res['ReturnValue']; ProcessId = [int]$res['ProcessId'] }
        }
    } catch {
        return [pscustomobject]@{ Ok = $false; Code = 'OPRUN_LAUNCH_RED'; Rc = 2; Pid = 0; Message = ('WMI invoke failed: ' + $_.Exception.Message) }
    }
    $rv = -1; $newPid = 0
    try { $rv = [int]$res.ReturnValue; $newPid = [int]$res.ProcessId } catch { }
    if ($rv -ne 0 -or $newPid -le 0) {
        return [pscustomobject]@{ Ok = $false; Code = 'OPRUN_LAUNCH_RED'; Rc = 2; Pid = $newPid; Message = ('WMI Win32_Process.Create ReturnValue=' + $rv + ' pid=' + $newPid) }
    }
    $proc = $null
    try { $proc = [System.Diagnostics.Process]::GetProcessById($newPid) } catch { }
    if ($null -eq $proc) {
        return [pscustomobject]@{ Ok = $false; Code = 'OPRUN_LAUNCH_RED'; Rc = 2; Pid = $newPid; Message = ('WMI pid exited immediately before handle (pid=' + $newPid + ')') }
    }
    try { $null = $proc.Handle } catch { }
    if ($ImmediateExitMs -gt 0) {
        Start-Sleep -Milliseconds $ImmediateExitMs
        $exited = $false
        try { $exited = $proc.HasExited } catch { $exited = $true }
        if ($exited) {
            $ec = 'unknown'
            try { $ec = [string]$proc.ExitCode } catch { }
            return [pscustomobject]@{ Ok = $false; Code = 'OPRUN_LAUNCH_RED'; Rc = 2; Pid = $newPid; Message = ('WMI pid exited immediately after create (pid=' + $newPid + ' exit=' + $ec + ')') }
        }
    }
    return [pscustomobject]@{ Ok = $true; Code = 'ok'; Rc = 0; Pid = $newPid; Message = ''; CommandLine = $cmd; EnvCount = $pairs.Count }
}

function Invoke-OpRunPwshFile {
    param([string]$ScriptPath, [string[]]$Arguments)
    & pwsh -NoProfile -ExecutionPolicy Bypass -File $ScriptPath @Arguments 2>&1 | Out-Null
    return [int]$LASTEXITCODE
}

function Invoke-OpRunHostHeartbeat {
    param($Hb, [switch]$Force)
    $now = Get-Date
    if (-not $Force) {
        try { if (($now - $Hb.Last).TotalSeconds -lt 5) { return } } catch { }
    }
    $iso = $now.ToString('o')
    $Hb.Status['heartbeat_at'] = $iso
    $Hb.Status['updated_at'] = $iso
    Write-OpRunJsonFileAtomic -Path $Hb.StatusPath -Object $Hb.Status
    [void](Update-OpRunLockFromFile -LockPath $Hb.LockPath -AttemptId $Hb.AttemptId -Updates @{ heartbeat_at = $iso })
    $Hb.Last = $now
}

function Invoke-OpRunPwshFileWithHeartbeat {
    param([string]$Out, [string]$Td, [string]$ScriptPath, [string[]]$Arguments, [string]$Name, $Hb)
    $outLog = Join-Path $Td ('oprun-step-' + $Name + '.out.log')
    $errLog = Join-Path $Td ('oprun-step-' + $Name + '.err.log')
    $pargs = @('-NoProfile','-ExecutionPolicy','Bypass','-File',$ScriptPath) + $Arguments
    $p = Start-Process pwsh -ArgumentList $pargs -WindowStyle Hidden -PassThru -RedirectStandardOutput $outLog -RedirectStandardError $errLog
    try { $null = $p.Handle } catch { }
    while (-not $p.HasExited) {
        Invoke-OpRunHostHeartbeat -Hb $Hb
        [void]$p.WaitForExit(1000)
    }
    return [int]$p.ExitCode
}

function Set-OpRunStatusTerminal {
    param($Status, $Lock, [string]$StatusPath, [string]$LockPath, [int]$Rc, [string]$State = 'terminal', [string]$LastError = '', [string]$ReleasedBy = 'host')
    $now = Get-OpRunNowIso
    $td = [System.IO.Path]::GetDirectoryName($StatusPath)
    $needs = $false
    try { $needs = Test-OpRunNeedsCloseout -Td $td -Status $Status } catch { }
    $Status['state'] = $State
    $Status['terminal'] = $true
    $Status['rc'] = $Rc
    $Status['needs_closeout'] = $needs
    $Status['updated_at'] = $now
    $Status['last_error'] = $LastError
    Write-OpRunJsonFileAtomic -Path $StatusPath -Object $Status
    if (Test-Path -LiteralPath $LockPath -PathType Leaf) {
        $ok = Update-OpRunLockFromFile -LockPath $LockPath -AttemptId ([string]$Status['attempt_id']) -Updates @{
            state = $State; released = $true; released_at = $now; released_by = $ReleasedBy; needs_closeout = $needs; updated_at = $now
        }
        if (-not $ok) { throw 'lock_attempt_mismatch_terminal' }
    }
}

function Invoke-OpRunHost {
    param([string]$ConfigPath)
    $cfgPathFull = [System.IO.Path]::GetFullPath($ConfigPath)
    $cfg = Read-OpRunJsonFile -Path $cfgPathFull
    if ($null -eq $cfg) { [Console]::Error.WriteLine('OPRUN_HOST_LOCK_MISMATCH config_missing'); return 3 }
    $attempt = [string]$cfg.attempt_id
    if ([string]::IsNullOrWhiteSpace($attempt) -or [string]::IsNullOrWhiteSpace([string]$cfg.out)) { [Console]::Error.WriteLine('OPRUN_HOST_LOCK_MISMATCH config_invalid'); return 3 }
    $out = [System.IO.Path]::GetFullPath([string]$cfg.out)
    $td = Join-Path $out 'tier1000'
    if (-not (Test-Path -LiteralPath $td)) { [void](New-Item -ItemType Directory -Force -Path $td) }
    $lockPath = Join-Path $td 'run-host.lock'
    $statusPath = Join-Path $td 'run-host.status.json'
    $rawLock = Read-OpRunJsonFile -Path $lockPath
    if ($null -eq $rawLock -or [string]$rawLock.schema -ne 'tier1000-oprun-lock/1' -or [string]$rawLock.attempt_id -ne $attempt -or $rawLock.released -eq $true) {
        # fail-closed: do not write gate.log/status/other evidence on lock mismatch
        [Console]::Error.WriteLine('OPRUN_HOST_LOCK_MISMATCH attempt_id=' + $attempt)
        return 3
    }
    $lock = ConvertTo-OpRunMap $rawLock
    $existingHostPid = 0
    if ($null -ne $lock['host_pid']) { try { $existingHostPid = [int]$lock['host_pid'] } catch { $existingHostPid = 0 } }
    if ($existingHostPid -gt 0 -and $existingHostPid -ne $PID) {
        $hs = ''
        if ($null -ne $lock['host_started_at']) { $hs = [string]$lock['host_started_at'] }
        if (Test-OpRunPidMatchesStart -ProcessId $existingHostPid -StartIso $hs) { [Console]::Error.WriteLine('OPRUN_HOST_LOCK_MISMATCH host_alive pid=' + $existingHostPid); return 3 }
    }
    $pidStartIso = Get-OpRunProcessStartIso -ProcessId $PID
    $ppid = 0; $parentName = ''
    try {
        $self = Get-CimInstance Win32_Process -Filter ('ProcessId=' + $PID) -ErrorAction Stop
        if ($null -ne $self) {
            $ppid = [int]$self.ParentProcessId
            if ($ppid -gt 0) {
                $pp = Get-Process -Id $ppid -ErrorAction SilentlyContinue
                if ($null -ne $pp) { $parentName = [string]$pp.ProcessName }
            }
        }
    } catch { }
    try {
    $now = Get-OpRunNowIso
    $status = [ordered]@{
        schema = 'tier1000-oprun-host-status/1'
        attempt_id = $attempt
        host_pid = $PID
        host_ppid = $ppid
        parent_name = $parentName
        host_started_at = $pidStartIso
        state = 'starting'
        updated_at = $now
        heartbeat_at = $now
        load_gate_pid = $null
        load_gate_started_at = ''
        load_gate_exited_at = ''
        load_gate_exit_code = $null
        exit_code_observable = $false
        verdict = ''
        rc = $null
        terminal = $false
        recovered = $false
        needs_closeout = $false
        last_error = ''
    }
    # P3 ①: write initial status BEFORE updating lock host_pid (inside try/catch)
    Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
    $lockUpd = Update-OpRunLockFromFile -LockPath $lockPath -AttemptId $attempt -Updates @{ host_pid = $PID; host_started_at = $pidStartIso; state = 'running'; updated_at = $now }
    if (-not $lockUpd) { throw 'lock_update_failed' }
    Add-OpRunGateLine -Out $out -Line ('RUN_HOST_START pid=' + $PID + ' ppid=' + $ppid + ' parent=' + $parentName + ' attempt_id=' + $attempt + ' t=' + $now)
    $hb = @{ Status = $status; Lock = $lock; StatusPath = $statusPath; LockPath = $lockPath; AttemptId = $attempt; Last = Get-Date }
        if (-not [bool]$cfg.go_confirmed) {
            Add-OpRunGateLine -Out $out -Line 'RUN_RED missing -GoConfirmed'
            Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 5 -LastError 'missing -GoConfirmed'
            return 5
        }
        $qres = Test-OpRunQuietReady -Out $out -QuietMinSec 300
        if (-not $qres.Ok) {
            if ($qres.Code -eq 'parse_failed') { Add-OpRunGateLine -Out $out -Line 'RUN_RED quiet-since parse failed' }
            elseif ($qres.Code -eq 'missing') { Add-OpRunGateLine -Out $out -Line 'RUN_RED quiet-since missing' }
            else { Add-OpRunGateLine -Out $out -Line ('RUN_RED quiet_elapsed=' + [math]::Round($qres.Elapsed, 1)) }
            Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 4 -LastError ('quiet_' + $qres.Code)
            return 4
        }
        $gcDir = Join-Path $td 'gc-dump'
        foreach ($dir in @($td, $gcDir, (Join-Path $td 'out-t1000'))) { if (-not (Test-Path -LiteralPath $dir)) { [void](New-Item -ItemType Directory -Force -Path $dir) } }
        Get-ChildItem Env: | Where-Object { $_.Name -like 'MIR2_*' } | ForEach-Object { Remove-Item ('Env:' + $_.Name) -ErrorAction SilentlyContinue }
        $env:MIR2_LOGIN_DB = 'mir2_test_account_r'
        $env:MIR2_TICK_PROFILE = '1'
        $env:MIR2_BOT_MEM_GAUGE = '1'
        $env:MIR2_DB6000_PROBE = '1'
        $env:MIR2_DB6000_SQLCOUNT = '1'
        $env:MIR2_DB6000_PROBE_EVERY = '100'
        $env:MIR2_DB6000_PROBE_SLOW_MS = '200'
        $env:MIR2_BOT_MEM_GC_DUMP = '1'
        $env:MIR2_BOT_MEM_GC_DUMP_AT_MS = '200000,310000'
        $env:MIR2_BOT_MEM_GC_DUMP_DIR = $gcDir
        $env:MIR2_BOT_MEM_EXC_TOP = '1'
        $winAllowed = Get-OpRunWindowEnvAllowlist
        $envOk = Write-OpRunEnvSnapshot -Out $out -Td $td -Phase 'op-run' -Allowed $winAllowed
        if (-not $envOk) {
            Reset-OpRunQuietState -Out $out -Reason 'op_run_env_unexpected_after_set'
            Add-OpRunGateLine -Out $out -Line 'RUN_RED env_unexpected_after_set'
            Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 2 -LastError 'env_unexpected_after_set'
            return 2
        }
        $sc = $cfg.scripts
        if ($null -eq $sc) { throw 'config.scripts missing' }
        $preRc = Invoke-OpRunPwshFileWithHeartbeat -Out $out -Td $td -ScriptPath ([string]$sc.p0_rest) -Arguments @('-Out',$out,'-ExpectedDbotDb',[string]$cfg.expected_dbot_db,'-ExpectedDbotDbR',[string]$cfg.expected_dbot_db_r) -Name 'p0_rest' -Hb $hb
        Add-OpRunGateLine -Out $out -Line ('OP_RUN_PREFLIGHT p0_rest_rc=' + $preRc + ' expected_db=' + [string]$cfg.expected_dbot_db + ' expected_db_r=' + [string]$cfg.expected_dbot_db_r)
        if ($preRc -ne 0) {
            Reset-OpRunQuietState -Out $out -Reason 'op_run_preflight_p0_red'
            Add-OpRunGateLine -Out $out -Line 'PREP_INVALID op_run_preflight_p0_red'
            Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 2 -LastError 'preflight_p0_red'
            return 2
        }
        $coldRc = Invoke-OpRunPwshFileWithHeartbeat -Out $out -Td $td -ScriptPath ([string]$sc.cold_measure) -Arguments @('-Out',$out) -Name 'cold_measure' -Hb $hb
        Add-OpRunGateLine -Out $out -Line ('OP_RUN_PREFLIGHT cold_rc=' + $coldRc)
        if ($coldRc -eq 3) {
            $rel = ([string]$cfg.cold_margin_release_text -replace "[\r\n]+", ' ').Trim()
            if ($rel -ne '') {
                Add-OpRunGateLine -Out $out -Line ('COLD_MARGIN_LOW_RELEASE source=' + [string]$cfg.cold_margin_release_source + ' text=' + $rel + ' time=' + (Get-OpRunNowIso))
            } else {
                Add-OpRunGateLine -Out $out -Line 'OP_RUN_PAUSED COLD_MARGIN_LOW wait_leader_explicit_text_release'
                Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 3 -LastError 'cold_margin_low_pause'
                return 3
            }
        } elseif ($coldRc -ne 0) {
            Reset-OpRunQuietState -Out $out -Reason 'op_run_preflight_cold_red'
            Add-OpRunGateLine -Out $out -Line ('PREP_INVALID op_run_preflight_cold_rc=' + $coldRc)
            Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 2 -LastError ('preflight_cold_rc_' + $coldRc)
            return 2
        }
        $extRc = Invoke-OpRunPwshFileWithHeartbeat -Out $out -Td $td -ScriptPath ([string]$sc.external_check) -Arguments @('-Out',$out) -Name 'external_check' -Hb $hb
        Add-OpRunGateLine -Out $out -Line ('OP_RUN_PREFLIGHT external_post_cold_rc=' + $extRc)
        if ($extRc -ne 0) {
            Reset-OpRunQuietState -Out $out -Reason 'op_run_preflight_external_red'
            Add-OpRunGateLine -Out $out -Line 'PREP_INVALID op_run_preflight_external_red'
            Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 2 -LastError 'preflight_external_red'
            return 2
        }
        $status['state'] = 'preflight_green'; $status['updated_at'] = Get-OpRunNowIso
        Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
        Add-OpRunGateLine -Out $out -Line ('RUN_HOST_STEP state=preflight_green t=' + $status['updated_at'])
        Invoke-OpRunHostHeartbeat -Hb $hb -Force
        $wsha = Get-OpRunSha256Lower -Path ([string]$sc.watchdog)
        if ($wsha -ne [string]$sc.watchdog_sha) {
            Reset-OpRunQuietState -Out $out -Reason 'watchdog_sha_red'
            Add-OpRunGateLine -Out $out -Line ('WATCHDOG_SHA_RED sha=' + $wsha)
            Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 2 -LastError 'watchdog_sha_red'
            return 2
        }
        $wargs = @('-NoProfile','-ExecutionPolicy','Bypass','-File',[string]$sc.watchdog,'-OutFile',(Join-Path $td 'watch.ndjson'),'-TriggerFile',(Join-Path $td 'watch.trigger.json'),'-StopFile',(Join-Path $td 'watch.stop'))
        $wp = Start-Process pwsh -ArgumentList $wargs -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $td 'watch.out.log') -RedirectStandardError (Join-Path $td 'watch.err.log')
        Set-Content -LiteralPath (Join-Path $td 'watchdog.pid') -Value $wp.Id -Encoding ASCII
        Add-OpRunGateLine -Out $out -Line ('WATCHDOG_START pid=' + $wp.Id + ' t=' + (Get-OpRunNowIso) + ' script=' + [string]$sc.watchdog + ' sha=' + $wsha)
        $status['state'] = 'watchdog_started'; $status['updated_at'] = Get-OpRunNowIso
        Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
        Add-OpRunGateLine -Out $out -Line ('RUN_HOST_STEP state=watchdog_started t=' + $status['updated_at'])
        Invoke-OpRunHostHeartbeat -Hb $hb -Force
        $root = 'E:/UserTemp/l3-w3-asym/rust-root-d'
        $tierLog = 'E:/UserTemp/l3-w3-asym/rust-logs-tier1000-master-20261221'
        $exePath = 'E:/UserFleet/tier1000-pin-20261221/mir2-server.exe'
        $sargs = @('-NoProfile','-ExecutionPolicy','Bypass','-File',[string]$sc.start_stack,'-Root',$root,'-LogDir',$tierLog,'-PortsProfile',($root + '/alt-port-profile.json'),'-Seed','42','-ServerExe',$exePath,'-WaitSeconds','180','-NoExitWatch')
        $sp = Start-Process pwsh -ArgumentList $sargs -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $td 'start.out.log') -RedirectStandardError (Join-Path $td 'start.err.log')
        try { $null = $sp.Handle } catch { }
        while (-not $sp.HasExited) { Invoke-OpRunHostHeartbeat -Hb $hb; [void]$sp.WaitForExit(1000) }
        $src = $sp.ExitCode
        $stxt = Get-Content -LiteralPath (Join-Path $td 'start.out.log') -Raw -ErrorAction SilentlyContinue
        Add-OpRunGateLine -Out $out -Line ('STACK_START rc=' + $src + ' has_start=' + ($stxt -match 'START game-svr') + ' has_ok=' + ($stxt -match 'MIR2_SERVER_STACK_OK') + ' t=' + (Get-OpRunNowIso))
        if ($src -ne 0 -or $stxt -notmatch 'MIR2_SERVER_STACK_OK') {
            Reset-OpRunQuietState -Out $out -Reason 'op_run_stack_red'
            Add-OpRunGateLine -Out $out -Line 'RUN_RED stack_start'
            Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 3 -LastError 'stack_start'
            return 3
        }
        $status['state'] = 'stack_started'; $status['updated_at'] = Get-OpRunNowIso
        Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
        Add-OpRunGateLine -Out $out -Line ('RUN_HOST_STEP state=stack_started t=' + $status['updated_at'])
        Invoke-OpRunHostHeartbeat -Hb $hb -Force
        $lgArgs = @('-NoProfile','-File',[string]$sc.load_gate,'-StackKind','rust','-StackRoot',$root,'-Port','17000','-Tiers','1000','-Prefix','dbot','-HoldSec','600','-StaggerMs','20','-ActionProbeMs','1000','-Criteria','login,conn,tick,internal','-OutDir',(Join-Path $td 'out-t1000'),'-SkipBuild','-StackStartLog',(Join-Path $td 'start.out.log'),'-InWorldGateSec','240','-InWorldGatePct','95','-BotHeapLimitGB','12','-MemKillThresholdGB','14')
        $lg = Start-Process pwsh -ArgumentList $lgArgs -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $td 'load_gate.out.log') -RedirectStandardError (Join-Path $td 'load_gate.err.log')
        try { $null = $lg.Handle } catch { }
        $lgStartedIso = Get-OpRunNowIso
        Add-OpRunGateLine -Out $out -Line ('LOAD_GATE_START pid=' + $lg.Id + ' t=' + $lgStartedIso + ' hold=600 inworld=240')
        $status['state'] = 'load_gate_started'; $status['load_gate_pid'] = $lg.Id; $status['load_gate_started_at'] = $lgStartedIso; $status['updated_at'] = $lgStartedIso
        Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
        Add-OpRunGateLine -Out $out -Line ('RUN_HOST_STEP state=load_gate_started t=' + $lgStartedIso)
        Invoke-OpRunHostHeartbeat -Hb $hb -Force
        $pf = Read-OpRunJsonFile -Path ([string]$sc.pin_frozen)
        $botSha = ''
        if ($null -ne $pf -and $null -ne $pf.botsrv) { $botSha = [string]$pf.botsrv.sha256 }
        $dargs = @('-NoProfile','-ExecutionPolicy','Bypass','-File',[string]$sc.driver,'-GcDir',$gcDir,'-ToolJson',(Join-Path $td 'dump_tool.json'),'-GateLog',(Join-Path $out 'gate.log'),'-BotExe',[string]$sc.bot_exe,'-BotExeSha',$botSha,'-TotalExpected','2')
        $dp = Start-Process pwsh -ArgumentList $dargs -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $td 'dump-driver.out.log') -RedirectStandardError (Join-Path $td 'dump-driver.err.log')
        Set-Content -LiteralPath (Join-Path $td 'driver.pid') -Value $dp.Id -Encoding ASCII
        Add-OpRunGateLine -Out $out -Line ('DRIVER_START pid=' + $dp.Id + ' t=' + (Get-OpRunNowIso))
        if ([string]$sc.counters_mode -eq 'stub') {
            $crc = Invoke-OpRunPwshFile -ScriptPath ([string]$sc.counters_stub) -Arguments @('-Td',$td,'-Out',$out)
            Add-OpRunGateLine -Out $out -Line ('COUNTERS_START pid=stub t=' + (Get-OpRunNowIso) + ' mode=stub rc=' + $crc)
        } else {
            $deadline = (Get-Date).AddSeconds(180); $botp = $null
            while ((Get-Date) -lt $deadline) {
                $bp = @(Get-Process BotSrv -ErrorAction SilentlyContinue | Sort-Object StartTime -Descending | Select-Object -First 1)
                if ($bp.Count -gt 0) { $botp = $bp[0]; break }
                Invoke-OpRunHostHeartbeat -Hb $hb
                Start-Sleep -Milliseconds 1000
            }
            if ($null -eq $botp) {
                Add-OpRunGateLine -Out $out -Line 'COUNTERS_RED BotSrv_not_found'
            } else {
                $ct = (Get-Command dotnet-counters -ErrorAction Stop).Source
                $cargs = @('collect','-p',[string]$botp.Id,'--counters','System.Runtime','--refresh-interval','1','--format','csv','--output',(Join-Path $td 'bot_counters.csv'),'--duration','00:00:35:00')
                $cp = Start-Process $ct -ArgumentList $cargs -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $td 'bot_counters.out.log') -RedirectStandardError (Join-Path $td 'bot_counters.err.log')
                Set-Content -LiteralPath (Join-Path $td 'counters.pid') -Value $cp.Id -Encoding ASCII
                Add-OpRunGateLine -Out $out -Line ('COUNTERS_START pid=' + $cp.Id + ' bot_pid=' + $botp.Id + ' t=' + (Get-OpRunNowIso) + ' delay_ms=' + [int]((Get-Date) - $botp.StartTime).TotalMilliseconds)
            }
        }
        while (-not $lg.HasExited) {
            Invoke-OpRunHostHeartbeat -Hb $hb
            [void]$lg.WaitForExit(1000)
        }
        $exitCode = [int]$lg.ExitCode
        $exitedIso = Get-OpRunNowIso
        $verdict = 'NO_REPORT'
        try {
            $rep = Get-Content -LiteralPath (Join-Path $td 'out-t1000/tier-1000/report.json') -Raw -Encoding UTF8 -ErrorAction Stop | ConvertFrom-Json
            if ($null -ne $rep -and $null -ne $rep.verdict -and [string]$rep.verdict -ne '') { $verdict = [string]$rep.verdict }
        } catch { }
        # P3 ⑤: persist load_gate_exited_at/rc before terminal and before exit file
        $status['load_gate_exited_at'] = $exitedIso
        $status['load_gate_exit_code'] = $exitCode
        $status['exit_code_observable'] = $true
        $status['verdict'] = $verdict
        $status['updated_at'] = $exitedIso
        Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
        Write-OpRunAsciiExitAtomic -Path (Join-Path $td 'load_gate.exit') -ExitCode $exitCode
        Add-OpRunGateLine -Out $out -Line ('LOAD_GATE_END rc=' + $exitCode + ' verdict=' + $verdict + ' t=' + (Get-OpRunNowIso))
        Add-OpRunGateLine -Out $out -Line ('TIER1000_RUN_SCRIPT_DONE rc=' + $exitCode + ' verdict=' + $verdict)
        Add-OpRunGateLine -Out $out -Line ('RUN_HOST_END host_pid=' + $PID + ' attempt_id=' + $attempt + ' rc=' + $exitCode + ' verdict=' + $verdict + ' t=' + (Get-OpRunNowIso))
        Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc $exitCode -LastError ''
        return $exitCode
    } catch {
        $msg = $_.Exception.Message
        try { Add-OpRunGateLine -Out $out -Line ('RUN_RED host_exception=' + $msg) } catch { }
        try { Reset-OpRunQuietState -Out $out -Reason 'op_run_host_exception' } catch { }
        try { Set-OpRunStatusTerminal -Status $status -Lock $lock -StatusPath $statusPath -LockPath $lockPath -Rc 2 -LastError $msg } catch { }
        return 2
    }
}

function Get-OpRunNativeVerdict {
    param([string]$Td)
    try {
        $rep = Get-Content -LiteralPath (Join-Path $Td 'out-t1000/tier-1000/report.json') -Raw -Encoding UTF8 -ErrorAction Stop | ConvertFrom-Json
        if ($null -ne $rep -and $null -ne $rep.verdict -and [string]$rep.verdict -ne '') { return [string]$rep.verdict }
    } catch { }
    return 'NO_REPORT'
}

function Test-OpRunNeedsCloseout {
    param([string]$Td, $Status = $null)
    $alive = @(Get-Process -Name mir2-server,BotSrv -ErrorAction SilentlyContinue)
    if ($alive.Count -gt 0) { return $true }
    if ($null -ne $Status -and $null -ne $Status['load_gate_pid']) {
        try {
            $lgpid = [int]$Status['load_gate_pid']
            if ($lgpid -gt 0 -and (Get-Process -Id $lgpid -ErrorAction SilentlyContinue)) { return $true }
        } catch { }
    }
    $wpidPath = Join-Path $Td 'watchdog.pid'
    if (Test-Path -LiteralPath $wpidPath -PathType Leaf) {
        try {
            $wpid = [int]((Get-Content -LiteralPath $wpidPath -Raw).Trim())
            if (Get-Process -Id $wpid -ErrorAction SilentlyContinue) { return $true }
        } catch { }
    }
    return $false
}

function Invoke-OpRunHostRecover {
    param([string]$Out)
    $outFull = [System.IO.Path]::GetFullPath($Out)
    $td = Join-Path $outFull 'tier1000'
    $lockPath = Join-Path $td 'run-host.lock'
    $statusPath = Join-Path $td 'run-host.status.json'
    $configPath = Join-Path $td 'run-host.config.json'
    $rawLock = Read-OpRunJsonFile -Path $lockPath
    $rawStatus = Read-OpRunJsonFile -Path $statusPath
    $rawConfig = Read-OpRunJsonFile -Path $configPath
    if ($null -eq $rawLock -or $null -eq $rawConfig) {
        [Console]::Out.WriteLine('RECOVER_REFUSED missing lock/config')
        return 4
    }
    $lock = ConvertTo-OpRunMap $rawLock
    $cfgAttempt = ''
    try { $cfgAttempt = [string]$rawConfig.attempt_id } catch { $cfgAttempt = '' }
    $attemptLock = [string]$lock['attempt_id']
    if ([string]::IsNullOrWhiteSpace($cfgAttempt) -or $cfgAttempt -ne $attemptLock) {
        [Console]::Out.WriteLine('RECOVER_REFUSED attempt_mismatch config=' + $cfgAttempt + ' lock=' + $attemptLock + ' status=missing')
        return 4
    }
    if ($null -eq $rawStatus) {
        # launcher acquired lock but died before host wrote first status
        $hostPid = 0
        if ($null -ne $lock['host_pid']) { try { $hostPid = [int]$lock['host_pid'] } catch { $hostPid = 0 } }
        if (Test-OpRunLockProcessesAlive -Lock $lock) {
            [Console]::Out.WriteLine('RECOVER_REFUSED host_or_launcher_alive lock_attempt_id=' + $attemptLock)
            return 4
        }
        if ($lock['released'] -eq $true) { [Console]::Out.WriteLine('RECOVER_NOOP released=true'); return 0 }
        $needs = Test-OpRunNeedsCloseout -Td $td -Status @{ load_gate_pid = $null }
        $nativeVerdict = Get-OpRunNativeVerdict -Td $td
        $now = Get-OpRunNowIso
        $exitExists = Test-Path -LiteralPath (Join-Path $td 'load_gate.exit') -PathType Leaf
        Add-OpRunGateLine -Out $outFull -Line ('RECOVERED_AFTER_HOST_LOSS attempt_id=' + $cfgAttempt + ' host_pid=' + $hostPid + ' state=launching verdict=' + $nativeVerdict + ' exit_code=unobservable status_missing=true t=' + $now)
        if ($exitExists) {
            Add-OpRunGateLine -Out $outFull -Line ('RECOVER_EXIT_PRESENT_UNVERIFIED attempt_id=' + $cfgAttempt + ' existing_present=true exit_code_observable=false status_missing=true t=' + $now)
        }
        $status = [ordered]@{
            schema = 'tier1000-oprun-host-status/1'; attempt_id = $attemptLock; host_pid = $hostPid; host_ppid = 0; parent_name = ''
            host_started_at = (Get-OpRunProcessStartIso -ProcessId $hostPid); state = 'launching'; updated_at = $now; heartbeat_at = $now
            load_gate_pid = $null; load_gate_started_at = ''; load_gate_exited_at = ''; load_gate_exit_code = $null; exit_code_observable = $false
            verdict = $nativeVerdict; rc = $null; terminal = $false; recovered = $true; needs_closeout = $needs; last_error = 'recovered_without_status'
        }
        Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
        $ok = Update-OpRunLockFromFile -LockPath $lockPath -AttemptId $attemptLock -Updates @{
            state = 'recovered'; released = $true; released_at = $now; released_by = 'recover'; recovered = $true; needs_closeout = $needs; updated_at = $now
        }
        if (-not $ok) { [Console]::Out.WriteLine('RECOVER_REFUSED lock_update_failed'); return 4 }
        Add-OpRunGateLine -Out $outFull -Line ('RECOVERED_DONE attempt_id=' + $cfgAttempt + ' host_pid=' + $hostPid + ' needs_closeout=' + $needs + ' snapshot=missing t=' + $now)
        return 0
    }
    $status = ConvertTo-OpRunMap $rawStatus
    $attemptStatus = [string]$status['attempt_id']
    if ($cfgAttempt -ne $attemptStatus) {
        [Console]::Out.WriteLine('RECOVER_REFUSED attempt_mismatch config=' + $cfgAttempt + ' lock=' + $attemptLock + ' status=' + $attemptStatus)
        return 4
    }
    $hostPid = 0
    if ($null -ne $status['host_pid']) { try { $hostPid = [int]$status['host_pid'] } catch { $hostPid = 0 } }
    $hostStart = ''
    if ($null -ne $status['host_started_at']) { $hostStart = [string]$status['host_started_at'] }
    if ($hostPid -gt 0 -and (Test-OpRunPidMatchesStart -ProcessId $hostPid -StartIso $hostStart)) {
        [Console]::Out.WriteLine('RECOVER_REFUSED host_alive pid=' + $hostPid + ' attempt_id=' + $cfgAttempt)
        return 4
    }
    if ($lock['released'] -eq $true -and $lock['needs_closeout'] -eq $true) {
        $needsNow = Test-OpRunNeedsCloseout -Td $td -Status $status
        if ($needsNow) {
            Add-OpRunGateLine -Out $outFull -Line ('RECOVER_RECHECK_STILL_ACTIVE attempt_id=' + $cfgAttempt + ' host_pid=' + $hostPid + ' needs_closeout=true t=' + (Get-OpRunNowIso))
            [Console]::Out.WriteLine('RECOVER_RECHECK_STILL_ACTIVE needs_closeout=true')
            return 4
        }
        $ok = Update-OpRunLockFromFile -LockPath $lockPath -AttemptId $attemptLock -Updates @{ needs_closeout = $false; updated_at = (Get-OpRunNowIso) }
        if (-not $ok) { [Console]::Out.WriteLine('RECOVER_REFUSED lock_update_failed'); return 4 }
        $status['needs_closeout'] = $false
        if ([string]$lock['state'] -eq 'recovered') { $status['recovered'] = $true }
        $status['updated_at'] = Get-OpRunNowIso
        Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
        Add-OpRunGateLine -Out $outFull -Line ('RECOVER_RECHECK_CLEAR attempt_id=' + $cfgAttempt + ' host_pid=' + $hostPid + ' needs_closeout=false t=' + (Get-OpRunNowIso))
        [Console]::Out.WriteLine('RECOVER_RECHECK_CLEAR needs_closeout=false')
        return 0
    }
    if ([string]$lock['state'] -eq 'recovered' -and $lock['released'] -eq $true) {
        [Console]::Out.WriteLine('RECOVER_NOOP already_recovered')
        return 0
    }
    if ($lock['released'] -eq $true) {
        [Console]::Out.WriteLine('RECOVER_NOOP released=true')
        return 0
    }
    if ($status['terminal'] -eq $true) {
        [Console]::Out.WriteLine('RECOVER_NOOP terminal=true')
        return 0
    }
    $safeAtt = $attemptLock -replace '[^A-Za-z0-9._-]', '_'
    $snap = Join-Path $td ('run-host.status.recovered.' + $safeAtt + '.json')
    if (Test-Path -LiteralPath $snap) { $snap = Get-OpRunUniqueArchivePath -BasePath $snap }
    Copy-Item -LiteralPath $statusPath -Destination $snap -ErrorAction Stop
    $nativeVerdict = Get-OpRunNativeVerdict -Td $td
    $exitPath = Join-Path $td 'load_gate.exit'
    $observable = ($status['exit_code_observable'] -eq $true)
    $statusRc = $null
    if ($null -ne $status['load_gate_exit_code']) { try { $statusRc = [int]$status['load_gate_exit_code'] } catch { $statusRc = $null } }
    $existingRc = $null; $existingBad = $false
    if (Test-Path -LiteralPath $exitPath -PathType Leaf) {
        try {
            $rawTxt = [System.IO.File]::ReadAllText($exitPath, [System.Text.Encoding]::ASCII)
            $trim = $rawTxt.Trim()
            if ($trim -notmatch '^-?\d+$') { $existingBad = $true } else { $existingRc = [int]$trim }
        } catch { $existingBad = $true }
    }
    if ($observable -and $null -ne $statusRc) {
        if (Test-Path -LiteralPath $exitPath -PathType Leaf) {
            if (-not $existingBad -and $null -ne $existingRc -and [int]$existingRc -eq [int]$statusRc) {
                Add-OpRunGateLine -Out $outFull -Line ('RECOVER_EXIT_PRESENT_MATCH attempt_id=' + $cfgAttempt + ' rc=' + $statusRc + ' t=' + (Get-OpRunNowIso))
            } else {
                Add-OpRunGateLine -Out $outFull -Line ('RECOVER_EXIT_MISMATCH attempt_id=' + $cfgAttempt + ' existing_bad=' + $existingBad + ' existing_rc=' + [string]$existingRc + ' status_rc=' + [string]$statusRc + ' t=' + (Get-OpRunNowIso))
            }
        } else {
            Write-OpRunAsciiExitAtomic -Path $exitPath -ExitCode $statusRc
            Add-OpRunGateLine -Out $outFull -Line ('RECOVERED_AFTER_HOST_LOSS attempt_id=' + $cfgAttempt + ' host_pid=' + $hostPid + ' action=backfill_load_gate_exit rc=' + $statusRc + ' verdict=' + $nativeVerdict + ' exit_code_observable=true t=' + (Get-OpRunNowIso))
        }
    } else {
        if (Test-Path -LiteralPath $exitPath -PathType Leaf) {
            Add-OpRunGateLine -Out $outFull -Line ('RECOVER_EXIT_PRESENT_UNVERIFIED attempt_id=' + $cfgAttempt + ' existing_present=true exit_code_observable=false status_rc=' + [string]$statusRc + ' t=' + (Get-OpRunNowIso))
        } else {
            Add-OpRunGateLine -Out $outFull -Line ('RECOVERED_AFTER_HOST_LOSS attempt_id=' + $cfgAttempt + ' host_pid=' + $hostPid + ' state=' + [string]$status['state'] + ' verdict=' + $nativeVerdict + ' exit_code=unobservable t=' + (Get-OpRunNowIso))
        }
    }
    $needs = Test-OpRunNeedsCloseout -Td $td -Status $status
    $status['recovered'] = $true
    $status['needs_closeout'] = $needs
    $status['updated_at'] = Get-OpRunNowIso
    Write-OpRunJsonFileAtomic -Path $statusPath -Object $status
    $now = Get-OpRunNowIso
    $ok = Update-OpRunLockFromFile -LockPath $lockPath -AttemptId $attemptLock -Updates @{
        state = 'recovered'; released = $true; released_at = $now; released_by = 'recover'; recovered = $true; needs_closeout = $needs; updated_at = $now
    }
    if (-not $ok) { [Console]::Out.WriteLine('RECOVER_REFUSED lock_update_failed'); return 4 }
    Add-OpRunGateLine -Out $outFull -Line ('RECOVERED_DONE attempt_id=' + $cfgAttempt + ' host_pid=' + $hostPid + ' needs_closeout=' + $needs + ' snapshot=' + $snap + ' t=' + $now)
    return 0
}
