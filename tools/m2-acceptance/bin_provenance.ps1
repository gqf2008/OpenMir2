# tools/m2-acceptance/bin_provenance.ps1
# 卡 openmir2-acceptance-stack-bin-provenance：acceptance 栈的「被测二进制身份」门。
#
# 目标：起栈前证明 `-RustBinDir` 里的 Rust 件就是「本次构建」——而不是随便一个目录里
# 同名的旧 exe。身份三件套（E:/OPC 记忆：被测二进制必须自报 sha+mtime）：
#   1. sha256    —— 文件实物哈希（本次特有；跨目录/跨机器不稳定，只用于本轮对拍）；
#   2. profile   —— 路径里的 `debug` / `release` 段（缺失 ⇒ PROFILE_UNKNOWN，fail-closed）；
#   3. 自报 rev  —— 二进制内嵌 `MIR2_BUILD_REV` 的 `--version` 一行（`rev=… dirty=… built_at=…`，
#                   卡 openmir2-rust-build-rev-embedding）。缺自报 ⇒ SELF_REV_UNAVAILABLE，不跳过。
#
# 期望来源（两张 acceptance 栈脚本的 `-ExpectBuiltFrom` / `-ExpectedSha`）：
#   * `-ExpectBuiltFrom <7..40 hex>`：每个 Rust 件的自报 rev 必须以该串为前缀（同 stamp-binaries
#     的 `-RequireHead` 方向），且 `dirty == 0`（钉了提交就不接受脏树构建）。
#   * `-ExpectedSha <spec>`：`name=sha256[,name=sha256…]`；裸 64-hex = 只钉 `game-svr`（被测主件）。
#     name 不分大小写、可省 `.exe`；未列出的件只做自报/路径/profile 核验。
#   * 都不给 ⇒ 仍然 fail-closed：自报 rev 必须可读、profile 必须可判、路径必须存在。
#   * `-AllowDirty`：显式放行非零 dirty（打 `ALLOW_DIRTY` 行）；不给 ⇒ 钉 rev 时 dirty≠0 判红。
#
# 输出（stdout，一行一件）：
#   BIN_PROVENANCE name=<n> path=<abs> sha256=<hex> size=<n> profile=<debug|release> rev=<40hex> dirty=<n> built_at=<ts>
#   RED <name> <CODE> [detail]        （FAIL 行；调用方据此 exit 1，参数错 exit 2）
#   BIN_PROVENANCE_OK <n>
#   PROCESS_PATH_OK name=<n> pid=<pid> path=<abs>
#   RED <name> PROCESS_PATH_MISMATCH planned=<p> live=<p> / PROCESS_PATH_UNAVAILABLE

$script:Mir2ProvenanceTimeoutMs = 10000

# 卡 openmir2-tool-gate-detached-pwsh-hang：detach 隐藏 pwsh（无控制台/默认错误模式）下，
# CreateProcess 执行**非 PE 文件**会弹系统硬错误框（「不支持的 16 位应用程序」）并**阻塞调用线程**
# ——Process.Start 既不返回也不抛（实测：工具门 300s/600s 超时；挂住时子 pwsh 的窗口标题即该框）。
# 对策两层，语义都是 fail-closed（判红/不可用，绝不静默放绿）：
#   1) Test-Mir2ProvenancePe：非 PE 件根本不送去执行 ⇒ 直接走 SELF_REV_UNAVAILABLE；
#   2) 执行前 SetErrorMode(SEM_FAILCRITICALERRORS|SEM_NOOPENFILEERRORBOX)：真 PE 件缺依赖等
#      装载器硬错误也只变成可捕获的 Win32Exception。错误模式**按 CreateProcess 创建时继承**
#      （此后父进程再改不影响已创建进程）。
function Test-Mir2ProvenancePe([string]$Path) {
  # 只读文件头：MZ + e_lfanew 处 `PE\0\0`。只回答「这是不是 Windows PE 映像」，
  # 不做更深校验（深校验是 OS 的事）；目的是别把文本/残缺件当 exe 送去 CreateProcess。
  $fs = $null
  try {
    $fs = [System.IO.File]::OpenRead($Path)
    if ($fs.Length -lt 64) { return $false }
    $br = New-Object System.IO.BinaryReader($fs)
    if ($br.ReadByte() -ne 0x4D -or $br.ReadByte() -ne 0x5A) { return $false }
    $fs.Position = 0x3C
    $off = $br.ReadInt32()
    if ($off -lt 64 -or ($off + 4) -gt $fs.Length) { return $false }
    $fs.Position = $off
    return ($br.ReadByte() -eq 0x50 -and $br.ReadByte() -eq 0x45 -and
            $br.ReadByte() -eq 0x00 -and $br.ReadByte() -eq 0x00)
  } catch { return $false } finally {
    if ($fs) { $fs.Dispose() }
  }
}

