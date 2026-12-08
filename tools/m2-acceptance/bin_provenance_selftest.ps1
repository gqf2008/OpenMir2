# tools/m2-acceptance/bin_provenance_selftest.ps1
# 卡 openmir2-acceptance-stack-bin-provenance：bin_provenance.ps1 的离线自测（工具门登记项）。
# 只依赖 .NET/系统命令，不需要构建产物、不连库、不起栈。
#
# 用法：powershell -NoProfile -ExecutionPolicy Bypass -File tools/m2-acceptance/bin_provenance_selftest.ps1
# 退出码：0 = 全 PASS；1 = 有 FAIL。

$ErrorActionPreference = 'Stop'
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
. (Join-Path $Here 'bin_provenance.ps1')

$script:Pass = 0
$script:Fail = 0
function Check([string]$Name, [scriptblock]$Body) {
  try {
    $r = & $Body
    if ($r) { $script:Pass++; Write-Output ("PASS " + $Name) }
    else { $script:Fail++; Write-Output ("FAIL " + $Name) }
  } catch {
    $script:Fail++
    Write-Output ("FAIL " + $Name + " : " + $_.Exception.Message)
  }
}

function Invoke-Captured([scriptblock]$Body) {
  $all = @(& $Body)
  $ok = $false
  $lines = @()
  if ($all.Count -gt 0) {
    $ok = [bool]$all[$all.Count - 1]
    if ($all.Count -gt 1) { $lines = @($all[0..($all.Count - 2)]) }
  }
  return [pscustomobject]@{ ok = $ok; lines = $lines; text = ($lines -join "`n") }
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("binprov-selftest-" + $PID)
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
try {
  # 1) sha256 已知向量（"abc" 无换行）
  Check 'sha256-已知向量' {
    $f = Join-Path $tmp 'abc.bin'
    [IO.File]::WriteAllBytes($f, [Text.Encoding]::ASCII.GetBytes('abc'))
    (Get-Mir2ProvenanceSha256 $f) -eq 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'
  }

  # 2) profile 判段：debug / release（大小写）/ 缺失
  Check 'profile-debug' {
    $d = Join-Path $tmp 't1\debug'
    New-Item -ItemType Directory -Force -Path $d | Out-Null
    (Get-Mir2ProvenanceProfile (Join-Path $d 'x.exe')) -eq 'debug'
  }
  Check 'profile-release-大小写' {
    $d = Join-Path $tmp 't2\Release'
    New-Item -ItemType Directory -Force -Path $d | Out-Null
    (Get-Mir2ProvenanceProfile (Join-Path $d 'x.exe')) -eq 'release'
  }
  Check 'profile-缺失为 null' {
    $d = Join-Path $tmp 't3\bin'
    New-Item -ItemType Directory -Force -Path $d | Out-Null
    $null -eq (Get-Mir2ProvenanceProfile (Join-Path $d 'x.exe'))
  }

  # 3) -ExpectBuiltFrom 校验
  Check 'expect-rev-合法' { (Resolve-Mir2ProvenanceExpectBuiltFrom 'ABCDEF1') -eq 'abcdef1' }
  Check 'expect-rev-太短判错' {
    try { [void](Resolve-Mir2ProvenanceExpectBuiltFrom 'abc12'); $false } catch { $true }
  }
  Check 'expect-rev-非hex判错' {
    try { [void](Resolve-Mir2ProvenanceExpectBuiltFrom 'zzzzzzz'); $false } catch { $true }
  }

  # 4) -ExpectedSha 解析
  $full = '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef'
  Check 'expect-sha-裸hex=game-svr' {
    $m = Resolve-Mir2ProvenanceExpectedSha $full @('game-svr', 'login-gate')
    $m.ContainsKey('game-svr') -and $m['game-svr'] -eq $full
  }
  Check 'expect-sha-名单条目' {
    $m = Resolve-Mir2ProvenanceExpectedSha ('LOGIN-GATE.EXE=' + $full) @('game-svr', 'login-gate')
    $m.ContainsKey('login-gate') -and $m['login-gate'] -eq $full
  }
  Check 'expect-sha-未知名字判错' {
    try { [void](Resolve-Mir2ProvenanceExpectedSha ('nope=' + $full) @('game-svr')); $false } catch { $true }
  }
  Check 'expect-sha-坏格式判错' {
    try { [void](Resolve-Mir2ProvenanceExpectedSha 'game-svr=xyz' @('game-svr')); $false } catch { $true }
  }

  # 5) 文件级负例：假 exe ⇒ SELF_REV_UNAVAILABLE（fail-closed，不跳过）
  Check 'file-假exe判红' {
    $d = Join-Path $tmp 'fix-dummy\debug'
    New-Item -ItemType Directory -Force -Path $d | Out-Null
    $fake = Join-Path $d 'game-svr.exe'
    [IO.File]::WriteAllText($fake, 'not a binary')
    $r = Invoke-Captured { Test-Mir2ProvenanceFiles -Bins @(@{ name = 'game-svr'; exe = $fake }) -RustBinDir $d }
    (-not $r.ok) -and ($r.text -match 'SELF_REV_UNAVAILABLE')
  }

  # 6) 无控制台负例（卡 openmir2-tool-gate-detached-pwsh-hang）：把进程错误模式清成 0
  #    （= detach 隐藏 pwsh / 管道捕获下子进程的默认态），对**非 PE 件**做自报核验必须
  #    ≤10s 返回 SELF_REV_UNAVAILABLE。修复前：CreateProcess 弹系统硬错误框并永久挂住
  #    （工具门 600s 超时的根因）；修复后：PE 预检直接判不可用（fail-closed）。
  Check 'selfreport-非PE件无控制台不挂起' {
    $d = Join-Path $tmp 'hang\debug'
    New-Item -ItemType Directory -Force -Path $d | Out-Null
    $fake = Join-Path $d 'game-svr.exe'
    [IO.File]::WriteAllText($fake, 'MIR2_BUILD_SELF_REV=1 not a PE image')
    $prevEm = $null
    if ($env:OS -eq 'Windows_NT') {
      $prevEm = Set-Mir2ProvenanceHardErrorMode      # 确保类型已加载，并保留旧值
      [void][Win32.ErrorMode]::SetErrorMode(0)       # 构造 detach 默认（无 SEM_FAILCRITICALERRORS）
    }
    try {
      $sw = [Diagnostics.Stopwatch]::StartNew()
      $r = Invoke-Captured { Test-Mir2ProvenanceFiles -Bins @(@{ name = 'game-svr'; exe = $fake }) -RustBinDir $d }
      $sw.Stop()
      (-not $r.ok) -and ($r.text -match 'SELF_REV_UNAVAILABLE') -and ($sw.Elapsed.TotalSeconds -lt 10)
    } finally { Restore-Mir2ProvenanceErrorMode $prevEm }
  }

  # 7) 起栈后进程路径：正例（cmd.exe 活进程）+ 负例（计划路径不符）
  Check 'process-路径正负例' {
    $cmd = (Get-Command cmd.exe).Source
    $p = Start-Process -FilePath $cmd -ArgumentList '/c', 'ping -n 8 127.0.0.1 >nul' -PassThru -WindowStyle Hidden
    try {
      Start-Sleep -Milliseconds 400
      $good = Invoke-Captured { Test-Mir2ProvenanceProcesses -Started @(@{ name = 'game-svr'; pid = $p.Id; exe = $cmd }) }
      $fakeExe = Join-Path $tmp 'fake\debug\other.exe'
      New-Item -ItemType Directory -Force -Path (Split-Path -Parent $fakeExe) | Out-Null
      Copy-Item -LiteralPath $cmd -Destination $fakeExe -Force
      $bad = Invoke-Captured { Test-Mir2ProvenanceProcesses -Started @(@{ name = 'game-svr'; pid = $p.Id; exe = $fakeExe }) }
      $good.ok -and (-not $bad.ok) -and ($bad.text -match 'PROCESS_PATH_MISMATCH')
    } finally {
      try { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } catch {}
    }
  }
} finally {
  Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Output ("BIN_PROVENANCE_SELFTEST pass={0} fail={1}" -f $script:Pass, $script:Fail)
if ($script:Fail -gt 0) { Write-Output 'RED'; exit 1 }
Write-Output 'GREEN'
exit 0
