# start_mir2_server_safe.ps1 — 起栈包装器：**调用方不得用 `& … 1> log` 捕获 starter 输出**。
#
# 卡 `openmir2-start-mir2-server-wrapper-hang`（2026-12-09 cd 复现）。
#
# 背景（实测，非理论）：`start_mir2_server.ps1` 会在栈就绪后返回并打印
# `MIR2_SERVER_STACK_OK`，但它拉起的角色进程（`mir2-server`）是**孙进程**、且长期存活；
# 调用方若写成
#     & pwsh -NoProfile -File start_mir2_server.ps1 … 1> out.log 2> err.log
# PowerShell 对原生命令的重定向是「管道 + 排水线程等 EOF」：只要还有孙进程持有该句柄，
# EOF 永不到来 ⇒ 调用方永等（实测 A/B 两臂 >690s，`out.log` 0 字节，`-NoExitWatch` 无效）。
#
# 本包装器把落盘交给 `Start-Process -RedirectStandardOutput/-RedirectStandardError`
# （OS 级文件句柄，无排水线程），并用 `-Wait` 只等 **starter 进程本身**：
#     STARTER_RETURNED wait_sec=5 exit=0     ← rand1000 实测（2026-12-09 14:12:36）
# 退出码与 stdout 落盘都保留（`-OutLog`/`-ErrLog` 默认取 `-LogDir` 下 start.out.log / start.err.log）。
#
# 用法：
#   pwsh -NoProfile -File tools/m2-acceptance/start_mir2_server_safe.ps1 `
#        -Root <部署根> [-ServerExe <exe>] [-PortsProfile <json>] [-LogDir <日志目录>] `
#        [-NoExitWatch] [-StarterArgs @('-Seed','42')] [-TimeoutSec 300] [-WhatIf]
# 退出码：0 = starter 返回 0；其它 = starter 的退出码（透传）；2 = 参数/用法错误；124 = 超时（fail-closed）。
param(
  [string]$Root = '',
  [string]$ServerExe = '',
  [string]$PortsProfile = '',
  [string]$LogDir = '',
  [switch]$NoExitWatch,
  [string[]]$StarterArgs = @(),
  [int]$TimeoutSec = 300,
  [string]$StarterPath = '',   # 测试缝：默认同目录 start_mir2_server.ps1（自检用合成 starter）
  [switch]$WhatIf
)
$ErrorActionPreference = 'Stop'
if ($args.Count -gt 0) {
  [Console]::Error.WriteLine('拒绝执行：未识别参数 [' + (@($args | ForEach-Object { [string]$_ }) -join ' ') + ']')
  exit 2
}
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
$Starter = if ([string]::IsNullOrWhiteSpace($StarterPath)) { Join-Path $Here 'start_mir2_server.ps1' } else { $StarterPath }
if (-not (Test-Path -LiteralPath $Starter -PathType Leaf)) { [Console]::Error.WriteLine("RED: starter 不存在：$Starter"); exit 2 }
if ([string]::IsNullOrWhiteSpace($LogDir)) { $LogDir = Join-Path ([System.IO.Path]::GetTempPath()) ('mir2-start-' + [Guid]::NewGuid().ToString('N').Substring(0, 8)) }
New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$OutLog = Join-Path $LogDir 'start.out.log'
$ErrLog = Join-Path $LogDir 'start.err.log'

$argv = @('-NoProfile', '-File', $Starter)
if (-not [string]::IsNullOrWhiteSpace($Root)) { $argv += @('-Root', $Root) }
if (-not [string]::IsNullOrWhiteSpace($ServerExe)) { $argv += @('-ServerExe', $ServerExe) }
if (-not [string]::IsNullOrWhiteSpace($PortsProfile)) { $argv += @('-PortsProfile', $PortsProfile) }
if (-not [string]::IsNullOrWhiteSpace($LogDir)) { $argv += @('-LogDir', $LogDir) }
if ($NoExitWatch) { $argv += @('-NoExitWatch') }
if ($StarterArgs) { $argv += $StarterArgs }

if ($WhatIf) {
  Write-Output ('SAFE_WRAPPER_PLAN ' + ($argv -join ' '))
  Write-Output ("SAFE_WRAPPER_LOGS out=$OutLog err=$ErrLog")
  exit 0
}

$t0 = Get-Date
$p = Start-Process -FilePath (Get-Process -Id $PID).Path -ArgumentList $argv -WindowStyle Hidden `
  -RedirectStandardOutput $OutLog -RedirectStandardError $ErrLog -PassThru
$exited = $p.WaitForExit($TimeoutSec * 1000)
$el = [int]((Get-Date) - $t0).TotalSeconds
if (-not $exited) {
  Write-Output ("STARTER_TIMEOUT wait_sec=$el timeout=$TimeoutSec（不杀栈；调用方决定处置）")
  exit 124
}
Write-Output ("STARTER_RETURNED wait_sec=$el exit=" + $p.ExitCode)
Write-Output ("STARTER_LOGS out=$OutLog err=$ErrLog bytes_out=" + (Get-Item $OutLog -ErrorAction SilentlyContinue).Length)
exit $p.ExitCode
