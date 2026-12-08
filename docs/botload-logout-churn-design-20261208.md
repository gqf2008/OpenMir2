# botload 登出/重登 churn 装置设计（A3⑤ 补覆盖）

- 卡：`openmir2-botload-logout-churn-device`（tier=L；总监 2026-12-08 裁定）
- 状态：**设计件**（离线）。实装与真机执行标 **WINDOW-PENDING**，由后续窗口卡沿用本文件口径。
- 基点：master `118c09048`（设计时逐条核对过祖先链：`tools/botload/` 尚无任何登出/重登 churn 装置）。

## 0. 结论摘要

给 `tools/botload` 增加一个**与稳态负载并行的逐会话登出/重登 churn 模式**：C 个会话各自按
周期执行 `login → 进世界 hold → 登出 → 重登`，与 N−C 个稳态假人同栈混跑；产出与 `load_gate`
同一份证据体系（`load_stats.ndjson` 累计计数 + `report.json` 显式判据行），全部字段缺失/自相矛盾
**fail-closed（PREREQ，rc=2，不判绿）**。真机 A3⑤ 判据：1000 档 `hold ≥ 380s` 期间 churn 全程运行、
`churn_relogin_fail == 0`、稳态判据不被污染、清理窗并发标记 `churn_kick_window_hits > 0`（drop 档）。

关键设计决定：

| # | 决定 | 理由 |
|---|---|---|
| D1 | **双 BotSrv 进程**（稳态进程 S 个 + churn 进程 C 个），不在一进程里混角色 | 稳态 `tick`/`in_world` /`login_ok` 判据与直方图口径一字不改；churn 会话的样本天然分开，失败归因不混；也避免「按跨假人共享世界态造证据」（T-12 纪律） |
| D2 | 登出提供两模式：`softclose`（发 `CM_SOFTCLOSE(1009)` → 到点断 socket，复用既有软关语义）与 `drop`（直接断 socket） | `softclose` 覆盖客户端正常小退；`drop` 覆盖客户端异常退出（LoginSrv 只能靠下次登录顶号清理）——两者都会撞 10ms `SessionClearKick` 清理窗 |
| D3 | 重登**复用同一账号/角色**（同 `LoginId`/`ChrName`） | 只有顶号路径才会触发 `SessionKick` + `DeleteByAccount`（SessionManager 两张表的 Add/Update/Delete 与 10ms 枚举并发），换号测不到该并发面 |
| D4 | churn 判据与稳态判据**分块**：稳态块不含 churn 会话，churn 块只判 churn 计数 | A3⑤ 是「混合负载下稳态不劣化 + 登出并发不炸」，两块各自 fail-closed、互不掩盖 |
| D5 | 周期带抖动（jitter），默认 `period/4`，并断言不共振 | C 个会话同刻重登会制造「假风暴」——测到的是装置自造尖峰，不是服务端行为 |

## 1. 背景与缺口

- A3⑤（W-A 执行单 §4.1 第 5 条）：1000 档 `hold ≥ 380s`，登录/登出与 10ms `SessionClearKick`
  清理窗**并发**（混合负载轮）。
- 84 装置单的 A2 是 360s 稳态、无登出混合负载，与 A3⑤ 不完全重合（W-A §8 R2 已裁定本轮 ⑤
  部分覆盖、A3 保持 open）。
- 现状核查（master `118c09048`）：`tools/botload/` 只有整档重复（同批 N 会话整轮起停），**没有**
  逐会话 `login→hold→logout→重登` 周期；BotSrv 侧只有一个**一次性**软关器件（见 §2.1），
  无重连循环。⇒ 本卡不重复实现，按新装置设计。

## 2. 既有机关核对（设计所依赖的事实）

### 2.1 BotSrv（`src/BotSrv/`，工具侧，非 oracle 冻结面）

- 配置面：`RobotOptions`（`AppSetting.json` 的 `BotPlay` 段）→ `AppService` 装配到 `MShare` 静态位。
  已有 `ConnectStaggerMs`（第 i 个假人错峰）、`ChrCount/TotalChrCount`、`NewAccount`。
