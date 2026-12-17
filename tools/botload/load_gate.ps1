#requires -Version 5
<#
.SYNOPSIS
  load_gate.ps1 — 假人压测档位（C6 载荷门禁）：200/500/1000 档，采登录成功率 / 掉线 / tick P99 / 内存曲线。

.DESCRIPTION
  编排（不含业务）：写 BotSrv 配置 → 起 BotSrv（N 个假人）→ 等登录爬坡到 N → 稳态期按秒采内存曲线
  → 停 BotSrv → 用 tools/botload/load_report.py 归算该档指标 → 汇总。

  指标口径见 tools/botload/load_report.py 头部（与 M2 的 p99-baseline **同一份口径**）：
    · tick 服务时延 = 假人收到明文动作帧 `#+GD/<rtime>!` 的时刻 − 帧里带的 rtime
      （两者都是 Environment.TickCount，全机同域）⇒ 反映世界线程/发送队列被拖住的程度
    · 登录成功率 = 稳态窗内 login_ok 峰值 ÷ 档位人数（BotSrv 内部计数，不抓日志行）
    · 掉线 = 登录后 socket 关闭/超时（与"连不上"分开计），判据只看稳态窗
    · 内存 = 各服务进程 WS/私有字节/CPU 时间序列 + 末段斜率

  前置：
    · 服务端全栈已在跑（`E:\MirServer\start-all.ps1`）—— 或用 `-RestartStackPerTier` 让本脚本自己整栈重启
    · 目标账号已建好且**在 LoginSrv 启动之前**建好：
      `tools/client/account_provision.ps1 -Prefix loadbot -Count 1000`
      （LoginSrv 启动时把账号读进内存，之后再建它看不到）

  为什么多档连跑要 `-RestartStackPerTier`（stack_e2e 的多档路径会自动带上）：本工程实测过"网关连接抖动会让 GameSvr 网关槽位 UserList 置空 →
  进世界玩家在 SetGateUserList 上 NRE 死循环"（§C1 交付说明）。一档结束时**成百上千个假人同时断连**
  正是这种抖动 ⇒ 不重启就测下一档，会拿被污染的栈做基线。重启一次约 40s，换口径干净。

  内存护栏（2026-10-11 死机取证后补）：起 BotSrv 前注入进程级 GC 堆硬上限（`-BotHeapLimitGB`，默认 4GiB，
  起进程前打印审计行 `BOTGUARD_ENV …`）；稳态采样**含 BotSrv 自己**，任一被采样进程私有字节/工作集越过
  `-MemKillThresholdGB`（默认 8GiB）即杀 BotSrv + 打 RED `BOTGUARD_MEM_BREACH` 并收尾（mem.ndjson /
  报告照写，绝不静默）；`-MaxRunSec`/`-MaxMemSamples` 给无人值守跑一个显式上界。helper 见
  tools/botload/BotGuard.psm1，离线自检 tools/m5-acceptance/check_botguard.ps1。

  越界 = **环境级异常，提前终止整个门禁**（独立复验者 must_fix #2，2026-10-16）：越界（或全门禁墙钟上界）
  触发后 **不再跑剩余档位**（之前只 break 了内层稳态循环，外层 tier/repeat 会继续并**每档再杀一次 BotSrv**），
  在 `load_gate_summary.json` 的 `bot_guard.aborted_early/abort_reason/abort_note` 里写明"因护栏越界提前终止，
  剩余档位未跑"。

  保护体检（独立复验者 must_fix #1/#2，2026-10-16；B3 收口 2026-10-16）：`-BotHeapLimitGB` 与
  `-MemKillThresholdGB` 两项**都失效**⇒ **拒绝启动**（fail-closed，rc=2）；只失效一项 ⇒ 审计行与 summary
  显式标红该保护缺失。默认配置恒为"有保护"（FULL）。**"有效"不是"取值 > 0"**：一项护栏有效 = 阈值 <
  有效上界（= 机器推导天花板 = `本机提交上限 × 0.5`，或操作者给的更严上界）。`-MemKillThresholdCeilingGB`
  只能把上界调**更严**、**不能放大**（放大值被夹回机器推导值）——见 BotGuard.psm1 ④ 与 check_botguard.ps1 牙⑥。

  判据缺口（卡 `openmir2-loadgate-criteria-gaps`，2026-11-15）：
    · **internal_errors 进判据**（A1）：默认绝对上限 0；超阈判 RED，并打印 top 异常类型/堆栈首行
      （来源 bots.log；BotSrv 只打前 20 条，总量以 load_stats.ndjson 为准）。
    · **白名单逃生口**（总监 2026-11-15 追加）：`tools/botload/internal-errors-allowlist.json`
      按「异常类型 + 消息正则」给已评审的已知无害类别一个 max；max 内不红但报告仍列出，
      超 max / 未列入 / 文件缺失为空 ⇒ RED（容忍度 0）。白名单随卡面 patch 评审，运行时不得改；
      报告记录 path+sha256。当前仓库文件 entries=[]。
    · **BotSrv 崩溃检出**（A2）：进程自己非 0 退出 / `bots.err.log` 含 `Out of memory.` /
      Windows Application Error `0xe0434352` 任一命中 ⇒ 该档 RED；证据落 `bots_runtime.json` 并进产物清单。
      门禁自己 Stop-Process 的退出码不算崩溃。
    · **结论窗口**（A4）：`HoldSec >= 360s` 才是结论级窗口；进世界是串行载入（实测 ~5–7/s），
      <360s 只能当冒烟。report.json 的 `window.conclusion_valid` 写清这一点（不改 verdict）。
    · 每份结论必须显式列 `login / no_resp / internal_errors / OOM`（report.json 的 `required_fields`；
      stdout 每档打 `FIELDS` 行）。判据修好前的历史 GREEN 一律作废。
    红检：`-SelfTestCriteria`（伪注入，不需服务）、`-SelfTestRed`（无监听端口）、`load_report.py selftest`。

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -Tiers 200 -HoldSec 60
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -Tiers '200,500,1000' -HoldSec 360 -RestartStackPerTier
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -SelfTestRed   # 红检：指向无监听端口，必须判红
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -SelfTestCriteria  # 红检：OOM/NRE/退出码伪注入
.EXAMPLE
  # C# oracle 臂（卡 openmir2-loadgate-oracle-stack-mode）：显式声明 + 私栈根 + 显式端口；产物恒 certification_eligible=false
  powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -StackKind oracle -StackRoot E:/tmp/conformance/csharp-root -Port 17000 -Tiers 20 -HoldSec 60 -Criteria "login,conn"
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -SelfTestStackKind  # 栈类型闸门两向自测（无栈）
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -SelfTestStackLogRead  # 运行中日志读取自测（无栈；持写句柄旧读抛/新读通）
#>
param(
  # 档位。**故意用 string 收**（同 tools/e2e/stack_e2e.ps1）：`powershell -File` 下
  # `-Tiers 200,500,1000` 会被当成带千分位的整数 2005001000（50 万假人）；string 拿到原样文本，
  # `-File` ⇒ "200,500,1000"、`-Command "& … -Tiers 200,500,1000"` ⇒ "200 500 1000"，
  # 都被下面的 `[,\s]+` 拆回数组。见 tests/loadgate/README.md。
  [string]$Tiers = "200,500,1000",
  [int]$HoldSec = 60,
  [int]$TickSettleSec = 0,               # 卡 openmir2-tick-settle-gate-20261218：tick 判据稳态段 = in_world 首次达 count 后再等 N 秒；0=全窗现行为（默认）
  [int]$RampTimeoutSec = 600,
  [string]$Prefix = "loadbot",
  [string]$ServerName = "热血传奇",
  [string]$Address = "127.0.0.1",
  [int]$Port = 7000,
  # ---- 卡 openmir2-csharp-loadqueue-window-observability ③：可选逐帧抓包（默认关）----
  # 复用 tools/capture/mir2_proxy.py + GoldenExport（与窗口同源格式）。**帧证据专用**：
  # 经代理的档不得用于容量/时延判据（M5–M8、p99）——代理多一跳会改变时延口径。
  [string]$FrameCaptureDir = "",         # 非空=开：本档 bot→gate 走本地代理，档目录落 frame-capture/ + capture.jsonl
  [int]$FrameCaptureProxyPort = 0,       # 代理监听端口；0=自动挑空闲（不得等于 -Port）
  [switch]$SelfTestFrameCapture,         # 纯函数自测（无栈；默认关零产物 + 端口/参数两向）
  [int]$StaggerMs = 20,
  [int]$MemSampleSec = 2,
  [string]$OutDir = "",
  [switch]$NewAccount,
  [switch]$RestartStackPerTier,
  [switch]$SkipBuild,
  [switch]$SelfTestRed,
  [switch]$SelfTestCriteria,             # A3（2026-11-15）：不启动服务，伪造 OOM/NRE/退出码/白名单走真实 load_report CLI，断言必红
  [switch]$SelfTestArtifactHash,         # 卡 openmir2-loadgate-filehash-rc：哈希实现/rc 语义的无栈自检
  [switch]$SelfTestMemExtra,             # 卡 openmir2-botsrv-actor-pool-leak / openmir2-botload-memextra-tooth-seam：extra 采样四牙（无栈；tooth0 钉生产常量）
  [string]$RecomputeArtifacts = "",      # 卡 openmir2-loadgate-filehash-rc：用既有归档复算产物清单（目录）
  [string]$SelfTestProductionRc = "",   # 卡 openmir2-loadgate-filehash-rc：走生产退出码路径（inconclusive|red）
  # 卡 openmir2-loadgate-inworld-gate-60s：进世界闸门。到点就地读 load_stats 最新行 in_world，
  # 不达标立即走既有停止路径停 BotSrv、本轮标 invalid_reason（rc=2 inconclusive，不是 RED）。
  [int]$InWorldGateSec = 0,              # 闸门检查时刻：>0 显式秒；0=按进世界斜坡自动；<0=显式关
  [int]$InWorldGatePct = 90,             # in_world/目标人数 必须 ≥ 该百分比（缺字段/null ⇒ unknown=fail-closed）
  [string]$StackStartLog = "",            # 可选：Rust 栈 start 日志；给了就要求含 START game-svr（默认不读日志）
  [switch]$SelfTestInWorldGate,          # 闸门纯函数 + 合成夹具自测（无栈）
  # ---- 卡 openmir2-loadgate-oracle-stack-mode（84 设计单 §2）----
  [ValidateSet("rust", "oracle")]
  [string]$StackKind = "rust",           # 被测栈：rust=认证臂（默认，行为不变；遇 C# GameSrv 无条件拒）；oracle=C# 参考栈臂
  [string]$StackRoot = "",               # oracle 臂必填：C# 私栈部署根（禁 E:\MirServer 子树；LoginGate 端口属主 exe 必须在此根下）
  [switch]$SelfTestStackKind,            # 栈类型闸门纯函数两向自测（无栈；合成夹具）
  [string]$Criteria = "login,conn,tick,internal",  # 判据子集；M1 ⑤（只比登录+选角）用 "login,conn"。
                                         # internal（A1，2026-11-15）默认在判据里；去掉它的轮次不得作为压测结论
  [switch]$NoActionProbe,                # 关掉假人动作探针（默认开：否则采不到 #+GD ack ⇒ tick 无样本）
  [switch]$AllowMissingTick,             # 显式放行"本档没有 tick 样本"（报告里会写 missing_tick_note）；
                                         # 不加则缺样本一律判 RED——**--Criteria 不能替代本开关**
  [int]$ActionProbeMs = 1000,            # 探针频率：每个假人每 N 毫秒发一个 CM_TURN
  [int]$LoginResendMs = 0,               # T-11 诊断对照：登录包发出后 N ms 内没应答就在同一连接重发一次
                                         # （0=关；只在「残余丢包方向定位」那一轮开，正常门禁不开）
  [int]$Repeat = 1,                      # 同一档位同命令连跑次数（owner 裁决 11dbde39 ①：3 连跑取最差）
  [int]$LoginThresholdPct = 0,           # 登录成功率阈值（%）；0 = 按档位取默认（tier>=1000→95，其余 100）
  # ---- 内存护栏（2026-10-11 死机取证后补）----
  [int]$BotHeapLimitGB = 4,              # 起 BotSrv 前注入的进程级 GC 堆硬上限（GiB）；0=不注入
  [double]$MemKillThresholdGB = 8,       # 看门狗阈值（GiB）：任一被采样进程越过即杀 BotSrv + RED；0=关
  [double]$MemKillThresholdCeilingGB = 0,  # 保护体检上界（GiB）：可选，只能把"有效上界"调**更严**（0=不额外设限，用机推上限）；给成比机推上限大无用（被夹回，见 BotGuard.psm1 ④）
  [int]$MaxRunSec = 10800,               # 全门禁墙钟上界（秒）；到点正常停 BotSrv + 收尾；0=不限
  [int]$MaxMemSamples = 0,               # 每档稳态采样迭代上界；0=仅由 HoldSec 决定
  # ---- A3⑤ 登出/重登 churn（卡 openmir2-botload-logout-churn-device-impl；设计 §4.1/§4.5）----
  # 0=关（行为与今日逐字节不变）。>0 时在稳态爬坡完成后另起一个 churn BotSrv 进程
  # （ChrCount=ChurnCount、LoginAccount=<Prefix> 的 churn 裁短基名——默认 loadbotch；见 ACCOUNT_PRECHECK），跑 ChurnDurationSec 后先停它、
  # 再按 -Criteria 里的 churn 判据归算（PREREQ ⇒ rc=2，RED ⇒ rc=1）。
  [int]$ChurnCount = 0,
  [int]$ChurnPeriodSec = 60,
  [int]$ChurnHoldSec = 10,
  [string]$ChurnMode = "softclose",
  [int]$ChurnReloginDelayMs = 500,
  [int]$ChurnJitterMs = 0,
  [int]$ChurnDurationSec = 0,           # 0=跟随 -HoldSec（窗口计划建议 >=2 周期且 >=120s）
  [switch]$SelfTestChurnRc,             # review 614298e4 P2-2 牙：churn PREREQ 不得覆盖稳态 RED（无栈）
  [switch]$SelfTestAccountNames,        # 卡 openmir2-churn-rig-account-name-limit：账号名 4..=12 预检无栈自测（旧前缀红/新前缀绿/长度边界）
  [switch]$SelfTestStackLogRead         # 卡 openmir2-loadgate-stacklog-silent-read-catch：运行中日志读取自测（无栈；持写句柄旧读抛/新读通/缺 START 仍红）
)

$ErrorActionPreference = "Stop"
$Here = Split-Path -Parent $MyInvocation.MyCommand.Path
$RepoRoot = (Resolve-Path (Join-Path $Here "..\..")).Path
# 内存护栏共享 helper（进程级堆上限 / 看门狗 / 有界跑）；见 BotGuard.psm1 头部取证说明。
Import-Module (Join-Path $Here "BotGuard.psm1") -Force

# ---- 卡 `openmir2-loadgate-filehash-rc`：不依赖 Get-FileHash 的 SHA-256 与 rc 语义 ----
# 本机 Windows PowerShell 的 Get-FileHash 不可用（窗口里 manifest 步骤抛错 ⇒ 整轮 rc=1，
# 但 report/ndjson 数据完整）。改为 .NET SHA256，输出小写 hex（与原清单一致）。
# 自测钩子只在显式自测开关下生效；环境残留的 LOADGATE_TEST_HASH_FAIL 不得影响真实窗口。
$script:TestHooksEnabled = $false
$script:ArtifactHashFailAfter = -1
function Get-Sha256Hex {
    param([string]$Path)
    if ($script:TestHooksEnabled -and $env:LOADGATE_TEST_HASH_FAIL -eq "1") {
        throw [System.InvalidOperationException]::new("simulated: hash tool unavailable (LOADGATE_TEST_HASH_FAIL=1)")
    }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try { $hash = $sha.ComputeHash($fs) } finally { $fs.Dispose() }
    } finally { $sha.Dispose() }
    return (($hash | ForEach-Object { $_.ToString("x2") }) -join "")
}

# 卡 openmir2-loadgate-inworld-gate-60s：进世界闸门（纯函数；生产与自测共用，变异必红）。
# 「登录成功」不等于「进了世界」：in_world 缺字段/null/目标人数非法 ⇒ unknown，与 fail 同等
# fail-closed（不得当作通过）。返回 pass|fail|unknown。
function Get-InWorldGateState([object]$InWorld, [int]$Count, [int]$Pct) {
    if ($null -eq $InWorld -or $Count -le 0 -or $Pct -le 0 -or $Pct -gt 100) { return "unknown" }
    $need = [int][Math]::Ceiling($Count * $Pct / 100.0)
    if ([int]$InWorld -ge $need) { return "pass" }
    return "fail"
}

# 栈闸门（卡面 comment 扩展）：部署的 C# 进程名是 `GameSrv`（E:/MirServer/M2GameSvr/GameSrv.exe），
# Rust 侧是 `game-svr`（带连字符，不会被误判）。兼容旧字面 `GameSvr`；也按可执行路径含 M2GameSvr 判定。
# 纯函数（进程名/路径由调用方给），生产与自测共用，变异必红。
function Test-CSharpGameSrvName([string]$Name, [string]$Path) {
    if ($Name -ieq "GameSrv" -or $Name -ieq "GameSvr") { return $true }
    if ($Path -and ($Path -match "(?i)M2GameSvr")) { return $true }
    return $false
}

# 运行时取「C# GameSrv 是否在跑」：排除 Rust `game-svr`（名字带连字符，Name 不匹配）。
function Test-CSharpGameSrvPresent {
    foreach ($pr in @(Get-Process -ErrorAction SilentlyContinue)) {
        $pth = ""
        try { $pth = $pr.Path } catch { }
        if (Test-CSharpGameSrvName $pr.ProcessName $pth) { return $true }
    }
    return $false
}

# 卡 openmir2-loadgate-stacklog-silent-read-catch：读「正被别的进程写」的日志文件。
#
# 栈活着时 game-svr 的 stdout 句柄由启动器/ExitWatcher 持有（写访问），[IO.File]::ReadAllText
# 以 FileShare.Read 打开 ⇒ 共享冲突 IOException。旧实现 `catch { }` 吞异常、按空串判
# `not_rust_stack` ⇒ 假红（wF-01 现场：LogDir 下 game-svr.out.log 由 ExitWatcher 持句柄）。
# 这里显式 FileShare.ReadWrite（含 Delete，容忍读取期间文件被轮转/删除）打开；
# IO 异常**原样抛给调用方**（由它把异常类型+路径写进 detail，再判 not_rust_stack）。
function Read-SharedLogText([string]$Path) {
    $share = ([System.IO.FileShare]::ReadWrite -bor [System.IO.FileShare]::Delete)
    $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, $share)
    try {
        $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8)
        try { return $sr.ReadToEnd() } finally { $sr.Dispose() }
    } finally {
        $fs.Dispose()
    }
}

# 栈闸门：C# GameSrv 在跑 ⇒ 不是 Rust 栈；$StartLogPath 非空时才要求日志含 START game-svr
# （默认空 = 不读日志；部署栈的日志名不统一，卡面要求的那份由调用方显式传）。
function Get-StackGateResult([bool]$CSharpGameSrvPresent, [string]$StartLogPath) {
    if ($CSharpGameSrvPresent) {
        return @{ ok = $false; reason = "csharp_gamesvr"; detail = "检测到 C# GameSrv 进程（M2GameSvr/GameSrv.exe）：不是 Rust 栈" }
    }
    if ($StartLogPath -ne "") {
        if (-not (Test-Path -LiteralPath $StartLogPath)) {
            return @{ ok = $false; reason = "start_log_missing"; detail = ("缺 start 日志 " + $StartLogPath) }
        }
        $txt = ""
        $readError = $null
        try { $txt = Read-SharedLogText $StartLogPath } catch { $readError = $_ }
        if ($null -ne $readError) {
            # 不得静默：异常类型 + 路径进 detail，再按 not_rust_stack fail-closed。
            # PowerShell 会把 .NET 异常包一层 MethodInvocationException，剥到最内层再取类型（实为 IOException）。
            $ex = $readError.Exception
            while ($null -ne $ex.InnerException) { $ex = $ex.InnerException }
            $etype = $ex.GetType().FullName
            $emsg = $ex.Message
            return @{ ok = $false; reason = "not_rust_stack"; detail = ("start 日志读取失败（" + $etype + "）：" + $StartLogPath + "；" + $emsg) }
        }
        if ($txt -notmatch "START\s+game-svr" -or $txt -match "(?i)GameSrv\.exe") {
            return @{ ok = $false; reason = "not_rust_stack"; detail = "start 日志缺 START game-svr 或出现 GameSrv.exe" }
        }
    }
    return @{ ok = $true; reason = ""; detail = "" }
}

# ---- 卡 openmir2-loadgate-oracle-stack-mode（84 §2.1）：栈类型闸门（纯函数；生产与自测共用，变异必红）----
# Rust 侧进程名可能是 `game-svr`（Cargo bin）或单二进制 `mir2-server` + `game-svr` 角色参数。
function Test-RustGameSrvName([string]$Name) {
    if ([string]::IsNullOrWhiteSpace($Name)) { return $false }
    return ((($Name -replace '(?i)\.exe$', '')) -ieq "game-svr")
}

