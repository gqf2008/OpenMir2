<#
p01_sentinel_driver.ps1 — P0-1 外部哨兵驱动（只读，pinned；schema p01-dump-marker/1）。

用法：
  pwsh -NoProfile -File tools/botload/p01_sentinel_driver.ps1 --selftest
  pwsh -NoProfile -File tools/botload/p01_sentinel_driver.ps1 -GcDir <dir> -ToolJson <dump_tool.json> \
       -BotExe <BotSrv.exe> -BotExeSha <sha> -TotalExpected 2
  pwsh -NoProfile -File tools/botload/p01_sentinel_driver.ps1 -Finalize -GcDir <dir> -ToolJson <dump_tool.json>

行为：发现 BotSrv PID（按 sha 防抓错，≤120s 无则 driver_done ok=false reason=no_botsrv exit2）；
每 500ms 轮询 gc_ready_<idx>.json（实际 idx、去重）；每点 collect（绝对 exe、≤120s 超时杀进程树、
磁盘预检）；-GateLog 追加 START/done/timeout/disk_insufficient 记录（含 PID+完整命令行，另写
collect_log.ndjson）；marker schema p01-dump-marker/1 额外键 bot_pid/collect_pid/command；
原子写 dump_<idx>.json 并重写 dump_markers.ndjson；收到 driver.stop 后重扫 ready 文件；driver_done.json 按 processed+missing 与 meta 应到 marks/TotalExpected 对账（不一致写
ok=false reason=incomplete_marks）；任何退出路径 driver_done 必存在。-Finalize 为 ready 但无最终
dump_<idx>.json 的 idx 写 dump_missing=true reason=driver_timeout 并必写 driver_done(ok=false)。
#>
param(
    [string]$GcDir = "",
    [string]$ToolJson = "",
    [string]$BotExe = "",
    [string]$BotExeSha = "",
    [string]$GateLog = "",
    [int]$TotalExpected = 2,
    [switch]$Finalize,
    [switch]$Selftest,
    [int]$PidTimeoutSec = 120,
    [int]$CollectTimeoutMs = 120000,
    [int]$PollMs = 500
)

$ErrorActionPreference = "Stop"

$script:MarkerKeys = @(
    "schema", "trigger_index", "snapshot_start_t_ms", "snapshot_start_uptime_ms",
    "gc_done_t_ms", "gc_done_uptime_ms", "dump_start_t_ms", "dump_done_t_ms",
    "dump_timeout_t_ms", "dump_missing", "reason", "file", "bytes",
    "tool_kind", "tool_path", "tool_version", "tool_sha"
)

function Get-NowMs {
    return [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
}

function Write-GateLogLine([string]$Path, [string]$Line) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return }
    try {
        $dir = Split-Path -Parent $Path
        if ($dir -and -not (Test-Path -LiteralPath $dir)) {
            New-Item -ItemType Directory -Force -Path $dir | Out-Null
        }
        [System.IO.File]::AppendAllText($Path, ($Line + "`n"), (New-Object System.Text.UTF8Encoding($false)))
    } catch { }
}

function Get-Sha256Hex([string]$Path) {
    if ([string]::IsNullOrWhiteSpace($Path)) { return $null }
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    try {
        return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
    } catch {
        return $null
    }
}

