#requires -Version 5
<#
.SYNOPSIS
  start_server.ps1 — 发布包的启动包装：部署默认 = 原版语义（-NameTemplateFormat delphi），起栈后自动做部署自检。

.DESCRIPTION
  1. 调随包的 tools\m2-acceptance\start_mir2_server.ps1（未修改副本）按固定顺序起六角色栈；
  2. 固定传 -NameTemplateFormat delphi —— 可被显式参数覆盖；
  3. 起栈成功后调 tools\release-kit\verify_deploy.ps1，读 game-svr 启动日志里的生效值：
     不是 delphi 即失败（包括有人显式改成 dotnet —— 部署默认被关闭必须可见）。

  为什么是包装而不是改启动器缺省：启动器是「对拍 / 窗口脚本」的公共入口，它的缺省必须等于参考服务端
  （C# oracle）口径；引擎默认与开关取值规则（环境变量恰等于 delphi 才启用）都不动。
  现网 String.conf 的名字模板与喊话提示模板是 Delphi 的 %s / %d 写法 —— dotnet 口径下玩家头顶名字
  显示成字面量 %s、喊话提示显示成字面量 %d；delphi 才是原版语义（真名 / 真数）。

  关闭原版语义（回到参考服务端口径）：
      powershell -ExecutionPolicy Bypass -File tools\release-kit\start_server.ps1 -NameTemplateFormat dotnet
      —— 自检会失败并点名（本包装的部署判据就是 delphi）。只是想按参考口径起栈而不做部署判定，
         请直接调启动器：tools\m2-acceptance\start_mir2_server.ps1（缺省即 dotnet）。

  透传给启动器的参数：-Root（缺省 = 本包根，按本脚本位置解析）/ -LogDir / -WaitSeconds / -Seed /
  -PortsProfile / -WhatIf。-PortsProfile 用于包内配置不是标准端口的场合（例如备用端口私有栈）：它是
  启动器的忙检 / 就绪端口表，不给就按标准端口 5000/6000/7000/7100/7200 判。
  -WhatIf 只打印计划（其中含 NAME_TEMPLATE_FORMAT delphi），不起栈、不做自检。
  -SkipVerify 显式跳过第 3 步（会打印 SKIPPED；仅限排查）。

  -ServerExe 与 -RequireRelease 互斥（启动器口径：显式 -ServerExe 的构建类型是 Explicit，-RequireRelease
  只放行 Release）⇒ 本包装不透传 -ServerExe，二进制固定走包内 mir2-rs\target\release\mir2-server.exe。

  退出码：启动器非 0 ⇒ 原样返回（启动器：1 = RED，2 = 参数 / 前置不满足）；否则取自检结果
          （0 = 通过；1 = 生效值不是 delphi；2 = 自检前置不满足）。
  自检失败时**不自动停栈**（停不停由人决定）——输出里给出停栈命令。
  Windows PowerShell 5.1 可跑；只用 .NET，不用模块命令。

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools\release-kit\start_server.ps1

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools\release-kit\start_server.ps1 -WhatIf
#>
param(
  [string]$Root = '',
  [string]$NameTemplateFormat = 'delphi',
  [string]$LogDir = '',
  [int]$WaitSeconds = 60,
  [string]$Seed = '',
  [string]$PortsProfile = '',
  [switch]$WhatIf,
  [switch]$SkipVerify
)

$ErrorActionPreference = 'Stop'
# 卡 `openmir2-start-script-whatif-ineffective`：不带 [CmdletBinding()] 的脚本会把**未绑定**的
# 命名参数静默收进 $args——`-WhatIf` 被吞掉后脚本按实跑执行，等于把「只核对计划」变成
# 「真起栈」。fail-closed：任何未识别参数一律拒绝（0 进程、0 端口）。
if ($args.Count -gt 0) {
  [Console]::Error.WriteLine('拒绝执行：未识别的参数 [' + (@($args | ForEach-Object { [string]$_ }) -join ' ') +
    ']。不把 -WhatIf 或其它未识别参数静默当成实跑（卡 openmir2-start-script-whatif-ineffective）。')
  exit 2
}

if ([string]::IsNullOrWhiteSpace($Root)) {
  # 包根 = 本脚本所在 tools\release-kit 的上两级。
  $Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
}
$launcher = Join-Path $Root 'tools\m2-acceptance\start_mir2_server.ps1'
$verifier = Join-Path $Root 'tools\release-kit\verify_deploy.ps1'
if (-not (Test-Path -LiteralPath $launcher -PathType Leaf)) {
  Write-Output ("RED: 包里找不到启动器：{0}（-Root 是否指到包根？）" -f $launcher)
  exit 2
}
if ((-not $WhatIf) -and (-not $SkipVerify) -and -not (Test-Path -LiteralPath $verifier -PathType Leaf)) {
  Write-Output ("RED: 包里找不到部署自检：{0}" -f $verifier)
  exit 2
}
# 与启动器的缺省同口径：未给 -LogDir 时日志在 <Root>\logs\mir2-server。
if ([string]::IsNullOrWhiteSpace($LogDir)) { $LogDir = Join-Path $Root 'logs\mir2-server' }

Write-Output ("PACKAGE_ROOT {0}" -f $Root)
Write-Output ("DEPLOY_DEFAULT_NAME_TEMPLATE_FORMAT {0}（本包装传给启动器的 -NameTemplateFormat；缺省 delphi = 原版语义）" -f $NameTemplateFormat)

$launcherArgs = @{
  Root                = $Root
  NameTemplateFormat  = $NameTemplateFormat
  LogDir              = $LogDir
  WaitSeconds         = $WaitSeconds
}
if (-not [string]::IsNullOrWhiteSpace($Seed)) { $launcherArgs['Seed'] = $Seed }
if (-not [string]::IsNullOrWhiteSpace($PortsProfile)) { $launcherArgs['PortsProfile'] = $PortsProfile }
if ($WhatIf) { $launcherArgs['WhatIf'] = $true }

& $launcher @launcherArgs
$rc = $LASTEXITCODE
Write-Output ("LAUNCHER_RC {0}" -f $rc)
if ($rc -ne 0) { exit $rc }
if ($WhatIf) {
  Write-Output 'DEPLOY_CHECK SKIPPED（-WhatIf 不起栈，无生效值可读）'
  exit 0
}
if ($SkipVerify) {
  Write-Output 'DEPLOY_CHECK SKIPPED（显式 -SkipVerify：部署默认没有被验证）'
  exit 0
}

& $verifier -LogDir $LogDir -Expect 'delphi'
$vrc = $LASTEXITCODE
if ($vrc -eq 0) { exit 0 }
if ($vrc -eq 2) { exit 2 }
Write-Output 'DEPLOY_CHECK FAILED: 发布包按原版语义（delphi）部署的判据不成立'
Write-Output ("HINT: 栈仍在运行（名字模板占位符语义不是 delphi）。本包装不自动停栈——要停请执行：powershell -ExecutionPolicy Bypass -File tools\m2-acceptance\stop_mir2_server.ps1 -Root {0}" -f $Root)
exit 1
