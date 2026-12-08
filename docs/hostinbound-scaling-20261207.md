# HostInbound 客户端轴伸缩性与子项拆分（观测报告）

> 卡：`openmir2-hostinbound-scaling`（tier L；作者 `openmir2-48`；2026-12-07；
> 起点 `walgit/master` = `546ac6b33`）。**只读归档 + 文档**：不重跑窗口、不改服务端代码、
> 不改判据。四桶探针只给设计与落点，实现与取数由后续卡承接（§6.3）。
>
> **结论先行**：
> 1. 归档口径的三档点拟合为 `HostInbound = -5.244 + 0.115258 × 活跃客户端`（ms/tick，R²=0.999999）；
>    10k 活跃客户端 ≈ **1147 ms/tick = 5.74 × 200ms 预算**；按此口径的客户端上限
>    ≈ **1,781（独占 200ms）/ ≈913（50% 预算）**。
> 2. **但该斜率只在「实体密度不变」时成立**：严格稳态复核（剔除爬坡块）给出每客户端
>    91.4 / 120.0 / 99.2 µs（实体 4,660 / 6,708 / 5,017）——404 与 425 客户端下成本差 ≈21%，
>    排序因子是实体数而不是客户端数；双因子模型残差 +6.3% / +8.6% / +9.9%，不随客户端数增长。
>    ⇒ 引用 0.115ms/client 与 1,781/913 时必须同时写出密度（≈11–17 实体/客户端、4.7–6.7k 实体）。
> 3. 上限是**当前实现上限**而非设计上限：P1 索引化同口径已拿到 `HostInbound` −45.4%
>    （每客户端 0.109 → 0.0595 ms）。**「≈3,000+」作废**（用的是被空载稀释的 0.0286，`docs/capacity-model-20261114.md` §4.6
>    已判定该口径不得对外）；同口径应为 ≈1,681（W2 密度 11.3 实体/客户端）。
> 4. 子项拆分（**2026-12-08 已实测，见 §6.3**）：解析不在 `HostInbound` 段内（在 game-gate）；查表经 P1 后 <5%；
>    主体为 handler 体 + 逐观察者 `SimToGate::SendFrame` 帧入队——500 活跃、恒定 `CM_TURN` 1/s/人下
>    `HostInboundCommand` **21.447 ms/tick = 99.53%**，每事件 **241.0 µs**（106,797 次）；Drain 0.25%、残差 0.23%。

## 1. 数据来源与口径

- 归档：`E:/UserFleet/archive/load-tiers-20261115-0245/`（二进制 `77c19cedd`，seed 42；
  清单与校验见归档根 `artifacts.sha256.json`、`results.json`）。`[TICKPROF]` 段由归档自带
  `parse_tickprof.py` 或任意按时间戳取窗口块的脚本解析；下表窗口均为 **50-tick 窗口块的最后 60s**。
- **出处更正（重要）**：200/500 档点取自 `stack-logs-v1/game-svr.out.log`（v1 栈），
  **1000 档点（425 活跃）取自 `stack-logs-v2/game-svr.out.log`（supp-hold360 轮，v2 栈）**：
  - v1 的 60s 1000 档 `tier-1000/report.json` 是 `samples=0 / world_ok=0 / verdict=RED（缺 tick 样本）`，
    `load_stats.ndjson` 全程 `in_world=0`、`probe_sent=0`，窗口内 `HostInbound` 除前 3 块（0.6–2.8 ms，进世界残留）外均为 ≈0.001 ms/tick
    ——**该窗口没有稳态入站负载，不能作 1000 档点**；
  - 425 活跃点来自 `supp-hold360/tier-1000/report.json`（`world_ok=425`、`world_ok_pct=42.5`、
    `samples=11493`、`internal_errors=3875`、`verdict=RED`）。**该轮判 RED**；本报告只取其中的
    性能观测（TICKPROF 段均值），不作通过依据。
- **A1 前置成立**：三档 `report.json` 的 tick 样本数 `samples` 分别 9,993 / 10,097 / 11,493（>0，压测探针在发帧），
  1000 档为 425 在世者的样本；不是「无有效负载」的窗口。
- 三档窗口：

| 档 | 活跃客户端 | 日志/窗口 | 窗口块数 |
| --- | --- | --- | --- |
| 200 | 198 | `stack-logs-v1` 18:48:03–18:49:03 | 6 |
| 500 | 404 | `stack-logs-v1` 18:49:57–18:50:57 | 6 |
| 1000（425） | 425 | **`stack-logs-v2`** 18:57:43–18:58:43 | 6 |

