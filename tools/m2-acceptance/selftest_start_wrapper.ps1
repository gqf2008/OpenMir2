# selftest_start_wrapper.ps1 — 卡 `openmir2-start-mir2-server-wrapper-hang` 的四臂牙（合成 starter，不占端口）。
#
# 并发安全（47 预审①）：每次运行生成**唯一 marker** `__tsw_<tag>__` 写进合成孙进程的命令行，
#   `Kill-Lefts` 只按本 tag 清理，绝不按全局命令行匹配——两份牙并发跑也不会互杀 stub 孙进程。
# 耗时断言（47 预审② + 84 P3-②）：S 臂不是「返回就算过」——安全包装器的调用方自己用
#   `Start-Process -Wait -Redirect*`（而非 `& … 2>&1` 排水捕获）启动；**每臂都有显式墙钟上限**
#   `Run-Safe` 内 `WaitForExit((SafeLimit+10)s)`，超时即杀 + rc=-1 ⇒ 该臂牙红（不等工具门 300s
#   超时才发现）；上限内再断言 elapsed ≤ SafeLimit（默认 15s），而合成孙进程刻意存活 120s
#   ⇒ 证明「调用方不等孙进程」，不是等它死了才 EOF。
#
# 牙矩阵（B0/B1 旧写法「排水重定向」预期挂；S0/S1 安全包装器预期返回且 ≤15s）：
#   B0 `& pwsh -File stub 1> log`（stub 起 watcher 孙进程）        ⇒ HANG（上限 HangProbeSec）
#   B1 `& pwsh -File stub -NoExitWatch 1> log`                    ⇒ HANG（上限 HangProbeSec）
#   S0 safe wrapper（stub 起 watcher）                             ⇒ RETURN ≤15s + STACK_OK
#   S1 safe wrapper -NoExitWatch                                   ⇒ RETURN ≤15s
#   S2 退出码透传（stub exit 7 ⇒ wrapper exit 7）
#   S4 包装器 -TimeoutSec 超时 ⇒ rc=124 + STARTER_TIMEOUT 且不杀栈
#   S3 安全臂 stdout 落盘含 STACK_OK（≥2 次）
#
# 边界（P3-3，登记不阻塞）：本修法只覆盖「外部 wrapper 直接 Start-Process 目标脚本」形态；
#   `Start-Process -Redirect*` 在 **WMI 孙进程派生链**下也挂过（W-A 车道实录）——那种调用链要另验，
#   不得按本牙结论外推。
# 负例（自检用）：`TSW_WILDCARD_CLEANUP=1` 故意退化为按任意 `__tsw_` 标记清理 ⇒ P2 牙必须红。
param([int]$HangProbeSec = 15, [int]$SafeLimitSec = 15, [int]$GrandchildSec = 120)
$ErrorActionPreference = 'Continue'
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
$tag = '__tsw_' + [Guid]::NewGuid().ToString('N').Substring(0, 8) + '__'
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ('tsw-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$fails = New-Object System.Collections.Generic.List[string]
function Check([bool]$cond, [string]$name, [string]$detail) {
  if ($cond) { Write-Output ("PASS " + $name) } else { Write-Output ("FAIL " + $name + " :: " + $detail); $script:fails.Add($name) }
}

$stub = Join-Path $tmp 'stub-starter.ps1'
@"
param([switch]`$NoExitWatch, [int]`$ExitCode = 0)
`$marker = '$tag'
function Spawn-Long([string]`$mode) {
  `$cmd = 'Start-Sleep -Seconds $GrandchildSec; # ' + `$marker + ' ' + `$mode
  if (`$mode -eq 'redirected') {
    Start-Process pwsh -ArgumentList '-NoProfile','-Command',`$cmd -WindowStyle Hidden -RedirectStandardOutput (Join-Path `$PSScriptRoot ('role-' + `$marker + '.out')) -RedirectStandardError (Join-Path `$PSScriptRoot ('role-' + `$marker + '.err')) | Out-Null
  } else {
    Start-Process pwsh -ArgumentList '-NoProfile','-Command',`$cmd -WindowStyle Hidden | Out-Null
  }
}
if (-not `$NoExitWatch) { Spawn-Long 'watcher' }
Spawn-Long 'redirected'
Write-Output 'MIR2_SERVER_STACK_OK stub'
exit `$ExitCode
"@ | Set-Content -LiteralPath $stub -Encoding UTF8

function Kill-Lefts {
  # 只杀**本 tag** 的合成孙进程；绝不按全局命令行匹配（47 预审①）。
  # 负例开关 `TSW_WILDCARD_CLEANUP=1`：故意退化为「按任意 __tsw_ 标记」清理，用来证明 P2 牙能红
  # （自检用：该模式下他 tag 哨兵会被误杀 ⇒ P2 FAIL ⇒ 整牙 RED）。生产/工具门跑法恒不带此 env。
  $pattern = if ($env:TSW_WILDCARD_CLEANUP -eq '1') { '*__tsw_*' } else { '*' + $tag + '*' }
  Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" |
    Where-Object { $_.CommandLine -like $pattern } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

function Run-Drain([switch]$NoExitWatch) {
  $esc = Join-Path $tmp ("drain-" + [Guid]::NewGuid().ToString('N').Substring(0,6) + '.ps1')
  $line = if ($NoExitWatch) { "& pwsh -NoProfile -File '$stub' -NoExitWatch 1> '$tmp\out.log' 2> '$tmp\err.log'" }
          else { "& pwsh -NoProfile -File '$stub' 1> '$tmp\out.log' 2> '$tmp\err.log'" }
  "Set-Location '$tmp'`n$line`nexit 0" | Set-Content -LiteralPath $esc -Encoding UTF8
  $p = Start-Process pwsh -ArgumentList '-NoProfile','-File',$esc -WindowStyle Hidden -PassThru
  $ret = $p.WaitForExit($HangProbeSec * 1000)
  if (-not $ret) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
  Kill-Lefts
  return @{ returned = $ret; log_bytes = (Get-Item (Join-Path $tmp 'out.log') -ErrorAction SilentlyContinue).Length }
}

function Run-Safe([switch]$NoExitWatch, [string]$StubPath = '') {
  if ([string]::IsNullOrWhiteSpace($StubPath)) { $StubPath = $stub }
  $safe = Join-Path $Here 'start_mir2_server_safe.ps1'
  $log = Join-Path $tmp ("safe-" + [Guid]::NewGuid().ToString('N').Substring(0,6))
  $argv = @('-NoProfile','-File',$safe,'-LogDir',$log,'-TimeoutSec',[string]($SafeLimitSec + 20),'-StarterPath',$StubPath)
  if ($NoExitWatch) { $argv += '-NoExitWatch' }
  $out = Join-Path $tmp 'safe-caller.out'
  $err = Join-Path $tmp 'safe-caller.err'
  $t0 = Get-Date
  # 调用方自身也用 Start-Process -Wait -Redirect*（不用 `& … 2>&1` 排水捕获）——
  # 否则测的是「调用方的排水会不会挂」，而不是包装器有没有返回。
  # 每臂显式墙钟上限（84 P3-②）：包装器若回归成挂，这里 (SafeLimit+10)s 到点即杀并返回
  # exited=$false / rc=-1 ⇒ S 臂当场红，而不是吊到工具门 300s 单项预算才发现。
  $p = Start-Process pwsh -ArgumentList $argv -WindowStyle Hidden -PassThru `
        -RedirectStandardOutput $out -RedirectStandardError $err
  $exited = $p.WaitForExit(($SafeLimitSec + 10) * 1000)
  if (-not $exited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
  $el = [int]((Get-Date) - $t0).TotalSeconds
  $rc = if ($exited) { $p.ExitCode } else { -1 }
  $text = ''
  if (Test-Path $out) { $text = [string](Get-Content $out -Raw -ErrorAction SilentlyContinue) }
  $outLog = Join-Path $log 'start.out.log'
  Kill-Lefts
  return @{ rc = $rc; elapsed = $el; exited = $exited; output = $text; log_bytes = (Get-Item $outLog -ErrorAction SilentlyContinue).Length }
}

Write-Output ("SELFTEST_START_WRAPPER tmp=" + $tmp + " tag=" + $tag)

# 牙P1（标记唯一性）：开跑前不得有任何进程命中本 tag（GUID 全新；被复用即红）。
$preHit = (Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" | Where-Object { $_.CommandLine -like ('*' + $tag + '*') } | Measure-Object).Count
Check ($preHit -eq 0) 'P1 本 tag 开跑前无命中（标记唯一）' ("hits=" + $preHit)
# 牙P2（清理精确性）：放一个**他 tag**的哨兵进程，跑完全部臂后必须仍存活（证清理不按全局命令行误杀）。
$foreign = '__tsw_foreign_' + [Guid]::NewGuid().ToString('N').Substring(0, 8) + '__'
Start-Process pwsh -ArgumentList '-NoProfile','-Command',("Start-Sleep -Seconds " + $GrandchildSec + "; # " + $foreign) -WindowStyle Hidden | Out-Null
$b0 = Run-Drain;              Check (-not $b0.returned) 'B0 drain+watcher ⇒ HANG（实测）' ("returned=" + $b0.returned + " log=" + $b0.log_bytes)
$b1 = Run-Drain -NoExitWatch; Check (-not $b1.returned) 'B1 drain+-NoExitWatch ⇒ HANG（实测）' ("returned=" + $b1.returned + " log=" + $b1.log_bytes)
$s0 = Run-Safe
Check (($s0.rc -eq 0) -and ($s0.output -match 'STARTER_RETURNED')) 'S0 safe+watcher ⇒ RETURN' ("rc=" + $s0.rc + " el=" + $s0.elapsed + " log=" + $s0.log_bytes)
Check ($s0.exited -and $s0.elapsed -le $SafeLimitSec) ('S0 调用方 elapsed ≤ ' + $SafeLimitSec + 's（不等孙进程，孙进程存活 ' + $GrandchildSec + 's）') ("el=" + $s0.elapsed)
$s1 = Run-Safe -NoExitWatch
Check (($s1.rc -eq 0) -and ($s1.elapsed -le $SafeLimitSec)) ('S1 safe+-NoExitWatch ⇒ RETURN ≤ ' + $SafeLimitSec + 's') ("rc=" + $s1.rc + " el=" + $s1.elapsed)
$stub7 = Join-Path $tmp 'stub-exit7.ps1'
("param([switch]`$NoExitWatch)`nWrite-Output 'MIR2_SERVER_STACK_OK stub7'`nexit 7") | Set-Content -LiteralPath $stub7 -Encoding UTF8
$s2 = Run-Safe -NoExitWatch -StubPath $stub7; Check ($s2.rc -eq 7) 'S2 退出码透传（7）' ("rc=" + $s2.rc)
# 牙S4（P3-2）：stub 长睡 30s + 包装器 -TimeoutSec 5 ⇒ rc=124、输出 STARTER_TIMEOUT、**不杀栈**（stub 仍存活）。
$stubSlow = Join-Path $tmp 'stub-slow.ps1'
"param([switch]`$NoExitWatch)`nStart-Sleep -Seconds 30`nWrite-Output 'MIR2_SERVER_STACK_OK slow'`nexit 0" | Set-Content -LiteralPath $stubSlow -Encoding UTF8
$safePath = Join-Path $Here 'start_mir2_server_safe.ps1'
$logT = Join-Path $tmp 'safe-timeout'
$outT = Join-Path $tmp 'safe-timeout.out'
$pT = Start-Process pwsh -ArgumentList @('-NoProfile','-File',$safePath,'-LogDir',$logT,'-TimeoutSec','5','-StarterPath',$stubSlow) -WindowStyle Hidden -PassThru -RedirectStandardOutput $outT -RedirectStandardError (Join-Path $tmp 'safe-timeout.err')
# 每臂墙钟上限（84 P3-②）：-TimeoutSec 5 预期 ~5s 返回；给它 60s 上限，超时即杀并判红。
$tExited = $pT.WaitForExit(60000)
if (-not $tExited) { Stop-Process -Id $pT.Id -Force -ErrorAction SilentlyContinue }
$rcT = if ($tExited) { $pT.ExitCode } else { -1 }
$textT = [string](Get-Content $outT -Raw -ErrorAction SilentlyContinue)
Check ($tExited -and ($rcT -eq 124) -and ($textT -match 'STARTER_TIMEOUT')) 'S4 -TimeoutSec ⇒ rc=124 + STARTER_TIMEOUT' ("exited=" + $tExited + " rc=" + $rcT + " out=" + $textT)
$slowAlive = (Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" | Where-Object { $_.CommandLine -like ('*stub-slow.ps1*') } | Measure-Object).Count
Check ($slowAlive -ge 1) 'S4 超时不杀栈（stub 仍存活）' ("alive=" + $slowAlive)
Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" | Where-Object { $_.CommandLine -like ('*stub-slow.ps1*') } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }

$stackOk = (Get-ChildItem $tmp -Directory -Filter 'safe-*' | ForEach-Object { Get-ChildItem $_.FullName -Filter 'start.out.log' -ErrorAction SilentlyContinue } | Where-Object { (Get-Content $_.FullName -Raw -ErrorAction SilentlyContinue) -match 'MIR2_SERVER_STACK_OK' } | Measure-Object).Count
Check ($stackOk -ge 2) 'S3 安全臂 stdout 落盘含 STACK_OK（≥2 次）' ("hits=" + $stackOk)

Kill-Lefts
$foreignAlive = (Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" | Where-Object { $_.CommandLine -like ('*' + $foreign + '*') } | Measure-Object).Count
Check ($foreignAlive -ge 1) 'P2 他 tag 哨兵存活（清理不误杀）' ("alive=" + $foreignAlive)
Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" | Where-Object { $_.CommandLine -like ('*' + $foreign + '*') } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
if ($fails.Count -gt 0) { Write-Output ("SELFTEST_START_WRAPPER RED (" + $fails.Count + " failed)"); exit 1 }
Write-Output 'SELFTEST_START_WRAPPER GREEN'
exit 0
