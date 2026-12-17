# tools/botload/ —— 假人压测 / 载荷门禁（C6）

对应设计文档 §6 **M5 压测三档**、§4.2.1「用假人量单线程世界的 tick P99 曲线」。
三个件：`run_bots.ps1`（单档冒烟，C1 就有）、`load_gate.ps1`（档位编排）、`load_report.py`（指标归算）；
外加 `verify_artifacts.py`（复核 F9 的 `artifacts.sha256.json` 产物清单，字节口径，见
`tests/loadgate/README.md》产物清单哈希口径与复核`）。
整栈一条命令见 `tools/e2e/stack_e2e.ps1`。

**M3 总验收 DoD② 判据 (b) 的机判器**：`in_world_stability.py`（卡 `openmir2-m3-final-acceptance`）。
长跑判据「假人 `in_world` 曲线在稳态段无跌落」里，连接数一侧归 `load_report.py` 的 `conn_lost_steady == 0`；
本工具判 `in_world` 一侧：稳态段（`[t0+ramp, t1-tail_ms]`）按 `bucket_ms` 分桶，判 `min(桶均值) >= min_ratio × max(桶均值)`。
缺 `in_world`/`t_ms` 一律 PREREQ（rc=2，fail-closed，不静默当绿）。

```powershell
python tools/botload/in_world_stability.py <load_stats.ndjson> --ramp-ms 3600000 --bucket-ms 300000 --tail-ms 300000
python tools/botload/in_world_stability.py selftest      # 7/7（改坏一桶⇒RED；缺字段/坏 JSON⇒PREREQ；无稳态段⇒PREREQ）
```

```powershell
# 整栈一条命令：停栈 → 批量开号 → 起栈 → 工具自测+金标准 → 压测档位 200/500/1000 → 收尾/停栈
# （C6 第 5 轮的验收命令：同一命令 3 连跑取最差；tier<1000 登录 100%、tier≥1000 ≥ 95%，见下《阈值与理由》）
powershell -ExecutionPolicy Bypass -File tools/e2e/stack_e2e.ps1 `
  -ProvisionAccounts -LoadTiers 200,500,1000 -SkipFlow -Repeat 3 -StopStackAtEnd

# 只跑单档（栈已在跑）
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -Tiers 200 -HoldSec 60

# 归算（也可单独跑）
python tools/botload/load_report.py summarize --stats <tier>/load_stats.ndjson --mem <tier>/mem.ndjson --count 200
python tools/botload/load_report.py selftest         # 口径自测（含尾部敏感/改坏必变）
python tools/botload/verify_artifacts.py tests/loadgate/load-*/artifacts.sha256.json  # 复核产物清单（字节口径；期望 105/105, rc=0）
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -SelfTestRed   # 红检：无监听端口必须判红
```

### C# oracle 臂（卡 `openmir2-loadgate-oracle-stack-mode`，84 设计单 §2）

`-StackKind oracle` 把同一套度量跑在 **C# 参考私栈** 上；默认 `rust` 臂行为不变（遇 C# GameSrv 仍无条件拒）。

```powershell
# 显式声明臂 + 私栈根 + 显式端口（oracle 臂三条硬门：-Port 必须显式、-StackRoot 非空且非 E:\MirServer 子树、LoginGate 端口属主 exe 必须落在 root 下）
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 `
  -StackKind oracle -StackRoot E:/tmp/conformance/csharp-root -Port 17000 -Tiers 20 -HoldSec 60 -Criteria "login,conn"
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -SelfTestStackKind   # 两向自测（无栈）
```

- **判据表**：`login / conn / no_resp / in_world / crash / OOM` 有效；`tick` 只采不判（P50/P99 阈值是 Rust 验收线，oracle 臂若传 tick 会被移除并打印 `ORACLE_TICK_NOT_JUDGED`）；`internal` 沿用默认白名单（分臂白名单为跟进项）。
- **标注（硬要求）**：`load_gate_summary.json` 顶层 `stack_kind` / `certification_eligible=false` / `stack_identity{root,start_script,game_exe_sha256,login_gate_pid,login_gate_path}`；每档 `report.json` 同加 `stack_kind`、`certification_eligible=false`、`caliber` 前缀 `[oracle]`；`RESULT` 行尾带 `stack_kind=oracle certification_eligible=false`。
- **栈闸门**：oracle 臂要求 C# GameSrv 在跑（`oracle_gamesvr_absent`）、不得与 Rust game-svr 同存（`both_stacks`）、生产根拒绝（`production_root_refused`）、端口属主不匹配（`port_owner_root_mismatch`）。
- oracle 数据只作参照分布，**不得**当 Rust 验收结论，也不得与 Rust 臂混并（84 §2.4）。
- **Stop 分支注意**：`Stop-OwnStack` 用 `& powershell … *> file` 调停止脚本，前提是 `-Stop` 同步返回、不派生后台孙进程（实测 `start-csharp.ps1 -Stop` 返回并写 stack-stop.log）；**不得把 -Stop 改成会派生常驻孙进程的实现**——那会重现「孙进程继承管道写端 ⇒ 调用方永挂」的已知风险（见 load_gate 文件头的管道互锁注释）。

## 口径（与 M2 的 p99-baseline **同一份**，两侧共用）

| 指标 | 定义 | 来源 |
| --- | --- | --- |
| **tick 服务时延** | 假人收到明文动作帧 `#+GD/<rtime>!` 的时刻 − 帧里的 `rtime`；两者都是 `Environment.TickCount`（**开机毫秒、全机同域**）⇒ = 「服务端取时间戳 → 客户端收完这一帧」（本机环回，无网络时延），反映世界线程/发送队列被拖住的程度 | `M2Share.GetGoodTick` = `HUtil32.GetTickCount()` = `Environment.TickCount`；BotSrv 内 `LoadMetrics.Tick()` |
| P50/P90/P99/max | 稳态窗（登录数首次达标之后）的直方图分位数，1ms 桶；爬坡期单列不混入 | `load_stats.ndjson` 相邻两行差分 |
| 登录成功率 | 稳态窗内 `login_ok` 峰值 ÷ 档位人数 | `LoadMetrics.LoginOk()`（不抓日志行：原日志只在"无期限提示"分支打印，会漏） |
| 掉线 | 登录后 socket 关闭/超时（`ConnectionReset`/`TimedOut`/其它）；与"连不上"（`ConnectionRefused`）分开；判据只看稳态窗 | `LoadMetrics.ConnLost()` / `ConnRefused()` |
| 内存曲线 | 各服务进程 WS / 私有字节 / CPU 时间序列；峰值、均值、**末段斜率(MB/s)**（判 M5 的"最后一段斜率≈0"） | 驱动侧按 `-MemSampleSec` 轮询 `Get-Process` |
| 上线速率 | `ConnectStaggerMs`（第 i 个假人等 i×该值）——**它是压测口径的一部分**，报告里必须记录 | `RobotOptions.ConnectStaggerMs`（默认 3000 = 原行为；档位压测取 20~50ms） |

**量化下限（必须一起读）**：`Environment.TickCount` 在 Windows 上粒度约 **15.6ms** ⇒ 单样本有 ±16ms 量化。
所以 P99 的"低端"没有意义（P50 常落在 0~16ms），**有意义的是尾部**（世界被拖住时整段上移）。
报告里以 `clock_granularity_note` 显式带出。

**为什么"每动作一次"而不是"每 tick 一次"**：tick 边界是**实现内部**概念（Rust 侧单线程世界循环更明显），
而"动作 → 回帧"是**线上可观测**的（§6.0-1 要的就是"命令 + 阈值"）。要更高压力就加假人或加动作速率，
口径不变；若将来确实需要 tick 级内部指标，单列一条曲线，别与线上 P99 混。

## ⚠️ 对 Rust 侧（M2/M5）的硬约束 —— 否则本曲线不可比

**Rust 实现必须同样发出 `#+GD/<rtime>`，且 `rtime` 用同一时钟语义**：
- 时钟：开机毫秒（等价 `Environment.TickCount`），**不是** Unix 毫秒、也不是"从启动起算的 tick 序号；
- 语义：**"被接受的客户端动作 → 回一帧"**（一对一；拒绝/超速走 `+FL/<t>` 或 delay 消息）；
- 文法：`+` `G` `D` `/` + 十进制正整数（协议层 `frame::parse_act_frame` 已按第四种 s2c 帧形态建模，
  发送模板 `MessageSettings.cs:6 sSTATUS_GOOD = "+GD/{0}"`，C3 金标准 31 条 act 帧已逐字节复现锚定）。

