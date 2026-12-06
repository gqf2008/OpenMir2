#requires -Version 5
<#
.SYNOPSIS
  capture_811_pktmon.ps1 — 被动抓取现网 7200 游戏连接，提取 s2c 811 的原始字节（卡 client-ability-layout）。

.DESCRIPTION
  用途：窗口内**不改栈、不重启、不改配置**地拿一份 811 的线上原始字节，核 A/B/C 三段是
  「冻结客户端 10×Word」还是「oracle MemoryPack 成员序」。

  原理：pktmon 在内核层**被动镜像**（不改任何配置），只筛 7200 端口；捕获 ETL →
  `pktmon etl2pcap` 转 pcapng → `tools/gw-capture/pcapng_811.py` 切帧、解 EDCode、逐段打印。

  前置：**管理员 PowerShell**（pktmon 需要）；pktmon 存在（Win10 自带）；
  客户端登录用的测试账号/环境由窗口单另行给出（本脚本不读凭据）。

  操作顺序：脚本启动 → 按提示在另一个窗口跑一次 `--headless` 登录（或人工登录一次）→
  回到本脚本按 Enter → 脚本停捕获、转换、解析、打印判据、恢复原有 pktmon 过滤器。

.EXAMPLE
  pwsh -NoProfile -File tools/gw-capture/capture_811_pktmon.ps1 -OutDir E:/UserTemp/pktmon-811

.NOTES
  判据（解析脚本输出）：
    * 修前（现网未打本卡）：s2c 811 的 A 段 hex = 11 00 14 00 14 00 14 00 14 00 01 00 01 00 14 23 00 00 00 00
      ⇒ 客户端 10×Word 读法 = Hit 8980 / Speed 0（缺陷复现）。
    * 修后（本卡部署后）：A 段 hex = … 14 00 23 00 00 00 ⇒ 客户端读法 Hit 20 / Speed 35。
  退出码：0 = 解析到 811 且三段各 20B；1 = 未解析到（登录没走到 play 或过滤端口不对）；2 = 前置不满足。
#>
[CmdletBinding()]
param(
  [string]$OutDir = 'E:/UserTemp/pktmon-811',
  [int]$Port = 7200,
  [string]$EtlName = 'pktmon-811.etl',
  [int]$MaxFileSizeMb = 512
)

$ErrorActionPreference = 'Stop'

function Test-Admin {
  $id = [Security.Principal.WindowsIdentity]::GetCurrent()
  (New-Object Security.Principal.WindowsPrincipal($id)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

if (-not (Test-Admin)) {
  Write-Output 'RED: 需要管理员 PowerShell（pktmon）。请用“以管理员身份运行”重开窗口。'
  exit 2
}
$pktmon = (Get-Command pktmon -ErrorAction SilentlyContinue).Source
if (-not $pktmon) {
  Write-Output 'RED: 找不到 pktmon（Win10 1809+ 自带）。'
  exit 2
}

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$etl = Join-Path $OutDir $EtlName
$pcapng = [System.IO.Path]::ChangeExtension($etl, '.pcapng')
$json = [System.IO.Path]::ChangeExtension($etl, '.811.json')
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$parser = Join-Path $repo 'tools\gw-capture\pcapng_811.py'
if (-not (Test-Path -LiteralPath $parser)) {
  Write-Output ("RED: 解析脚本不存在：{0}" -f $parser)
  exit 2
}

function Get-FilterIds {
  @(& $pktmon filter list 2>$null | Select-String -Pattern '^\s*(\d+)\s' | ForEach-Object {
    [int](($_.Matches[0].Groups[1]).Value)
  })
}

$before = @(Get-FilterIds)
& $pktmon filter add -p $Port -n 'f9-811' | Out-Null
Write-Output ("pktmon 过滤器已加：port={0}（原有 id：{1}）" -f $Port, ($before -join ','))

Write-Output ''
Write-Output '现在请在**另一个窗口**执行一次客户端登录（--headless 或人工），走到 play 阶段'
Write-Output '（看到进图/走动即可）。完成后回到本窗口按 Enter 停止捕获。'
Write-Output ''
& $pktmon start --capture --pkt-size 0 --file-name $etl --file-size $MaxFileSizeMb | Out-Null
[void](Read-Host '登录完成后按 Enter 停止捕获')
& $pktmon stop | Out-Null

# 只移除本脚本新增的过滤器，保留窗口前已有过滤器。
$after = @(Get-FilterIds)
$newIds = @($after | Where-Object { $before -notcontains $_ })
foreach ($id in $newIds) { & $pktmon filter remove $id | Out-Null }
Write-Output ("pktmon 过滤器已恢复（移除新增 id：{0}）" -f ($newIds -join ','))

if (-not (Test-Path -LiteralPath $etl)) {
  Write-Output 'RED: 没有生成 ETL（pktmon 未捕获到？）'
  exit 2
}
& $pktmon etl2pcap $etl --out $pcapng | Out-Null
if (-not (Test-Path -LiteralPath $pcapng)) {
  Write-Output 'RED: etl2pcap 未产出 pcapng。'
  exit 2
}

python -I -B $parser $pcapng --port $Port --out $json
$rc = $LASTEXITCODE
Write-Output ''
Write-Output ("原始件：{0}" -f $pcapng)
Write-Output ("解析报告：{0}" -f $json)
Write-Output ''
Write-Output '对照（A 段）：'
Write-Output '  修前 oracle/MemoryPack：11 00 14 00 14 00 14 00 14 00 01 00 01 00 14 23 00 00 00 00  (客户端读 Hit=8980 Speed=0)'
Write-Output '  修后 客户端 10×Word  ：11 00 14 00 14 00 14 00 14 00 01 00 01 00 14 00 23 00 00 00  (客户端读 Hit=20 Speed=35)'
exit $rc