function Write-TextAtomic([string]$Path, [string]$Text) {
    $dir = Split-Path -Parent $Path
    if ($dir -and -not (Test-Path -LiteralPath $dir)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    $tmp = $Path + ".tmp." + $PID + "." + ([guid]::NewGuid().ToString("N"))
    [System.IO.File]::WriteAllText($tmp, $Text, (New-Object System.Text.UTF8Encoding($false)))
    try {
        [System.IO.File]::Move($tmp, $Path, $true)
    } catch {
        try { [System.IO.File]::Replace($tmp, $Path, $null) } catch { throw }
    }
}

function Write-JsonFileAtomic([string]$Path, $Object) {
    $json = ($Object | ConvertTo-Json -Depth 10 -Compress)
    Write-TextAtomic -Path $Path -Text ($json + "`n")
}

function Get-PropValue($Obj, [string]$Name) {
    if ($null -eq $Obj) { return $null }
    try {
        $p = $Obj.PSObject.Properties[$Name]
        if ($null -eq $p) { return $null }
        return $p.Value
    } catch {
        return $null
    }
}

function Get-ToolInfo([string]$Path) {
    $res = [ordered]@{
        Ok = $false; Reason = "bad_tool_json"; Kind = $null; Path = $null;
        Version = $null; VersionBase = $null; Sha = $null; DumpEstGiB = 7.0
    }
    if ([string]::IsNullOrWhiteSpace($Path) -or -not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        return $res
    }
    try {
        $j = Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json
    } catch {
        return $res
    }
    $kind = [string](Get-PropValue $j "kind")
    $tpath = [string](Get-PropValue $j "path")
    $verRaw = Get-PropValue $j "version_raw"
    if ([string]::IsNullOrWhiteSpace([string]$verRaw)) {
        $verRaw = Get-PropValue $j "version"
    }
    $ver = [string]$verRaw
    $verBase = [string](Get-PropValue $j "version_base")
    $sha = [string](Get-PropValue $j "sha")
    if ($kind -ne "gcdump" -and $kind -ne "dotnet-dump") { $res.Reason = "bad_tool_kind"; return $res }
    if ([string]::IsNullOrWhiteSpace($tpath) -or -not (Test-Path -LiteralPath $tpath -PathType Leaf)) {
        $res.Reason = "bad_tool_path"; return $res
    }
    if ([string]::IsNullOrWhiteSpace($ver)) { $res.Reason = "bad_tool_version"; return $res }
    if ([string]::IsNullOrWhiteSpace($sha)) { $res.Reason = "bad_tool_sha"; return $res }
    $est = 7.0
    $estRaw = Get-PropValue $j "dump_est_gib"
    if ($null -ne $estRaw) {
        try { $est = [double]$estRaw } catch { $est = 7.0 }
    }
    if ($est -le 0) { $est = 7.0 }
    $res.Ok = $true
    $res.Reason = ""
    $res.Kind = $kind
    $res.Path = $tpath
    $res.Version = $ver
    $res.VersionBase = $verBase
    $res.Sha = $sha
    $res.DumpEstGiB = $est
    return $res
}

function Get-DiskNeedGiB([string]$Kind, [double]$DumpEstGiB, [int]$Remaining) {
    if ($Kind -eq "gcdump") { return 5.0 }
    $r = [Math]::Max(1, $Remaining)
    return ($r * $DumpEstGiB + 10.0)
}

function Get-FreeGiB([string]$Dir) {
    try {
        $full = [System.IO.Path]::GetFullPath($Dir)
        $root = [System.IO.Path]::GetPathRoot($full)
        $di = New-Object System.IO.DriveInfo($root)
        return [double]$di.AvailableFreeSpace / 1GB
    } catch {
        return 0.0
    }
}

function New-CollectMarker {
    param(
        [int]$TriggerIndex,
        $Sentinel,
        $Tool,
        $DumpStartMs,
        $DumpDoneMs,
        $DumpTimeoutMs,
        [bool]$DumpMissing,
        [string]$Reason,
        $File,
        [long]$Bytes,
        $BotPid,
        $CollectPid,
        [string]$Command
    )
    $snapStartMs = Get-PropValue $Sentinel "snapshot_start_t_ms"
    $snapStartUp = Get-PropValue $Sentinel "snapshot_start_uptime_ms"
    $gcDoneMs = Get-PropValue $Sentinel "gc_done_t_ms"
    $gcDoneUp = Get-PropValue $Sentinel "gc_done_uptime_ms"
    $m = [ordered]@{
        schema = "p01-dump-marker/1"
        trigger_index = $TriggerIndex
        snapshot_start_t_ms = $snapStartMs
        snapshot_start_uptime_ms = $snapStartUp
        gc_done_t_ms = $gcDoneMs
        gc_done_uptime_ms = $gcDoneUp
        dump_start_t_ms = $DumpStartMs
        dump_done_t_ms = $DumpDoneMs
        dump_timeout_t_ms = $DumpTimeoutMs
        dump_missing = $DumpMissing
        reason = $Reason
        file = $File
        bytes = $Bytes
        tool_kind = if ($Tool -and $Tool.Ok) { $Tool.Kind } else { $null }
        tool_path = if ($Tool -and $Tool.Ok) { $Tool.Path } else { $null }
        tool_version = if ($Tool -and $Tool.Ok) { $Tool.Version } else { $null }
        tool_sha = if ($Tool -and $Tool.Ok) { $Tool.Sha } else { $null }
        bot_pid = $BotPid
        collect_pid = $CollectPid
        command = $Command
    }
    return $m
}

function Rewrite-AggregateMarkers([string]$Dir) {
    $items = @()
    if (Test-Path -LiteralPath $Dir) {
        $files = Get-ChildItem -LiteralPath $Dir -Filter "dump_*.json" -File -ErrorAction SilentlyContinue
        foreach ($f in $files) {
            if ($f.Name -match '^dump_(\d+)\.json$') {
                $idx = [int]$Matches[1]
                $items += [pscustomobject]@{ idx = $idx; path = $f.FullName }
            }
        }
    }
    $lines = New-Object System.Collections.Generic.List[string]
    foreach ($it in ($items | Sort-Object idx)) {
        try {
            $obj = Get-Content -LiteralPath $it.path -Raw -Encoding UTF8 | ConvertFrom-Json
            $lines.Add((($obj | ConvertTo-Json -Depth 10 -Compress)))
        } catch {
            # keep broken marker visible by skipping? fail-closed: add error line
            $lines.Add(([ordered]@{ schema = "p01-aggregate-error"; trigger_index = $it.idx; reason = "unreadable_marker" } | ConvertTo-Json -Compress))
        }
    }
    $text = if ($lines.Count -gt 0) { ($lines -join "`n") + "`n" } else { "" }
    Write-TextAtomic -Path (Join-Path $Dir "dump_markers.ndjson") -Text $text
}

function Write-MarkerAndAggregate([string]$Dir, $Marker) {
    $idx = [int]$Marker.trigger_index
    Write-JsonFileAtomic -Path (Join-Path $Dir ("dump_" + $idx + ".json")) -Object $Marker
    Rewrite-AggregateMarkers -Dir $Dir
}

function Write-DriverDone {
    param(
        [string]$Dir,
        [bool]$Ok,
        [string]$Reason,
        $ProcessedIdx,
        $MissingIdx,
        $ToolSha,
        $ExpectedCount,
        $MetaExpected,
        $TotalExpected
    )
    $done = [ordered]@{
        schema = "p01-driver-done/1"
        ok = $Ok
        reason = $Reason
        processed_idx = @($ProcessedIdx)
        missing_idx = @($MissingIdx)
        tool_sha = $ToolSha
        done_t_ms = (Get-NowMs)
        expected_count = $ExpectedCount
        meta_expected_count = $MetaExpected
        total_expected = $TotalExpected
    }
    Write-JsonFileAtomic -Path (Join-Path $Dir "driver_done.json") -Object $done
    return $done
}

function Get-ExpectedMarkCount([string]$Dir) {
    $p = Join-Path $Dir "mem_gc_dump.ndjson"
    if (-not (Test-Path -LiteralPath $p -PathType Leaf)) { return $null }
    try {
        $lines = Get-Content -LiteralPath $p -Encoding UTF8
        foreach ($ln in $lines) {
            if ($ln.Trim().Length -eq 0) { continue }
            $obj = $ln | ConvertFrom-Json
            if ((Get-PropValue $obj "event") -eq "meta") {
                $active = Get-PropValue $obj "active_marks_ms"
                if ($null -ne $active) {
                    return @($active).Count
                }
                $marks = Get-PropValue $obj "marks_ms"
                $skipped = Get-PropValue $obj "skipped_ms"
                $mc = if ($null -eq $marks) { 0 } else { @($marks).Count }
                $sc = if ($null -eq $skipped) { 0 } else { @($skipped).Count }
                return [Math]::Max(0, $mc - $sc)
            }
        }
    } catch {
        return $null
    }
    return $null
}

function Get-PendingReadyIndices([string]$Dir) {
    $res = @()
    if (-not (Test-Path -LiteralPath $Dir)) { return $res }
    $files = Get-ChildItem -LiteralPath $Dir -Filter "gc_ready_*.json" -File -ErrorAction SilentlyContinue
    foreach ($f in $files) {
        if ($f.Name -match '^gc_ready_(\d+)\.json$') {
            $idx = [int]$Matches[1]
            $final = Join-Path $Dir ("dump_" + $idx + ".json")
            if (-not (Test-Path -LiteralPath $final -PathType Leaf)) {
                $res += $idx
            }
        }
    }
    return @($res | Sort-Object -Unique)
}

function Get-MarkerSummary([string]$Dir) {
    $processed = @()
    $missing = @()
    if (Test-Path -LiteralPath $Dir) {
        $files = Get-ChildItem -LiteralPath $Dir -Filter "dump_*.json" -File -ErrorAction SilentlyContinue
        foreach ($f in $files) {
            if ($f.Name -match '^dump_(\d+)\.json$') {
                $idx = [int]$Matches[1]
                try {
                    $obj = Get-Content -LiteralPath $f.FullName -Raw -Encoding UTF8 | ConvertFrom-Json
                    if ([bool](Get-PropValue $obj "dump_missing")) { $missing += $idx } else { $processed += $idx }
                } catch {
                    $missing += $idx
                }
            }
        }
    }
    return @{ Processed = @($processed | Sort-Object -Unique); Missing = @($missing | Sort-Object -Unique) }
}

function Complete-DriverDone {
    param([string]$Dir, $ToolSha, [int]$TotalExpected)
    $sum = Get-MarkerSummary -Dir $Dir
    $processed = @($sum.Processed)
    $missing = @($sum.Missing)
    $metaExpected = Get-ExpectedMarkCount -Dir $Dir
    $expected = if ($null -ne $metaExpected) { [int]$metaExpected } else { [int]$TotalExpected }
    $all = @($processed + $missing | Sort-Object -Unique)
    $ok = ($all.Count -eq $expected) -and ($processed.Count + $missing.Count -eq $expected)
    if ($ok) {
        for ($i = 0; $i -lt $expected; $i++) {
            if ($all -notcontains $i) { $ok = $false; break }
        }
    }
    if ($all.Count -ne ($processed.Count + $missing.Count)) { $ok = $false }
    $reason = if ($ok) { "" } else { "incomplete_marks" }
    return (Write-DriverDone -Dir $Dir -Ok $ok -Reason $reason -ProcessedIdx $processed -MissingIdx $missing `
        -ToolSha $ToolSha -ExpectedCount $expected -MetaExpected $metaExpected -TotalExpected $TotalExpected)
}

function Stop-ProcessTree($Proc) {
    if ($null -eq $Proc) { return }
    $procId = $null
    try { $procId = $Proc.Id } catch { }
    if ($null -eq $procId) { return }
    try { & taskkill.exe /PID $procId /T /F *> $null } catch { }
    try {
        if (-not $Proc.HasExited) { $Proc.Kill($true) }
    } catch {
        try { if (-not $Proc.HasExited) { $Proc.Kill() } } catch { }
    }
}

function Invoke-CollectProcess {
    param(
        [string]$Exe,
        [string[]]$Arguments,
        [int]$TimeoutMs
    )
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $startMs = Get-NowMs
    $res = [ordered]@{
        TimedOut = $false; ExitCode = $null; StartError = $null;
        StartWallMs = $startMs; EndWallMs = $null; ProcessId = $null;
        StdOut = ""; StdErr = ""
    }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    try {
        foreach ($a in $Arguments) { [void]$psi.ArgumentList.Add([string]$a) }
    } catch {
        $psi.Arguments = (($Arguments | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' ')
    }
    $p = New-Object System.Diagnostics.Process
    $p.StartInfo = $psi
    try {
        [void]$p.Start()
    } catch {
        $res.StartError = $_.Exception.Message
        $res.EndWallMs = Get-NowMs
        return $res
    }
    $res.ProcessId = $p.Id
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    $timedOut = $false
    while (-not $p.HasExited) {
        if ($sw.ElapsedMilliseconds -ge $TimeoutMs) { $timedOut = $true; break }
        Start-Sleep -Milliseconds 50
    }
    if ($timedOut) {
        Stop-ProcessTree -Proc $p
        try { [void]$p.WaitForExit(3000) } catch { }
        $res.TimedOut = $true
    } else {
        try { $p.WaitForExit(3000) | Out-Null } catch { }
        try { $res.ExitCode = $p.ExitCode } catch { }
    }
    try { if ($outTask.Wait(3000)) { $res.StdOut = $outTask.Result } } catch { }
    try { if ($errTask.Wait(3000)) { $res.StdErr = $errTask.Result } } catch { }
    $res.EndWallMs = Get-NowMs
    try { $p.Dispose() } catch { }
    return $res
}

function Find-BotSrvProcess([string]$ExpectedSha, [int]$TimeoutSec) {
    $deadline = [DateTime]::UtcNow.AddSeconds([Math]::Max(0, $TimeoutSec))
    while ($true) {
        $procs = @(Get-Process -Name BotSrv -ErrorAction SilentlyContinue | Sort-Object StartTime -Descending)
        foreach ($p in $procs) {
            $path = $null
            try { $path = $p.Path } catch { $path = $null }
            if ([string]::IsNullOrWhiteSpace($path)) { continue }
            $sha = Get-Sha256Hex $path
            if ($sha -and ([string]::IsNullOrWhiteSpace($ExpectedSha) -or $sha -ieq $ExpectedSha)) {
                return [pscustomobject]@{ Process = $p; Id = $p.Id; Path = $path; Sha = $sha }
            }
        }
        if ([DateTime]::UtcNow -ge $deadline) { return $null }
        Start-Sleep -Milliseconds 300
    }
}

function Get-DriveFreeGiBForDir([string]$Dir) {
    return Get-FreeGiB -Dir $Dir
}

function Invoke-CollectForIndex {
    param(
        [string]$Dir,
        [int]$Idx,
        [string]$SentinelPath,
        $Tool,
        [int]$BotPid,
        [int]$TotalExpected,
        [int]$TimeoutMs,
        [string]$LogPath,
        [string]$GateLogPath = ""
    )
    $sent = $null
    try { $sent = Get-Content -LiteralPath $SentinelPath -Raw -Encoding UTF8 | ConvertFrom-Json } catch { $sent = $null }
    $now = Get-NowMs
    $summaryBefore = Get-MarkerSummary -Dir $Dir
    $closedBefore = @($summaryBefore.Processed).Count + @($summaryBefore.Missing).Count
    $remaining = [Math]::Max(1, $TotalExpected - $closedBefore)
    $needGiB = Get-DiskNeedGiB -Kind $Tool.Kind -DumpEstGiB $Tool.DumpEstGiB -Remaining $remaining
    $freeGiB = Get-DriveFreeGiBForDir -Dir $Dir
    if ($freeGiB -lt $needGiB) {
        $reason = "disk_insufficient"
        $mk = New-CollectMarker -TriggerIndex $Idx -Sentinel $sent -Tool $Tool -DumpStartMs $now `
            -DumpDoneMs $null -DumpTimeoutMs $now -DumpMissing $true -Reason $reason `
            -File $null -Bytes 0 -BotPid $BotPid -CollectPid $null -Command ""
        Write-MarkerAndAggregate -Dir $Dir -Marker $mk
        try { [System.IO.File]::AppendAllText($LogPath, (($mk | ConvertTo-Json -Compress) + "`n"), (New-Object System.Text.UTF8Encoding($false))) } catch { }
        Write-GateLogLine -Path $GateLogPath -Line ("P01_GC_COLLECT idx=" + $Idx + " bot_pid=" + $BotPid + " state=disk_insufficient free_gib=" + [Math]::Round($freeGiB, 3) + " need_gib=" + $needGiB + " tool_kind=" + $Tool.Kind + " tool_sha=" + $Tool.Sha)
        return $mk
    }
    $ext = if ($Tool.Kind -eq "gcdump") { ".gcdump" } else { ".dmp" }
    $outFile = Join-Path $Dir ("dump_" + $Idx + $ext)
    $args = @("collect", "-p", [string]$BotPid, "-o", $outFile)
    $cmdLine = '"' + $Tool.Path + '" ' + (($args | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }) -join ' ')
    $startLineMs = Get-NowMs
    Write-GateLogLine -Path $GateLogPath -Line ("P01_GC_COLLECT_START idx=" + $Idx + " bot_pid=" + $BotPid + " tool_kind=" + $Tool.Kind + " tool_sha=" + $Tool.Sha + " start_t_ms=" + $startLineMs + " command=" + $cmdLine)
    $res = Invoke-CollectProcess -Exe $Tool.Path -Arguments $args -TimeoutMs $TimeoutMs
    $missing = $false
    $reason = ""
    $doneMs = $null
    $markerTimeoutMs = $null
    $mfile = $null
    $mbytes = 0
    if ($res.StartError) {
        $missing = $true
        $reason = "collect_start_failed"
        $doneMs = $res.EndWallMs
    } elseif ($res.TimedOut) {
        $missing = $true
        $reason = "timeout"
        $markerTimeoutMs = [long]$res.StartWallMs + [long]$TimeoutMs
    } else {
        $doneMs = $res.EndWallMs
        $fileExists = Test-Path -LiteralPath $outFile -PathType Leaf
        $size = if ($fileExists) { (Get-Item -LiteralPath $outFile).Length } else { 0 }
        if ($fileExists) { $mfile = $outFile; $mbytes = [long]$size }
        if ($res.ExitCode -ne 0) {
            $missing = $true
            $reason = "collect_exit_" + [string]$res.ExitCode
        } elseif (-not $fileExists -or $size -le 0) {
            $missing = $true
            $reason = "empty_dump"
        }
    }
    $mk = New-CollectMarker -TriggerIndex $Idx -Sentinel $sent -Tool $Tool -DumpStartMs $res.StartWallMs `
        -DumpDoneMs $doneMs -DumpTimeoutMs $markerTimeoutMs -DumpMissing $missing -Reason $reason `
        -File $mfile -Bytes $mbytes -BotPid $BotPid -CollectPid $res.ProcessId -Command $cmdLine
    Write-MarkerAndAggregate -Dir $Dir -Marker $mk
    $logObj = [ordered]@{
        trigger_index = $Idx; bot_pid = $BotPid; collect_pid = $res.ProcessId; command = $cmdLine;
        start_t_ms = $res.StartWallMs; done_t_ms = $doneMs; timeout_t_ms = $markerTimeoutMs;
        dump_missing = $missing; reason = $reason; exit_code = $res.ExitCode;
        file = $mfile; bytes = $mbytes; free_gib_before = [Math]::Round($freeGiB, 3);
        need_gib = $needGiB; tool_sha = $Tool.Sha; t_ms = (Get-NowMs)
    }
    try {
        [System.IO.File]::AppendAllText($LogPath, (($logObj | ConvertTo-Json -Compress) + "`n"), (New-Object System.Text.UTF8Encoding($false)))
    } catch { }
    $state = if ($res.StartError) { "start_failed" } elseif ($res.TimedOut) { "timeout" } else { "done" }
    Write-GateLogLine -Path $GateLogPath -Line ("P01_GC_COLLECT idx=" + $Idx + " bot_pid=" + $BotPid + " collect_pid=" + $res.ProcessId + " state=" + $state + " dump_missing=" + $missing + " reason=" + $reason + " exit_code=" + $res.ExitCode + " start_t_ms=" + $res.StartWallMs + " done_t_ms=" + $doneMs + " timeout_t_ms=" + $markerTimeoutMs + " file=" + $mfile + " bytes=" + $mbytes + " command=" + $cmdLine)
    return $mk
}