- 一次性软关器件：`RobotOptions.SoftCloseAfterWorldMs` / `SoftCloseDisconnectAfterMs` →
  `RobotPlayer.ArmSoftClose()`（收到本假人 `SM_LOGON` 时武装）→ `RobotPlayer.SoftCloseTick()`
  到点发 `CM_SOFTCLOSE(1009)`，`SoftCloseDisconnectAfterMs > 0` 时再走 `CloseSocket()`。
  **只武装一次、只发一次、只断一次**（`_softCloseArmed/_softCloseSent/_softCloseDisconnectDone`
  显式布尔）⇒ churn 必须每周期重新武装/复位这些 per-session 状态。
- oracle 语义（已核）：`CM_SOFTCLOSE` 只置 `BoReconnection/BoSoftClose` 并 `MakeGhost`，**不关连接**；
  真实客户端 `AppLogout()` 收到回执后自行断开。⇒ `softclose` 模式必须「发 1009 → 到点断开」两段，
  否则服务端槽不死，测不到登出。
- 计数面：`LoadMetrics`（静态）每 5s 落一行 `load_stats.ndjson`（累计值，下游差分）；已有
  `login_ok / conn_lost / conn_refused / in_world / internal_errors / tick 直方图` 等。
- 驱动面：`run_bots.ps1`（单档冒烟）/ `load_gate.ps1`（档位编排，写 `AppSetting.json`、判据、
  `load_gate_summary.json`）/ `load_report.py`（归算）/ `in_world_stability.py`。

### 2.2 服务端会话语义（C# oracle；Rust 对位已核对）

- `LoginSrv/TimedService` 每 **10ms** 调 `LoginServer.SessionClearKick()` → `SessionManager.GetSessions()`
  （锁内 `Values.ToArray()` 快照）；只有 `Kicked && now-KickTick > 5s` 的会话才 `SessionDel`。
- 登录成功时若账号已有会话 ⇒ **顶号**：`ClientSession` 内 `SessionKick(account)`（向游戏服发
  `SS_CLOSESESSION` 让旧会话关闭）→ `SessionManager.DeleteByAccount(account)` 立即释放账号占用。
  ⇒ 重登**不会**因旧会话被拒（走顶号），旧 GameSrv 会话被关闭——这正是 churn 要压的并发点
  （10ms 枚举快照 vs 包处理的 Add/Delete）。
- T-336 已登记：C# 两张裸 `Dictionary` 的并发访问已加私有锁修复（牙
  `SessionClearConcurrencyTest.ConcurrentAddDeleteAndSnapshotDoesNotThrow`）；Rust `bins/login-srv` 的
  会话表在 `Mutex` 内、`session_clear_kick` 先快照后逐条删，结构上无该竞态。
  ⇒ churn 装置对 C# 臂是**回归/压力**，对 Rust 臂是**结构一致性压力**（不是复现已知缺陷）。

## 3. 目标与非目标

目标：
1. 可配置 C 个会话按周期循环 `login →（hold）→ logout → 重登`，与 S 个稳态假人同栈混跑；
2. 同一套 BotSrv 客户端协议在 **C# LoginSrv 栈与 Rust 栈**上复用（`-StackKind` 既有两臂机制）；
3. 产出与 `load_gate` 一致的证据行：登录/登出成功与失败计数、周期统计、并发数、清理窗并发标记；
4. 判据 fail-closed：缺字段/装置没转起来/计数不守恒 ⇒ 不判绿。

非目标：
- 不改产品代码与协议（Rust 侧零改动）；不改 oracle C# 服务端；
- 不把 churn 会话计入稳态档的 `login_pct/conn/tick` 分母；
- 本卡不做真机执行：窗口需求见 §6，实装与窗口执行另派（建议同卡续作或新卡引用本设计）。

## 4. 装置设计

### 4.1 负载编排

档位语义：`-Tiers` 指**稳态会话数 S**（保持 A2/⑤ 的 1000/1000 口径），churn 会话数 C 另计，
机器上总会话 N = S + C。建议默认 `C = min(32, max(1, S/10))`，可显式覆盖；1000 档取
`S=1000, C=32 ⇒ N=1032`，报告并列 `steady_login_ok=1000/1000` 与 `churn_count=32`。
两个 BotSrv 进程：

- **稳态进程**：`ChrCount = S`，`ConnectStaggerMs` 沿用档位值，行为与今日完全一致；
- **churn 进程**：`ChrCount = C`，加 churn 选项（§4.2），**不起**稳态判据（其 `tick` 直方图不进稳态 P99）。

进程顺序：稳态进程先起 → 等稳态 `login_ok` 达标（沿用 `-RampTimeoutSec`）→ 起 churn 进程 →
窗口期并行采样 → 到点先停 churn、再停稳态（避免 churn 会话的断连混进稳态收尾判定）。

