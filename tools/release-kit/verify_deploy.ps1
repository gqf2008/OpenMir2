#requires -Version 5
<#
.SYNOPSIS
  verify_deploy.ps1 — 发布包的部署自检：game-svr **实际生效**的名字模板占位符语义必须是期望值（缺省 delphi）。

.DESCRIPTION
  读 <LogDir>\game-svr.out.log 里「头顶名字模板占位符语义：<mode>（MIR2_NAME_TEMPLATE_FORMAT=<值>）…」一行，
  模式词与回显值都逐字符等于 -Expect 才算通过。
  数据来源：那一行是 game-svr **进程自己**在启动时写的 stdout（加载 String.conf 之后的一行 INF，早于监听
  端口），由 start_mir2_server.ps1 的 Start-ChildProcess 重定向落到这个文件。本脚本自己读文件、自己用
  下面的正则解析，不调用启动器、不接它的解析结果（启动器的读回另有一份相同的正则）——两处是对同一个
  数据源的两次独立读取，不是互为佐证。

  为什么要有它：引擎默认仍是 dotnet（= 参考服务端 C# oracle 口径）；「部署默认 = 原版语义（delphi）」
  由发布套件承担。机器重启、或有人绕过启动包装直接起栈，都会回到字面量 %s / %d ——
  这道自检把「实际生效值」变成可机判的结论。

  退出码：0 = 生效值 == 期望；
          1 = 不通过 —— 生效值与期望不符，或日志里读不到那一行（栈没起来 / 二进制不含该功能）；
          2 = 参数或前置不满足（缺 -LogDir / 目录不存在 / -Expect 非法 / 目录里没有 game-svr.out.log）。
  只读：不启动、不停止任何进程，不改任何文件。Windows PowerShell 5.1 可跑；只用 .NET，不用模块命令
  （从 pwsh 7 / Git Bash 起时 PSModulePath 可能被污染）。

.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File tools\release-kit\verify_deploy.ps1 -LogDir <包根>\logs\mir2-server
#>
param(
  [string]$LogDir = '',
  [string]$Expect = 'delphi'
)

$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($LogDir)) {
  Write-Output 'RED: 缺 -LogDir（启动器的日志目录，内含 game-svr.out.log）'
  exit 2
}
if (-not (Test-Path -LiteralPath $LogDir -PathType Container)) {
  Write-Output ("RED: -LogDir 不是已存在的目录：{0}" -f $LogDir)
  exit 2
}
if (($Expect -cne 'dotnet') -and ($Expect -cne 'delphi')) {
  Write-Output ("RED: -Expect 非法：'{0}'（只允许 dotnet | delphi；大小写敏感、不 trim——不猜）" -f $Expect)
  exit 2
}
$log = Join-Path $LogDir 'game-svr.out.log'
if (-not (Test-Path -LiteralPath $log -PathType Leaf)) {
  Write-Output ("RED: 找不到 game-svr 启动日志：{0}（栈没有在这个 LogDir 起过；不猜）" -f $log)
  exit 2
}

# 与 start_mir2_server.ps1 的 Test-NameTemplateLine 同一口径（两处各留一份：启动器是发布包里的未修改副本）。
# 模式 = 一个字母串 + 紧随的若干非 ASCII 字符 + 字面 MIR2_NAME_TEMPLATE_FORMAT= + 回显值（到第一个非 [A-Za-z0-9_-] 为止）。
#
# 读法：栈还在运行时 game-svr 的 stdout 句柄（启动器 Start-Process -RedirectStandardOutput 留给它的）仍在被写，
# ReadAllText（FileShare.Read）此时必抛共享冲突（总监 2026-12-05 对现网日志实测）⇒ 必须显式用
# FileShare.ReadWrite 打开。.NET 写法，不依赖 cmdlet / 模块。
$text = $null
try {
  $share = ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete)
  $fs = [System.IO.File]::Open($log, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, $share)
  try {
    $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8)
    try { $text = $sr.ReadToEnd() } finally { $sr.Dispose() }
  } finally {
    $fs.Dispose()
  }
} catch {
  Write-Output ("RED: 读不了 game-svr 启动日志（被独占或不可读）：{0} —— {1}（不猜）" -f $log, $_.Exception.Message)
  exit 2
}
$rx = New-Object System.Text.RegularExpressions.Regex('([A-Za-z]+)[^\x00-\x7F]+MIR2_NAME_TEMPLATE_FORMAT=([A-Za-z0-9_-]*)')
$m = $rx.Match($text)
Write-Output ("DEPLOY_EXPECT {0}" -f $Expect)
if (-not $m.Success) {
  Write-Output ("DEPLOY_CHECK FAILED: 日志里没有「名字模板占位符语义」生效行（{0}）—— 栈没起来，或二进制不含该功能（早于头顶名字卡的构建）" -f $log)
  exit 1
}
$mode = $m.Groups[1].Value
$shown = $m.Groups[2].Value
Write-Output ("NAME_TEMPLATE_EFFECTIVE {0}（日志回显 MIR2_NAME_TEMPLATE_FORMAT={1}）" -f $mode, $shown)
if (($mode -ceq $Expect) -and ($shown -ceq $Expect)) {
  Write-Output ("DEPLOY_CHECK OK（game-svr 生效的名字模板占位符语义 = {0}）" -f $Expect)
  exit 0
}
Write-Output ("DEPLOY_CHECK FAILED: game-svr 生效的名字模板占位符语义 = {0}（回显 {1}），期望 {2} —— 部署默认没有生效" -f $mode, $shown, $Expect)
exit 1
