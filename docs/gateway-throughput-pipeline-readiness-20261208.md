# 网关吞吐上界（openmir2-gateway-throughput-pipeline）：现状核实、A1 选型对比与剩余验收

版本：v1.0（2026-12-08）。作者：openmir2-cd（独立 worktree `.worktrees/gateway-throughput`，
分支 `card/gateway-throughput-pipeline`，基线 master `118c09048`）。
**本批无代码改动、未起栈、未推 master**；本文是离线核实与决策就绪材料，A1 的选型裁定权在总监。

> **裁决（2026-12-08 夜，总监跨会话消息）**：点名**方案 S（分线）**——多线按线均衡路由 + 按线观测，
> 默认行为不变、零协议偏离；**P（流水线）维持 `ae611002` 暂缓等 W-D**。S 的实现与牙见
> [`gateway-multiline-routing-20261208.md`](gateway-multiline-routing-20261208.md)。

## 0. 结论摘要

1. **卡面在 master `118c09048` 上未实装**：既无「N 在途」实现，也无按线分片/均衡代码；
   现网仍是 oracle 的**单在途 `SendChecked`**（50ms 超时）+ 已并 master 的 A+B 队列与关键性/合并策略。
   卡条目 `ae611002`（f9 转述总监 2026-12-08 分诊）明确：**暂缓，等 5000 档准入窗（W-D）数据**。
   ⇒ 本卡不属于「过时卡重复做」，而是**决策输入未到齐**。
2. **既有窗口旁证（非本卡认证）**：500 档（W-B）与 1000 档（W-C）在当前 master 上均 GREEN；
   W-C 是**单端点承载**（ServerInfo 只列 17600），`gate 0` 独活，关键队列
   `queued == flushed == 271,414`、`overflow = 0`、`world_ok = 1000`、tick p99 = 47ms；
   而同窗**非关键 AOI 帧丢弃 60,472,635 / 实发 14,210,169（≈81% 丢弃）**，实发 ≈ **32.1k 帧/s**
   ——与卡面记录的实测上界 ≈38.1k 帧/s 同量级。
3. **推论（口径校正）**：1000 档的瓶颈**不是**关键帧投递（关键队列 0 溢出、`world_ok=1000`），
   而是**单线吞吐 vs AOI 供给**——当前用「大量丢非关键 AOI 帧」换 world_ok。
   因此本卡的真实收益面是 **AOI 可见性（减少丢弃）**，A4 的「吞吐/延迟/丢弃同时报」口径必须以此为主角；
   W-D（5000）才可能改变这一判断。
4. **A1 建议**：**先分线、后流水线**。分线零协议偏离、装置已验证（500 档 N=1/N=4 均 500/500）；
   流水线属内部协议级变更（A5 要求 D-* 登记并向 Owner 报告），只在「必须单线」时上。
   最终选型请总监裁定；若今晚点名某一方案，可在本 worktree 离线实现 + 红牙（见 §5）。

## 1. 卡面与既有条目

- issue `060401d3`：目标 = 提高 gateway→game-svr 有效吞吐（流水线化 N 在途，或分线到 20 条）；
  禁改客户端协议；验收 A1–A5；tier R，`window_required=true`。
- comment `ae611002`（f9，verified）：总监分诊——**暂缓派工**，等 W-D（5000 档准入窗）数据后
  再定「流水线化 vs 分线」。
- 机械触发已被撤：`docs/gateway-multiline-sharding-20261115.md` 记录总监 entry `310d8f7b` 更正
  （N=4 未达判据不能推出部署拓扑不足；关键性版 N=1/N=4 均 500/500）。
- 本批 claim：`wg collab claim`（openmir2-cd，TTL 7200）。

## 2. 代码面核实（master `118c09048`，行号为该 rev）

### 2.1 发送状态机：仍是单在途

| 事实 | 锚 |
| --- | --- |
| `KeepAlive { send_checked: i32, send_block_count, send_check_tick, pending, coalesce }` | `mir2-rs/bins/game-svr/src/lib.rs` `send_checked` |
| `SOC_CHECK_TIMEOUT_MS = 50`（字面量；不是从配置读） | `mir2-rs/bins/game-svr/src/lib.rs` `SOC_CHECK_TIMEOUT_MS` |
| `send_decision` 四态：`Hold`（`send_checked>0`）/ `CheckFirst`（撞阈值先发回显）/ `Send` / `Drop`（单包超阈值） | `mir2-rs/bins/game-svr/src/lib.rs` `send_decision` |
| 生产发送入口 `send_gate_msg_admitting`（含准入等待表） | `mir2-rs/bins/game-svr/src/lib.rs` `send_gate_msg_admitting` |
| 关键通道 FIFO 补发 `flush_pending`（只在 `send_checked==0` 时） | `mir2-rs/bins/game-svr/src/lib.rs` `flush_pending` |
| 非关键通道直发/立即丢 `send_noncritical` | `mir2-rs/bins/game-svr/src/lib.rs` `send_noncritical` |
| 网关回显：收到 `GM_RECEIVE_OK` **立即**回同 ident 20B 头（无序号、无会话、非「socket 排空」证明） | `mir2-rs/bins/game-gate/src/lib.rs` `GM_RECEIVE_OK` |

