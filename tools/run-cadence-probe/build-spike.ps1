[CmdletBinding()]
param(
    [string]$BuildRoot = 'E:\UserTemp\t237-a1-spike-out',
    [string]$Configuration = 'Release'
)
$ErrorActionPreference = 'Stop'
# Script lives in <worktree>/tools/run-cadence-probe/build-spike.ps1
$probeDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$wtRoot = Split-Path -Parent (Split-Path -Parent $probeDir)
$propsPath = Join-Path $probeDir 'outside-build.props'
$csproj = Join-Path $probeDir 'RunCadenceProbe.csproj'

$srcDir = Join-Path $wtRoot 'src'
$stamp = Join-Path $BuildRoot 'pre-build.stamp'
New-Item -ItemType Directory -Force -Path $BuildRoot | Out-Null
function Get-SrcManifestHash {
    $lines = Get-ChildItem -Path $srcDir -Recurse -File -Force | Sort-Object FullName | ForEach-Object {
        $rel = $_.FullName.Substring($srcDir.Length)
        $h = (Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLowerInvariant()
        "$rel=$h"
    }
    $joined = ($lines -join "`n")
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($joined)
    $ms = [System.IO.MemoryStream]::new($bytes)
    $allHash = (Get-FileHash -Algorithm SHA256 -InputStream $ms).Hash.ToLowerInvariant()
    return @{ Hash = $allHash; Count = $lines.Count }
}
$before = Get-SrcManifestHash
$binObjBefore = @(Get-ChildItem -Path $srcDir -Recurse -Directory -Force | Where-Object { $_.Name -eq 'bin' -or $_.Name -eq 'obj' }).Count

Write-Host "Building $csproj with out-of-repo props $propsPath (BuildRoot=$BuildRoot)"
& dotnet build $csproj -c $Configuration -m:2 -p:UseSharedCompilation=false -p:DirectoryBuildPropsPath="$propsPath" -p:T237BuildRoot="$BuildRoot"
$buildRc = $LASTEXITCODE
if ($buildRc -ne 0) {
    Write-Host "BUILD FAILED rc=$buildRc"
    exit $buildRc
}

# Hygiene checks: byte-identical src/ SHA-256 manifest, 0 new bin/obj dirs, git porcelain empty when git present
$after = Get-SrcManifestHash
$binObjAfter = @(Get-ChildItem -Path $srcDir -Recurse -Directory -Force | Where-Object { $_.Name -eq 'bin' -or $_.Name -eq 'obj' }).Count
$hasGit = Test-Path (Join-Path $wtRoot '.git')
if ($hasGit) {
    $porcelain = @(git -C $wtRoot status --porcelain -- src/)
    $untrackedNonIgnored = @(git -C $wtRoot ls-files --others --exclude-standard src/)
} else {
    $porcelain = @()
    $untrackedNonIgnored = @()
}

Write-Host "SRC_FILE_COUNT_BEFORE=$($before.Count) AFTER=$($after.Count)"
Write-Host "SRC_MANIFEST_SHA_BEFORE=$($before.Hash)"
Write-Host "SRC_MANIFEST_SHA_AFTER=$($after.Hash)"
Write-Host "SRC_MANIFEST_UNCHANGED=$($before.Hash -eq $after.Hash -and $before.Count -eq $after.Count)"
Write-Host "SRC_BIN_OBJ_DIR_COUNT_BEFORE=$binObjBefore AFTER=$binObjAfter"
Write-Host "SRC_GIT_PORCELAIN_COUNT=$($porcelain.Count) SRC_UNTRACKED_NONIGNORED=$($untrackedNonIgnored.Count) (git present: $hasGit)"
if ($before.Hash -ne $after.Hash -or $before.Count -ne $after.Count -or $binObjBefore -ne $binObjAfter -or $porcelain.Count -ne 0 -or $untrackedNonIgnored.Count -ne 0) {
    Write-Host 'SRC_HYGIENE_FAIL'
    exit 3
}
Write-Host 'BUILD_OK_AND_SRC_CLEAN'
exit 0
