#requires -Version 5
<#
  RngHookGuard.psm1 — RF-6：C# RngSeedHook 产物校验/构建戳 helper（start-csharp 起栈前门 + build-rng-hook 预构建共用）。

  口径（W4 attempt-2 装置债；owner 要求窗口起栈零 dotnet/VBCSCompiler 自生编译）：
    * 期望值唯一来源 = 仓库 bin 旁的 `RngSeedHook.stamp.json`（format=rng-seed-hook-stamp/1）：
        dll_sha256 / source_sha256 / source_files / built_at / ...
    * 起栈路径只**校验**（`Test-RngHookArtifact`）：stamp 存在且字段合法、当前源文件 hash ==
      stamp.source_sha256（源变更未重建 ⇒ source_drift）、候选 dll 存在且实算 sha256 ==
      stamp.dll_sha256（缺/篡改/期望写错 ⇒ dll_missing / dll_sha_mismatch，点名两值）。
    * 任何不符 ⇒ 调用方 fail-closed（exit≠0，不起任何进程）；重建只能在窗口外用
      `tools/window/build-rng-hook.ps1`（dotnet build + 写 stamp + 构建日志）。
    * 所有函数纯只读（除 New-RngHookStamp 只返回对象），不写文件/不起进程。
#>

function Get-RngHookSha256Hex {
  param([Parameter(Mandatory)][string]$Path)
  $sha = [System.Security.Cryptography.SHA256]::Create()
  $stream = $null
  try {
    $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    $bytes = $sha.ComputeHash($stream)
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
    $sha.Dispose()
  }
  if ($null -eq $bytes -or $bytes.Length -ne 32) { throw ("ComputeHash 返回异常长度: " + $Path) }
  return (($bytes | ForEach-Object { $_.ToString('x2') }) -join '')
}

function Get-RngHookPaths {
  param([Parameter(Mandatory)][string]$RepoRoot)
  $hookDir = Join-Path $RepoRoot 'mir2-rs\tests\parity\m3\rng-hook'
  $binDir = Join-Path $hookDir 'bin\Release\net8.0'
  return [pscustomobject]@{
    hook_dir = $hookDir
    csproj = Join-Path $hookDir 'RngSeedHook.csproj'
    dll = Join-Path $binDir 'RngSeedHook.dll'
    stamp = Join-Path $binDir 'RngSeedHook.stamp.json'
    build_log = Join-Path $binDir 'RngSeedHook.build.log'
  }
}