function Set-Mir2ProvenanceHardErrorMode {
  # 返回旧错误模式供 finally 恢复；非 Windows / 编译失败 ⇒ $null（调用方照常执行）。
  if ($env:OS -ne 'Windows_NT') { return $null }
  try {
    if (-not ('Win32.ErrorMode' -as [type])) {
      Add-Type -Namespace Win32 -Name ErrorMode -MemberDefinition @'
[DllImport("kernel32.dll")]
public static extern uint SetErrorMode(uint uMode);
'@
    }
    return [Win32.ErrorMode]::SetErrorMode(0x0001 -bor 0x8000)
  } catch { return $null }
}

function Restore-Mir2ProvenanceErrorMode($Prev) {
  if ($null -eq $Prev) { return }
  try { [void][Win32.ErrorMode]::SetErrorMode([uint32]$Prev) } catch {}
}

function Get-Mir2ProvenanceSha256([string]$Path) {
  $sha = [System.Security.Cryptography.SHA256]::Create()
  $fs = $null
  try {
    $fs = [System.IO.File]::OpenRead($Path)
    $hash = $sha.ComputeHash($fs)
  } finally {
    if ($fs) { $fs.Dispose() }
    $sha.Dispose()
  }
  return (([BitConverter]::ToString($hash)) -replace '-', '').ToLowerInvariant()
}

function Get-Mir2ProvenanceProfile([string]$Path) {
  $parent = Split-Path -Parent $Path
  if ([string]::IsNullOrEmpty($parent)) { return $null }
  $segs = $parent -split '[\\/]'
  for ($i = $segs.Count - 1; $i -ge 0; $i--) {
    if ($segs[$i] -match '^(?i:debug|release)$') { return $segs[$i].ToLowerInvariant() }
  }
  return $null
}

function Get-Mir2ProvenanceSelfReport([string]$Path) {
  # 非 PE 件绝不执行：detach 无控制台下 CreateProcess 非 PE 会弹硬错误框并挂住（卡 openmir2-tool-gate-detached-pwsh-hang）。
  if ($env:OS -eq 'Windows_NT' -and -not (Test-Mir2ProvenancePe $Path)) { return $null }
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $Path
  $psi.Arguments = '--version'
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $psi.CreateNoWindow = $true
  $proc = $null
  $prevErrMode = Set-Mir2ProvenanceHardErrorMode
  try { $proc = [System.Diagnostics.Process]::Start($psi) } catch { return $null } finally {
    Restore-Mir2ProvenanceErrorMode $prevErrMode
  }
  if ($null -eq $proc) { return $null }
  if (-not $proc.WaitForExit($script:Mir2ProvenanceTimeoutMs)) {
    try { $proc.Kill() } catch {}
    return $null
  }
  try {
    $out = $proc.StandardOutput.ReadToEnd()
    $code = $proc.ExitCode
  } catch { return $null }
  if ($code -ne 0) { return $null }
  $m = [regex]::Match($out, 'rev=(\S+)\s+dirty=(\S+)\s+built_at=(\S+)')
  if (-not $m.Success) { return $null }
  return [pscustomobject]@{
    rev      = $m.Groups[1].Value
    dirty    = $m.Groups[2].Value
    built_at = $m.Groups[3].Value
  }
}