function Test-ProductionStackRoot([string]$Root) {
    # 禁碰部署根判定：$Root 落在 E:\MirServer 或其后代 ⇒ $true（空/非法路径由调用方另判 fail-closed）。
    if ([string]::IsNullOrWhiteSpace($Root)) { return $true }
    try { $full = [System.IO.Path]::GetFullPath($Root).TrimEnd('\', '/') } catch { return $true }
    $prod = [System.IO.Path]::GetFullPath("E:\MirServer").TrimEnd('\', '/')
    return ($full -ieq $prod) -or $full.StartsWith($prod + "\", [System.StringComparison]::OrdinalIgnoreCase)
}

function Test-PortOwnerUnderRoot([string]$ExePath, [string]$Root) {
    # 端口属主 exe 必须落在 StackRoot 下（空值 = 取不到 ⇒ fail-closed）。
    if ([string]::IsNullOrWhiteSpace($ExePath) -or [string]::IsNullOrWhiteSpace($Root)) { return $false }
    try {
        $e = [System.IO.Path]::GetFullPath($ExePath).TrimEnd('\', '/')
        $r = [System.IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
    } catch { return $false }
    return ($e -ieq $r) -or $e.StartsWith($r + "\", [System.StringComparison]::OrdinalIgnoreCase)
}

function Get-CertificationEligible([string]$Kind) { return ($Kind -eq "rust") }

# oracle 臂停止命令行构造（纯函数，生产与自测共用）：-Stop 必须显式带 -Root（自定义 StackRoot 时否则停不到本栈）。
function Get-OracleStopArgv([string]$Script, [string]$Root) {
    return @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $Script, '-Stop', '-Root', $Root)
}

# 契约检查（变异牙）：argv 必须同时含 -Stop 与紧邻的 -Root <Root>；缺 -Root 或值不符 ⇒ $false。
function Test-OracleStopArgvComplete([string[]]$Argv, [string]$Root) {
    if ($null -eq $Argv) { return $false }
    if (-not ($Argv -contains '-Stop')) { return $false }
    $i = [Array]::IndexOf($Argv, '-Root')
    if ($i -lt 0 -or $i -ge ($Argv.Count - 1)) { return $false }
    return ([string]$Argv[$i + 1]) -eq $Root
}


# 判定表（84 §2.1）：
#   rust   + 有 C#            ⇒ fail csharp_gamesvr（原行为不变，selftest :696 语义保留）
#   rust   + 无 C#            ⇒ 原 Get-StackGateResult（含 START game-svr 日志面检查）
#   oracle + 无 C#            ⇒ fail oracle_gamesvr_absent（要 C# 却没有 ⇒ 不静默按 rust 跑）
#   oracle + C# 与 Rust game-svr 同存 ⇒ fail both_stacks（两臂同端口集，只能串行）
#   oracle + Root 空          ⇒ fail oracle_root_missing
#   oracle + Root 落生产子树  ⇒ fail production_root_refused
#   oracle + 端口属主 exe 在 Root 外 ⇒ fail port_owner_root_mismatch
#   oracle + 以上全过         ⇒ ok（日志面不要求 START game-svr；用 stack_identity 记录代替）
function Get-StackKindGateResult {
    param([string]$Kind, [bool]$CSharpPresent, [bool]$RustPresent, [string]$Root,
          [string]$PortOwnerExe, [string]$StartLogPath)
    if ($Kind -eq "oracle") {
        if (-not $CSharpPresent) {
            return @{ ok = $false; reason = "oracle_gamesvr_absent"; detail = "oracle 臂要求 C# GameSrv（M2GameSvr/GameSrv.exe）在跑；未检测到 ⇒ 不静默按 rust 臂跑" }
        }
        if ($RustPresent) {
            return @{ ok = $false; reason = "both_stacks"; detail = "C# GameSrv 与 Rust game-svr 同时存在：两臂同端口集，只能串行" }
        }
        if ([string]::IsNullOrWhiteSpace($Root)) {
            return @{ ok = $false; reason = "oracle_root_missing"; detail = "oracle 臂必须显式给 -StackRoot（C# 私栈部署根）" }
        }
        if (Test-ProductionStackRoot $Root) {
            return @{ ok = $false; reason = "production_root_refused"; detail = ("StackRoot 落在禁碰部署根 E:\MirServer 子树：" + $Root) }
        }
        if (-not (Test-PortOwnerUnderRoot $PortOwnerExe $Root)) {
            return @{ ok = $false; reason = "port_owner_root_mismatch"; detail = ("LoginGate 端口属主 exe 不在 StackRoot 下：[" + $PortOwnerExe + "] vs [" + $Root + "]") }
        }
        return @{ ok = $true; reason = ""; detail = "" }
    }
    return Get-StackGateResult -CSharpGameSrvPresent $CSharpPresent -StartLogPath $StartLogPath
}

# 运行时取「Rust game-svr 是否在跑」（单二进制 mir2-server + 角色参数也算）。
function Test-RustGameSrvPresent {
    foreach ($pr in @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue)) {
        if (Test-RustGameSrvName ([string]$pr.Name)) { return $true }
        if (([string]$pr.Name) -ieq "mir2-server.exe" -and ([string]$pr.CommandLine) -match '(?i)\sgame-svr(\s|$)') { return $true }
    }
    return $false
}

# 端口属主 exe（取不到 ⇒ 空串，闸门 fail-closed）。
function Get-PortOwnerExe([int]$LocalPort) {
    try {
        $c = Get-NetTCPConnection -State Listen -LocalPort $LocalPort -ErrorAction Stop | Select-Object -First 1
        if ($null -eq $c) { return "" }
        return [string](Get-Process -Id $c.OwningProcess -ErrorAction Stop).Path
    } catch { return "" }
}

# oracle 臂的栈身份（84 §2.4）：root / start_script / game_exe_sha256 / login_gate_pid / login_gate_path。
function Get-StackIdentity([int]$Port, [string]$Root, [string]$Kind) {
    $ident = [ordered]@{ root = $Root; start_script = $StartAll; game_exe_sha256 = ""; login_gate_pid = 0; login_gate_path = "" }
    if ($Kind -eq "oracle") {
        $ident.start_script = (Join-Path $RepoRoot "tools\window\start-csharp.ps1")
        if (-not [string]::IsNullOrWhiteSpace($Root)) {
            $gameExe = Join-Path $Root "M2GameSvr\GameSrv.exe"
            if (Test-Path -LiteralPath $gameExe) { $ident.game_exe_sha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $gameExe).Hash.ToLowerInvariant() }
        }
    }
    try {
        $c = Get-NetTCPConnection -State Listen -LocalPort $Port -ErrorAction Stop | Select-Object -First 1
        if ($null -ne $c) {
            $ident.login_gate_pid = [int]$c.OwningProcess
            $ident.login_gate_path = [string](Get-Process -Id $c.OwningProcess -ErrorAction Stop).Path
        }
    } catch { }
    return [pscustomobject]$ident
}

# 闸门检查时刻（卡 openmir2-loadgate-inworld-gate-60s，review f48e35dc P1）：
# 进世界是串行载入、实测 ~5–7/s（500 档 90% 需 ~90s，1000 档 ~180s），固定 60s 会把健康轮误判。
#   >0 显式秒；0 = 自动：max(60, ceil(count/5.0)+30)；<0 = 显式关（返回 $null）。
# 检查时刻 > HoldSec ⇒ NOT-APPLICABLE（显式打印，不静默跳过）。
function Get-InWorldGateCheckSec([int]$RequestedSec, [int]$Count) {
    if ($RequestedSec -lt 0) { return $null }
    if ($RequestedSec -gt 0) { return $RequestedSec }
    return [int][Math]::Max(60, [int][Math]::Ceiling($Count / 5.0) + 30)
}

# 退出码语义：环境/工具问题（产物清单不可判）⇒ 2；判据 RED ⇒ 1；全绿 ⇒ 0。
# 环境问题**不得**伪装成判据 RED；两者同时出现时以 2 为准（summary 里仍保留判据结果）。
function Get-GateExitCode {
    param([bool]$CriteriaRed, [bool]$ArtifactInconclusive)
    if ($ArtifactInconclusive) { return 2 }
    if ($CriteriaRed) { return 1 }
    return 0
}

# ---- 卡 openmir2-botsrv-actor-pool-leak：extra 进程只采样落盘（不喂看门狗） ----
# 生产与自检共用同一入口；每行字段与 C# 进程采样完全同构（六字段）。
function Add-ExtraMemSamples {
    param($MemLines, [long]$Ts, $Names)
    foreach ($name in $Names) {
        $ps = Get-Process -Name $name -ErrorAction SilentlyContinue
        foreach ($p in $ps) {
            $ws = [math]::Round($p.WorkingSet64 / 1MB, 2)
            $pv = [math]::Round($p.PrivateMemorySize64 / 1MB, 2)
            $cpu = $p.TotalProcessorTime.TotalSeconds
            $MemLines.Add(('{{"t_ms":{0},"proc":"{1}","pid":{2},"ws_mb":{3},"priv_mb":{4},"cpu_s":{5}}}' -f $Ts, $name, $p.Id, $ws, $pv, [math]::Round($cpu, 2)))
        }
    }
}

# 产物清单：目录内 report.json/load_stats.ndjson/... 的 {file,sha256} 清单。
# 任何哈希失败（缺工具/坏文件）⇒ 不写半份清单，写 artifacts.sha256.inconclusive.json 并把
# $script:ArtifactHashInconclusive 置 true（最终 rc=2，不可判；不是判据 RED）。
function Write-ArtifactManifest {
    param([string]$Dir)
    $script:ArtifactHashInconclusive = $false
    $script:ArtifactHashError = ""
    $manifest = @()
    try {
        $files = @()
        foreach ($pat in @("report.json", "load_stats.ndjson", "mem.ndjson", "hostload.ndjson", "login_conns.ndjson",
                           "bots.err.log", "bots_runtime.json")) {
            $files += @(Get-ChildItem -Path $Dir -Recurse -Filter $pat -ErrorAction SilentlyContinue)
        }
        $n = 0
        foreach ($f in ($files | Sort-Object FullName)) {
            if ($script:TestHooksEnabled -and $script:ArtifactHashFailAfter -ge 0 -and $n -ge $script:ArtifactHashFailAfter) {
                throw ("simulated: hash failure after " + $n + " files")
            }
            $rel = $f.FullName.Substring($Dir.Length).TrimStart('\', '/')
            $sha = Get-Sha256Hex $f.FullName
            if ([string]::IsNullOrWhiteSpace($sha) -or ($sha -notmatch '^[0-9a-f]{64}$')) {
                throw ("bad sha256 for " + $rel)
            }
            $manifest += @{ file = $rel; sha256 = $sha }
            $n++
        }
        @{ generated_ms = [long]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()); files = $manifest } |
            ConvertTo-Json -Depth 4 | Set-Content -Path (Join-Path $Dir "artifacts.sha256.json") -Encoding utf8
    } catch {
        $script:ArtifactHashInconclusive = $true
        $script:ArtifactHashError = $_.Exception.Message
        @{ status = "inconclusive"; error = $script:ArtifactHashError; generated_ms = [long]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()); files = @() } |
            ConvertTo-Json -Depth 4 | Set-Content -Path (Join-Path $Dir "artifacts.sha256.inconclusive.json") -Encoding utf8
        Write-Output ("ARTIFACT_HASH_INCONCLUSIVE: " + $script:ArtifactHashError + " —— 不可判（环境/工具问题，不是判据 RED）")
    }
    return $manifest
}

# 生产最终退出路径（卡 `openmir2-loadgate-filehash-rc` P2-1）：主流程与
# `-SelfTestProductionRc` 自测都走这里；任何修改 `exit` 码的变异必须能被自测抓住。
function Exit-WithGateResult {
    # 卡 openmir2-loadgate-inworld-gate-60s：闸门未过 = 本轮数据不可作结论（rc=2 inconclusive，
    # 不是 RED；RED 是测量判据本身不达标）。优先于 artifact/判据：环境准入失败时结论无意义。
    if ($gateInconclusiveAny) {
        Write-Output ("INCONCLUSIVE: 准入闸门未过（" + $gateInconclusiveReason +
                      "）—— rc=2；数据已归档但标注无效，不得作为压测结论")
        exit 2
    }
    if ($script:ArtifactHashInconclusive) {
        Write-Output ("INCONCLUSIVE: 产物清单不可判（" + $script:ArtifactHashError + "）—— rc=2；判据结果见 summary（环境/工具问题，不是 RED）")
        exit 2
    }
    if ($tierReports.Count -eq 0) { Write-Output "RED: 一档都没跑成"; exit 1 }
    if ($crashAny) {
        Write-Output ("RED: BotSrv 崩溃证据命中（非 0 退出 / bots.err.log 'Out of memory.' / Application Error 0xe0434352）—— " +
                      "见各档 bots_runtime.json 与 bots.err.log；该档判据必红")
        exit 1
    }
    if ($guardBreachAny) {
        Write-Output ("RED: BotGuard 内存看门狗触发（有进程越界，已杀 BotSrv，提前终止；tiers_run=" + $guardTiersRun + "/" +
                      ($TierList.Count * $Repeat) + "，剩余档位未跑）—— 见各档 mem.ndjson 与上面的 RED BOTGUARD_MEM_BREACH 行")
        exit 1
    }
    if ($guardBoundAny) {
        Write-Output ("RED: BotGuard 有界跑上界触发（MaxRunSec=" + $MaxRunSec + " / MaxMemSamples=" + $MaxMemSamples +
                      "；tiers_run=" + $guardTiersRun + "/" + ($TierList.Count * $Repeat) + "）—— 本轮未跑完，判不 GREEN")
        exit 1
    }
    if ($churnPrereqAny) {
        # RED 优先：任何档位 verdict=RED 时走下面的 RED 分支（rc=1），churn PREREQ 不得掩盖稳态劣化。
        # 用**原始档报告**判 RED（worstByTier 会把 INCONCLUSIVE 轮归并成 RED，不能用来判优先级）。
        $anyTierRed = $false
        foreach ($t in $tierReports) { if ($t.verdict -eq "RED") { $anyTierRed = $true } }
        if (-not $anyTierRed) {
            Write-Output ("INCONCLUSIVE: churn 装置 PREREQ（" + $churnPrereqReason +
                          "）—— rc=2；装置/计数不可判，不是测量判据 RED；各档 report.json.churn 有残差/进度")
            exit 2
        }
    }
    if ($allGreen) {
        $windowAllValid = $true
        foreach ($t in $tierReports) {
            if (-not $t.window -or -not $t.window.conclusion_valid) { $windowAllValid = $false }
        }
        if ($windowAllValid) {
            Write-Output ("GREEN: " + $tierReports.Count + " 轮次全过（登录 ≥ 档位阈值 / 稳态无掉线 / tick P99 ≤ 200ms（Owner 验收线；>100ms 出 WARN）/ tick P50 ≤ 100ms / internal_errors 未超白名单预算 / 无 BotSrv 崩溃；配置 hold_sec=" + $HoldSec + "s，各档实测 steady_window_ms ≥ 360000）")
        } else {
            # A4：测量判据全过但窗口不足 ⇒ 只能冒烟；不打印 GREEN:（避免被 grep 成结论）。
            $winWhy = ($tierReports | ForEach-Object { if ($_.window) { $_.window.conclusion_invalid_reason } } |
                       Where-Object { $_ } | Select-Object -First 1)
            Write-Output ("GREEN_SMOKE_ONLY: " + $tierReports.Count + " 轮次测量判据全过，但结论窗口不足（" +
                          $winWhy + "）—— 只可冒烟，不得作为压测 GREEN 结论")
        }
        exit 0
    }
    Write-Output "RED: 有档位未达标（见各 tier 的 report.json 的 fails；结论四项必列 login/no_resp/internal_errors/OOM）"
    exit 1
}

# 档位参数归一化 + 防线（2026-10-11 实测：`-File -Tiers 500,1000` 变 5001000，整档跑满 600s 才 RED）：
#   ① 把 string 拆回 [int[]]：`,  空格 都算分隔符 ⇒ `-File`/`-Command` 两种传法都正确；
#   ② 单档数值超出合理上限即**响亮失败**，不再静默把「逗号拼接」当 50 万人的档位跑掉。
$MaxPlausibleTier = 5000
$TierList = @()
if ($Tiers.Trim() -ne "") {
    $TierList = @($Tiers -split '[,\s]+' | Where-Object { $_ -ne "" } | ForEach-Object { [int]$_ })
}
if ($TierList.Count -eq 0) { throw "档位不能为空" }
if ($TierList.Count -eq 1 -and $TierList[0] -gt $MaxPlausibleTier) {
    throw ("档位 " + $TierList[0] + " 超出上限 " + $MaxPlausibleTier +
           "：疑似经 -File 传递时被逗号拼接（200,500,1000 -> 2005001000）。" +
           "请用 -Tiers '200,500,1000'（-File 下加引号）或 -Command ""& 'tools\botload\load_gate.ps1' -Tiers 200,500,1000""。")
}
if (@($TierList | Where-Object { $_ -le 0 }).Count -gt 0) { throw "档位必须为正整数" }
if ($Repeat -lt 1) { throw "-Repeat 必须 >= 1" }
if ($TickSettleSec -lt 0) { throw "-TickSettleSec 必须 >= 0（0=全窗现行为；>0=in_world 首次达 count 后再等 N 秒）" }

# 登录判据：默认按档位取可复现下界（tier>=1000 为 95%，其余 100%）。
# 为什么 tier-1000 是 95%：被测栈是 C# 部署栈，1000 并发登录下有 ~0-5% 的连接在发出 CM_IDPASSWORD 后
# 服务端一个字节都不回（见 tests/loadgate/README.md《残余丢包方向》）；这是上游性质，不是 Rust 移植缺陷。
function Get-LoginThreshold([int]$tier) {
    if ($LoginThresholdPct -gt 0) { return [double]$LoginThresholdPct }
    if ($tier -ge 1000) { return 95.0 }
    return 100.0
}

$BotBinDir = Join-Path $RepoRoot "src\BotSrv\bin\Release"
$BotExe = Join-Path $BotBinDir "BotSrv.exe"
$StartAll = "E:\MirServer\start-all.ps1"
# BotSrv 也算被采样进程：M5 W2 需要"假人内存斜率"，且看门狗要能看见假人自己越界（2026-10-11 的 106GB 就是它）。
$MemProcNames = @("GameSrv", "LoginSrv", "DBSrv", "LoginGate", "SelGate", "GameGate", "mysqld", "BotSrv")
# 卡 `openmir2-botsrv-actor-pool-leak`（总监窗口后追加）：Rust 栈的 game-svr/三网关也要进内存曲线。
# 只并入采样写 mem.ndjson（与 $MemProcNames 同字段），**不并入 Find-MemBreach 的越界杀进程判定**
# （不改变门禁语义）；进程不在跑 ⇒ 该轮无行即为事实，不补 0。
$MemSampleExtraNames = @("game-svr", "game-gate", "login-gate", "sel-gate")
$MemKillThresholdBytes = if ($MemKillThresholdGB -gt 0) { [int64]($MemKillThresholdGB * 1GB) } else { [int64]0 }
$GuardStart = Get-Date

# 护栏④（must_fix #1，2026-10-16）：保护体检 —— 默认须有保护，任何"零保护"组合都不许悄悄跑起来。
# 放在一切副作用（建目录 / 构建 / 起进程）之前：零护栏时**根本不进入执行**。
$guardProtection = Get-BotGuardProtection -HeapLimitGb $BotHeapLimitGB -MemKillThresholdGb $MemKillThresholdGB `
    -ThresholdCeilingGb $MemKillThresholdCeilingGB
Write-Output (Format-BotGuardProtectionAudit -Protection $guardProtection)
if ($guardProtection.refuse_start) {
    Write-Output ("RED: BotGuard 拒绝启动 —— heap_limit 与 watchdog 同时缺失（bot_heap_limit_gb=" +
                  $BotHeapLimitGB + " mem_kill_threshold_gb=" + $MemKillThresholdGB +
                  " 机推上限=" + $guardProtection.threshold_ceiling_gb + "GiB）；" +
                  "不允许在零护栏下长跑。请至少打开一项：-BotHeapLimitGB > 0 且 < 机推上限，或 0 < -MemKillThresholdGB < 机推上限（本机提交上限 × 0.5）。")
    exit 2
}

if ($SelfTestRed) {
    $TierList = @(3)
    $Port = 17999
    $RampTimeoutSec = 30
    $HoldSec = 5
    Write-Output "SELFTEST_RED: 指向 127.0.0.1:17999（无监听），预期判红"
}

# ---- 卡 `openmir2-loadgate-filehash-rc`：无栈自检（正常/缺工具/坏文件/rc 三态） ----
if ($SelfTestArtifactHash) {
    $script:TestHooksEnabled = $true
    $autoOut = (-not $PSBoundParameters.ContainsKey('OutDir')) -or [string]::IsNullOrEmpty($OutDir)
    if ($autoOut) {
        $OutDir = Join-Path ([System.IO.Path]::GetTempPath()) ("loadgate-selftest-" + [Guid]::NewGuid().ToString("N"))
    }
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    $stRoot = Join-Path $OutDir "selftest-artifact-hash"
    New-Item -ItemType Directory -Force -Path $stRoot | Out-Null
    $stFails = @()
    $f1 = Join-Path $stRoot "alpha.txt"
    [System.IO.File]::WriteAllText($f1, "alpha", (New-Object System.Text.UTF8Encoding($false)))
    $f2 = Join-Path $stRoot "beta.txt"
    [System.IO.File]::WriteAllText($f2, "beta", (New-Object System.Text.UTF8Encoding($false)))
    # 实际 manifest 路径：正常目录 ⇒ artifacts.sha256.json + status ok
    $normalDir = Join-Path $stRoot "normal"
    New-Item -ItemType Directory -Force -Path $normalDir | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $normalDir "report.json"), "{}", (New-Object System.Text.UTF8Encoding($false)))
    $null = Write-ArtifactManifest $normalDir
    if (-not (Test-Path -LiteralPath (Join-Path $normalDir "artifacts.sha256.json"))) { $stFails += "normal manifest missing" }
    if ($script:ArtifactHashInconclusive) { $stFails += "normal manifest marked inconclusive" }
    # 实际 manifest 路径：强制哈希失败 ⇒ inconclusive 标记文件 + rc=2（不是 RED）
    $failDir = Join-Path $stRoot "fail"
    New-Item -ItemType Directory -Force -Path $failDir | Out-Null
    [System.IO.File]::WriteAllText((Join-Path $failDir "report.json"), "{}", (New-Object System.Text.UTF8Encoding($false)))
    $env:LOADGATE_TEST_HASH_FAIL = "1"
    try {
        $null = Write-ArtifactManifest $failDir
    } finally { Remove-Item Env:\LOADGATE_TEST_HASH_FAIL -ErrorAction SilentlyContinue }
    if (-not $script:ArtifactHashInconclusive) { $stFails += "forced failure not marked inconclusive" }
    if (-not (Test-Path -LiteralPath (Join-Path $failDir "artifacts.sha256.inconclusive.json"))) { $stFails += "inconclusive marker missing" }
    if ((Get-GateExitCode $false $script:ArtifactHashInconclusive) -ne 2) { $stFails += "forced failure rc != 2" }
    $script:ArtifactHashInconclusive = $false
    $script:ArtifactHashError = ""
    # P2-2：清单已开始写之后强制失败（第 3 个文件）⇒ 不得留下半份 artifacts.sha256.json
    $partialDir = Join-Path $stRoot "partial"
    New-Item -ItemType Directory -Force -Path $partialDir | Out-Null
    foreach ($pf in @("report.json", "load_stats.ndjson", "mem.ndjson")) {
        [System.IO.File]::WriteAllText((Join-Path $partialDir $pf), "{}", (New-Object System.Text.UTF8Encoding($false)))
    }
    $script:ArtifactHashFailAfter = 2
    try { $null = Write-ArtifactManifest $partialDir } finally { $script:ArtifactHashFailAfter = -1 }
    if (Test-Path -LiteralPath (Join-Path $partialDir "artifacts.sha256.json")) { $stFails += "partial manifest was written" }
    if (-not (Test-Path -LiteralPath (Join-Path $partialDir "artifacts.sha256.inconclusive.json"))) { $stFails += "partial inconclusive marker missing" }
    if (-not $script:ArtifactHashInconclusive) { $stFails += "partial failure not marked inconclusive" }
    $script:ArtifactHashInconclusive = $false
    $script:ArtifactHashError = ""
    try {
        $h1 = Get-Sha256Hex $f1
        $h2 = Get-Sha256Hex $f2
        if ($h1 -ne "8ed3f6ad685b959ead7022518e1af76cd816f8e8ec7ccdda1ed4018e8f2223f8") { $stFails += ("alpha hash mismatch: " + $h1) }
        if ($h2 -ne "f44e64e75f3948e9f73f8dfa94721c4ce8cbb4f265c4790c702b2d41cfbf2753") { $stFails += ("beta hash mismatch: " + $h2) }
        if ((Get-GateExitCode $false $false) -ne 0) { $stFails += "normal rc != 0" }
        if ((Get-GateExitCode $true $false) -ne 1) { $stFails += "criteria RED rc != 1" }
        if ((Get-GateExitCode $false $true) -ne 2) { $stFails += "inconclusive rc != 2" }
    } catch { $stFails += ("normal threw: " + $_.Exception.Message) }
    $env:LOADGATE_TEST_HASH_FAIL = "1"
    try {
        try { $null = Get-Sha256Hex $f1; $stFails += "forced missing tool did not throw" } catch { }
    } finally { Remove-Item Env:\LOADGATE_TEST_HASH_FAIL -ErrorAction SilentlyContinue }
    $badFile = Join-Path $stRoot "missing.bin"
    try { $null = Get-Sha256Hex $badFile; $stFails += "bad file did not throw" } catch { }
    # P2-1：走生产最终退出路径（不是只调 Get-GateExitCode）：不可判 ⇒ 2；判据 RED ⇒ 1。
    $scriptPath = $PSCommandPath
    & powershell -NoProfile -ExecutionPolicy Bypass -File $scriptPath -SelfTestProductionRc inconclusive -OutDir $OutDir | Out-Null
    $rcInc = $LASTEXITCODE
    if ($rcInc -ne 2) { $stFails += ("production inconclusive rc=" + $rcInc + " want 2") }
    & powershell -NoProfile -ExecutionPolicy Bypass -File $scriptPath -SelfTestProductionRc red -OutDir $OutDir | Out-Null
    $rcRed = $LASTEXITCODE
    if ($rcRed -ne 1) { $stFails += ("production RED rc=" + $rcRed + " want 1") }
    # P3-2：RecomputeArtifacts 不存在目录 ⇒ 不可判 rc=2（不是判据 RED 的 1）
    & powershell -NoProfile -ExecutionPolicy Bypass -File $scriptPath -RecomputeArtifacts (Join-Path $stRoot "no-such-dir") -OutDir $OutDir | Out-Null
    $rcRecompute = $LASTEXITCODE
    if ($rcRecompute -ne 2) { $stFails += ("recompute missing dir rc=" + $rcRecompute + " want 2") }
    $failed = $stFails.Count -gt 0
    if ($autoOut) {
        Remove-Item -Recurse -Force -LiteralPath $OutDir -ErrorAction SilentlyContinue
    }
    if ($failed) {
        Write-Output ("ARTIFACT_HASH SELFTEST FAIL: " + ($stFails -join "；"))
        exit 1
    }
    Write-Output "ARTIFACT_HASH SELFTEST PASS: 正常 sha 一致；forced missing tool ⇒ 不可判 rc=2；production inconclusive⇒2 / RED⇒1；部分清单失败不落半份；recompute 缺目录⇒2；bad file ⇒ 不可判"
    exit 0
}

# ---- 卡 openmir2-botsrv-actor-pool-leak / openmir2-botload-memextra-tooth-seam：extra 采样四牙（无栈；不启动服务） ----
if ($SelfTestMemExtra) {
    $fails = @(); $fake = @(); $dir = $null; $proc = $null
    try {
        $dir = Join-Path ([System.IO.Path]::GetTempPath()) ("memextra-" + [Guid]::NewGuid().ToString("N"))
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        $fakeName = "w85memtooth-" + ([Guid]::NewGuid().ToString("N").Substring(0,8))
        $fakeExe = Join-Path $dir ($fakeName + ".exe")
        $cmd = Join-Path (Join-Path $env:SystemRoot 'System32') 'cmd.exe'
        Copy-Item -LiteralPath $cmd -Destination $fakeExe -Force
        $proc = Start-Process -FilePath $fakeExe -ArgumentList @('/c','ping -n 30 127.0.0.1 >nul') -PassThru -WindowStyle Hidden
        Start-Sleep -Seconds 2
        # tooth0（卡 openmir2-botload-memextra-tooth-seam）：牙必须钉在**生产常量**上——
        # 采样名单直接由 $MemSampleExtraNames 派生（同一来源，不在自检里另建一份）；常量被清空 /
        # 删成员 / 改名 ⇒ 这里先红（点名缺/多成员），而不是真机静默少采样而门禁全绿。
        # 集合相等用**大小写敏感**（-cnotcontains）且以 Ordinal 排序串复核，重复成员同样判不等。
        $prodExpected = @("game-svr", "game-gate", "login-gate", "sel-gate")
        $prodNames = @($MemSampleExtraNames)
        if ($prodNames.Count -eq 0) {
            $fails += "tooth0: 生产常量 `$MemSampleExtraNames 为空（Rust 服务端内存采样会静默消失）"
        } else {
            $missing = @($prodExpected | Where-Object { $prodNames -cnotcontains $_ })
            $extra = @($prodNames | Where-Object { $prodExpected -cnotcontains $_ })
            if ($missing.Count -gt 0) { $fails += ("tooth0: 生产常量缺成员 " + ($missing -join ",")) }
            if ($extra.Count -gt 0) { $fails += ("tooth0: 生产常量多出成员 " + ($extra -join ",")) }
            $prodKey = (($prodNames | Sort-Object -CaseSensitive) -join "|")
            $expectKey = (($prodExpected | Sort-Object -CaseSensitive) -join "|")
            if (-not [string]::Equals($prodKey, $expectKey, [StringComparison]::Ordinal)) {
                $fails += ("tooth0: 生产常量集合不等（期望 " + $expectKey + "，实得 " + $prodKey + "）")
            }
        }
        $names = @($prodNames) + @($fakeName, 'w85-no-such-proc')
        $lines = New-Object System.Collections.Generic.List[string]
        for ($i = 0; $i -lt 2; $i++) {
            Add-ExtraMemSamples -MemLines $lines -Ts ([long]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds())) -Names $names
            Start-Sleep -Seconds 1
        }
        $fake = @($lines | Where-Object { $_ -match ('"proc":"' + $fakeName + '"') })
        if ($fake.Count -lt 1) {
            $fails += "tooth1: fake proc 零行"
        } else {
            $o = $fake[0] | ConvertFrom-Json
            foreach ($k in @('t_ms','proc','pid','ws_mb','priv_mb','cpu_s')) {
                if ($null -eq $o.$k) { $fails += ("tooth1: 缺字段 " + $k) }
            }
            if ($o.proc -ne $fakeName) { $fails += "tooth1: proc 名不符" }
        }
        $absent = @($lines | Where-Object { $_ -match '"proc":"w85-no-such-proc"' })
        if ($absent.Count -ne 0) { $fails += ("tooth2: 不存在进程有 " + $absent.Count + " 行") }
    } catch {
        $fails += ("exception: " + $_.Exception.Message)
    } finally {
        if ($proc -ne $null) { try { $proc.Kill() } catch { } }
        if ($dir -ne $null) { Remove-Item -Recurse -Force -LiteralPath $dir -ErrorAction SilentlyContinue }
    }
    if ($fails.Count -gt 0) {
        Write-Output ("SELFTEST_MEMEXTRA FAIL: " + ($fails -join "；"))
        exit 1
    }
    Write-Output ("SELFTEST_MEMEXTRA PASS: tooth0 生产常量非空且四成员集合相等 / tooth1 六字段(" + ($fake.Count) + " 行) / tooth2 不存在进程零行 / tooth3 外部变异清空列表 ⇒ tooth1 红")
    exit 0
}