### 4.2 BotSrv 新增选项（`RobotOptions` / `BotPlay`）

| 选项 | 默认 | 语义 |
|---|---|---|
| `Churn` | false | 总开关；false 时 BotSrv 行为逐字节不变 |
| `ChurnPeriodSec` | 60 | `进入世界 → 下次登出` 的基准周期 |
| `ChurnHoldSec` | 10 | 进世界后到发登出的驻留 |
| `ChurnMode` | `softclose` | `softclose`（1009→断开）/ `drop`（直接断开）/ `mixed`（按序号交替） |
| `ChurnReloginDelayMs` | 500 | 断开到重登的等待（drop 档建议 0–1000 以压 5s 清理窗） |
| `ChurnJitterMs` | `ChurnPeriodSec*250` | 周期抖动（±），默认四分之一周期；`Churn=true ∧ 本值<=0` ⇒ **BotSrv 启动即拒**（唯一 fail-closed 层，报字段名；驱动/selftest 断言同一文案） |
| `ChurnMaxCycles` | 0 | 0 = 直到驱动停止；>0 = 每会话跑满即停在 IN_WORLD（便于短窗冒烟） |
| `SoftCloseDisconnectAfterMs` | 500 | softclose 模式「发 1009 后到点断开」复用既有选项 |

### 4.3 每会话状态机（`RobotPlayer.ChurnTick`）

```
CONNECT → LOGIN → SELCHR → IN_WORLD --(hold)--> LOGOUT_SENT --(softclose: 1009 + after-ms / drop: 立即)-->
CLOSED --(relogin delay ± jitter)--> RECONNECT → LOGIN → …（重复到驱动停或 ChurnMaxCycles 满）
```

实现约束（来自现有代码形态）：

1. 重连必须**重建 socket**并复位 per-session 一次性状态（`_softCloseArmed/_softCloseSent/
   _softCloseDisconnectDone/_inWorldCounted/_inWorld` 等），否则第二周期软关不会武装；
2. 复用既有 `LoginScene` 登录/选角流程与同一 `LoginId/ChrName`（D3）；
3. 断开只走既有 `CloseSocket()`，不新增协议帧；
4. 所有状态用显式枚举/布尔，不用 0 哨兵（负 TickCount 族教训）。

### 4.4 观测计数（`LoadMetrics` 扩展；`load_stats.ndjson` 同行新增键）

| 键 | 语义 |
|---|---|
| `churn_cycles_started` | 进入 LOGOUT 的次数（= 装置真正转起来的基数） |
| `churn_logouts_sent` | `CM_SOFTCLOSE` 实际写进 socket 的次数（softclose 模式） |
| `churn_socket_closed` | 实际断开次数（两模式都计） |
| `churn_relogin_ok` | 断开后重新 `SM_LOGON`（进世界）成功的次数 |
| `churn_relogin_fail` / `churn_relogin_fail_kinds` | 失败总数与分类（`refused/timeout/rejected/other`） |
| `churn_inflight` | 当前不在 IN_WORLD 的 churn 会话数（瞬时） |
| `churn_in_world_current` | churn 组当前在线数（瞬时；**不用于**稳态判据） |
| `churn_cycle_ms_last/min/max/sum/count` | 周期时长（断开→再次断开或 login→logout，口径在报告里写明） |
| `churn_kick_window_hits` | `relogin 间隔 ≤ 5s` 的重登次数——「与 10ms `SessionClearKick` 5s 清理窗并发」的**设备侧代理指标**（服务端内部不可直接观测） |

守恒式（每行 stats 打印，报告复核）：

```
churn_cycles_started == churn_socket_closed + inflight_close      # 进入 LOGOUT 后尚未完成断开
churn_socket_closed  == churn_relogin_ok + churn_relogin_fail + inflight_relogin  # 断开后重登在途
login_ok(总)         == steady_login_ok + churn_login_ok(首登) + churn_relogin_ok
softclose 模式：churn_logouts_sent <= churn_socket_closed         # 1009 发出但未断开 ⇒ 装置缺陷，单列 RED
```

### 4.5 驱动扩展（`load_gate.ps1` / `load_report.py`）

- 新参数：`-ChurnCount C`、`-ChurnPeriodSec/-ChurnHoldSec/-ChurnMode/-ReloginDelayMs/-ChurnJitterMs/
  -ChurnDurationSec`（0 = 跟随 `-HoldSec`）、`-Criteria` 增加 `churn`。
