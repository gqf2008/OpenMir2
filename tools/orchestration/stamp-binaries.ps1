# tools/orchestration/stamp-binaries.ps1
# 二进制构建戳生成 + 校验器（卡 openmir2-csharp-stack-binary-provenance，第 1 步）
#
# 规范（唯一权威）：
#   * docs/binary-provenance-stamp-20261115.md（戳格式、五项通电条件、六条牙）
#   * docs/loadgate-criteria-runbook-20261115.md「栈配置」「preflight 分开记 CODE_HEAD 与 REPO_HEAD」
#
# 为什么需要它：360s bot 窗口实际拉起的是 game-svr/game-gate/login-gate/sel-gate（外加 C# 侧
# DBSrv/LoginSrv），但这些二进制**没有戳**，只能靠 mtime+sha 人工登记；故障发生时无法回答
# 「这套二进制来自哪个提交」（实例：E:/MirServer/M2GameSvr/GameSrv.exe 的 PDB 指向已删除的
# worktree）。本脚本把这些二进制的来源写进 `<exe>.build.json`，并在校验模式下逐条判红。
#
# 格式：复用既有 `mir2-build-stamp/1`，**不另造**（rebuild-server.ps1:89 同格式的超集）。
#   公共字段：format/head/head_subject/built_at/dirty/exe/sha256/size
#   Rust 工具链字段：cargo/rustc
#   C# 工具链等价字段：dotnet（SDK 版本）/runtime（Microsoft.NETCore.App 版本）
#   本工具补充字段：head_source（head 的来源，见下）/mtime（与 built_at 同值，绑文件）/
#                   toolchain_kind（rust|dotnet）/toolchain_probe（ok|skipped）
#   校验器对补充字段**只做存在时的自洽检查**，不要求必须存在 —— 因此 rebuild-server.ps1
#   产出的旧戳（无 mtime/head_source/toolchain_kind）在字段层面仍可被识别。
#
# head_source 取值：
#   explicit / explicit_per_binary —— 调用方用 -Head / -Heads 显式给提交号；
#   inferred_repo_head —— 未给 head，取产戳时 -RepoRoot 的 HEAD（runbook 要求标 inferred）；
#   其它自由串（如 reflog_inferred）—— 调用方用 -HeadSource 显式声明推断方式。
#   注意：head/dirty 取的是**产戳时** -RepoRoot 的状态，不是构建时状态。真实来源必须由
#   构建车道在构建完成时立即产出；事后对构建目录产戳只能得到 inferred 级别的证据。
#
# built_at 的取值：二进制文件的 **mtime**（不是脚本运行时刻）。理由：mtime 是「这份文件
# 何时被写成现在这个样子」的可观测事实；校验器拿戳内 built_at 与文件实时 mtime 比对，
# 用来抓「产戳后被覆盖」（先构建后覆盖）以及手改戳。若用脚本运行时刻，对一个陈旧目录
# 产戳会立即 >5 分钟并判红，且无法区分「旧构建」与「产戳后被换」。
#
# 安全属性：
#   * sha256 由本脚本自己从文件算（.NET SHA256，不依赖 Get-FileHash）；
#   * head 写戳前必须 `git cat-file -e <head>^{commit}` 解析成功（fail-closed，不写假戳）；
#   * 已存在的戳默认**拒绝覆盖**（-Force 才覆盖），防止把更强的来源证据冲掉；
#   * 写戳走 临时文件 + Move + 回读核对，任一步失败 rc=2。
#
# 用法：
#   # 产戳（构建车道在构建完成时跑；BinDir 应是构建输出目录，不是源码目录）
#   powershell -NoProfile -File tools/orchestration/stamp-binaries.ps1 `
#     -BinDir E:/UserTemp/stack-rel-target-w83/release -Head <sha>
#   # 逐二进制指定 head（同目录里各 exe 构建于不同提交时）
#   ... -BinDir <dir> -Heads game-svr=<sha>,game-gate=<sha> -HeadSource reflog_inferred
#   # 校验（第 2 步起栈门禁的判据；现在可独立跑）
#   ... -Check -BinDir <dir> -Names game-svr,game-gate,login-gate,sel-gate -RequireAll
#   # 校验并断言来源提交（前缀 7..40 位；DBSrv 三件套示例，.dll 也支持）
#   ... -Check -BinDir <dir> -Names DBSrv.exe,DBSrv.dll,DBSrv.Storage.MySQL.dll -RequireAll -RequireHead <rev>
#   # 自家件覆盖（卡 openmir2-own-binary-without-stamp R3）：匹配 glob 但**未列入 -Names** 的
#   # 自家 .dll/.exe ⇒ RED UNLISTED_OWN_BINARY；**独立于 -RequireAll**（不加 RequireAll 也生效）
#   ... -Check -BinDir <dir> -Names <已登记件> -OwnGlobs 'DBSrv*.dll,OpenMir2.dll'
#   # 自测（离线合成夹具；工具门登记项）
#   ... -Selftest
#
# 退出码（与工具门三态一致）：
#   0 = 产戳成功 / 校验全绿
#   1 = 校验判红（戳缺字段、sha 不符、head 解析不到、built_at 与 mtime 差 >5 分钟…），
#       或 -Selftest 有 FAIL
#   2 = 判不了 / 用法错（BinDir 不存在、目录里没有二进制、RepoRoot 不是 git 仓、写戳失败、
#       自测基础设施不可用）——绝不静默通过
#
# 限制（已知风险点；规范文档 `docs/binary-provenance-stamp-20261115.md` §11 有完整版）：
#   * 短 head（7..40 位）的匹配方向有两条，别混：
#       - `-RequireHead`：`stampHead.StartsWith($expectNorm)` —— **期望 head 是戳 head 的前缀**；
#       - R5 内嵌 rev：**戳 head 是二进制内嵌 40-hex 的前缀**。
#     两者在 7 位前缀下理论都可碰撞，生产门（起栈/冻结/三处对齐）一律给完整 40 位。
#   * Rust 自报是**条件性**判据：仅当二进制含 `MIR2_BUILD_SELF_REV=1` 才跑 `--version` 并与戳 head
#     比对；**缺标记 ⇒ 静默跳过**（跳过不是绿）——漏嵌标记的产物不会因 rev 不符而红，只能靠 sha
#     与构建车道的纪律兜底。
#   * C# 内嵌 rev（R5）要求二进制真的带 `SourceRevisionId`；增量构建跳过项目时戳与内嵌会脱节
#     （M9 MongoDB 事故），`-Check` 会判 `EMBEDDED_REV_MISMATCH` / `EMBEDDED_REV_MISSING`。
#   * `-Check` 需要 git 才能解析 head，两种失败语义分开：
#       - `RepoRoot` **不是 git 仓库**（或 git 不在 PATH）⇒ rc=2（判不了，不是绿）；
#       - 是仓库但**对象库缺该提交** ⇒ 每件 `HEAD_NOT_FOUND`、rc=1（红，不是"判不了"）。
#
# 机器可读输出（stdout）：
#   产戳：STAMP_WRITE <stamp> sha256=<hex> size=<n> head=<sha> kind=<rust|dotnet> head_source=<..>
#         SKIP <name> (absent) / SKIP_STAMP_EXISTS <stamp> (use -Force to overwrite) / STAMPED <n>
#   校验：STAMP_OK <exe> / RED <exe> <CODE> [detail] / SKIP <name> (absent) / GREEN <n> stamps verified
#         RED <file> UNLISTED_OWN_BINARY（-OwnGlobs 命中的在册外自家件；独立于 -RequireAll）
#         RED <exe> EMBEDDED_REV_MISSING / EMBEDDED_REV_MISMATCH（dotnet 目标：二进制内嵌
#           SourceRevisionId 必须存在且以戳 head 为前缀——防「增量构建跳过、戳却写新 head」）
#   自测：stamp-binaries selftest: PASS|FAIL <case> [detail] / GREEN|RED (…)

param(
  [string]$BinDir = '',
  [string]$RepoRoot = '',
  [string[]]$Names = @(),
  [string]$Head = '',
  [string[]]$Heads = @(),
  [string]$HeadSource = '',
  [string]$RequireHead = '',
  [switch]$Check,
  [switch]$RequireAll,
  [string[]]$OwnGlobs = @(),
  [switch]$Force,
  [switch]$NoToolchainProbe,
  [switch]$Selftest
)

$ErrorActionPreference = 'Stop'

# 全局兜底：任何未捕获异常都必须 rc=2 + `RED:`，不得以 0 退出留下半成品戳。
trap {
  [Console]::Out.WriteLine("RED: uncaught exception: " + $_.Exception.Message)
  exit 2
}

$script:StampFormat = 'mir2-build-stamp/1'
$script:BaseFields = @('format', 'head', 'head_subject', 'built_at', 'dirty', 'exe', 'sha256', 'size')
$script:DefaultNames = @('game-svr', 'game-gate', 'login-gate', 'sel-gate',
                         'DBSrv', 'LoginSrv', 'GameSrv', 'BotSrv', 'mir2-server')
# 已知 C# 服务（name→dotnet）。名字按无扩展名、小写比较；game-gate(Rust) 与 GameGate(C#) 不冲突。
$script:DotnetNames = @('dbsrv', 'loginsrv', 'gamesrv', 'botsrv', 'chatsrv',
                        'logdatasrv', 'gamegate', 'logingate')
$script:ToleranceMinutes = 5
$utf8 = New-Object System.Text.UTF8Encoding($false)

function Emit([string]$text) { [Console]::Out.WriteLine($text) }

function Fail([string]$msg) {
  [Console]::Out.WriteLine("RED: " + $msg)
  exit 2
}

# SHA256 用 .NET 直接算：Windows PowerShell 5.1 在 PSModulePath 缺 Microsoft.PowerShell.Utility
# 时 `Get-FileHash` 不存在（2026-10-27 现场）。任何异常上抛，由调用点转 Fail。
# `-RequireHead` 只在 `-Check` 下有效：产戳模式给它必须**用法错**（rc=2），
# 不能静默忽略——否则调用方会以为「期望头已生效」。
#
# 命名注意（2026-11-17 实测，别改回去）：本机 HIPS 会把「以 `Expect` 开头的参数名」
# 与 `-ExecutionPolicy Bypass` 同现的命令行整条静默阻断——嵌套 `powershell` 退出码 `-1`、
# stdout/stderr 全空、脚本一行都没执行。`-ExpectHead`/`-Expect` 均被拦，`-RequireHead`
# 同一位置照常工作。**任何从 PowerShell 父进程拉起本工具的调用方都受影响。**
if ($RequireHead -ne '' -and -not $Check) {
  [Console]::Out.WriteLine('RED: -RequireHead is only valid with -Check (write/selftest mode would silently ignore it)')
  exit 2
}

# `-OwnGlobs`（卡 openmir2-own-binary-without-stamp R3）只在 `-Check` 下生效；写戳模式给它
# 必须是用法错（rc=2），不能静默忽略——否则调用方会以为「未入清单的自家件已被覆盖检查」。
if (@($OwnGlobs | Where-Object { $_ -and $_.Trim() }).Count -gt 0 -and -not $Check) {
  [Console]::Out.WriteLine('RED: -OwnGlobs is only valid with -Check (write mode would silently ignore it)')
  exit 2
}

function Get-Sha256Hex([string]$path) {
  $sha = [System.Security.Cryptography.SHA256]::Create()
  $stream = $null
  try {
    $stream = [System.IO.File]::Open(
      $path,
      [System.IO.FileMode]::Open,
      [System.IO.FileAccess]::Read,
      [System.IO.FileShare]::Read
    )
    $bytes = $sha.ComputeHash($stream)
  } finally {
    if ($null -ne $stream) { $stream.Dispose() }
    $sha.Dispose()
  }
  if ($null -eq $bytes -or $bytes.Length -ne 32) {
    throw ("ComputeHash returned " + $(if ($null -eq $bytes) { 'null' } else { $bytes.Length.ToString() }) + " bytes (expected 32)")
  }
  return (($bytes | ForEach-Object { $_.ToString('x2') }) -join '')
}