# ---- 卡 `openmir2-loadgate-filehash-rc`：既有归档复算产物清单（A4） ----
if ($RecomputeArtifacts -ne "") {
    try {
        $dir = (Resolve-Path -LiteralPath $RecomputeArtifacts -ErrorAction Stop).Path
    } catch {
        Write-Output ("ARTIFACT_RECOMPUTE INCONCLUSIVE: 目录不存在/不可读: " + $RecomputeArtifacts)
        exit 2
    }
    $manifestPath = Join-Path $dir "artifacts.sha256.json"
    if (-not (Test-Path -LiteralPath $manifestPath)) {
        Write-Output ("ARTIFACT_RECOMPUTE INCONCLUSIVE: 缺 " + $manifestPath)
        exit 2
    }
    try {
        $old = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
        $oldFiles = @($old.files)
        $mismatch = @()
        foreach ($e in $oldFiles) {
            $p = Join-Path $dir ([string]$e.file)
            if (-not (Test-Path -LiteralPath $p)) { $mismatch += ("missing: " + $e.file); continue }
            $h = Get-Sha256Hex $p
            if ($h -ne ([string]$e.sha256).ToLower()) { $mismatch += ("hash: " + $e.file) }
        }
        if ($mismatch.Count -gt 0) {
            Write-Output ("ARTIFACT_RECOMPUTE FAIL: " + ($mismatch -join "；"))
            exit 1
        }
        Write-Output ("ARTIFACT_RECOMPUTE PASS: " + $oldFiles.Count + " 个文件与既有清单一致")
        exit 0
    } catch {
        Write-Output ("ARTIFACT_RECOMPUTE INCONCLUSIVE: " + $_.Exception.Message)
        exit 2
    }
}

# ---- 卡 `openmir2-loadgate-filehash-rc` P2-1：走生产退出码路径（无栈；供自测子进程调用）----
if ($SelfTestProductionRc -ne "") {
    if ($SelfTestProductionRc -notin @("inconclusive", "red", "in_world_gate")) {
        Write-Output "SELFTEST_PRODUCTION_RC usage: inconclusive|red|in_world_gate"
        exit 2
    }
    $tierReports = @([pscustomobject]@{ window = [pscustomobject]@{ conclusion_valid = $true } })
    $worstByTier = @{}
    $crashAny = $false
    $guardBreachAny = $false
    $guardBoundAny = $false
    $allGreen = ($SelfTestProductionRc -ne "red")
    $script:ArtifactHashInconclusive = ($SelfTestProductionRc -eq "inconclusive")
    $script:ArtifactHashError = if ($SelfTestProductionRc -eq "inconclusive") { "selftest: simulated inconclusive" } else { "" }
    $gateInconclusiveAny = ($SelfTestProductionRc -eq "in_world_gate")
    $gateInconclusiveReason = if ($gateInconclusiveAny) { "selftest: simulated in_world_gate" } else { "" }
    Exit-WithGateResult
}

# ---- 卡 `openmir2-churn-rig-account-name-limit`：账号名 oracle 上限（4..=12）----
# 上限双锚：C# `src/GameGate/Services/ClientSession.cs:1092`（`sAccount.Length >= 4 && <= 12`）
# 与 Rust `mir2-rs/bins/game-gate/src/login.rs:131`（`(4..=12)`）同判定；BotSrv 再对 LoginAccount
# 追加序号（`AppService.cs:264-266`：`LoginId = LoginAccount + g_nLoginIndex`、`ChrName = LoginId`）
# ⇒ 装置侧必须按**实际最大序号位数**预算最终名字长度（角色名与帐号同值 ⇒ 角色名上限 3..=14 自动满足）。
# **字符集口径（P3-followup）**：oracle 两锚**只查长度**、不判字符集；本预检额外要求 `[A-Za-z0-9]+`
# ⇒ **严于 oracle**：含 `-`/`_` 等字符的 -Prefix 会被预检拒（rc=2；README「-Prefix 限定」同口径）。
$AccountNameMin = 4
$AccountNameMax = 12

function Test-AccountNameShape([string]$Name) {
    if ($Name.Length -lt $AccountNameMin) { return $false }
    if ($Name.Length -gt $AccountNameMax) { return $false }
    return ($Name -match '^[A-Za-z0-9]+$')
}

function Get-ChurnAccountBase([string]$Pfx, [int]$Count) {
    # churn 组用独立账号基名（以字母结尾 ⇒ 与稳态 `<Prefix>+数字` 不重号）。
    # 后缀按 churn > ch > c 的顺序取最长的装得下的；都装不下则截断前缀后接 "c"。
    if ($Count -le 0) { return ($Pfx + "churn") }   # 不启用 churn：保持旧值，稳态行为不变
    $digits = ([string]($Count - 1)).Length
    $budget = $AccountNameMax - $digits
    foreach ($tag in @("churn", "ch", "c")) {
        if (($Pfx.Length + $tag.Length) -le $budget) { return ($Pfx + $tag) }
    }
    $keep = $budget - 1
    if ($keep -lt 0) { $keep = 0 }
    if ($keep -gt $Pfx.Length) { $keep = $Pfx.Length }
    return ($Pfx.Substring(0, $keep) + "c")
}

function Get-AccountNamePlan([string]$Pfx, [int[]]$Tiers, [int]$ChurnCount, [string]$ChurnBase) {
    $names = New-Object System.Collections.ArrayList
    foreach ($t in @($Tiers)) {
        for ($i = 0; $i -lt $t; $i++) {
            [void]$names.Add([pscustomobject]@{ role = "steady"; name = ($Pfx + [string]$i) })
        }
    }
    if ($ChurnCount -gt 0) {
        for ($i = 0; $i -lt $ChurnCount; $i++) {
            [void]$names.Add([pscustomobject]@{ role = "churn"; name = ($ChurnBase + [string]$i) })
        }
    }
    return $names
}

# P3-followup ②：文档/注释口径静态牙。返回失败清单（空 = 绿）。
# needle 一律**运行时拼接** ⇒ 钉子代码自己写的字面量不会让断言恒真（改坏必红）。
# 读文件用显式 UTF8（PS5.1 的 Get-Content 对无 BOM UTF-8 会按 ANSI 解，中文 needle 会恒假）。
function Get-AccountNameDocFailures([string]$ScriptPath, [string]$ReadmePath) {
    $fails = @()
    $scriptText = ""
    $readmeText = ""
    try { $scriptText = [System.IO.File]::ReadAllText($ScriptPath, [System.Text.Encoding]::UTF8) }
    catch { $fails += ("文档牙读脚本失败：" + $_.Exception.Message) }
    try { $readmeText = [System.IO.File]::ReadAllText($ReadmePath, [System.Text.Encoding]::UTF8) }
    catch { $fails += ("文档牙读 README 失败：" + $_.Exception.Message) }
    # 正/负 needle 拆分书写：钉代码里不出现整串 ⇒ Contains 不会因钉子自身而恒真。
    $anchorOk = "src/GameGate/Services/ClientSession.cs" + ":1092"
    $anchorBad = "src/M2Server/ClientSession.cs" + ":1092"   # 旧锚（负例，出现即红）
    $onlyLen = "只查" + "长度"
    $strictMark = "严于 " + "oracle"
    $rejectMark = "会被预检" + "拒"
    $readmeNeg = "-Prefix ab -Tiers 3 " + "-ChurnCount 32"
    $countMark = "digits=2、" + "11 字符"
    $countOld = "loadbotch99 = 12 " + "顶格"
    if (-not $scriptText.Contains($anchorOk)) { $fails += ("脚本注释缺 oracle 锚 " + $anchorOk) }
    if ($scriptText.Contains($anchorBad)) { $fails += ("脚本注释仍含旧锚 " + $anchorBad) }
    if (-not $readmeText.Contains($anchorOk)) { $fails += ("README 缺 oracle 锚 " + $anchorOk) }
    if ($readmeText.Contains($anchorBad)) { $fails += ("README 仍含旧锚 " + $anchorBad) }
    if (-not ($scriptText.Contains($onlyLen) -and $scriptText.Contains($strictMark))) { $fails += "脚本注释缺字符集口径差异（oracle 只查长度 / 本预检严于 oracle）" }
    if (-not ($readmeText.Contains($onlyLen) -and $readmeText.Contains($strictMark))) { $fails += "README 缺字符集口径差异（oracle 只查长度 / 本预检严于 oracle）" }
    if (-not $readmeText.Contains($rejectMark)) { $fails += "README 缺 -Prefix 含 -/_ 会被预检拒 的限定" }
    if (-not $readmeText.Contains($readmeNeg)) { $fails += "README 负例缺 -ChurnCount 32" }
    if (-not $scriptText.Contains($countMark)) { $fails += "Count=100 注释口径缺失（应为 digits=2、11 字符）" }
    if ($scriptText.Contains($countOld)) { $fails += "Count=100 注释仍是旧口径（12 顶格）" }
    # 次序牙（P3-followup ①）：预检执行必须在 OutDir 默认创建之前 ⇒ 红灯跑不留空 load-<ts>/。
    $preNeedle = '$churnAccountBase = ' + 'Get-ChurnAccountBase $Prefix'
    $outNeedle = 'if ($OutDir ' + '-eq "") {'
    $preIdx = $scriptText.IndexOf($preNeedle)
    $outIdx = $scriptText.IndexOf($outNeedle)
    if ($preIdx -lt 0) { $fails += "找不到预检执行点（静态牙 fail-closed）" }
    if ($outIdx -lt 0) { $fails += "找不到 OutDir 默认创建点（静态牙 fail-closed）" }
    if ($preIdx -ge 0 -and $outIdx -ge 0 -and $preIdx -gt $outIdx) { $fails += "预检执行点在 OutDir 创建之后（红灯会留空目录）" }
    return $fails
}

if ($SelfTestAccountNames) {
    $stFails = @()
    # ① 修复前命名（<Prefix>churn+序号）：loadbotchurn0=13 / …31=14 ⇒ 必红，且红在该名字上。
    $oldBase = "loadbotchurn"
    $oldPlan = Get-AccountNamePlan "loadbot" @(200) 32 $oldBase
    $oldBad = @($oldPlan | Where-Object { -not (Test-AccountNameShape $_.name) })
    if ($oldBad.Count -ne 32) { $stFails += ("旧 churn 基名应 32/32 全红，实得 " + $oldBad.Count) }
    if (@($oldBad | Where-Object { $_.name -eq "loadbotchurn0" -and $_.name.Length -eq 13 }).Count -ne 1) { $stFails += "旧名 loadbotchurn0 应为 13 字符且判红" }
    if (@($oldBad | Where-Object { $_.name -eq "loadbotchurn31" -and $_.name.Length -eq 14 }).Count -ne 1) { $stFails += "旧名 loadbotchurn31 应为 14 字符且判红" }
    # ② 默认 Prefix：新基名 loadbotch ⇒ loadbotch0(10)/loadbotch31(11) 全绿
    $newBase = Get-ChurnAccountBase "loadbot" 32
    if ($newBase -ne "loadbotch") { $stFails += ("默认前缀 churn 基名应为 loadbotch，实得 " + $newBase) }
    $newPlan = Get-AccountNamePlan "loadbot" @(200) 32 $newBase
    if (@($newPlan | Where-Object { -not (Test-AccountNameShape $_.name) }).Count -ne 0) { $stFails += "默认前缀新基名不得有越界名" }
    if (($newBase + "31").Length -gt $AccountNameMax) { $stFails += ("loadbotch31 超上限：" + ($newBase + "31").Length) }
    # ③ -Prefix ch（1d 窗用例）：chchurn0..31 ⇒ chchurn31=9
    $chBase = Get-ChurnAccountBase "ch" 32
    if ($chBase -ne "chchurn") { $stFails += ("-Prefix ch 的 churn 基名应为 chchurn，实得 " + $chBase) }
    if ((($chBase + "31").Length) -gt $AccountNameMax) { $stFails += "chchurn31 超上限" }
    # ④ ChurnCount=100（序号位数 2：最大序号 99）：loadbotch99 = 11 字符（digits=2、11 字符，≤12）
    $c100 = Get-ChurnAccountBase "loadbot" 100
    if (($c100 + "99").Length -ne 11) { $stFails += ("Count=100 应为 11 字符（digits=2），实得 " + ($c100 + "99").Length) }
    if (($c100 + "99").Length -gt $AccountNameMax) { $stFails += ("ChurnCount=100 生成名超上限：" + ($c100 + "99")) }
    $c100ch = Get-ChurnAccountBase "ch" 100
    if (($c100ch + "99").Length -gt $AccountNameMax) { $stFails += ("-Prefix ch + ChurnCount=100 生成名超上限：" + ($c100ch + "99")) }
    # ⑤ 长度边界：3 红 / 4 绿 / 12 绿 / 13 红；非法字符红
    if (Test-AccountNameShape "abc") { $stFails += "3 字符应红" }
    if (-not (Test-AccountNameShape "abcd")) { $stFails += "4 字符应绿" }
    if (-not (Test-AccountNameShape "abcdefghijkl")) { $stFails += "12 字符应绿" }
    if (Test-AccountNameShape "abcdefghijklm") { $stFails += "13 字符应红" }
    if (Test-AccountNameShape "ab-cd") { $stFails += "非法字符应红" }
    # ⑥ 稳态默认口径全绿（loadbot0..999）
    $steadyBad = @(0..999 | ForEach-Object { "loadbot" + ([string]$_) } | Where-Object { -not (Test-AccountNameShape $_) })
    if ($steadyBad.Count -ne 0) { $stFails += ("稳态默认前缀有 " + $steadyBad.Count + " 个越界名") }
    # ⑦ 文档/口径静态牙（P3-followup ②）与预检次序牙（P3-followup ①）。
    $docFails = Get-AccountNameDocFailures -ScriptPath $PSCommandPath -ReadmePath (Join-Path $PSScriptRoot "README.md")
    foreach ($df in $docFails) { $stFails += $df }
    if ($stFails.Count -gt 0) {
        $stFails | ForEach-Object { Write-Output ("  SELFTEST_ACCOUNT_NAMES FAIL: " + $_) }
        Write-Output "SELFTEST_ACCOUNT_NAMES RED"
        exit 1
    }
    Write-Output "SELFTEST_ACCOUNT_NAMES GREEN: 旧 loadbotchurn0/31(13/14) 必红；默认基名 loadbotch(≤11)、-Prefix ch 基名 chchurn(≤9)、Count=100(11 字符) 全绿；边界 3红/4绿/12绿/13红；非法字符红；稳态 loadbot0..999 全绿；文档口径/锚路径/预检次序牙全绿"
    exit 0
}

# 构建/起栈之前的 fail-fast 预检（卡 `openmir2-churn-rig-account-name-limit`）：按本次实际
# Tiers/ChurnCount/Prefix 生成全部账号名；任一越界 ⇒ 打印清单并 rc=2，零进程。
# 位置在 `$OutDir` 默认创建之前（P3-followup ①）：红灯跑不留空 `tests/loadgate/load-<ts>/`。
$churnAccountBase = Get-ChurnAccountBase $Prefix $ChurnCount
$accountPlan = Get-AccountNamePlan $Prefix $TierList $ChurnCount $churnAccountBase
$accountBad = @($accountPlan | Where-Object { -not (Test-AccountNameShape $_.name) })
$accountMaxLen = @($accountPlan | ForEach-Object { $_.name.Length } | Measure-Object -Maximum).Maximum
Write-Output ("ACCOUNT_PRECHECK prefix=" + $Prefix + " churn_base=" + $churnAccountBase + " tiers=" + ($TierList -join ",") +
              " churn_count=" + $ChurnCount + " names=" + $accountPlan.Count + " maxlen=" + $accountMaxLen +
              " limit=" + $AccountNameMin + ".." + $AccountNameMax)
if ($accountBad.Count -gt 0) {
    foreach ($b in ($accountBad | Select-Object -First 20)) {
        Write-Output ("ACCOUNT_PRECHECK_RED role=" + $b.role + " name=" + $b.name + " len=" + $b.name.Length)
    }
    Write-Output ("RED: 账号名预检失败（" + $accountBad.Count + " 个越界/非法，见上）—— oracle 帐号上限 " +
                  $AccountNameMin + "..=" + $AccountNameMax + "（C# src/GameGate/Services/ClientSession.cs:1092 / Rust game-gate/src/login.rs:131；" +
                  "字符集 [A-Za-z0-9]+ 为本装置附加、严于 oracle 只查长度）；" +
                  "未构建、未起栈、未起 bot。请缩短 -Prefix 后重跑")
    exit 2
}
Write-Output ("ACCOUNT_PRECHECK_GREEN（churn 基名=" + $churnAccountBase + "）")

