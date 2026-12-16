#requires -Version 7.0
<#
mysql_window_sample.ps1 — DB 阶段 2 A/B 只读 MySQL 采样器（P2-2 / r3 §3 工具 3）。

每 IntervalSec（窗口固定 5s）采样一行 NDJSON 到 -OutFile，直到 -StopFile 出现：
  * mysqld CPU：Get-Counter '\Process(mysqld*)\% Processor Time'（仅记录样本，失败记 cpu_error，
    不伪造 0）；
  * SHOW GLOBAL STATUS 选定键（Threads_connected/Threads_running/Innodb_row_lock_*/Queries/...）；
  * SHOW PROCESSLIST 的 Command/State 计数与 lock/wait 状态行数（不落完整 SQL 文本）；
  * performance_schema.events_statements_summary_by_digest 可用性与 Top SQL（不可用记
    pfs_available=false，不伪造）；
  * 慢日志开关/路径与窗口内新增行数（只读文件；文件共享模式 ReadWrite）。
每行含 schema/kind/t/host/tool_sha256/pid/mysql_host/mysql_port 与采样值。
mysql 子进程 stdout/stderr 用 ReadToEndAsync 并发读 + WaitForExit(15000) 超时；慢日志首次全文
计数作基线，之后按文件字节偏移增量只读新追加字节（不每 5s 全文重读）。

只读约束：所有 SQL 经 Assert-ReadOnlySql 白名单（只允许 SELECT/SHOW/DESCRIBE/DESC/EXPLAIN，
禁止分号多语句与写关键字）；不执行任何 DML/DDL、不写 DB、不起栈、不占端口。
-SelfTest 不连接 MySQL、不执行查询，仅验证白名单/解析/输出 schema。

退出码：-SelfTest 通过 0；失败 1。窗口模式：用法错/OutFile 写失败 2；正常停于 StopFile 0。
自测：pwsh -NoProfile -File tools/analysis/mysql_window_sample.ps1 -SelfTest
#>
[CmdletBinding()]
param(
  [string]$OutFile = "",
  [string]$StopFile = "",
  [int]$IntervalSec = 5,
  [string]$Mysql = "D:\mysql\mariadb-10.11.19-winx64\bin\mysql.exe",
  [switch]$SelfTest,
  [string]$HostAddr = "127.0.0.1",
  [int]$Port = 3306,
  [string]$User = "root",
  [string]$SlowLogFile = ""
)

$ErrorActionPreference = "Continue"

function Get-ToolSha256 {
  param([string]$Path)
  try {
    if ($Path -and (Test-Path -LiteralPath $Path)) {
      return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
    }
  } catch { }
  return "unknown"
}

function Assert-ReadOnlySql {
  param([string]$Sql)
  if (-not $Sql) { throw "empty SQL" }
  $trim = $Sql.Trim()
  if ($trim.Contains(";")) { throw "multi-statement SQL is forbidden: $trim" }
  if (-not ($trim -match '(?i)^(SELECT|SHOW|DESCRIBE|DESC|EXPLAIN)\b')) {
    throw "SQL is not read-only (SELECT/SHOW/DESCRIBE/DESC/EXPLAIN only): $trim"
  }
  if ($trim -match '(?i)\b(INTO\s+OUTFILE|INTO\s+DUMPFILE|FOR\s+UPDATE|LOCK\s+IN\s+SHARE\s+MODE)\b') {
    throw "SQL contains forbidden write/lock clause: $trim"
  }
  return $true
}

function Invoke-ReadOnlyMysql {
  param([string]$Sql)
  [void](Assert-ReadOnlySql -Sql $Sql)
  $psi = [System.Diagnostics.ProcessStartInfo]::new()
  $psi.FileName = $Mysql
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $argList = @("-h", $HostAddr, "-P", [string]$Port, "-u", $User,
               "-N", "-B", "--connect-timeout=5", "-e", $Sql)
  foreach ($a in $argList) { [void]$psi.ArgumentList.Add($a) }
  $p = [System.Diagnostics.Process]::new()
  $p.StartInfo = $psi
  [void]$p.Start()
  # P3：异步读 stdout/stderr，避免任一管道写满阻塞或 WaitForExit 超时失效
  $outTask = $p.StandardOutput.ReadToEndAsync()
  $errTask = $p.StandardError.ReadToEndAsync()
  $exited = $p.WaitForExit(15000)
  if (-not $exited) {
    try { $p.Kill($true) } catch { }
    return @{ ok = $false; rc = -1; rows = @(); error = "mysql query timeout" }
  }
  $stdout = $outTask.GetAwaiter().GetResult()
  $stderr = $errTask.GetAwaiter().GetResult()
  if ($p.ExitCode -ne 0) {
    $msg = (($stderr -split "`r?`n") | Select-Object -First 2) -join " | "
    return @{ ok = $false; rc = $p.ExitCode; rows = @(); error = ("mysql rc=" + $p.ExitCode + " " + $msg) }
  }
  $rows = @()
  if ($stdout) {
    $rows = @(($stdout -split "`r?`n") | Where-Object { $_ -ne "" })
  }
  return @{ ok = $true; rc = 0; rows = $rows; error = $null }
}