- 编排按 §4.1；两进程各自 `MIR2_BOT_OUT` 目录；报告 `report.json` 新增 `churn` 块：
  `config{…}` + `counters{…}` + `conservation{ok,residuals}` + `verdict` + `window`；
  `load_gate_summary.json` 顶层并列 `churn`；`RESULT` 行尾追加
  `churn_cycles=… churn_relogin_ok=… churn_relogin_fail=… kick_window_hits=… churn_gate=pass|fail|unknown`。
- `load_report.py summarize` 增加 churn 归算与 `selftest` 牙（见 §5）。

### 4.6 判据（fail-closed）

**PREREQ（rc=2，inconclusive，不判绿）**——任一命中：

1. churn 块/字段缺失（含 `-Criteria churn` 但驱动未收到 churn stats）；
2. `churn_cycles_started == 0`（装置一次都没进 LOGOUT）；
3. **进度不足（T2 的假绿防线）**：`churn_cycles_started < progress_expected`，其中
   `progress_expected = C × floor(min(观测窗, ChurnDurationSec) / ChurnPeriodSec) × 0.5`
   （C=churn 会话数；每会话至少完成半轮周期级的登出）；且**硬门**：
   `churn_cycles_started > 0 && churn_relogin_ok == 0` ⇒ PREREQ——「转了一轮就卡死在登出态」
   与「一次没转」同样不可判绿；
4. 观测窗 < 360s 或 < `ChurnDurationSec`；或 churn 进程实际运行时长 < 两个完整周期；
5. `churn_cycles_started > 0` 但 `churn_in_world_current` 与 `churn_inflight` 恒 0（状态机卡死/计数坏）；
6. 守恒残差越界（口径见表下）：任一 `|lhs − rhs| > bound` ⇒ PREREQ（计数自相矛盾，不判绿）。

**守恒式与残差上界（命名量，实装按此复算；越界一律 PREREQ）**：

| 等式 | 残差名 | 上界 bound | 越界判定 |
|---|---|---|---|
| `churn_cycles_started = churn_socket_closed + inflight_close` | `res_cycle_chain` | `0`（同进程原子累加、同刻快照） | PREREQ |
| `churn_socket_closed = churn_relogin_ok + churn_relogin_fail + inflight_relogin` | `res_relogin_chain` | `1`（跨 stats 行边界的快照竞态容差） | PREREQ |
| `login_ok_total = steady_login_ok + churn_first + churn_relogin_ok` | `res_login_ok` | `churn_first_inflight`（首登在途，≤ C） | PREREQ |

`inflight_close/inflight_relogin/churn_first_inflight` 均为瞬时量，逐行 ≤ C；
**`max_inflight := C`**（会话数不可能超过配置的 churn 并发）——RED-2 用该配置上界，不用滚动观测值。

**RED（rc=1）**：

1. `churn_relogin_fail > 0`（默认容忍度 0；要放宽必须登记分类白名单并随卡面评审，沿用
   `internal-errors-allowlist.json` 同款机制）；
2. `churn_relogin_ok < churn_cycles_started − max_inflight`（`max_inflight := C`；断开后没能重新上线）；
3. 既有稳态判据（login/conn/tick/internal/crash/OOM/in_world gate）任一 RED——churn 不得掩盖稳态劣化；
4. 可选服务端牙：若驱动拿到了 LoginSrv 日志，出现 T-336 异常原文
   （`Destination array is not long enough to copy all the items in the collection`）⇒ RED；
   拿不到 ⇒ 该项记 `unknown`，**不得**当绿。

**显式列出但不判红**：`churn_kick_window_hits`（0 也列）。A3⑤ 证据要求 drop 档该值 > 0；
若 `churn_kick_window_hits == 0` 且 `ReloginDelayMs >= 5000` ⇒ 装置未覆盖清理窗，报告须标
`churn_kick_window_unknown`，该轮**不作为 A3⑤ 证据**（但装置本身可按 PREREQ 之外的正常轮绿）。

**预期行为不判失败**：顶号导致旧 GameSrv 会话被 `SS_CLOSESESSION` 关闭；`drop` 模式旧会话在 5s
清理窗内残留——都是被测语义本身。

## 5. 实现清单与牙（后续实装卡）

写集（预估）：