if ($OutDir -eq "") {
    # 默认落在 tests/loadgate/（**可入库**：报告本身是交付物）；大日志在 .gitignore 里排除
    $OutDir = Join-Path $RepoRoot ("tests\loadgate\load-" + (Get-Date -Format "yyyyMMdd-HHmmss"))
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

# ---- 卡 openmir2-loadgate-inworld-gate-60s：进世界/栈闸门自测（无栈；合成夹具 + 纯函数 + 生产 rc）----
# 牙必须在合成夹具上跑（不得断言真实仓库/真实栈状态）。覆盖：21/500 触发、470/500 通过、
# 缺字段/空输入 unknown(fail-closed)、纯函数边界、栈闸门四态、生产退出码 rc=2。
if ($SelfTestInWorldGate) {
    $stRoot = Join-Path $OutDir "selftest-inworld-gate"
    New-Item -ItemType Directory -Force -Path $stRoot | Out-Null
    $pyReport = Join-Path $RepoRoot "tools\botload\load_report.py"
    $iwFails = @()

    function New-IwStats([string]$Path, [int]$InWorld, [bool]$Omit) {
        $zero = @(0) * 201
        $hist = @(0) * 201
        $hist[5] = 3
        $censusKeys = @(
            "recv_packet_null", "recv_packet_index", "recv_packet_other",
            "run_round_null", "run_round_index", "run_round_other",
            "run_loop_exception", "socket_handler_exception",
            "socket_recv_fault", "socket_send_fault", "socket_connect_fault",
            "metric_flush_failure", "self_report_write_failure",
            "drop_exp_writer_open_failure", "drop_exp_writer_write_failure",
            "bag_item_decode_failure", "unhandled_exception", "unobserved_task_exception",
            "internal_error_unclassified", "teardown_race")
        $rows = @()
        foreach ($t in @(1000, 2000, 3000, 60000, 361000)) {
            $r = [ordered]@{ t_ms = $t; login_ok = 500; tick_samples = 3; tick_sum_ms = 15; tick_max_ms = 5;
                             conn_lost = 0; hist = $hist; internal_errors = 0;
                             scene_null_actor_skipped = 0; scene_list_race_skipped = 0;
                             scene_index_race_skipped = 0; scene_rounds = 0 }
            $census = [ordered]@{}
            foreach ($k in $censusKeys) { $census[$k] = 0 }
            $r["error_census_schema"] = 1
            $r["error_census"] = $census
            if (-not $Omit) { $r["in_world"] = $InWorld }
            $rows += $r
        }
        [System.IO.File]::WriteAllLines($Path, @($rows | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 6 }),
            (New-Object System.Text.UTF8Encoding($false)))
    }

    function Invoke-IwReport([string]$Name, [string]$StatsPath) {
        $out = Join-Path $stRoot ($Name + "-report.json")
        & python $pyReport summarize --stats $StatsPath --count 500 --hold-sec 360 `
            --criteria "login,conn,tick,internal" --in-world-gate-pct 90 --out $out | Out-Null
        $rc = $LASTEXITCODE
        $rep = if (Test-Path $out) { Get-Content $out -Raw | ConvertFrom-Json } else { $null }
        return [pscustomobject]@{ rc = $rc; report = $rep; path = $out }
    }

    # 纯函数：pass|fail|unknown 与边界（90% of 500 = 450，ceil）
    if ((Get-InWorldGateState 21 500 90) -ne "fail") { $iwFails += "21/500 应为 fail" }
    if ((Get-InWorldGateState 470 500 90) -ne "pass") { $iwFails += "470/500 应为 pass" }
    if ((Get-InWorldGateState 450 500 90) -ne "pass") { $iwFails += "450/500(=90% 边界) 应为 pass" }
    if ((Get-InWorldGateState 449 500 90) -ne "fail") { $iwFails += "449/500 应为 fail" }
    if ((Get-InWorldGateState $null 500 90) -ne "unknown") { $iwFails += "缺 in_world 应为 unknown" }
    if ((Get-InWorldGateState 0 0 90) -ne "unknown") { $iwFails += "目标人数 0 应为 unknown" }

    # ① 21/500 ⇒ fail + 结论无效(闸门) + reason 点名读数
    $sPath = Join-Path $stRoot "iw-21.ndjson"
    New-IwStats $sPath 21 $false
    $r1 = Invoke-IwReport "iw-21" $sPath
    if ($null -eq $r1.report) { $iwFails += "21/500 未产出 report.json" }
    else {
        if ($r1.report.in_world_gate.gate -ne "fail") { $iwFails += ("21/500 gate=" + $r1.report.in_world_gate.gate) }
        if (-not ($r1.report.window.conclusion_valid -eq $false)) { $iwFails += "21/500 conclusion_valid 应为 false" }
        if ($r1.report.conclusion_prefix -ne "无效(闸门)") { $iwFails += ("21/500 prefix=" + $r1.report.conclusion_prefix) }
        if (-not ([string]$r1.report.in_world_gate.reason).Contains("in_world=21/500")) { $iwFails += "21/500 reason 未点名读数" }
        if ($r1.report.in_world_gate.peak -ne 21 -or $r1.report.in_world_gate.steady -ne 21) { $iwFails += "21/500 峰值/稳态读数错" }
        $rf1 = $r1.report.required_fields
        if ($rf1.in_world_peak -ne 21 -or $rf1.in_world_steady -ne 21 -or $rf1.in_world_gate -ne "fail") {
            $iwFails += ("required_fields 未接 in_world 三项：peak=" + $rf1.in_world_peak + " steady=" + $rf1.in_world_steady + " gate=" + $rf1.in_world_gate)
        }
    }
    # ② 470/500 ⇒ pass 且结论可用（窗口 360s 也满足）
    $sPath2 = Join-Path $stRoot "iw-470.ndjson"
    New-IwStats $sPath2 470 $false
    $r2 = Invoke-IwReport "iw-470" $sPath2
    if ($null -eq $r2.report) { $iwFails += "470/500 未产出 report.json" }
    else {
        if ($r2.report.in_world_gate.gate -ne "pass") { $iwFails += ("470/500 gate=" + $r2.report.in_world_gate.gate) }
        if (-not ($r2.report.window.conclusion_valid -eq $true)) { $iwFails += "470/500 conclusion_valid 应为 true" }
        if ($r2.report.conclusion_prefix -ne "") { $iwFails += ("470/500 prefix 应为空，实得 " + $r2.report.conclusion_prefix) }
    }
    # ③ 缺 in_world 字段 ⇒ unknown（fail-closed，不得当作通过）
    $sPath3 = Join-Path $stRoot "iw-missing.ndjson"
    New-IwStats $sPath3 0 $true
    $r3 = Invoke-IwReport "iw-missing" $sPath3
    if ($null -eq $r3.report) { $iwFails += "缺字段未产出 report.json" }
    else {
        if ($r3.report.in_world_gate.gate -ne "unknown") { $iwFails += ("缺字段 gate=" + $r3.report.in_world_gate.gate) }
        if (-not ($r3.report.window.conclusion_valid -eq $false)) { $iwFails += "缺字段 conclusion_valid 应为 false" }
    }
    # ④ 空输入 ⇒ unknown，且不得误判 pass
    $sPath4 = Join-Path $stRoot "iw-empty.ndjson"
    [System.IO.File]::WriteAllText($sPath4, "", (New-Object System.Text.UTF8Encoding($false)))
    $r4 = Invoke-IwReport "iw-empty" $sPath4
    if ($null -ne $r4.report) {
        if ($r4.report.in_world_gate.gate -eq "pass") { $iwFails += "空输入不得判 pass" }
        if ($r4.report.in_world_gate.gate -ne "unknown") { $iwFails += ("空输入 gate=" + $r4.report.in_world_gate.gate) }
    }
    # ⑤ 栈闸门：真实 C# 进程名/路径判定（review f48e35dc P0）+ 日志面
    if (-not (Test-CSharpGameSrvName "GameSrv" "")) { $iwFails += "进程名 GameSrv（部署真实名）必须判 C#" }
    if (-not (Test-CSharpGameSrvName "GameSvr" "")) { $iwFails += "兼容旧字面 GameSvr 必须判 C#" }
    if (Test-CSharpGameSrvName "game-svr" "") { $iwFails += "Rust game-svr 不得判 C#" }
    if (Test-CSharpGameSrvName "DBSrv" "E:\MirServer\DBServer\DBSrv.exe") { $iwFails += "DBSrv 不得判 C#" }
    if (-not (Test-CSharpGameSrvName "anything" "E:\MirServer\M2GameSvr\GameSrv.exe")) { $iwFails += "路径含 M2GameSvr 必须判 C#" }
    $logGood = Join-Path $stRoot "stack-good.log"
    $logBad = Join-Path $stRoot "stack-bad.log"
    $logCsharp = Join-Path $stRoot "stack-csharp.log"
    [System.IO.File]::WriteAllText($logGood, "START login-svr`nSTART game-svr`n", (New-Object System.Text.UTF8Encoding($false)))
    [System.IO.File]::WriteAllText($logBad, "START login-svr`n", (New-Object System.Text.UTF8Encoding($false)))
    [System.IO.File]::WriteAllText($logCsharp, "START login-svr`nC:\MirServer\M2GameSvr\GameSrv.exe`n", (New-Object System.Text.UTF8Encoding($false)))
    if (-not (Get-StackGateResult $false $logGood).ok) { $iwFails += "Rust 栈 + 日志含 START game-svr 应 ok" }
    if ((Get-StackGateResult $false $logBad).reason -ne "not_rust_stack") { $iwFails += "日志缺 START game-svr 应 fail" }
    if ((Get-StackGateResult $false $logCsharp).reason -ne "not_rust_stack") { $iwFails += "日志出现 GameSrv.exe 应 fail" }
    if ((Get-StackGateResult $true $logGood).reason -ne "csharp_gamesvr") { $iwFails += "C# GameSrv 在跑应 fail" }
    if ((Get-StackGateResult $false "").ok -ne $true) { $iwFails += "不读日志且无 C# GameSrv 应 ok" }
    if ((Get-StackGateResult $false (Join-Path $stRoot "nope.log")).reason -ne "start_log_missing") { $iwFails += "显式给的日志缺失应 fail" }
    # ⑤b 闸门时刻：自动按 ~5/s 斜坡 + 30s 余量；显式/关闭；hold 不足要能识别 NOT-APPLICABLE
    if ((Get-InWorldGateCheckSec 0 500) -ne 130) { $iwFails += ("500 档自动闸门秒应为 130，实得 " + (Get-InWorldGateCheckSec 0 500)) }
    if ((Get-InWorldGateCheckSec 0 1000) -ne 230) { $iwFails += "1000 档自动闸门秒应为 230" }
    if ((Get-InWorldGateCheckSec 0 200) -ne 70) { $iwFails += "200 档自动闸门秒应为 70" }
    if ((Get-InWorldGateCheckSec 60 500) -ne 60) { $iwFails += "显式 60 应原样返回" }
    if ($null -ne (Get-InWorldGateCheckSec -1 500)) { $iwFails += "负数应显式关闭（null）" }
    if (-not (130 -gt 60)) { $iwFails += "500 档 hold=60 时闸门应 NOT-APPLICABLE（130>60）" }
    # ⑥ 生产退出码：闸门未过走最终退出路径 ⇒ rc=2（不是 1）
    $scriptPath = $PSCommandPath
    & powershell -NoProfile -ExecutionPolicy Bypass -File $scriptPath -SelfTestProductionRc in_world_gate -OutDir $OutDir | Out-Null
    $rcGate = $LASTEXITCODE
    if ($rcGate -ne 2) { $iwFails += ("production in_world_gate rc=" + $rcGate + " want 2") }

    if ($iwFails.Count -gt 0) {
        Write-Output ("SELFTEST_INWORLD_GATE RED: " + ($iwFails -join "；"))
        exit 1
    }
    Write-Output ("SELFTEST_INWORLD_GATE GREEN: 纯函数边界 449/450 + 21/500 fail(无效闸门) + 470/500 pass + " +
                  "缺字段/空输入 unknown(fail-closed) + 栈闸门（GameSrv/M2GameSvr/game-svr 判定 + 日志含 GameSrv.exe 拒绝）" +
                  " + 自动闸门秒 200/500/1000=70/130/230 + 生产 rc=2")
    exit 0
}

# ---- A3（2026-11-15）判据红检：不启动任何服务，伪造 OOM/NRE/退出码，走真实 load_report CLI ----
# 目的：证明「注入一次 OOM/NRE 路径（或伪造日志/退出码）⇒ 判据必红；正常跑不变绿」。
# 放在构建/起进程之前 —— 本模式不需要 BotSrv、不需要栈、不需要窗口。
if ($SelfTestCriteria) {
    $stRoot = Join-Path $OutDir "selftest-criteria"
    New-Item -ItemType Directory -Force -Path $stRoot | Out-Null
    $pyReport = Join-Path $RepoRoot "tools\botload\load_report.py"
    $stFails = @()

    function New-FakeStats([string]$Path, [int]$InternalErrors, [bool]$OmitInternalField,
                           [bool]$OmitCensus = $false, [string]$CensusKey = "recv_packet_null",
                           [int]$CensusValue = -1, [string]$ExtraCensusKey = "",
                           [string]$DropOperationalKey = "",
                           [int]$SceneNull = 0, [int]$SceneRounds = 1000,
                           [bool]$OmitSceneRounds = $false, [int]$SceneList = 0,
                           [int]$SceneIndex = 0) {
        $zero = @(0) * 201
        $hist = @(0) * 201
        $hist[5] = 3
        # 卡 openmir2-botsrv-recv-thread-nre：错误类别普查（与 load_report.py / BotErrorCensus.cs 同集）。
        $censusKeys = @(
            "recv_packet_null", "recv_packet_index", "recv_packet_other",
            "run_round_null", "run_round_index", "run_round_other",
            "run_loop_exception", "socket_handler_exception",
            "socket_recv_fault", "socket_send_fault", "socket_connect_fault",
            "metric_flush_failure", "self_report_write_failure",
            "drop_exp_writer_open_failure", "drop_exp_writer_write_failure",
            "bag_item_decode_failure", "unhandled_exception", "unobserved_task_exception",
            "internal_error_unclassified", "teardown_race")
        $census = [ordered]@{}
        foreach ($k in $censusKeys) { $census[$k] = 0 }
        # 默认把「未分类总数」映射到 recv_packet_null，保证 internal_errors == Σ(feeds_internal)；
        # 用例可用 -CensusKey/-CensusValue 覆盖（如 operational 的 teardown_race、非 internal 的 metric_flush）。
        $cv = if ($CensusValue -ge 0) { $CensusValue } else { $InternalErrors }
        if ($census.Contains($CensusKey)) { $census[$CensusKey] = $cv }
        if ($ExtraCensusKey -ne "") { $census[$ExtraCensusKey] = 0 }
        $opKeys = @(
            "conn_refused", "conn_lost", "conn_err_refused", "conn_err_reset", "conn_err_timeout",
            "conn_err_other", "login_send_failed", "login_send_closed", "register_send_closed",
            "partial_frames", "chunks_without_hash", "ident_overflow", "logon_misdelivered",
            "in_world_suppressed", "autoplay_pre_world", "autoplay_skipped_pre_world")
        $rows = @(
            [ordered]@{ t_ms = 1000; login_ok = 0; tick_samples = 0; tick_sum_ms = 0; tick_max_ms = 0; conn_lost = 0; hist = $zero; scene_null_actor_skipped = 0; scene_list_race_skipped = 0; scene_index_race_skipped = 0; scene_rounds = 0 },
            [ordered]@{ t_ms = 2000; login_ok = 3; tick_samples = 0; tick_sum_ms = 0; tick_max_ms = 0; conn_lost = 0; hist = $zero; scene_null_actor_skipped = 0; scene_list_race_skipped = 0; scene_index_race_skipped = 0; scene_rounds = 0 },
            [ordered]@{ t_ms = 5000; login_ok = 3; tick_samples = 3; tick_sum_ms = 15; tick_max_ms = 5; conn_lost = 0; hist = $hist; scene_null_actor_skipped = $SceneNull; scene_list_race_skipped = $SceneList; scene_index_race_skipped = $SceneIndex; scene_rounds = $SceneRounds }
        )
        if ($OmitSceneRounds) { $rows[2].Remove("scene_rounds") }
        foreach ($row in $rows) {
            foreach ($k in $opKeys) {
                if ($k -ne $DropOperationalKey) { $row[$k] = 0 }
            }
            if ($DropOperationalKey -ne "" -and $row.Contains($DropOperationalKey)) {
                $row.Remove($DropOperationalKey)
            }
            if (-not $OmitCensus) {
                $row["error_census_schema"] = 1
                $row["error_census"] = $census
            }
        }
        if (-not $OmitInternalField) {
            $rows[0]["internal_errors"] = 0
            $rows[1]["internal_errors"] = 0
            $rows[2]["internal_errors"] = $InternalErrors
        }
        $lines = @($rows | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 6 })
        [System.IO.File]::WriteAllLines($Path, $lines, (New-Object System.Text.UTF8Encoding($false)))
    }

    function Invoke-FakeReport([string]$Name, [int]$InternalErrors, [string]$ErrLogText, $Runtime, [string]$BotsLogText, [bool]$OmitInternalField, [string]$AllowlistPath = "",
                               [bool]$OmitCensus = $false, [string]$CensusKey = "recv_packet_null",
                               [int]$CensusValue = -1, [string]$ExtraCensusKey = "",
                               [string]$DropOperationalKey = "",
                               [int]$SceneNull = 0, [int]$SceneRounds = 1000,
                               [bool]$OmitSceneRounds = $false, [int]$SceneList = 0,
                               [int]$SceneIndex = 0) {
        $d = Join-Path $stRoot $Name
        New-Item -ItemType Directory -Force -Path $d | Out-Null
        New-FakeStats (Join-Path $d "load_stats.ndjson") $InternalErrors $OmitInternalField $OmitCensus $CensusKey $CensusValue $ExtraCensusKey $DropOperationalKey $SceneNull $SceneRounds $OmitSceneRounds $SceneList $SceneIndex
        [System.IO.File]::WriteAllText((Join-Path $d "bots.err.log"), $ErrLogText, (New-Object System.Text.UTF8Encoding($false)))
        [System.IO.File]::WriteAllText((Join-Path $d "bots.log"), $BotsLogText, (New-Object System.Text.UTF8Encoding($false)))
        $rtPath = Join-Path $d "bots_runtime.json"
        [System.IO.File]::WriteAllText($rtPath, ($Runtime | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))
        $outPath = Join-Path $d "report.json"
        $alArgs = @()
        if ($AllowlistPath -ne "") { $alArgs = @("--allowlist", $AllowlistPath) }
        & python $pyReport summarize --stats (Join-Path $d "load_stats.ndjson") --count 3 `
            --hold-sec 360 --criteria "login,conn,tick,internal" `
            --bots-log (Join-Path $d "bots.log") --bots-runtime $rtPath @alArgs --out $outPath | Out-Null
        $rc = $LASTEXITCODE
        $rep = $null
        if (Test-Path $outPath) { $rep = Get-Content $outPath -Raw | ConvertFrom-Json }
        return [pscustomobject]@{ rc = $rc; report = $rep; dir = $d }
    }

    $cleanRuntime = [ordered]@{ self_exited = $false; stopped_by_gate = $true; exit_code = $null; err_log_oom = $false; err_log_oom_lines = @(); app_error_events = @() }
    $oomRuntime = [ordered]@{ self_exited = $false; stopped_by_gate = $true; exit_code = $null; err_log_oom = $true; err_log_oom_lines = @("Out of memory."); app_error_events = @() }
    $exitRuntime = [ordered]@{ self_exited = $true; stopped_by_gate = $false; exit_code = 5; exit_code_hex = "0x00000005"; err_log_oom = $false; err_log_oom_lines = @(); app_error_events = @() }
    $nreLog = "02:00:00.000 [WRN] 假人[loadbot1]异常被兜住[1]：System.NullReferenceException: Object reference not set`n" +
              "   at BotSrv.Scenes.Scene.PlayScene.BeginScene()`n"

    # 1) 干净对照：必须仍是 GREEN（注入不能把正常轮次翻红）
    $r = Invoke-FakeReport "clean" 0 "" $cleanRuntime ""
    if ($r.rc -ne 0 -or $r.report.verdict -ne "GREEN") {
        $stFails += ("clean 对照应 rc=0/GREEN，实得 rc=" + $r.rc + " verdict=" + $r.report.verdict + " fails=" + (($r.report.fails) -join ";"))
    }
    # 2) 伪造 OOM：必须 RED，且 fails 里点名 Out of memory
    $r = Invoke-FakeReport "oom" 0 "Out of memory.`n" $oomRuntime $nreLog
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "Out of memory")) {
        $stFails += ("OOM 伪注入必须 RED 且点名 Out of memory，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 3) 伪造 NRE（internal_errors=5 + 堆栈）：必须 RED，且打印 top 类型
    $r = Invoke-FakeReport "nre" 5 "" $cleanRuntime $nreLog
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "internal_errors 5") -or
        -not (@($r.report.internal_error_diag.types)[0].type -eq "System.NullReferenceException")) {
        $stFails += ("NRE 伪注入必须 RED 且点名 internal_errors/top 类型，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 4) 伪造非 0 退出：必须 RED
    $r = Invoke-FakeReport "exit5" 0 "" $exitRuntime ""
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "非 0 退出")) {
        $stFails += ("伪造非 0 退出必须 RED，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 5) 缺 internal_errors 字段：必须 fail-closed RED
    $r = Invoke-FakeReport "missing-field" 0 "" $cleanRuntime "" $true
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "缺 internal_errors")) {
        $stFails += ("缺 internal_errors 字段必须 fail-closed RED，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 6) A1 逃生口（总监 2026-11-15 追加）：白名单 ≤max 不红但报告列出；超 max/未列入/缺文件/条目非法 ⇒ RED
    $nreLog2 = $nreLog +
        "02:00:01.000 [WRN] 假人[loadbot2]异常被兜住[2]：System.NullReferenceException: Object reference not set`n" +
        "   at BotSrv.Scenes.Scene.PlayScene.BeginScene()`n"
    $oomLog2 = "02:00:01.000 [WRN] 假人[loadbot3]异常被兜住[1]：System.OutOfMemoryException: boom`n" +
               "02:00:01.100 [WRN] 假人[loadbot4]异常被兜住[2]：System.OutOfMemoryException: boom`n"
    $alPath = Join-Path $stRoot "allowlist-nre.json"
    $alDoc = [ordered]@{
        version = 1
        entries = @([ordered]@{
            id = "nre-known"; category = "System.NullReferenceException";
            message_pattern = "Object reference not set"; max = 2;
            reason = "selftest：已知无害"; owner = "selftest"; review_ref = "selftest" })
    }
    [System.IO.File]::WriteAllText($alPath, ($alDoc | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))
    $alBadPath = Join-Path $stRoot "allowlist-bad.json"
    [System.IO.File]::WriteAllText($alBadPath,
        '{"entries":[{"id":"bad","category":"X","message_pattern":"","max":1,"reason":"r","owner":"o","review_ref":"x"}]}',
        (New-Object System.Text.UTF8Encoding($false)))
    # 6a) 白名单内 ≤max ⇒ GREEN，且报告列出 类别/次数/上限
    $r = Invoke-FakeReport "allow-ok" 2 "" $cleanRuntime $nreLog2 $false $alPath
    $m = @($r.report.internal_error_allowlist.matched)
    if ($r.rc -ne 0 -or $r.report.verdict -ne "GREEN" -or $m.Count -lt 1 -or
        $m[0].type -ne "System.NullReferenceException" -or $m[0].max -ne 2 -or $m[0].count -ne 2) {
        $stFails += ("白名单内 2/2 应 GREEN 且列出 类别/次数/上限，实得 rc=" + $r.rc +
                     " verdict=" + $r.report.verdict + " matched=" + ($m | ConvertTo-Json -Compress))
    }
    # 6b) 白名单内 >max ⇒ RED
    $r = Invoke-FakeReport "allow-over" 5 "" $cleanRuntime $nreLog2 $false $alPath
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "白名单预算 2")) {
        $stFails += ("白名单内 5>max 2 必须 RED，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 6c) 未列入的类别 ⇒ RED（即使别的类别预算很大）
    $r = Invoke-FakeReport "allow-unlisted" 2 "" $cleanRuntime $oomLog2 $false $alPath
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "未列入白名单")) {
        $stFails += ("未列入白名单的类别必须 RED，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 6d) 白名单缺文件/为空 ⇒ 容忍度 0（available=false / budget=0 / 2 次也 RED）
    $r = Invoke-FakeReport "allow-missing" 2 "" $cleanRuntime $nreLog2 $false (Join-Path $stRoot "no-such-allowlist.json")
    $alMiss = $r.report.internal_error_allowlist
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "未列入白名单") -or
        $alMiss.available -ne $false -or $alMiss.budget -ne 0) {
        $stFails += ("白名单缺文件 ⇒ 容忍度 0（available=false/budget=0/2 次也 RED），实得 rc=" + $r.rc +
                     " available=" + $alMiss.available + " budget=" + $alMiss.budget +
                     " fails=" + (($r.report.fails) -join ";"))
    }
    # 6e) 条目非法（空 message_pattern）⇒ 不生效 + 报告 valid=false
    $r = Invoke-FakeReport "allow-invalid" 2 "" $cleanRuntime $nreLog2 $false $alBadPath
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or $r.report.internal_error_allowlist.valid -ne $false) {
        $stFails += ("白名单条目非法 ⇒ 不生效且 RED，实得 rc=" + $r.rc +
                     " valid=" + $r.report.internal_error_allowlist.valid)
    }

    # 7) 卡 openmir2-botsrv-recv-thread-nre：错误类别普查走真实 CLI 的四颗牙。
    # 7a) 缺 error_census ⇒ fail-closed（即使 internal_errors=0）
    $r = Invoke-FakeReport "census-missing" 0 "" $cleanRuntime "" $false "" $true
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "缺 error_census")) {
        $stFails += ("缺 error_census 必须 fail-closed RED，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 7b) 非 feeds_internal 的 fault 类别非 0 且 internal_errors=0 ⇒ RED 且点名类别
    $r = Invoke-FakeReport "census-nonzero" 0 "" $cleanRuntime "" $false "" $false "metric_flush_failure" 1
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "metric_flush_failure=1")) {
        $stFails += ("census 类别 metric_flush_failure=1 必须 RED 且点名，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 7c) 未登记类别（枚举漂移）⇒ RED
    $r = Invoke-FakeReport "census-extra" 0 "" $cleanRuntime "" $false "" $false "recv_packet_null" 0 "brand_new_fault"
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "未登记类别")) {
        $stFails += ("census 多出未登记类别必须 RED，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 7d) 既有事件计数缺失 ⇒ RED（枚举不完整）
    $r = Invoke-FakeReport "census-op-missing" 0 "" $cleanRuntime "" $false "" $false "recv_packet_null" -1 "" "conn_lost"
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or -not (@($r.report.fails) -join ";" -match "缺既有事件计数 conn_lost")) {
        $stFails += ("缺既有事件计数 conn_lost 必须 RED，实得 rc=" + $r.rc + " fails=" + (($r.report.fails) -join ";"))
    }
    # 7e) operational 类别（teardown_race）非 0 不得翻红，但必须在报告逐类列出
    $r = Invoke-FakeReport "census-operational" 0 "" $cleanRuntime "" $false "" $false "teardown_race" 5
    $opRow = @($r.report.error_census.categories | Where-Object { $_.category -eq "teardown_race" })
    if ($r.rc -ne 0 -or $r.report.verdict -ne "GREEN" -or $opRow.Count -ne 1 -or $opRow[0].count -ne 5) {
        $stFails += ("operational teardown_race=5 应 GREEN 且报告列出计数，实得 rc=" + $r.rc +
                     " verdict=" + $r.report.verdict + " row=" + ($opRow | ConvertTo-Json -Compress))
    }

    # 7f) 父卡 scene_null：0 也必须在 required_fields 显式列出；超过 0.5% 无解释 ⇒ RED；
    #     缺 scene_rounds（分母）⇒ RED；list/index 非 0 ⇒ RED。
    $r = Invoke-FakeReport "scene-null-zero" 0 "" $cleanRuntime "" $false "" -SceneNull 0 -SceneRounds 1000
    if ($r.rc -ne 0 -or $r.report.verdict -ne "GREEN" -or
        $r.report.required_fields.scene_null_actor_skipped -ne 0 -or
        $r.report.required_fields.scene_null_skip_status -notin @("within_upper_bound", "no_rounds")) {
        $stFails += ("scene_null=0 必须 GREEN 且 required_fields 显式列出（0 也列），实得 rc=" + $r.rc +
                     " field=" + $r.report.required_fields.scene_null_actor_skipped +
                     " status=" + $r.report.required_fields.scene_null_skip_status)
    }
    $r = Invoke-FakeReport "scene-null-over" 0 "" $cleanRuntime "" $false "" -SceneNull 10 -SceneRounds 1000
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or
        -not (@($r.report.fails) -join ";" -match "scene_null_actor_skipped 稳态占比")) {
        $stFails += ("scene_null 1% ≥ 0.5% 无解释必须 RED，实得 rc=" + $r.rc +
                     " fails=" + (($r.report.fails) -join ";"))
    }
    $r = Invoke-FakeReport "scene-rounds-missing" 0 "" $cleanRuntime "" $false "" -OmitSceneRounds $true
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or
        -not (@($r.report.fails) -join ";" -match "缺 scene 计数 scene_rounds")) {
        $stFails += ("缺 scene_rounds（上界分母）必须 RED，实得 rc=" + $r.rc +
                     " fails=" + (($r.report.fails) -join ";"))
    }
    $r = Invoke-FakeReport "scene-list-nonzero" 0 "" $cleanRuntime "" $false "" -SceneList 1
    if ($r.rc -ne 1 -or $r.report.verdict -ne "RED" -or
        -not (@($r.report.fails) -join ";" -match "scene_list_race_skipped=1")) {
        $stFails += ("scene_list_race_skipped=1 必须 RED，实得 rc=" + $r.rc +
                     " fails=" + (($r.report.fails) -join ";"))
    }

    if ($stFails.Count -gt 0) {
        Write-Output ("SELFTEST_CRITERIA RED: " + ($stFails -join "；"))
        exit 1
    }
    Write-Output "SELFTEST_CRITERIA CLI 注入通过（OOM/NRE/退出码/缺字段/白名单 4 牙/错误类别普查 5 牙/scene_null 4 牙/干净对照）；继续测 Get-BotSrvRuntime 取证"
}

