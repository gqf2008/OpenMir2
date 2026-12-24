[CmdletBinding()]
param(
    [string]$OutDir = 'E:\UserTemp\t237-a1-spike-matrix-1',
    [string]$BuildRoot = 'E:\UserTemp\t237-a1-spike-out'
)
$ErrorActionPreference = 'Stop'
$probeDir = Split-Path -Parent $MyInvocation.MyCommand.Path
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# 1. Build once with all outputs/intermediates outside repo
& (Join-Path $probeDir 'build-spike.ps1') -BuildRoot $BuildRoot
if ($LASTEXITCODE -ne 0) { Write-Host "MATRIX_ABORT_BUILD rc=$LASTEXITCODE"; exit 1 }

$cases = @(
    @{ label = 'probe_rt250_r1'; method = 'probe_call';          rt = $null; timer = 50;  dur = 20; profile = 'oracle250' },
    @{ label = 'probe_rt250_r2'; method = 'probe_call';          rt = $null; timer = 50;  dur = 20; profile = 'oracle250' },
    @{ label = 'probe_rt250_r3'; method = 'probe_call';          rt = $null; timer = 50;  dur = 20; profile = 'oracle250' },
    @{ label = 'dyn_rt250_r1';   method = 'dynamicmethod_call';  rt = $null; timer = 50;  dur = 20; profile = 'oracle250' },
    @{ label = 'dyn_rt250_r2';   method = 'dynamicmethod_call';  rt = $null; timer = 50;  dur = 20; profile = 'oracle250' },
    @{ label = 'dyn_rt250_r3';   method = 'dynamicmethod_call';  rt = $null; timer = 50;  dur = 20; profile = 'oracle250' },
    @{ label = 'probe_rt300';    method = 'probe_call';          rt = 300;  timer = 50;  dur = 16; profile = 'rt300' },
    @{ label = 'dyn_rt300';      method = 'dynamicmethod_call';  rt = 300;  timer = 50;  dur = 16; profile = 'rt300' },
    @{ label = 'red_run0';       method = 'probe_call';          rt = 0;    timer = 50;  dur = 12; profile = 'run0_red' },
    @{ label = 'red_timer200';   method = 'probe_call';          rt = $null; timer = 200; dur = 12; profile = 'timer200_red' }
)

$results = @()
foreach ($c in $cases) {
    Write-Host ("=== RUN {0} method={1} rt={2} timer={3} dur={4}s ===" -f $c.label, $c.method, $c.rt, $c.timer, $c.dur)
    $spArgs = @{
        Method      = $c.method
        TimerMs     = $c.timer
        DurationSec = $c.dur
        Label       = $c.label
        OutDir      = $OutDir
        BuildRoot   = $BuildRoot
        SkipBuild   = $true
    }
    if ($null -ne $c.rt) { $spArgs.RunTime = [int]$c.rt }
    & (Join-Path $probeDir 'run-spike.ps1') @spArgs | Out-Host
    if ($LASTEXITCODE -ne 0) {
        Write-Host ("HARNESS_NONZERO label={0} rc={1}" -f $c.label, $LASTEXITCODE)
        exit 10
    }
    $nd = Join-Path $OutDir ($c.label + '.ndjson')
    $vOut = & python -B (Join-Path $probeDir 'verify_spike.py') $nd --profile $c.profile 2>&1
    $vrc = $LASTEXITCODE
    Write-Host ("VERIFY_PROFILE {0} rc={1} {2}" -f $c.profile, $vrc, ($vOut -join ' '))
    $results += [pscustomobject]@{ label = $c.label; profile = $c.profile; verify_rc = $vrc; verify_json = ($vOut -join "`n") }
}

# 2. Anti-vacuity cross red-checks: healthy oracle250 teeth MUST go RED (rc=1) on collapsed-gate data
#    and run0_red teeth MUST go RED on oracle250 healthy data. Also record exact failed_checks.
$cross = @(
    @{ file = 'red_run0.ndjson';     wrong = 'oracle250'; tag = 'red_run0_vs_oracle250_profile' },
    @{ file = 'red_timer200.ndjson'; wrong = 'oracle250'; tag = 'red_timer200_vs_oracle250_profile' },
    @{ file = 'probe_rt250_r1.ndjson'; wrong = 'run0_red'; tag = 'healthy_rt250_vs_run0_red_profile' }
)
$crossOut = @()
foreach ($x in $cross) {
    $nd = Join-Path $OutDir $x.file
    $co = & python -B (Join-Path $probeDir 'verify_spike.py') $nd --profile $x.wrong 2>&1
    $crc = $LASTEXITCODE
    Write-Host ("CROSS_RED_CHECK {0} expect_rc=1 got_rc={1} {2}" -f $x.tag, $crc, ($co -join ' '))
    $crossOut += [pscustomobject]@{ tag = $x.tag; expected_rc = 1; actual_rc = $crc; json = ($co -join "`n") }
    if ($crc -ne 1) {
        Write-Host ("CROSS_RED_TEETH_SURVIVED tag={0} rc={1}" -f $x.tag, $crc)
        exit 11
    }
}

# Check all matrix profiles passed
foreach ($r in $results) {
    if ($r.verify_rc -ne 0) {
        Write-Host ("MATRIX_PROFILE_FAILED label={0} profile={1}" -f $r.label, $r.profile)
        ($results + $crossOut) | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 (Join-Path $OutDir 'matrix-results.json')
        exit 12
    }
}
($results + $crossOut) | ConvertTo-Json -Depth 6 | Set-Content -Encoding UTF8 (Join-Path $OutDir 'matrix-results.json')
Write-Host 'MATRIX_ALL_GREEN_AND_CROSS_RED_CONFIRMED'
exit 0