- `src/BotSrv/RobotOptions.cs`、`AppSetting.json` 读取处、`AppService.cs` 装配、`RobotPlayer`（churn 状态机）、
  `LoadMetrics.cs` + `LoadMetricsSelfCheck.cs`（新计数与守恒断言）；
- `tools/botload/load_gate.ps1`、`load_report.py`、`README.md`（口径表）、`tests/loadgate/` 产物清单；
- 白名单登记（BotSrv 工具例外 T-*/D-*，按仓库惯例）。

牙（**红牙必须变异可达**）：

| 牙 | 做法 | 期望 |
|---|---|---|
| T1 装置未转起来 | `ChurnPeriodSec` 远大于窗口 / `ChurnCount=0` 但 `-Criteria churn` | PREREQ 或 RED，点名 `churn_cycles_started=0` |
| T2 登出没发生（**P1 假绿防线**） | 变异删掉 softclose 的断开（`_softCloseDisconnectDone` 恒 true） | 每会话 IN_WORLD→发 1009→卡在 LOGOUT_SENT：`cycles_started=C(32)`、`socket_closed=0`、`relogin_ok=0`、`inflight_close=C` ⇒ 命中 `cycles>0 ∧ relogin_ok==0` 的进度 PREREQ，**绝不 GREEN** |
| T3 重登失败 | selftest 注入 `churn_relogin_fail`；真机变体 = **先正常进世界，再关 LoginGate/停栈**（一开始就指向关闭端口 ⇒ 首登失败 ⇒ cycles=0，只会命中 PREREQ-2，测不到 relogin 失败） | `churn_relogin_fail>0 ∧ cycles>0` ⇒ RED |
| T4 计数坏 | selftest 注入：把 `churn_relogin_ok` +5 | `res_relogin_chain=5 > 1` ⇒ PREREQ（点名残差名与值） |
| T5 假绿防护 | 只给稳态 stats、不给 churn stats | PREREQ，绝不 GREEN |
| T6 共振 | `Churn=true` 且 `ChurnJitterMs<=0` | BotSrv 启动即拒（唯一 fail-closed 层，报字段名）；驱动/selftest 断言同一文案 |

以上牙对 `load_report.py selftest` 可用伪注入实现（沿用既有 `-SelfTestCriteria` 风格），真机牙（T3）
留窗口批。

## 6. 真机窗口计划（WINDOW-PENDING）

需求（两臂各一轮）：

- **端口（W-A P4 私栈剖面）**：15000/15100/15500/15600/15700/16000/17000/17100/17200；
  **C# LoginGate=17000**（BotSrv 打流必须显式 `-Port 17000`，**不得**用 load_gate 默认 7000）；
  Rust game-gate=17600、C# RunGate=17200/17201/17202；由总监排独占窗口；
- **栈**：Rust 臂（repo 构建 release）+ C# oracle 臂（`-StackKind oracle -StackRoot <私栈>`，既有三硬门）；
  `certification_eligible` 按既有口径（oracle 臂恒 false）；
- **时长**：稳态爬坡（1000 档 ~230s 进世界闸门）+ 稳态 ≥380s + churn ≥120s（≥2 周期）⇒ 单臂 ≥ 600s 余量；
- **参数**：`-Tiers 1000`（=S 稳态 1000）+ `-ChurnCount 32`（N=1032）`-HoldSec 420 -ChurnMode mixed
  -ChurnPeriodSec 60 -ChurnHoldSec 10 -ReloginDelayMs 500`；再补一轮 `-ChurnMode drop -ReloginDelayMs 0` 专测清理窗并发
  （`churn_kick_window_hits` 必须 >0）；
- **产物**：`steady/`、`churn/`（各自 `load_stats.ndjson` + `bots.log` + `bots_runtime.json`）、
  `report.json`（含 `churn` 块与守恒残差）、`load_gate_summary.json`、`artifacts.sha256.json`；
- **A3⑤ 回填判据（以 C# LoginSrv 臂单臂为准——W-A §4.1⑤ 本就是 A3 的 C# 臂检查项）**：
  1000 档 `hold ≥ 380s` 期间 churn 全程运行、`churn_relogin_fail == 0`、`steady_login_ok=1000/1000`、
  稳态判据 GREEN（不被污染）、`churn_kick_window_hits > 0`（drop 档）、无崩溃/内存越界 ⇒ 可回填「覆盖」。
  **Rust 臂**同参数跑一轮，单列为**结构一致性证据**（`session_clear_kick` Mutex 快照、结构无该竞态），
  其成败**不阻塞** ⑤ 判读。任一臂 inconclusive ⇒ 维持部分覆盖。