# ---- 卡 openmir2-loadgate-oracle-stack-mode：oracle 臂自测（无栈；合成夹具；两向 + 负例表）----
if ($SelfTestStackKind) {
    $skFails = @()
    $skPass = 0
    function Assert-Sk([bool]$Cond, [string]$Name, [string]$Detail) {
        if ($Cond) { $script:skPass++; Write-Output ("SELFTEST_STACK_KIND PASS " + $Name) }
        else { $script:skFails += ($Name + " :: " + $Detail) }
    }
    # 进程名判定（两族互斥）
    Assert-Sk (Test-CSharpGameSrvName "GameSrv" "E:\x\GameSrv.exe") "csharp-name-GameSrv" "GameSrv 应判 C#"
    Assert-Sk (Test-CSharpGameSrvName "GameSvr" "") "csharp-name-GameSvr" "GameSvr 字面应判 C#"
    Assert-Sk (Test-CSharpGameSrvName "x" "D:\M2GameSvr\x.exe") "csharp-path-M2GameSvr" "路径含 M2GameSvr 应判 C#"
    Assert-Sk (-not (Test-CSharpGameSrvName "game-svr" "")) "csharp-not-rust" "game-svr 不得判 C#"
    Assert-Sk (Test-RustGameSrvName "game-svr") "rust-name" "game-svr 应判 Rust"
    Assert-Sk (Test-RustGameSrvName "game-svr.exe") "rust-name-exe" "game-svr.exe 应判 Rust"
    Assert-Sk (-not (Test-RustGameSrvName "GameSrv")) "rust-not-csharp" "GameSrv 不得判 Rust"

    # 生产根 / 端口属主（纯函数）
    Assert-Sk (Test-ProductionStackRoot "E:\MirServer") "prod-root-exact" "E:\MirServer 应拒"
    Assert-Sk (Test-ProductionStackRoot "E:\MirServer\M2GameSvr") "prod-root-child" "生产子树应拒"
    Assert-Sk (-not (Test-ProductionStackRoot "E:\tmp\conformance\csharp-root")) "prod-root-private" "私根应放行"
    Assert-Sk (Test-ProductionStackRoot "") "prod-root-empty" "空根应拒（fail-closed）"
    Assert-Sk (Test-PortOwnerUnderRoot "E:\tmp\conformance\csharp-root\LoginGate\LoginGate.exe" "E:\tmp\conformance\csharp-root") "owner-under" "根内属主应放行"
    Assert-Sk (-not (Test-PortOwnerUnderRoot "E:\MirServer\LoginGate\LoginGate.exe" "E:\tmp\conformance\csharp-root")) "owner-outside" "根外属主应拒"
    Assert-Sk (-not (Test-PortOwnerUnderRoot "" "E:\tmp\conformance\csharp-root")) "owner-empty" "取不到属主应拒（fail-closed）"

    # 判定表：rust 臂（回归 :696 语义 —— 有 C# 必须 fail csharp_gamesvr）
    $g = Get-StackKindGateResult -Kind "rust" -CSharpPresent $true -RustPresent $false -Root "" -PortOwnerExe "" -StartLogPath ""
    Assert-Sk ((-not $g.ok) -and $g.reason -eq "csharp_gamesvr") "rust-csharp-fails" ("rust+C# 应 csharp_gamesvr，实得 " + $g.reason)
    $g = Get-StackKindGateResult -Kind "rust" -CSharpPresent $false -RustPresent $true -Root "" -PortOwnerExe "" -StartLogPath ""
    Assert-Sk ($g.ok) "rust-clean-ok" ("rust 无 C# 应 ok，实得 " + $g.reason)
    $g = Get-StackKindGateResult -Kind "rust" -CSharpPresent $false -RustPresent $true -Root "" -PortOwnerExe "" -StartLogPath "E:\nope\x.log"
    Assert-Sk ($g.reason -eq "start_log_missing") "rust-log-missing" ("缺日志应 start_log_missing，实得 " + $g.reason)

    # 判定表：oracle 臂（新增六支）
    $g = Get-StackKindGateResult -Kind "oracle" -CSharpPresent $false -RustPresent $false -Root "E:\tmp\c" -PortOwnerExe "E:\tmp\c\a.exe" -StartLogPath ""
    Assert-Sk ($g.reason -eq "oracle_gamesvr_absent") "oracle-absent" ("无 C# 应 oracle_gamesvr_absent，实得 " + $g.reason)
    $g = Get-StackKindGateResult -Kind "oracle" -CSharpPresent $true -RustPresent $true -Root "E:\tmp\c" -PortOwnerExe "E:\tmp\c\a.exe" -StartLogPath ""
    Assert-Sk ($g.reason -eq "both_stacks") "oracle-both" ("两栈同存应 both_stacks，实得 " + $g.reason)
    $g = Get-StackKindGateResult -Kind "oracle" -CSharpPresent $true -RustPresent $false -Root "" -PortOwnerExe "E:\tmp\c\a.exe" -StartLogPath ""
    Assert-Sk ($g.reason -eq "oracle_root_missing") "oracle-root-missing" ("空根应 oracle_root_missing，实得 " + $g.reason)
    $g = Get-StackKindGateResult -Kind "oracle" -CSharpPresent $true -RustPresent $false -Root "E:\MirServer" -PortOwnerExe "E:\MirServer\a.exe" -StartLogPath ""
    Assert-Sk ($g.reason -eq "production_root_refused") "oracle-prod-refused" ("生产根应 production_root_refused，实得 " + $g.reason)
    $g = Get-StackKindGateResult -Kind "oracle" -CSharpPresent $true -RustPresent $false -Root "E:\tmp\c" -PortOwnerExe "E:\MirServer\a.exe" -StartLogPath ""
    Assert-Sk ($g.reason -eq "port_owner_root_mismatch") "oracle-owner-mismatch" ("根外属主应 port_owner_root_mismatch，实得 " + $g.reason)
    $g = Get-StackKindGateResult -Kind "oracle" -CSharpPresent $true -RustPresent $false -Root "E:\tmp\c" -PortOwnerExe "E:\tmp\c\a.exe" -StartLogPath ""
    Assert-Sk ($g.ok) "oracle-all-pass-ok" ("全过应 ok，实得 " + $g.reason)

    # Stop 命令行契约（P2-1）：构造自定义 StackRoot ⇒ argv 必须含 -Stop 且 -Root <StackRoot>；
    # 变异牙：删掉 -Root 对 ⇒ 契约检查必须 $false（红的形状与生产不一致即红）。
    $stopRoot = "E:/tmp/custom-csharp-root"
    $stopArgv = Get-OracleStopArgv -Script "E:/r/tools/window/start-csharp.ps1" -Root $stopRoot
    Assert-Sk (Test-OracleStopArgvComplete $stopArgv $stopRoot) "oracle-stop-root-passed" ("stop argv 应含 -Root " + $stopRoot + "，实得 " + ($stopArgv -join " "))
    $stopArgvNoRoot = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "E:/r/tools/window/start-csharp.ps1", '-Stop')
    Assert-Sk (-not (Test-OracleStopArgvComplete $stopArgvNoRoot $stopRoot)) "oracle-stop-root-missing-red" "删掉 -Root ⇒ 契约检查必须 false"
    $stopArgvWrongRoot = @('-NoProfile', '-File', "s", '-Stop', '-Root', "E:/other")
    Assert-Sk (-not (Test-OracleStopArgvComplete $stopArgvWrongRoot $stopRoot)) "oracle-stop-root-mismatch-red" "Root 值不符 ⇒ 契约检查必须 false"

    # 认证资格标注（两向）：rust=true / oracle=false
    Assert-Sk ((Get-CertificationEligible "rust") -eq $true) "cert-eligible-rust" "rust 应 eligible"
    Assert-Sk ((Get-CertificationEligible "oracle") -eq $false) "cert-not-eligible-oracle" "oracle 应恒 false"
    # 注入模拟：oracle 汇总对象必须带 certification_eligible=false
    $simSummary = @{ stack_kind = "oracle"; certification_eligible = (Get-CertificationEligible "oracle") }
    Assert-Sk ($simSummary.certification_eligible -eq $false) "oracle-summary-marked" "oracle summary 应标 false"

    if ($skFails.Count -gt 0) {
        Write-Output ("SELFTEST_STACK_KIND RED (" + $skFails.Count + " failed)：")
        foreach ($f in $skFails) { Write-Output ("  - " + $f) }
        exit 1
    }
    Write-Output ("SELFTEST_STACK_KIND GREEN（" + $script:skPass + " 牙全过：进程名互斥 / 生产根与端口属主 / rust 回归四型 / oracle 判定表六支 / 认证标注两向；变异任一分支 ⇒ 对应断言必红）")
    exit 0
}

# ---- 卡 openmir2-loadgate-stacklog-silent-read-catch：运行中日志读取自测（无栈；持写句柄/拒绝共享/缺行）----
if ($SelfTestStackLogRead) {
    $script:slFails = @()
    $script:slPass = 0
    function Assert-Sl([bool]$Cond, [string]$Name, [string]$Detail) {
        if ($Cond) { $script:slPass++; Write-Output ("SELFTEST_STACKLOG PASS " + $Name) }
        else { $script:slFails += ($Name + " :: " + $Detail) }
    }
    $slDir = Join-Path ([System.IO.Path]::GetTempPath()) ("loadgate-stacklog-" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $slDir | Out-Null
    try {
        # 场景 A（wF-01 现场形状）：栈活着，启动器/ExitWatcher 持写句柄（access=Write, share=Read）。
        # 旧实现 [IO.File]::ReadAllText 以 share=Read 打开 ⇒ 共享冲突 IOException 被静默吞 ⇒ 假红 not_rust_stack。
        $live = Join-Path $slDir "game-svr.out.log"
        [System.IO.File]::WriteAllText($live, "boot`r`nSTART game-svr pid=4242`r`nready`r`n")
        $hold = [System.IO.File]::Open($live, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Write, [System.IO.FileShare]::Read)
        try {
            $oldThrew = $false
            try { [void][System.IO.File]::ReadAllText($live) } catch { $oldThrew = $true }
            Assert-Sl $oldThrew "old-read-throws" ("持 FileShare.Read 写句柄时 ReadAllText 必须抛（旧实现假红来源），实得 threw=" + $oldThrew)
            $newTxt = ""
            $newThrew = $false
            try { $newTxt = Read-SharedLogText $live } catch { $newThrew = $true }
            Assert-Sl ((-not $newThrew) -and ($newTxt -match "START\s+game-svr")) "new-read-passes" ("FileShare.ReadWrite 读必须成功且含 START game-svr，实得 threw=" + $newThrew)
            $g = Get-StackGateResult -CSharpGameSrvPresent $false -StartLogPath $live
            Assert-Sl ($g.ok) "live-log-rust-ok" ("运行中日志必须判 rust ok，实得 " + $g.reason + " / " + $g.detail)
        } finally { $hold.Dispose() }

        # 场景 B：拒绝共享（FileShare.None）——新读也打不开，必须把异常类型+路径写进 detail 再判 not_rust_stack（不得静默过）。
        $denied = Join-Path $slDir "denied.log"
        [System.IO.File]::WriteAllText($denied, "START game-svr`r`n")
        $holdNone = [System.IO.File]::Open($denied, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
        try {
            $g = Get-StackGateResult -CSharpGameSrvPresent $false -StartLogPath $denied
            Assert-Sl ((-not $g.ok) -and $g.reason -eq "not_rust_stack") "denied-share-red" ("拒绝共享应 not_rust_stack，实得 " + $g.reason)
            Assert-Sl (($g.detail -match "IOException") -and $g.detail.Contains($denied)) "denied-detail-has-type-path" ("detail 必须含异常类型与路径，实得 " + $g.detail)
        } finally { $holdNone.Dispose() }

        # 场景 C（回归）：真缺 START 行 ⇒ not_rust_stack。
        $noStart = Join-Path $slDir "nostart.log"
        [System.IO.File]::WriteAllText($noStart, "hello`r`nno start here`r`n")
        $g = Get-StackGateResult -CSharpGameSrvPresent $false -StartLogPath $noStart
        Assert-Sl ((-not $g.ok) -and $g.reason -eq "not_rust_stack" -and $g.detail -notmatch "读取失败") "nostart-still-red" ("缺 START 应 not_rust_stack（非读错），实得 " + $g.reason + " / " + $g.detail)

        # 场景 D（回归）：日志出现 GameSrv.exe 字面 ⇒ not_rust_stack。
        $csharpLog = Join-Path $slDir "csharp.log"
        [System.IO.File]::WriteAllText($csharpLog, "START game-svr`r`nlauncher: M2GameSvr/GameSrv.exe spawned`r`n")
        $g = Get-StackGateResult -CSharpGameSrvPresent $false -StartLogPath $csharpLog
        Assert-Sl ((-not $g.ok) -and $g.reason -eq "not_rust_stack") "gamesvr-literal-still-red" ("含 GameSvr.exe 应 not_rust_stack，实得 " + $g.reason)

        # 场景 E（回归）：缺文件 ⇒ start_log_missing。
        $g = Get-StackGateResult -CSharpGameSrvPresent $false -StartLogPath (Join-Path $slDir "nope.log")
        Assert-Sl ($g.reason -eq "start_log_missing") "missing-file-still-red" ("缺文件应 start_log_missing，实得 " + $g.reason)
    } finally {
        Remove-Item -LiteralPath $slDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($script:slFails.Count -gt 0) {
        Write-Output ("SELFTEST_STACKLOG RED (" + $script:slFails.Count + " failed)：")
        foreach ($f in $script:slFails) { Write-Output ("  - " + $f) }
        exit 1
    }
    Write-Output ("SELFTEST_STACKLOG GREEN（" + $script:slPass + " 牙全过：持写句柄旧读抛/新读通/live 判 rust / 拒绝共享 detail 带异常类型+路径 / 缺 START 红 / GameSrv.exe 红 / 缺文件红；回收 FileShare.ReadWrite 或删 detail ⇒ 对应断言必红）")
    exit 0
}

$script:StackIdentity = $null
$script:StackIdentityLive = $false

# ---- 卡 openmir2-loadgate-oracle-stack-mode：oracle 臂硬门（fail-closed，先于构建/起进程）----
if ($StackKind -eq "oracle") {
    if (-not $PSBoundParameters.ContainsKey("Port")) { Write-Output "RED: -StackKind oracle 必须显式 -Port（默认 7000 是部署 LoginGate 端口，不能当缺省）"; exit 2 }
    if ([string]::IsNullOrWhiteSpace($StackRoot)) { Write-Output "RED: -StackKind oracle 必须显式 -StackRoot（C# 私栈部署根）"; exit 2 }
    if (Test-ProductionStackRoot $StackRoot) { Write-Output ("RED: -StackRoot 落在禁碰部署根 E:\MirServer 子树：" + $StackRoot); exit 2 }
    if (-not $PSBoundParameters.ContainsKey("Criteria")) { $Criteria = "login,conn" }
    if ($Criteria -match '(^|,)\s*tick\s*(,|$)') {
        Write-Output "  ORACLE_TICK_NOT_JUDGED: tick 在 oracle 臂只采不判（P50/P99 阈值是 Rust 验收线），已从判据移除"
        $Criteria = ((@($Criteria -split ',') | ForEach-Object { $_.Trim() } | Where-Object { $_ -ine 'tick' }) -join ',')
    }
    if ($Criteria -match '(^|,)\s*internal\s*(,|$)') {
        Write-Output "  ORACLE_INTERNAL_ALLOWLIST: internal 判据沿用默认 allowlist（分臂白名单未实现，84 §2.3 跟进项）"
    }
    Write-Output ("STACK_KIND oracle: StackRoot=" + $StackRoot + " Port=" + $Port + " Criteria=" + $Criteria + " certification_eligible=false")
    # 基线栈身份（闸门未过时 summary 也能带 root/start_script；端口属主字段在闸门通过后刷新一次）。
    $script:StackIdentity = Get-StackIdentity -Port $Port -Root $StackRoot -Kind $StackKind
    $script:StackIdentityLive = $false
}

# ---- 构建 ----
# ---- review 614298e4 P2-2 牙：churn PREREQ 的 rc 语义（无栈；不启动 BotSrv）----
if ($SelfTestChurnRc) {
    $sd = Join-Path $OutDir "selftest-churn-rc"
    New-Item -ItemType Directory -Force -Path $sd | Out-Null
    $pyReport = Join-Path $RepoRoot "tools/botload/load_report.py"
    function Write-SteadyFixture([string]$path, [int]$loginOk, [int]$inWorld) {
        $rows = @()
        for ($i = 0; $i -lt 3; $i++) {
            $rows += ('{{"t_ms":{0},"uptime_ms":{0},"login_ok":{1},"in_world":{2},"internal_errors":0,"hist":[0,0],"tick_samples":0,"tick_sum_ms":0,"tick_max_ms":0,"hist_bucket_ms":1,"error_census_schema":1,"ident_counts":{{}}}}' -f ($i * 5000), $loginOk, $inWorld)
        }
        [System.IO.File]::WriteAllLines($path, $rows)
    }
    $churnFixture = Join-Path $sd "churn.ndjson"
    $churnRows = @(
        '{"t_ms":0,"uptime_ms":0,"login_ok":0,"churn_enabled":1,"churn_cycles_started":0,"churn_logouts_sent":0,"churn_socket_closed":0,"churn_relogin_ok":0,"churn_relogin_fail":0,"churn_inflight_close":0,"churn_inflight_relogin":0,"churn_kick_window_hits":0,"churn_first_login_ok":0,"churn_in_world_current":0,"churn_inflight":0}',
        '{"t_ms":120000,"uptime_ms":120000,"login_ok":0,"churn_enabled":1,"churn_cycles_started":0,"churn_logouts_sent":0,"churn_socket_closed":0,"churn_relogin_ok":0,"churn_relogin_fail":0,"churn_inflight_close":0,"churn_inflight_relogin":0,"churn_kick_window_hits":0,"churn_first_login_ok":0,"churn_in_world_current":0,"churn_inflight":0}')
    [System.IO.File]::WriteAllLines($churnFixture, $churnRows)
    $stFailures = @()
    foreach ($case in @(@{ name = "green+prereq"; loginOk = 32 }, @{ name = "red+prereq"; loginOk = 0 })) {
        $steady = Join-Path $sd ("steady-" + $case.name + ".ndjson")
        $out = Join-Path $sd ("report-" + $case.name + ".json")
        Write-SteadyFixture $steady $case.loginOk $case.loginOk
        python $pyReport summarize --stats $steady --count 32 --criteria "login,conn,churn" --allow-missing-tick `
            --churn-stats $churnFixture --churn-count 32 --churn-period-sec 60 --churn-hold-sec 10 `
            --churn-mode softclose --churn-relogin-delay-ms 500 --churn-duration-sec 120 --out $out | Out-Null
        $rc = $LASTEXITCODE
        $rj = if (Test-Path $out) { Get-Content $out -Raw | ConvertFrom-Json } else { $null }
        if ($case.name -eq "green+prereq") {
            if ($rc -ne 2) { $stFailures += ("稳态 GREEN + churn PREREQ ⇒ rc=" + $rc + " 期望 2") }
            if ($rj -and $rj.verdict -ne "INCONCLUSIVE") { $stFailures += ("稳态 GREEN + churn PREREQ ⇒ verdict=" + $rj.verdict + " 期望 INCONCLUSIVE") }
            if ($rj -and -not $rj.churn_prereq) { $stFailures += "稳态 GREEN + churn PREREQ ⇒ 缺 churn_prereq 旗标" }
        } else {
            if ($rc -ne 1) { $stFailures += ("稳态 RED + churn PREREQ ⇒ rc=" + $rc + " 期望 1（RED 优先，RED-3/D4）") }
            if ($rj -and $rj.verdict -ne "RED") { $stFailures += ("稳态 RED + churn PREREQ ⇒ verdict=" + $rj.verdict + " 期望 RED") }
            if ($rj -and ($rj.PSObject.Properties.Name -contains "churn_prereq") -and $rj.churn_prereq) { $stFailures += "稳态 RED + churn PREREQ ⇒ 不得置 churn_prereq" }
        }
    }
    if ($stFailures.Count -gt 0) {
        $stFailures | ForEach-Object { Write-Output ("  SELFTEST_CHURN_RC FAIL: " + $_) }
        Write-Output "SELFTEST_CHURN_RC RED"
        exit 1
    }
    Write-Output "SELFTEST_CHURN_RC GREEN: 稳态 RED + churn PREREQ ⇒ rc=1/RED；稳态 GREEN + churn PREREQ ⇒ rc=2/INCONCLUSIVE"
    exit 0
}

# ---- 卡 openmir2-csharp-loadqueue-window-observability ③：tier 逐帧抓包（可选，默认关）----
# 复用 tools/capture/mir2_proxy.py + GoldenExport（与窗口同源）。**帧证据专用**：经代理的档
# 不得用于容量/时延判据（M5–M8、p99）——代理多一跳会改变时延口径（写进 README/包文档）。
function Get-FreeLoopbackPort {
    $listener = $null
    try {
        $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
        $listener.Start()
        return [int]([System.Net.IPEndPoint]$listener.LocalEndpoint).Port
    }
    catch { return 0 }
    finally { if ($null -ne $listener) { try { $listener.Stop() } catch { } } }
}

function Get-FrameCapturePlan([string]$Dir, [int]$ProxyPort, [string]$Address, [int]$Port) {
    if ([string]::IsNullOrWhiteSpace($Dir)) { return $null }   # 默认关：零副作用（产物清单与现版逐字节同）
    if ($Port -le 0) { throw ("FrameCapture 需要有效 -Port（当前 " + $Port + "）") }
    $p = $ProxyPort
    if ($p -le 0) { $p = Get-FreeLoopbackPort }
    if ($p -le 0) { throw "FrameCapture 取不到空闲代理端口" }
    if ($p -eq $Port) { throw ("FrameCapture 代理端口不得等于栈端口：" + $p) }
    if ([string]::IsNullOrWhiteSpace($Address)) { $Address = "127.0.0.1" }
    return [pscustomobject]@{
        Dir = $Dir; ProxyPort = $p; TargetAddress = $Address; TargetPort = $Port
        Note = "帧证据专用：经代理的档不用于容量/时延判据（M5–M8、p99）"
    }
}

function New-FrameCaptureProxyArgs($Plan) {
    $proxy = Join-Path $RepoRoot "tools\capture\mir2_proxy.py"
    return @("-I", "-B", $proxy, "--out", $Plan.Dir,
             "--map", (([string]$Plan.ProxyPort) + "=" + $Plan.TargetAddress + ":" + ([string]$Plan.TargetPort)),
             "--bind", "127.0.0.1", "--spin-source-ip")
}

function Get-FrameCaptureProductNames($Plan) {
    if ($null -eq $Plan) { return @() }
    return @("frame-capture/proxy.out.log", "frame-capture/proxy.err.log", "frame-capture/capture.jsonl")
}

function Export-FrameCapture([string]$Root, [string]$CaptureDir) {
    $exe = Join-Path $Root "tools\capture\GoldenExport\bin\Debug\net8.0\GoldenExport.exe"
    $log = Join-Path $CaptureDir "goldenexport.out.log"
    if (-not (Test-Path -LiteralPath $exe)) {
        $proj = Join-Path $Root "tools\capture\GoldenExport\GoldenExport.csproj"
        dotnet build $proj -c Debug -m:1 *> $log
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $exe)) {
            return @{ ok = $false; rc = 2; exe = $exe; log = $log }
        }
    }
    & $exe --session $CaptureDir --out (Join-Path $CaptureDir "capture.jsonl") *>> $log
    return @{ ok = ($LASTEXITCODE -eq 0); rc = $LASTEXITCODE; exe = $exe; log = $log }
}

if ($SelfTestFrameCapture) {
    $fcFails = @()
    if ($null -ne (Get-FrameCapturePlan "" 0 "127.0.0.1" 17000)) { $fcFails += "默认关（空 Dir）必须返回 null" }
    if (@(Get-FrameCaptureProductNames $null).Count -ne 0) { $fcFails += "默认关产物清单必须为空（零行为差）" }
    $plan = Get-FrameCapturePlan "E:/tmp/cap" 16320 "127.0.0.1" 17000
    if ($plan.ProxyPort -ne 16320) { $fcFails += "显式代理端口未采用" }
    $pargs = New-FrameCaptureProxyArgs $plan
    $mapIdx = [array]::IndexOf($pargs, "--map")
    $mapVal = if ($mapIdx -ge 0 -and ($mapIdx + 1) -lt $pargs.Count) { [string]$pargs[$mapIdx + 1] } else { "" }
    if ($mapVal -ne "16320=127.0.0.1:17000") { $fcFails += ("--map 口径错：" + $mapVal) }
    if (($pargs -join " ") -notmatch 'mir2_proxy\.py') { $fcFails += "未指向仓内 mir2_proxy.py" }
    if (($pargs -join " ") -notmatch '--spin-source-ip') { $fcFails += "押测档应带 --spin-source-ip" }
    if (@(Get-FrameCaptureProductNames $plan).Count -ne 3) { $fcFails += "开态产物清单应为 3 项" }
    $auto = Get-FrameCapturePlan "E:/tmp/cap" 0 "127.0.0.1" 17000
    if ($auto.ProxyPort -le 0 -or $auto.ProxyPort -eq 17000) { $fcFails += "自动端口无效" }
    $threw = $false
    try { [void](Get-FrameCapturePlan "E:/tmp/cap" 0 "127.0.0.1" 0) } catch { $threw = $true }
    if (-not $threw) { $fcFails += "Port=0 应拒" }
    $threw = $false
    try { [void](Get-FrameCapturePlan "E:/tmp/cap" 17000 "127.0.0.1" 17000) } catch { $threw = $true }
    if (-not $threw) { $fcFails += "代理端口==栈端口应拒" }
    if ($fcFails.Count -gt 0) {
        $fcFails | ForEach-Object { Write-Output ("  SELFTEST_FRAME_CAPTURE FAIL: " + $_) }
        Write-Output "SELFTEST_FRAME_CAPTURE RED"
        exit 1
    }
    Write-Output ("SELFTEST_FRAME_CAPTURE GREEN: 默认关零产物；显式/自动端口；--map 口径与 --spin-source-ip；" +
                  "端口冲突/无效拒；开态产物清单 3 项")
    exit 0
}

if (-not $SkipBuild -and -not $SelfTestCriteria) {
    Write-Output "BUILD BotSrv..."
    dotnet build (Join-Path $RepoRoot "src\BotSrv\BotSrv.csproj") -c Release --nologo -v q | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "BotSrv 构建失败" }
}
if (-not $SelfTestCriteria -and -not (Test-Path $BotExe)) { throw "找不到 $BotExe（先构建 BotSrv）" }