- **动作速率**（`load_stats.ndjson` 在窗内累计差 ÷ 时长 ÷ 在世人数；BotSrv `ActionProbeMs=1000`）：

| 档 | 动作探针 /s/人 | autoplay 计数 /s/人 | 下行帧 /s/人 | 下行 KB/s/人 |
| --- | --- | --- | --- | --- |
| 200 | 0.93 | 1.14 | 124.7 | 2.90 |
| 500 | 0.83 | 1.02 | 156.2 | 3.65 |
| 1000（425） | 0.89 | 1.18 | 86.2 | 1.98 |

> 说明：200/500 的窗口是各自 65s/75s 轮次的最后 60s，**前段仍含进世界爬坡**（200 档 10s、
> 500 档约 30s）；严格稳态见 §2。1000 档窗口已全在 425 平台期内。

## 2. 三档归档数据点（A2）

| 档（活跃） | `HostInbound` ms/tick | 每客户端 µs/tick | 工作段 ms/tick | 工作段占 200ms | 实体均值 |
| --- | --- | --- | --- | --- | --- |
| 200（198） | 17.578 | 88.8 | 31.36 | 15.7% | 4,653 |
| 500（404） | 41.307 | 102.3 | 69.63 | 34.8% | 6,424 |
| 1000（425） | 43.752 | 102.9 | 89.85 | 44.9% | 5,661 |

- **拟合**（按实际活跃客户端）：`HostInbound = -5.244 + 0.115258 × clients`（ms/tick），
  **R² = 0.999999**。
- **两段弦**：198→404 = **0.11519**、404→425 = **0.11643** ms/client，相差 **1.1%**
  ⇒ 在这三个点上**未见超线性**。
- **严格稳态复核（剔除爬坡块，块内活跃数已达最终值）**：

| 档（活跃） | 严格窗口 | 块数 | `HostInbound` | 每客户端 µs | 实体 | 双因子预测 µs | 残差 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 200（198） | v1 18:48:20.922–18:48:51.006 | 4 | 18.09 | **91.4** | 4,660 | 85.9 | +6.3% |
| 500（404） | v1 18:50:31.352–18:50:51.406 | 3 | 48.47 | **120.0** | 6,708 | 110.5 | +8.6% |
| 1000（425） | v2 18:56:03.429–18:58:33.848 | 16 | 42.14 | **99.2** | 5,017 | 90.2 | +9.9% |

  双因子预测 = `0.0300 + 1.1998e-5 × 实体`（`docs/capacity-model-20261114.md` §4.6 的分箱拟合，pre-P1）。

  **读法**：404 与 425 客户端（差 5%）每客户端成本差 **≈21%**（120.0 vs 99.2 µs），
  与实体数（6,708 vs 5,017）同序；残差 6–10% 且**不随客户端数增长**（404→425 只 +0.4pp）。
  ⇒ **「客户端数线性」只在固定实体密度下成立**；只凭三档点无法把客户端轴与实体轴分开
  ——这正是 §4.6 双因子模型存在的理由。0.115ms/client 是从「爬坡含混 + 密度共变」的三点
  回归出来的**口径数**，不是与密度无关的常数。

## 3. 线性/超线性判定与 10k 外推（A3）

- **判定：客户端轴线性（无超线性迹象），但系数随实体密度上升**；证据：
  ①两段弦一致（差 1.1%）；②严格稳态下双因子归一后残差 6.3–9.9% 且无 C 趋势（§2）。
- **10k 外推（归档口径）**：`-5.244 + 0.115258 × 10,000 = 1147.3 ms/tick`
  = **200ms 预算的 5.74 倍**。
- **外推边界**：拟合区间只有 198–425 活跃、4.7–6.7k 实体；10k 是 23–50 倍外推。
  按 §4.6 联合模型（密度 17.7 实体/客户端随 C 一起涨），工作段 50% 预算在 **N≈490** 就触顶，
  比固定斜率外推更早；两种口径都远超预算，**「10k 活跃客户端接不住」的结论不受影响**。

## 4. 客户端数上限（A5）

| 口径 | 结论 | 说明 |
| --- | --- | --- |
| **固定每客户端成本**（0.1153 ms/client/tick） | 独占 200ms ⇒ **≈1,781**；50%（100ms）⇒ **≈913** | 卡面/§4.6 官方口径；**假设密度不随 C 变** |
| 按实测密度（双因子，pre-P1） | `HostInbound` 独占 100ms ⇒ **≈619**；200ms ⇒ **≈902** | 密度 17.7 实体/客户端；解 `0.030C + 2.1236e-4·C²` |
| 运营口径（工作段，§4.6 联合模型） | 50% 预算 ⇒ **N≈490**；满预算 ⇒ ≈1,130 | 实体与客户端同涨；**对外承诺只引这一行** |