不满足以上任一条 ⇒ 同一条假人在 Rust 侧量出的数值与 C# 基线**不可比**（本门禁会失效，而不是变红——注意这点）。

## 判据（§6 M5）

| 判据 | 阈值 | 出处 |
| --- | --- | --- |
| 登录成功率 | **tier ≥ 1000：≥ 95%（可复现下界）；tier < 1000：100%** | §6 M5-3 + owner 裁决 `11dbde39`（见下《阈值与理由》） |
| 稳态掉线 | **0** | §6 M5-3 |
| tick P99 | **≤ 200ms**（FAIL 线 = Owner 验收线）；**> 100ms 记 WARN**（内部余量提示，不判红） | 2026-11-22 总监裁决（依据：4a 窗口同负载两臂 p99 均 109ms，见计划页 §12.5） |
| tick P50 | **≤ 100ms（硬门）** | 同上 |
| **internal_errors** | **0**（默认容忍度 0；唯一放宽通道 = `tools/botload/internal-errors-allowlist.json` 按类别 `max`，随卡面评审；未列入/超 max/文件缺失为空 ⇒ RED；字段缺失 fail-closed） | 卡 `openmir2-loadgate-criteria-gaps` A1（2026-11-15） |
| **错误类别普查（error_census）** | **枚举出的每一个 fault 类别都为 0**（或按 `error-census-allowlist.json` 的 `category+max` 登记；feeds_internal 类别也可由 internal-errors 白名单整体豁免）；缺类别/多出未登记类别/缺对象/`internal_errors` 与分类之和不等/缺任一既有事件计数 ⇒ RED | 卡 `openmir2-botsrv-recv-thread-nre`（2026-11-15）；详见 `docs/botsrv-error-census-20261115.md` |
| **scene_null_actor_skipped** | **每份报告必须显式列出（0 也列）**；稳态窗口内 `< 0.5%` 的 BeginScene 轮次（`scene_rounds` 为分母），超界必须用 `--scene-null-explanation` 单独解释；`scene_list_race_skipped` / `scene_index_race_skipped` 必须为 0。语义：并发下读到正被清尾的槽位，安全跳过、不读不删不登记；**不等于夹具无错** | 总监 2026-11-15 裁决；父卡 `openmir2-botsrv-autoplay-nre`（master `39d418816`） |
| **BotSrv 崩溃** | 非 0 退出 / `bots.err.log` 含 `Out of memory.` / Application Error `0xe0434352` 任一命中 ⇒ RED；**门禁自己杀的**（收尾 stop、内存护栏 `Stop-BotSrvForBreach`、墙钟上界）记 `stopped_by_gate=true`、`crash=false`，不进入崩溃判据，并按原因打印 `BOTSRV_STOPPED_BY_GATE` | 同上 A2；2026-12-07 自纠（review ae187ad4 F1） |
| 内存末段斜率 | ≈ 0（M5 长跑另判：峰值-均值 < 5%） | §6 M5-2 |

`load_gate.ps1 -Repeat N` 逐档逐轮判 GREEN/RED，再**按档位取 N 轮里最差**：`worst_login_pct ≥ 阈值`
**且每一轮的 conn/tick/internal/crash 都 GREEN** 才算该档 GREEN；任一档 RED ⇒ 退出码 1。

**结论级窗口（A4，2026-11-15；A2 自纠 2026-12-07）**：判定看**实测稳态窗**——`window.steady_window_ms`
（= `load_stats` 首个 `login_ok>=count` 的样本 `t_ms` 到末样本 `t_ms` 的差）必须 `≥ 360000`；
配置值 `window.hold_sec`（CLI `--hold-sec`）只并列展示，不再单独放行。两者都写进 `report.json.window`，
`conclusion_valid=false` 的 `conclusion_invalid_reason` 明确写「配置 hold_sec=X / 实测 steady_window_ms=Y」；
**进世界闸门（卡 `openmir2-loadgate-inworld-gate-60s`，2026-12-07；review f48e35dc 返工）**：`InWorldGateSec`
>0 为显式秒；**0（默认）= 按进世界斜坡自动**：`max(60, ceil(count/5)+30)`（200/500/1000 ⇒ 70/130/230s，
实测进世界 ~5–7/s）；<0 = 显式关。到点读 `load_stats` 最新 `in_world`；`in_world/目标人数 <
-InWorldGatePct`（默认 90）⇒ 打印 `INWORLD_GATE_FAIL`、走既有停止路径停 BotSrv（`stopped_by_gate`，
不算崩溃）、本轮 `invalid_reason=in_world_gate`，总 **rc=2（inconclusive，不是 RED）**，并**中止后续档位**
（不再每档重烧）。`hold_sec < 闸门秒` 时显式打印 `INWORLD_GATE_NOT_APPLICABLE`（报告写
`in_world_gate_not_applicable`），不静默跳过。报告 `required_fields` 必列 `in_world_peak` /
`in_world_steady` / `in_world_gate`（`pass|fail|unknown`），`unknown` 与 `fail` 同等 fail-closed
（`conclusion_valid=false`、`conclusion_prefix=无效(闸门)`）；`RESULT` 结论行并排打印
`in_world_peak/steady/gate/conclusion`。
栈来源同等级：部署的 C# 进程名是 **`GameSrv`**（`E:/MirServer/M2GameSvr/GameSrv.exe`），Rust 是
**`game-svr`**（不会误判）；检测到 C# 进程（名 `GameSrv`/旧字面 `GameSvr`/路径含 `M2GameSvr`）⇒
`STACK_GATE_FAIL reason=csharp_gamesvr`、`rc=2`。可选 `-StackStartLog <path>`：给了就要求日志含
`START game-svr` 且**不出现** `GameSrv.exe`（部署栈日志名不统一，由调用方显式传；缺文件/内容不符 ⇒
`not_rust_stack`/`start_log_missing`）。
实测字段缺失 ⇒ fail-closed false。进世界是串行载入（实测 ~5–7/s），实测 `<360s` 只能当冒烟；
`report.json.window.conclusion_valid=false` 的轮次不得作为 GREEN 结论。每份结论必须显式列
`login / no_resp / internal_errors / OOM`（`report.json.required_fields` + stdout `FIELDS` 行）。
完整 runbook 与 2026-11-15 三档离线复算见 `docs/loadgate-criteria-runbook-20261115.md`。

## 阈值与理由（2026-10-11 第 5 轮；owner 裁决 `11dbde39` ①）

**tier-1000 登录判据 = 同命令 3 连跑取最差 ≥ 95%**（`load_gate.ps1 -Repeat 3`，或 `stack_e2e.ps1 -Repeat 3`）；
其余档位仍是 100%。

为什么不是「100%」：

- 被测栈是 **C# 部署栈**（`tools/e2e/stack_e2e.ps1` → `E:\MirServer\start-all.ps1`），**不是 Rust 侧**；
  改它等于改 oracle 行为（红线）。
- 两轮独立实测已证否「100%」：reviewer-3 在自己检出上同命令两连跑，A 三档全 GREEN；B 的 tier-1000 =
  **94.8%（948/1000）**、爬坡未完成 ⇒ RED（`cdea5e32` / `67af4cac`）。第 5 轮三连跑 tier-1000 登录 =
  100%/100%/100%（`load-20261011-155529`）⇒ 登录率**通常**是 100%，95% 是给「偶发丢包窗口」留的下界。
- T-11 把丢包**方向**证出来（`tests/loadgate/README.md》残余丢包方向`）：无应答连接 `rx_bytes==0`、
  同连接重发也不回 ⇒ **不是假人侧收包/解析丢失**，是服务端在这条连接上没回。但「服务端为什么没回」
  （C# 栈自身的 1000 并发上限，还是同机并发编译造成的 CPU 饥饿）**未归属**，必须空载窗口复测才能定。
  复现件：`load-20261011-162213/run-3`（865/1000）、`load-20261011-132401/run-4`（646/1000）。
- 95% 是**可复现的下界**（3 连跑取最差），不是把已知失败当通过：它把「波动区间」与「回归」分开——
  真正的回归（如 T-9 那类系统性丢弃，tier-500 179/500 = 35.8%）会被 95% 稳稳抓住（见《红检》）。

阈值与理由同时写在 `load_gate.ps1` 的 `Get-LoginThreshold` 与 `load_report.py` 的
`LOGIN_THRESHOLD_BY_MIN_TIER`（注释），二者必须一致；`load_report.py selftest` 有断言。

### 本机负载探针与「独占窗口」（owner 裁决 `82f8e0c3` ④）

