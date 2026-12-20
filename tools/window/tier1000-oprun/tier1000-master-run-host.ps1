# tier1000 op-run independent host entry (PS5.1 compatible).
# Invoked detached via WMI Win32_Process.Create; -Recover is the explicit host-loss recovery path.
param(
    [string]$Config = '',
    [switch]$Recover,
    [string]$Out = ''
)
$ErrorActionPreference = 'Continue'
$lib = Join-Path $PSScriptRoot 'tier1000-master-oprun-hostlib.ps1'
if (-not (Test-Path -LiteralPath $lib -PathType Leaf)) {
    [Console]::Error.WriteLine('OPRUN_HOST_RED missing hostlib: ' + $lib)
    exit 2
}
. $lib
if ($Recover) {
    if ([string]::IsNullOrWhiteSpace($Out)) {
        [Console]::Error.WriteLine('OPRUN_RECOVER_RED -Out is required with -Recover')
        exit 2
    }
    try {
        $rc = Invoke-OpRunHostRecover -Out $Out
        exit ([int]$rc)
    } catch {
        [Console]::Error.WriteLine('OPRUN_RECOVER_RED ' + $_.Exception.Message)
        exit 2
    }
}
if ([string]::IsNullOrWhiteSpace($Config)) {
    [Console]::Error.WriteLine('OPRUN_HOST_RED -Config is required')
    exit 2
}
try {
    $rc = Invoke-OpRunHost -ConfigPath $Config
    exit ([int]$rc)
} catch {
    [Console]::Error.WriteLine('OPRUN_HOST_RED ' + $_.Exception.Message)
    exit 2
}