function ConvertTo-StatusMap {
  param([string[]]$Rows)
  $map = @{}
  foreach ($row in @($Rows)) {
    if ($null -eq $row -or $row -eq "") { continue }
    $parts = $row -split "`t", 2
    if ($parts.Count -ge 2) { $map[$parts[0]] = $parts[1].Trim() }
  }
  return $map
}

function Get-GlobalStatusSnapshot {
  $keys = @(
    "Threads_connected", "Threads_running", "Innodb_row_lock_current_waits",
    "Innodb_row_lock_waits", "Innodb_row_lock_time", "Queries",
    "Com_select", "Com_update", "Com_insert", "Com_delete", "Uptime", "Slow_queries"
  )
  $res = Invoke-ReadOnlyMysql -Sql "SHOW GLOBAL STATUS"
  if (-not $res.ok) {
    return @{ ok = $false; values = [ordered]@{}; missing = $keys; error = $res.error }
  }
  $all = ConvertTo-StatusMap -Rows $res.rows
  $out = [ordered]@{}
  $missing = @()
  foreach ($k in $keys) {
    if ($all.ContainsKey($k)) {
      $raw = [string]$all[$k]
      $num = 0L
      if ([long]::TryParse($raw, [ref]$num)) { $out[$k] = $num } else { $out[$k] = $raw }
    } else {
      $missing += $k
    }
  }
  return @{ ok = $true; values = $out; missing = $missing; error = $null }
}

function Get-ProcessListSummary {
  param([string[]]$Rows)
  $commands = @{}
  $states = @{}
  $total = 0
  $lockWaitRows = 0
  foreach ($row in @($Rows)) {
    if ($null -eq $row -or $row -eq "") { continue }
    $parts = $row -split "`t"
    if ($parts.Count -lt 7) { continue }
    $total += 1
    $cmd = if ($parts[4]) { $parts[4] } else { "(empty)" }
    $state = if ($parts[6]) { $parts[6] } else { "(empty)" }
    if ($commands.ContainsKey($cmd)) { $commands[$cmd] += 1 } else { $commands[$cmd] = 1 }
    if ($states.ContainsKey($state)) { $states[$state] += 1 } else { $states[$state] = 1 }
    if ($state -match '(?i)lock|wait') { $lockWaitRows += 1 }
  }
  return @{ total = $total; commands = $commands; states = $states; lock_wait_state_rows = $lockWaitRows }
}

function Get-MysqldCpuSnapshot {
  try {
    $sample = Get-Counter -Counter '\Process(mysqld*)\% Processor Time' -ErrorAction Stop
    $instances = @()
    $vals = @()
    foreach ($cs in @($sample.CounterSamples)) {
      if ($cs.InstanceName -eq "_Total") { continue }
      $instances += [string]$cs.InstanceName
      $vals += [double]$cs.CookedValue
    }
    if ($vals.Count -eq 0) {
      return @{ ok = $false; cpu_pct = $null; instances = @(); error = "no mysqld process counter instance" }
    }
    $pct = ($vals | Measure-Object -Sum).Sum
    return @{ ok = $true; cpu_pct = [math]::Round([double]$pct, 3); instances = $instances; error = $null }
  } catch {
    return @{ ok = $false; cpu_pct = $null; instances = @(); error = ("Get-Counter failed: " + $_.Exception.Message) }
  }
}

