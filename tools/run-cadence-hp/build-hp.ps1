[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$BuildRoot,
    [string]$Configuration = 'Release'
)
$ErrorActionPreference = 'Stop'
# Zero deletion anywhere: BuildRoot must be a brand-new non-existent or empty out-of-repo directory.
$probeDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$wtRoot = Split-Path -Parent (Split-Path -Parent $probeDir)
$propsPath = Join-Path $probeDir 'outside-build.props'
$csproj = Join-Path $probeDir 'RunCadenceHp.csproj'
$manifestScript = Join-Path $probeDir 'Get-SrcManifest.ps1'
$srcDir = Join-Path $wtRoot 'src'

$brFull = [System.IO.Path]::GetFullPath($BuildRoot)
$wtNorm = $wtRoot.TrimEnd('\') + '\'
if ($brFull.StartsWith($wtNorm, [System.StringComparison]::OrdinalIgnoreCase)) {
    Write-Host "REFUSE: BuildRoot is inside worktree: $brFull"
    exit 2
}
if (Test-Path -LiteralPath $brFull) {
    if (@(Get-ChildItem -LiteralPath $brFull -Force).Count -gt 0) {
        Write-Host "REFUSE: BuildRoot already exists and is non-empty: $brFull"
        exit 2
    }
} else {
    [void][System.IO.Directory]::CreateDirectory($brFull)
}

$before = & $manifestScript -SrcDir $srcDir
$porcelainBefore = @(& git -C $wtRoot status --porcelain -- src/)
$untrackedBefore = @(& git -C $wtRoot ls-files --others --exclude-standard src/)

Write-Host "Building $csproj with out-of-repo props $propsPath (BuildRoot=$brFull)"
$stdoutLog = Join-Path $brFull 'dotnet-build.stdout.log'
$stderrLog = Join-Path $brFull 'dotnet-build.stderr.log'
$buildArgs = @('build', $csproj, '-c', $Configuration, '-m:2', '-p:UseSharedCompilation=false', "-p:DirectoryBuildPropsPath=`"$propsPath`"", "-p:T237HpBuildRoot=`"$brFull`"")
$bp = Start-Process -FilePath 'dotnet' -ArgumentList $buildArgs -WorkingDirectory $wtRoot -PassThru -NoNewWindow -RedirectStandardOutput $stdoutLog -RedirectStandardError $stderrLog
$null = $bp.Handle
$bp.WaitForExit()
$bp.Refresh()
$buildRc = $bp.ExitCode
if ($null -eq $buildRc) { Write-Host 'BUILD_EXITCODE_NULL'; $buildRc = 99 }
$combinedLines = @((Get-Content -LiteralPath $stdoutLog -ErrorAction SilentlyContinue) + (Get-Content -LiteralPath $stderrLog -ErrorAction SilentlyContinue))
$buildLogPath = Join-Path $brFull 'dotnet-build.log'
[System.IO.File]::WriteAllLines($buildLogPath, [string[]]$combinedLines, [System.Text.UTF8Encoding]::new($false))
@(Get-Content -LiteralPath $stdoutLog -Tail 12 -ErrorAction SilentlyContinue) | ForEach-Object { Write-Host $_.ToString() }

$afterEarly = & $manifestScript -SrcDir $srcDir
if ($buildRc -ne 0) {
    Write-Host "BUILD_FAILED rc=$buildRc srcManifestUnchanged=$($before.ManifestSha256 -eq $afterEarly.ManifestSha256) binObjBefore=$($before.BinObjDirCount) binObjAfter=$($afterEarly.BinObjDirCount) (logs preserved at $brFull)"
    exit $buildRc
}
$dllCandidates = @(Get-ChildItem -Path (Join-Path $brFull 'bin') -Recurse -Filter 'RunCadenceHp.dll' -File | Where-Object { $_.FullName -match '\\Release\\' -or $Configuration -ne 'Release' })
$dllPath = if ($dllCandidates.Count -gt 0) { $dllCandidates[0].FullName } else { '' }
if ([string]::IsNullOrEmpty($dllPath)) {
    Write-Host 'DLL_NOT_FOUND under BuildRoot\bin'
    exit 4
}

$after = & $manifestScript -SrcDir $srcDir
$porcelainAfter = @(& git -C $wtRoot status --porcelain -- src/)
$untrackedAfter = @(& git -C $wtRoot ls-files --others --exclude-standard src/)

$manifestEqual = ($before.ManifestSha256 -eq $after.ManifestSha256 -and $before.FileCount -eq $after.FileCount)
$clean = ($manifestEqual -and $before.BinObjDirCount -eq $after.BinObjDirCount -and $porcelainAfter.Count -eq 0 -and $untrackedAfter.Count -eq 0 -and $porcelainBefore.Count -eq $porcelainAfter.Count)

$receipt = [pscustomobject]@{
    BuildRoot                 = $brFull
    DllPath                   = $dllPath
    BuildRc                   = $buildRc
    SrcFileCountBefore        = $before.FileCount
    SrcFileCountAfter         = $after.FileCount
    SrcManifestShaBefore      = $before.ManifestSha256
    SrcManifestShaAfter       = $after.ManifestSha256
    SrcManifestUnchanged      = $manifestEqual
    SrcBinObjDirCountBefore   = $before.BinObjDirCount
    SrcBinObjDirCountAfter    = $after.BinObjDirCount
    SrcGitPorcelainAfterCount = $porcelainAfter.Count
    SrcUntrackedAfterCount    = $untrackedAfter.Count
    SrcClean                  = $clean
}
$receiptPath = Join-Path $brFull 'build-receipt.json'
[System.IO.File]::WriteAllText($receiptPath, ($receipt | ConvertTo-Json -Depth 5), [System.Text.UTF8Encoding]::new($false))

Write-Host "SRC_MANIFEST_BEFORE=$($before.ManifestSha256) COUNT=$($before.FileCount)"
Write-Host "SRC_MANIFEST_AFTER=$($after.ManifestSha256) COUNT=$($after.FileCount)"
Write-Host "SRC_BIN_OBJ_DIRS_BEFORE=$($before.BinObjDirCount) AFTER=$($after.BinObjDirCount)"
Write-Host "SRC_CLEAN=$clean DLL=$dllPath"
if (-not $clean) {
    Write-Host 'SRC_HYGIENE_FAIL (build outputs preserved for inspection)'
    exit 3
}
Write-Host 'HP_BUILD_OK_AND_SRC_ZERO_WRITE'
exit 0
