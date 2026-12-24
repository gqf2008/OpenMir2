[CmdletBinding()]
param(
    [ValidateSet('probe_call', 'dynamicmethod_call')][string]$Method = 'probe_call',
    [ValidateSet('full', 'nonfull')][string]$HpGroup = 'full',
    [Nullable[int]]$RunTime = $null,
    [int]$TimerMs = 50,
    [int]$DurationSec = 20,
    [ValidateSet('smoke', 'formal')][string]$Mode = 'smoke',
    [int]$ActionIntervalMs = 0,
    [string]$Label = '',
    [Parameter(Mandatory = $true)][string]$OutDir,
    [Parameter(Mandatory = $true)][string]$BuildRoot,
    [string]$CleanLoadGoToken = '',
    [string]$BypassNote = '',
    [switch]$PriorityAboveNormal
)
$ErrorActionPreference = 'Stop'
# Zero deletion anywhere. Refuses non-empty or in-repo OutDir with rc=2 before creating anything.
$probeDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$wtRoot = Split-Path -Parent (Split-Path -Parent $probeDir)
$outFull = [System.IO.Path]::GetFullPath($OutDir)
$wtNorm = $wtRoot.TrimEnd('\') + '\'

if ($outFull.StartsWith($wtNorm, [System.StringComparison]::OrdinalIgnoreCase)) {
    Write-Host "REFUSE: OutDir is inside worktree: $outFull"
    exit 2
}
if (Test-Path -LiteralPath $outFull) {
    if (@(Get-ChildItem -LiteralPath $outFull -Force).Count -gt 0) {
        Write-Host "REFUSE: OutDir already exists and is non-empty: $outFull"
        exit 2
    }
}
if ($Mode -eq 'smoke' -and $DurationSec -gt 20) {
    Write-Host 'REFUSE: smoke DurationSec > 20 forbidden'
    exit 2
}
if ($Mode -eq 'formal' -and [string]::IsNullOrWhiteSpace($CleanLoadGoToken)) {
    Write-Host 'REFUSE: formal mode requires CleanLoadGoToken (Leader CLEAN_LOAD_GO)'
    exit 2
}

$receiptPath = Join-Path $BuildRoot 'build-receipt.json'
if (-not (Test-Path -LiteralPath $receiptPath)) { Write-Host "BUILD_RECEIPT_MISSING $receiptPath"; exit 4 }
$receipt = Get-Content -LiteralPath $receiptPath -Raw | ConvertFrom-Json
$dll = $receipt.DllPath
if (-not (Test-Path -LiteralPath $dll)) { Write-Host "DLL_NOT_FOUND $dll"; exit 4 }

[void][System.IO.Directory]::CreateDirectory($outFull)
$workDir = Join-Path $outFull 'workdir'
[void][System.IO.Directory]::CreateDirectory($workDir)
if ([string]::IsNullOrWhiteSpace($Label)) { $Label = $Method }
$ndjson = Join-Path $outFull "$Label.ndjson"
$stdoutLog = Join-Path $outFull "$Label.stdout.log"
$stderrLog = Join-Path $outFull "$Label.stderr.log"

function Get-LoadSnapshot {
    $procs = @(Get-CimInstance Win32_Process -Filter "Name='cargo.exe' OR Name='rustc.exe' OR Name='MSBuild.exe' OR Name='dotnet.exe'" -ErrorAction SilentlyContinue |
        Where-Object { $_.ProcessId -ne $PID } |
        Select-Object ProcessId, Name, CommandLine)
    $cargo = @($procs | Where-Object { $_.Name -eq 'cargo.exe' }).Count
    $rustc = @($procs | Where-Object { $_.Name -eq 'rustc.exe' }).Count
    $msbuild = @($procs | Where-Object { $_.Name -eq 'MSBuild.exe' }).Count
    $dotnetBuild = @($procs | Where-Object { $_.Name -eq 'dotnet.exe' -and ($_.CommandLine -match 'build|clippy|test|msbuild|restore') }).Count
    return [pscustomobject]@{
        TimestampUtc      = (Get-Date).ToUniversalTime().ToString('o')
        CargoCount        = $cargo
        RustcCount        = $rustc
        MSBuildCount      = $msbuild
        DotNetBuildLike   = $dotnetBuild
        HeavyCompileTotal = ($cargo + $rustc + $msbuild)
    }
}

$srcDir = Join-Path $wtRoot 'src'
$binObjBefore = @(Get-ChildItem -Path $srcDir -Recurse -Directory -Force | Where-Object { $_.Name -eq 'bin' -or $_.Name -eq 'obj' }).Count
$loadBefore = Get-LoadSnapshot
$loadBefore | ConvertTo-Json -Depth 4 | ForEach-Object { [System.IO.File]::WriteAllText((Join-Path $outFull 'load-before.json'), $_, [System.Text.UTF8Encoding]::new($false)) }

$exeArgs = @('exec', $dll, '--method', $Method, '--hp-group', $HpGroup, '--timer-ms', "$TimerMs", '--duration-sec', "$DurationSec", '--mode', $Mode, '--label', $Label, '--action-interval-ms', "$ActionIntervalMs", '--out', $ndjson, '--repo-root', $wtRoot)
if ($null -ne $RunTime) { $exeArgs += @('--run-time', "$RunTime") }
if ($Mode -eq 'formal') { $exeArgs += @('--clean-load-go-token', $CleanLoadGoToken) }
if (-not [string]::IsNullOrWhiteSpace($BypassNote)) { $exeArgs += @('--bypass-note', $BypassNote) }
if ($PriorityAboveNormal -or $Mode -eq 'formal') { $exeArgs += '--priority-above-normal' }

$proc = Start-Process -FilePath 'dotnet' -ArgumentList $exeArgs -WorkingDirectory $workDir -PassThru -NoNewWindow -RedirectStandardOutput $stdoutLog -RedirectStandardError $stderrLog
if ($PriorityAboveNormal -or $Mode -eq 'formal') {
    try { $proc.PriorityClass = [System.Diagnostics.ProcessPriorityClass]::AboveNormal } catch { Write-Host "PRIORITY_SET_WARN $($_.Exception.Message)" }
}
$null = $proc.Handle
$proc.WaitForExit()
$proc.Refresh()
$rc = $proc.ExitCode
if ($null -eq $rc) { $rc = 99 }
$processExited = $proc.HasExited

$loadAfter = Get-LoadSnapshot
$loadAfter | ConvertTo-Json -Depth 4 | ForEach-Object { [System.IO.File]::WriteAllText((Join-Path $outFull 'load-after.json'), $_, [System.Text.UTF8Encoding]::new($false)) }
$binObjAfter = @(Get-ChildItem -Path $srcDir -Recurse -Directory -Force | Where-Object { $_.Name -eq 'bin' -or $_.Name -eq 'obj' }).Count
$srcPorcelain = @(& git -C $wtRoot status --porcelain -- src/)
$srcUntracked = @(& git -C $wtRoot ls-files --others --exclude-standard src/)

$summary = $null
if (Test-Path -LiteralPath $stdoutLog) {
    $lastLine = Get-Content -LiteralPath $stdoutLog | Where-Object { $_ -match '^\{' } | Select-Object -Last 1
    if ($lastLine) { $summary = ($lastLine | ConvertFrom-Json) }
}
$stderrTail = if (Test-Path -LiteralPath $stderrLog) { @(Get-Content -LiteralPath $stderrLog -Tail 10) } else { @() }
$stderrTail | ForEach-Object { Write-Host "STDERR: $_" }

$runResult = [pscustomobject]@{
    Label                 = $Label
    Mode                  = $Mode
    HarnessRc             = $rc
    ProcessExited         = $processExited
    OutDir                = $outFull
    Ndjson                = $ndjson
    SrcBinObjCountBefore  = $binObjBefore
    SrcBinObjCountAfter   = $binObjAfter
    SrcPorcelainCount     = $srcPorcelain.Count
    SrcUntrackedCount     = $srcUntracked.Count
    LoadBefore            = $loadBefore
    LoadAfter             = $loadAfter
    Summary               = $summary
}
$runResultPath = Join-Path $outFull 'run-result.json'
[System.IO.File]::WriteAllText($runResultPath, ($runResult | ConvertTo-Json -Depth 8), [System.Text.UTF8Encoding]::new($false))

Write-Host "HP_RUN label=$Label mode=$Mode rc=$rc exited=$processExited srcPorcelain=$($srcPorcelain.Count) binObjDelta=$($binObjAfter - $binObjBefore) loadBeforeHeavy=$($loadBefore.HeavyCompileTotal)"
if ($null -ne $summary) {
    Write-Host ($summary | ConvertTo-Json -Compress -Depth 4)
}
if ($srcPorcelain.Count -ne 0 -or $srcUntracked.Count -ne 0 -or $binObjAfter -ne $binObjBefore) { exit 3 }
if ($null -eq $summary) { exit 5 }
exit $rc