function Invoke-DriverLoop {
    param(
        [string]$Dir,
        [int]$PollMs,
        [scriptblock]$CollectAction
    )
    while ($true) {
        $stopping = Test-Path -LiteralPath (Join-Path $Dir "driver.stop") -PathType Leaf
        $pending = @(Get-PendingReadyIndices -Dir $Dir)
        foreach ($idx in $pending) {
            $sentinel = Join-Path $Dir ("gc_ready_" + $idx + ".json")
            & $CollectAction $idx $sentinel
        }
        if ($stopping) {
            # stop 信号后真正重扫 pending（最多 4 轮），处理扫描期间新到的 ready
            for ($round = 0; $round -lt 4; $round++) {
                $again = @(Get-PendingReadyIndices -Dir $Dir)
                if ($again.Count -eq 0) { break }
                foreach ($idx in $again) {
                    $sentinel = Join-Path $Dir ("gc_ready_" + $idx + ".json")
                    & $CollectAction $idx $sentinel
                }
            }
            break
        }
        Start-Sleep -Milliseconds ([Math]::Max(1, $PollMs))
    }
}

function Invoke-FinalizeCore([string]$Dir, [string]$ToolJsonPath) {
    $processed = @()
    $missing = @()
    $toolSha = $null
    try {
        if (-not (Test-Path -LiteralPath $Dir)) {
            New-Item -ItemType Directory -Force -Path $Dir | Out-Null
        }
        $tool = Get-ToolInfo -Path $ToolJsonPath
        if ($tool.Ok) { $toolSha = $tool.Sha }
        $now = Get-NowMs
        $pending = @(Get-PendingReadyIndices -Dir $Dir)
        foreach ($idx in $pending) {
            $sentPath = Join-Path $Dir ("gc_ready_" + $idx + ".json")
            $sent = $null
            try { $sent = Get-Content -LiteralPath $sentPath -Raw -Encoding UTF8 | ConvertFrom-Json } catch { $sent = $null }
            $mk = New-CollectMarker -TriggerIndex $idx -Sentinel $sent -Tool $tool -DumpStartMs $null `
                -DumpDoneMs $null -DumpTimeoutMs $null -DumpMissing $true -Reason "driver_timeout" `
                -File $null -Bytes 0 -BotPid $null -CollectPid $null -Command ""
            Write-MarkerAndAggregate -Dir $Dir -Marker $mk
        }
        Rewrite-AggregateMarkers -Dir $Dir
        $sum = Get-MarkerSummary -Dir $Dir
        $processed = @($sum.Processed)
        $missing = @($sum.Missing)
        $metaExpected = Get-ExpectedMarkCount -Dir $Dir
        Write-DriverDone -Dir $Dir -Ok $false -Reason "driver_timeout" -ProcessedIdx $processed `
            -MissingIdx $missing -ToolSha $toolSha -ExpectedCount 0 -MetaExpected $metaExpected `
            -TotalExpected 0 | Out-Null
        return 0
    } catch {
        try {
            Write-DriverDone -Dir $Dir -Ok $false -Reason ("exception:" + $_.Exception.Message) `
                -ProcessedIdx $processed -MissingIdx $missing -ToolSha $toolSha `
                -ExpectedCount 0 -MetaExpected $null -TotalExpected 0 | Out-Null
        } catch { }
        return 2
    }
}