function Get-RngHookSourceFiles {
  param([Parameter(Mandatory)][string]$RepoRoot)
  $p = Get-RngHookPaths -RepoRoot $RepoRoot
  $base = $p.hook_dir
  if (-not (Test-Path -LiteralPath $base -PathType Container)) { return @() }
  $out = New-Object System.Collections.Generic.List[string]
  $all = Get-ChildItem -LiteralPath $base -Recurse -File -ErrorAction SilentlyContinue
  foreach ($f in $all) {
    $rel = $f.FullName.Substring($base.Length).TrimStart('\', '/') -replace '\\', '/'
    $parts = $rel -split '/'
    if ($parts -contains 'bin' -or $parts -contains 'obj' -or $parts -contains 'selftest') { continue }
    if ($rel -like '*.stamp.json' -or $rel -like '*.build.log' -or $rel -like '*.tmp.*') { continue }
    $out.Add($rel)
  }
  $sorted = @($out | Sort-Object -CaseSensitive)
  return $sorted
}

function Get-RngHookSourceSha {
  param([Parameter(Mandatory)][string]$RepoRoot)
  $p = Get-RngHookPaths -RepoRoot $RepoRoot
  $files = @(Get-RngHookSourceFiles -RepoRoot $RepoRoot)
  $sb = New-Object System.Text.StringBuilder
  foreach ($rel in $files) {
    $full = Join-Path $p.hook_dir ($rel -replace '/', '\')
    $h = Get-RngHookSha256Hex -Path $full
    [void]$sb.Append($rel).Append("`n").Append($h).Append("`n")
  }
  $sha = [System.Security.Cryptography.SHA256]::Create()
  try {
    $bytes = $sha.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($sb.ToString()))
  } finally { $sha.Dispose() }
  $hex = (($bytes | ForEach-Object { $_.ToString('x2') }) -join '')
  return [pscustomobject]@{ sha256 = $hex; files = $files }
}

function New-RngHookStamp {
  param(
    [Parameter(Mandatory)][string]$RepoRoot,
    [Parameter(Mandatory)][string]$DllPath,
    [string]$BuildLog = '',
    [string]$DotnetVersion = ''
  )
  $src = Get-RngHookSourceSha -RepoRoot $RepoRoot
  $dllSha = Get-RngHookSha256Hex -Path $DllPath
  $logRel = ''
  $logSha = ''
  if (-not [string]::IsNullOrWhiteSpace($BuildLog) -and (Test-Path -LiteralPath $BuildLog -PathType Leaf)) {
    $logSha = Get-RngHookSha256Hex -Path $BuildLog
    $logRel = $BuildLog
  }
  return [pscustomobject]@{
    format = 'rng-seed-hook-stamp/1'
    dll = $DllPath
    dll_sha256 = $dllSha
    source_sha256 = $src.sha256
    source_files = @($src.files)
    built_at = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    dotnet = $DotnetVersion
    build_log = $logRel
    build_log_sha256 = $logSha
  }
}

function Test-RngHookArtifact {
  param(
    [Parameter(Mandatory)][string]$RepoRoot,
    [string]$HookDllPath = '',
    [string]$StampPath = ''
  )
  $p = Get-RngHookPaths -RepoRoot $RepoRoot
  $stamp = if ([string]::IsNullOrWhiteSpace($StampPath)) { $p.stamp } else { $StampPath }
  $candidate = if ([string]::IsNullOrWhiteSpace($HookDllPath)) { $p.dll } else { $HookDllPath }
  $res = [pscustomobject]@{
    ok = $false; reason = ''; detail = ''
    dll_path = $candidate; stamp_path = $stamp
    expected_dll_sha256 = ''; actual_dll_sha256 = ''
    expected_source_sha256 = ''; actual_source_sha256 = ''
  }
  if (-not (Test-Path -LiteralPath $stamp -PathType Leaf)) {
    $res.reason = 'stamp_missing'
    $res.detail = ("缺构建戳 stamp=" + $stamp + "（先在窗口外运行 tools/window/build-rng-hook.ps1 生成 dll+stamp）")
    return $res
  }
  try {
    $doc = Get-Content -LiteralPath $stamp -Raw -Encoding UTF8 | ConvertFrom-Json
  } catch {
    $res.reason = 'stamp_invalid'
    $res.detail = ("stamp 不是合法 JSON：" + $stamp)
    return $res
  }
  if ($null -eq $doc -or [string]$doc.format -ne 'rng-seed-hook-stamp/1') {
    $res.reason = 'stamp_invalid'
    $res.detail = ("stamp format 非法（需 rng-seed-hook-stamp/1）：" + $stamp)
    return $res
  }
  $expDll = ([string]$doc.dll_sha256).ToLowerInvariant()
  $expSrc = ([string]$doc.source_sha256).ToLowerInvariant()
  if ($expDll -notmatch '^[0-9a-f]{64}$' -or $expSrc -notmatch '^[0-9a-f]{64}$') {
    $res.reason = 'stamp_invalid'
    $res.detail = ("stamp 缺合法 dll_sha256/source_sha256：" + $stamp)
    return $res
  }
  $res.expected_dll_sha256 = $expDll
  $res.expected_source_sha256 = $expSrc
  $curSrc = Get-RngHookSourceSha -RepoRoot $RepoRoot
  $res.actual_source_sha256 = $curSrc.sha256
  if ($curSrc.sha256 -ne $expSrc) {
    $res.reason = 'source_drift'
    $res.detail = ("RngSeedHook 源已变更未重建：expected_source_sha256=" + $expSrc +
                   " actual_source_sha256=" + $curSrc.sha256 + " stamp=" + $stamp +
                   "（窗口外预构建 tools/window/build-rng-hook.ps1）")
    return $res
  }
  if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
    $res.reason = 'dll_missing'
    $res.detail = ("找不到 hook dll：" + $candidate + "（期望 sha256=" + $expDll + " stamp=" + $stamp +
                   "；窗口外预构建 tools/window/build-rng-hook.ps1）")
    return $res
  }
  $actDll = (Get-RngHookSha256Hex -Path $candidate).ToLowerInvariant()
  $res.actual_dll_sha256 = $actDll
  if ($actDll -ne $expDll) {
    $res.reason = 'dll_sha_mismatch'
    $res.detail = ("RngSeedHook dll sha256 不匹配：actual=" + $actDll + " expected=" + $expDll +
                   " dll=" + $candidate + " stamp=" + $stamp +
                   "（dll 缺失/篡改/源变更未重建；窗口外预构建 tools/window/build-rng-hook.ps1）")
    return $res
  }
  $res.ok = $true
  $res.reason = 'ok'
  $res.detail = ("dll_sha256=" + $actDll + " source_sha256=" + $curSrc.sha256 + " dll=" + $candidate)
  return $res
}

