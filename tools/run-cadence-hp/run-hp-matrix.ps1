[CmdletBinding()]
param(
    [string]$WorkRoot = '',
    [switch]$IncludeFormal3x120s,
    [string]$CleanLoadGoToken = ''
)
$ErrorActionPreference = 'Stop'
function Get-Sha256HexFile([string]$Path) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
    try {
        return ([System.BitConverter]::ToString($sha.ComputeHash($fs))).Replace('-', '').ToLowerInvariant()
    } finally {
        $fs.Dispose()
        $sha.Dispose()
    }
}
# Zero deletion anywhere. Phase 2 (formal 3x120s) is hard-locked unless BOTH -IncludeFormal3x120s
# AND a non-empty -CleanLoadGoToken (Leader CLEAN_LOAD_GO) are supplied explicitly.
if ($IncludeFormal3x120s -and [string]::IsNullOrWhiteSpace($CleanLoadGoToken)) {
    Write-Host 'REFUSE: -IncludeFormal3x120s requires -CleanLoadGoToken from Leader CLEAN_LOAD_GO'
    exit 2
}
if (-not $IncludeFormal3x120s -and -not [string]::IsNullOrWhiteSpace($CleanLoadGoToken)) {
    Write-Host 'REFUSE: -CleanLoadGoToken given without -IncludeFormal3x120s'
    exit 2
}
if ([string]::IsNullOrWhiteSpace($WorkRoot)) {
    $WorkRoot = 'E:\UserTemp\t237-hp-pace-matrix-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
}
$workFull = [System.IO.Path]::GetFullPath($WorkRoot)
if (Test-Path -LiteralPath $workFull) {
    if (@(Get-ChildItem -LiteralPath $workFull -Force).Count -gt 0) {
        Write-Host "REFUSE: WorkRoot already exists and is non-empty: $workFull"
        exit 2
    }
} else {
    [void][System.IO.Directory]::CreateDirectory($workFull)
}

$probeDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$wtRoot = Split-Path -Parent (Split-Path -Parent $probeDir)
$wtNorm = $wtRoot.TrimEnd('\') + '\'
if ($workFull.StartsWith($wtNorm, [System.StringComparison]::OrdinalIgnoreCase)) {
    Write-Host "REFUSE: WorkRoot is inside worktree: $workFull"
    exit 2
}

$buildScript = Join-Path $probeDir 'build-hp.ps1'
$runScript = Join-Path $probeDir 'run-hp.ps1'
$manifestScript = Join-Path $probeDir 'Get-SrcManifest.ps1'
$verifyPy = Join-Path $probeDir 'verify_hp.py'
$buildRoot = Join-Path $workFull 'build'
$runsRoot = Join-Path $workFull 'runs'
[void][System.IO.Directory]::CreateDirectory($runsRoot)

$gitHead = (& git -C $wtRoot rev-parse HEAD).Trim()
$srcBefore = & $manifestScript -SrcDir (Join-Path $wtRoot 'src')

# 1. Build once with fresh out-of-repo BuildRoot
& powershell.exe -NoProfile -ExecutionPolicy Bypass -File $buildScript -BuildRoot $buildRoot
$buildRc = $LASTEXITCODE
if ($buildRc -ne 0) {
    Write-Host "MATRIX_ABORT_BUILD rc=$buildRc"
    exit 1
}
$receipt = Get-Content -LiteralPath (Join-Path $buildRoot 'build-receipt.json') -Raw | ConvertFrom-Json
$dll = $receipt.DllPath

# 2. Parameter refusal guards (all before timing runs, fresh paths, zero files left in repo)
$guards = @()
# 2a. --help must exit 0
$helpOut = & dotnet exec $dll --help
$helpRc = $LASTEXITCODE
$guards += [pscustomobject]@{ name = 'csharp_help_rc0'; expected_rc = 0; actual_rc = $helpRc; pass = ($helpRc -eq 0) }

# 2b. Existing non-empty target file refusal (rc=2, sentinel bytes unchanged)
$sentinelPath = Join-Path $runsRoot 'guard-existing-sentinel.ndjson'
$sentinelText = 'SENTINEL-DO-NOT-OVERWRITE-16'
[System.IO.File]::WriteAllText($sentinelPath, $sentinelText, [System.Text.UTF8Encoding]::new($false))
$sentinelShaBefore = (Get-Sha256HexFile $sentinelPath)
$gOut = & dotnet exec $dll --method probe_call --mode smoke --duration-sec 1 --out $sentinelPath --repo-root $wtRoot
$gRc = $LASTEXITCODE
$sentinelShaAfter = (Get-Sha256HexFile $sentinelPath)
$guards += [pscustomobject]@{ name = 'existing_out_refused_unchanged_rc2'; expected_rc = 2; actual_rc = $gRc; pass = ($gRc -eq 2 -and $sentinelShaBefore -eq $sentinelShaAfter) }

# 2c. smoke duration >20s refusal
$g21Path = Join-Path $runsRoot 'guard-must-not-exist-21s.ndjson'
$gOut21 = & dotnet exec $dll --mode smoke --duration-sec 21 --out $g21Path --repo-root $wtRoot
$g21Rc = $LASTEXITCODE
$guards += [pscustomobject]@{ name = 'smoke_over20s_refused_rc2_no_file'; expected_rc = 2; actual_rc = $g21Rc; pass = ($g21Rc -eq 2 -and -not (Test-Path -LiteralPath $g21Path)) }

# 2d. formal mode without CLEAN_LOAD_GO token refusal
$gFormalPath = Join-Path $runsRoot 'guard-must-not-exist-formal.ndjson'
$gOutFormal = & dotnet exec $dll --mode formal --duration-sec 120 --out $gFormalPath --repo-root $wtRoot
$gFormalRc = $LASTEXITCODE
$guards += [pscustomobject]@{ name = 'formal_without_go_token_refused_rc2_no_file'; expected_rc = 2; actual_rc = $gFormalRc; pass = ($gFormalRc -eq 2 -and -not (Test-Path -LiteralPath $gFormalPath)) }

# 2e. --out inside repo root refusal
$gRepoOut = Join-Path $wtRoot 'hp-pace-guard-must-not-exist.ndjson'
$gOutRepo = & dotnet exec $dll --mode smoke --duration-sec 1 --out $gRepoOut --repo-root $wtRoot
$gRepoRc = $LASTEXITCODE
$guards += [pscustomobject]@{ name = 'out_inside_repo_refused_rc2_no_file'; expected_rc = 2; actual_rc = $gRepoRc; pass = ($gRepoRc -eq 2 -and -not (Test-Path -LiteralPath $gRepoOut)) }

$guardsOk = @($guards | Where-Object { -not $_.pass }).Count -eq 0
foreach ($g in $guards) {
    Write-Host ("GUARD {0} expect_rc={1} got_rc={2} pass={3}" -f $g.name, $g.expected_rc, $g.actual_rc, $g.pass)
}
if (-not $guardsOk) {
    $guards | ConvertTo-Json -Depth 4 | ForEach-Object { [System.IO.File]::WriteAllText((Join-Path $workFull 'guard-results.json'), $_, [System.Text.UTF8Encoding]::new($false)) }
    Write-Host 'GUARD_TEETH_FAILED'
    exit 13
}

# 3. Smoke measurement cases (every run has duration <=20s and meta mode='smoke')
$mainCases = @(
    @{ label = 'smoke_probe_full_main';    method = 'probe_call';          hp = 'full';    rt = $null; timer = 50;  dur = 20; action = 0;    formal_profile = 'oracle250_full' },
    @{ label = 'smoke_dyn_full_main';      method = 'dynamicmethod_call';  hp = 'full';    rt = $null; timer = 50;  dur = 20; action = 0;    formal_profile = 'oracle250_full' },
    @{ label = 'smoke_probe_nonfull_main'; method = 'probe_call';          hp = 'nonfull'; rt = $null; timer = 50;  dur = 20; action = 0;    formal_profile = 'oracle250_nonfull' },
    @{ label = 'smoke_dyn_nonfull_main';   method = 'dynamicmethod_call';  hp = 'nonfull'; rt = $null; timer = 50;  dur = 20; action = 0;    formal_profile = 'oracle250_nonfull' }
)
$actionCases = @(
    @{ label = 'smoke_action_probe_nonfull_2s'; method = 'probe_call';         hp = 'nonfull'; rt = $null; timer = 50; dur = 14; action = 2000 },
    @{ label = 'smoke_action_dyn_nonfull_2s';   method = 'dynamicmethod_call'; hp = 'nonfull'; rt = $null; timer = 50; dur = 14; action = 2000 }
)
$redCases = @(
    @{ label = 'smoke_red_run0_full';      method = 'probe_call'; hp = 'full';    rt = 0;    timer = 50;  dur = 12; action = 0 },
    @{ label = 'smoke_red_run0_nonfull';   method = 'probe_call'; hp = 'nonfull'; rt = 0;    timer = 50;  dur = 20; action = 0 },
    @{ label = 'smoke_red_timer200_full';  method = 'probe_call'; hp = 'full';    rt = $null; timer = 200; dur = 10; action = 0 }
)

function Invoke-HpCase($c, [string]$runMode) {
    Write-Host ("=== HP RUN {0} method={1} hp={2} rt={3} timer={4} dur={5}s action={6}ms mode={7} ===" -f $c.label, $c.method, $c.hp, $c.rt, $c.timer, $c.dur, $c.action, $runMode)
    $outDir = Join-Path $runsRoot $c.label
    $spArgs = @('-Method', $c.method, '-HpGroup', $c.hp, '-TimerMs', "$($c.timer)", '-DurationSec', "$($c.dur)", '-Mode', $runMode, '-Label', $c.label, '-OutDir', $outDir, '-BuildRoot', $buildRoot, '-ActionIntervalMs', "$($c.action)")
    if ($null -ne $c.rt) { $spArgs += @('-RunTime', "$($c.rt)") }
    if ($runMode -eq 'formal') { $spArgs += @('-CleanLoadGoToken', $CleanLoadGoToken) }
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $runScript @spArgs | Out-Host
    $hrc = $LASTEXITCODE
    $nd = Join-Path $outDir ($c.label + '.ndjson')
    $vInt = @(& python -B $verifyPy $nd --profile smoke_integrity)
    $intRc = $LASTEXITCODE
    $intJson = ($vInt -join "`n")
    Write-Host ("VERIFY_SMOKE_INTEGRITY {0} rc={1}" -f $c.label, $intRc)
    $formalRc = $null
    $formalObj = $null
    if ($null -ne $c.formal_profile) {
        $vF = @(& python -B $verifyPy $nd --profile $c.formal_profile)
        $formalRc = $LASTEXITCODE
        $formalJsonText = ($vF -join "`n")
        try { $formalObj = ($formalJsonText | ConvertFrom-Json) } catch { $formalObj = $null }
        Write-Host ("OBSERVATIONAL_FORMAL_PROFILE_ON_SMOKE {0} profile={1} rc={2} (smoke short window, not formal adjudication)" -f $c.label, $c.formal_profile, $formalRc)
    }
    $intObj = $null
    try { $intObj = (($vInt | Where-Object { $_ -match '^\{' } | Select-Object -Last 1) | ConvertFrom-Json) } catch { $intObj = $null }
    return [pscustomobject]@{
        label                 = $c.label
        mode                  = $runMode
        duration_sec          = $c.dur
        method                = $c.method
        hp_group              = $c.hp
        harness_rc            = $hrc
        integrity_profile     = 'smoke_integrity'
        integrity_rc          = $intRc
        integrity_json        = $intObj
        formal_profile        = $c.formal_profile
        formal_profile_rc_on_smoke_observational = $formalRc
        formal_profile_json_on_smoke_observational = $formalObj
        ndjson                = $nd
    }
}

$mainResults = @()
foreach ($c in $mainCases) {
    $mainResults += (Invoke-HpCase $c 'smoke')
}
$actionResults = @()
foreach ($c in $actionCases) {
    $actionResults += (Invoke-HpCase $c 'smoke')
}
$redResults = @()
foreach ($c in $redCases) {
    $redResults += (Invoke-HpCase $c 'smoke')
}

# Action disturbance subgroup written to its OWN separate report (never mixed into main criteria).
$actionReport = [pscustomobject]@{
    section_note = 'Action disturbance control subgroup ONLY (test-side simulation of WorldServer.cs:1009 PlayObject.RunTick -= 100 every 2s outside BaseObject.Run). Excluded from main 50/s vs 40/s adjudication.'
    results      = $actionResults
}
[System.IO.File]::WriteAllText((Join-Path $workFull 'action-disturbance-report.json'), ($actionReport | ConvertTo-Json -Depth 12), [System.Text.UTF8Encoding]::new($false))
Write-Host '=== ACTION_DISTURBANCE_SECTION (separate from main criteria, summary below) ==='
foreach ($a in $actionResults) {
    $j = $a.integrity_json
    if ($null -ne $j) {
        Write-Host ("ACTION_DISTURBANCE label={0} integrity_rc={1} gated={2} median_delta_ms={3} reset_med_ms={4} hp_step_med_ms={5} action_injects={6}" -f $a.label, $a.integrity_rc, $j.recomputed_gated_count, $j.recomputed_median_delta_ms, $j.reset_steady_median_ms, $j.hp_step_steady_median_ms, $j.action_inject_count)
    } else {
        Write-Host ("ACTION_DISTURBANCE label={0} integrity_rc={1} (json parse failed)" -f $a.label, $a.integrity_rc)
    }
}

# 4. Anti-vacuity cross red checks: expect_rc=1 hard assertion on unmodified formal profiles.
$cross = @(
    @{ tag = 'red_run0_full_vs_oracle250_full';                 file = (Join-Path $runsRoot 'smoke_red_run0_full\smoke_red_run0_full.ndjson');          wrong = 'oracle250_full';    expect_rc = 1; must_fail = @('median_in_250_350') },
    @{ tag = 'red_timer200_full_vs_oracle250_full';             file = (Join-Path $runsRoot 'smoke_red_timer200_full\smoke_red_timer200_full.ndjson');   wrong = 'oracle250_full';    expect_rc = 1; must_fail = @('median_in_250_350', 'p90_le_400') },
    @{ tag = 'red_run0_nonfull_vs_oracle250_nonfull';           file = (Join-Path $runsRoot 'smoke_red_run0_nonfull\smoke_red_run0_nonfull.ndjson');      wrong = 'oracle250_nonfull'; expect_rc = 1; must_fail = @('median_in_250_350') },
    @{ tag = 'healthy_full_vs_hp40_full';                       file = (Join-Path $runsRoot 'smoke_probe_full_main\smoke_probe_full_main.ndjson');       wrong = 'hp40_full';        expect_rc = 1; must_fail = @('hp40_full_interval_or_delta_signature') },
    @{ tag = 'healthy_nonfull_probe_vs_hp40_nonfull';           file = (Join-Path $runsRoot 'smoke_probe_nonfull_main\smoke_probe_nonfull_main.ndjson'); wrong = 'hp40_nonfull';      expect_rc = 1; must_fail = @('hp40_nonfull_interval_or_delta_signature') },
    @{ tag = 'healthy_nonfull_dyn_vs_hp40_nonfull';             file = (Join-Path $runsRoot 'smoke_dyn_nonfull_main\smoke_dyn_nonfull_main.ndjson');     wrong = 'hp40_nonfull';      expect_rc = 1; must_fail = @('hp40_nonfull_interval_or_delta_signature') },
    @{ tag = 'healthy_dyn_full_vs_hp40_full';                   file = (Join-Path $runsRoot 'smoke_dyn_full_main\smoke_dyn_full_main.ndjson');           wrong = 'hp40_full';        expect_rc = 1; must_fail = @('hp40_full_interval_or_delta_signature') }
)

$crossOut = @()
$crossFailed = $false
foreach ($x in $cross) {
    # expect_rc=1: any SURVIVED (rc != 1, including rc=0 PASS or rc=2 error or missing discriminator) fails matrix.
    $co = @(& python -B $verifyPy $x.file --profile $x.wrong)
    $crc = $LASTEXITCODE
    $coText = ($co -join "`n")
    $parsed = $null
    try { $parsed = (($co | Where-Object { $_ -match '^\{' } | Select-Object -Last 1) | ConvertFrom-Json) } catch { $parsed = $null }
    $failedNames = @()
    if ($null -ne $parsed -and $null -ne $parsed.failed_checks) {
        $failedNames = @($parsed.failed_checks | ForEach-Object { $_.check })
    }
    $hitDiscriminators = @($x.must_fail | Where-Object { $failedNames -contains $_ })
    $ok = ($crc -eq $x.expect_rc -and $null -ne $parsed -and $parsed.all_pass -eq $false -and $hitDiscriminators.Count -ge 1)
    Write-Host ("CROSS_RED_CHECK {0} expect_rc={1} got_rc={2} verdict={3} discriminators_hit=[{4}] ok={5}" -f $x.tag, $x.expect_rc, $crc, $(if ($parsed) { $parsed.verdict } else { 'NO_JSON' }), ($hitDiscriminators -join ','), $ok)
    $crossOut += [pscustomobject]@{
        tag               = $x.tag
        wrong_profile     = $x.wrong
        expected_rc       = 1
        actual_rc         = $crc
        parsed_verdict    = $(if ($parsed) { $parsed.verdict } else { '' })
        discriminators_required = $x.must_fail
        discriminators_hit      = $hitDiscriminators
        ok                = $ok
        result_json       = $parsed
    }
    if (-not $ok) { $crossFailed = $true }
}

$srcAfter = & $manifestScript -SrcDir (Join-Path $wtRoot 'src')
$srcManifestEqual = ($srcBefore.ManifestSha256 -eq $srcAfter.ManifestSha256 -and $srcBefore.FileCount -eq $srcAfter.FileCount)
$allHarnessOk = @($mainResults + $actionResults + $redResults | Where-Object { $_.harness_rc -ne 0 }).Count -eq 0
$allIntegrityOk = @($mainResults + $actionResults + $redResults | Where-Object { $_.integrity_rc -ne 0 }).Count -eq 0

# Phase 2 (formal 3x120s) runs ONLY when explicitly requested with Leader token (not part of Phase 1 smoke).
$formalResults = @()
if ($IncludeFormal3x120s) {
    Write-Host '=== PHASE 2 FORMAL 3x120s RUNS (explicitly enabled with CLEAN_LOAD_GO token) ==='
    $formalSpecs = @(
        @{ label = 'formal_probe_full_r1';    method = 'probe_call';          hp = 'full';    formal_profile = 'oracle250_full' },
        @{ label = 'formal_probe_full_r2';    method = 'probe_call';          hp = 'full';    formal_profile = 'oracle250_full' },
        @{ label = 'formal_probe_full_r3';    method = 'probe_call';          hp = 'full';    formal_profile = 'oracle250_full' },
        @{ label = 'formal_dyn_full_r1';      method = 'dynamicmethod_call';  hp = 'full';    formal_profile = 'oracle250_full' },
        @{ label = 'formal_dyn_full_r2';      method = 'dynamicmethod_call';  hp = 'full';    formal_profile = 'oracle250_full' },
        @{ label = 'formal_dyn_full_r3';      method = 'dynamicmethod_call';  hp = 'full';    formal_profile = 'oracle250_full' },
        @{ label = 'formal_probe_nonfull_r1'; method = 'probe_call';          hp = 'nonfull'; formal_profile = 'oracle250_nonfull' },
        @{ label = 'formal_probe_nonfull_r2'; method = 'probe_call';          hp = 'nonfull'; formal_profile = 'oracle250_nonfull' },
        @{ label = 'formal_probe_nonfull_r3'; method = 'probe_call';          hp = 'nonfull'; formal_profile = 'oracle250_nonfull' },
        @{ label = 'formal_dyn_nonfull_r1';   method = 'dynamicmethod_call';  hp = 'nonfull'; formal_profile = 'oracle250_nonfull' },
        @{ label = 'formal_dyn_nonfull_r2';   method = 'dynamicmethod_call';  hp = 'nonfull'; formal_profile = 'oracle250_nonfull' },
        @{ label = 'formal_dyn_nonfull_r3';   method = 'dynamicmethod_call';  hp = 'nonfull'; formal_profile = 'oracle250_nonfull' }
    )
    $formalUncleanAbort = $false
    $formalFailCount = 0
    foreach ($fs in $formalSpecs) {
        $fc = @{ label = $fs.label; method = $fs.method; hp = $fs.hp; rt = $null; timer = 50; dur = 120; action = 0; formal_profile = $fs.formal_profile }
        $fr = Invoke-HpCase $fc 'formal'
        $fv = @(& python -B $verifyPy $fr.ndjson --profile $fs.formal_profile)
        $fvRc = $LASTEXITCODE
        $fr | Add-Member -NotePropertyName formal_verify_rc -NotePropertyValue $fvRc
        $runResPath = Join-Path (Split-Path -Parent $fr.ndjson) 'run-result.json'
        $unclean = $false
        if (Test-Path -LiteralPath $runResPath) {
            $runRes = Get-Content -LiteralPath $runResPath -Raw | ConvertFrom-Json
            if ($runRes.LoadBefore.HeavyCompileTotal -gt 0) { $unclean = $true }
        }
        $fr | Add-Member -NotePropertyName unclean_load_abort -NotePropertyValue $unclean
        $formalResults += $fr
        if ($unclean) {
            $formalUncleanAbort = $true
            Write-Host 'UNCLEAN_LOAD_ABORT: formal pre-run HeavyCompileTotal > 0; stopping remaining formal groups, outputs preserved'
            break
        }
        if ($fvRc -ne 0 -or $fr.harness_rc -ne 0 -or $fr.integrity_rc -ne 0) { $formalFailCount++ }
    }
} else {
    $formalUncleanAbort = $false
    $formalFailCount = 0
}

$formalOk = $true
if ($IncludeFormal3x120s) { $formalOk = (-not $formalUncleanAbort -and $formalFailCount -eq 0) }
$overallPass = ($guardsOk -and $allHarnessOk -and $allIntegrityOk -and (-not $crossFailed) -and $srcManifestEqual -and $formalOk)
$summary = [pscustomobject]@{
    work_root                     = $workFull
    git_head_at_start             = $gitHead
    mode_label                    = 'smoke_matrix_phase1'
    formal_3x120s_executed        = [bool]$IncludeFormal3x120s
    src_manifest_sha_before       = $srcBefore.ManifestSha256
    src_manifest_sha_after        = $srcAfter.ManifestSha256
    src_file_count_before         = $srcBefore.FileCount
    src_file_count_after          = $srcAfter.FileCount
    src_bin_obj_count_before      = $srcBefore.BinObjDirCount
    src_bin_obj_count_after       = $srcAfter.BinObjDirCount
    src_manifest_unchanged        = $srcManifestEqual
    guards                        = $guards
    main_smoke_results            = $mainResults
    action_disturbance_results    = $actionResults
    red_runs                      = $redResults
    cross_red_results             = $crossOut
    formal_results                = $formalResults
    overall_smoke_and_cross_pass  = $overallPass
}
$summaryPath = Join-Path $workFull 'matrix-results.json'
[System.IO.File]::WriteAllText($summaryPath, ($summary | ConvertTo-Json -Depth 20), [System.Text.UTF8Encoding]::new($false))
Write-Host "MATRIX_RESULTS_JSON=$summaryPath"
Write-Host "SRC_MANIFEST_EQUAL_BEFORE_AFTER=$srcManifestEqual"
if (-not $overallPass) {
    Write-Host "MATRIX_SMOKE_OR_CROSS_FAILED harnessOk=$allHarnessOk integrityOk=$allIntegrityOk crossFailed=$crossFailed srcEqual=$srcManifestEqual"
    exit 12
}
Write-Host 'HP_PACE_SMOKE_MATRIX_ALL_GREEN_AND_CROSS_RED_CONFIRMED (mode=smoke; formal 3x120s NOT executed)'
exit 0