function Get-PfsSnapshot {
  $cnt = Invoke-ReadOnlyMysql -Sql "SELECT COUNT(*) FROM performance_schema.events_statements_summary_by_digest"
  if (-not $cnt.ok) {
    return @{ pfs_available = $false; error = $cnt.error; top = @() }
  }
  $topRes = Invoke-ReadOnlyMysql -Sql "SELECT SCHEMA_NAME, COUNT_STAR, SUM_TIMER_WAIT FROM performance_schema.events_statements_summary_by_digest ORDER BY SUM_TIMER_WAIT DESC LIMIT 10"
  $top = @()
  if ($topRes.ok) {
    foreach ($row in @($topRes.rows)) {
      $p = $row -split "`t"
      if ($p.Count -ge 3) {
        $top += [ordered]@{ schema = $p[0]; count_star = $p[1]; sum_timer_wait = $p[2] }
      }
    }
  }
  return @{ pfs_available = $true; error = $null; top = $top }
}

function Count-LfBytes {
  param([byte[]]$Buffer, [int]$Count)
  $n = 0
  for ($i = 0; $i -lt $Count; $i++) {
    if ($Buffer[$i] -eq 10) { $n += 1 }
  }
  return $n
}

function Get-SlowLogSnapshot {
  param([hashtable]$Baseline, [string]$OverridePath)
  $varsRes = Invoke-ReadOnlyMysql -Sql "SHOW VARIABLES WHERE Variable_name IN ('slow_query_log','slow_query_log_file','log_output','long_query_time','datadir')"
  $vars = @{}
  if ($varsRes.ok) { $vars = ConvertTo-StatusMap -Rows $varsRes.rows }
  $enabledRaw = if ($vars.ContainsKey("slow_query_log")) { [string]$vars["slow_query_log"] } else { "" }
  $pathRaw = if ($vars.ContainsKey("slow_query_log_file")) { [string]$vars["slow_query_log_file"] } else { "" }
  $datadir = if ($vars.ContainsKey("datadir")) { [string]$vars["datadir"] } else { "" }
  $path = $OverridePath
  if (-not $path -and $pathRaw) {
    if ([System.IO.Path]::IsPathRooted($pathRaw)) { $path = $pathRaw }
    elseif ($datadir) { $path = Join-Path $datadir $pathRaw }
    else { $path = $pathRaw }
  }
  $exists = $false
  $lineCount = $null
  $err = $null
  $offsetBytes = $null
  $readMode = "none"
  if ($path) {
    try {
      if (Test-Path -LiteralPath $path) {
        $exists = $true
        if ((-not $Baseline.ContainsKey("initialized")) -or ($Baseline["path"] -ne $path)) {
          # 首次/换路径：全文计数一次作基线，并记录末尾字节偏移
          $fs = [System.IO.File]::Open($path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read,
                                       [System.IO.FileShare]::ReadWrite)
          try {
            $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8, $true)
            $n = 0
            while ($null -ne $sr.ReadLine()) { $n += 1 }
            $lineCount = $n
            $offsetBytes = [int64]$fs.Length
          } finally { $fs.Dispose() }
          $Baseline["initialized"] = $true
          $Baseline["path"] = $path
          $Baseline["lines"] = [int]$lineCount
          $Baseline["offset"] = [int64]$offsetBytes
          $readMode = "full_baseline"
        } else {
          # 增量：只读 offset 之后的新字节（P3：避免每 5s 全文重读）
          $fs = [System.IO.File]::Open($path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read,
                                       [System.IO.FileShare]::ReadWrite)
          try {
            $lenNow = [int64]$fs.Length
            $prevOffset = [int64]$Baseline["offset"]
            if ($lenNow -lt $prevOffset) {
              # 截断/轮转：重计全文作新基线
              [void]$fs.Seek(0, [System.IO.SeekOrigin]::Begin)
              $sr = [System.IO.StreamReader]::new($fs, [System.Text.Encoding]::UTF8, $true)
              $n = 0
              while ($null -ne $sr.ReadLine()) { $n += 1 }
              $lineCount = $n
              $Baseline["lines"] = [int]$lineCount
              $Baseline["offset"] = $lenNow
              $offsetBytes = $lenNow
              $readMode = "rotated_recount"
            } else {
              [void]$fs.Seek($prevOffset, [System.IO.SeekOrigin]::Begin)
              $remaining = $lenNow - $prevOffset
              $buf = New-Object byte[] 65536
              $added = 0
              while ($remaining -gt 0) {
                $want = [int][math]::Min([int64]$buf.Length, $remaining)
                $got = $fs.Read($buf, 0, $want)
                if ($got -le 0) { break }
                $added += Count-LfBytes -Buffer $buf -Count $got
                $remaining -= $got
              }
              $lineCount = [int]$Baseline["lines"] + $added
              $Baseline["lines"] = [int]$lineCount
              $Baseline["offset"] = $lenNow
              $offsetBytes = $lenNow
              $readMode = "incremental_append"
            }
          } finally { $fs.Dispose() }
        }
      }
    } catch { $err = $_.Exception.Message }
  }
  $baselineLines = $null
  $newLines = $null
  if ($lineCount -ne $null) {
    if ($Baseline.ContainsKey("baseline_lines")) {
      if (-not $Baseline.ContainsKey("baseline_path") -or $Baseline["baseline_path"] -ne $path) {
        $Baseline["baseline_path"] = $path
        $Baseline["baseline_lines"] = [int]$lineCount
      }
    } else {
      $Baseline["baseline_path"] = $path
      $Baseline["baseline_lines"] = [int]$lineCount
    }
    $baselineLines = [int]$Baseline["baseline_lines"]
    $newLines = [math]::Max(0, [int]$lineCount - $baselineLines)
  }

  return [ordered]@{
    enabled = $enabledRaw
    configured_path = $pathRaw
    resolved_path = $path
    exists = $exists
    baseline_lines = $baselineLines
    line_count = $lineCount
    new_lines = $newLines
    offset_bytes = $offsetBytes
    read_mode = $readMode
    log_output = if ($vars.ContainsKey("log_output")) { [string]$vars["log_output"] } else { $null }
    long_query_time = if ($vars.ContainsKey("long_query_time")) { [string]$vars["long_query_time"] } else { $null }
    error = $err
  }
}