`load_gate.ps1` 每档采 `hostload.ndjson`（CPU=`Win32_Processor.LoadPercentage` 均值 + 重型进程数
`rustc/cargo/cargo-clippy/msbuild`，口径照 tickbench `probe_load_window`），`load_report.py` 归算成
`report.json.host_load`（`cpu_mean/cpu_peak/heavy_procs_max/heavy_names_seen/loaded_window`），并写进
`SUMMARY.md` 的 verdict 表。**只标注、不判红。**

该 gate **必须在没有其它车道编译/压测的窗口跑**：tick P99 = 「服务端 rtime → 客户端收帧耗时」，
本机并发编译会让 P99 出现 125/201ms 这种离散度，且**目前无法归属**（C# 参考栈 vs 同机负载）。
`host_load.loaded_window=true`（CPU 峰 ≥ 40% 或 heavy 峰 ≥ 4）⇒ 该轮 P99 **未归属**，报告里必须写明
「待空载窗口复测」。`load-20261011-155529`（与 m2svr/wbevy 并行）、`load-20261011-162213`（与 wbevy 并行）
两轮即属加载窗口；安静窗口的 P99 复测登记为后续项。

### M5 tick 判据的现状（写实）

**可选稳态段（opt-in，默认 0=现行为；卡 `openmir2-tick-settle-gate-20261218`）**：
`load_report.py summarize --tick-settle-sec N` / `load_gate.ps1 -TickSettleSec N`（默认 0）。
- `N=0`：与旧口径逐字段一致（tick 统计从首个 `login_ok >= count` 行起，不输出 `tick_settle`/`tick_burst` 键）。
- `N>0`：取 `in_world` 首次达 `count` 的行 `t_inw`，再取首个 `t_ms - t_inw.t_ms >= N*1000` 的行 `settle_idx`；
  `tick_p50/p90/p99` 与 `judge`（200ms FAIL / 100ms WARN / P50 100ms 硬门阈值常量不变）按
  `settle_idx..last` 的 hist 差计算。另只**披露**（不参与 fails/warns）：
  - `tick_burst`：`ramp_idx..settle_idx` 的 hist 差，字段 `samples/p50/p90/p95/p99/gt200_count/gt200_pct/window_ms`
    （`gt200_count` = 桶值 >200ms 的样本数；百分比保留 4 位小数）。
  - `tick_settle`：`applied/settle_sec/reason/in_world_full_ms/settle_base_ms/settle_window_ms`
    （时间字段为相对首行 `t_ms` 的毫秒偏移；`settle_window_ms` 为 settle 行到末行的毫秒跨度）。
- **fail-closed**：`in_world` 字段缺失/非整数、从未达到 `count`、settle 窗口未到、或 settle 段之后无 tick 样本
  ⇒ `tick_settle.applied=false` 并写 `reason`，**保持全窗判据**（不得静默放松）。
- `load_gate.ps1` 把 `-TickSettleSec` 透传为 `--tick-settle-sec`；`>0` 时 TIER/RESULT 日志回显
  `tick_settle_sec`/`tick_settle_applied` 与 `tick_burst` 摘要，`load_gate_summary.json` 记 `tick_settle_sec`。

**判据（2026-11-22 起）**：tick P99 的 **FAIL 线 = 200ms（Owner 验收线）**，>100ms 只记 WARN；P50 ≤ 100ms 仍是硬门。
历史上 §6 M5 写的是「P99 ≤ 100ms」，此前在任何栈上都未稳定通过——C# 参考栈 1000 档实测 125/201ms
（加载窗口内，归属待空载复测）；待 Rust 栈接管后（M5 灰度）复测。另：`in_world` 实测只有 ~10%
（tier-500/1000 稳态 15~26）⇒ **不得**用这三档宣称「M5 三档：1000 假人在线」；「假人真正进世界」
是 M5 收尾缺口（归宿：卡 `openmir2-botsrv-world-evidence`）。

**实测（第 5 轮三次整命令，均 `-Repeat 3`）**：`load-20261011-155529`（与 m2svr/wbevy 构建并行）、
`load-20261011-162213`（与 wbevy 构建并行）、`load-20261011-165805`（带 host_load 探针；见
`tests/loadgate/README.md》第 5 轮结论` 的 3 连跑表）——tier-200/500 各轮全 GREEN；tier-1000 的**登录率**
通常 100%（A），但仍有**两条独立波动源**：① `tick P99` 在 tier-1000 上多轮越界（A：125/201ms）——加载窗口内
**未归属**，待空载复测（C6-3）；② 服务端在 1000 并发登录下会停摆不恢复（C r3：865/1000 无应答、`rx_bytes=0`）——
方向已证为服务端未回，触发条件未归属（C6-4）。两条都不归因于登录阈值，均已登记在
`tests/loadgate/README.md》第 5 轮遗留`；判据未授权改的不动。

### 探针样本缺口与落点偏置（F5，2026-10-11 第 5 轮登记）

`probe_sent`（探针实际发出的 `CM_TURN` 数）与 `samples`（稳态窗 tick 样本数）之间的缺口：

1. **落点偏置（主因）**：`RobotPlayer.ProbeActionTick` 的 `CM_TURN.Recog = MakeLong(_probeX,_probeY)`，
   而 `_probeX/_probeY` 是 `MarkInWorld`（收到本假人 `SM_LOGON`）时记下的**入图落点**；服务端
   `ClientChangeDir` 只在 `nX==CurrX && nY==CurrY` 时才回 `#+GD`。假人一旦移动（自动挂机/被推/切图），
   落点就不等于服务端坐标 ⇒ 该假人的后续探针**全部被服务端判 false**（发了不回 ack）。
2. **窗口边界**：稳态窗起点之前发出的探针不计入。

实测缺口（`probe_sent / samples`）：`load-20261011-155529` tier-200 621/569、tier-1000 1086/775；
`load-20261011-165805` tier-200 1206/916。⇒ tick P99 是「仍停在入图落点的那部分假人」的样本，
**不是全体 1000 假人**；与 `in_world`（覆盖基数）一起读。修法（按本假人当前坐标刷新 Recog）登记为后续项。

### 「同一命令多连跑」的表述（owner 裁决 `11dbde39` ③）

「两连跑 verdict 一致」的说法**作废**，改为「两连跑的**判定规则**一致（重跑不产生 GREEN/RED 翻转）」；
门禁按 `-Repeat N` 一次跑 N 轮并取最差。第 5 轮的 3 连跑 verdict 表见
`tests/loadgate/README.md》第 5 轮结论`。

## 红检（改坏必红）

- `load_gate.ps1 -SelfTestRed`：指向无监听端口 ⇒ 爬坡不可能完成 ⇒ 必须 `verdict=RED`（脚本自身退出 0 = 红检通过）。
- `load_gate.ps1 -SelfTestCriteria`（2026-11-15，A3）：**不启动服务**，伪造 `load_stats.ndjson` / `bots.log` /
  `bots.err.log` / `bots_runtime.json` / 白名单，走真实 `load_report.py summarize` CLI，断言 OOM / NRE
  （`internal_errors>0`）/ 非 0 退出 / 缺 `internal_errors` 字段都必红，干净对照仍 GREEN；
  白名单四牙（≤max 不红但报告列出 / >max 红 / 未列入红 / 缺文件为空红）；另用 `cmd.exe` 真实退出码测
  `Get-BotSrvRuntime` 的取证接线（含「门禁自己 Stop-Process 不算崩溃」）；**错误类别普查五牙**
  （缺 `error_census` 红 / fault 类别非 0 红并点名 / 多出未登记类别红 / 缺既有事件计数红 /
  operational `teardown_race` 非 0 不红但报告列出）；**scene_null 四牙**（0 也必须在
  `required_fields` 列出 / 1% ≥ 0.5% 无解释红 / 缺 `scene_rounds` 红 / `scene_list_race_skipped`
  非 0 红）。
- `load_gate.ps1 -SelfTestMemExtra`：extra 采样四牙（无栈）。**tooth0 钉在生产常量
  `$MemSampleExtraNames` 上**：自检采样名单由该常量派生（同一来源，不另建一份），并断言非空且与
  四个预期成员（`game-svr`/`game-gate`/`login-gate`/`sel-gate`）**集合逐值相等**（`-cnotcontains`
  大小写敏感；Ordinal 排序串复核，重复成员同样判不等）——清空 / 删成员 / 改名 ⇒ rc=1 并点名缺/多
  成员，而不是真机静默少采样而门禁全绿（2026-12-07，卡 `openmir2-botload-memextra-tooth-seam`）；
  tooth1 假进程六字段、tooth2 不存在进程零行、tooth3 外部变异清空自检名单 ⇒ tooth1 红。