function Resolve-Mir2ProvenanceExpectBuiltFrom([string]$Spec) {
  if ([string]::IsNullOrEmpty($Spec)) { return '' }
  $v = $Spec.Trim().ToLowerInvariant()
  if ($v -notmatch '^[0-9a-f]{7,40}$') {
    throw ("-ExpectBuiltFrom 必须是 7..40 位十六进制提交号（收到 '{0}'）" -f $Spec)
  }
  return $v
}

function Resolve-Mir2ProvenanceExpectedSha([string]$Spec, [string[]]$KnownNames) {
  $map = @{}
  if ([string]::IsNullOrWhiteSpace($Spec)) { return $map }
  $s = $Spec.Trim()
  if ($s -match '^[0-9a-fA-F]{64}$') {
    $map['game-svr'] = $s.ToLowerInvariant()
    return $map
  }
  $known = @{}
  foreach ($n in $KnownNames) { $known[$n.ToLowerInvariant() -replace '\.exe$', ''] = $true }
  foreach ($part in ($s -split ',')) {
    $t = $part.Trim()
    if ($t -eq '') { continue }
    if ($t -notmatch '^([^=]+)=([0-9a-fA-F]{64})$') {
      throw ("-ExpectedSha 条目必须形如 name=<64hex>（收到 '{0}'）" -f $t)
    }
    $name = $Matches[1].Trim().ToLowerInvariant() -replace '\.exe$', ''
    $sha = $Matches[2].ToLowerInvariant()
    if (-not $known.ContainsKey($name)) {
      throw ("-ExpectedSha 的 name '{0}' 不在本次核验清单（{1}）" -f $name, ($KnownNames -join ','))
    }
    if ($map.ContainsKey($name)) { throw ("-ExpectedSha 的 name '{0}' 重复" -f $name) }
    $map[$name] = $sha
  }
  if ($map.Count -eq 0) { throw '-ExpectedSha 给了空串' }
  return $map
}

function Join-Mir2ProvenanceBins([object[]]$Bins) {
  # 规范化输入：name 去 .exe/小写；返回 @( @{name;exe} … )，重复/sha 期望用同一份名字表。
  $out = @()
  foreach ($b in $Bins) {
    $name = ([string]$b.name).ToLowerInvariant() -replace '\.exe$', ''
    $out += [pscustomobject]@{ name = $name; exe = [string]$b.exe }
  }
  return $out
}