function Build-SampleRecord {
  param(
    [string]$Timestamp, [string]$HostName, [string]$ToolSha, [int]$PidValue,
    [string]$MysqlHost, [int]$MysqlPort, [hashtable]$Cpu,
    [hashtable]$GlobalStatus, [hashtable]$ProcessList, [hashtable]$Pfs,
    [System.Collections.IDictionary]$SlowLog, [string[]]$Errors
  )
  return [ordered]@{
    schema = "mysql-window-sample/1"
    kind = "sample"
    t = $Timestamp
    host = $HostName
    tool_sha256 = $ToolSha
    pid = $PidValue
    mysql_host = $MysqlHost
    mysql_port = $MysqlPort
    cpu_pct = if ($Cpu.ok) { $Cpu.cpu_pct } else { $null }
    cpu_instances = @($Cpu.instances)
    cpu_error = $Cpu.error
    global_status = $GlobalStatus.values
    global_status_missing = @($GlobalStatus.missing)
    global_status_error = $GlobalStatus.error
    processlist = [ordered]@{
      total = $ProcessList.total
      commands = $ProcessList.commands
      states = $ProcessList.states
      lock_wait_state_rows = $ProcessList.lock_wait_state_rows
    }
    pfs_available = [bool]$Pfs.pfs_available
    pfs_error = $Pfs.error
    pfs_top = @($Pfs.top)
    slow_log = $SlowLog
    errors = @($Errors)
  }
}

function Add-SampleError {
  param([System.Collections.ArrayList]$Errors, [string]$Message)
  if ($Message) { [void]$Errors.Add($Message) }
}