- `BotSrv.exe --selftest-error-census`：**逐类注入 +1**（20 个类别，含 recv/run 的 null/index/other、
  socket 处理器/系统调用、证据链、进程级钩子）；负例（处理器不抛异常、ConnectionReset 等生命周期码不串类）；
  断言 JSON 键集合 == 类别表、`internal_errors == Σ(feeds_internal 类别)`、真实 `LoadMetrics.Init/Flush`
  落盘的 `error_census` 逐类数值一致。删任一计数器/类别必红（见 `docs/botsrv-error-census-20261115.md`）。
- `gate_stats_recompute.py --selftest`（卡 `openmir2-gate-noncritical-flood`）：读 game-svr 的
  `gate_stats.ndjson`（`MIR2_GATE_STATS_OUT`）做**只读账本复算**——首尾差分出窗口
  `drop_noncritical` / `noncritical_sent` / `coalesce_*`，按「丢弃率 >50% 且 top2 ident ∈ {10,41}」
  识别 turn 洪泛；`--expect-coalesce on|off` 校验合并开关与槽计数一致（on 零活动 / off 有计数都 RED），
  `--before/--after` 两跑对照（drop 下降只算读数，RED 只源于结构检查：缺字段 fail-closed、
  `coalesce_slots_max > 4096` 判有界性破坏）。字段名写死、不写死任何档位数字；
  服务内牙与设计见 `docs/gate-noncritical-coalesce-20261208.md`。
- `load_report.py selftest`：分位数正确 / **尾部敏感**（挪走 20 个慢样本 P99 必须 150→5）/ 登录没达阈值判红 /
  掉线分爬坡与稳态 / 内存斜率（线性 1MB/s vs 平坦 0）/ **阈值牙齿**（同一份 960/1000 产物：阈值 100 ⇒ RED、
  阈值 95 ⇒ GREEN，判定必须随阈值变）/ **残余丢包方向判据**（`rx_bytes==0` ⇒ 上游；`rx_bytes>0` 且无 `529` ⇒ 假人侧；
  分窗与重发对照计数）/ **internal_errors 阈值与缺字段 fail-closed** / **BotSrv 崩溃三项（OOM/退出码/事件）** /
  **窗口准入**（配置 `hold_sec` 与实测 `steady_window_ms` 双列；实测 <360000 ⇒ conclusion_valid=false，
  配置够也不放行；实测缺失 ⇒ fail-closed；均不改 verdict）。
- `load_gate.ps1 -SelfTestInWorldGate`（卡 `openmir2-loadgate-inworld-gate-60s`）：**不启动服务**，纯函数边界
  （90% of 500 = 450；449 fail、450 pass、缺读数/目标人数 0 ⇒ unknown）+ 合成夹具走真实
  `load_report.py summarize`（21/500 ⇒ `gate=fail` + 结论「无效(闸门)」且 `required_fields` 三项接入；
  470/500 ⇒ pass 且 conclusion_valid；缺字段/空输入 ⇒ unknown 不得判 pass）+ 栈闸门四态
  （`GameSrv`/`GameSvr`/路径 `M2GameSvr` 判 C#、`game-svr` 不判；日志缺 `START game-svr` 或含
  `GameSvr.exe` 均拒；显式日志缺失拒；不读日志且无 C# ok）+ 自动闸门秒（200/500/1000=70/130/230）
  + 生产退出码 rc=2。
  变异（纯函数恒 pass / 报告闸门恒 pass / 去掉 required_fields 接线）必红。
- 阈值本身的真实红检（原始输出见 `tests/loadgate/README.md》第 5 轮·红检`）：把 tier-1000 阈值**临时改回
  100%**（`load_gate.ps1 ... -LoginThresholdPct 100`，或对 `<100%` 的入库 ndjson 用 `load_report.py summarize
  --login-threshold 100` 重判）⇒ 该档必须 RED；阈值还原（95%）后同一份数据回到 GREEN。

## 实机踩过的坑（都已修，写下来免得重踩）

1. **开号必须在 `LoginSrv` 启动之前**：它在启动时把账号读进内存，之后再建的账号**登录时看不到**
   ⇒ 顺序必须是「只起 MySQL → 开号 → 起整栈」。`start-all.ps1 -Stop` 会把 MySQL 一起停掉，所以
   `stack_e2e.ps1 -ProvisionAccounts` 里单独起了 MySQL 再起整栈。
2. **MariaDB 的 `seq_1_to_N` 要有默认库上下文**：`INSERT ... SELECT ... FROM seq_1_to_1000` 会报
   `ERROR 1046 No database selected`，必须写成 `mir2_account.seq_1_to_1000`。
3. **子进程的 stderr 会被父进程的 `$ErrorActionPreference="Stop"` 当成终止错误**：表现为"整条链卡住/无输出"。
   `stack_e2e.ps1` 里所有子脚本调用统一走 `Invoke-Child`（临时 Continue + 只看退出码）。
4. **一档结束时成百上千假人同时断连 = 网关抖动**，而本工程实机证明过"网关抖动 → GameSvr 网关槽位
   `UserList` 置空 → 进世界玩家在 `SetGateUserList` 上 NRE 死循环"。所以多档连跑要加
   `-RestartStackPerTier`（`stack_e2e.ps1` 的多档路径会自动带上）：宁可每档多花 ~40s 重启，也不拿被污染的栈当基线。
5. **采样点要放在全局去重之前**：`ProcessActMsg` 里 `MShare.g_rtime` 是**跨假人共享**的去重值，
   采样若放在它后面，同一毫秒内其它假人的样本会被吞掉（`LoadMetrics.Tick()` 放在其前）。
6. **登录成功计数别抓日志行**：BotSrv 的「帐号登录成功！」只在"无无期限提示"分支打印 ⇒ 会漏计数。
7. **同一栈上连跑两档会被网关抖动污染**（2026-10-10 实测）：第一档结束时成百上千假人同时断连，
   第二档的假人**能登录但进不了世界**（日志里「成功进入游戏」= 0，`tick_samples` 恒为 0）。
   与设计文档记的"网关抖动 → GameSvr 网关槽位 `UserList` 置空"同源。⇒ 档位之间必须整栈重启
   （`-RestartStackPerTier`；`stack_e2e.ps1` 多档自动带上）。**看到"登录 100% 但 tick 样本 0"先查这个**。
8. **假人进图后挂机定时器会被停掉**：PlayScene 的 `SM_NEWMAP` 分支执行
   `TimerAutoPlay.Enabled = false`（"地图跳转，停止自动挂机"），此后假人静止 ⇒ 没有动作 ⇒ 收不到
   `#+GD` ack ⇒ tick 样本恒为 0。已在 BotSrv 加 `EnsureAutoPlay()`（**不 toggle**；`OpenAutoPlay()` 是开关，
   压测里盲调会来回切）并在 `ClientManager.RunAutoPlay` 每轮重臂。
9. **假人工具自己会崩，而且崩一次废一档**：实测两处——`TMap.CanMove` 只挡负方向不挡上界（挂机走到
   地图边界外越界）、`RobotPlayer.AttackTarget` 解引用共享全局态 `MShare.MySelf`（地图切换窗口为 null，
   调用点守卫挡不住**竞态**）。两处已补守卫；另外 `AppService.Run` 每轮包 try/catch 并把异常计数写进
   `load_stats.ndjson.internal_errors`（前 20 条打日志）——**压测进程不许被单个假人打死**。
   `internal_errors > 0` 现在是**硬判据 RED**（2026-11-15 起，默认容忍度 0），唯一放宽通道是按类别评审的
   `internal-errors-allowlist.json`；top 类型/堆栈见 `report.json.internal_error_diag`，别只看 P99。
   **「数了 N 条」不等于「可诊断」**（卡 `openmir2-botsrv-errorstack-diagnosable`）：报告新增
   `internal_error_diag.{logged_blocks,typed_blocks,untyped_blocks,stacked_blocks}` 与
   `error_census.diagnosability`（`required_fields.internal_errors_diagnosable` 显式列出）。
   `internal_errors > 0` 但样本里抽不出异常类型（只有 `[ERR] <msg>`）或没有 `   at ` 堆栈帧
   ⇒ `diagnosable=false` 并判红；`internal_errors <= 0` 时该维度不适用、不误报。
   C# 侧对应修复：`src/OpenMir2/LogService.cs` 的 `Error(Exception)` 用正确序
   `Logger.Error(ex, ex.Message)` ⇒ **C# 服务日志现含异常类型与堆栈**（此前被 Serilog 泛型重载
   静默吞掉，45 处单参异常调用点同时受影响）。