- 口径警告（沿用 §4.6）：这是**恒压活跃连接**上限，不是「活跃玩家」上限；真实玩家动作频率分布
  未测。压测夹具同图（AOI 扇出最坏形态），分散地图未测。
- 推荐写法：**「当前实现、同图恒压、密度 ≈11–17 实体/客户端下，HostInbound 单独在 50% 预算
  处约 619–913 个活跃客户端；运营口径按 490」**；不要单写 913 或 1,781 而不带密度。

## 5. 设计上限 vs 当前实现上限（A6）

- **0.115 ms/client 是当前实现值，不是设计上限**：P1 索引化（DisplayTable/SessionRegistry）后
  同口径 `HostInbound` 54.50 → 29.73 ms、每客户端 0.1090 → 0.0595 ms（−45.4%，W2 vs baseline，
  同 tick 校准口径）。一次索引化就砍掉近一半 ⇒ 实现上限可被优化抬升。
- **P1 后上限（粗算）**：固定密度 0.0595 ms/client ⇒ 50% 预算 ≈**1,681** 客户端
  （W2 密度 11.3 实体/客户端；按运营密度还要低）。
  **口径更正**：§4.6 的「≈3,000+」按 0.0286 ms（= 被空载稀释的 W1 值，§4.6 已判定不得对外）
  算得；同口径值应为 ≈1,681。P1 后的双因子模型**未重拟合**（后续卡）。
- **优化候选与预期量级（本卡不改代码）**：
  1. **若主体是逐观察者帧入队**（§6.2 推断）：每次事件按收件人各建一份 `Vec<u8>` 并逐条走
     `SimToGate::SendFrame`。可做「编码一次、多收件人复用/批量入队」，或把编码搬到 I/O 线程；
     收益量级参考 `docs/10k-shard-design-20261116.md` 方案 C 的单进程估计（1.1–2.8k 活跃，
     **设计估计、未实测**）。
  2. **若主体是 handler 体**：把可离线部分（校验/记账）外移，收益小于 1。
  3. 查表已不是瓶颈（P1 后 DisplayTable get 8.5ns、Session get 9.9ns，见 P1 卡与
     `hostinbound_bench.rs` 微基准；online actor 查找 56–615ns）。
  4. 网关横向扩容只解决解析/发送侧，**不解决入站处理**（见 §6.1）。
- 判据：**先探针后优化**——没有四桶占比之前，不对任何单项下「必做」结论（与 P1 卡的
  「先测量再改」同口径）。

## 6. 子项拆分：四桶定义与落点（A7）

| 桶 | 定义 | 代码落点（符号锚） | 在 `HostInbound` 段内？ |
| --- | --- | --- | --- |
| 解析 | 线级拆包、EDCode 解密、12B 头解出、说话者定位、GBK 尾 | `mir2-rs/bins/game-gate/src/lib.rs` `edcode::decode`；`mir2-rs/bins/game-gate/src/lib.rs` `rebuild_command_frame` | **不在**：网关进程完成，`HostInbound` 收到的已是结构化 `GateEvent::Command` |
| 校验 | 会话/角色解析、目标合法性（地图/距离/状态）、各 handler 入口门 | `GateEvent::Command` 入口 + 各 `handle_*_cmd` 内部；查表经 `OnlineRegistry` / `SessionRegistry` / `DisplayTable` | 在 |
| 派发 | ident 分支 + handler 体（世界态修改、RNG、广播帧构建） | 派发链：`handle_move_cmd` / `handle_hit_cmd` / `handle_party_cmd` / `handle_spell_cmd_with_magic` 等（`mir2-rs/bins/game-svr/src/lib.rs`，符号锚） | 在 |
| 排队 | （入）mpsc 取事件 + 条数/墙钟预算；（出）逐观察者 `SimToGate::SendFrame` 入队 | `EventDrain` / `EventDrainBudget`（`max_events=2000`、`max_wall=50ms`）；`SimToGate::SendFrame { socket, body: Vec<u8> }` | 在（真正写出在 `HostFrames` / `HostAoiDownlink`，已独立计量） |

### 6.1 既有证据能锚定的量

