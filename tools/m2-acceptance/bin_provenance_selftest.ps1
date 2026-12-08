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

function Invoke-NoConsoleChild([string]$DriverPath, [string[]]$DriverArgs, [int]$TimeoutMs) {
  # **卡 openmir2-tool-gate-detached-pwsh-hang · 确定性夹具（e6 review 1f24f79b P1）**：
  # 硬错误框是模态/状态相关的；「本进程清 0 再调函数」撤掉修复时约 50% 假绿。
  # 改为新起**无控制台**子进程，driver 出生第一行 SetErrorMode(0)（自设，不靠继承；
  # P3：错误模式只按 CreateProcess 创建时继承，此后父进程再改不影响已创建进程）。
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = (Get-Process -Id $PID).Path
  $quoted = @($DriverPath) + $DriverArgs | ForEach-Object { '"' + ([string]$_) + '"' }
  $psi.Arguments = (@('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File') + $quoted) -join ' '
  $psi.UseShellExecute = $false
  $psi.CreateNoWindow = $true
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $prev = Set-Mir2ProvenanceHardErrorMode
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $timedOut = $false
  $rc = -1
  $out = ''
  $proc = $null
  try { $proc = [System.Diagnostics.Process]::Start($psi) } catch { $proc = $null } finally {
    Restore-Mir2ProvenanceErrorMode $prev
  }
  if ($null -ne $proc) {
    if (-not $proc.WaitForExit($TimeoutMs)) {
      $timedOut = $true
      try { $proc.Kill() } catch {}
      try { [void]$proc.WaitForExit(5000) } catch {}
    }
    try { $out = ($proc.StandardOutput.ReadToEnd() + $proc.StandardError.ReadToEnd()) } catch { $out = '' }
    if (-not $timedOut) { try { $rc = $proc.ExitCode } catch { $rc = -1 } }
  }
  $sw.Stop()
  return [pscustomobject]@{ TimedOut = $timedOut; Rc = [int]$rc; Elapsed = $sw.Elapsed.TotalSeconds; Text = $out }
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

  # 6) **确定性负例**（卡 openmir2-tool-gate-detached-pwsh-hang；e6 review 1f24f79b P1；
  #    e6 初判 ①② 复核轮）。背景（实测）：撤掉两层修复后，CreateProcess 非 PE 件是否弹框挂住
  #    由 OS/桌面/AV 决定（5~6 轮仅 1~2 轮）⇒ 以「真的挂住」为判据的牙约 50% 假绿。
  #    本牙把「预检=false ⇒ 不调 Start」做成**可观测**：两臂共用同一份**探针副本**（护栏段换成
  #    「先写探针、再裸 Start」），唯一差别是**是否保留 PE 预检早退行**：
  #      ① good（保留预检）：判 SELF_REV_UNAVAILABLE，且探针**不出现**（非空断言：删预检即红）；
  #      ② bad（删预检，跑 2 次）：探针**每次出现**且非绿（抛错 rc≠0 或挂住被 60s 强杀）；
  #         探针在 Start 之前写 ⇒ 不受弹框时机/负载影响。
  #    夹具子进程 = 新起无控制台子进程 + driver 出生第一行 SetErrorMode(0)（自设，不靠继承）。
  #    注：探针副本按设计不含错误模式护栏（层 2 另有独立继承牙 6b）。
  Check 'selfreport-非PE件无控制台不挂起' {
    $d = Join-Path $tmp 'hang\debug'
    New-Item -ItemType Directory -Force -Path $d | Out-Null
    $fake = Join-Path $d 'game-svr.exe'
    [IO.File]::WriteAllText($fake, 'MIR2_BUILD_SELF_REV=1 not a PE image')
    $drv = Join-Path $tmp 'nocons-drv.ps1'
    $drvText = @'
param([string]$ToolPath, [string]$Fake, [string]$Probe)
Add-Type -Namespace Win32 -Name ErrorMode -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint uMode);'
[void][Win32.ErrorMode]::SetErrorMode(0)   # 出生即目标态（无 SEM_FAILCRITICALERRORS），与父进程无关
$env:MIR2_BP_UNSAFE_PROBE = $Probe
. $ToolPath
$dir = Split-Path -Parent $Fake
$r = Invoke-Mir2ProvenanceCheck { Test-Mir2ProvenanceFiles -Bins @(@{ name = 'game-svr'; exe = $Fake }) -RustBinDir $dir }
foreach ($ln in $r.lines) { Write-Output $ln }
if ($r.ok) { Write-Output 'DRIVER_GREEN'; exit 0 }
Write-Output 'DRIVER_RED'
exit 1
'@
    [IO.File]::WriteAllText($drv, $drvText)
    $rawFix = [IO.File]::ReadAllText((Join-Path $Here 'bin_provenance.ps1'))
    $dropLine = '  if ($env:OS -eq ''Windows_NT'' -and -not (Test-Mir2ProvenancePe $Path)) { return $null }'
    $wrapOld = "  `$prevErrMode = Set-Mir2ProvenanceHardErrorMode`n  try { `$proc = [System.Diagnostics.Process]::Start(`$psi) } catch { return `$null } finally {`n    Restore-Mir2ProvenanceErrorMode `$prevErrMode`n  }"
    $probeLine = '  [IO.File]::WriteAllText($env:MIR2_BP_UNSAFE_PROBE, ''attempted''); $proc = [System.Diagnostics.Process]::Start($psi)'
    $probed = $rawFix.Replace($wrapOld, $probeLine)
    $fixtureOk = ($rawFix.IndexOf($dropLine, [StringComparison]::Ordinal) -ge 0) -and
                 ($rawFix.IndexOf($wrapOld, [StringComparison]::Ordinal) -ge 0) -and
                 ($probed.IndexOf($probeLine, [StringComparison]::Ordinal) -ge 0)
    $goodPath = Join-Path $tmp 'bin_provenance-probe-good.ps1'
    $badPath = Join-Path $tmp 'bin_provenance-probe-no-precheck.ps1'
    [IO.File]::WriteAllText($goodPath, $probed)
    [IO.File]::WriteAllText($badPath, $probed.Replace($dropLine, ''))
    $probeGood = Join-Path $tmp 'unsafe-good.probe'
    if (Test-Path -LiteralPath $probeGood) { Remove-Item -LiteralPath $probeGood -Force }
    $good = Invoke-NoConsoleChild $drv @($goodPath, $fake, $probeGood) 15000
    $goodProbe = Test-Path -LiteralPath $probeGood
    $goodOk = (-not $good.TimedOut) -and ($good.Rc -eq 1) -and
              ($good.Text -match 'SELF_REV_UNAVAILABLE') -and (-not $goodProbe)
    $probeBad = Join-Path $tmp 'unsafe-bad.probe'
    $badOk = 0
    foreach ($i in 1..2) {
      if (Test-Path -LiteralPath $probeBad) { Remove-Item -LiteralPath $probeBad -Force }
      $bad = Invoke-NoConsoleChild $drv @($badPath, $fake, $probeBad) 15000
      $attempted = Test-Path -LiteralPath $probeBad
      $notGreen = $bad.TimedOut -or ($bad.Rc -ne 0)
      if ($attempted -and $notGreen) { $badOk++ }
    }
    $fixtureOk -and $goodOk -and ($badOk -eq 2)
  }

  # 6a) **红牙（卡 openmir2-tool-gate-selftest-timeout-arms）**：本自测两臂超时必须 ≤15000ms
  #     （确定性臂：探针在 Start 之前写、挂起由硬超时强杀）。退回 60s/120s ⇒ 本牙红。
  Check 'timeout-arms-≤15s' {
    $armSrc = [IO.File]::ReadAllText((Join-Path $Here 'bin_provenance_selftest.ps1'))
    $goodArmMs = -1
    $badArmMs = -1
    if ($armSrc -match '\$probeGood\)\s+(\d+)') { $goodArmMs = [int]$Matches[1] }
    if ($armSrc -match '\$probeBad\)\s+(\d+)') { $badArmMs = [int]$Matches[1] }
    ($goodArmMs -gt 0) -and ($goodArmMs -le 15000) -and ($badArmMs -gt 0) -and ($badArmMs -le 15000)
  }

  # 6b) 层 2（错误模式抑制）**可红**牙：先把本进程错误模式钉到 0（不依赖宿主出生态），断言
  #     `Set-Mir2ProvenanceHardErrorMode` 返回旧值 0 并真的设成 0x0001|0x8000；再新起子进程读
  #     继承值。变异 `return $null` ⇒ 旧值断言红、子进程继承 0 ⇒ 红。
  Check 'error-mode-按创建时继承' {
    Add-Type -Namespace Win32 -Name ErrorMode -MemberDefinition @'
[DllImport("kernel32.dll")]
public static extern uint SetErrorMode(uint uMode);
'@
    $origMode = [Win32.ErrorMode]::SetErrorMode(0)
    try {
      $modeProbe = Join-Path $tmp 'mode-probe.ps1'
      $modeProbeText = @'
Add-Type -Namespace Win32 -Name ErrorMode -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint uMode);'
[Console]::WriteLine([Win32.ErrorMode]::SetErrorMode(0))
'@
      [IO.File]::WriteAllText($modeProbe, $modeProbeText)
      $prevMode = Set-Mir2ProvenanceHardErrorMode
      $lineMode = (& (Get-Process -Id $PID).Path -NoProfile -ExecutionPolicy Bypass -File $modeProbe) -join ''
      $inherited = -1
      [void][int]::TryParse(([string]$lineMode).Trim(), [ref]$inherited)
      $prevIsZero = ($null -ne $prevMode) -and ([uint32]$prevMode -eq 0)
      $prevIsZero -and ((($inherited -band 0x0001) -ne 0) -and (($inherited -band 0x8000) -ne 0))
    } finally {
      [void][Win32.ErrorMode]::SetErrorMode([uint32]$origMode)
    }
  }

  # 6c) PE 分类器**语义牙**（`Test-Mir2ProvenancePe`）：文本 / 过短 / MZ+bad-e_lfanew 判假，真 PE
  #     判真。变异 `return $true` ⇒ 前三类变真 ⇒ 红。
  Check 'pe-分类器' {
    $c1 = Join-Path $tmp 'pe-text.exe'
    [IO.File]::WriteAllText($c1, 'MIR2_BUILD_SELF_REV=1 not a PE image')
    $c2 = Join-Path $tmp 'pe-short.exe'
    [IO.File]::WriteAllBytes($c2, [byte[]](1..40))
    $c3 = Join-Path $tmp 'pe-mzbad.exe'
    $mzBytes = New-Object byte[] 256
    $mzBytes[0] = 0x4D
    $mzBytes[1] = 0x5A
    $mzBytes[0x3C] = 0xFF
    $mzBytes[0x3D] = 0xFF
    $mzBytes[0x3E] = 0xFF
    $mzBytes[0x3F] = 0x7F
    [IO.File]::WriteAllBytes($c3, $mzBytes)
    (-not (Test-Mir2ProvenancePe $c1)) -and (-not (Test-Mir2ProvenancePe $c2)) -and
      (-not (Test-Mir2ProvenancePe $c3)) -and
      (Test-Mir2ProvenancePe (Get-Process -Id $PID).Path)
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