function Invoke-Selftest {
    $failed = 0
    $passed = 0
    function Check([string]$Name, [bool]$Cond, [string]$Detail = "") {
        if ($Cond) {
            $script:stPassed++
            [Console]::WriteLine("P01_DRIVER PASS " + $Name + (" " + $Detail).TrimEnd())
        } else {
            $script:stFailed++
            [Console]::WriteLine("P01_DRIVER FAIL " + $Name + (" " + $Detail).TrimEnd())
        }
    }
    $script:stPassed = 0
    $script:stFailed = 0
    $root = Join-Path ([System.IO.Path]::GetTempPath()) ("p01-driver-selftest-" + ([guid]::NewGuid().ToString("N")))
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    try {
        $exe = [Environment]::ProcessPath
        $toolPath = Join-Path $root "dump_tool.json"
        $toolObj = [ordered]@{
            kind = "gcdump"; path = $exe; version_raw = "test-tool 1.2.3+abc"; version_base = "test-tool 1.2.3";
            sha = (Get-Sha256Hex $exe); dump_est_gib = 7.2
        }
        Write-JsonFileAtomic -Path $toolPath -Object $toolObj
        $ti = Get-ToolInfo -Path $toolPath
        Check "tool-json-version_raw-nonempty" ($ti.Ok -and $ti.Version -eq "test-tool 1.2.3+abc" -and $ti.Kind -eq "gcdump") ("ver=" + $ti.Version)
        $toolPath2 = Join-Path $root "tool_ver_alias.json"
        Write-JsonFileAtomic -Path $toolPath2 -Object ([ordered]@{ kind = "dotnet-dump"; path = $exe; version = "alias 9+def"; sha = (Get-Sha256Hex $exe) })
        $ti2 = Get-ToolInfo -Path $toolPath2
        Check "tool-json-version-alias" ($ti2.Ok -and $ti2.Version -eq "alias 9+def") ("ver=" + $ti2.Version)
        $toolPathBad = Join-Path $root "tool_no_ver.json"
        Write-JsonFileAtomic -Path $toolPathBad -Object ([ordered]@{ kind = "gcdump"; path = $exe; sha = (Get-Sha256Hex $exe) })
        $tiBad = Get-ToolInfo -Path $toolPathBad
        Check "tool-json-empty-version-rejected" ((-not $tiBad.Ok) -and $tiBad.Reason -eq "bad_tool_version") ("reason=" + $tiBad.Reason)

        $m0 = New-CollectMarker -TriggerIndex 0 -Sentinel ([pscustomobject]@{
            snapshot_start_t_ms = 100; snapshot_start_uptime_ms = 200;
            gc_done_t_ms = 300; gc_done_uptime_ms = 400 }) -Tool $ti -DumpStartMs 1000 -DumpDoneMs 2000 `
            -DumpTimeoutMs $null -DumpMissing $false -Reason "" -File "x.gcdump" -Bytes 42 `
            -BotPid 11 -CollectPid 22 -Command "cmd"
        $d0 = Join-Path $root "atomic"
        New-Item -ItemType Directory -Force -Path $d0 | Out-Null
        Write-MarkerAndAggregate -Dir $d0 -Marker $m0
        $m0File = Join-Path $d0 "dump_0.json"
        $agg0 = Join-Path $d0 "dump_markers.ndjson"
        $tmpLeft = @(Get-ChildItem -LiteralPath $d0 -Filter "*.tmp*" -ErrorAction SilentlyContinue).Count
        $parsed0 = Get-Content -LiteralPath $m0File -Raw -Encoding UTF8 | ConvertFrom-Json
        $keysOk = $true
        foreach ($k in $script:MarkerKeys) {
            if ($null -eq $parsed0.PSObject.Properties[$k]) { $keysOk = $false }
        }
        $aggObj = Get-Content -LiteralPath $agg0 -Raw -Encoding UTF8 | ConvertFrom-Json
        Check "schema-atomic-marker-and-aggregate" ($keysOk -and $parsed0.schema -eq "p01-dump-marker/1" -and
            $parsed0.trigger_index -eq 0 -and $parsed0.dump_missing -eq $false -and $tmpLeft -eq 0 -and
            $aggObj.trigger_index -eq 0 -and $aggObj.tool_version -eq "test-tool 1.2.3+abc") ("keys=" + $keysOk)

        # dedup + actual/dynamic idx numeric sort
        $dd = Join-Path $root "dedup"
        New-Item -ItemType Directory -Force -Path $dd | Out-Null
        foreach ($i in 0, 2, 10) {
            Write-JsonFileAtomic -Path (Join-Path $dd ("gc_ready_" + $i + ".json")) -Object ([ordered]@{ trigger_index = $i })
        }
        Write-JsonFileAtomic -Path (Join-Path $dd "gc_ready_x.json") -Object ([ordered]@{ trigger_index = 99 })
        Copy-Item -LiteralPath $m0File -Destination (Join-Path $dd "dump_0.json")
        $pending = @(Get-PendingReadyIndices -Dir $dd)
        Check "dedup-and-dynamic-idx" (($pending -join ",") -eq "2,10") ("pending=" + ($pending -join ","))

        # disk budgets
        $nG = Get-DiskNeedGiB -Kind "gcdump" -DumpEstGiB 7.2 -Remaining 2
        $nD2 = Get-DiskNeedGiB -Kind "dotnet-dump" -DumpEstGiB 7.2 -Remaining 2
        $nD1 = Get-DiskNeedGiB -Kind "dotnet-dump" -DumpEstGiB 7.2 -Remaining 1
        Check "disk-budget-formulas" ([Math]::Abs($nG - 5.0) -lt 0.001 -and [Math]::Abs($nD2 - 24.4) -lt 0.001 -and [Math]::Abs($nD1 - 17.2) -lt 0.001) ("g=$nG d2=$nD2 d1=$nD1")

        # timeout kills process tree
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $rto = Invoke-CollectProcess -Exe $exe -Arguments @("-NoProfile", "-Command", "Start-Sleep -Seconds 10") -TimeoutMs 500
        $sw.Stop()
        $alive = $false
        if ($rto.ProcessId) { $alive = $null -ne (Get-Process -Id $rto.ProcessId -ErrorAction SilentlyContinue) }
        Check "timeout-kills-collect" ($rto.TimedOut -and -not $alive -and $sw.ElapsedMilliseconds -lt 6000) ("timedOut=" + $rto.TimedOut + " alive=" + $alive + " ms=" + $sw.ElapsedMilliseconds)

        # Finalize => writes missing markers for ready without final + driver_done ok=false reason driver_timeout
        $df = Join-Path $root "finalize"
        New-Item -ItemType Directory -Force -Path $df | Out-Null
        foreach ($i in 0, 2) {
            Write-JsonFileAtomic -Path (Join-Path $df ("gc_ready_" + $i + ".json")) -Object ([ordered]@{
                trigger_index = $i; snapshot_start_t_ms = 100 + $i; snapshot_start_uptime_ms = 200 + $i;
                gc_done_t_ms = 300 + $i; gc_done_uptime_ms = 400 + $i })
        }
        $rcFin = Invoke-FinalizeCore -Dir $df -ToolJsonPath $toolPath
        $fin0 = Get-Content -LiteralPath (Join-Path $df "dump_0.json") -Raw -Encoding UTF8 | ConvertFrom-Json
        $fin2 = Get-Content -LiteralPath (Join-Path $df "dump_2.json") -Raw -Encoding UTF8 | ConvertFrom-Json
        $finDone = Get-Content -LiteralPath (Join-Path $df "driver_done.json") -Raw -Encoding UTF8 | ConvertFrom-Json
        $finAgg = @(Get-Content -LiteralPath (Join-Path $df "dump_markers.ndjson") -Encoding UTF8 | Where-Object { $_.Trim().Length -gt 0 })
        Check "finalize-writes-missing-and-driver_done" ($rcFin -eq 0 -and $fin0.dump_missing -eq $true -and
            $fin0.reason -eq "driver_timeout" -and $null -eq $fin0.dump_start_t_ms -and $null -eq $fin0.dump_timeout_t_ms -and
            $fin2.dump_missing -eq $true -and
            $finDone.ok -eq $false -and $finDone.reason -eq "driver_timeout" -and $finAgg.Count -eq 2) ("ok=" + $finDone.ok + " reason=" + $finDone.reason)

        # stop signal completion + driver_done ok=true (fake collect action writes success marker)
        $ds = Join-Path $root "stopok"
        New-Item -ItemType Directory -Force -Path $ds | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $ds "mem_gc_dump.ndjson"),
            ((@{ event = "meta"; marks_ms = @(1000, 2000); skipped_ms = @(); active_marks_ms = @(1000, 2000); uptime_offset_ms = 0 } | ConvertTo-Json -Compress) + "`n"),
            (New-Object System.Text.UTF8Encoding($false)))
        Write-JsonFileAtomic -Path (Join-Path $ds "gc_ready_0.json") -Object ([ordered]@{
            trigger_index = 0; snapshot_start_t_ms = 100; snapshot_start_uptime_ms = 200;
            gc_done_t_ms = 300; gc_done_uptime_ms = 400 })
        Write-JsonFileAtomic -Path (Join-Path $ds "driver.stop") -Object ([ordered]@{ stop = $true })
        $fakeTool = $ti
        $dsLocal = $ds
        $action = {
            param($idx, $sentPath)
            $sent = Get-Content -LiteralPath $sentPath -Raw -Encoding UTF8 | ConvertFrom-Json
            $mk = New-CollectMarker -TriggerIndex $idx -Sentinel $sent -Tool $fakeTool -DumpStartMs 1000 `
                -DumpDoneMs 1500 -DumpTimeoutMs $null -DumpMissing $false -Reason "" -File ("fake_" + $idx + ".gcdump") `
                -Bytes 10 -BotPid 111 -CollectPid 222 -Command "fake collect"
            Write-MarkerAndAggregate -Dir $dsLocal -Marker $mk
            if ($idx -eq 0) {
                Write-JsonFileAtomic -Path (Join-Path $dsLocal "gc_ready_1.json") -Object ([ordered]@{
                    trigger_index = 1; snapshot_start_t_ms = 101; snapshot_start_uptime_ms = 201;
                    gc_done_t_ms = 301; gc_done_uptime_ms = 401 })
            }
        }.GetNewClosure()
        Invoke-DriverLoop -Dir $ds -PollMs 10 -CollectAction $action
        $doneS = Complete-DriverDone -Dir $ds -ToolSha $ti.Sha -TotalExpected 2
        $doneSFile = Get-Content -LiteralPath (Join-Path $ds "driver_done.json") -Raw -Encoding UTF8 | ConvertFrom-Json
        Check "stop-signal-completion-driver_done-ok" ($doneS.ok -eq $true -and $doneSFile.ok -eq $true -and
            (@($doneSFile.processed_idx) -join ",") -eq "0,1" -and (@($doneSFile.missing_idx).Count -eq 0)) ("done=" + ($doneSFile | ConvertTo-Json -Compress))

        # incomplete marks => driver_done ok=false reason incomplete_marks
        $di = Join-Path $root "incomplete"
        New-Item -ItemType Directory -Force -Path $di | Out-Null
        [System.IO.File]::WriteAllText((Join-Path $di "mem_gc_dump.ndjson"),
            ((@{ event = "meta"; marks_ms = @(1000, 2000); skipped_ms = @(); active_marks_ms = @(1000, 2000); uptime_offset_ms = 0 } | ConvertTo-Json -Compress) + "`n"),
            (New-Object System.Text.UTF8Encoding($false)))
        Write-JsonFileAtomic -Path (Join-Path $di "gc_ready_0.json") -Object ([ordered]@{
            trigger_index = 0; snapshot_start_t_ms = 100; snapshot_start_uptime_ms = 200;
            gc_done_t_ms = 300; gc_done_uptime_ms = 400 })
        Write-JsonFileAtomic -Path (Join-Path $di "driver.stop") -Object ([ordered]@{ stop = $true })
        $diDir = $di
        $action2 = {
            param($idx, $sentPath)
            $sent = Get-Content -LiteralPath $sentPath -Raw -Encoding UTF8 | ConvertFrom-Json
            $mk = New-CollectMarker -TriggerIndex $idx -Sentinel $sent -Tool $fakeTool -DumpStartMs 1000 `
                -DumpDoneMs 1500 -DumpTimeoutMs $null -DumpMissing $false -Reason "" -File "fake" -Bytes 1 `
                -BotPid 1 -CollectPid 2 -Command "fake"
            Write-MarkerAndAggregate -Dir $diDir -Marker $mk
        }.GetNewClosure()
        Invoke-DriverLoop -Dir $di -PollMs 10 -CollectAction $action2
        $doneI = Complete-DriverDone -Dir $di -ToolSha $ti.Sha -TotalExpected 2
        Check "incomplete-marks-driver_done-false" ($doneI.ok -eq $false -and $doneI.reason -eq "incomplete_marks" -and
            (@($doneI.processed_idx) -join ",") -eq "0") ("done=" + ($doneI | ConvertTo-Json -Compress))

        # no_botsrv helper returns null fast
        $nb = Find-BotSrvProcess -ExpectedSha "0000000000000000000000000000000000000000000000000000000000000000" -TimeoutSec 0
        $dnbDir = Join-Path $root "nobotsrv"
        New-Item -ItemType Directory -Force -Path $dnbDir | Out-Null
        $dnb = Write-DriverDone -Dir $dnbDir -Ok $false -Reason "no_botsrv" -ProcessedIdx @() -MissingIdx @() `
            -ToolSha $ti.Sha -ExpectedCount 0 -MetaExpected $null -TotalExpected 2
        Check "no-botsrv-fast-null-and-done" ($null -eq $nb -and $dnb.ok -eq $false -and $dnb.reason -eq "no_botsrv" -and
            (Test-Path -LiteralPath (Join-Path $dnbDir "driver_done.json"))) "ok"

        # GateLog line on disk_insufficient + marker extra keys noted
        $dg = Join-Path $root "gatelog"
        New-Item -ItemType Directory -Force -Path $dg | Out-Null
        $sentG = Join-Path $dg "gc_ready_0.json"
        Write-JsonFileAtomic -Path $sentG -Object ([ordered]@{ trigger_index = 0; snapshot_start_t_ms = 100;
            snapshot_start_uptime_ms = 200; gc_done_t_ms = 300; gc_done_uptime_ms = 400 })
        $toolHi = @{ Ok = $true; Kind = "dotnet-dump"; Path = $exe; Version = "hi 1+abc";
            Sha = (Get-Sha256Hex $exe); DumpEstGiB = 1000000.0 }
        $gatePath = Join-Path $dg "gate.log"
        $clogPath = Join-Path $dg "collect_log.ndjson"
        $mkDisk = Invoke-CollectForIndex -Dir $dg -Idx 0 -SentinelPath $sentG -Tool $toolHi -BotPid 4321 `
            -TotalExpected 2 -TimeoutMs 5000 -LogPath $clogPath -GateLogPath $gatePath
        $gateText = if (Test-Path -LiteralPath $gatePath) { Get-Content -LiteralPath $gatePath -Raw -Encoding UTF8 } else { "" }
        Check "gatelog-disk-insufficient-and-marker-extra-keys" ($mkDisk.dump_missing -eq $true -and
            $mkDisk.reason -eq "disk_insufficient" -and $mkDisk.bot_pid -eq 4321 -and
            $gateText -match "P01_GC_COLLECT idx=0 bot_pid=4321 state=disk_insufficient") ("gate=" + $gateText.Trim())

        # GateLog START + done on a real (failing) child process (cmd.exe rejects 'collect')
        $dg2 = Join-Path $root "gatelog2"
        New-Item -ItemType Directory -Force -Path $dg2 | Out-Null
        $sentG2 = Join-Path $dg2 "gc_ready_0.json"
        Write-JsonFileAtomic -Path $sentG2 -Object ([ordered]@{ trigger_index = 0; snapshot_start_t_ms = 100;
            snapshot_start_uptime_ms = 200; gc_done_t_ms = 300; gc_done_uptime_ms = 400 })
        $toolFail = @{ Ok = $true; Kind = "gcdump"; Path = $exe; Version = "pwsh";
            Sha = (Get-Sha256Hex $exe); DumpEstGiB = 7.2 }
        $gatePath2 = Join-Path $dg2 "gate.log"
        $clogPath2 = Join-Path $dg2 "collect_log.ndjson"
        $mkFail = Invoke-CollectForIndex -Dir $dg2 -Idx 0 -SentinelPath $sentG2 -Tool $toolFail -BotPid 9876 `
            -TotalExpected 1 -TimeoutMs 10000 -LogPath $clogPath2 -GateLogPath $gatePath2
        $gateText2 = if (Test-Path -LiteralPath $gatePath2) { Get-Content -LiteralPath $gatePath2 -Raw -Encoding UTF8 } else { "" }
        $logExists2 = Test-Path -LiteralPath $clogPath2
        Check "gatelog-start-done-and-collect-log" ($mkFail.dump_missing -eq $true -and
            $null -ne $mkFail.collect_pid -and -not [string]::IsNullOrWhiteSpace([string]$mkFail.command) -and
            $logExists2 -and $gateText2 -match "P01_GC_COLLECT_START idx=0 bot_pid=9876" -and
            $gateText2 -match "state=done" -and $gateText2 -match "collect_pid=" -and
            $gateText2 -match "collect -p 9876") ("gate=" + $gateText2.Trim())
    } finally {
        try { if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force } } catch { }
    }
    [Console]::WriteLine("P01_DRIVER SELFTEST " + $(if ($script:stFailed -eq 0) { "PASS" } else { "FAIL" }) + ": passed=" + $script:stPassed + " failed=" + $script:stFailed)
    if ($script:stFailed -eq 0) { return 0 } else { return 1 }
}

if ($Selftest) {
    exit (Invoke-Selftest)
}

if ([string]::IsNullOrWhiteSpace($GcDir)) {
    Write-Error "GcDir required"
    exit 2
}
$GcDir = [System.IO.Path]::GetFullPath($GcDir)

if ($Finalize) {
    exit (Invoke-FinalizeCore -Dir $GcDir -ToolJsonPath $ToolJson)
}

$doneWritten = $false
try {
    if (-not (Test-Path -LiteralPath $GcDir)) {
        New-Item -ItemType Directory -Force -Path $GcDir | Out-Null
    }
    $tool = Get-ToolInfo -Path $ToolJson
    if (-not $tool.Ok) {
        Write-DriverDone -Dir $GcDir -Ok $false -Reason $tool.Reason -ProcessedIdx @() -MissingIdx @() `
            -ToolSha $null -ExpectedCount 0 -MetaExpected $null -TotalExpected $TotalExpected | Out-Null
        $doneWritten = $true
        Write-Output ("P01_DRIVER RED tool=" + $tool.Reason)
        exit 2
    }
    $found = Find-BotSrvProcess -ExpectedSha $BotExeSha -TimeoutSec $PidTimeoutSec
    if ($null -eq $found) {
        Write-DriverDone -Dir $GcDir -Ok $false -Reason "no_botsrv" -ProcessedIdx @() -MissingIdx @() `
            -ToolSha $tool.Sha -ExpectedCount 0 -MetaExpected $null -TotalExpected $TotalExpected | Out-Null
        $doneWritten = $true
        Write-Output "P01_DRIVER RED no_botsrv"
        exit 2
    }
    $botPid = [int]$found.Id
    Write-Output ("P01_DRIVER BotSrv pid=" + $botPid + " path=" + $found.Path + " sha=" + $found.Sha + " tool=" + $tool.Kind + " version=" + $tool.Version)
    $logPath = Join-Path $GcDir "collect_log.ndjson"
    $dirLocal = $GcDir
    $toolLocal = $tool
    $timeoutLocal = $CollectTimeoutMs
    $totalLocal = $TotalExpected
    $logLocal = $logPath
    $gateLocal = $GateLog
    $action = {
        param($idx, $sentPath)
        Invoke-CollectForIndex -Dir $dirLocal -Idx $idx -SentinelPath $sentPath -Tool $toolLocal `
            -BotPid $botPid -TotalExpected $totalLocal -TimeoutMs $timeoutLocal -LogPath $logLocal `
            -GateLogPath $gateLocal | Out-Null
    }.GetNewClosure()
    Invoke-DriverLoop -Dir $GcDir -PollMs $PollMs -CollectAction $action
    $done = Complete-DriverDone -Dir $GcDir -ToolSha $tool.Sha -TotalExpected $TotalExpected
    $doneWritten = $true
    Write-Output ("P01_DRIVER DONE ok=" + $done.ok + " reason=" + $done.reason + " processed=" + ((@($done.processed_idx)) -join ",") + " missing=" + ((@($done.missing_idx)) -join ","))
    if ($done.ok) { exit 0 } else { exit 1 }
} catch {
    $msg = "exception:" + $_.Exception.Message
    try {
        if (-not $doneWritten -and (Test-Path -LiteralPath $GcDir)) {
            Write-DriverDone -Dir $GcDir -Ok $false -Reason $msg -ProcessedIdx @() -MissingIdx @() `
                -ToolSha $null -ExpectedCount 0 -MetaExpected $null -TotalExpected $TotalExpected | Out-Null
        }
    } catch { }
    Write-Output ("P01_DRIVER RED " + $msg)
    exit 2
}