10. **别用"杀任务树"的方式停外层脚本**（2026-10-10 实测）：编排脚本是被后台任务启动的话，
    停任务时可能连带把 mysqld / 网关一起带走 ⇒ 下一档假人全部"连上后被关闭连接"
    （LoginSrv 日志里 `Unable to connect to any of the specified MySQL hosts`）。栈的生命周期要与
    编排脚本的生命周期解耦（用 `start-all.ps1` 前台起完即退出，子进程独立存活）。

## 已知限制与下一步（2026-10-10 首轮结论）

> ⚠️ **本节是 2026-10-10 首轮的观察与推测，多处判断已被下一节《2026-10-11 复跑结论》推翻/取代**——
> 优先读那一节：零样本的根因已经定位到三处（并已修复、已复跑复现阳性样本），不再需要"探针+负载分离"那条规避路线。

**能测的**：登录成功率、连接/掉线、各服务进程内存曲线（这三项在 20 与 200 档都真实取到）。

**② 已实现动作探针（`ProbeActionTick`，本批新增）——但端到端验证仍受环境阻塞**：
探针 `MIR2_BOT_ACTION_PROBE=1`（默认开，`-ActionProbeMs` 可调）在假人**进世界后**每 N ms 发一个 `CM_TURN`，
只依赖本假人自己的 socket 与 `DScreen`（**不碰 `MShare` 共享世界态**）⇒ 服务端回 `#+GD/<rtime>!` ⇒ 有 tick 样本。
它在 `DScreen.CurrentScene == PlayScene` 时才发，所以**前提是"进得了世界"**；本机当前这一栈在进世界这一步失败
（实测证据：200 档 47 个假人走到「准备进入游戏」后，RunGate 7200 直接关连接 398 次 ⇒ 无 `+GD` ack）。
进世界失败与"批量断连污染网关槽位"同源，需要**干净栈**；本机内存吃紧（系统已终止过一次后台整栈重启），
三档实测待环境恢复后按 `stack_e2e.ps1`（多档自动整栈重启）重跑。

**已知的第二个待查项（本批新发现，未定性）**：该轮 47 个假人已走到选角/进游戏阶段，但 `LoadMetrics.LoginOk()`
计数仍为 0 ⇒ 说明"登录成功"这条路径**不止我挂钩的那一处**（或者这批账号走的是另一分支）。
只影响"登录成功率"这一项读数的完整性，不影响 tick 探针。

**结构背景（为什么需要探针而不是直接开挂机）**：
BotSrv 的挂机/移动层建立在**跨假人共享的全局态**上（`MShare.MySelf` / `MShare.AutoMove` / `MShare.MapPath` …），
只有"登录→选服→选角→进世界"这条链路是无状态的；世界内的"动作"层无法让 N 个假人各自动作。实测证据（20 档）：
- 假人**进得了世界**（`成功进入游戏` = 7/20 ✓）、无崩溃、无兜住异常；
- 但 `开始自动挂机` = 0、`+GD` ack **0 条** ⇒ `tick_samples = 0`（`MShare.MySelf` 是人人都想写的那一个全局变量）；
- 假人还会被怪打死（`啊,我死了`）后停止动作。

⇒ 两条可行路线（**推荐第二条**）：
1. **一进程一假人**：每个假人独占进程 ⇒ 各自持有自己的全局态。200/1000 个进程对内存压力很大（本轮实测已因内存被系统终止过一次后台栈重启）。
2. **探针 + 负载分离**（推荐）：**动作/tick 探针**用真客户端（`D:\MirClient-run`）+ 已有的进程内 hook
   （`tools/capture/clienthook`）——它天然产生真实动作与 `+GD` ack；**负载**用假人（登录/连接/世界占用）。
   两侧口径不变（探针量的仍是同一条线上字节 `#+GD/<rtime>`），而且这正是"真实客户端行为"的更硬证据。
   代价：探针需要 GUI 客户端在跑，且**每档要换干净栈**（见坑位 7）。

数据完整性提醒：`load_stats.ndjson` 里 `internal_errors > 0` 时说明假人侧有异常被兜住，要连同 P99 一起看。

## 2026-10-11 复跑结论：零样本的**三处根因**（已修，附证据）

上一节的推测（"进不了世界需要干净栈 / 走真实客户端 + hook 的负载分离路线"）**不是根因**。用 A/B 实跑定性如下，
三处都在**假人工具侧**（`src/BotSrv/**`，走 `whitelist T-6` 登记），oracle 一行未改：

1. **探针抢在网关登录握手之前发包 ⇒ 网关按坏首包 `Kick(1)`（决定性证据）**
   探针原来的武装条件是 `DScreen.CurrentScene == PlayScene`，而该标志在收到 `SM_STARTPLAY` 时就置上了，
   **早于** `SendRunLogin()`（往 7200 写的 `**account/chr/...` 登录串）。于是同一秒内 `CM_TURN` 可能先落线，
   网关把这条当首包去解登录串 ⇒ 失败 ⇒ `src/GameGate/Services/ClientSession.cs` 的
   `ClientLogin(...); if (!success) { LogService.Info("客户端登陆消息处理失败，剔除链接"); Kick(1); }` 重置连接。
   **A/B 证据（同一栈、20 假人）**：探针开 ⇒ `成功进入游戏 = 0/20`、连接被重置、进程随后爆栈（见 2）；
   探针关 ⇒ `成功进入游戏 = 8/20`、`0` 次断连、无崩溃。
   **修法**：探针改为**收到 `SM_LOGON`（服务端确认进世界）才武装**，且发送前确认本连接仍连着。

2. **错误路径重入 ⇒ 栈溢出打死整个 BotSrv 进程（一份数据全废）**
   `ScoketClient.SendText` 在已坏的 socket 上抛 `SocketException` 时会**同步**回调 `OnError`，而
   `RobotPlayer.SocketError` 的 ConnectionReset 分支会去 `LoginOut() → SendClientMessage() → SendSocket() → SendText()`，
   于是同一个调用栈里递归：`SendText → SocketError → LoginOut → SendSocket → SendText → …`。
   **证据**：`tier-20/bots.err.log` 开头 `Stack overflow. Repeat 134 times: … at ScoketClient.SendText / RobotPlayer.SendSocket /
   SendClientMessage / LoginOut / SocketError`，`bots.log` 里 `退出游戏`＋`关闭连接` 各 **1742** 次（= 递归次数），
   进程退出 ⇒ 那一档 `load_stats.ndjson` 只剩 Init 一行。
   **修法**：`SocketError` 加重入闸门（一次错误 = 一条记录 + 该假人退场），并对 refused/reset 先摘 `IsConnected`。

3. **探针把 Recog 当时间戳用 ⇒ 服务端每个动作都判 false，回不了 `+GD`**
   修好 1、2 之后仍是 0 样本，但 `probe_sent=360` 已发出 ⇒ 问题在服务端不认这条动作：
   `WorldServer.ProcessUserMessage` 对 `CM_TURN` 走 `SendMsg(Ident, Tag, LoWord(Recog), HiWord(Recog), 0)`，
   于是 `X = LoWord(Recog)`、`Y = HiWord(Recog)`、方向 = `Tag`；而 `PlayObject.ClientChangeDir`
   只有在 `nX == CurrX && nY == CurrY` 时才 `SendSocket(M2Share.GetGoodTick)`。探针原来塞的是
   `MakeMessage(CM_TURN, now, 0, dir, 0)`（Recog = 时间戳）⇒ 永不相等 ⇒ 无 ack。
   **证据**：修前 `probe_sent=360 / tick_samples=0`；改成 `MakeMessage(CM_TURN, MakeLong(X, Y), 0, dir, 0)`
   （X/Y 取 `SM_LOGON` 里服务端给本假人的落点）后 ⇒ `samples=326`、`P99=0ms`。
   C3 金标准里那条 `CM_WALK` 的 `Recog=0x026B011F` 就是坐标 `X=287,Y=619`，不是时间戳（早先注释读错了）。

### 复跑后的口径补充（读报告时一起看）

- `load_stats.ndjson` / `report.json` 新增三个字段：`in_world`（收到 `SM_LOGON` 的假人数 = **tick 样本的覆盖基数**）、
  `probe_sent`（探针实际发出的动作数）、`internal_errors`。`in_world / 档位人数` 就是 `world_ok_pct`。
  **为什么必须一起看**：tick 样本只可能来自进世界的假人；本工具的假人世界态建立在**跨假人共享**的 `MShare.*` 上，
  实测 200 档只有 ~10%（21/200）的假人能真正进世界 ⇒ tick 样本是"少数人身上量的"，样本量而不是分辨率是它现在的短板。