1. **解析 ≈ 0%**：`HostInbound` 段内不做线级解码；解码在 game-gate（`edcode::decode`）。
   这是**设计上的隔离**（解析可随网关线横向扩，不占 sim 线程），但也意味着**网关 CPU 未计入
   本容量模型**（每客户端另有解析成本，未测）。
2. **查表 <5%**（P1 后）：P1 卡结论 + 同口径 A/B 的 −45.4% 说明**P1 之前**查表类占 `HostInbound`
   的四成多；P1 之后单次查找 8.5–9.9ns（reviewer 独立复现 1921→8.5 / 7950→9.9ns）。
3. **`hear_targets_at` ≈ 3%**：慢 tick 探针实测 1.451ms/tick、占工作段 2.34%，同期 `HostInbound`
   占工作段 82.8–84.5% ⇒ ≈2.8–3%（`docs/capacity-500-conclusion-20261116.md` §5）。
4. **事件率量级**：BotSrv 动作探针实测 0.83–0.93 次/s/人（§1）；`EventDrainBudget::PRODUCTION`
   的注释记 2000 档 ≈**100k 事件/分钟 ≈0.83 次/s/人**。含 autoplay/移动帧后按 **0.8–2 次/s/人**估。
5. **每事件归因成本**：500 档 0.1023 ms/client/tick（11-15 树，P1 前）× 5 tick/s ÷（0.8–2 事件/s）
   ⇒ **0.26–0.64 ms/事件**；按 P1 后同口径 0.0595 ⇒ **0.15–0.37 ms/事件**。查表是 ns–µs 级、解析不在段内 ⇒
   成本主体只能落在**派发 + 逐观察者帧构建/入队**。
6. **出站实现形态**：`SimToGate::SendFrame { socket, body: Vec<u8> }` —— 每个收件人一份 `Vec`，
   事件扇出 O(观察者) 次编码 + mpsc 入队；`HostFrames`/`HostAoiDownlink` 只计**写出/排水**，
   不含 handler 内的构建与入队。

### 6.2 桶占比：推断 vs 实测（500 档）

| 桶 | 2026-12-07 推断 | **2026-12-08 实测（attempt3）** | 依据 |
| --- | --- | --- | --- |
| 派发（handler 体）+ 帧构建/入队 | ≈85–95% | **99.53%**（Command 21.447 ms/tick） | 每事件 241µs；`SendFrame` 逐收件人建帧 |
| 查表（校验+派发内） | <5% | 含在 Command 内 | P1 卡结论 + 微基准 |
| `hear_targets_at`（含在派发内） | ≈3% | SLOW 窗段累计 2168.4ms（324/1200 tick） | 慢 tick 探针 |
| 解析 | 0%（不在段内） | 0%（设计隔离） | 网关侧 |
| 取事件排队 | <1% | **0.25%**（Drain 0.0532 ms/tick） | `try_recv` 级操作 |
| 段内残差 | — | 0.0489 ms/tick（0.23%） | 24 窗 / 1200 tick |

### 6.3 探针实现（卡 `openmir2-hostinbound-cost-decomposition`；默认关、零开销牙）

- **API**：`tick_profile::ProbeScope`（构造取起点、`Drop` 结算，`continue`/`break` 也记账）与既有
  `probe_begin` / `probe_end`（`mir2-rs/bins/game-svr/src/tick_profile.rs`，符号锚）同口径：
  关闭态 `begin()` 返回 `None`（**不取 `Instant`、不分配、不写状态**），`Drop` 一次 `Option`
  判别即返回；子探针**不写 `tick_sum_ns`**，嵌套计时不会让 `HostUnaccounted` 出负残差。
- **探针名（已实现）**：
  - `HostInboundDrain`：`EventDrain::next` 取事件（mpsc + 条数/墙钟预算）；
  - `HostInboundCommand`：`Command` 事件体（校验 + 派发 + handler + 帧构建/入队）；
  - `HostInboundControl`：非 `Command` 事件（登录/关断/控制/管理）；
  - 段内残差 = `HostInbound − (Drain + Command + Control)`；
  - **每 ident 计时**（窗口一行）：`Command.ident` 的（累计 ns, 次数），输出 total ms / 次数 / µs/次
    （按总耗时降序）。
- **为什么 Resolve / Enqueue 不单独成桶**：每个 handler 自己解析会话/角色/目标（无统一 resolve 点）；
  出站是 465 个 `SimToGate::SendFrame` 调用点、无中心发送函数（`Gates` 是 `HashMap` 类型别名）
  ⇒ 帧构建/入队无法在段内单点计时，含在 `HostInboundCommand` 里。若 `Command` 桶占主体且需再拆，
  另卡做「中心发送封装」或按热门 handler 加子探针（见卡面 `decomposition_note`）。