function Read-SharedText([string]$Path) {
    if (-not (Test-Path $Path)) { return "" }
    try {
        $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try { return (New-Object System.IO.StreamReader($fs)).ReadToEnd() } finally { $fs.Close() }
    } catch { return "" }
}

function Get-LastStats([string]$Path) {
    $txt = Read-SharedText $Path
    if ($txt -eq "") { return $null }
    $lines = $txt -split "`n" | Where-Object { $_.Trim() -ne "" }
    if ($lines.Count -eq 0) { return $null }
    try { return ($lines[-1] | ConvertFrom-Json) } catch { return $null }
}

function Wait-Port([int]$P, [int]$TimeoutSec) {
    $deadline = (Get-Date).AddSeconds($TimeoutSec)
    while ((Get-Date) -lt $deadline) {
        if (Get-NetTCPConnection -State Listen -LocalPort $P -ErrorAction SilentlyContinue) { return $true }
        Start-Sleep -Milliseconds 500
    }
    return [bool](Get-NetTCPConnection -State Listen -LocalPort $P -ErrorAction SilentlyContinue)
}

# A2（2026-11-15）：BotSrv 崩溃取证。任命中 ⇒ 判据判 RED，证据写进档目录（归档件）：
#   ① 进程自己以非 0 退出（门禁 Stop-Process 的不算）；
#   ② bots.err.log 含 'Out of memory.'；
#   ③ Windows Application Error 0xe0434352（事件日志，时间窗从本档启动开始，进程名 BotSrv.exe）。
# 事件日志查不了时只记 app_error_checked=false + 原因，不单独判红（「没查」≠「没有」）。
function Get-BotSrvRuntime([System.Diagnostics.Process]$Proc, [string]$ErrLogPath, [datetime]$TierStart,
                           [bool]$StoppedByGate) {
    $selfExited = $false
    $exitCode = $null
    $exitHex = $null
    try {
        $Proc.Refresh()
        if ($Proc.HasExited) {
            $selfExited = -not $StoppedByGate
            if ($selfExited) {
                $exitCode = $Proc.ExitCode
                $exitHex = ('0x{0:X8}' -f [uint32](([int64]$exitCode) -band 0xFFFFFFFF))
            }
        }
    } catch { }
    $errText = Read-SharedText $ErrLogPath
    $oomLines = @()
    foreach ($ln in ($errText -split "`r?`n")) {
        if ($ln -match '(?i)out of memory') { $oomLines += $ln.Trim() }
    }
    $appEvents = @()
    $appChecked = $false
    $appErr = $null
    # 自行退出时 WER 可能晚 1–2s 才写事件 ⇒ 查两次（第二次前等 2s）；门禁自停的不重试。
    $appAttempts = if ($selfExited) { 2 } else { 1 }
    for ($appTry = 0; $appTry -lt $appAttempts; $appTry++) {
        if ($appTry -gt 0) { Start-Sleep -Seconds 2 }
        try {
            $evs = @(Get-WinEvent -FilterHashtable @{ LogName = 'Application'; ProviderName = 'Application Error'; StartTime = $TierStart } -ErrorAction Stop)
            $appChecked = $true
            foreach ($e in $evs) {
                $msg = [string]$e.Message
                if ($msg -match '(?i)BotSrv\.exe' -and $msg -match '(?i)0xe0434352') {
                    $appEvents += [ordered]@{
                        time_created = $e.TimeCreated.ToString('o')
                        id           = $e.Id
                        code         = '0xe0434352'
                        message_head = (($msg -split "`r?`n") | Select-Object -First 4) -join ' | '
                    }
                }
            }
            if ($appEvents.Count -gt 0) { break }
        } catch {
            if ($_.Exception.Message -match '(?i)No events were found') {
                $appChecked = $true   # 查询成功但没有匹配事件
            } else {
                $appErr = $_.Exception.Message
            }
        }
    }
    $oomHits = $oomLines.Count + $appEvents.Count
    $crash = (($selfExited) -and ($null -ne $exitCode) -and ([int64]$exitCode -ne 0)) -or
             ($oomLines.Count -gt 0) -or ($appEvents.Count -gt 0)
    return [ordered]@{
        source                = 'load_gate'
        pid                   = $Proc.Id
        exe                   = $BotExe
        tier_start            = $TierStart.ToString('o')
        checked_at            = (Get-Date).ToString('o')
        self_exited           = $selfExited
        stopped_by_gate       = $StoppedByGate
        exit_code             = $exitCode
        exit_code_hex         = $exitHex
        err_log               = $ErrLogPath
        err_log_oom           = ($oomLines.Count -gt 0)
        err_log_oom_lines     = @($oomLines | Select-Object -First 5)
        app_error_checked     = $appChecked
        app_error_check_error = $appErr
        app_error_events      = @($appEvents)
        oom_hits              = $oomHits
        crash                 = [bool]$crash
    }
}

# A1 自纠（2026-12-07，review ae187ad4 F1）：把「收尾时自己停」与「循环内护栏杀掉」合并成
# 一个判据，避免门禁自停被记成 self_exited/crash。生产与自测共用这一个函数（变异必红）。
function Get-BotSrvStoppedByGate([bool]$FinalStop, [bool]$GateKilled) {
    return [bool]($FinalStop -or $GateKilled)
}

function Save-BotSrvRuntime([string]$Dir, $Runtime) {
    $p = Join-Path $Dir 'bots_runtime.json'
    [System.IO.File]::WriteAllText($p, ($Runtime | ConvertTo-Json -Depth 6), (New-Object System.Text.UTF8Encoding($false)))
    return $p
}

# A3 第二段（2026-11-15）：用真实进程测 Get-BotSrvRuntime 的取证接线——
# 退出码、OOM 日志、以及「门禁自己 Stop-Process 不算崩溃」。不启动服务。
if ($SelfTestCriteria) {
    $rcFails = @()
    $tmpd = Join-Path $OutDir "selftest-criteria\runtime-collector"
    New-Item -ItemType Directory -Force -Path $tmpd | Out-Null
    $cleanErr = Join-Path $tmpd "clean.err.log"
    [System.IO.File]::WriteAllText($cleanErr, "", (New-Object System.Text.UTF8Encoding($false)))
    # 事件日志时间窗放到未来 ⇒ 不让本机其它车道的 BotSrv 事件混进自测（隔离）。
    $future = (Get-Date).AddDays(1)
    function Start-ExitProbe([int]$Code) {
        $p = Start-Process -FilePath "cmd.exe" -ArgumentList @("/c", "exit $Code") -PassThru -WindowStyle Hidden
        $p.WaitForExit()
        return $p
    }
    $p0 = Start-ExitProbe 0
    $rt0 = Get-BotSrvRuntime -Proc $p0 -ErrLogPath $cleanErr -TierStart $future -StoppedByGate $false
    if ($rt0.crash -or (-not $rt0.self_exited) -or ($rt0.exit_code -ne 0)) {
        $rcFails += ("exit0 应为 self_exited=true/exit_code=0/crash=false，实得 " + ($rt0 | ConvertTo-Json -Compress))
    }
    $p5 = Start-ExitProbe 5
    $rt5 = Get-BotSrvRuntime -Proc $p5 -ErrLogPath $cleanErr -TierStart $future -StoppedByGate $false
    if ((-not $rt5.crash) -or ($rt5.exit_code -ne 5)) {
        $rcFails += ("exit5 应为 crash=true/exit_code=5，实得 " + ($rt5 | ConvertTo-Json -Compress))
    }
    $oomErr = Join-Path $tmpd "oom.err.log"
    [System.IO.File]::WriteAllText($oomErr, "Out of memory.`n", (New-Object System.Text.UTF8Encoding($false)))
    $rtOom = Get-BotSrvRuntime -Proc $p0 -ErrLogPath $oomErr -TierStart $future -StoppedByGate $true
    if ((-not $rtOom.crash) -or (-not $rtOom.err_log_oom) -or ($rtOom.oom_hits -lt 1)) {
        $rcFails += ("OOM 日志应 crash=true/err_log_oom=true/oom_hits>=1，实得 " + ($rtOom | ConvertTo-Json -Compress))
    }
    $p6 = Start-ExitProbe 6
    $rtGate = Get-BotSrvRuntime -Proc $p6 -ErrLogPath $cleanErr -TierStart $future -StoppedByGate $true
    if ($rtGate.crash -or $rtGate.self_exited) {
        $rcFails += ("stopped_by_gate=true 时不得判崩溃/不得记 self_exited，实得 " + ($rtGate | ConvertTo-Json -Compress))
    }
    if (-not (Get-BotSrvStoppedByGate $false $true)) {
        $rcFails += "循环内护栏杀掉的 BotSrv 必须归为 stopped_by_gate（final=false/gate_killed=true）"
    }
    if (-not (Get-BotSrvStoppedByGate $true $false)) {
        $rcFails += "收尾时门禁自己停的 BotSrv 必须归为 stopped_by_gate（final=true/gate_killed=false）"
    }
    if (Get-BotSrvStoppedByGate $false $false) {
        $rcFails += "非门禁停的进程不得归为 stopped_by_gate（final=false/gate_killed=false）"
    }
    if ($rcFails.Count -gt 0) {
        Write-Output ("SELFTEST_CRITERIA RED: " + ($rcFails -join "；"))
        exit 1
    }
    Write-Output ("SELFTEST_CRITERIA GREEN: OOM/NRE/退出码注入均判红，白名单 4 牙（≤max/超max/未列入/缺文件）通过，" +
                  "缺字段 fail-closed，干净对照仍 GREEN；Get-BotSrvRuntime 取证（exit0/exit5/OOM/门禁自停）与循环内护栏自停归因（final/gate_killed 三态）通过")
    exit 0
}