function Invoke-SelfTest {
  $checks = [System.Collections.ArrayList]::new()
  function Add-Check([string]$Name, [bool]$Cond) {
    [void]$checks.Add(@{ name = $Name; ok = $Cond })
  }
  $allowOk = $true
  foreach ($sql in @("SHOW GLOBAL STATUS", "SHOW PROCESSLIST",
                     "SELECT COUNT(*) FROM performance_schema.events_statements_summary_by_digest",
                     "EXPLAIN SELECT 1", "DESCRIBE mysql.user")) {
    try { [void](Assert-ReadOnlySql -Sql $sql) } catch { $allowOk = $false }
  }
  Add-Check "read-only allowlist accepts SELECT/SHOW/DESCRIBE/EXPLAIN" $allowOk
  $denyOk = $true
  foreach ($sql in @("UPDATE t SET a=1", "DELETE FROM t", "INSERT INTO t VALUES(1)",
                     "DROP TABLE t", "ALTER TABLE t ADD c INT", "CREATE TABLE t(a INT)",
                     "TRUNCATE TABLE t", "REPLACE INTO t VALUES(1)", "CALL p()",
                     "GRANT ALL ON *.* TO x", "SET GLOBAL x=1",
                     "SELECT 1; DROP TABLE t", "SELECT * FROM t INTO OUTFILE 'x'")) {
    $threw = $false
    try { [void](Assert-ReadOnlySql -Sql $sql) } catch { $threw = $true }
    if (-not $threw) { $denyOk = $false }
  }
  Add-Check "read-only allowlist rejects all DML/DDL/multi-statement/outfile" $denyOk

  $pl = Get-ProcessListSummary -Rows @(
    "1`troot`t127.0.0.1`tmir2_test_db_r`tQuery`t5`tWaiting for lock`tSELECT 1",
    "2`troot`t127.0.0.1`tNULL`tSleep`t30`t`tNULL",
    "3`troot`t127.0.0.1`tNULL`tQuery`t1`t`tSELECT 2"
  )
  Add-Check "processlist parser counts total/commands/states/lock-wait" (
    $pl.total -eq 3 -and $pl.commands["Query"] -eq 2 -and $pl.commands["Sleep"] -eq 1 -and
    $pl.states["Waiting for lock"] -eq 1 -and $pl.lock_wait_state_rows -eq 1)

  $st = ConvertTo-StatusMap -Rows @("Threads_connected`t5", "Innodb_row_lock_waits`t2", "Queries`t100")
  Add-Check "global status parser maps tab-separated rows" (
    $st["Threads_connected"] -eq "5" -and $st["Innodb_row_lock_waits"] -eq "2" -and $st["Queries"] -eq "100")

  $cpu = @{ ok = $true; cpu_pct = 42.5; instances = @("mysqld"); error = $null }
  $gs = @{ ok = $true; values = [ordered]@{ Threads_connected = 5L }; missing = @(); error = $null }
  $pf = @{ pfs_available = $false; error = "pfs disabled"; top = @() }
  $sl = [ordered]@{ enabled = "ON"; exists = $true; baseline_lines = 10; line_count = 12; new_lines = 2 }
  $rec = Build-SampleRecord -Timestamp "2026-12-16T12:00:00+08:00" -HostName "HOST" `
    -ToolSha (Get-ToolSha256 -Path $PSCommandPath) -PidValue 123 -MysqlHost "127.0.0.1" -MysqlPort 3306 `
    -Cpu $cpu -GlobalStatus $gs -ProcessList $pl -Pfs $pf -SlowLog $sl -Errors @()
  $json = $rec | ConvertTo-Json -Compress -Depth 8
  $parsed = $json | ConvertFrom-Json
  Add-Check "sample JSON schema has t/host/tool_sha256/cpu/global/processlist/pfs/slow_log" (
    $parsed.schema -eq "mysql-window-sample/1" -and $parsed.kind -eq "sample" -and
    $parsed.t -and $parsed.host -and $parsed.tool_sha256 -and $parsed.cpu_pct -eq 42.5 -and
    $parsed.global_status.Threads_connected -eq 5 -and $parsed.processlist.total -eq 3 -and
    $parsed.pfs_available -eq $false -and $parsed.slow_log.new_lines -eq 2)
  $sha = Get-ToolSha256 -Path $PSCommandPath
  Add-Check "tool sha256 is 64 hex chars" ($sha -match '^[0-9a-f]{64}$')
  $lfBytes = [System.Text.Encoding]::UTF8.GetBytes("a`nb`n")
  Add-Check "slow-log incremental LF counter" ((Count-LfBytes -Buffer $lfBytes -Count $lfBytes.Length) -eq 2)
  Add-Check "Invoke-ReadOnlyMysql uses async ReadToEndAsync + WaitForExit" (
    (Get-Content -Raw -LiteralPath $PSCommandPath) -match 'ReadToEndAsync\(\)' -and
    (Get-Content -Raw -LiteralPath $PSCommandPath) -match 'WaitForExit\(15000\)')

  $cpuFail = @{ ok = $false; cpu_pct = $null; instances = @(); error = "no instance" }
  $rec2 = Build-SampleRecord -Timestamp "t" -HostName "H" -ToolSha $sha -PidValue 1 `
    -MysqlHost "127.0.0.1" -MysqlPort 3306 -Cpu $cpuFail -GlobalStatus $gs -ProcessList $pl `
    -Pfs $pf -SlowLog $sl -Errors @("cpu missing")
  $parsed2 = $rec2 | ConvertTo-Json -Compress -Depth 8 | ConvertFrom-Json
  Add-Check "cpu failure is null + error (not faked as 0)" (
    $null -eq $parsed2.cpu_pct -and $parsed2.cpu_error -eq "no instance" -and
    @($parsed2.errors).Count -eq 1)

  $passed = @($checks | Where-Object { $_.ok }).Count
  foreach ($c in $checks) {
    if ($c.ok) { Write-Host ("PASS " + $c.name) } else { Write-Host ("FAIL " + $c.name) }
  }
  $all = ($passed -eq $checks.Count)
  Write-Host ("mysql_window_sample selftest: " + $(if ($all) { "GREEN $passed/$($checks.Count)" } else { "RED" }))
  if ($all) { return 0 } else { return 1 }
}