# 读二进制里的 40-hex（C# 程序集内嵌 `SourceRevisionId`；ASCII 与 UTF-16LE 各扫一遍）。
# 与 `tools/hygiene/assert_three_way_aligned.ps1` 的 Get-EmbeddedRevisions 同实现：
# PS 5.1 没有 `[Text.Encoding]::Latin1`（.NET 5+ 才有），用 ISO-8859-1(28591) 做字节→字符一一映射。
function Get-EmbeddedRevisions([string]$Path) {
  $bytes = [System.IO.File]::ReadAllBytes($Path)
  $set = New-Object 'System.Collections.Generic.HashSet[string]'
  $ascii = [System.Text.Encoding]::GetEncoding(28591).GetString($bytes)
  foreach ($m in ([regex]'[0-9a-f]{40}').Matches($ascii)) { [void]$set.Add($m.Value) }
  $utf16 = [System.Text.Encoding]::Unicode.GetString($bytes)
  foreach ($m in ([regex]'[0-9a-f]{40}').Matches($utf16)) { [void]$set.Add($m.Value) }
  return ,$set
}

# ---- git 辅助 -------------------------------------------------------------
# 注意：Windows PowerShell 5.1 在 $ErrorActionPreference='Stop' 下会把**原生命令的 stderr**
# 当成终止错误（git 在 rc≠0 时会写 `fatal: …`）⇒ 必须在调用点临时放宽，否则
# 「head 不存在」这种正常要判红的路径会变成脚本崩溃。PS 7 不受影响，但统一写法。
function Invoke-Git([string]$Repo, [string[]]$GitArgs) {
  $prev = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  try {
    $out = @(& git -C $Repo @GitArgs 2>&1)
    $rc = $LASTEXITCODE
  } finally {
    $ErrorActionPreference = $prev
  }
  return @{ Rc = [int]$rc; Out = $out }
}

# 自测专用：清掉调用方可能导出的 GIT_*（GIT_DIR 污染会把临时仓库的 init/commit 打到真实仓库，
# 见卡 openmir2 的 GIT_DIR 事故记录）。只在 -Selftest 的临时仓库操作里用。
function Invoke-GitSanitized([string]$Repo, [string[]]$GitArgs) {
  $keys = @('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_OBJECT_DIRECTORY',
            'GIT_COMMON_DIR', 'GIT_NAMESPACE', 'GIT_CEILING_DIRECTORIES',
            'GIT_ALTERNATE_OBJECT_DIRECTORIES', 'GIT_CONFIG', 'GIT_CONFIG_GLOBAL',
            'GIT_CONFIG_SYSTEM')
  $saved = @{}
  foreach ($k in $keys) {
    $v = [Environment]::GetEnvironmentVariable($k)
    if ($null -ne $v) {
      $saved[$k] = $v
      Remove-Item ("Env:" + $k) -ErrorAction SilentlyContinue
    }
  }
  $prev = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  try {
    $out = @(& git -C $Repo @GitArgs 2>&1)
    $rc = $LASTEXITCODE
  } finally {
    $ErrorActionPreference = $prev
    foreach ($k in $saved.Keys) { Set-Item ("Env:" + $k) $saved[$k] }
  }
  return @{ Rc = [int]$rc; Out = $out }
}

function Test-CommitExists([string]$Repo, [string]$Sha) {
  if ($Sha -notmatch '^[0-9a-f]{7,40}$') { return $false }
  $r = Invoke-Git $Repo @('cat-file', '-e', ($Sha + '^{commit}'))
  return ($r.Rc -eq 0)
}

function Get-GitCommitSubject([string]$Repo, [string]$Sha) {
  $r = Invoke-Git $Repo @('show', '-s', '--format=%s', $Sha)
  if ($r.Rc -ne 0) { return $null }
  return (($r.Out | ForEach-Object { "$_" }) -join "`n").Trim()
}

function Get-GitDirtyText([string]$Repo) {
  $r = Invoke-Git $Repo @('status', '--porcelain')
  if ($r.Rc -ne 0) { Fail ("git status --porcelain failed in " + $Repo) }
  $lines = @($r.Out | ForEach-Object { "$_" } | Where-Object { $_ -and $_.Trim() })
  return (($lines -join "`n"))
}

# ---- 名字 / 工具链 --------------------------------------------------------
function Find-Exe([string]$Dir, [string]$Name) {
  $lower = $Name.ToLowerInvariant()
  # 显式扩展名（DBSrv.dll / DBSrv.exe）：按文件名精确解析——业务代码常常在 DLL 里，
  # 只给 exe 产戳会把最关键的锚漏掉（卡 openmir2-dbsrv-build-stamp）。
  if ($lower.EndsWith('.dll') -or $lower.EndsWith('.exe')) {
    $exact = Join-Path $Dir $Name
    if (Test-Path -LiteralPath $exact -PathType Leaf) { return (Resolve-Path -LiteralPath $exact).Path }
    $want = [System.IO.Path]::GetFileName($Name).ToLowerInvariant()
    $hitExact = Get-ChildItem -LiteralPath $Dir -File -ErrorAction SilentlyContinue |
                Where-Object { $_.Name.ToLowerInvariant() -eq $want } |
                Select-Object -First 1
    if ($hitExact) { return $hitExact.FullName }
    return $null
  }
  # 老用法（无扩展名）：仍按 `<name>.exe` 解析，现有调用方一个都不改。
  $base = $Name
  if ($base.ToLowerInvariant().EndsWith('.exe')) { $base = $base.Substring(0, $base.Length - 4) }
  $direct = Join-Path $Dir ($base + '.exe')
  if (Test-Path -LiteralPath $direct -PathType Leaf) {
    return (Resolve-Path -LiteralPath $direct).Path
  }
  $target = ($base + '.exe').ToLowerInvariant()
  $hit = Get-ChildItem -LiteralPath $Dir -File -ErrorAction SilentlyContinue |
         Where-Object { $_.Name.ToLowerInvariant() -eq $target } |
         Select-Object -First 1
  if ($hit) { return $hit.FullName }
  return $null
}

function Get-ToolchainKind([string]$ExePath) {
  $dir = Split-Path -Parent $ExePath
  $base = [System.IO.Path]::GetFileNameWithoutExtension($ExePath)
  # `.dll` 目标按 .NET 程序集处理（Rust 侧的目标二进制都是 exe；DLL 不猜成 rust）。
  if ($ExePath.ToLowerInvariant().EndsWith('.dll')) { return 'dotnet' }
  if ($script:DotnetNames -contains $base.ToLowerInvariant()) { return 'dotnet' }
  if (Test-Path -LiteralPath (Join-Path $dir ($base + '.d')) -PathType Leaf) { return 'rust' }
  if (Test-Path -LiteralPath (Join-Path $dir ($base + '.deps.json')) -PathType Leaf) { return 'dotnet' }
  Emit ("WARN toolchain-unknown " + $ExePath + " => assume rust")
  return 'rust'
}

$script:ToolchainCache = @{}

# C# 的 runtime 字段 = **二进制自己的目标框架版本**（构建产物里的 <base>.runtimeconfig.json 的
# runtimeOptions.framework.version，如 8.0.0），不是「本机安装的第一个 runtime」。
# 实例（2026-11-15）：本机 --list-runtimes 第一条是 6.0.36，但 DBSrv 二进制目标为 8.0.0；
# 只取第一条会把工具链版本写成与二进制无关的值。文件缺失时回落到 --list-runtimes。
function Get-DotnetTargetRuntime([string]$ExePath) {
  $dir = Split-Path -Parent $ExePath
  $base = [System.IO.Path]::GetFileNameWithoutExtension($ExePath)
  $cfg = Join-Path $dir ($base + '.runtimeconfig.json')
  if (Test-Path -LiteralPath $cfg -PathType Leaf) {
    try {
      $j = [System.IO.File]::ReadAllText($cfg, $utf8) | ConvertFrom-Json
      if ($null -ne $j.runtimeOptions -and $null -ne $j.runtimeOptions.framework -and
          $null -ne $j.runtimeOptions.framework.version) {
        $v = [string]$j.runtimeOptions.framework.version
        if ($v -ne '') { return $v }
      }
    } catch { }
  }
  return ''
}

function Get-ToolchainVersionFields([string]$Kind, [string]$ExePath) {
  $fields = [ordered]@{}
  if ($Kind -eq 'rust') {
    if (-not $script:ToolchainCache.ContainsKey('rust')) {
      $cargo = ''
      $rustc = ''
      if (-not $NoToolchainProbe) {
        try { $cargo = ((@(& cargo --version 2>&1) | ForEach-Object { "$_" }) -join ' ').Trim() } catch { $cargo = '' }
        try { $rustc = ((@(& rustc --version 2>&1) | ForEach-Object { "$_" }) -join ' ').Trim() } catch { $rustc = '' }
      }
      $script:ToolchainCache['rust'] = @{ cargo = $cargo; rustc = $rustc }
    }
    $fields['cargo'] = $script:ToolchainCache['rust'].cargo
    $fields['rustc'] = $script:ToolchainCache['rust'].rustc
  } else {
    if (-not $script:ToolchainCache.ContainsKey('dotnet')) {
      $dotnet = ''
      $fallbackRuntime = ''
      if (-not $NoToolchainProbe) {
        try { $dotnet = ((@(& dotnet --version 2>&1) | ForEach-Object { "$_" }) -join ' ').Trim() } catch { $dotnet = '' }
        try {
          $runtimes = @(& dotnet --list-runtimes 2>&1)
          foreach ($line in $runtimes) {
            if ("$line" -match '^Microsoft\.NETCore\.App\s+([0-9][^\s]*)') { $fallbackRuntime = $Matches[1]; break }
          }
        } catch { $fallbackRuntime = '' }
      }
      $script:ToolchainCache['dotnet'] = @{ dotnet = $dotnet; fallbackRuntime = $fallbackRuntime }
    }
    $fields['dotnet'] = $script:ToolchainCache['dotnet'].dotnet
    $target = Get-DotnetTargetRuntime $ExePath
    if ($target -eq '') { $target = $script:ToolchainCache['dotnet'].fallbackRuntime }
    $fields['runtime'] = $target
  }
  if ($NoToolchainProbe) { $fields['toolchain_probe'] = 'skipped' } else { $fields['toolchain_probe'] = 'ok' }
  return $fields
}

