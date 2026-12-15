#requires -Version 5
<#
.SYNOPSIS
  build-rng-hook.ps1 — RF-6 窗口外显式预构建 C# RngSeedHook（dotnet build + 构建戳 + 日志）。

.DESCRIPTION
  W4 attempt-2 后 owner 要求窗口起栈路径零 dotnet/VBCSCompiler 自生编译；start-csharp.ps1 只校验
  hook dll sha 与构建戳（`RngSeedHook.stamp.json`），匹配即跳过 build 直接部署；不匹配 fail-closed。
  重建只能在**窗口外**显式运行本脚本：
    1) `dotnet build mir2-rs/tests/parity/m3/rng-hook/RngSeedHook.csproj -c Release --nologo -v q`
       输出落构建日志（默认 bin/Release/net8.0/RngSeedHook.build.log，可用 -LogFile 覆盖）；
    2) 写构建戳 `RngSeedHook.stamp.json`（format=rng-seed-hook-stamp/1；dll_sha256/source_sha256/
       source_files/built_at/dotnet/build_log/build_log_sha256）；
    3) 用与 start-csharp 同一 Test-RngHookArtifact 自校验；失败 fail-closed rc≠0 不写/不留下假戳。

  用法（仅窗口前置；禁止窗口内运行）：
    powershell -NoProfile -ExecutionPolicy Bypass -File tools/window/build-rng-hook.ps1
    powershell -NoProfile -ExecutionPolicy Bypass -File tools/window/build-rng-hook.ps1 -SelfCheckNoStack
  -Plan：只打印将执行的 dotnet 命令与路径，不构建/不写戳。
  退出码：0=构建+戳+自校验 OK（或 -SelfCheckNoStack 全过）；1=自检红/构建失败/自校验失败；2=参数/缺件。
#>
param(
  [string]$RepoRoot = '',
  [string]$LogFile = '',
  [switch]$Plan,
  [switch]$SelfCheckNoStack
)
$ErrorActionPreference = 'Stop'
if ($args.Count -gt 0) {
  [Console]::Error.WriteLine('拒绝执行：未识别的参数 [' + (@($args | ForEach-Object { [string]$_ }) -join ' ') + ']（fail-closed）。')
  exit 2
}
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
if ([string]::IsNullOrWhiteSpace($RepoRoot)) { $RepoRoot = (Resolve-Path (Join-Path $Here '..\..')).Path }
Import-Module (Join-Path $Here 'RngHookGuard.psm1') -Force
$paths = Get-RngHookPaths -RepoRoot $RepoRoot

if ($SelfCheckNoStack) {
  $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ('rnghook-guard-selftest-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
  New-Item -ItemType Directory -Force -Path $tmp | Out-Null
  try {
    $all = @(Invoke-RngHookGuardSelfCheck -TempRoot $tmp)
    $failCount = [int]$all[-1]
    if ($all.Count -gt 1) { $all[0..($all.Count - 2)] | ForEach-Object { Write-Output $_ } }
    if ($failCount -gt 0) { Write-Output ("RNG_HOOK_GUARD_SELFCHECK RED failed=" + $failCount); exit 1 }
    Write-Output ("RNG_HOOK_GUARD_SELFCHECK GREEN checks=" + ($all.Count - 1))
    exit 0
  } finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
  }
}

if (-not (Test-Path -LiteralPath $paths.csproj -PathType Leaf)) {
  Write-Output ("RED: 缺 RngSeedHook.csproj：" + $paths.csproj); exit 2
}
if ([string]::IsNullOrWhiteSpace($LogFile)) { $LogFile = $paths.build_log }
$logDir = Split-Path -Parent $LogFile
if (-not [string]::IsNullOrWhiteSpace($logDir)) { New-Item -ItemType Directory -Force -Path $logDir | Out-Null }
$dotnetCmd = Get-Command dotnet -ErrorAction SilentlyContinue
if (-not $dotnetCmd) { Write-Output 'RED: PATH 上找不到 dotnet（窗口外预构建需要 .NET SDK）'; exit 2 }
if ($Plan) {
  Write-Output ("HOOK_BUILD_PLAN csproj=" + $paths.csproj + " dll=" + $paths.dll + " stamp=" + $paths.stamp + " log=" + $LogFile)
  Write-Output ("HOOK_BUILD_PLAN command=dotnet build `"" + $paths.csproj + "`" -c Release --nologo -v q")
  exit 0
}
Write-Output ("HOOK_BUILD_START csproj=" + $paths.csproj + " log=" + $LogFile + " dotnet=" + $dotnetCmd.Source)
$buildArgs = @('build', $paths.csproj, '-c', 'Release', '--nologo', '-v', 'q')
& $dotnetCmd.Source @buildArgs *> $LogFile
$buildRc = $LASTEXITCODE
if (Test-Path -LiteralPath $LogFile -PathType Leaf) { Get-Content -LiteralPath $LogFile -ErrorAction SilentlyContinue | ForEach-Object { Write-Output $_ } }
if ($buildRc -ne 0) {
  Write-Output ("RED: RngSeedHook 构建失败 rc=" + $buildRc + "（日志=" + $LogFile + "；不写 stamp）")
  exit 1
}
if (-not (Test-Path -LiteralPath $paths.dll -PathType Leaf)) {
  Write-Output ("RED: 构建后仍缺 dll：" + $paths.dll + "（不写 stamp）"); exit 1
}
$dotnetVer = ''
try { $dotnetVer = (& $dotnetCmd.Source --version 2>$null | Select-Object -First 1) } catch { $dotnetVer = '' }
$stampDoc = New-RngHookStamp -RepoRoot $RepoRoot -DllPath $paths.dll -BuildLog $LogFile -DotnetVersion ([string]$dotnetVer)
$stampJson = $stampDoc | ConvertTo-Json -Depth 6
$stampTmp = $paths.stamp + '.tmp.' + $PID
[System.IO.File]::WriteAllText($stampTmp, $stampJson, (New-Object System.Text.UTF8Encoding($false)))
Move-Item -LiteralPath $stampTmp -Destination $paths.stamp -Force
$verify = Test-RngHookArtifact -RepoRoot $RepoRoot
if (-not $verify.ok) {
  Write-Output ("RED: 构建戳自校验失败：" + $verify.detail); exit 1
}
Write-Output ("HOOK_BUILD_OK dll=" + $paths.dll + " sha256=" + $verify.actual_dll_sha256 +
              " source_sha256=" + $verify.actual_source_sha256 + " stamp=" + $paths.stamp + " log=" + $LogFile)
exit 0