**要点**：ack 是「收到即回」的连接级信用，不带帧身份；若做 N 在途，只能按「TCP 有序 ⇒ ack 计数」
做信用窗口。这是流水线化设计的核心约束，也是风险源（§3.1）。

### 2.2 已并 master 的相邻能力（不是本卡）

- A+B 有界队列（卡 `openmir2-gateway-backpressure-frame-drop`，白名单 **T-281 / D-20**）：
  `gate_queue.rs:37/40/43` 三个 env（`MIR2_GATE_SEND_QUEUE` / `_QUEUE_BYTES` / `_QUEUE_FRAMES`），
  默认 `256 KiB / 4096 帧`（`gate_queue.rs:46/49`）。
- 关键性/合并（卡 `openmir2-gateway-frame-criticality-queue`、`openmir2-gate-noncritical-flood`）：
  `gate_criticality.rs` 的 `Channel` / `channel_of`；`gate_backpressure.rs` 的
  `MIR2_GATE_COALESCE`。非关键 AOI 帧在 `SendChecked>0` 时**立即丢弃并计数**。

### 2.3 多线部署：已具备（部署级，非代码改动）

| 事实 | 锚 |
| --- | --- |
| 路由表 `GameGateIP[0..GateCount]`（容量 16） | `mir2-rs/bins/game-svr/src/lib.rs` `game_gate_ips`（容量 16） |
| `ServerInfo.txt` 逐行 `ip 游戏网关ip 端口[,端口…]` ⇒ `GateCount = 对数` | `mir2-rs/bins/game-svr/src/lib.rs` `parse_server_table` |
| `GetRandpmRoute`：`Random(GateCount)` 抽线（走世界 RNG 流） | `mir2-rs/bins/game-svr/src/lib.rs` `GetRandpmRoute` |
| 每 game-svr 的 gate 槽位上限 `GATE_SLOT_CAPACITY = 20` | `mir2-rs/bins/game-svr/src/lib.rs` `GATE_SLOT_CAPACITY` |

### 2.4 结论

- **无**「N 在途」实现；**无**按线负载均衡/按线观测的代码（多线只有登录期随机路由 + 会话粘性）。
- 卡面的两个方案都仍是「待选型」，不存在可复核的既有实现。

## 3. A1 方案对比（给总监裁定用）

### 3.1 方案 P：流水线化（N 个在途）

- **机制**：`send_checked: i32` 改信用计数（0..N）；`CheckFirst` 时 `+1` 并发回显；收到
  `GM_RECEIVE_OK` 时 `-1`（按 TCP 顺序，累计计数即可）；`==0` 才 `Hold`。队列/criticality 规则保留。
- **内存**：每 gate 线 O(1) 计数；若按信用窗口记未确认字节，每线多一个窗口状态（<100B）。
- **复杂度/风险（高）**：
  1. **ack 语义是「收到」不是「写出」**——N 增大后，网关下游写缓冲里未排空的字节成倍增加；
     可能把瓶颈从 game-svr 发送口推到 gate 写缓冲/TCP，出现新的内存与延迟尾部。
  2. 阈值语义：`CheckBlock*10` 是「累积字节触发一次回显」，N 在途时需定义每信用窗口的字节口径，
     否则 `SendBlockCount` 的 oracle 语义被破坏。
  3. 顺序硬约束（T-281 裁决）要重写：`flush`、非关键直发、`GM_OPEN` 直发都依赖「`send_checked==0`」。
  4. 超时语义：50ms 只清一次；N 在途时需定义「哪个信用超时、清多少」。
  5. **协议级偏离**：改 game-svr↔gate 内部 `GM_*` 语义 ⇒ **D-* 登记 + 向 Owner 报告**（A5）。
- **预期收益**：单线理论上限 ×N（受 gate 下游写缓冲与 TCP 实际限制）；若 1000 档 offered ≈166k 帧/s、
  实发 32.1k 帧/s，N=4 有望把丢弃率从 81% 降到 ~25%（粗算，需窗口验证）。

### 3.2 方案 S：分线（会话分散到 20 条 gate 连接）

- **机制**：纯部署——`ServerInfo.txt` 列多端口（或一对多），game-svr 每端点一条连接一个槽位；
  登录期 `Random(GateCount)` 分配、会话粘性天然成立。**不改协议、不改帧**。
- **内存**：每线 `PendingQueue`（默认 256KiB）+ 合并槽 + 状态；20 线约 5MiB 量级。
- **复杂度/风险（中）**：不均衡（500 档实测 4 线有效并发 ≈3×，随机分配的方差 + 无按线观测）；
  运维复杂度（每线独立观测/告警）；`gate_stats` 的 `gate` 字段要能区分线（W-C 里只有 gate 0 是因为
  ServerInfo 只列了一个端口，不是多线的反例）。
