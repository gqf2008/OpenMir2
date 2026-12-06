#requires -Version 5
<#
.SYNOPSIS
  run_proxy_811_window.ps1 — 7201→7200 影子代理抓 811（非管理员；卡 client-ability-layout 窗口主线）。

.DESCRIPTION
  窗口主线（总监 2026-12-06 选 B：影子代理，不引入管理员依赖）：
   1. 起 `gate_shadow_proxy.py`（监听 127.0.0.1:7201 → 现网 127.0.0.1:7200），等 ready.flag + 端口 LISTEN；
   2. 通知客户端驱动用 `--real-net 127.0.0.1:7201` 登录（811 是登录帧，进图停 10s 即可）；
   3. 客户端报 DONE 后按 Enter：停代理、核 7201 已关；
   4. `--verify` 对账（chunks/frames 与 conn-*.bin 无损重建 ⇒ 代理零改写/同长）+ `proxy_811.py` 解码 811；
   5. 打印带代理启停与端口核验的 RESULT 行。

  两段执行：Phase 0 基线（当前栈）`-Phase baseline`；换栈后（仅当 811 已合入 master）`-Phase postfix`。
  修前 A 段应 `…14 23 00 00 00 00`（客户端读 8980/0）；修后应 `…14 00 23 00 00 00`（20/35）。

.EXAMPLE
  pwsh -NoProfile -File tools/gw-capture/run_proxy_811_window.ps1 -Phase baseline
.NOTES
  不改栈、不重启、不改任何现网配置；只监听本机影子端口 7201 并转发已存在的 7200。
  退出码：0 = 811 解满三段；1 = 未解析到/缺段；2 = 前置失败（代理未就绪/端口占用）。
#>
[CmdletBinding()]
param(
  [ValidateSet('baseline', 'postfix')][string]$Phase = 'baseline',
  [string]$OutDir = '',
  [int]$ProxyPort = 7201,
  [int]$TargetPort = 7200,
  [string]$Python = 'python'
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$proxy = Join-Path $repo 'tools\gw-capture\gate_shadow_proxy.py'
$reader = Join-Path $repo 'tools\gw-capture\proxy_811.py'
foreach ($p in @($proxy, $reader)) {
  if (-not (Test-Path -LiteralPath $p)) { Write-Output ("RED: 缺文件 {0}" -f $p); exit 2 }
}
if ([string]::IsNullOrWhiteSpace($OutDir)) {
  $OutDir = Join-Path 'E:/UserTemp/proxy-811' $Phase
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# 端口前置：7201 不可被占用。
if (Get-NetTCPConnection -LocalPort $ProxyPort -State Listen -ErrorAction SilentlyContinue) {
  Write-Output ("RED: 端口 {0} 已被占用，先确认不是别的代理。" -f $ProxyPort)
  exit 2
}

$startedAt = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss.fffzzz')
$proxyOut = Join-Path $OutDir 'proxy.out.log'
$proxyErr = Join-Path $OutDir 'proxy.err.log'
$proxyArgs = @('-I', '-B', $proxy, '--out', $OutDir, '--map', ("{0}=127.0.0.1:{1}" -f $ProxyPort, $TargetPort), '--gate', 'game')
$proc = Start-Process -FilePath $Python -ArgumentList $proxyArgs -PassThru -WindowStyle Hidden `
  -RedirectStandardOutput $proxyOut -RedirectStandardError $proxyErr
$proxyId = $proc.Id
Write-Output ("PROXY_START pid={0} map={1}->127.0.0.1:{2} out={3}" -f $proxyId, $ProxyPort, $TargetPort, $OutDir)

$ready = $false
$listen = $null
for ($i = 0; $i -lt 40; $i++) {
  Start-Sleep -Milliseconds 250
  if ($proc.HasExited) { break }
  if (Test-Path -LiteralPath (Join-Path $OutDir 'ready.flag')) {
    $listen = Get-NetTCPConnection -LocalPort $ProxyPort -State Listen -ErrorAction SilentlyContinue
    if ($listen) { $ready = $true; break }
  }
}
if (-not $ready) {
  if (-not $proc.HasExited) { Stop-Process -Id $proxyId -Force -ErrorAction SilentlyContinue }
  Write-Output 'RED: 代理未就绪（无 ready.flag 或无 7201 LISTEN）。见 proxy.err.log。'
  Get-Content -LiteralPath $proxyErr -ErrorAction SilentlyContinue | Select-Object -Last 10
  exit 2
}
$owner = @($listen)[0].OwningProcess
Write-Output ("PROXY_READY pid={0} owner={1} port={2} LISTEN" -f $proxyId, $owner, $ProxyPort)
if ($owner -ne $proxyId) {
  Write-Output ("RED: 7201 的 owner={0} 不是本代理 pid={1}，停。" -f $owner, $proxyId)
  Stop-Process -Id $proxyId -Force -ErrorAction SilentlyContinue
  exit 2
}

Write-Output ''
Write-Output '现在通知客户端驱动：用 --real-net 127.0.0.1:7201 登录（进图后停 10 秒）。'
Write-Output '客户端报 DONE 后，回到本窗口按 Enter 停止代理并解码。'
[void](Read-Host '按 Enter 停止代理')

$stoppedAt = (Get-Date).ToString('yyyy-MM-ddTHH:mm:ss.fffzzz')
if (-not $proc.HasExited) { Stop-Process -Id $proxyId -Force -ErrorAction SilentlyContinue }
$closed = $false
for ($i = 0; $i -lt 20; $i++) {
  Start-Sleep -Milliseconds 250
  if (-not (Get-NetTCPConnection -LocalPort $ProxyPort -State Listen -ErrorAction SilentlyContinue)) { $closed = $true; break }
}
Write-Output ("PROXY_STOP pid={0} port_listen_after={1}" -f $proxyId, $(if ($closed) { 'no' } else { 'STILL_LISTENING' }))

# 对账：chunks/frames 与 conn-*.bin 无损重建（代理零改写的账面证据）。
& $Python -I -B $proxy --verify $OutDir | Select-Object -Last 3
$verifyRc = $LASTEXITCODE
Write-Output ("VERIFY_RC={0}" -f $verifyRc)

$report = Join-Path $OutDir '811.json'
& $Python -I -B $reader $OutDir --out $report
$decodeRc = $LASTEXITCODE

$frameCount = 0
if (Test-Path -LiteralPath $report) {
  try { $frameCount = @((Get-Content -LiteralPath $report -Raw | ConvertFrom-Json).frames).Count } catch { $frameCount = -1 }
}
Write-Output ''
Write-Output ('RESULT phase={0} proxy_pid={1} started={2} stopped={3} port7201_listen_before=yes after={4} verify_rc={5} frames811={6} decode_rc={7} report={8}' -f `
  $Phase, $proxyId, $startedAt, $stoppedAt, $(if ($closed) { 'no' } else { 'STILL_LISTENING' }), $verifyRc, $frameCount, $decodeRc, $report)
Write-Output '对照（A 段）：修前 …14 23 00 00 00 00（客户端读 Hit 8980 / Speed 0）；修后 …14 00 23 00 00 00（Hit 20 / Speed 35）。'
if (($verifyRc -ne 0) -or ($decodeRc -ne 0)) { exit 1 }
exit 0