- **缺 tick 样本默认判 RED**，与 `--criteria` 解耦：`load_report.py` 的"缺样本"由独立开关
  `--allow-missing-tick`（`load_gate.ps1 -AllowMissingTick`）管辖；放行时报告里会写
  `tick_missing: true` / `tick_missing_acknowledged: true` / `missing_tick_note: 本次未采集 tick P99`。
  没有这个开关，`--criteria login,conn` **不再**能把 0 样本产物变成 GREEN（`load_report.py selftest` 有回归断言，
  把判定改回旧写法立刻红）。
  **缺因必须点名**（卡 `openmir2-loadgate-tick-sample-missing`）：缺样本时报告带 `tick_missing_cause` ——
  `ack_without_valid_rtime`（GD ack 帧已到 BotSrv，但 rtime 为空/解析失败(0) ⇒ 不记样本；负 rtime 是线上形态
  （int32 开机毫秒 2^31 后为负）、照常采样不算缺样本——卡 `openmir2-loadgate-rtime-negative-tick`）、
  `probe_not_armed_or_not_in_world`（探针没武装/没进世界）、`no_ack`（探针发了动作但一帧 ack 没回）、
  `counters_missing`（计数缺失/不可用，fail-closed）；`fails` 文案同时带
  `act_frames / good_tick_frames / probe_sent / tick_samples` 四个计数，`--allow-missing-tick` 的
  `missing_tick_note` 也带同一缺因。判定语义（缺样本默认 RED、开关放行）不变。
- **多档连跑必须 `-RestartStackPerTier`（含第一档）**：本脚本用的是 `Restart-Stack`，
  它**不能**把 `start-all.ps1` 的输出接成管道再等它退出——服务进程会继承管道写端，父进程退出后管道不关闭 ⇒
  调用方永久挂住（上一批"多档连跑要杀任务树"的真因）。现在的做法：stop 重定向到文件、start 用独立进程起、
  **只等端口就绪**。

## 2026-10-11 第 4 轮：跨轮幂等 + 登录上限根因（T-9）+ 越界（T-10）+ `2>&1` 挂死

`tools/e2e/stack_e2e.ps1 -ProvisionAccounts -LoadTiers 200,500,1000 -SkipFlow -StopStackAtEnd` 连跑两轮：

| 轮 | 产物目录 | tier-200 | tier-500 | tier-1000 | 开号 |
| --- | --- | --- | --- | --- | --- |
| A | `tests/loadgate/load-20261011-121254/` | GREEN | GREEN | GREEN | `account=1000` |
| B | `tests/loadgate/load-20261011-121953/` | GREEN | GREEN | GREEN | `account=1000`（未增长） |

两轮三档全部 `login=100% / conn_lost_steady=0 / samples>0 / internal_errors=0`，verdict 完全一致。

### 1. tier-500/1000 登录爬坡上限 = **假人侧丢弃**，不是服务端吞吐（已修，T-9）

第 3 轮把上限归因为"服务端/客户端并发上限 ~350-390"，**错了**。第 4 轮把假人侧观测补全后，tier-500 的
`load_stats.ndjson` 直接给出反证：`ident_counts[529]=500`（服务端对**全部** 500 个假人回了 `SM_PASSOK_SELECTSERVER`）
而 `login_ok=179=ident_counts[520]=ident_counts[530]`（只有 179 个被假人处理）⇒ 丢包 100% 在假人侧：
`RobotPlayer.Operate.DecodeMessagePacket` 的"登录期响应"闸门用的是**跨假人共享**的 `MShare.MySelf == null`，
第一个假人 `SM_LOGON` 把它置上后再不为 null ⇒ 其余假人的登录响应全被静默丢弃。
改成本会话的 `!_inWorld`（`MarkInWorld` 在收到本假人自己的 `SM_LOGON` 时置位）后，三档 100% 登录（T-9）。

### 2. 开号跨轮幂等（第 3 轮已修，本轮复核）

`account.Account` 无唯一索引 ⇒ 幂等只能在开号 SQL 里用 `WHERE NOT EXISTS`（内容冻结不许加唯一索引，见 T-7）。
本轮两连跑日志均为 `BULK_OK ... account=1000 protection=1000`，**不再每轮 +1000**。

### 3. 自动挂机越界 ⇒ `internal_errors` 非零（已修，T-10）

T-6 只给 `TMap.CanMove` 补了上界守卫；`GetDoor`/`IsDoorOpen`/`CanFly`/`OpenDoor`/`CloseDoor` 仍会在
地图右/下边界外越界。tier-1000 稳态每 tick 抛 `IndexOutOfRangeException`（`internal_errors` 线性增长到 1667）；
加完整堆栈定位到 `TMap.GetDoor ← RobotPlayer.CheckDoorAction ← ProcessActionMessages` 后统一补 `InMapRange`（T-10）。

### 4. `2>&1` 收集子进程输出 ⇒ 整条命令跑完却不退出（工具链第三处同源坑）

`stack_e2e` 原来用 `$out = & powershell ... -Command ("& '<load_gate.ps1>' ...") 2>&1` 收集压测档位输出。
`2>&1` 建的是**管道**；load_gate 用 `Start-Process` 起的**长驻服务**（GameSvr/网关/MySQL）会继承管道写端，
于是父进程要等 EOF，而 EOF 要等所有服务死 ⇒ **summary 已落盘、栈还在跑、命令永不返回**（104822/105943 与上一轮遗留的
`stack_e2e` 进程都是它）。改为直接继承 stdout（`& powershell -File ...`，不建管道）后，两轮命令都自行退出。
**注意**：若在外部用管道包 `stack_e2e`（如 `... | tee log`），同样会因服务进程继承管道而挂住——请重定向到文件。

## 2026-10-11 第 6 轮（卡 `openmir2-botsrv-world-evidence`，T-12）：进世界证据只认本连接 + F3(a)/F4 收口

原始件全在 `tests/loadgate/botsrv-world-evidence-20261011/`（含 README + ndjson + report.json + BotSrv 日志）。

### 1. F4：挂机只对本会话已进世界的假人执行（`autoplay_pre_world` / `autoplay_skipped_pre_world`）

`RunAutoPlay` 原来只看跨假人共享的 `MShare.MySelf != null`：任意一个假人进世界后，其余**未**进世界的假人也被挂机，
脚本写在共享态上 ⇒ **按 bot 名记的挂机日志不能当作「该假人进世界」的证据**。T-12 把门换成**本会话** `RobotPlayer.InWorld`
（`SM_LOGON` 时置位），并在 `load_stats.ndjson` 分账：

- `autoplay_in_world`：本会话已进世界的挂机轮次（修复后只有它执行）；
- `autoplay_pre_world`：本会话未进世界却仍跑挂机的轮次 —— **修复后必须为 0**；>0 只可能来自
  `MIR2_BOT_LEGACY_SHARED_AUTOPLAY=1` 的「改前」对照组；
- `autoplay_skipped_pre_world`：修复后未进世界被跳过的次数。

同一批 20 假人：改后 `in_world=20/20, autoplay_pre_world=0, skipped=939`；改前对照组
`in_world=11/20, autoplay_pre_world=529`（§见证据 README 的 §1/§4；20 而非 200 的原因=当时端口被 m2svr 真机夹具占用）。

### 2. F3(a)：第三条假人 `CM_ADDNEWUSER` 后无应答 = T-9 的同一根因（已修）

`CM_ADDNEWUSER` 的应答（`SM_NEWID_SUCCESS/FAIL`）与登录应答走**同一个** `DecodeMessagePacket` 分支；
T-9 之前该分支的判据是跨假人共享的 `MShare.MySelf == null`，前一个假人进世界后就不再处理后续假人的应答
⇒ 02:59 冒烟里第三条的注册应答被静默丢弃。换成**本会话** `!_inWorld` 后消失。观测（T-12）：`register_sent` /
`register_send_closed`（注册包发出/丢弃）落 `load_stats.ndjson`，服务端回没回看既有 `ident_counts[504/505]`。
证据：3 假人冒烟 `register_sent=3`、`ident_counts[504]=3`（`505=0`）、`in_world=3`。

### 3. 牙齿（改坏必红）