- **预期收益**：线性到 20 线（协议不变）；但需要 (a) 按实测负载而非 bot 数分配，(b) 每线独立
  `gate_stats` 与丢弃率告警，(c) 避免「重试级联」放大（500 档无关键性版本的教训）。
- **前置**：无代码前置；窗口 A4 即可验证（500/1000/5000 × N=1/N=4/多线）。

### 3.3 建议

1. **先分线**：零协议偏离、装置已证（关键性版 N=1/N=4 均 500/500）、失败模式可回退（改 ServerInfo）。
2. **流水线化仅在「必须单线」时上**（例如部署约束不允许加端口），且必须先：
   (a) 用 W-D 数据证明单线分线后仍不够；(b) 完成 §3.1 的语义设计；(c) 按 A5 登记 D-* 并报 Owner。
3. **在此之前不做代码改动**（与 `ae611002` 的暂缓一致）。

## 4. 剩余验收映射（A1–A5）

| 验收 | 现状 | 本批产出 | 仍需什么 |
| --- | --- | --- | --- |
| A1 方案对比（内存/复杂度/风险/吞吐）+ 选型 | **未裁** | §3 对比表 + 建议 | 总监裁定（本卡阻塞点） |
| A2 顺序与正确性（同 socket 帧序、回显与 SendChecked 计数定义、无静默丢） | 既有口径仅覆盖单在途（T-281 顺序硬约束） | 本文 §3.1 列出 N 在途下需要重定义的四条 | 选型后实现 + 用例 |
| A3 牙（N 在途场景断言顺序/无丢/计数守恒；改回 1 ⇒ 回落基线） | 未实现 | §5 给出两方案各 6–8 条牙的设计 | 选型后实现 + 变异重放 |
| A4 窗口（500/1000/5000 吞吐 fps/字节、延迟分位、丢弃计数；上限从 ≈38k 提升多少） | W-B/W-C 只作旁证；W-D 未跑 | 本文用 W-C 数据算出现状基线（单线 32.1k fps、81% 丢弃） | W-D 窗口 + 选型后的对照窗口 |
| A5 D-* 登记 + Owner 报告 | 未做（流水线化才需要） | §3.1 明确要求 | 选型后随实现登记 |

## 5. 若总监点名实施方案：实现与牙清单（离线可做）

### 5.1 方案 S（分线）——几乎只动部署/观测
- 实现：`ServerInfo.txt` 多端口配置（无需代码）；如需**按线均衡**，另卡评估「登录分配策略」
  （不在本卡 A1 范围内，除非总监扩展）。
- 牙：多端口配置下 `gate_stats` 出现多个 `gate` 槽位；同会话全程粘性（不换线）；每线
  `overflow` 独立；随机分配下各线会话数在二项分布带内。
- 窗口（A4）：N=1 / N=4 / 20 端点 × 500/1000/5000；每线报 fps/字节/延迟/丢弃。

### 5.2 方案 P（流水线化）——协议级，默认关
- 实现：`MIR2_GATE_SEND_INFLIGHT`（默认 1 = 逐字节等价现有行为）；`send_checked` 改信用计数；
  `flush`/非关键/`GM_OPEN` 的「零信用」条件统一改写；TSV/`gate_stats` 增 `credits_in_use` 等列。
- 牙（构造级，必须可变异变红）：
  1. 信用=1 时发送序列与 `gate_stats` 与现状逐字节一致（等价回归）；
  2. 信用=N 时可同时压 N 个窗口，第 N+1 帧 `Hold`；
  3. 回显按 TCP 顺序逐次归还信用，多余/迟到 ack 不超额（不出现负信用/超发）；
  4. 超时：50ms 清**一个**信用（语义写死）；连续超时逐次归还；
  5. 顺序：队列非空时新帧仍先入队；`flush` 只在信用归零后；同会话 `SM_SERVERUSERINDEX → SM_LOGON` 不乱序；
  6. 非关键通道：信用>0 时仍立即丢且计入 `drop_noncritical`；不得直发插队；
  7. 计数守恒：`到达 − 实发 − 丢弃 − 队列溢出 = 0`（逐 tick）；
  8. 变异：把信用窗口改回 1 ⇒ 吞吐对照回落到基线（A3 的「对照」要求）。
- 风险闸：N≥2 必须默认关，窗口证明后再评估默认值；D-* 登记 + Owner 报告。

## 6. 本批证据与边界

- 事实核对脚本与输出：`E:/UserFleet/evidence-a4-window-20261208/A0-w-a-parity/80-gateway-throughput-readiness/`
  - `verify_throughput_facts.py`（含 `--selftest`，9/9；对真实 pin 树 + W-C 产物 PASS）；
  - `facts.json`、`code-anchors.txt`、`wc-evidence-extract.txt`。
- 边界：**未改产品代码、未起栈、未占端口、未推 master**；W-B/W-C 数字是旁证，不是本卡 A4 认证。
- 下一步：总监在 A1 上裁定（维持暂缓等 W-D / 点名方案 S 或 P）；点名后本 worktree 可直接开工。