function Invoke-RngHookGuardSelfCheck {
  param([Parameter(Mandatory)][string]$TempRoot)
  $fail = New-Object System.Collections.Generic.List[string]
  function Add-Check([bool]$cond, [string]$name) {
    if ($cond) { Write-Output ("PASS " + $name) } else { Write-Output ("FAIL " + $name); $script:failCount++ }
  }
  $script:failCount = 0
  $repo = Join-Path $TempRoot 'repo'
  $hookDir = Join-Path $repo 'mir2-rs\tests\parity\m3\rng-hook'
  $binDir = Join-Path $hookDir 'bin\Release\net8.0'
  New-Item -ItemType Directory -Force -Path $binDir | Out-Null
  [System.IO.File]::WriteAllText((Join-Path $hookDir 'StartupHook.cs'), "// hook source\n")
  [System.IO.File]::WriteAllText((Join-Path $hookDir 'divert-sites.txt'), "site\n")
  [System.IO.File]::WriteAllText((Join-Path $hookDir 'RngSeedHook.csproj'), "<Project/>\n")
  New-Item -ItemType Directory -Force -Path (Join-Path $hookDir 'obj') | Out-Null
  [System.IO.File]::WriteAllText((Join-Path $hookDir 'obj\gen.cs'), "// excluded\n")
  $paths = Get-RngHookPaths -RepoRoot $repo
  [System.IO.File]::WriteAllBytes($paths.dll, [byte[]](0x44,0x4C,0x4C,0x31))
  [System.IO.File]::WriteAllText($paths.build_log, "build ok\n")
  $stampDoc = New-RngHookStamp -RepoRoot $repo -DllPath $paths.dll -BuildLog $paths.build_log -DotnetVersion '8.x selftest'
  $stampJson = $stampDoc | ConvertTo-Json -Depth 6
  [System.IO.File]::WriteAllText($paths.stamp, $stampJson, (New-Object System.Text.UTF8Encoding($false)))

  $src1 = Get-RngHookSourceSha -RepoRoot $repo
  Add-Check ($src1.files.Count -eq 3 -and ($src1.files -contains 'StartupHook.cs') -and ($src1.files -contains 'divert-sites.txt') -and ($src1.files -contains 'RngSeedHook.csproj')) 'source files: 含 3 源文件且排除 obj/'
  Add-Check ((@($stampDoc.PSObject.Properties.Name) -contains 'format') -and ($stampDoc.format -eq 'rng-seed-hook-stamp/1') -and ($stampDoc.dll_sha256 -match '^[0-9a-f]{64}$') -and ($stampDoc.source_sha256 -match '^[0-9a-f]{64}$') -and (@($stampDoc.source_files).Count -eq 3)) 'stamp schema: format/dll_sha256/source_sha256/source_files'
  $r = Test-RngHookArtifact -RepoRoot $repo
  Add-Check ($r.ok -and $r.reason -eq 'ok' -and $r.actual_dll_sha256 -eq $r.expected_dll_sha256 -and $r.actual_source_sha256 -eq $r.expected_source_sha256) '正例：dll+stamp 匹配 ⇒ ok'

  # 负牙 1：dll 改一字节 ⇒ dll_sha_mismatch 点名两值
  [System.IO.File]::WriteAllBytes($paths.dll, [byte[]](0x44,0x4C,0x4C,0x32))
  $r = Test-RngHookArtifact -RepoRoot $repo
  Add-Check ((-not $r.ok) -and $r.reason -eq 'dll_sha_mismatch' -and $r.actual_dll_sha256 -ne $r.expected_dll_sha256 -and $r.detail -match 'actual=' -and $r.detail -match 'expected=') '负牙：dll 改一字节 ⇒ dll_sha_mismatch（点名 actual/expected）'
  [System.IO.File]::WriteAllBytes($paths.dll, [byte[]](0x44,0x4C,0x4C,0x31))

  # 负牙 2：期望 sha 写错（篡改 stamp.dto_sha256）⇒ dll_sha_mismatch
  $badStamp = $stampDoc | ConvertTo-Json -Depth 6 | ConvertFrom-Json
  $badStamp.dll_sha256 = ('f' * 64)
  [System.IO.File]::WriteAllText($paths.stamp, ($badStamp | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))
  $r = Test-RngHookArtifact -RepoRoot $repo
  Add-Check ((-not $r.ok) -and $r.reason -eq 'dll_sha_mismatch' -and $r.expected_dll_sha256 -eq ('f' * 64)) '负牙：stamp 期望 sha 写错 ⇒ dll_sha_mismatch'
  [System.IO.File]::WriteAllText($paths.stamp, $stampJson, (New-Object System.Text.UTF8Encoding($false)))

  # 负牙 3：源变更未重建 ⇒ source_drift
  [System.IO.File]::WriteAllText((Join-Path $hookDir 'StartupHook.cs'), "// hook source changed\n")
  $r = Test-RngHookArtifact -RepoRoot $repo
  Add-Check ((-not $r.ok) -and $r.reason -eq 'source_drift' -and $r.actual_source_sha256 -ne $r.expected_source_sha256 -and $r.detail -match 'expected_source_sha256=' -and $r.detail -match 'actual_source_sha256=') '负牙：源变更未重建 ⇒ source_drift（点名两值）'
  [System.IO.File]::WriteAllText((Join-Path $hookDir 'StartupHook.cs'), "// hook source\n")

  # 负牙 4：缺 dll ⇒ dll_missing
  Remove-Item -LiteralPath $paths.dll -Force
  $r = Test-RngHookArtifact -RepoRoot $repo
  Add-Check ((-not $r.ok) -and $r.reason -eq 'dll_missing' -and $r.detail -match '期望 sha256=') '负牙：缺 dll ⇒ dll_missing（点出期望 sha）'

  # 负牙 5：缺 stamp / 坏 format ⇒ stamp_missing / stamp_invalid
  Remove-Item -LiteralPath $paths.stamp -Force
  $r = Test-RngHookArtifact -RepoRoot $repo
  Add-Check ((-not $r.ok) -and $r.reason -eq 'stamp_missing') '负牙：缺 stamp ⇒ stamp_missing'
  [System.IO.File]::WriteAllText($paths.stamp, '{"format":"wrong/1"}', (New-Object System.Text.UTF8Encoding($false)))
  $r = Test-RngHookArtifact -RepoRoot $repo
  Add-Check ((-not $r.ok) -and $r.reason -eq 'stamp_invalid') '负牙：stamp format 错 ⇒ stamp_invalid'

  return $script:failCount
}

Export-ModuleMember -Function Get-RngHookSha256Hex, Get-RngHookPaths, Get-RngHookSourceFiles, Get-RngHookSourceSha, New-RngHookStamp, Test-RngHookArtifact, Invoke-RngHookGuardSelfCheck