`run_bots.ps1` 新增 `-RequireWorld`：要求 `in_world == Count` 才 GREEN（默认关；M5 三档只有 ~10% 不能当默认阈值）。
BotSrv 新增测试钩子 `MIR2_BOT_SUPPRESS_INWORLD=<0 基序号>`：命中的假人照常进世界，但**不计** `in_world`
（`in_world_suppressed` 可见）。抹掉 3 假人里第 3 个的证据 ⇒ `in_world=2/3` ⇒ `-RequireWorld` **RED**；
不抑制 ⇒ **GREEN**。`load_report.py summarize --world-threshold PCT` 提供同一判据（`selftest` 里也有它的牙齿项）。

### 4. report.json 的在线/基数语义

`online_bots`（= `in_world`）/ `online_base`（档位人数）/ `online_source`；另落
`in_world_suppressed`、`autoplay_*`、`register_*`。**`in_world` 的语义 = 该假人本连接收到 `SM_LOGON`**（不是
「本地切到 PlayScene」、也不是共享 `MShare`）。默认不按它判红，除非显式 `-RequireWorld` / `--world-threshold`。

## 2026-12-09 A3⑤ churn（登出/重登混合负载；卡 `openmir2-botload-logout-churn-device-impl`）

设计件 `docs/botload-logout-churn-design-20261208.md`（设计 head `93e1eae0e`）。给 `load_gate` 增加一个
**与稳态负载并行的逐会话 churn**：C 个会话各自循环 `login → 进世界 hold → 登出 → 重登`，与 S 个稳态假人同栈混跑。
默认 `-ChurnCount 0` ⇒ 装置不启用：`load_stats.ndjson` **不输出任何 churn 键**（`StatsLine` 里 23 个 churn 键整块包在 `if (MShare.g_boChurn)` 内），`report.json` 不写 `report.churn` 块，`-Criteria` 也不自动追加 `churn`；稳态字段与引入 churn 前逐键一致（已用 `Churn=false` 冒烟核 0 个 churn 键）。`load_gate.ps1` 仍解析新增参数、但只有 `-ChurnCount > 0` 时才打印 `CHURN_*` 行并追加 churn 判据。

```powershell
# 1000 档稳态 1000 + churn 32（N=1032）；窗口计划见设计 §6（WINDOW-PENDING）
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -Tiers 1000 -HoldSec 420 `
  -ChurnCount 32 -ChurnPeriodSec 60 -ChurnHoldSec 10 -ChurnMode mixed -ChurnReloginDelayMs 500 `
  -ChurnDurationSec 120
# 清理窗专轮（5s 清理窗并发）：kick_window_hits 必须 > 0
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -Tiers 1000 -HoldSec 420 `
  -ChurnCount 32 -ChurnMode drop -ChurnReloginDelayMs 0 -ChurnDurationSec 120
```

编排（设计 §4.1）：稳态 BotSrv 先起 → 到 `-RampTimeoutSec` 内 `login_ok >= ramp_target` → 再起 **churn BotSrv**
（`ChrCount=C`、`LoginAccount` = `<Prefix>` 的 **churn 裁短基名**（默认 `loadbot` ⇒ `loadbotch`，见下节
「账号名上限预检」）、`MIR2_BOT_ACTION_PROBE=0`、输出到 `<tier>/churn/`）
→ 到 `-ChurnDurationSec` 先停 churn、再停稳态。`-ChurnDurationSec 0` 跟随 `-HoldSec`。

**计数（BotSrv `load_stats.ndjson` 同行新增键）**：`churn_cycles_started / churn_logouts_sent /
churn_socket_closed / churn_relogin_ok / churn_relogin_fail(+`_refused/_timeout/_rejected/_other`) /
churn_first_login_ok / churn_in_world_current / churn_inflight(+`_close`/`_relogin`) /
churn_kick_window_hits / churn_cycle_ms_{last,min,max,sum,count} / churn_max_inflight`。

**守恒（每行同刻快照；越界一律 PREREQ）**：

| 等式 | 残差 | 界 |
| --- | --- | --- |
| `cycles_started = socket_closed + inflight_close` | `res_cycle_chain` | 0 |
| `socket_closed = relogin_ok + relogin_fail + inflight_relogin` | `res_relogin_chain` | 1 |
| `login_ok = first_login_ok + relogin_ok + 在途首登` | `res_login_ok` | `max_inflight := C` |

**判据三态（`-Criteria` 自动含 churn；报告 `report.json.churn`）**：
- **PREREQ（rc=2 inconclusive，绝不判绿）**：缺 churn 统计/字段、`cycles_started==0`、进度不足
  （`progress_expected = C × floor(min(观测窗,Duration)/Period) × 0.5`）、`cycles>0 ∧ relogin_ok==0` 硬门、
  观测窗 < Duration 或 < 2 周期、状态机全窗卡死、守恒越界。
- **RED（rc=1）**：`churn_relogin_fail > 0`；`relogin_ok < cycles_started − C`；稳态判据 RED 照旧（churn 不得掩盖）。
- **显式列出不判红**：`churn_kick_window_hits`（0 也列）；`==0 ∧ ReloginDelayMs>=5000` ⇒ 标
  `churn_kick_window_unknown`，该轮不作为 A3⑤ 证据。

**fail-closed 唯一层（设计 §4.2 T6）**：`Churn=true` 且有效抖动 <= 0 ⇒ BotSrv **启动即拒**（`ChurnJitterMs=0`，
文案与 `load_report.py` 的 `churn_config_error` / `--selftest-loadmetrics` 逐字一致）。抖动默认
`ChurnPeriodSec*250`（四分之一周期），防「C 个会话同刻重登造装置自假风暴」。

**牙**：`python tools/botload/load_report.py selftest` 含 A3⑤ churn 判据 T1–T6（装置未转/登出没发生/
relogin 失败/守恒坏/只给稳态/抖动非法）；`BotSrv.exe --selftest-loadmetrics` 含配置校验与守恒计数（同文案）。
真机 T3 变体与 drop 档清理窗证据属 **WINDOW-PENDING**（设计 §6），窗口回填前不得把 A3⑤ 标成覆盖。

**review 614298e4 处置（2026-12-09）**：
- **P2-1 采样容差**：观测窗判据留 `CHURN_WINDOW_TOLERANCE_SEC = 10.0`（≥1 个 5s flush + 启动余量），
  `观测窗+容差 < Duration` 或 `< 2 周期` 才 PREREQ；牙补「真实栅格形态 0→115s + Duration=120 ⇒ pass」
  与负对照「0→100s ⇒ PREREQ」。
- **P2-2 RED 优先**：churn PREREQ 一律不得覆盖稳态 RED。`load_report.py` 的 `apply_churn_verdict()` 在
  tier 已 RED 时只置 `churn_prereq_suppressed_by_steady_red`、不改 verdict/rc；`load_gate.ps1` 的
  `Exit-WithGateResult` 用**原始档报告**判 `anyTierRed`，RED ⇒ rc=1，仅稳态非 RED 时 churn PREREQ ⇒ rc=2；
  churn PREREQ 不再 break 整轮（后续档照跑）。牙：`-SelfTestChurnRc`（无栈）断言
  「稳态 RED + churn PREREQ ⇒ rc=1/RED、无 churn_prereq」与「稳态 GREEN + churn PREREQ ⇒ rc=2/INCONCLUSIVE」。
- **P3-1 默认关闭**：见上节（churn 键/块/判据仅在启用时出现）。
- **P3-2 偏差登记**：churn 块只判**自身采集窗**（`--churn-duration-sec`）；设计里「观测窗 < 360s ⇒ 不结论」
  由**稳态窗口/in_world 门**（`window.conclusion_valid`）继续强制，churn 块不重复实现 —— 登记的偏差，
  理由：churn 轮 Duration 常见 120s < 360s，若在 churn 块套 360s 会把设计内的短轮自判 PREREQ。
- **P3-3 输出目录回退**：churn BotSrv 启动前临时把 `load_out.conf` 指向 churn 目录、启动后还原，
  并回读 `churn/bots.log` 的「压测采集: 输出目录=」核对该目录；不符 ⇒ `CHURN_OUTDIR_MISMATCH` + PREREQ。
- **P3-4 duration 夹紧**：`-ChurnDurationSec` 超过剩余 hold 时夹紧，打印
  `CHURN_DURATION_CLAMPED requested/hold/effective`，`report.json.churn` 同时写
  `duration_sec`（实际）与 `requested_duration_sec` + `duration_clamped`。
- **P3-5 文案**：启动日志改为「1009后断开={N}ms」。
- **P3-6 Done 分支**：会话到 `MaxCycles` 收尾（Done）时同步销 `churn_in_world_current` / 会话在册标记，
  不再把已退出会话计入 in-world。

## 2026-12-10 账号名上限预检（卡 `openmir2-churn-rig-account-name-limit`）

**缺陷**：churn 组旧账号基名 `<Prefix>churn` + BotSrv 追加序号（`AppService.cs:264-266`
`LoginId = LoginAccount + g_nLoginIndex`、`ChrName = LoginId`）⇒ 默认前缀下生成 `loadbotchurn0..31`
= **13–14 字符**，超 oracle 账号上限 **4..=12**（C# `src/GameGate/Services/ClientSession.cs:1092` / Rust
`mir2-rs/bins/game-gate/src/login.rs:131` 同一判定），登录帧被 gate 直接拒绝 ⇒ 整条 churn 臂不可判。

**修复（装置侧，两件）**：
1. **churn 基名自动裁短**：`Get-ChurnAccountBase` 按 `ChurnCount-1` 的序号位数预算，后缀取
   `churn`→`ch`→`c` 中最长且装得下的，仍装不下则截断前缀后接 `c`（基名以字母结尾 ⇒ 与稳态
   `<Prefix>+数字` 不重号）。默认前缀：`loadbot`+`ch` ⇒ `loadbotch0..31` = 10–11 字符；
   `-Prefix ch` ⇒ `chchurn0..31` = 8–9 字符；`ChurnCount=100`（序号位数 2：最大 99）时
   `loadbotch99` = **11 字符**（digits=2、11 字符，≤12）。
2. **起窗前 fail-fast 预检（进 rig 正式路径）**：`load_gate.ps1` 在 **构建/起栈之前**按本次实际
   `-Tiers`/`-ChurnCount`/`-Prefix` 生成全部账号名并预检长度（4..=12）与字符集（`[A-Za-z0-9]+`）。
   正常打 `ACCOUNT_PRECHECK prefix=… churn_base=… names=… maxlen=… limit=4..12`；违规逐个打
   `ACCOUNT_PRECHECK_RED role=steady|churn name=… len=…`（前 20 条）并 **rc=2**，不构建、不起栈、不起 bot。
   预检在默认 `$OutDir` 创建**之前**执行（P3-followup ①）⇒ 红灯跑不留空 `tests/loadgate/load-<ts>/`。

   **字符集口径差异**：oracle 两锚（C#/Rust）**只查长度** 4..=12、不判字符集；本预检额外要求
   `[A-Za-z0-9]+` ⇒ **严于 oracle**：含 `-`/`_` 等字符的前缀会被预检拒（rc=2）。

   **-Prefix 限定**：默认 `loadbot` 与纯字母数字前缀行为不变；`-Prefix` 含 `-`/`_` 等 `[A-Za-z0-9]`
   以外字符时会被预检拒——这是装置侧比 oracle 更严的字符集检查，不是 oracle 行为。

**用法/证据**：
```powershell
# 无栈自测（旧前缀红 / 新前缀绿 / 长度边界 3红·4绿·12绿·13红 / 非法字符红 / 稳态全绿）
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -SelfTestAccountNames
# 预检负例（3 字符名）⇒ ACCOUNT_PRECHECK_RED + rc=2，零进程、零输出目录
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -Prefix ab -Tiers 3 -ChurnCount 32
```
稳态臂（`<Prefix>0..Tiers-1`）与既有 **默认/纯字母数字 `-Prefix`** 参数、C# oracle 臂（`-StackKind oracle`）行为不变：
预检对两臂用同一份名字计划；`-ChurnCount 0`（默认）既不改稳态名字，也不改任何既有输出。
（`-Prefix` 含 `-`/`_` 等字符时会被预检拒，见上「-Prefix 限定」——这条限定取代早前笼统的「-Prefix 行为不变」。）

## 2026-12-10 tier 逐帧抓包（可选，默认关；卡 `openmir2-csharp-loadqueue-window-observability` ③）

```
# 单档抓帧证据（仅帧证据档；bot→本地代理→栈，档目录落 frame-capture/ + capture.jsonl）
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -Count 200 -HoldSec 120 ^
  -FrameCaptureDir E:/tmp/framecap            # 代理端口自动挑空闲；也可显式 -FrameCaptureProxyPort 16320
