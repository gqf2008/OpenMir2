[CmdletBinding()]
param(
    [string]$Method = 'probe_call',
    [Nullable[int]]$RunTime = $null,
    [int]$TimerMs = 50,
    [int]$DurationSec = 15,
    [string]$Label = '',
    [string]$OutDir = 'E:\UserTemp\t237-a1-spike-runs',
    [string]$BuildRoot = 'E:\UserTemp\t237-a1-spike-out',
    [string]$Configuration = 'Release',
    [switch]$SkipBuild
)
$ErrorActionPreference = 'Stop'
$probeDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$wtRoot = Split-Path -Parent (Split-Path -Parent $probeDir)
$propsPath = Join-Path $probeDir 'outside-build.props'
$csproj = Join-Path $probeDir 'RunCadenceProbe.csproj'
$dll = Join-Path $BuildRoot "bin\RunCadenceProbe\$Configuration\RunCadenceProbe.dll"

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
if ([string]::IsNullOrEmpty($Label)) { $Label = $Method }
$srcDir = Join-Path $wtRoot 'src'
$stamp = Join-Path $OutDir "$Label.pre-run.stamp"
if (Test-Path $stamp) { Remove-Item $stamp -Force }
New-Item -ItemType File -Path $stamp | Out-Null
Start-Sleep -Milliseconds 1200
$stampTime = (Get-Item $stamp).LastWriteTimeUtc

if (-not $SkipBuild) {
    & dotnet build $csproj -c $Configuration -m:2 -p:UseSharedCompilation=false -p:DirectoryBuildPropsPath="$propsPath" -p:T237BuildRoot="$BuildRoot" | Out-Host
    if ($LASTEXITCODE -ne 0) { Write-Host "BUILD_FAILED rc=$LASTEXITCODE"; exit $LASTEXITCODE }
}
if (-not (Test-Path $dll)) { Write-Host "DLL_NOT_FOUND $dll"; exit 4 }

$ndjson = Join-Path $OutDir "$Label.ndjson"
$workDir = Join-Path $OutDir 'workdir'
New-Item -ItemType Directory -Force -Path $workDir | Out-Null

$exeArgs = @('exec', $dll, '--method', $Method, '--timer-ms', "$TimerMs", '--duration-sec', "$DurationSec", '--label', $Label, '--out', $ndjson, '--repo-root', $wtRoot)
if ($null -ne $RunTime) { $exeArgs += @('--run-time', "$RunTime") }

Push-Location $workDir
try {
    $proc = Start-Process -FilePath 'dotnet' -ArgumentList $exeArgs -WorkingDirectory $workDir -PassThru -NoNewWindow -RedirectStandardOutput (Join-Path $OutDir "$Label.stdout.log") -RedirectStandardError (Join-Path $OutDir "$Label.stderr.log")
    $proc.WaitForExit()
    $rc = $proc.ExitCode
} finally {
    Pop-Location
}

# Confirm harness child process exited (Start-Process -Wait already waited on the exact PID)
$stillAlive = Get-Process -Id $proc.Id -ErrorAction SilentlyContinue
$srcTouched = @(Get-ChildItem -Path $srcDir -Recurse -File -Force | Where-Object { $_.LastWriteTimeUtc -gt $stampTime })
$srcPorcelain = @(if (Test-Path (Join-Path $wtRoot ".git")) { git -C $wtRoot status --porcelain -- src/ })

Write-Host "HARNESS_RC=$rc PROCESS_EXITED=$($null -eq $stillAlive) SRC_TOUCHED=$($srcTouched.Count) SRC_PORCELAIN=$($srcPorcelain.Count)"
Get-Content (Join-Path $OutDir "$Label.stderr.log") -Tail 10 | ForEach-Object { Write-Host "STDERR: $_" }
$lastSummary = Get-Content (Join-Path $OutDir "$Label.stdout.log") | Where-Object { $_ -match '^\{' } | Select-Object -Last 1
Write-Host $lastSummary
if ($null -eq $lastSummary) { if ($rc -eq 0) { exit 5 } else { exit $rc } }
$lastSummary | Set-Content -Encoding UTF8 (Join-Path $OutDir "$Label.summary.json")
if ($srcTouched.Count -ne 0 -or $srcPorcelain.Count -ne 0) { exit 3 }
exit $rc