- **牙（单测）**：`probe_scope_records_on_drop_and_is_free_when_disabled`（关闭态
  `probe_clock_calls_for_test` 不增、不写状态；开启态 Drop 各记一条）、
  `ident_rows_taken_with_window`（窗口带走并清零）。
- **取数窗口（2026-12-08 已完成，attempt3）**：500 活跃 @360s，**单区、同图、BotSrv 恒定 `CM_TURN` 1/s/人**；
  server = 冻结头 `ddcfee1cc` 件（`mir2-server.exe` sha256 `a4d8f75b…`），BotSrv = 补丁件 sha256 `48264f48…`
  （`fix/botsrv-softclose-tick@b33be897c`，修「探针 last-tick 初值 0 在负 tick 下永不发」）。`MIR2_TICK_PROFILE=1`、`SLOW_MS=50`。
  严格稳态 **24 窗 / 1200 tick**（UTC 00:23:33–00:27:23，实体均值 6,152）：`HostInbound` **21.549 ms/tick**
  （min 19.882 / max 22.843），工作段 43.614 ms/tick；`HostInboundDrain` 0.0532（0.25%）、
  `HostInboundCommand` **21.447（99.53%）**、`HostInboundControl` **稳态 24 窗 0 行**；探针接线已证：
  窗口级 Control 行全轮 43 窗中 7 窗出现（稳态前 6 窗 0.009–2.204 ms/tick、收尾窗 5.491；
  复算：`grep 'HostInboundControl' logs/game-svr.out.log`）、残差 0.0489（0.23%）；per-ident：**3010 `CM_TURN` 106,797 次 /
  25,736.2 ms / 241.0 µs/次 / 89.0 次/tick**。SLOW 324/1200 tick（27%）。
  load 报告 verdict=RED **仅**因 tick 样本缺（`ack_without_valid_rtime`，HARNESS 类：本机 uptime>2^31ms
  使开机毫秒为负），与产品无关；三桶不依赖 tick 样本。
  证据：`E:/UserTemp/a5-window/a5-steady-500-attempt3.json/.md/-counts.json`；日志 `E:/UserTemp/a5-window/logs/`。
- **归属**：卡 `openmir2-hostinbound-cost-decomposition`（10k 设计 P0-1 同名卡；与
  `openmir2-tick-cost-decomposition` 的宿主段拆分不合并）。

## 7. A7 状态与后续（明示未完成项）

- **已交付**：子项定义与代码落点（§6；三桶 + 段内残差）、既有证据的定量锚定（§6.1）、推断与实测占比（§6.2）、
  默认关探针的**设计与实现**（§6.3；卡 `openmir2-hostinbound-cost-decomposition`）。
- **已交付（2026-12-08，attempt3 窗口）**：三桶 **ms/tick 与占比**、每 ident 表（§6.2/§6.3）——
  500 活跃、恒定 `CM_TURN` 1/s/人下 `HostInboundCommand` 99.53%、241.0 µs/次。窗口与口径见 §6.3。
- 与 `openmir2-tick-cost-decomposition`（5000 档）的区别：那张卡拆**宿主段**（`HostInbound` 只是
  其中一段，窗口类），本报告拆 **`HostInbound` 内部**；两者互补，不重复。

## 8. 证据清单

- `E:/UserFleet/archive/load-tiers-20261115-0245/`（`artifacts.sha256.json`、`results.json`、
  `parse_tickprof.py`）；
  `stack-logs-v1/game-svr.out.log`（200/500）；
  `stack-logs-v2/game-svr.out.log` + `supp-hold360/tier-1000/`（1000/425）；
  `tier-200/`、`tier-500/`、`tier-1000/`（BotSrv `report.json`/`load_stats.ndjson`）。
- `docs/capacity-model-20261114.md` §4.6（三点、双因子、P1 复测与同口径修正）；
  `docs/capacity-500-conclusion-20261116.md` §5（`hear_targets_at` 探针）；
  卡 `openmir2-p1-hostinbound-index`（微基准与 <5% 结论）；
  `docs/10k-shard-design-20261116.md`（方案 C 与 P0-1 探针口径）。
- 复算方法：按时间戳取 `[TICKPROF]` 窗口块，字段 `HostInbound`/`HostPlayerRun`/`HostWorldHead`/
  `HostWorldTail` 取块均值；工作段取「工作段合计」行；实体数取「窗口 … 实体内 N」。