# 起栈前：文件级核验。返回 $true/$false；所有判据行写 stdout。
function Test-Mir2ProvenanceFiles {
  param(
    [Parameter(Mandatory = $true)][object[]]$Bins,
    [Parameter(Mandatory = $true)][string]$RustBinDir,
    [string]$ExpectBuiltFrom = '',
    [string]$ExpectedSha = '',
    [switch]$AllowDirty
  )
  $bins = Join-Mir2ProvenanceBins $Bins
  $names = @($bins | ForEach-Object { $_.name })
  try {
    $wantRev = Resolve-Mir2ProvenanceExpectBuiltFrom $ExpectBuiltFrom
    $wantSha = Resolve-Mir2ProvenanceExpectedSha $ExpectedSha $names
  } catch {
    Write-Output ("RED usage " + $_.Exception.Message)
    return $false
  }
  $ok = $true
  foreach ($b in $bins) {
    if (-not (Test-Path -LiteralPath $b.exe -PathType Leaf)) {
      Write-Output ("RED {0} EXE_MISSING {1}" -f $b.name, $b.exe)
      $ok = $false
      continue
    }
    $full = (Resolve-Path -LiteralPath $b.exe).Path
    $sha = Get-Mir2ProvenanceSha256 $full
    $size = (Get-Item -LiteralPath $full).Length
    $profile = Get-Mir2ProvenanceProfile $full
    $self = Get-Mir2ProvenanceSelfReport $full
    if ($null -eq $self) {
      Write-Output ("RED {0} SELF_REV_UNAVAILABLE {1}（--version 无 rev=… 一行；老件/夹具不跳过，fail-closed）" -f $b.name, $full)
      $ok = $false
      continue
    }
    if ($self.rev -notmatch '^[0-9a-f]{7,40}$') {
      Write-Output ("RED {0} SELF_REV_INVALID rev={1}" -f $b.name, $self.rev)
      $ok = $false
      continue
    }
    if ([string]::IsNullOrEmpty($profile)) {
      Write-Output ("RED {0} PROFILE_UNKNOWN {1}（路径无 debug/release 段）" -f $b.name, $full)
      $ok = $false
      continue
    }
    if ($wantRev -ne '' -and -not $self.rev.ToLowerInvariant().StartsWith($wantRev)) {
      Write-Output ("RED {0} SELF_REV_MISMATCH expect={1} self={2}" -f $b.name, $wantRev, $self.rev)
      $ok = $false
      continue
    }
    if ($wantSha.ContainsKey($b.name) -and $wantSha[$b.name] -ne $sha) {
      Write-Output ("RED {0} SHA_MISMATCH expect={1} actual={2}" -f $b.name, $wantSha[$b.name], $sha)
      $ok = $false
      continue
    }
    $dirty = -1
    [void][int]::TryParse([string]$self.dirty, [ref]$dirty)
    if ($wantRev -ne '' -and $dirty -ne 0) {
      if ($AllowDirty) {
        Write-Output ("ALLOW_DIRTY {0} dirty={1}（显式 -AllowDirty 放行）" -f $b.name, $self.dirty)
      } else {
        Write-Output ("RED {0} SELF_DIRTY dirty={1}（钉了 -ExpectBuiltFrom 就不接受脏树构建；确属开发件用 -AllowDirty 显式放行）" -f $b.name, $self.dirty)
        $ok = $false
        continue
      }
    }
    Write-Output ("BIN_PROVENANCE name={0} path={1} sha256={2} size={3} profile={4} rev={5} dirty={6} built_at={7}" -f `
      $b.name, $full, $sha, $size, $profile, $self.rev, $self.dirty, $self.built_at)
  }
  if ($ok) { Write-Output ("BIN_PROVENANCE_OK " + $bins.Count) } else { Write-Output 'RED 二进制身份核验未通过（未起栈）' }
  return $ok
}

# 起栈后：活进程路径 == 计划 exe（防路径劫持/起错件）。返回 $true/$false。
function Test-Mir2ProvenanceProcesses {
  param([Parameter(Mandatory = $true)][object[]]$Started)
  $ok = $true
  foreach ($s in $Started) {
    $planned = (Resolve-Path -LiteralPath $s.exe).Path
    $proc = Get-Process -Id ([int]$s.pid) -ErrorAction SilentlyContinue
    if ($null -eq $proc) {
      Write-Output ("RED {0} PROCESS_GONE pid={1} planned={2}" -f $s.name, $s.pid, $planned)
      $ok = $false
      continue
    }
    $live = $null
    try { $live = $proc.Path } catch { $live = $null }
    if ([string]::IsNullOrEmpty($live)) {
      Write-Output ("RED {0} PROCESS_PATH_UNAVAILABLE pid={1} planned={2}" -f $s.name, $s.pid, $planned)
      $ok = $false
      continue
    }
    if ($live -ne $planned) {
      Write-Output ("RED {0} PROCESS_PATH_MISMATCH pid={1} planned={2} live={3}" -f $s.name, $s.pid, $planned, $live)
      $ok = $false
      continue
    }
    Write-Output ("PROCESS_PATH_OK name={0} pid={1} path={2}" -f $s.name, $s.pid, $live)
  }
  return $ok
}

# 统一调用包装：把 `Test-Mir2Provenance*` 的「判据行 + 末尾 bool」拆开，避免 bool 混进 stdout。
# 用法：
#   $r = Invoke-Mir2ProvenanceCheck { Test-Mir2ProvenanceFiles -Bins ... }
#   foreach ($l in $r.lines) { Write-Output $l }
#   if (-not $r.ok) { ... }
function Invoke-Mir2ProvenanceCheck([scriptblock]$Body) {
  $all = @(& $Body)
  $result = [pscustomobject]@{ ok = $false; lines = @() }
  if ($all.Count -gt 0) {
    $result.ok = [bool]$all[$all.Count - 1]
    if ($all.Count -gt 1) { $result.lines = @($all[0..($all.Count - 2)]) }
  }
  return $result
}
