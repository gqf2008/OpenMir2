param(
    [Parameter(Mandatory = $true)][string]$SrcDir
)
# Computes a deterministic SHA-256 manifest hash over every file under src/ and counts bin/obj dirs.
# Read-only; never creates, modifies or deletes files in src/.
$ErrorActionPreference = 'Stop'
function Get-Sha256HexBytes([byte[]]$Bytes) {
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        return ([System.BitConverter]::ToString($sha.ComputeHash($Bytes))).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}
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
$srcFull = [System.IO.Path]::GetFullPath($SrcDir)
$lines = Get-ChildItem -Path $srcFull -Recurse -File -Force | Sort-Object FullName | ForEach-Object {
    $rel = $_.FullName.Substring($srcFull.Length).Replace('\', '/')
    $h = Get-Sha256HexFile $_.FullName
    "$rel=$h"
}
$joined = ($lines -join "`n")
$bytes = [System.Text.Encoding]::UTF8.GetBytes($joined)
$allHash = Get-Sha256HexBytes $bytes
$binObjDirs = @(Get-ChildItem -Path $srcFull -Recurse -Directory -Force | Where-Object { $_.Name -eq 'bin' -or $_.Name -eq 'obj' } | ForEach-Object { $_.FullName.Substring($srcFull.Length).Replace('\', '/') })
$ret = [pscustomobject]@{
    FileCount       = $lines.Count
    ManifestSha256  = $allHash
    BinObjDirCount  = $binObjDirs.Count
    BinObjDirSample = @($binObjDirs | Select-Object -First 5)
}
Write-Output -NoEnumerate $ret
