# selftest_start_wrapper.ps1 — 卡 `openmir2-start-mir2-server-wrapper-hang` 的四组牙（合成 starter，不占端口）。
#
# 牙矩阵（B0/B1 = 旧写法「排水重定向」，预期**挂**；S0/S1 = 安全包装器，预期**返回**）：
#   B0 `& pwsh -File stub 1> log`（stub 起 watcher 孙进程）           ⇒ HANG
#   B1 `& pwsh -File stub -NoExitWatch 1> log`（仅角色孙进程）          ⇒ HANG
#   S0 safe wrapper（stub 起 watcher）                                 ⇒ RETURN, log 含 STACK_OK
#   S1 safe wrapper -NoExitWatch                                       ⇒ RETURN
#   另：退出码透传（stub exit 7 ⇒ wrapper exit 7）
#
# 判红条件：S0/S1 不返回、log 缺 STACK_OK、退出码不透传、B0/B1 「意外返回」（说明结论变了要重判）。
param([int]$HangProbeSec = 15, [int]$SafeTimeoutSec = 60)
$ErrorActionPreference = 'Continue'
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ('tsw-' + [Guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$fails = New-Object System.Collections.Generic.List[string]
function Check([bool]$cond, [string]$name, [string]$detail) {
  if ($cond) { Write-Output ("PASS " + $name) } else { Write-Output ("FAIL " + $name + " :: " + $detail); $script:fails.Add($name) }
}

$stub = Join-Path $tmp 'stub-starter.ps1'
@'
param([switch]$NoExitWatch, [int]$ExitCode = 0)
if (-not $NoExitWatch) {
  Start-Process pwsh -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 90' -WindowStyle Hidden | Out-Null
}
Start-Process pwsh -ArgumentList '-NoProfile','-Command','Start-Sleep -Seconds 90' -WindowStyle Hidden `
  -RedirectStandardOutput (Join-Path $PSScriptRoot 'role.out.log') -RedirectStandardError (Join-Path $PSScriptRoot 'role.err.log') | Out-Null
Write-Output 'MIR2_SERVER_STACK_OK stub'
exit $ExitCode
'@ | Set-Content -LiteralPath $stub -Encoding UTF8

function Kill-Lefts {
  Get-CimInstance Win32_Process -Filter "Name='pwsh.exe'" | Where-Object { $_.CommandLine -like '*Start-Sleep -Seconds 90*' } |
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
  $argv = @('-NoProfile','-File',$safe,'-LogDir',$log,'-TimeoutSec',[string]$SafeTimeoutSec,'-StarterPath',$StubPath)
  if ($NoExitWatch) { $argv += '-NoExitWatch' }
  $t0 = Get-Date
  $raw = & pwsh @argv 2>&1
  $rc = $LASTEXITCODE
  $el = [int]((Get-Date) - $t0).TotalSeconds
  Kill-Lefts
  $outLog = Join-Path $log 'start.out.log'
  return @{ rc = $rc; elapsed = $el; output = ($raw -join "`n"); log_bytes = (Get-Item $outLog -ErrorAction SilentlyContinue).Length }
}

Write-Output ("SELFTEST_START_WRAPPER tmp=" + $tmp)
$b0 = Run-Drain;            Check (-not $b0.returned) 'B0 drain+watcher ⇒ HANG（实测）' ("returned=" + $b0.returned + " log=" + $b0.log_bytes)
$b1 = Run-Drain -NoExitWatch; Check (-not $b1.returned) 'B1 drain+-NoExitWatch ⇒ HANG（实测）' ("returned=" + $b1.returned + " log=" + $b1.log_bytes)
$s0 = Run-Safe;             Check (($s0.rc -eq 0) -and ($s0.output -match 'STARTER_RETURNED')) 'S0 safe+watcher ⇒ RETURN' ("rc=" + $s0.rc + " el=" + $s0.elapsed + " out=" + $s0.output)
$s1 = Run-Safe -NoExitWatch; Check (($s1.rc -eq 0) -and ($s1.output -match 'STARTER_RETURNED')) 'S1 safe+-NoExitWatch ⇒ RETURN' ("rc=" + $s1.rc + " el=" + $s1.elapsed)
$stub7 = Join-Path $tmp 'stub-exit7.ps1'
"Write-Output 'MIR2_SERVER_STACK_OK stub7'`nexit 7" | Set-Content -LiteralPath $stub7 -Encoding UTF8
$s2 = Run-Safe -NoExitWatch -StubPath $stub7; Check ($s2.rc -eq 7) 'S2 退出码透传（7）' ("rc=" + $s2.rc)
$stackOk = (Get-ChildItem $tmp -Directory -Filter 'safe-*' | ForEach-Object { Get-ChildItem $_.FullName -Filter 'start.out.log' } | Where-Object { (Get-Content $_.FullName -Raw -ErrorAction SilentlyContinue) -match 'MIR2_SERVER_STACK_OK' } | Measure-Object).Count
Check ($stackOk -ge 2) 'S3 安全臂 stdout 落盘含 STACK_OK（≥2 次）' ("hits=" + $stackOk)

Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
if ($fails.Count -gt 0) { Write-Output ("SELFTEST_START_WRAPPER RED (" + $fails.Count + " failed)"); exit 1 }
Write-Output 'SELFTEST_START_WRAPPER GREEN'
exit 0