# 本机负载探针（owner 裁决 82f8e0c3 ④；口径照 tickbench 的 `probe_load_window`：
# CPU 均值（%）+ 重型进程数 rustc/cargo/cargo-clippy/msbuild）。它只**标注**不判红：
# tick P99 在共享机器上不可归属（C# 参考栈 vs 同机并发编译），需要空载窗口才能定。
function Get-HostLoadLine([long]$ts) {
    $cpu = -1
    try { $cpu = [int]((Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average) } catch { $cpu = -1 }
    $heavy = @(Get-Process -Name rustc,cargo,cargo-clippy,msbuild -ErrorAction SilentlyContinue)
    $names = (@($heavy | ForEach-Object { $_.ProcessName }) | Sort-Object -Unique) -join ","
    return ('{{"t_ms":{0},"cpu_pct":{1},"heavy_procs":{2},"heavy_names":"{3}"}}' -f $ts, $cpu, $heavy.Count, $names)
}

function Stop-OwnStack {
    # 按臂选自己的停止路径：rust=部署 start-all.ps1 -Stop；oracle=仓库内 start-csharp.ps1 -Stop（禁碰 E:\MirServer 的起停面）
    if ($StackKind -eq "oracle") {
        $cs = Join-Path $RepoRoot "tools\window\start-csharp.ps1"
        $stopArgv = Get-OracleStopArgv -Script $cs -Root $StackRoot
        & powershell @stopArgv *> (Join-Path $OutDir "stack-stop.log")
        return
    }
    & powershell -ExecutionPolicy Bypass -File $StartAll -Stop *> (Join-Path $OutDir "stack-stop.log")
}

function Restart-Stack {
    if ($StackKind -eq "oracle") {
        # 84 §2.2：oracle 臂禁走 $StartAll（E:\MirServer 子树）；用仓库内 start-csharp.ps1，只等端口。
        $cs = Join-Path $RepoRoot "tools\window\start-csharp.ps1"
        if (-not (Test-Path -LiteralPath $cs)) { throw "找不到 $cs（oracle 臂 -RestartStackPerTier 需要它）" }
        Write-Output ("STACK restart(oracle): stop -> start root=" + $StackRoot)
        Stop-OwnStack
        Start-Process -FilePath "powershell" `
            -ArgumentList @('-ExecutionPolicy', 'Bypass', '-File', $cs, '-Root', $StackRoot) -WindowStyle Hidden `
            -RedirectStandardOutput (Join-Path $OutDir "stack-start.out.log") `
            -RedirectStandardError (Join-Path $OutDir "stack-start.err.log") | Out-Null
        if (-not (Wait-Port $Port 150)) { throw "oracle 整栈重启后端口 $Port 未就绪（见 $OutDir\stack-start.*.log）" }
        return
    }
    if (-not (Test-Path $StartAll)) { throw "找不到 $StartAll（-RestartStackPerTier 需要它）" }
    Write-Output "STACK restart: stop -> start"
    # 坑（2026-10-11 实测）：**不要把 start-all.ps1 的输出接成管道再等它退出**——它用 Start-Process
    # 起的七个服务进程会继承那个管道的写端，父进程退出后管道仍不关闭 ⇒ 调用方永久挂住
    # （上一批的"多档连跑卡死/要杀任务树"就是它）。做法改成：
    #   ① stop 重定向到文件；② start 用 Start-Process 起在独立进程 + 输出重定向到文件；
    #   ③ 只等**端口就绪**（栈健康与否本来就看端口，不等子进程树）。
    & powershell -ExecutionPolicy Bypass -File $StartAll -Stop *> (Join-Path $OutDir "stack-stop.log")
    Start-Process -FilePath "powershell" `
        -ArgumentList @('-ExecutionPolicy', 'Bypass', '-File', $StartAll) -WindowStyle Hidden `
        -RedirectStandardOutput (Join-Path $OutDir "stack-start.out.log") `
        -RedirectStandardError (Join-Path $OutDir "stack-start.err.log") | Out-Null
    if (-not (Wait-Port $Port 150)) { throw "整栈重启后端口 $Port 未就绪（见 $OutDir\stack-start.*.log）" }
}

# 卡 openmir2-csharp-loadqueue-window-observability ③：抓包代理在异常路径也必须收尸（防残留进程占端口）。
$script:FrameCaptureProxyProc = $null
trap {
    if ($null -ne $script:FrameCaptureProxyProc) {
        try { if (-not $script:FrameCaptureProxyProc.HasExited) { Stop-Process -Id $script:FrameCaptureProxyProc.Id -Force } } catch { }
        $script:FrameCaptureProxyProc = $null
    }
    throw
}

$guardBreachAny = $false   # 任一档触发内存看门狗（越界）
$guardBoundAny  = $false   # 任一档触发有界跑上界
$crashAny       = $false   # 任一档检出 BotSrv 崩溃证据（A2，2026-11-15）
# 越界 / 全门禁墙钟上界 = 环境级异常 ⇒ 提前终止整个门禁（停掉后续档位），而不是只 break 内层稳态循环
# （must_fix #2：原实现只 break 内层，外层 tier/repeat 仍继续、每档再杀一次 BotSrv）。
$guardAbortReason = $null  # 'mem_breach' | 'wall_bound' | $null
# 卡 openmir2-loadgate-inworld-gate-60s：准入闸门（in_world / 栈来源）未过 ⇒ 总 rc=2（inconclusive）。
$gateInconclusiveAny = $false
$gateInconclusiveReason = ""
# review 614298e4 P2-2：churn PREREQ 单列旗标——不得覆盖稳态 RED（RED-3/D4），也不 break 整轮。
$churnPrereqAny = $false
$churnPrereqReason = ""
$churnDuration = if ($ChurnDurationSec -gt 0) { [math]::Min($ChurnDurationSec, $HoldSec) } else { $HoldSec }
$tierReports = @()
$guardTiersRun = 0
:runLoop for ($run = 1; $run -le $Repeat; $run++) {
if ($Repeat -gt 1) { Write-Output ("===== REPEAT " + $run + "/" + $Repeat + " =====") }
:tierLoop foreach ($n in $TierList) {
    $guardTiersRun++
    # 三档基线一律从**干净栈**开始（含第一档）：上一批的实测教训是"同一条栈连跑两档，
    # 第二档假人能登录但进不了世界"。整栈重启 ~60s，比拿被污染的栈当基线便宜。
    if ($RestartStackPerTier) { Restart-Stack }

    # 栈闸门（卡面 comment 扩展）：起栈后先证明跑的是 Rust 栈 —— 部署的 C# 进程名是
    # `GameSrv`（M2GameSvr/GameSrv.exe），Rust 是 `game-svr`；$StackStartLog 非空时还要求日志
    # 含 START game-svr 且不出现 GameSrv.exe。命中 ⇒ 本轮无效（rc=2），不再浪费一整档。
    $csharpPresent = Test-CSharpGameSrvPresent
    $rustPresent = Test-RustGameSrvPresent
    $gateOwnerExe = if ($StackKind -eq "oracle") { Get-PortOwnerExe $Port } else { "" }
    $stackGate = Get-StackKindGateResult -Kind $StackKind -CSharpPresent $csharpPresent -RustPresent $rustPresent `
        -Root $StackRoot -PortOwnerExe $gateOwnerExe -StartLogPath $(if ($StackKind -eq "oracle") { "" } else { $StackStartLog })
    if (-not $stackGate.ok) {
        Write-Output ("  STACK_GATE_FAIL reason=" + $stackGate.reason + "（" + $stackGate.detail + "）")
        $gateInconclusiveAny = $true
        $gateInconclusiveReason = "stack_gate:" + $stackGate.reason
        if ($RestartStackPerTier) {
            # 本轮自己起的栈：按臂选停止路径（同一脚本的 -Stop 支），不强杀进程树。
            Stop-OwnStack
        }
        break tierLoop
    }
    if (-not $script:StackIdentityLive) {
        $script:StackIdentity = Get-StackIdentity -Port $Port -Root $StackRoot -Kind $StackKind
        $script:StackIdentityLive = $true
        if ($StackKind -eq "oracle") {
            Write-Output ("  STACK_IDENTITY root=" + $script:StackIdentity.root + " login_gate_pid=" + $script:StackIdentity.login_gate_pid +
                          " login_gate_path=" + $script:StackIdentity.login_gate_path + " game_exe_sha256=" + $script:StackIdentity.game_exe_sha256)
        }
    }
    $tierDir = if ($Repeat -gt 1) { Join-Path $OutDir ("run-" + $run + "\tier-" + $n) } else { Join-Path $OutDir ("tier-" + $n) }
    New-Item -ItemType Directory -Force -Path $tierDir | Out-Null
    # 卡同上 ③：可选逐帧抓包（默认关 ⇒ 不建目录、不起代理、bot 仍直连 $Address:$Port，产物与现版逐字节同）。
    $framePlan = $null
    $frameCaptureDir = ""
    if ($FrameCaptureDir -ne "") {
        $frameCaptureDir = Join-Path $tierDir "frame-capture"
        New-Item -ItemType Directory -Force -Path $frameCaptureDir | Out-Null
        $framePlan = Get-FrameCapturePlan -Dir $frameCaptureDir -ProxyPort $FrameCaptureProxyPort -Address $Address -Port $Port
        $script:FrameCaptureProxyProc = Start-Process -FilePath "python" -ArgumentList (New-FrameCaptureProxyArgs $framePlan) `
            -PassThru -WindowStyle Hidden `
            -RedirectStandardOutput (Join-Path $frameCaptureDir "proxy.out.log") `
            -RedirectStandardError (Join-Path $frameCaptureDir "proxy.err.log")
        if (-not (Wait-Port $framePlan.ProxyPort 15)) { throw ("FrameCapture 代理端口 " + $framePlan.ProxyPort + " 未就绪（见 " + $frameCaptureDir + "）") }
        Write-Output ("FRAME_CAPTURE ON proxy=127.0.0.1:" + $framePlan.ProxyPort + " -> " + $framePlan.TargetAddress + ":" + $framePlan.TargetPort +
                      " out=" + $frameCaptureDir + "（" + $framePlan.Note + "）")
    }
    $botAddress = if ($null -ne $framePlan) { "127.0.0.1" } else { $Address }
    $botPort = if ($null -ne $framePlan) { $framePlan.ProxyPort } else { $Port }
    $loginThr = Get-LoginThreshold $n
    $rampTarget = [int][math]::Ceiling($n * $loginThr / 100.0)
    $tickSettleEcho = if ($TickSettleSec -gt 0) { " tick_settle_sec=" + $TickSettleSec } else { "" }
    Write-Output ("==== TIER " + $n + " (stagger=" + $StaggerMs + "ms, hold=" + $HoldSec + "s, login_threshold=" + $loginThr + "% => ramp_target=" + $rampTarget + "/" + $n + ")" + $tickSettleEcho + " -> " + $tierDir)

    # ---- BotSrv 配置 ----
    $cfg = @{
      BotPlay = @{
        ServerName       = $ServerName
        Address          = $botAddress
        Port             = $botPort
        ChrCount         = $n
        TotalChrCount    = $n
        NewAccount       = [bool]$NewAccount
        LoginAccount     = $Prefix
        ConnectStaggerMs = $StaggerMs
      }
    } | ConvertTo-Json -Depth 4
    [System.IO.File]::WriteAllText((Join-Path $BotBinDir "AppSetting.json"), $cfg, (New-Object System.Text.UTF8Encoding($false)))
    # 输出目录：环境变量 + exe 同级 load_out.conf 双保险（经验：Env 在托管启动下不一定继承）
    [System.IO.File]::WriteAllText((Join-Path $BotBinDir "load_out.conf"), $tierDir, (New-Object System.Text.UTF8Encoding($false)))
    $env:MIR2_BOT_OUT = $tierDir
    # 动作探针（tick 样本来源）：默认开。BotSrv 的挂机/移动层是跨假人共享全局态，N 假人动不了，
    # 探针只依赖假人自己的 socket + 场景状态，进世界后每 $ActionProbeMs 发一个 CM_TURN ⇒ 服务端回 #+GD/<rtime>!
    if ($NoActionProbe) { $env:MIR2_BOT_ACTION_PROBE = "0" } else { $env:MIR2_BOT_ACTION_PROBE = "1" }
    $env:MIR2_BOT_ACTION_PROBE_MS = "$ActionProbeMs"
    # T-11 登录重发对照（默认 0=关，保持正常门禁行为不变）
    $env:MIR2_BOT_LOGIN_RESEND_MS = "$LoginResendMs"

    # 护栏①：起进程前注入进程级 GC 堆硬上限，并把最终生效的 env 打出来（可审计）
    $envOverrides = New-BotGuardEnvOverrides -HeapLimitGb $BotHeapLimitGB
    Set-BotGuardEnv -Overrides $envOverrides
    Write-Output ("  " + (Format-BotGuardEnvAudit -Exe $BotExe -Overrides $envOverrides -HeapLimitGb $BotHeapLimitGB))

    $botLog = Join-Path $tierDir "bots.log"
    $botErrLog = Join-Path $tierDir "bots.err.log"
    $tierStart = Get-Date
    $proc = Start-Process -FilePath $BotExe -WorkingDirectory $BotBinDir -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput $botLog -RedirectStandardError $botErrLog
    Write-Output ("BOTSRV_PID=" + $proc.Id)

    # ---- 爬坡：等登录数到 N ----
    $statsPath = Join-Path $tierDir "load_stats.ndjson"
    $hostLoadPath = Join-Path $tierDir "hostload.ndjson"
    $hostLoadLines = New-Object System.Collections.Generic.List[string]
    $rampDeadline = (Get-Date).AddSeconds($RampTimeoutSec)
    $rampOk = $false
    # A1 自纠（2026-12-07）：门禁在**循环内**杀掉 BotSrv（内存护栏/墙钟上界）时必须记住，
    # 否则收尾 Get-BotSrvRuntime 会把 Stop-Process 的退出码记成崩溃（review ae187ad4 F1）。
    $gateKilled = $false
    $gateStopReason = ''
    # 卡 openmir2-loadgate-inworld-gate-60s：本档的 in_world 闸门状态（到点只查一次）。
    $inWorldGateChecked = $false
    $inWorldGateFailed = $false
    $inWorldGateState = ""
    $inWorldCheckSec = Get-InWorldGateCheckSec $InWorldGateSec $n
    $inWorldNotApplicable = ($null -ne $inWorldCheckSec) -and ($inWorldCheckSec -gt $HoldSec)

    while ((Get-Date) -lt $rampDeadline) {
        Start-Sleep -Seconds 2
        $tsRamp = [long]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds())
        $hostLoadLines.Add((Get-HostLoadLine $tsRamp))
        $st = Get-LastStats $statsPath
        if ($st -ne $null) {
            Write-Output ("  RAMP login_ok=" + $st.login_ok + "/" + $n + " spawned=" + $st.spawned + " tick_samples=" + $st.tick_samples)
            if ([int]$st.login_ok -ge $rampTarget) { $rampOk = $true; break }
        }
        # A2（2026-11-15）：爬坡期 BotSrv 自己退出 ⇒ RED（旧实现只打 WARN）。
        # 证据在档末统一取证（bots_runtime.json），这里先停止等待。
        if ($proc.HasExited) {
            Write-Output ("  RED BotSrv 在爬坡期退出 code=" + $proc.ExitCode + "（崩溃判据见档末 bots_runtime.json）")
            break
        }
        # 护栏④：有界跑——墙钟上界（爬坡阶段也算），到点即停 BotSrv 收尾
        $elapsedRamp = ((Get-Date) - $GuardStart).TotalSeconds
        if (Test-BotRunBound -ElapsedSec $elapsedRamp -MaxRunSec $MaxRunSec -Iteration 0 -MaxIterations 0) {
            $guardBoundAny = $true
            $guardAbortReason = 'wall_bound'
            Write-Output ("  BOTGUARD_BOUND wall-clock during ramp: elapsed=" + [int]$elapsedRamp + "s max=" + $MaxRunSec + "s")
            $gateKilled = $true
            $gateStopReason = 'wall_bound'
            if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
            break
        }
    }
    if (-not $rampOk) { Write-Output ("  RED 爬坡未达阈值（" + $RampTimeoutSec + "s 内未到 " + $rampTarget + "/" + $n + "）") }

    # ---- A3⑤ churn 进程（卡 openmir2-botload-logout-churn-device-impl；设计 §4.1）----
    # 稳态爬坡完成后才起 churn（避免 churn 的首登与稳态爬坡互相抢载）；先停 churn 再停稳态。
    $churnDir = Join-Path $tierDir "churn"
    $churnStatsPath = Join-Path $churnDir "load_stats.ndjson"
    $churnProc = $null
    $churnStopTick = $null
    $churnSuffix = ""
    $churnDuration = if ($ChurnDurationSec -gt 0) { [math]::Min($ChurnDurationSec, $HoldSec) } else { $HoldSec }
    if ($ChurnDurationSec -gt 0 -and $churnDuration -ne $ChurnDurationSec) {
        Write-Output ("  CHURN_DURATION_CLAMPED requested=" + $ChurnDurationSec + "s hold_sec=" + $HoldSec +
                      "s effective=" + $churnDuration + "s（summary/report 记实际值）")
    }
    $churnEnabledThisTier = ($ChurnCount -gt 0) -and $rampOk
    if ($churnEnabledThisTier) {
        New-Item -ItemType Directory -Force -Path $churnDir | Out-Null
        # churn 进程用独立账号前缀：与稳态账号（<Prefix>0..S-1）不得重号，否则两边互相顶号。
        $churnCfg = @{
          BotPlay = @{
            ServerName          = $ServerName
            Address             = $botAddress
            Port                = $botPort
            ChrCount            = $ChurnCount
            TotalChrCount       = $ChurnCount
            NewAccount          = [bool]$NewAccount
            LoginAccount        = $churnAccountBase
            ConnectStaggerMs    = $StaggerMs
            Churn               = $true
            ChurnPeriodSec      = $ChurnPeriodSec
            ChurnHoldSec        = $ChurnHoldSec
            ChurnMode           = $ChurnMode
            ChurnReloginDelayMs = $ChurnReloginDelayMs
            ChurnJitterMs       = $ChurnJitterMs
            ChurnMaxCycles      = 0
          }
        } | ConvertTo-Json -Depth 4
        [System.IO.File]::WriteAllText((Join-Path $BotBinDir "AppSetting.json"), $churnCfg, (New-Object System.Text.UTF8Encoding($false)))
        # review 614298e4 P3-3：环境变量不继承时 LoadMetrics 会回退读 exe 同级 load_out.conf
        #（此刻仍指向稳态目录）⇒ churn 行会混进稳态 load_stats。起 churn 前临时改成 churnDir，起完还原。
        $loadOutConf = Join-Path $BotBinDir "load_out.conf"
        $savedOutConfText = if (Test-Path $loadOutConf) { [System.IO.File]::ReadAllText($loadOutConf) } else { $null }
        [System.IO.File]::WriteAllText($loadOutConf, $churnDir, (New-Object System.Text.UTF8Encoding($false)))
        $savedBotOut = $env:MIR2_BOT_OUT
        $savedProbe = $env:MIR2_BOT_ACTION_PROBE
        $env:MIR2_BOT_OUT = $churnDir
        $env:MIR2_BOT_ACTION_PROBE = "0"   # churn 组不进稳态 tick 采样（两个进程各自落盘，churn 只判 churn 块）
        $churnLog = Join-Path $churnDir "bots.log"
        $churnErrLog = Join-Path $churnDir "bots.err.log"
        $churnProc = Start-Process -FilePath $BotExe -WorkingDirectory $BotBinDir -PassThru -WindowStyle Hidden `
            -RedirectStandardOutput $churnLog -RedirectStandardError $churnErrLog
        $env:MIR2_BOT_OUT = $savedBotOut
        $env:MIR2_BOT_ACTION_PROBE = $savedProbe
        if ($null -ne $savedOutConfText) {
            [System.IO.File]::WriteAllText($loadOutConf, $savedOutConfText, (New-Object System.Text.UTF8Encoding($false)))
        } else {
            Remove-Item $loadOutConf -ErrorAction SilentlyContinue
        }
        # 实指校验：churn 自己的启动日志必须报输出目录 = churnDir（防继承失败/回退污染稳态证据）。
        # 行未出现也按不可判（PREREQ）处理——拿不到实指证据就不许把 churn 行算进任何一档。
        $churnPid = $churnProc.Id
        $churnOutOk = $true
        $churnOutLine = $null
        $churnOutDeadline = (Get-Date).AddSeconds(5)
        while ((Get-Date) -lt $churnOutDeadline) {
            if (Test-Path $churnLog) {
                $churnOutLine = Select-String -Path $churnLog -Pattern "压测采集: 输出目录=" -ErrorAction SilentlyContinue |
                    Select-Object -First 1
                if ($null -ne $churnOutLine) { break }
            }
            Start-Sleep -Milliseconds 250
        }
        if ($null -eq $churnOutLine) {
            $churnOutOk = $false
            Write-Output ("  CHURN_OUTDIR_MISMATCH expected=" + $churnDir + " log=<5s 内未出现输出目录行>")
            $churnPrereqAny = $true
            $churnPrereqReason = "churn_outdir_unverified tier=" + $n
        } elseif ($churnOutLine.Line -notmatch [regex]::Escape($churnDir)) {
            $churnOutOk = $false
            Write-Output ("  CHURN_OUTDIR_MISMATCH expected=" + $churnDir + " log=" + $churnOutLine.Line.Trim())
            $churnPrereqAny = $true
            $churnPrereqReason = "churn_outdir_mismatch tier=" + $n
        }
        if (-not $churnOutOk) {
            if (-not $churnProc.HasExited) { Stop-Process -Id $churnProc.Id -Force -ErrorAction SilentlyContinue }
            $churnProc = $null
        }
        $churnStopTick = (Get-Date).AddSeconds($churnDuration)
        if ($churnOutOk) {
            Write-Output ("CHURN_START pid=" + $churnPid + " count=" + $ChurnCount + " duration=" + $churnDuration +
                          "s period=" + $ChurnPeriodSec + "s hold=" + $ChurnHoldSec + "s mode=" + $ChurnMode +
                          " relogin_delay=" + $ChurnReloginDelayMs + "ms out=" + $churnDir)
        } else {
            Write-Output ("CHURN_ABORTED pid=" + $churnPid + " reason=outdir_unverified tier=" + $n)
        }
    }

    # ---- 稳态采样：内存曲线（tick 由 BotSrv 自己持续落盘）----
    $memPath = Join-Path $tierDir "mem.ndjson"
    $memLines = New-Object System.Collections.Generic.List[string]
    $holdDeadline = (Get-Date).AddSeconds($HoldSec)
    $memSampleIter = 0
    $memBreach = $null
    while (((Get-Date) -lt $holdDeadline) -and (-not $gateKilled)) {
        # churn 进程：到点先停（稳态采样继续）；自己退出 ⇒ 记录（churn 判据会按 PREREQ/RED 归因）。
        if ($null -ne $churnProc) {
            try { $churnProc.Refresh() } catch { }
            if ($churnProc.HasExited) {
                Write-Output ("  CHURN_EXITED code=" + $churnProc.ExitCode + "（见 " + $churnDir + "）")
                $churnProc = $null
            } elseif ((Get-Date) -ge $churnStopTick) {
                Stop-Process -Id $churnProc.Id -Force -ErrorAction SilentlyContinue
                Write-Output ("CHURN_STOP pid=" + $churnProc.Id + " reason=duration")
                $churnProc = $null
            }
        }
        # 卡 openmir2-loadgate-inworld-gate-60s：起档第 InWorldGateSec 秒就地查 in_world。
        # 不达标/读不到 ⇒ 立即走既有停止路径停 BotSrv（gateKilled 归因，不记崩溃），
        # 本轮 invalid_reason=in_world_gate，总退码 rc=2（inconclusive，不是 RED）。
        if ((-not $inWorldGateChecked) -and ($null -eq $inWorldCheckSec)) {
            $inWorldGateChecked = $true
            Write-Output ("  INWORLD_GATE_NOT_APPLICABLE 显式关闭（-InWorldGateSec < 0）")
        } elseif ((-not $inWorldGateChecked) -and $inWorldNotApplicable) {
            $inWorldGateChecked = $true
            Write-Output ("  INWORLD_GATE_NOT_APPLICABLE hold_sec=" + $HoldSec + " < gate_sec=" + $inWorldCheckSec +
                          "（闸门无从到点；本档窗口判据另行判无效/冒烟）")
        } elseif ((-not $inWorldGateChecked) -and
            (((Get-Date) - $tierStart).TotalSeconds -ge $inWorldCheckSec)) {
            $inWorldGateChecked = $true
            $stI = Get-LastStats $statsPath
            $iw = $null
            if ($stI -ne $null -and (@($stI.PSObject.Properties.Name) -contains "in_world")) { $iw = $stI.in_world }
            $inWorldGateState = Get-InWorldGateState $iw $n $InWorldGatePct
            $iwText = if ($null -eq $iw) { "missing" } else { [string]$iw }
            $iwAt = [int]((Get-Date) - $tierStart).TotalSeconds
            if ($inWorldGateState -ne "pass") {
                Write-Output ("  INWORLD_GATE_FAIL in_world=" + $iwText + "/" + $n + " at " + $iwAt + "s gate=" + $inWorldGateState)
                $inWorldGateFailed = $true
                $gateKilled = $true
                $gateStopReason = 'in_world_gate'
                if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
                break
            }
            Write-Output ("  INWORLD_GATE_OK in_world=" + $iwText + "/" + $n + " at " + $iwAt + "s")
        }
        # A2（2026-11-15）：稳态采样期间也必须看进程死活。旧实现只在爬坡循环看 ⇒
        # supp-hold360 的 BotSrv 在 02:59:39 OOM 后，门禁又采样了 ~90s 并用 tick P99 给 RED，OOM 无痕迹。
        try { $proc.Refresh() } catch { }
        if ($proc.HasExited) {
            if ($gateKilled) {
                Write-Output ("  BOTSRV_STOPPED_BY_GATE reason=" + $gateStopReason + "（门禁自己杀的，不判崩溃；见档末 bots_runtime.json）")
            } else {
                Write-Output ("  RED BotSrv 在稳态期退出 code=" + $proc.ExitCode + "（崩溃判据见档末 bots_runtime.json）")
            }
            break
        }
        $ts = [long]([DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds())
        $hostLoadLines.Add((Get-HostLoadLine $ts))
        # 本轮采样：既落 mem.ndjson（含 BotSrv），也喂给看门狗做越界判定
        $iterSamples = New-Object System.Collections.Generic.List[object]
        foreach ($name in $MemProcNames) {
            $ps = Get-Process -Name $name -ErrorAction SilentlyContinue
            foreach ($p in $ps) {
                $ws = [math]::Round($p.WorkingSet64 / 1MB, 2)
                $pv = [math]::Round($p.PrivateMemorySize64 / 1MB, 2)
                $cpu = $p.TotalProcessorTime.TotalSeconds
                $memLines.Add(('{{"t_ms":{0},"proc":"{1}","pid":{2},"ws_mb":{3},"priv_mb":{4},"cpu_s":{5}}}' -f $ts, $name, $p.Id, $ws, $pv, [math]::Round($cpu, 2)))
                $iterSamples.Add([pscustomobject]@{ proc = $name; pid = $p.Id; priv_bytes = [int64]$p.PrivateMemorySize64; ws_bytes = [int64]$p.WorkingSet64 })
            }
        }
        # Rust 服务端进程：**只采样落盘**，不喂看门狗（见 $MemSampleExtraNames 注释）。
        Add-ExtraMemSamples -MemLines $memLines -Ts $ts -Names $MemSampleExtraNames
        $memSampleIter++
        # 护栏②：看门狗——任一被采样进程越界 ⇒ 杀 BotSrv + RED + 提前终止外层档位循环（绝不静默）
        $breach = Find-MemBreach -Samples $iterSamples -ThresholdBytes $MemKillThresholdBytes
        if ($breach) {
            $memBreach = $breach
            $guardBreachAny = $true
            $guardAbortReason = 'mem_breach'
            Write-Output ("  " + (Format-BotGuardBreachRed -Breach $breach))
            $gateKilled = $true
            $gateStopReason = 'mem_breach'
            foreach ($kid in @(Stop-BotSrvForBreach -Breach $breach -BotPids @($proc.Id))) { Write-Output ("  BOTGUARD_KILL pid=" + $kid) }
            break
        }
        # 护栏④：有界跑——每档稳态采样迭代上界
        $iterBound = Test-BotRunBound -ElapsedSec 0 -MaxRunSec 0 -Iteration $memSampleIter -MaxIterations $MaxMemSamples
        if ($iterBound) {
            $guardBoundAny = $true
            Write-Output ("  BOTGUARD_BOUND iterations: sample_iter=" + $memSampleIter + " max=" + $MaxMemSamples)
            break
        }
        # 护栏④：有界跑——全门禁墙钟上界
        $elapsed = ((Get-Date) - $GuardStart).TotalSeconds
        $wallBound = Test-BotRunBound -ElapsedSec $elapsed -MaxRunSec $MaxRunSec -Iteration 0 -MaxIterations 0
        if ($wallBound) {
            $guardBoundAny = $true
            $guardAbortReason = 'wall_bound'
            Write-Output ("  BOTGUARD_BOUND wall-clock: elapsed=" + [int]$elapsed + "s max=" + $MaxRunSec + "s")
            $gateKilled = $true
            $gateStopReason = 'wall_bound'
            if (-not $proc.HasExited) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
            break
        }
        Start-Sleep -Seconds $MemSampleSec
    }
    [System.IO.File]::WriteAllLines($memPath, $memLines)
    [System.IO.File]::WriteAllLines($hostLoadPath, $hostLoadLines)

    # ---- 先停 churn、再停稳态（设计 §4.1：churn 会话的断连不得混进稳态收尾）----
    if ($null -ne $churnProc) {
        try { $churnProc.Refresh() } catch { }
        if (-not $churnProc.HasExited) {
            Stop-Process -Id $churnProc.Id -Force -ErrorAction SilentlyContinue
            Write-Output ("CHURN_STOP pid=" + $churnProc.Id + " reason=final")
        }
        $churnProc = $null
    }

    # ---- 停 BotSrv（收尾前再读一次统计）----
    # A2：门禁自己杀的不算「非 0 退出」；但 bots.err.log / Application Error 仍要查（OOM 可能刚发生）。
    $finalStoppedByGate = $false
    try { $proc.Refresh() } catch { }
    if (-not $proc.HasExited) {
        $finalStoppedByGate = $true
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
    }
    Start-Sleep -Seconds 1
    $stoppedByGate = Get-BotSrvStoppedByGate $finalStoppedByGate $gateKilled
    $botRuntime = Get-BotSrvRuntime -Proc $proc -ErrLogPath $botErrLog -TierStart $tierStart -StoppedByGate $stoppedByGate
    $botRuntimePath = Save-BotSrvRuntime $tierDir $botRuntime
    # 卡同上 ③：停代理并导出逐帧 capture（仅 -FrameCaptureDir 档；导出失败 fail-closed，不留“看着像证据”的空档）。
    if ($null -ne $framePlan) {
        if ($null -ne $script:FrameCaptureProxyProc) {
            try { if (-not $script:FrameCaptureProxyProc.HasExited) { Stop-Process -Id $script:FrameCaptureProxyProc.Id -Force -ErrorAction SilentlyContinue } } catch { }
            $script:FrameCaptureProxyProc = $null
        }
        $exp = Export-FrameCapture -Root $RepoRoot -CaptureDir $frameCaptureDir
        Write-Output ("FRAME_CAPTURE_EXPORT rc=" + $exp.rc + " capture=" + (Join-Path $frameCaptureDir "capture.jsonl") + " log=" + $exp.log)
        if (-not $exp.ok) { throw ("FrameCapture 导出失败 rc=" + $exp.rc + "（见 " + $exp.log + "）") }
    }
    if ($botRuntime.crash) {
        $crashAny = $true
        Write-Output ("  RED BOTSRV_CRASH self_exited=" + $botRuntime.self_exited +
                      " exit_code=" + $botRuntime.exit_code + " (" + $botRuntime.exit_code_hex + ")" +
                      " oom_hits=" + $botRuntime.oom_hits +
                      " app_error_events=" + @($botRuntime.app_error_events).Count +
                      " evidence=" + $botRuntimePath)
    }
    elseif ($gateKilled) {
        # 护栏自停：消息按原因单独打印，不进入 $crashAny（A1）。
        Write-Output ("  BOTSRV_STOPPED_BY_GATE reason=" + $gateStopReason + "（不计 crash；final_stop=" +
                      $finalStoppedByGate + "）evidence=" + $botRuntimePath)
    }

    # ---- 归算 ----
    $reportPath = Join-Path $tierDir "report.json"
    if ($ChurnCount -gt 0 -and ($Criteria -notmatch '(^|,)\s*churn\s*(,|$)')) {
        # -ChurnCount>0 却不判 churn 块 = 装置跑了但结论忽略它 —— 自动补上并显式打印。
        $Criteria = ($Criteria.TrimEnd(',') + ",churn")
        Write-Output ("  CHURN_CRITERIA criteria 追加 churn（-ChurnCount>0 必须判 churn 块）：" + $Criteria)
    }
    $criteriaArgs = @("--criteria", $Criteria, "--login-threshold", "$loginThr",
                      "--bots-runtime", $botRuntimePath)
    if (Test-Path $botLog) { $criteriaArgs += @("--bots-log", $botLog) }
    if ($Criteria -notmatch '(^|,)\s*internal\s*(,|$)') {
        Write-Output "  WARN criteria 未含 internal —— 本轮不得作为压测结论（GREEN 无效）"
    }
    $loginConnsPath = Join-Path $tierDir "login_conns.ndjson"
    if (Test-Path $loginConnsPath) { $criteriaArgs += @("--login-conns", $loginConnsPath) }
    if (Test-Path $hostLoadPath) { $criteriaArgs += @("--hostload", $hostLoadPath) }
    if ($AllowMissingTick) { $criteriaArgs += "--allow-missing-tick" }
    if ($MemSampleExtraNames.Count -gt 0) { $criteriaArgs += @("--mem-extra-names", ($MemSampleExtraNames -join ",")) }
    $churnArgs = @()
    if ($churnEnabledThisTier) {
        $churnArgs += @("--churn-stats", $churnStatsPath, "--churn-count", $ChurnCount,
                        "--churn-period-sec", $ChurnPeriodSec, "--churn-hold-sec", $ChurnHoldSec,
                        "--churn-mode", $ChurnMode, "--churn-relogin-delay-ms", $ChurnReloginDelayMs,
                        "--churn-jitter-ms", $ChurnJitterMs, "--churn-duration-sec", $churnDuration)
    }
    python (Join-Path $RepoRoot "tools\botload\load_report.py") summarize --stats $statsPath --mem $memPath `
        --count $n --stagger-ms $StaggerMs --hold-sec $HoldSec --tick-settle-sec $TickSettleSec `
        --in-world-gate-pct $InWorldGatePct `
        @criteriaArgs @churnArgs --out $reportPath | Out-Null
    $tierRc = $LASTEXITCODE
    $tierJson = $null
    if (Test-Path $reportPath) { $tierJson = Get-Content $reportPath -Raw | ConvertFrom-Json }
    if ($tierJson -ne $null) {
        $tierJson | Add-Member -NotePropertyName run -NotePropertyValue $run -Force
        if ($StackKind -eq "oracle") {
            # 84 §2.4 硬标注：oracle 臂产物恒 certification_eligible=false；caliber 前缀 [oracle]。
            $tierJson | Add-Member -NotePropertyName stack_kind -NotePropertyValue "oracle" -Force
            $tierJson | Add-Member -NotePropertyName certification_eligible -NotePropertyValue $false -Force
            if ($tierJson.PSObject.Properties.Name -contains "caliber") {
                $tierJson.caliber = ("[oracle] " + [string]$tierJson.caliber)
            } else {
                $tierJson | Add-Member -NotePropertyName caliber -NotePropertyValue "[oracle] tick 只采不判（阈值是 Rust 验收线）；度量口径同 load_report（Environment.TickCount 同机同域）" -Force
            }
            $tierJson | ConvertTo-Json -Depth 20 -WarningAction SilentlyContinue | Set-Content -Path $reportPath -Encoding utf8
        }
        if ($inWorldGateFailed) {
            # 本轮数据照常归档，但明确标无效；总退码 rc=2。
            $tierJson | Add-Member -NotePropertyName invalid_reason -NotePropertyValue "in_world_gate" -Force
            $gateInconclusiveAny = $true
            $gateInconclusiveReason = "in_world_gate tier=" + $n
        }
        if ($tierJson.PSObject.Properties.Name -contains "churn_prereq" -and $tierJson.churn_prereq) {
            # PREREQ = 装置/计数不可判（rc=2 inconclusive），不是测量判据 RED。
            # 但**稳态 RED 优先**：load_report 只在稳态非 RED 时才置本旗标（P2-2）；
            # 这里也再防一手——本档 verdict 是 RED 时不得把总退码翻成 2。
            if ($tierJson.verdict -eq "RED") {
                Write-Output ("  CHURN_PREREQ_SUPPRESSED tier=" + $n + "（稳态 RED 优先；见 report.json.churn）")
            } else {
                $churnPrereqAny = $true
                $churnPrereqReason = "churn_prereq tier=" + $n
                $tierJson | Add-Member -NotePropertyName invalid_reason -NotePropertyValue "churn_prereq" -Force
            }
        }
        if ($tierJson.PSObject.Properties.Name -contains "churn" -and $null -ne $tierJson.churn) {
            $cj = $tierJson.churn
            $ck = $cj.counters
            $cprog = $cj.progress
            $churnGate = switch ($cj.verdict) { "pass" { "pass" } "fail" { "fail" } default { "unknown" } }
            $churnSuffix = (" churn_cycles=" + $ck.cycles_started + " churn_relogin_ok=" + $ck.relogin_ok +
                            " churn_relogin_fail=" + $ck.relogin_fail + " kick_window_hits=" + $ck.kick_window_hits +
                            " churn_gate=" + $churnGate)
            Write-Output ("  CHURN cycles=" + $ck.cycles_started + " expected>=" + $cprog.progress_expected +
                          " relogin_ok=" + $ck.relogin_ok + " fail=" + $ck.relogin_fail +
                          " kick_window_hits=" + $ck.kick_window_hits +
                          " conservation=" + $(if ($cj.conservation.ok) { "ok" } else { "BREACH" }) +
                          " verdict=" + $cj.verdict)
        }
        if ($inWorldNotApplicable -and -not $inWorldGateFailed) {
            $tierJson | Add-Member -NotePropertyName in_world_gate_not_applicable -NotePropertyValue $true -Force
            $tierJson | Add-Member -NotePropertyName in_world_gate_check_sec -NotePropertyValue $inWorldCheckSec -Force
        }
        $kindSuffix = if ($StackKind -eq "oracle") { " stack_kind=oracle certification_eligible=false" } else { "" }
        if ($null -eq $churnSuffix) { $churnSuffix = "" }
        $tickSettleSuffix = ""
        if ($TickSettleSec -gt 0) {
            $tickSettleSuffix = " tick_settle_sec=" + $TickSettleSec
            if ($tierJson.PSObject.Properties.Name -contains "tick_settle" -and $null -ne $tierJson.tick_settle) {
                $tickSettleSuffix += " tick_settle_applied=" + [string]$tierJson.tick_settle.applied
            }
            if ($tierJson.PSObject.Properties.Name -contains "tick_burst" -and $null -ne $tierJson.tick_burst) {
                $tickSettleSuffix += " tick_burst_samples=" + $tierJson.tick_burst.samples +
                    " tick_burst_p99=" + $tierJson.tick_burst.p99 +
                    " tick_burst_gt200_count=" + $tierJson.tick_burst.gt200_count
            }
        }
        Write-Output ("  RESULT tier=" + $n + " verdict=" + $tierJson.verdict +
                      " login=" + $tierJson.login_success_pct + "% conn_lost_steady=" + $tierJson.conn_lost_steady +
                      " internal_errors=" + $tierJson.internal_errors +
                      " tick_p50=" + $tierJson.tick_p50_ms + " p90=" + $tierJson.tick_p90_ms +
                      " p99=" + $tierJson.tick_p99_ms + "ms samples=" + $tierJson.samples +
                      " in_world=" + $tierJson.world_ok + " probe_sent=" + $tierJson.probe_sent +
                      " in_world_peak=" + $tierJson.in_world_gate.peak + " in_world_steady=" + $tierJson.in_world_gate.steady +
                      " in_world_gate=" + $tierJson.in_world_gate.gate +
                      " conclusion=" + $(if ($tierJson.conclusion_prefix) { $tierJson.conclusion_prefix } else { "有效" }) + $kindSuffix + $churnSuffix + $tickSettleSuffix)
        # 总监硬规矩（2026-11-15）：每份结论必须显式列 login / no_resp / internal_errors / OOM。
        $rf = $tierJson.required_fields
        $noResp = if ($null -ne $rf -and $null -ne $rf.login_conn_no_resp) { [string]$rf.login_conn_no_resp } else { "NA(证据缺)" }
        $oomHits = if ($null -ne $rf -and $null -ne $rf.oom_hits) { [string]$rf.oom_hits } else { "NA(证据缺)" }
        Write-Output ("  FIELDS tier=" + $n + " login=" + $tierJson.login_success_pct + "% no_resp=" + $noResp +
                      " internal_errors=" + $tierJson.internal_errors + " OOM=" + $oomHits +
                      " allowlist_budget=" + $(if ($null -ne $rf) { [string]$rf.internal_errors_allowlist_budget } else { "NA" }) +
                      " internal_excused=" + $(if ($null -ne $rf) { [string]$rf.internal_errors_excused } else { "NA" }) +
                      " hold_sec=" + $tierJson.hold_sec + " window_valid=" + $tierJson.window.conclusion_valid +
                      " verdict=" + $tierJson.verdict)
        if ($tierJson.host_load -ne $null) {
            $hl = $tierJson.host_load
            Write-Output ("  HOSTLOAD cpu_mean=" + $hl.cpu_mean_pct + "% cpu_peak=" + $hl.cpu_peak_pct +
                          "% heavy_max=" + $hl.heavy_procs_max + " names=" + ($hl.heavy_names_seen -join ","))
        }
        if ($tierJson.mem.PSObject.Properties.Name -contains "GameSrv") {
            $g = $tierJson.mem.GameSrv
            Write-Output ("  MEM GameSvr ws_peak=" + $g.ws_peak_mb + "MB mean=" + $g.ws_mean_mb +
                          "MB slope_tail=" + $g.slope_tail_mb_per_s + "MB/s")
        }
        $tierReports += $tierJson
    } else {
        Write-Output "  RED 归算没产出 report.json"
    }
    if ($tierRc -ne 0) { Write-Output ("  (tier rc=" + $tierRc + ")") }
    # 越界 / 墙钟上界 / in_world 闸门失败 ⇒ 停掉后续档位（环境级异常；不再对下一档重复起停 BotSrv）
    if ($guardAbortReason) { break tierLoop }
    if ($inWorldGateFailed) { break tierLoop }
}
if ($guardAbortReason) { break runLoop }
if ($gateInconclusiveAny) { break runLoop }
}

# ---- 汇总 ----
# 同命令多连跑取最差（owner 裁决 11dbde39 ①）：按档位把 N 轮的登录率取 min，阈值不变。
$worstByTier = [ordered]@{}
foreach ($t in $tierReports) {
    $key = [string][int]$t.count
    if (-not $worstByTier.Contains($key)) {
        $worstByTier[$key] = @{
            count = [int]$t.count
            threshold = (Get-LoginThreshold ([int]$t.count))
            worst_login_pct = [double]$t.login_success_pct
            runs = @()
        }
    }
    $e = $worstByTier[$key]
    $lp = [double]$t.login_success_pct
    if ($lp -lt $e.worst_login_pct) { $e.worst_login_pct = $lp }
    $e.runs += @{
        run = $t.run
        login_success_pct = $lp
        verdict = $t.verdict
        fails = @($t.fails)
        conn_lost_steady = $t.conn_lost_steady
        internal_errors = $t.internal_errors
        internal_errors_steady = $t.internal_errors_steady
        login_conn_no_resp = $(if ($t.login_conn_diag) { $t.login_conn_diag.no_resp } else { $null })
        oom_hits = $(if ($t.required_fields) { $t.required_fields.oom_hits } else { $null })
        botsrv_crash = $(if ($t.botsrv) { $t.botsrv.crash } else { $null })
        window_conclusion_valid = $(if ($t.window) { $t.window.conclusion_valid } else { $null })
        samples = $t.samples
        tick_p99_ms = $t.tick_p99_ms
        in_world = $t.world_ok
        world_ok_pct = $t.world_ok_pct
        host_cpu_peak_pct = $(if ($t.host_load) { $t.host_load.cpu_peak_pct } else { $null })
        host_heavy_max = $(if ($t.host_load) { $t.host_load.heavy_procs_max } else { $null })
    }
}
foreach ($key in @($worstByTier.Keys)) {
    $e = $worstByTier[$key]
    $ok = ($e.worst_login_pct -ge $e.threshold)
    foreach ($r in $e.runs) { if ($r.verdict -ne "GREEN") { $ok = $false } }
    $e.verdict = if ($ok) { "GREEN" } else { "RED" }
}

# F9（C6 原卡 reviewer-4）：产物 {file,sha256} 清单——供复核者核对引用件未被后续冒烟覆写。
$artifactFiles = @()
foreach ($pat in @("report.json", "load_stats.ndjson", "mem.ndjson", "hostload.ndjson", "login_conns.ndjson",
                   "bots.err.log", "bots_runtime.json")) {
    $artifactFiles += @(Get-ChildItem -Path $OutDir -Recurse -Filter $pat -ErrorAction SilentlyContinue)
}
$artifactManifest = Write-ArtifactManifest $OutDir

$summaryPath = Join-Path $OutDir "load_gate_summary.json"
$summaryObj = @{
  out_dir    = $OutDir
  tiers      = $TierList
  repeat     = $Repeat
  stagger_ms = $StaggerMs
  hold_sec   = $HoldSec
  tick_settle_sec = $TickSettleSec
  caliber    = "tick 服务时延 = BotSrv 收到 `#+GD/<rtime>! 的时刻 − rtime（Environment.TickCount，全机同域）；详见 tools/botload/load_report.py"
  criteria   = $Criteria
  criteria_complete = [bool]($Criteria -match '(^|,)\s*internal\s*(,|$)')
  stack_kind = $StackKind
  certification_eligible = (Get-CertificationEligible $StackKind)
  stack_identity = $script:StackIdentity
  stack_kind_note = "oracle 臂产物认证不合格（certification_eligible=false）：login/conn/in_world 有效，tick 只采不判；不得与 rust 臂互比或混并（84 §2.4）"
  criteria_note = "压测结论必须含 internal（A1，2026-11-15）；缺 internal 的轮次 GREEN 无效"
  max_internal_errors = "0（默认；唯一放宽通道 = tools/botload/internal-errors-allowlist.json，随卡面评审）"
  internal_errors_allowlist = "tools/botload/internal-errors-allowlist.json（当前 entries=[] ⇒ 容忍度 0；报告 internal_error_allowlist 带 path+sha256）"
  crash_any  = [bool]$crashAny
  required_fields_note = "每份结论必须显式列 login / no_resp / internal_errors / OOM；None=证据缺，不得当作 0（见各档 report.json.required_fields）"
  window_note = "结论级窗口 HoldSec>=360s；进世界串行载入实测 ~5–7/s；report.json.window.conclusion_valid=false 的轮次只可冒烟"
  allow_missing_tick = [bool]$AllowMissingTick
  bot_guard = @{
    protection_level       = $guardProtection.level
    protection_missing     = @($guardProtection.missing)
    refuse_start           = [bool]$guardProtection.refuse_start
    threshold_ceiling_gb   = [double]$guardProtection.threshold_ceiling_gb
    requested_ceiling_gb   = [double]$guardProtection.requested_ceiling_gb
    machine_commit_limit_gb= [double]$guardProtection.machine_commit_limit_gb
    ceiling_clamped        = [bool]$guardProtection.ceiling_clamped
    bot_heap_limit_gb      = $BotHeapLimitGB
    mem_kill_threshold_gb  = $MemKillThresholdGB
    max_run_sec            = $MaxRunSec
    max_mem_samples        = $MaxMemSamples
    mem_proc_names         = $MemProcNames
    breach_tripped         = [bool]$guardBreachAny
    bound_tripped          = [bool]$guardBoundAny
    aborted_early          = [bool](-not [string]::IsNullOrEmpty($guardAbortReason))
    abort_reason           = $guardAbortReason
    tiers_planned          = ($TierList.Count * $Repeat)
    tiers_run              = $guardTiersRun
    abort_note             = $(if ($guardAbortReason -eq 'mem_breach') { "因护栏越界提前终止，剩余档位未跑（abort_reason=mem_breach）" } elseif ($guardAbortReason) { "因护栏墙钟上界提前终止，剩余档位未跑（abort_reason=" + $guardAbortReason + "）" } else { "" })
  }
  action_probe = (-not $NoActionProbe)
  action_probe_ms = $ActionProbeMs
  login_resend_ms = $LoginResendMs
  login_threshold_pct = $LoginThresholdPct
  worst_of_runs_rule = "每档取 N 轮里最低的登录成功率与阈值比；且每一轮的 conn/tick/internal 判据都必须 GREEN"
  host_load_caliber = "CPU=Win32_Processor.LoadPercentage 均值(%)；heavy=rustc/cargo/cargo-clippy/msbuild 进程数（叧 tickbench）；只标注不判红"
  host_load_note = "tick P99 在共享机器上不可归属（C# 参考栈 vs 同机并发编译）；CPU 峰≥40% 或 heavy 峰≥4 ⇒ 该轮 P99 未归属，需空载窗口复测"
  artifacts  = $artifactManifest
  artifacts_hash_status = $(if ($script:ArtifactHashInconclusive) { "inconclusive" } else { "ok" })
  artifacts_hash_error = $script:ArtifactHashError
  worst_by_tier = $worstByTier
  reports    = $tierReports
}
# review 614298e4 P3-1/P3-3：-ChurnCount 0 时 summary 不出现 churn 键（默认运行产物与今日同构）。
if ($ChurnCount -gt 0) {
    $summaryObj.churn = @{
        count = $ChurnCount; period_sec = $ChurnPeriodSec; hold_sec = $ChurnHoldSec
        mode = $ChurnMode; relogin_delay_ms = $ChurnReloginDelayMs
        jitter_ms = $ChurnJitterMs
        duration_sec = $churnDuration                 # 实际运行值（可能被 HoldSec 夹紧）
        requested_duration_sec = $ChurnDurationSec
        duration_clamped = [bool]($ChurnDurationSec -gt 0 -and $churnDuration -ne $ChurnDurationSec)
        note = "A3⑤ 装置：稳态爬坡后另起 churn BotSrv（churn 账号基名见 ACCOUNT_PRECHECK 行，默认按 <Prefix> 裁短为 loadbotch 级），先停 churn 再停稳态；churn PREREQ ⇒ rc=2（稳态 RED 优先，仍 rc=1）；RED ⇒ rc=1（见各档 report.json.churn）"
    }
}
$summaryObj | ConvertTo-Json -Depth 8 -WarningAction SilentlyContinue | Set-Content -Path $summaryPath -Encoding utf8
Write-Output ("SUMMARY " + $summaryPath)

$allGreen = $tierReports.Count -gt 0
foreach ($key in @($worstByTier.Keys)) { if ($worstByTier[$key].verdict -ne "GREEN") { $allGreen = $false } }
foreach ($e in @($worstByTier.Values)) {
    Write-Output ("  WORST tier=" + $e.count + " runs=" + @($e.runs).Count + " worst_login=" + $e.worst_login_pct + "% threshold=" + $e.threshold + "% verdict=" + $e.verdict)
}

if ($SelfTestRed) {
    if (-not $allGreen) {
        Write-Output "SELFTEST_RED GREEN: 连不通 => 判红成立（红检本身按预期变红 = 自测通过）"
        exit 0
    }
    Write-Output "SELFTEST_RED RED: 连不通却判绿 —— 判据失效！"
    exit 1
}

Exit-WithGateResult