# 纯函数自测（无栈）
powershell -ExecutionPolicy Bypass -File tools/botload/load_gate.ps1 -SelfTestFrameCapture
```

- **默认关时零行为差**：`-FrameCaptureDir` 为空 ⇒ 不建目录、不起代理、bot 仍直连 `-Address:-Port`，
  tier 产物清单与现版逐字节相同（自测断言：空 Dir ⇒ plan=null、产物清单为空）。
- 开态复用 `tools/capture/mir2_proxy.py`（`--out <tier>/frame-capture --map <proxy>=<Address>:<Port>
  --bind 127.0.0.1 --spin-source-ip`）与 `GoldenExport --session <dir> --out <dir>/capture.jsonl`；
  BotSrv 的 Address/Port 改指 `127.0.0.1:<proxy>`，churn 配置同步。代理在停 BotSrv 后收尸并导出，
  导出失败 **fail-closed**（throw，rc 非 0），不留“看起来像证据”的空档；异常路径由 `trap` 杀代理。
- ⚠️ **代理档只用于帧证据**：经代理的 tier 不得用于容量/时延判据（M5–M8、p99）——多一跳会改变
  时延口径。容量档必须走直连（不带 `-FrameCaptureDir`）。
- **L2 判据比较口径**：忽略 `ts`/时钟，只比较有序 (dir, ident, param, tag, series, body_sha256) 序列；
  `recog` 归一化、`+GD` 载荷按 mask 处理（与 `judge_window.py` 的 `_stream_slice` 同口径）。
- 设计取舍：B（进程内缝直接抓帧）**未做**——在 GameSrv 内插抓帧点会把序列化/缓冲路径搅进
  生产代码，字节等价风险不可证；C（仅当代理档被证明改变帧序）为 fallback。

## RF-3：run_bots `-ConnectStaggerMs` 与统一预热入口 `preheat.ps1`（2026-12-15）

- `run_bots.ps1` 增 `[int]$ConnectStaggerMs = 3000`：**显式传才写入** AppSetting `BotPlay.ConnectStaggerMs`；
  不传 ⇒ 不写该字段（与旧 AppSetting 逐字段相同，BotSrv 默认 3000 保持兼容）。合法范围 `0..3600000`，非法 exit 2 且不写文件。
  批量预热/压测显式传 `-ConnectStaggerMs 20`。`-SelfCheckNoStack` 覆盖该参数（缺省不写/20/0/3000/非法抛错）。
- 统一预热入口 `tools/botload/preheat.ps1`（替代 D M1 散落的一次性 `preheat2.ps1`/`preheat3.ps1`/`mem-sampler.ps1`）：
  ```powershell
  # 无栈自检
  powershell -NoProfile -ExecutionPolicy Bypass -File tools/botload/preheat.ps1 -SelfCheckNoStack
  # 预热（alt 剖面 Port 17000；detached 建议 Start-Process 重定向，详见脚本 .DETACHED 说明）
  powershell -NoProfile -ExecutionPolicy Bypass -File tools/botload/preheat.ps1 `
    -Prefix dbot -Count 50 -Port 17000 -ConnectStaggerMs 20 -TimeoutSec 300 `
    -LogFile E:/UserTemp/preheat50.log
  ```
  参数：`-Prefix/-Count/-TimeoutSec/-ConnectStaggerMs/-ExpectNewChars`（缺省 -1=Count；重复预热已有模具时传实际新增数）、
  `-Port/-Address/-ServerName/-NewAccount`、内存护栏 `-BotHeapLimitGB/-MemKillThresholdGB`（别名 `-MemGuardGB/-MemGuard`）/
  `-MemKillThresholdCeilingGB`、`-LogFile/-Summary/-RepoRoot`。
  行为：AppSetting **只**由 `run_bots.ps1 -WriteConfigOnly` 生成并回读校验；BotGuard 注入堆上限+看门狗（零护栏拒绝启动）；
  起 BotSrv 到 `StopAfterCharCreated`；输出 JSON（`char_created`/`login_ok`/`in_world`/`elapsed_s`/`timed_out`/`max_priv_*`/`max_ws_*`/
  `mem_guard_breach`/`protection_*`/`connect_stagger_ms`/`log`/`stats`/`summary`）；达标 exit 0，未达标/超时/越界 exit 1（JSON 如实写）。
- 两个自测已登记 `tools/hygiene/tool_selftest_gate.py` REGISTRY：`run_bots_selfcheck`、`preheat_selfcheck`。
