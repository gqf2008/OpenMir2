#requires -Version 5
<#
.SYNOPSIS
  B5 窗口起栈前的只读端口忙检（不起进程、不绑端口）。
.DESCRIPTION
  读 tools/window/shard/ports_b5.json 的 ports_by_role，用一次 `netstat -ano -p TCP`
  解析 Listen 行（比逐端口 Get-NetTCPConnection 快且无 CIM 抖动）。
  任一被占 ⇒ 打印 BUSY 明细并以 1 退出；全空闲 ⇒ 打印 IDLE 并以 0 退出。
.PARAMETER Profile
  ports_b5.json 路径（默认与本脚本同目录）。
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools/window/shard/check_ports_b5.ps1
#>
param(
  [string]$Profile = ''
)
$ErrorActionPreference = 'Stop'
if ([string]::IsNullOrWhiteSpace($Profile)) {
  $Profile = Join-Path $PSScriptRoot 'ports_b5.json'
}
if (-not (Test-Path -LiteralPath $Profile -PathType Leaf)) {
  Write-Output "RED: 找不到端口剖面：$Profile"
  exit 2
}
try {
  $doc = Get-Content -LiteralPath $Profile -Raw -ErrorAction Stop | ConvertFrom-Json
} catch {
  Write-Output "RED: 端口剖面不是合法 JSON：$Profile"
  exit 2
}
if (-not ($doc.PSObject.Properties.Name -contains 'ports_by_role')) {
  Write-Output "RED: 端口剖面缺 ports_by_role：$Profile"
  exit 2
}

$wanted = @{}
foreach ($prop in $doc.ports_by_role.PSObject.Properties) {
  foreach ($v in @($prop.Value)) { $wanted[[int]$v] = $prop.Name }
}

# Listen 行形如： TCP    0.0.0.0:7000    0.0.0.0:0    LISTENING    1234
$listen = @{}
foreach ($line in (& netstat -ano -p TCP)) {
  if ($line -notmatch '^\s*TCP\s+(\S+):(\d+)\s+\S+\s+LISTENING\s+(\d+)\s*$') { continue }
  $port = [int]$Matches[2]
  if (-not $wanted.ContainsKey($port)) { continue }
  if (-not $listen.ContainsKey($port)) { $listen[$port] = @() }
  $listen[$port] += [pscustomobject]@{ addr = $Matches[1]; pid = [int]$Matches[3] }
}

$busy = @()
foreach ($port in ($listen.Keys | Sort-Object)) {
  $role = $wanted[[int]$port]
  foreach ($e in $listen[$port]) {
    $pname = ''
    try { $pname = (Get-Process -Id $e.pid -ErrorAction Stop).ProcessName } catch { $pname = '?' }
    $busy += ("BUSY {0,-10} {1,5} pid={2} proc={3} addr={4}" -f $role, $port, $e.pid, $pname, $e.addr)
  }
}
if ($busy.Count -gt 0) {
  $busy | ForEach-Object { Write-Output $_ }
  Write-Output "PORTS_B5_BUSY n=$($busy.Count)"
  exit 1
}
Write-Output "PORTS_B5_IDLE roles=$(@($doc.ports_by_role.PSObject.Properties).Count) ports=$($wanted.Count) profile=$Profile"
exit 0