## 7. 风险与开放问题

1. **重连风暴**：C 个会话同刻重登会在 LoginGate/LoginSrv 制造装置自造尖峰；jitter 默认 `period/4`，
   驱动侧断言 jitter>0；若需更严格，可加 `ChurnStaggerMs`（按序号错峰首轮）。
2. **共享世界态**：churn 进程内多会话仍共享 `MShare` 世界态；证据只取该进程自身的 per-session 计数
   （T-12 纪律），不得把挂机日志当进世界证据。
3. **in_world 语义**：churn 组 `in_world` 是瞬时在线数，波动是预期；不得进稳态 `in_world_gate` 分母
   （双进程天然分开，但驱动合并报告时必须显式标注）。
4. **15.6ms 时钟量化**：周期统计 ±16ms；报告 `clock_granularity_note` 沿用既有口径。
5. **两个 BotSrv 进程的内存**：churn 进程 C≤32，内存护栏（`BotGuard`）逐进程生效；summary 里逐进程列。
6. **5s 清理窗的可观测性**：设备侧只能以「重登间隔 ≤5s」做代理；真正的「10ms 枚举 vs 写并发」只能由
   服务端日志/异常牙佐证（§4.6 第 4 条），这一点在 A3⑤ 结论里要如实写。
7. **软关 ack**：C# 客户端 `AppLogout` 是「发 1009 → 收到回执 → 断开」；BotSrv 现装置是定时断开
   （`SoftCloseDisconnectAfterMs`）。churn 的 softclose 模式按定时断开实现（与现装置一致），
   如需严格 ack 语义另开卡（当前窗口不阻塞）。

## 8. 已核实事实（读码记录，master `118c09048`）

- `tools/botload/` 共 14 个件（`git ls-tree`），全文无 `logout/重登/churn` 字样；
- `RobotOptions.SoftCloseAfterWorldMs/SoftCloseDisconnectAfterMs` 存在并被 `AppService` 装配；
  `RobotPlayer.ArmSoftClose/SoftCloseTick` 为一次性器件（显式布尔三兄弟）；
- `LoginServer.SessionClearKick` 以 `Kicked && now-KickTick>5s` 为删除条件，`TimedService` 10ms 周期；
- `ClientSession` 登录成功后 `IsLogin(account)` ⇒ `SessionKick` + `SessionManager.DeleteByAccount`（顶号）；
- `SessionManager` 已带 `_syncRoot`（T-336 修复），`GetSessions()` 锁内快照；
- Rust `bins/login-srv/src/session_server.rs` 注释与实现：`session_clear_kick` 在 `Mutex` 内快照后逐条删。

## 附录 A：`report.json.churn` 样例（供实装对照）

```json
"churn": {
  "config": {"count": 32, "period_sec": 60, "hold_sec": 10, "mode": "mixed",
             "relogin_delay_ms": 500, "jitter_ms": 15000, "duration_sec": 120},
  "counters": {"cycles_started": 61, "logouts_sent": 30, "socket_closed": 61,
               "relogin_ok": 59, "relogin_fail": 1,
               "relogin_fail_kinds": {"refused": 1, "timeout": 0, "rejected": 0, "other": 0},
               "inflight_close": 0, "inflight_relogin": 1, "max_inflight": 32,
               "kick_window_hits": 18,
               "cycle_ms": {"last": 60120, "min": 59880, "max": 60440, "sum": 3660000, "count": 60}},
  "progress": {"cycles_started": 61, "progress_expected": 30, "ok": true},
  "conservation": {"ok": true,
                   "bounds": {"res_cycle_chain": 0, "res_relogin_chain": 1, "res_login_ok": "churn_first_inflight"},
                   "residuals": {"res_cycle_chain": 0, "res_relogin_chain": 0, "res_login_ok": 0},
                   "login_ok": {"total": 1091, "steady": 1000, "churn_first": 32, "churn_relogin": 59}},
  "required_fields": ["cycles_started", "logouts_sent", "socket_closed", "relogin_ok",
                      "relogin_fail", "inflight_close", "inflight_relogin", "kick_window_hits"],
  "verdict": "RED",
  "verdict_reason": "churn_relogin_fail=1（refused）"
}
```