# ---- 写戳 ----------------------------------------------------------------
# 返回 $true=已写 / $false=已有戳且未 -Force（跳过）。
function Write-StampFile {
  param(
    [string]$ExePath,
    [string]$Name,
    [string]$HeadSha,
    [string]$HeadSrc,
    [string]$DirtyText,
    [bool]$DoForce
  )
  $item = Get-Item -LiteralPath $ExePath -ErrorAction Stop
  $size = [long]$item.Length
  if ($size -le 0) { Fail ("binary size is 0 (not a build artifact): " + $ExePath) }
  try { $sha = Get-Sha256Hex $ExePath } catch { Fail ("SHA256 failed: " + $ExePath + " :: " + $_.Exception.Message) }
  if ($sha -notmatch '^[0-9a-f]{64}$') { Fail ("SHA256 is not 64 lowercase hex: " + $ExePath) }
  $builtAt = $item.LastWriteTime.ToString('o')
  $subject = Get-GitCommitSubject $RepoRoot $HeadSha
  if ($null -eq $subject -or $subject -eq '') {
    Fail ("cannot read head subject for " + $HeadSha + " (RepoRoot=" + $RepoRoot + ")")
  }
  $kind = Get-ToolchainKind $ExePath
  $versions = Get-ToolchainVersionFields $kind $ExePath

  $doc = [ordered]@{
    format         = $script:StampFormat
    head           = $HeadSha
    head_source    = $HeadSrc
    head_subject   = $subject
    built_at       = $builtAt
    mtime          = $builtAt
    dirty          = $DirtyText
    exe            = ([System.IO.Path]::GetFullPath($ExePath).Replace('\', '/'))
    sha256         = $sha
    size           = $size
    toolchain_kind = $kind
  }
  foreach ($k in $versions.Keys) { $doc[$k] = $versions[$k] }

  $stampPath = $ExePath + '.build.json'
  if ((Test-Path -LiteralPath $stampPath -PathType Leaf) -and (-not $DoForce)) {
    Emit ("SKIP_STAMP_EXISTS " + $stampPath + " (use -Force to overwrite)")
    return $false
  }
  $tmp = $stampPath + '.tmp-' + $PID
  try {
    $json = $doc | ConvertTo-Json -Depth 5
    if ([string]::IsNullOrWhiteSpace($json)) { throw 'ConvertTo-Json produced empty output' }
    [System.IO.File]::WriteAllText($tmp, $json + "`n", $utf8)
    Move-Item -LiteralPath $tmp -Destination $stampPath -Force
    # 写后回读：任一处不一致都不得 exit 0（旧失效模式：戳留旧值却被当成功）。
    $check = [System.IO.File]::ReadAllText($stampPath, $utf8) | ConvertFrom-Json
    if ([string]$check.format -ne $script:StampFormat) { throw 'format readback mismatch' }
    if ([string]$check.head -ne $HeadSha) { throw 'head readback mismatch' }
    if ([string]$check.sha256 -ne $sha) { throw 'sha256 readback mismatch' }
    if ([long]$check.size -ne $size) { throw 'size readback mismatch' }
  } catch {
    if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue }
    Fail ("write stamp failed: " + $stampPath + " :: " + $_.Exception.Message)
  }
  Emit ("STAMP_WRITE " + $stampPath + " sha256=" + $sha + " size=" + $size +
        " head=" + $HeadSha + " kind=" + $kind + " head_source=" + $HeadSrc)
  return $true
}

# ---- 校验 ----------------------------------------------------------------
function Test-HasField($Obj, [string]$Name) {
  if ($null -eq $Obj) { return $false }
  return (@($Obj.PSObject.Properties.Name) -contains $Name)
}

function Get-FieldText($Obj, [string]$Name) {
  if (-not (Test-HasField $Obj $Name)) { return $null }
  $v = $Obj.$Name
  if ($null -eq $v) { return '' }
  return ([string]$v)
}

# 读戳为对象（校验模式的头部比对用；读不到 ⇒ $null，由调用点判红）。
function Read-StampJsonAt([string]$Path) {
  if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
  try { return ([System.IO.File]::ReadAllText($Path, $utf8) | ConvertFrom-Json) } catch { return $null }
}

function Parse-IsoInstant([string]$Text) {
  return [DateTimeOffset]::Parse($Text, [System.Globalization.CultureInfo]::InvariantCulture)
}

# 返回错误的 List[string]（空 List = 该戳健康）。
# 卡 openmir2-rust-build-rev-embedding 第 4 条：Rust 件必须**自报** `rev` 且等于侧车 head。
# 能力检测：二进制里含 `MIR2_BUILD_SELF_REV=1`（新件都带）才跑 `--version`；
# 老件/合成夹具没有此串 ⇒ 跳过自报核验（不是"绿"，见文件头「限制」小节）。
$script:SelfRevMarker = 'MIR2_BUILD_SELF_REV=1'
$script:SelfReportTimeoutMs = 10000

function Test-BinaryContainsMarker([string]$Path, [string]$Marker) {
  try {
    $bytes = [System.IO.File]::ReadAllBytes($Path)
    $text = [System.Text.Encoding]::GetEncoding(28591).GetString($bytes)
    return $text.IndexOf($Marker, [StringComparison]::Ordinal) -ge 0
  } catch { return $false }
}

# 卡 openmir2-tool-gate-detached-pwsh-hang：detach 隐藏 pwsh（无控制台/默认错误模式）下，
# CreateProcess 执行**非 PE 文件**会弹系统硬错误框（「不支持的 16 位应用程序」）并**阻塞调用线程**
# ——Process.Start 既不返回也不抛（工具门 stamp_binaries 300s 超时的根因）。对策两层，均 fail-closed：
#   1) Test-StampPe：非 PE 件不送去执行 ⇒ 自报不可用（SELF_REPORT_UNAVAILABLE，判红）；
#   2) 执行前 SetErrorMode(SEM_FAILCRITICALERRORS|SEM_NOOPENFILEERRORBOX)：真 PE 件缺依赖等
#      装载器硬错误也只变成可捕获的 Win32Exception。错误模式**按 CreateProcess 创建时继承**
#      （此后父进程再改不影响已创建进程）。
function Test-StampPe([string]$Path) {
  # 只读文件头：MZ + e_lfanew 处 `PE\0\0`。只回答「这是不是 Windows PE 映像」；
  # 目的是别把文本/残缺件当 exe 送去 CreateProcess（深校验是 OS 的事）。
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

function Set-StampHardErrorMode {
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

function Restore-StampErrorMode($Prev) {
  if ($null -eq $Prev) { return }
  try { [void][Win32.ErrorMode]::SetErrorMode([uint32]$Prev) } catch {}
}

function Get-RustSelfReport([string]$ExePath) {
  # 非 PE 件绝不执行：detach 无控制台下 CreateProcess 非 PE 会弹硬错误框并挂住（卡 openmir2-tool-gate-detached-pwsh-hang）。
  if ($env:OS -eq 'Windows_NT' -and -not (Test-StampPe $ExePath)) { return $null }
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $ExePath
  $psi.Arguments = '--version'
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.RedirectStandardError = $true
  $psi.CreateNoWindow = $true
  $proc = $null
  $prevErrMode = Set-StampHardErrorMode
  try { $proc = [System.Diagnostics.Process]::Start($psi) } catch { return $null } finally {
    Restore-StampErrorMode $prevErrMode
  }
  if ($null -eq $proc) { return $null }
  if (-not $proc.WaitForExit($script:SelfReportTimeoutMs)) {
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

function Test-OneStamp([string]$ExePath, [string]$StampPath, [string]$Repo) {
  $errors = New-Object System.Collections.Generic.List[string]
  if (-not (Test-Path -LiteralPath $StampPath -PathType Leaf)) {
    $errors.Add('MISSING_STAMP')
    return ,$errors
  }
  $raw = ''
  try { $raw = [System.IO.File]::ReadAllText($StampPath, $utf8) } catch { $raw = '' }
  $obj = $null
  try { $obj = $raw | ConvertFrom-Json } catch { $obj = $null }
  if ($null -eq $obj) {
    $errors.Add('BAD_JSON')
    return ,$errors
  }

  foreach ($field in $script:BaseFields) {
    if (-not (Test-HasField $obj $field)) { $errors.Add('MISSING_FIELD ' + $field) }
  }

  $format = Get-FieldText $obj 'format'
  if ($null -ne $format -and $format -ne $script:StampFormat) { $errors.Add('BAD_FORMAT') }

  $head = Get-FieldText $obj 'head'
  if ($null -ne $head) {
    if ($head -notmatch '^[0-9a-f]{7,40}$') {
      $errors.Add('BAD_HEAD_FORMAT')
    } elseif (-not (Test-CommitExists $Repo $head)) {
      $errors.Add('HEAD_NOT_FOUND')
    }
  }

  $subject = Get-FieldText $obj 'head_subject'
  if ($null -ne $subject -and $subject -eq '') { $errors.Add('EMPTY_HEAD_SUBJECT') }

  if (Test-HasField $obj 'head_source') {
    $src = Get-FieldText $obj 'head_source'
    if ($src -eq '') { $errors.Add('EMPTY_HEAD_SOURCE') }
  }

  $exeField = Get-FieldText $obj 'exe'
  if ($null -ne $exeField) {
    $wantName = [System.IO.Path]::GetFileName($ExePath).ToLowerInvariant()
    $gotName = ''
    try { $gotName = [System.IO.Path]::GetFileName($exeField.Replace('/', '\')).ToLowerInvariant() } catch { $gotName = '' }
    if ($gotName -ne $wantName) { $errors.Add('EXE_MISMATCH') }
  }

  $shaField = Get-FieldText $obj 'sha256'
  if ($null -ne $shaField) {
    if ($shaField -notmatch '^[0-9a-f]{64}$') {
      $errors.Add('BAD_SHA256_FORMAT')
    } else {
      $actualSha = ''
      try { $actualSha = Get-Sha256Hex $ExePath } catch { $errors.Add('SHA256_UNREADABLE') }
      if ($actualSha -ne '' -and $actualSha -ne $shaField) { $errors.Add('SHA256_MISMATCH') }
    }
  }

  $item = Get-Item -LiteralPath $ExePath -ErrorAction Stop
  if (Test-HasField $obj 'size') {
    $stampSize = -1
    try { $stampSize = [long]$obj.size } catch { $errors.Add('BAD_SIZE') }
    if ($stampSize -ge 0 -and $stampSize -ne [long]$item.Length) { $errors.Add('SIZE_MISMATCH') }
  }

  $fileInstant = [DateTimeOffset]$item.LastWriteTime
  $builtText = Get-FieldText $obj 'built_at'
  if ($null -ne $builtText -and $builtText -ne '') {
    $built = $null
    try { $built = Parse-IsoInstant $builtText } catch { $errors.Add('BAD_BUILT_AT') }
    if ($null -ne $built) {
      $delta = [Math]::Abs(($built.ToUniversalTime() - $fileInstant.ToUniversalTime()).TotalMinutes)
      if ($delta -gt $script:ToleranceMinutes) { $errors.Add('BUILT_AT_SKEW') }
    }
  }

  # mtime 是本工具的补充字段：存在就必须与文件 mtime 自洽（同一 5 分钟容差）。
  if (Test-HasField $obj 'mtime') {
    $mtimeText = Get-FieldText $obj 'mtime'
    if ($mtimeText -ne '') {
      $mto = $null
      try { $mto = Parse-IsoInstant $mtimeText } catch { $errors.Add('BAD_MTIME') }
      if ($null -ne $mto) {
        $delta2 = [Math]::Abs(($mto.ToUniversalTime() - $fileInstant.ToUniversalTime()).TotalMinutes)
        if ($delta2 -gt $script:ToleranceMinutes) { $errors.Add('MTIME_SKEW') }
      }
    }
  }

  $kind = ''
  if (Test-HasField $obj 'toolchain_kind') {
    $kind = (Get-FieldText $obj 'toolchain_kind').ToLowerInvariant()
    if ($kind -ne 'rust' -and $kind -ne 'dotnet') { $errors.Add('BAD_TOOLCHAIN_KIND') }
  }
  if ($kind -eq 'rust') {
    foreach ($f in @('cargo', 'rustc')) {
      if (-not (Test-HasField $obj $f)) { $errors.Add('MISSING_FIELD ' + $f) }
    }
    # 自报 rev 核验（卡 openmir2-rust-build-rev-embedding 第 4 条）：
    # 侧车被换成"同文件、错 head"时，sha/大小仍自洽，只有二进制自报能证伪。
    if (Test-BinaryContainsMarker $ExePath $script:SelfRevMarker) {
      $self = Get-RustSelfReport $ExePath
      if ($null -eq $self) {
        $errors.Add('SELF_REPORT_UNAVAILABLE')
      } else {
        if ($null -ne $head -and $head -ne '' -and $self.rev -ne $head) {
          $errors.Add('SELF_REV_MISMATCH stamp=' + $head + ' self=' + $self.rev)
        }
        if ($self.rev -notmatch '^[0-9a-f]{40}$') { $errors.Add('SELF_REV_NOT_40HEX self=' + $self.rev) }
        if ($self.dirty -match '^[0-9]+$') {
          if ([int]$self.dirty -gt 0) { $errors.Add('SELF_DIRTY self=' + $self.dirty) }
        } else {
          $errors.Add('SELF_DIRTY_UNKNOWN self=' + $self.dirty)
        }
      }
    }
  } elseif ($kind -eq 'dotnet') {
    foreach ($f in @('dotnet', 'runtime')) {
      if (-not (Test-HasField $obj $f)) { $errors.Add('MISSING_FIELD ' + $f) }
    }
  } elseif ($kind -eq '') {
    # 旧戳没有 toolchain_kind：按字段存在性推断，必须能认出至少一种工具链。
    $hasRust = (Test-HasField $obj 'cargo') -or (Test-HasField $obj 'rustc')
    $hasDotnet = (Test-HasField $obj 'dotnet') -or (Test-HasField $obj 'runtime')
    if ($hasRust) {
      foreach ($f in @('cargo', 'rustc')) {
        if (-not (Test-HasField $obj $f)) { $errors.Add('MISSING_FIELD ' + $f) }
      }
    } elseif ($hasDotnet) {
      foreach ($f in @('dotnet', 'runtime')) {
        if (-not (Test-HasField $obj $f)) { $errors.Add('MISSING_FIELD ' + $f) }
      }
    } else {
      $errors.Add('MISSING_TOOLCHAIN_FIELDS')
    }
  }

  # C# 内嵌 `SourceRevisionId` 与侧车 head 的一致性（卡 openmir2-own-binary-without-stamp）。
  # 事故：M9 的增量构建跳过了 `DBSvr.Storage.MongoDB`（源码未变），二进制仍是 M8
  # （内嵌 a5643481…），戳却按 M9（572a0b8a…）产；只比戳头/文件 sha 抓不到。
  # Rust 侧的等价判据是二进制**自报**（上面的 SELF_REV_MISMATCH 支），不在这里重复。
  $isDotnet = ($kind -eq 'dotnet') -or
              (($kind -eq '') -and (Test-HasField $obj 'dotnet')) -or
              ($ExePath.ToLowerInvariant().EndsWith('.dll')) -or
              ($script:DotnetNames -contains ([System.IO.Path]::GetFileNameWithoutExtension($ExePath).ToLowerInvariant()))
  if ($isDotnet -and $null -ne $head -and $head -ne '') {
    $revs = Get-EmbeddedRevisions $ExePath
    if ($revs.Count -eq 0) {
      $errors.Add('EMBEDDED_REV_MISSING')
    } else {
      $matched = $false
      foreach ($r in $revs) { if ($r.StartsWith($head)) { $matched = $true; break } }
      if (-not $matched) {
        $errors.Add('EMBEDDED_REV_MISMATCH stamp=' + $head + ' embedded=' + (($revs | Sort-Object) -join ','))
      }
    }
  }

  return ,$errors
}

# ---- 路径 / 参数解析 ------------------------------------------------------
$ScriptPath = $PSCommandPath
if ([string]::IsNullOrWhiteSpace($ScriptPath)) { $ScriptPath = $MyInvocation.MyCommand.Path }
$Here = Split-Path -Parent $ScriptPath
if ([string]::IsNullOrWhiteSpace($RepoRoot)) {
  $RepoRoot = (Resolve-Path (Join-Path $Here '..\..')).Path
}
try { $RepoRoot = (Resolve-Path -LiteralPath $RepoRoot).Path } catch {
  Fail ("RepoRoot not found: " + $RepoRoot)
}

# 名字集合（保持顺序、大小写不敏感去重）。
# 注意：`powershell -File script.ps1 -Names a b c` 的 `-File` 绑定**不会**让数组参数吃掉
# 后续 token（b/c 会落到下一个参数）⇒ 一律接受逗号分隔形式：`-Names a,b,c`。
$wantedList = New-Object System.Collections.Generic.List[string]
if ($Names -and @($Names).Count -gt 0) {
  foreach ($chunk in @($Names)) {
    foreach ($n in ([string]$chunk).Split(',')) {
      if ($n -and $n.Trim()) { $wantedList.Add($n.Trim()) }
    }
  }
} else {
  foreach ($n in $script:DefaultNames) { $wantedList.Add($n) }
}
$seenNames = @{}
$wanted = New-Object System.Collections.Generic.List[string]
foreach ($n in $wantedList) {
  $key = $n.ToLowerInvariant()
  if (-not $seenNames.ContainsKey($key)) {
    $seenNames[$key] = $true
    $wanted.Add($n)
  }
}
if ($wanted.Count -eq 0) { Fail "no binary names to process (-Names is empty)" }

# git 必须在 PATH 上：产戳要解析 head、校验要 cat-file。缺 git ⇒ 判不了（rc=2），
# 绝不把「无法验证来源」当成健康。
if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
  Fail "git not found on PATH (required to resolve/verify head)"
}

# ---- 自测（离线合成夹具；不依赖真实仓库状态）-----------------------------
if ($Selftest) {
  $script:SelfFails = New-Object System.Collections.Generic.List[string]
  $script:SelfCases = 0
  $script:SelfInfra = ''

  function SAssert([bool]$cond, [string]$name, [string]$detail) {
    if ($cond) {
      Emit ("stamp-binaries selftest: PASS " + $name)
    } else {
      Emit ("stamp-binaries selftest: FAIL " + $name + " :: " + $detail)
      $script:SelfFails.Add($name)
    }
  }

  $psExe = ''
  try { $psExe = (Get-Process -Id $PID).Path } catch { $psExe = '' }
  if ([string]::IsNullOrWhiteSpace($psExe)) { $psExe = 'powershell' }

  function Invoke-Child([string[]]$ChildArgs) {
    $out = @(& $psExe -NoProfile -ExecutionPolicy Bypass -File $ScriptPath @ChildArgs 2>&1)
    $rc = $LASTEXITCODE
    return @{ Rc = [int]$rc; Text = (($out | ForEach-Object { "$_" }) -join "`n") }
  }

  # **卡 openmir2-tool-gate-detached-pwsh-hang · 确定性夹具（e6 review 1f24f79b P1）**：
  # 硬错误框是模态/状态相关的（默认错误模式 + 是否有控制台 + 前人 case 是否动过模式）——
  # 直接在自测进程里把模式清 0 再调函数，撤掉修复时只有约 50% 概率真的挂住 ⇒ 牙会假绿。
  # 改用「新起的**无控制台**子进程、driver 出生第一行 SetErrorMode(0)」当夹具：子进程的
  # 错误模式只按 CreateProcess **创建时**继承（P3），driver 自己设成目标态 ⇒ 与父进程/历史
  # case 的模式无关，「坏构建」每次确定性挂住（由本函数硬超时强杀 ⇒ TimedOut=$true）。
  function Invoke-NoConsoleChild([string]$DriverPath, [string[]]$DriverArgs, [int]$TimeoutMs) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $psExe
    $quoted = @($DriverPath) + $DriverArgs | ForEach-Object { '"' + ([string]$_) + '"' }
    $psi.Arguments = (@('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File') + $quoted) -join ' '
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true          # 无控制台（detach 隐藏 pwsh 的等效条件）
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $timedOut = $false
    $rc = -1
    $p = $null
    $out = ''
    # 父进程侧同样抑制（只防父进程创建 driver 本身被框；夹具的确定性来自 driver 自己设 0）。
    $prev = Set-StampHardErrorMode
    try { $p = [System.Diagnostics.Process]::Start($psi) } catch { $p = $null } finally {
      Restore-StampErrorMode $prev
    }
    if ($null -ne $p) {
      if (-not $p.WaitForExit($TimeoutMs)) {
        $timedOut = $true
        try { $p.Kill() } catch {}
        try { [void]$p.WaitForExit(5000) } catch {}
      }
      try { $out = ($p.StandardOutput.ReadToEnd() + $p.StandardError.ReadToEnd()) } catch { $out = '' }
      if (-not $timedOut) { try { $rc = $p.ExitCode } catch { $rc = -1 } }
    }
    $sw.Stop()
    return @{ TimedOut = $timedOut; Rc = [int]$rc; Elapsed = $sw.Elapsed.TotalSeconds; Text = $out }
  }

  function New-Fixture([string]$Root, [string]$Sub, [string[]]$ExeNames) {
    $dir = Join-Path $Root $Sub
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $i = 1
    foreach ($n in $ExeNames) {
      $p = if ($n.ToLowerInvariant().EndsWith('.dll')) { Join-Path $dir $n } else { Join-Path $dir ($n + '.exe') }
      $bytes = New-Object byte[] (1024 * (2 + $i))
      for ($b = 0; $b -lt $bytes.Length; $b++) {
        $bytes[$b] = [byte](($b * 31 + $i * 7) % 251)
      }
      [System.IO.File]::WriteAllBytes($p, $bytes)
      if ($n -eq 'DBSrv') {
        # 合成 runtimeconfig：让 C# 等价字段 runtime 的取值**不依赖本机装了什么运行时**。
        $cfg = '{"runtimeOptions":{"tfm":"net8.0","framework":{"name":"Microsoft.NETCore.App","version":"8.0.0"}}}'
        [System.IO.File]::WriteAllText((Join-Path $dir ($n + '.runtimeconfig.json')), $cfg, $utf8)
      }
      $i++
    }
    return $dir
  }

  function Read-StampJson([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    try { return ([System.IO.File]::ReadAllText($Path, $utf8) | ConvertFrom-Json) } catch { return $null }
  }

  function Write-StampJson($Obj, [string]$Path) {
    [System.IO.File]::WriteAllText($Path, (($Obj | ConvertTo-Json -Depth 5) + "`n"), $utf8)
  }

  function Add-FixtureEmbeddedRev([string]$Dir, [string]$Name, [string]$Rev) {
    $p = if ($Name.ToLowerInvariant().EndsWith('.dll')) { Join-Path $Dir $Name } else { Join-Path $Dir ($Name + '.exe') }
    if (-not (Test-Path -LiteralPath $p)) { return }
    $u = [System.Text.Encoding]::Unicode.GetBytes($Rev)
    $a = [System.Text.Encoding]::ASCII.GetBytes($Rev)
    $fs = [System.IO.File]::Open($p, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, [System.IO.FileShare]::Read)
    try { $fs.Write($u, 0, $u.Length); $fs.Write($a, 0, $a.Length) } finally { $fs.Dispose() }
  }

  function Write-FixtureStamps([string]$Dir, [string]$Repo, [string]$Sha, [string[]]$ExeNames) {
    # dotnet 目标的夹具要带内嵌 rev（否则 -Check 的 EMBEDDED_REV_MISSING 支会（正确）判红）。
    foreach ($n in $ExeNames) {
      $ln = $n.ToLowerInvariant()
      $base = [System.IO.Path]::GetFileNameWithoutExtension($ln)
      if ($ln.EndsWith('.dll') -or $script:DotnetNames -contains $base) {
        Add-FixtureEmbeddedRev $Dir $n $Sha
      }
    }
    $childArgs = @('-BinDir', $Dir, '-RepoRoot', $Repo, '-Head', $Sha, '-NoToolchainProbe',
                   '-Names', ($ExeNames -join ','))
    return (Invoke-Child $childArgs)
  }

  function Invoke-SelfCases([string]$Tmp, [string]$Repo, [string]$HeadSha, [string[]]$ExeNames) {
    # Case 1：正例（产戳 + 校验全绿；C# 等价字段存在；sha 与独立计算一致）
    $script:SelfCases++
    $bin = New-Fixture $Tmp 'pos' $ExeNames
    $w = Write-FixtureStamps $bin $Repo $HeadSha $ExeNames
    SAssert ($w.Rc -eq 0) 'positive: write stamps rc=0' ("rc=" + $w.Rc + " out=" + $w.Text)
    $stampCount = @(Get-ChildItem -LiteralPath $bin -Filter '*.build.json' -File -ErrorAction SilentlyContinue).Count
    SAssert ($stampCount -eq $ExeNames.Count) 'positive: one stamp per binary' ("stamps=" + $stampCount + " expected=" + $ExeNames.Count)

    $rustStamp = Read-StampJson (Join-Path $bin 'game-svr.exe.build.json')
    $indepSha = ''
    $rustExe = Join-Path $bin 'game-svr.exe'
    if (Test-Path -LiteralPath $rustExe) { $indepSha = Get-Sha256Hex $rustExe }
    SAssert (($null -ne $rustStamp) -and ((Get-FieldText $rustStamp 'sha256') -eq $indepSha)) `
      'positive: stamp sha256 equals independent file hash' `
      ("stamp=" + (Get-FieldText $rustStamp 'sha256') + " indep=" + $indepSha)
    SAssert (($null -ne $rustStamp) -and (Test-HasField $rustStamp 'cargo') -and (Test-HasField $rustStamp 'rustc') -and (Test-HasField $rustStamp 'format')) `
      'positive: Rust stamp carries cargo/rustc/format' `
      ("fields=" + (($rustStamp.PSObject.Properties.Name) -join ','))
    $dotnetStamp = Read-StampJson (Join-Path $bin 'DBSrv.exe.build.json')
    SAssert (($null -ne $dotnetStamp) -and (Test-HasField $dotnetStamp 'dotnet') -and (Test-HasField $dotnetStamp 'runtime') -and ((Get-FieldText $dotnetStamp 'toolchain_kind') -eq 'dotnet')) `
      'positive: C# stamp carries dotnet/runtime and kind=dotnet' `
      ("kind=" + (Get-FieldText $dotnetStamp 'toolchain_kind') + " fields=" + (($dotnetStamp.PSObject.Properties.Name) -join ','))
    SAssert (($null -ne $dotnetStamp) -and ((Get-FieldText $dotnetStamp 'runtime') -eq '8.0.0')) `
      'positive: C# runtime comes from binary runtimeconfig target' `
      ("runtime=" + (Get-FieldText $dotnetStamp 'runtime'))
    $c = Invoke-Child @('-Check', '-BinDir', $bin, '-RepoRoot', $Repo, '-RequireAll',
                        '-Names', ($ExeNames -join ','))
    SAssert ($c.Rc -eq 0) 'positive: check healthy dir rc=0' ("rc=" + $c.Rc + " out=" + $c.Text)
    SAssert ($c.Text.IndexOf(('GREEN ' + $ExeNames.Count), [StringComparison]::Ordinal) -ge 0) `
      'positive: check reports GREEN <n>' ("out=" + $c.Text)

    # Case 2：缺字段（删 sha256 ⇒ MISSING_FIELD sha256，rc=1）
    $script:SelfCases++
    $bin2 = New-Fixture $Tmp 'missing' @('game-svr')
    $w2 = Write-FixtureStamps $bin2 $Repo $HeadSha @('game-svr')
    SAssert ($w2.Rc -eq 0) 'negative-setup: missing-field fixture written' ("rc=" + $w2.Rc + " out=" + $w2.Text)
    $p2 = Join-Path $bin2 'game-svr.exe.build.json'
    $o2 = Read-StampJson $p2
    if ($null -eq $o2) { $script:SelfInfra = 'cannot parse fixture stamp for missing-field case'; return }
    $o2.PSObject.Properties.Remove('sha256')
    Write-StampJson $o2 $p2
    $c2 = Invoke-Child @('-Check', '-BinDir', $bin2, '-RepoRoot', $Repo, '-Names', 'game-svr')
    SAssert ($c2.Rc -eq 1) 'negative: missing field rc=1' ("rc=" + $c2.Rc + " out=" + $c2.Text)
    SAssert ($c2.Text.IndexOf('MISSING_FIELD sha256', [StringComparison]::Ordinal) -ge 0) `
      'negative: missing field names sha256' ("out=" + $c2.Text)

    # Case 3：篡改戳内 sha256 ⇒ SHA256_MISMATCH
    $script:SelfCases++
    $bin3 = New-Fixture $Tmp 'sha' @('game-svr')
    $w3 = Write-FixtureStamps $bin3 $Repo $HeadSha @('game-svr')
    SAssert ($w3.Rc -eq 0) 'negative-setup: sha-mismatch fixture written' ("rc=" + $w3.Rc)
    $p3 = Join-Path $bin3 'game-svr.exe.build.json'
    $o3 = Read-StampJson $p3
    if ($null -eq $o3) { $script:SelfInfra = 'cannot parse fixture stamp for sha-mismatch case'; return }
    $o3.sha256 = ('0' * 64)
    Write-StampJson $o3 $p3
    $c3 = Invoke-Child @('-Check', '-BinDir', $bin3, '-RepoRoot', $Repo, '-Names', 'game-svr')
    SAssert ($c3.Rc -eq 1) 'negative: tampered sha256 rc=1' ("rc=" + $c3.Rc + " out=" + $c3.Text)
    SAssert ($c3.Text.IndexOf('SHA256_MISMATCH', [StringComparison]::Ordinal) -ge 0) `
      'negative: tampered sha256 reports SHA256_MISMATCH' ("out=" + $c3.Text)

    # Case 4：head 改成不存在的提交 ⇒ HEAD_NOT_FOUND（cat-file -e 失败）
    $script:SelfCases++
    $bin4 = New-Fixture $Tmp 'head' @('game-svr')
    $w4 = Write-FixtureStamps $bin4 $Repo $HeadSha @('game-svr')
    SAssert ($w4.Rc -eq 0) 'negative-setup: head-missing fixture written' ("rc=" + $w4.Rc)
    $p4 = Join-Path $bin4 'game-svr.exe.build.json'
    $o4 = Read-StampJson $p4
    if ($null -eq $o4) { $script:SelfInfra = 'cannot parse fixture stamp for head case'; return }
    $o4.head = ('0' * 40)
    Write-StampJson $o4 $p4
    $c4 = Invoke-Child @('-Check', '-BinDir', $bin4, '-RepoRoot', $Repo, '-Names', 'game-svr')
    SAssert ($c4.Rc -eq 1) 'negative: nonexistent head rc=1' ("rc=" + $c4.Rc + " out=" + $c4.Text)
    SAssert ($c4.Text.IndexOf('HEAD_NOT_FOUND', [StringComparison]::Ordinal) -ge 0) `
      'negative: nonexistent head reports HEAD_NOT_FOUND' ("out=" + $c4.Text)

    # Case 5：built_at 与 mtime 差 10 分钟 ⇒ BUILT_AT_SKEW
    $script:SelfCases++
    $bin5 = New-Fixture $Tmp 'skew' @('game-svr')
    $w5 = Write-FixtureStamps $bin5 $Repo $HeadSha @('game-svr')
    SAssert ($w5.Rc -eq 0) 'negative-setup: skew fixture written' ("rc=" + $w5.Rc)
    $p5 = Join-Path $bin5 'game-svr.exe.build.json'
    $o5 = Read-StampJson $p5
    if ($null -eq $o5) { $script:SelfInfra = 'cannot parse fixture stamp for skew case'; return }
    $exe5 = Join-Path $bin5 'game-svr.exe'
    $mtime5 = (Get-Item -LiteralPath $exe5).LastWriteTime
    $skew = ([DateTimeOffset]$mtime5).AddMinutes(10)
    $o5.built_at = $skew.ToString('o')
    Write-StampJson $o5 $p5
    $c5 = Invoke-Child @('-Check', '-BinDir', $bin5, '-RepoRoot', $Repo, '-Names', 'game-svr')
    SAssert ($c5.Rc -eq 1) 'negative: built_at/mtime skew rc=1' ("rc=" + $c5.Rc + " out=" + $c5.Text)
    SAssert ($c5.Text.IndexOf('BUILT_AT_SKEW', [StringComparison]::Ordinal) -ge 0) `
      'negative: built_at/mtime skew reports BUILT_AT_SKEW' ("out=" + $c5.Text)

    # Case 6：空目录 / 无二进制 ⇒ 明确 rc=2 + NO_BINARIES（不得静默通过）
    $script:SelfCases++
    $empty = Join-Path $Tmp 'empty'
    New-Item -ItemType Directory -Force -Path $empty | Out-Null
    $c6 = Invoke-Child @('-Check', '-BinDir', $empty, '-RepoRoot', $Repo)
    SAssert ($c6.Rc -eq 2) 'negative: empty dir rc=2' ("rc=" + $c6.Rc + " out=" + $c6.Text)
    SAssert ($c6.Text.IndexOf('NO_BINARIES', [StringComparison]::Ordinal) -ge 0) `
      'negative: empty dir reports NO_BINARIES' ("out=" + $c6.Text)

    # Case 7：产戳后二进制被覆盖 ⇒ SHA256_MISMATCH（证明 sha 是现算的，不是抄报告）
    $script:SelfCases++
    $bin7 = New-Fixture $Tmp 'overwrite' @('game-svr')
    $w7 = Write-FixtureStamps $bin7 $Repo $HeadSha @('game-svr')
    SAssert ($w7.Rc -eq 0) 'negative-setup: overwrite fixture written' ("rc=" + $w7.Rc)
    $exe7 = Join-Path $bin7 'game-svr.exe'
    $fs = [System.IO.File]::Open($exe7, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, [System.IO.FileShare]::Read)
    try { $fs.WriteByte([byte]0x5a) } finally { $fs.Dispose() }
    $c7 = Invoke-Child @('-Check', '-BinDir', $bin7, '-RepoRoot', $Repo, '-Names', 'game-svr')
    SAssert ($c7.Rc -eq 1) 'negative: binary overwritten after stamp rc=1' ("rc=" + $c7.Rc + " out=" + $c7.Text)
    SAssert ($c7.Text.IndexOf('SHA256_MISMATCH', [StringComparison]::Ordinal) -ge 0) `
      'negative: binary overwrite reports SHA256_MISMATCH' ("out=" + $c7.Text)

    # Case 8：产戳时 head 解析不到 ⇒ 拒绝写戳（rc=2，且不产生戳文件）
    $script:SelfCases++
    $bin8 = New-Fixture $Tmp 'badhead' @('game-svr')
    $badChild = @('-BinDir', $bin8, '-RepoRoot', $Repo, '-Head', ('0' * 40), '-NoToolchainProbe', '-Names', 'game-svr')
    $w8 = Invoke-Child $badChild
    SAssert ($w8.Rc -eq 2) 'negative: write refuses nonexistent head rc=2' ("rc=" + $w8.Rc + " out=" + $w8.Text)
    $stamp8 = Join-Path $bin8 'game-svr.exe.build.json'
    SAssert (-not (Test-Path -LiteralPath $stamp8)) 'negative: write refused to create stamp' ("stamp=" + $stamp8)
    SAssert ($w8.Text.IndexOf('does not resolve', [StringComparison]::Ordinal) -ge 0) `
      'negative: write names the unresolvable head' ("out=" + $w8.Text)

    # Case 9：**DBSrv 三件真名**目录 + 诱饵 `DBSrv.dll.exe`
    #   —— 这一条钉的是「解析到的是哪个文件」，不只是 rc：
    #   `Find-Exe` 若一律拼 `.exe`（历史缺陷），会去找 `DBSrv.dll.exe`（诱饵存在 ⇒ 悄悄戳到错文件；
    #   诱饵不存在 ⇒ SKIP/MISSING_BINARY）。**两条都要靠断言文件名来抓，rc 抓不住。**
    $script:SelfCases++
    $bin9 = New-Fixture $Tmp 'dllext' @('DBSrv', 'DBSrv.dll', 'DBSrv.Storage.MySQL.dll')
    # 诱饵：与 .dll 同名再加 .exe（旧实现会解析到它）
    [System.IO.File]::WriteAllBytes((Join-Path $bin9 'DBSrv.dll.exe'), (New-Object byte[] 4096))
    # dotnet 夹具需内嵌 rev（产戳前追加；否则 -Check 的 EMBEDDED_REV_MISSING 支会判红）
    Add-FixtureEmbeddedRev $bin9 'DBSrv' $HeadSha
    Add-FixtureEmbeddedRev $bin9 'DBSrv.dll' $HeadSha
    Add-FixtureEmbeddedRev $bin9 'DBSrv.Storage.MySQL.dll' $HeadSha
    $names9 = @('DBSrv.exe', 'DBSrv.dll', 'DBSrv.Storage.MySQL.dll')
    $w9 = Invoke-Child @('-BinDir', $bin9, '-RepoRoot', $Repo, '-Head', $HeadSha, '-NoToolchainProbe',
                         '-Names', ($names9 -join ','))
    SAssert ($w9.Rc -eq 0) 'dll: write stamps rc=0' ("rc=" + $w9.Rc + " out=" + $w9.Text)
    SAssert ($w9.Text.IndexOf('DBSrv.dll.exe.build.json', [StringComparison]::Ordinal) -lt 0) `
      'dll: decoy DBSrv.dll.exe must NOT be stamped' ("out=" + $w9.Text)
    $dllStamp = Read-StampJson (Join-Path $bin9 'DBSrv.dll.build.json')
    SAssert ($null -ne $dllStamp) 'dll: stamp lands on DBSrv.dll (not on the decoy)' ("stamps=" + ((Get-ChildItem -LiteralPath $bin9 -Filter '*.build.json' | ForEach-Object { $_.Name }) -join ','))
    if ($null -ne $dllStamp) {
      SAssert (((Get-FieldText $dllStamp 'exe')) -like '*DBSrv.dll') `
        'dll: stamp exe field points at DBSrv.dll' ("exe=" + (Get-FieldText $dllStamp 'exe'))
      SAssert ((Get-FieldText $dllStamp 'toolchain_kind') -eq 'dotnet') `
        'dll: .dll target stamped with kind=dotnet' ("kind=" + (Get-FieldText $dllStamp 'toolchain_kind'))
    }
    $msqlStamp = Read-StampJson (Join-Path $bin9 'DBSrv.Storage.MySQL.dll.build.json')
    SAssert ($null -ne $msqlStamp) 'dll: stamp lands on DBSrv.Storage.MySQL.dll' ("stamps=" + ((Get-ChildItem -LiteralPath $bin9 -Filter '*.build.json' | ForEach-Object { $_.Name }) -join ','))
    $c9 = Invoke-Child @('-Check', '-BinDir', $bin9, '-RepoRoot', $Repo, '-RequireAll', '-Names', ($names9 -join ','))
    SAssert ($c9.Rc -eq 0) 'dll: check healthy rc=0' ("rc=" + $c9.Rc + " out=" + $c9.Text)
    SAssert (($c9.Text -split "`n" | Where-Object { $_ -like '*STAMP_OK*DBSrv.dll' }).Count -ge 1) `
      'dll: check reports STAMP_OK for DBSrv.dll by exact name' ("out=" + $c9.Text)

    # Case 10：-RequireHead 对齐 ⇒ 绿；给错 ⇒ HEAD_MISMATCH（rc=1）
    $script:SelfCases++
    $cA = Invoke-Child @('-Check', '-BinDir', $bin9, '-RepoRoot', $Repo, '-RequireAll',
                         '-Names', ($names9 -join ','), '-RequireHead', $HeadSha)
    SAssert ($cA.Rc -eq 0) 'expect-head: matching head rc=0' ("rc=" + $cA.Rc + " out=" + $cA.Text)
    [void](Invoke-GitSanitized $Repo @('-c', 'user.name=stamp-selftest', '-c', 'user.email=stamp-selftest@invalid',
                                       '-c', 'commit.gpgsign=false', 'commit', '--allow-empty', '-m', 'stamp-selftest-other'))
    $hr2 = Invoke-GitSanitized $Repo @('rev-parse', 'HEAD')
    $otherSha = (($hr2.Out | ForEach-Object { "$_" }) -join '').Trim()
    $cB = Invoke-Child @('-Check', '-BinDir', $bin9, '-RepoRoot', $Repo, '-RequireAll',
                         '-Names', ($names9 -join ','), '-RequireHead', $otherSha)
    SAssert ($cB.Rc -eq 1) 'expect-head: wrong head rc=1' ("rc=" + $cB.Rc + " out=" + $cB.Text)
    SAssert ($cB.Text.IndexOf('HEAD_MISMATCH', [StringComparison]::Ordinal) -ge 0) `
      'expect-head: reports HEAD_MISMATCH' ("out=" + $cB.Text)

    # Case 12：带自报能力标记、但**跑不起来**的件 ⇒ SELF_REPORT_UNAVAILABLE（rc=1）
    #   钉住"能力检测 ≠ 跳过"：只要二进制声称支持自报，闸门就必须真的跑出结果，跑不动就红。
    $script:SelfCases++
    $binD = New-Fixture $Tmp 'selfrev' @('game-svr')
    $wD = Write-FixtureStamps $binD $Repo $HeadSha @('game-svr')
    SAssert ($wD.Rc -eq 0) 'negative-setup: selfrev fixture written' ("rc=" + $wD.Rc)
    $exeD = Join-Path $binD 'game-svr.exe'
    $markerBytes = [System.Text.Encoding]::ASCII.GetBytes('MIR2_BUILD_SELF_REV=1')
    $fsD = [System.IO.File]::Open($exeD, [System.IO.FileMode]::Append, [System.IO.FileAccess]::Write, [System.IO.FileShare]::Read)
    try { $fsD.Write($markerBytes, 0, $markerBytes.Length) } finally { $fsD.Dispose() }
    $pD = Join-Path $binD 'game-svr.exe.build.json'
    $oD = Read-StampJson $pD
    if ($null -eq $oD) { $script:SelfInfra = 'cannot parse fixture stamp for selfrev case'; return }
    $oD.sha256 = (Get-Sha256Hex $exeD)
    $oD.size = (Get-Item -LiteralPath $exeD).Length
    $oD.built_at = ([DateTimeOffset](Get-Item -LiteralPath $exeD).LastWriteTime).ToString('o')
    $oD.mtime = $oD.built_at
    Write-StampJson $oD $pD
    $cD = Invoke-Child @('-Check', '-BinDir', $binD, '-RepoRoot', $Repo, '-Names', 'game-svr')
    SAssert ($cD.Rc -eq 1) 'selfrev: non-runnable marked binary rc=1' ("rc=" + $cD.Rc + " out=" + $cD.Text)
    SAssert ($cD.Text.IndexOf('SELF_REPORT_UNAVAILABLE', [StringComparison]::Ordinal) -ge 0) `
      'selfrev: reports SELF_REPORT_UNAVAILABLE' ("out=" + $cD.Text)

    # Case 12b：**确定性负例**（卡 openmir2-tool-gate-detached-pwsh-hang；e6 review 1f24f79b P1；
    #   e6 初判 ①② 复核轮）。背景（实测）：撤掉两层修复后，CreateProcess 非 PE 件**是否弹框挂住
    #   由 OS/桌面/AV 决定**（5~6 轮仅 1~2 轮）⇒ 以「真的挂住」为判据的牙约 50% 假绿。
    #   本牙把「预检=false ⇒ 不调 Start」做成**可观测**：两臂共用同一份**探针副本**（把护栏段换成
    #   「先写探针、再裸 Start」），唯一差别是**是否保留 PE 预检早退行**：
    #     ① good（保留预检）：判红 + SELF_REPORT_UNAVAILABLE，且探针**不出现**（预检短路；
    #        若有人删预检，探针就会出现 ⇒ 本断言红——非空断言）；
    #     ② bad（删预检，跑 2 次）：探针**每次出现**（走到了不安全 CreateProcess），且非绿
    #        （抛错 rc≠0，或挂住被 60s 强杀）。探针在 Start 之前写 ⇒ 不受弹框时机/负载影响。
    #   夹具子进程 = 新起的无控制台子进程 + driver 出生第一行 SetErrorMode(0)（自设，不靠继承）。
    #   注：探针副本按设计**不含**错误模式护栏（层 2 另有独立继承牙），预检层由此单独可见。
    $script:SelfCases++
    $drvPath = Join-Path $Tmp 'nocons-drv.ps1'
    $drvText = @'
param([string]$ToolPath, [string]$BinDir, [string]$RepoRoot, [string]$Names, [string]$Probe)
Add-Type -Namespace Win32 -Name ErrorMode -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint uMode);'
[void][Win32.ErrorMode]::SetErrorMode(0)   # 出生即目标态（无 SEM_FAILCRITICALERRORS），与父进程无关
$env:MIR2_STAMP_UNSAFE_PROBE = $Probe
& $ToolPath -Check -BinDir $BinDir -RepoRoot $RepoRoot -Names $Names
exit $LASTEXITCODE
'@
    [System.IO.File]::WriteAllText($drvPath, $drvText, $utf8)
    $rawFix = [System.IO.File]::ReadAllText($ScriptPath, $utf8)
    $dropLine = '  if ($env:OS -eq ''Windows_NT'' -and -not (Test-StampPe $ExePath)) { return $null }'
    $wrapOld = "  `$prevErrMode = Set-StampHardErrorMode`n  try { `$proc = [System.Diagnostics.Process]::Start(`$psi) } catch { return `$null } finally {`n    Restore-StampErrorMode `$prevErrMode`n  }"
    $probeLine = '  [System.IO.File]::WriteAllText($env:MIR2_STAMP_UNSAFE_PROBE, ''attempted''); $proc = [System.Diagnostics.Process]::Start($psi)'
    $probed = $rawFix.Replace($wrapOld, $probeLine)
    SAssert (($rawFix.IndexOf($dropLine, [StringComparison]::Ordinal) -ge 0) -and
             ($rawFix.IndexOf($wrapOld, [StringComparison]::Ordinal) -ge 0) -and
             ($probed.IndexOf($probeLine, [StringComparison]::Ordinal) -ge 0)) `
      'fixture: 探针副本可生成（预检行/护栏段都可条款化定位）' `
      ("delta=" + ($rawFix.Length - $probed.Length))
    $goodPath = Join-Path $Tmp 'stamp-binaries-probe-good.ps1'
    $badPath = Join-Path $Tmp 'stamp-binaries-probe-no-precheck.ps1'
    [System.IO.File]::WriteAllText($goodPath, $probed, $utf8)
    [System.IO.File]::WriteAllText($badPath, $probed.Replace($dropLine, ''), $utf8)
    $probeGood = Join-Path $Tmp 'unsafe-good.probe'
    if (Test-Path -LiteralPath $probeGood) { Remove-Item -LiteralPath $probeGood -Force }
    $goodD = Invoke-NoConsoleChild $drvPath @($goodPath, $binD, $Repo, 'game-svr', $probeGood) 15000
    $goodProbe = Test-Path -LiteralPath $probeGood
    SAssert ((-not $goodD.TimedOut) -and ($goodD.Rc -eq 1) -and
             ($goodD.Text.IndexOf('SELF_REPORT_UNAVAILABLE', [StringComparison]::Ordinal) -ge 0) -and
             (-not $goodProbe)) `
      'selfrev/no-console: 预检短路 ⇒ 判红且 Start 从未执行（探针不出现）' `
      ("to=" + $goodD.TimedOut + " rc=" + $goodD.Rc + " probe=" + $goodProbe)
    $probeBad = Join-Path $Tmp 'unsafe-bad.probe'
    $badOk = 0
    $badDetail = New-Object System.Collections.Generic.List[string]
    foreach ($i in 1..2) {
      if (Test-Path -LiteralPath $probeBad) { Remove-Item -LiteralPath $probeBad -Force }
      $badD = Invoke-NoConsoleChild $drvPath @($badPath, $binD, $Repo, 'game-svr', $probeBad) 15000
      $attempted = Test-Path -LiteralPath $probeBad
      $notGreen = $badD.TimedOut -or ($badD.Rc -ne 0)
      if ($attempted -and $notGreen) { $badOk++ }
      $badDetail.Add("run" + $i + ":probe=" + $attempted + "/to=" + $badD.TimedOut + "/rc=" + $badD.Rc)
    }
    SAssert ($badOk -eq 2) `
      'selfrev/no-console: 删预检后**每次**走到不安全 CreateProcess（确定性负例 2/2）' `
      ($badDetail -join '; ')
    # **红牙（卡 openmir2-tool-gate-selftest-timeout-arms）**：两臂超时必须 ≤15000ms——
    # 这两臂是确定性的（探针在 Start 之前写、挂起由硬超时强杀），60s/120s 只是把
    # 默认门内 selftest 顶穿 300s 单项上限（3d 首跑 rc=124 300.2s；e6 实测 599s）。
    # 把任一臂退回 60s/120s ⇒ 本断言必红（源码自检，不依赖运行时抖动）。
    $armSrc = [System.IO.File]::ReadAllText($ScriptPath, $utf8)
    $goodArmMs = -1
    $badArmMs = -1
    if ($armSrc -match '\$probeGood\)\s+(\d+)') { $goodArmMs = [int]$Matches[1] }
    if ($armSrc -match '\$probeBad\)\s+(\d+)') { $badArmMs = [int]$Matches[1] }
    SAssert (($goodArmMs -gt 0) -and ($goodArmMs -le 15000) -and
             ($badArmMs -gt 0) -and ($badArmMs -le 15000)) `
      'timeout-arms: 无控制台两臂超时 ≤15s（退回 60s/120s ⇒ 本牙红）' `
      ("goodMs=" + $goodArmMs + " badMs=" + $badArmMs)
    # 层 2（错误模式抑制）**可红**牙：先把本进程错误模式钉到 0（不依赖宿主出生态——gate/
    # selftest 宿主经 gate 继承 0x8001，直接起子进程测继承会恒绿），断言
    # `Set-StampHardErrorMode` **返回旧值 0** 并真的把模式设成 0x0001|0x8000；再新起子进程读
    # 自身继承值。变异 `return $null`（不设置）⇒ 旧值断言红、子进程继承 0 ⇒ 红。
    if (-not ('Win32.ErrorMode' -as [type])) {
      Add-Type -Namespace Win32 -Name ErrorMode -MemberDefinition @'
[DllImport("kernel32.dll")]
public static extern uint SetErrorMode(uint uMode);
'@
    }
    $origMode = [Win32.ErrorMode]::SetErrorMode(0)   # 钉基线 0（并保留宿主原值，finally 还原）
    try {
      $modeProbe = Join-Path $Tmp 'mode-probe.ps1'
      $modeProbeText = @'
Add-Type -Namespace Win32 -Name ErrorMode -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetErrorMode(uint uMode);'
[Console]::WriteLine([Win32.ErrorMode]::SetErrorMode(0))
'@
      [System.IO.File]::WriteAllText($modeProbe, $modeProbeText, $utf8)
      $prevMode = Set-StampHardErrorMode
      $lineMode = (& $psExe -NoProfile -ExecutionPolicy Bypass -File $modeProbe) -join ''
      $inherited = -1
      [void][int]::TryParse(([string]$lineMode).Trim(), [ref]$inherited)
      $prevIsZero = ($null -ne $prevMode) -and ([uint32]$prevMode -eq 0)
      SAssert ($prevIsZero -and
               ((($inherited -band 0x0001) -ne 0) -and (($inherited -band 0x8000) -ne 0))) `
        'selfrev/no-console: 层 2 可红牙（返回旧值 0 + 新子进程继承 0x8001）' `
        ("prev=" + $prevMode + " inherited=" + $inherited)
    } finally {
      [void][Win32.ErrorMode]::SetErrorMode([uint32]$origMode)
    }

    # Case 12c：PE 分类器**语义牙**（`Test-StampPe`）：文本伪件 / 过短件 / MZ+bad-e_lfanew
    # 必须判假，真 PE（本进程 exe）必须判真。变异 `return $true` ⇒ 前三类变真 ⇒ 红。
    $script:SelfCases++
    $clsText = Join-Path $Tmp 'pe-text.exe'
    [System.IO.File]::WriteAllText($clsText, 'MIR2_BUILD_SELF_REV=1 not a PE image')
    $clsShort = Join-Path $Tmp 'pe-short.exe'
    [System.IO.File]::WriteAllBytes($clsShort, [byte[]](1..40))
    $clsMzBad = Join-Path $Tmp 'pe-mzbad.exe'
    $mzBytes = New-Object byte[] 256
    $mzBytes[0] = 0x4D
    $mzBytes[1] = 0x5A
    $mzBytes[0x3C] = 0xFF
    $mzBytes[0x3D] = 0xFF
    $mzBytes[0x3E] = 0xFF
    $mzBytes[0x3F] = 0x7F   # e_lfanew = 0x7FFFFFFF ⇒ 越界 ⇒ 必须假
    [System.IO.File]::WriteAllBytes($clsMzBad, $mzBytes)
    $peText = Test-StampPe $clsText
    $peShort = Test-StampPe $clsShort
    $peMzBad = Test-StampPe $clsMzBad
    $peReal = Test-StampPe $psExe
    SAssert ((-not $peText) -and (-not $peShort) -and (-not $peMzBad) -and $peReal) `
      'pe-classifier: 文本/过短/MZ-bad-e_lfanew 判假，真 PE 判真' `
      ("text=" + $peText + " short=" + $peShort + " mzbad=" + $peMzBad + " real=" + $peReal)

    # Case 11：-RequireHead 与产戳模式同用 ⇒ 用法错 rc=2（不得静默忽略）
    $script:SelfCases++
    $u = Invoke-Child @('-BinDir', $bin9, '-RepoRoot', $Repo, '-Head', $HeadSha, '-NoToolchainProbe',
                        '-Names', 'DBSrv.exe', '-RequireHead', $HeadSha, '-Force')
    SAssert ($u.Rc -eq 2) 'usage: -RequireHead without -Check rc=2' ("rc=" + $u.Rc + " out=" + $u.Text)

    # Case 13：-OwnGlobs 在**不带** -RequireAll 时独立生效（未入清单的自家 DLL ⇒ 红）
    $script:SelfCases++
    $binE = New-Fixture $Tmp 'ownglob' @('game-svr')
    $wE = Write-FixtureStamps $binE $Repo $HeadSha @('game-svr')
    SAssert ($wE.Rc -eq 0) 'negative-setup: ownglob fixture written' ("rc=" + $wE.Rc)
    Copy-Item -LiteralPath (Join-Path $binE 'game-svr.exe') -Destination (Join-Path $binE 'DBSrv.Storage.LocalFile.dll')
    $cE = Invoke-Child @('-Check', '-BinDir', $binE, '-RepoRoot', $Repo,
                         '-Names', 'game-svr', '-OwnGlobs', 'DBSrv.Storage.*.dll')
    SAssert ($cE.Rc -eq 1) 'own-glob: unlisted own dll rc=1 without -RequireAll' ("rc=" + $cE.Rc + " out=" + $cE.Text)
    SAssert ($cE.Text.IndexOf('UNLISTED_OWN_BINARY', [StringComparison]::Ordinal) -ge 0) `
      'own-glob: reports UNLISTED_OWN_BINARY without -RequireAll' ("out=" + $cE.Text)

    # Case 14：同一场景**加** -RequireAll 仍红（证明与 RequireAll 无关）
    $script:SelfCases++
    $cF = Invoke-Child @('-Check', '-BinDir', $binE, '-RepoRoot', $Repo, '-RequireAll',
                         '-Names', 'game-svr', '-OwnGlobs', 'DBSrv.Storage.*.dll')
    SAssert ($cF.Rc -eq 1) 'own-glob: unlisted own dll rc=1 with -RequireAll' ("rc=" + $cF.Rc + " out=" + $cF.Text)
    SAssert ($cF.Text.IndexOf('UNLISTED_OWN_BINARY', [StringComparison]::Ordinal) -ge 0) `
      'own-glob: reports UNLISTED_OWN_BINARY with -RequireAll' ("out=" + $cF.Text)

    # Case 15：dotnet 件内嵌 rev ≠ 戳 head ⇒ EMBEDDED_REV_MISMATCH（对应 MongoDB 事故）
    $script:SelfCases++
    $binG = New-Fixture $Tmp 'embedmismatch' @('DBSrv')
    Add-FixtureEmbeddedRev $binG 'DBSrv' 'deadbeefdeadbeefdeadbeefdeadbeefdeadbeef'
    $wG = Invoke-Child @('-BinDir', $binG, '-RepoRoot', $Repo, '-Head', $HeadSha, '-NoToolchainProbe',
                         '-Names', 'DBSrv')
    SAssert ($wG.Rc -eq 0) 'negative-setup: embedmismatch fixture stamped' ("rc=" + $wG.Rc + " out=" + $wG.Text)
    $cG = Invoke-Child @('-Check', '-BinDir', $binG, '-RepoRoot', $Repo, '-Names', 'DBSrv', '-RequireAll')
    SAssert ($cG.Rc -eq 1) 'embedded-rev: mismatch rc=1' ("rc=" + $cG.Rc + " out=" + $cG.Text)
    SAssert ($cG.Text.IndexOf('EMBEDDED_REV_MISMATCH', [StringComparison]::Ordinal) -ge 0) `
      'embedded-rev: reports EMBEDDED_REV_MISMATCH' ("out=" + $cG.Text)

    # Case 16：dotnet 件没有内嵌 rev ⇒ EMBEDDED_REV_MISSING
    $script:SelfCases++
    $binH = New-Fixture $Tmp 'embedmissing' @('DBSrv')
    $wH = Invoke-Child @('-BinDir', $binH, '-RepoRoot', $Repo, '-Head', $HeadSha, '-NoToolchainProbe',
                         '-Names', 'DBSrv')
    SAssert ($wH.Rc -eq 0) 'negative-setup: embedmissing fixture stamped' ("rc=" + $wH.Rc + " out=" + $wH.Text)
    $cH = Invoke-Child @('-Check', '-BinDir', $binH, '-RepoRoot', $Repo, '-Names', 'DBSrv', '-RequireAll')
    SAssert ($cH.Rc -eq 1) 'embedded-rev: missing rc=1' ("rc=" + $cH.Rc + " out=" + $cH.Text)
    SAssert ($cH.Text.IndexOf('EMBEDDED_REV_MISSING', [StringComparison]::Ordinal) -ge 0) `
      'embedded-rev: reports EMBEDDED_REV_MISSING' ("out=" + $cH.Text)
  }

  $tmpRoot = [System.IO.Path]::GetTempPath()
  $tmp = Join-Path $tmpRoot ('stamp-binaries-selftest-' + [guid]::NewGuid().ToString('N'))
  $cleanupNote = ''
  try {
    New-Item -ItemType Directory -Force -Path $tmp | Out-Null
    $repo = Join-Path $tmp 'repo'
    New-Item -ItemType Directory -Force -Path $repo | Out-Null
    $gi = Invoke-GitSanitized $repo @('init', '-q')
    if ($gi.Rc -ne 0) { $script:SelfInfra = 'git init failed: ' + (($gi.Out | ForEach-Object { "$_" }) -join ' ') }
    if ($script:SelfInfra -eq '') {
      $gc = Invoke-GitSanitized $repo @('-c', 'user.name=stamp-selftest', '-c', 'user.email=stamp-selftest@invalid',
                                        '-c', 'commit.gpgsign=false', 'commit', '--allow-empty', '-m', 'stamp-selftest')
      if ($gc.Rc -ne 0) { $script:SelfInfra = 'git commit failed: ' + (($gc.Out | ForEach-Object { "$_" }) -join ' ') }
    }
    $headSha = ''
    if ($script:SelfInfra -eq '') {
      $hr = Invoke-GitSanitized $repo @('rev-parse', 'HEAD')
      if ($hr.Rc -ne 0) { $script:SelfInfra = 'git rev-parse HEAD failed' }
      else { $headSha = (($hr.Out | ForEach-Object { "$_" }) -join '').Trim() }
    }
    if ($script:SelfInfra -eq '' -and ($headSha -notmatch '^[0-9a-f]{40}$')) {
      $script:SelfInfra = 'temp repo HEAD is not 40 lowercase hex: ' + $headSha
    }
    if ($script:SelfInfra -eq '') {
      Invoke-SelfCases $tmp $repo $headSha @('game-svr', 'game-gate', 'DBSrv')
    }
  } finally {
    # 只清理本自测自己创建的唯一临时目录（创建方清理；不是项目产物清理）。
    if (Test-Path -LiteralPath $tmp) {
      $guard = $tmp.Replace('\', '/').ToLowerInvariant()
      if ($guard.StartsWith($tmpRoot.Replace('\', '/').ToLowerInvariant()) -and $guard.Contains('stamp-binaries-selftest-')) {
        try { Remove-Item -LiteralPath $tmp -Recurse -Force } catch { $cleanupNote = 'cleanup failed: ' + $_.Exception.Message }
      } else {
        $cleanupNote = 'cleanup skipped: temp dir failed ownership guard'
      }
    }
  }
  if ($cleanupNote -ne '') { Emit ("WARN " + $cleanupNote + " (tmp=" + $tmp + ")") }
  if ($script:SelfInfra -ne '') {
    Emit ("SELFTEST_INFRA " + $script:SelfInfra)
    exit 2
  }
  SAssert ($script:SelfCases -eq 18) 'meta: expected case count executed' ("cases=" + $script:SelfCases)
  if ($script:SelfFails.Count -gt 0) {
    Emit ("stamp-binaries selftest: RED (" + $script:SelfFails.Count + " failed)")
    exit 1
  }
  Emit "stamp-binaries selftest: GREEN (18 cases)"
  exit 0
}

# ---- 前置校验（非自测路径）-----------------------------------------------
$gitProbe = Invoke-Git $RepoRoot @('rev-parse', '--git-dir')
if ($gitProbe.Rc -ne 0) {
  Fail ("RepoRoot is not a git repository: " + $RepoRoot)
}

if ($Check) {
  if ([string]::IsNullOrWhiteSpace($BinDir)) { Fail "-BinDir is required with -Check" }
  if (-not (Test-Path -LiteralPath $BinDir -PathType Container)) { Fail ("BinDir not found: " + $BinDir) }
  # `-RequireHead`：断言每个戳的 head 就是调用方要的那一版（前 7..40 位前缀匹配）。
  # 不写死 sha：戳内 head 由产戳方给，这里只做「与期望 rev 对齐」。
  $expectNorm = $RequireHead.Trim().ToLowerInvariant()
  if ($expectNorm -ne '') {
    if ($expectNorm -notmatch '^[0-9a-f]{7,40}$') { Fail ("-RequireHead must be 7..40 lowercase hex: " + $expectNorm) }
    if (-not (Test-CommitExists $RepoRoot $expectNorm)) { Fail ("-RequireHead does not resolve to a commit: " + $expectNorm) }
  }
  $binRoot = (Resolve-Path -LiteralPath $BinDir).Path
  $found = 0
  $problems = 0
  foreach ($name in $wanted) {
    $exe = Find-Exe $binRoot $name
    if ($null -eq $exe) {
      Emit ("SKIP " + $name + " (absent)")
      if ($RequireAll) {
        Emit ("RED " + $name + " MISSING_BINARY")
        $problems++
      }
      continue
    }
    $found++
    $stampPath = $exe + '.build.json'
    $errs = Test-OneStamp $exe $stampPath $RepoRoot
    if ($errs.Count -eq 0) {
      Emit ("STAMP_OK " + $exe)
      if ($expectNorm -ne '') {
        $obj = Read-StampJsonAt $stampPath
        $stampHead = ''
        if ($null -ne $obj) { $stampHead = [string](Get-FieldText $obj 'head') }
        if (-not $stampHead.ToLowerInvariant().StartsWith($expectNorm)) {
          Emit ("RED " + $exe + " HEAD_MISMATCH expected=" + $expectNorm + " stamp=" + $stampHead)
          $problems++
        }
      }
    } else {
      foreach ($e in $errs) {
        Emit ("RED " + $exe + " " + $e)
        $problems++
      }
    }
  }
  # -OwnGlobs（卡 openmir2-own-binary-without-stamp R3）：**独立于 -RequireAll** 的自家件覆盖检查。
  # 背景：名单靠人手维护时，被 Directory.Build.targets 自动拷进输出的自家插件（典型
  # `DBSvr.Storage.*`）即使不在 `-Names` 里，`-RequireAll` 也完全看不见它。这里对匹配 glob 的
  # 每个 .dll/.exe 要求其已出现在 `-Names`（或默认名单）中；未出现 ⇒ RED UNLISTED_OWN_BINARY。
  # 只判「是否在册」；在册件的戳自洽仍由上面的主循环负责，不在这里重复判。
  $ownGlobList = New-Object System.Collections.Generic.List[string]
  foreach ($chunk in @($OwnGlobs)) {
    foreach ($g in ([string]$chunk).Split(',')) {
      if ($g -and $g.Trim()) { $ownGlobList.Add($g.Trim()) }
    }
  }
  if ($ownGlobList.Count -gt 0) {
    $wantedKeys = @{}
    foreach ($n in $wanted) {
      $ln = $n.ToLowerInvariant()
      $wantedKeys[$ln] = $true
      $wantedKeys[[System.IO.Path]::GetFileNameWithoutExtension($ln)] = $true
    }
    foreach ($f in @(Get-ChildItem -LiteralPath $binRoot -File -ErrorAction SilentlyContinue | Sort-Object Name)) {
      $ext = [System.IO.Path]::GetExtension($f.Name).ToLowerInvariant()
      if ($ext -ne '.dll' -and $ext -ne '.exe') { continue }
      $matched = $false
      foreach ($g in $ownGlobList) {
        if ($f.Name -like $g) { $matched = $true; break }
      }
      if (-not $matched) { continue }
      $fn = $f.Name.ToLowerInvariant()
      $base = [System.IO.Path]::GetFileNameWithoutExtension($fn)
      if ($wantedKeys.ContainsKey($fn) -or $wantedKeys.ContainsKey($base)) { continue }
      Emit ("RED " + $f.FullName + " UNLISTED_OWN_BINARY")
      $problems++
    }
  }
  if ($found -eq 0) {
    Emit ("RED NO_BINARIES " + $binRoot)
    exit 2
  }
  if ($problems -gt 0) {
    Emit ("RED " + $problems + " problem(s) across " + $found + " binaries")
    exit 1
  }
  Emit ("GREEN " + $found + " stamps verified")
  exit 0
}

# ---- 产戳 ----------------------------------------------------------------
if ([string]::IsNullOrWhiteSpace($BinDir)) { Fail "-BinDir is required (or -Check / -Selftest)" }
if (-not (Test-Path -LiteralPath $BinDir -PathType Container)) { Fail ("BinDir not found: " + $BinDir) }
$binRoot = (Resolve-Path -LiteralPath $BinDir).Path

$headFromParam = $Head.Trim().ToLowerInvariant()
$headSourceText = $HeadSource.Trim()
$headMap = @{}
$headPairs = New-Object System.Collections.Generic.List[string]
foreach ($chunk in @($Heads)) {
  foreach ($p in ([string]$chunk).Split(',')) {
    if ($p -and $p.Trim()) { $headPairs.Add($p.Trim()) }
  }
}
foreach ($pair in $headPairs) {
  if ([string]::IsNullOrWhiteSpace($pair)) { continue }
  $idx = $pair.IndexOf('=')
  if ($idx -le 0 -or $idx -eq ($pair.Length - 1)) { Fail ("bad -Heads entry (want name=sha): " + $pair) }
  $k = $pair.Substring(0, $idx).Trim().ToLowerInvariant()
  $v = $pair.Substring($idx + 1).Trim().ToLowerInvariant()
  if ($headMap.ContainsKey($k)) { Fail ("duplicate -Heads entry for " + $k) }
  if (-not $seenNames.ContainsKey($k)) { Fail ("-Heads names an entry not in -Names: " + $k) }
  if (-not (Test-CommitExists $RepoRoot $v)) { Fail ("head does not resolve to a commit: " + $v + " (" + $k + ")") }
  $headMap[$k] = $v
}
if ($headFromParam -ne '' -and -not (Test-CommitExists $RepoRoot $headFromParam)) {
  Fail ("head does not resolve to a commit: " + $headFromParam)
}

$repoHead = ''
if ($headFromParam -eq '' -and $headMap.Count -eq 0) {
  $r = Invoke-Git $RepoRoot @('rev-parse', '--verify', 'HEAD')
  if ($r.Rc -ne 0) { Fail ("cannot resolve HEAD in " + $RepoRoot) }
  $repoHead = (($r.Out | ForEach-Object { "$_" }) -join '').Trim()
  if ($repoHead -notmatch '^[0-9a-f]{40}$') { Fail ("HEAD is not 40 lowercase hex: " + $repoHead) }
}

$dirty = Get-GitDirtyText $RepoRoot
$present = 0
$stamped = 0
foreach ($name in $wanted) {
  $exe = Find-Exe $binRoot $name
  if ($null -eq $exe) {
    Emit ("SKIP " + $name + " (absent)")
    continue
  }
  $present++
  $key = ([System.IO.Path]::GetFileNameWithoutExtension($exe)).ToLowerInvariant()
  if ($headMap.ContainsKey($key)) {
    $h = $headMap[$key]
    if ($headSourceText -ne '') { $src = $headSourceText } else { $src = 'explicit_per_binary' }
  } elseif ($headFromParam -ne '') {
    $h = $headFromParam
    if ($headSourceText -ne '') { $src = $headSourceText } else { $src = 'explicit' }
  } else {
    $h = $repoHead
    if ($headSourceText -ne '') { $src = $headSourceText } else { $src = 'inferred_repo_head' }
  }
  if (Write-StampFile -ExePath $exe -Name $key -HeadSha $h -HeadSrc $src -DirtyText $dirty -DoForce:$([bool]$Force)) {
    $stamped++
  }
}
if ($present -eq 0) {
  Emit ("RED NO_BINARIES " + $binRoot)
  exit 2
}
Emit ("STAMPED " + $stamped + " (" + $present + " binaries present)")
exit 0