if ($SelfTest) {
  $rc = Invoke-SelfTest
  exit $rc
}

if (-not $OutFile -or -not $StopFile) {
  Write-Error "usage: mysql_window_sample.ps1 -OutFile <ndjson> -StopFile <path> [-IntervalSec 5] [-Mysql <mysql.exe>]"
  exit 2
}
if ($IntervalSec -lt 1) {
  Write-Error "IntervalSec must be >= 1"
  exit 2
}
$outDir = Split-Path -Parent $OutFile
if ($outDir -and -not (Test-Path -LiteralPath $outDir)) {
  try { New-Item -ItemType Directory -Force -Path $outDir | Out-Null } catch {
    Write-Error ("cannot create output dir: " + $_.Exception.Message)
    exit 2
  }
}
$toolSha = Get-ToolSha256 -Path $PSCommandPath
$slowBaseline = @{}
$sampleCount = 0
$errorSamples = 0
Write-Output ("MYSQL_SAMPLE_START t=" + (Get-Date).ToString("o") + " tool_sha256=" + $toolSha +
              " out=" + $OutFile + " stop=" + $StopFile + " interval_sec=" + $IntervalSec)
while (-not (Test-Path -LiteralPath $StopFile)) {
  $errors = [System.Collections.ArrayList]::new()
  $cpu = Get-MysqldCpuSnapshot
  Add-SampleError -Errors $errors -Message $cpu.error
  $gs = Get-GlobalStatusSnapshot
  Add-SampleError -Errors $errors -Message $gs.error
  $plRaw = Invoke-ReadOnlyMysql -Sql "SHOW PROCESSLIST"
  if ($plRaw.ok) { $pl = Get-ProcessListSummary -Rows $plRaw.rows }
  else {
    $pl = @{ total = 0; commands = @{}; states = @{}; lock_wait_state_rows = 0 }
    Add-SampleError -Errors $errors -Message $plRaw.error
  }
  $pfs = Get-PfsSnapshot
  if ($pfs.error) { Add-SampleError -Errors $errors -Message $pfs.error }
  $slow = Get-SlowLogSnapshot -Baseline $slowBaseline -OverridePath $SlowLogFile
  if ($slow.error) { Add-SampleError -Errors $errors -Message ("slow_log: " + $slow.error) }
  if ($errors.Count -gt 0) { $errorSamples += 1 }
  $rec = Build-SampleRecord -Timestamp (Get-Date).ToString("o") -HostName $env:COMPUTERNAME `
    -ToolSha $toolSha -PidValue $PID -MysqlHost $HostAddr -MysqlPort $Port `
    -Cpu $cpu -GlobalStatus $gs -ProcessList $pl -Pfs $pfs -SlowLog $slow -Errors $errors.ToArray()
  $line = $rec | ConvertTo-Json -Compress -Depth 8
  try {
    Add-Content -LiteralPath $OutFile -Value $line -Encoding utf8
  } catch {
    Write-Error ("write failed: " + $_.Exception.Message)
    exit 2
  }
  $sampleCount += 1
  $remaining = $IntervalSec
  while ($remaining -gt 0 -and -not (Test-Path -LiteralPath $StopFile)) {
    $step = [math]::Min(1, $remaining)
    Start-Sleep -Seconds $step
    $remaining -= $step
  }
}
Write-Output ("MYSQL_SAMPLE_STOP t=" + (Get-Date).ToString("o") + " samples=" + $sampleCount +
              " error_samples=" + $errorSamples + " tool_sha256=" + $toolSha)
exit 0
