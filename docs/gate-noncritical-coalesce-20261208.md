# 非关键帧洪泛：turn 对合并槽（默认关）与日志复算判据

- 卡：`openmir2-gate-noncritical-flood`（tier L；总监 2026-12-08 裁决：扩为「分析 + 最小实现」，
  **合并开关默认关**，窗口证据后再单独一次变更翻默认开）
- 前序：`docs/gate-frame-criticality-20261115.md`（两通道分类与非关键帧丢弃口径）、
  `docs/gate-backpressure-a-b-20261115.md`（关键帧有界队列）
- 代码：`mir2-rs/bins/game-svr/src/gate_backpressure.rs`（合并槽 + 计数）、
  `mir2-rs/bins/game-svr/src/lib.rs`（`send_noncritical` 接线 / 冲刷 / 会话释放清理）
- 判据工具：`tools/botload/gate_stats_recompute.py`（只读复算器，`--selftest`）

## 1. 结论（一句话）

非关键丢弃的绝对大头是 **turn 对**（`SM_TURN(10)` + `SM_FEATURECHANGED(41)`，`RM_TURN` 支成对产生）。
最小实现只对这对帧做「按 `(session, actor)` 留最新一帧」的合并，且**只作用于本来就会丢的帧**；
默认关（`MIR2_GATE_COALESCE=1` 开），关键帧通道/直发路径/顺序约束一概不动。

## 2. 现象与账本（卡面 2k 长 ramp，worker-101 数据）

运行目录：`E:/UserTemp/l25-slice/hin-info-2k-long-20261123-0255`

| 指标 | 值 |
| --- | --- |
| 非关键直发 / 尝试 | 20,143,487 / 442,567,494（4.55%） |
| `drop_noncritical_frames` | 422,424,007（≈14.78GiB） |
| top 丢弃 ident | 41: 209,588,475；10: 209,583,712（合计 **99.23%**）；11: 1,681,811；657: 964,505；14: 203,561 |
| 关键通道溢出 | 18,298 帧 / 1,595 会话（`degrade_inworld`；`close_inworld=0`） |
| 队列高水位 | `max_depth_frames_hw=4096`（约 249s 触顶；字节 65.3%） |
| 丢弃原因 | 全部 `why=CriticalPending`（关键队列非空期间非关键帧一律让路） |

**口径诚实**：2k 是 bot 固定转身负载，turn 占比可能高于真实玩家。判据与工具**不写死 2k 数字**，
按任意一次运行的 `gate_stats.ndjson` 复算。

## 3. 为什么只合并 turn 对

oracle `RM_TURN` 支固定产两帧（`bins/game-svr/src/downlink.rs:380-386,579`）：`SM_TURN(10)` +
`SM_FEATURECHANGED(41)`，同 `Recog`。两帧的内层 12B 命令头都带 actor（`command_head` 的 `Recog`），
且「最新值即真相」（朝向 + 外观特征都会被后续转身覆盖）。

逐 ident 决策（完整分类见 `gate_criticality.rs` 的 `NON_CRITICAL_IDENTS`）：

| ident | SM_* | 处置 | 理由 |
| --- | --- | --- | --- |
| 10 / 41 | SM_TURN + SM_FEATURECHANGED | **合并（本卡）** | 最新值即真相；成对、可按键识别 actor |
| 53 / 657 | HP/MP、状态位 | 维持丢弃 | 已有 oracle `SendUpdateMsg` 头-only 去重先例（`crates/world-bevy/src/msgqueue.rs` 的 `send_update_msg`），后续可另卡 |
| 11 / 13 | SM_WALK / SM_RUN | 维持丢弃 | 「合并最新位置」会改变客户端插值/路径观感，风险高，另卡评估 |
| 6/7/9/28/43 | RUSH/RUSHKUNG/PUSH/MOVEFAIL/43 | 维持丢弃 | 动作序列，下一步覆盖 |
| 8/14–26 | 攻击/施法动画族 | 维持丢弃 | 一次性动画，丢一次无永久不同步 |
| 31 | SM_STRUCK | 维持丢弃 | 瞬时飘字；HP 由 53 覆盖 |

**不做**：聚合帧、缩 AOI 半径、改通道、源端（AOI 广播构造）去重——只写提案，另卡裁决。

## 4. 最小实现

### 4.1 开关

- `MIR2_GATE_COALESCE`：**缺省 0（关）**；只有 `=1` 开。关闭时整条路径零副作用（不入槽、不计数）。
- 翻默认开需**另一次变更 + 窗口证据**（2k ramp A/B 对拍 + `gate_stats_recompute.py` 复算下降）。

### 4.2 触发点（只碰「本会丢」的帧）

`lib.rs::send_noncritical` 的两个丢弃分支（`why=CriticalPending` / `why=SendChecked>0`）内：

- `ident ∈ {SM_TURN, SM_FEATURECHANGED}` 且能取到内层命令头 `(ident, Recog)` ⇒ 入槽（同键覆盖为最新）；
- `drop_noncritical_frames` **仍照常计数**：守恒公式 `收到 = noncritical_sent + drop_noncritical` 不变；
  `coalesce_sent_frames` 是「从丢弃里捞回」的第二层计数，不参与该守恒。
- 其它 ident 原样丢弃（行为与今天逐字节相同）。

### 4.3 冲刷点（与直发同条件，顺序守卫不放宽）

只在 **`SendChecked == 0` 且关键帧队列 `pending` 为空** 时冲刷：

1. `GM_RECEIVE_OK` 清零点之后（先 `flush_pending`，再 `flush_coalesce`）；
2. 50ms 超时补发臂之后；
3. `send_noncritical` 入口（空闲时先排空，更旧的 turn 先于本帧）；
4. select 的 100ms 兜底臂（`coalesce_deadline`；洪泛停止后不必等下一个 AOI 帧）。

冲刷按 `(session, actor, ident)` 升序，**同 actor 的 10 必先于 41**；跨 actor 顺序无客户端依赖。
冲刷帧走既有 `send_direct`，保留 oracle 的 `SendBlockCount`/`CheckBlock*10` 记账；一旦撞阈值
（`send_direct` 发 `GM_RECEIVE_OK` 并置 `SendChecked=1`）立刻停，余帧等回显/超时。

### 4.4 有界与内存口径

- 每会话 **256 帧**（`COALESCE_SESSION_MAX_FRAMES`）、每条 gate 线 **4096 帧**
  （`COALESCE_GATE_MAX_FRAMES`）；超限逐出**最旧**（按插入序 `seq`）并计 `coalesce_overflow_frames`。
- 覆盖同键是热路径（O(log n)）；「新 actor 超限」才逐出（会话内 ≤256 项扫描 / 全局惰性堆）。
- 内存上界 ≈ 4096 帧 × 帧长（turn 帧通常 <150B）≈ 数百 KiB/gate 线，与既有 5MiB 队列口径同阶。

### 4.5 SessionId 复用防护

合并槽存完整 wire（外层头带 `SessionId`）。会话释放（`GM_CLOSE`/认证失败/`KickUser`）时除既有队列残留
清理外，同步 `purge_session` 掉该 `SessionId` 的槽帧并计 `coalesce_purged_frames`——否则旧会话的
turn 帧会投给复用同一 `SessionId` 的新会话（与卡 `openmir2-gateway-frame-criticality-queue` P3 F2 同病）。

## 5. 观测字段（汇总与 NDJSON）

`event=gate_backpressure_summary` 与 `MIR2_GATE_STATS_OUT` 的 `gate_stats.ndjson` 新增（字段名写死）：

| 字段 | 含义 |
| --- | --- |
| `coalesce_overwritten_frames` | 入槽覆盖数（= 本会丢但被合并的帧数） |
| `coalesce_sent_frames` | 从槽冲刷补发的帧数（turn 对 = 2 帧/对） |
| `coalesce_overflow_frames` | 槽满逐出的帧数 |
| `coalesce_purged_frames` | 会话释放清掉的槽帧数 |
| `coalesce_slots_current` / `coalesce_slots_max` | 当前槽帧数 / 高水位（gate 线级） |

既有字段语义不变；逐帧日志仍走 `event=gate_frame_drop reason=NonCritical why=…`（合并发生在丢弃分支内部，
`why` 不变）。

## 6. 判据与工具

工具：`tools/botload/gate_stats_recompute.py`（只读；字段名写死；不写死 2k 数字）。

```bash
# 单跑账本复算（含 turn 洪泛识别）
python -I -B tools/botload/gate_stats_recompute.py gate_stats.ndjson --expect-coalesce off
# 开合并的一跑
python -I -B tools/botload/gate_stats_recompute.py gate_stats-on.ndjson --expect-coalesce on
# 开/关两跑对照（drop 下降只是读数；RED 只源于结构检查）
python -I -B tools/botload/gate_stats_recompute.py --before off.ndjson --after on.ndjson
```

判据（结构，非墙钟）：

- **C1 洪泛识别**：窗口内 `drop/(drop+sent) > 0.5` 且 top2 丢弃 ident 都在 `{10,41}`。
- **C2 开关一致**：`--expect-coalesce off` ⇒ 槽计数全 0；`on` ⇒ `coalesce_sent + coalesce_overwritten > 0`。
- **C3 有界**：`coalesce_slots_max ≤ 4096`。
- **C4 字段存在**：缺任一 `coalesce_*` 字段 ⇒ RED（fail-closed；旧二进制/未设 `MIR2_GATE_STATS_OUT` 一眼可见）。
- **C5 对照**：开合并的跑必须有槽活动；`drop` 差值与负载同向解释（读数）。

## 7. 牙与变异

服务内用例（`lib.rs` / `gate_backpressure.rs` 测试模块）：

| 牙 | 用例 | 断言 |
| --- | --- | --- |
| ② 合并开行为 | `coalesce_turn_pair_keeps_latest_and_flushes_in_order` | 拥塞期 3 对 turn ⇒ `overwritten=4`、槽留 1 对；清零后客户端恰收到**最后一对**（10 先 41 后），`sent=2` |
| ① 关=红 | `coalesce_off_keeps_todays_drop_behavior` | 合并关 ⇒ 槽计数全 0、客户端静默；把默认值误改开/关闭仍有副作用 ⇒ 红 |
| ③ 顺序守卫 | `coalesce_flush_waits_for_critical_backlog` | 关键积压存在 ⇒ 槽不冲刷；`SM_LOGON` 先到，turn 对随后 |
| ④ 非拥塞等价 | `coalesce_enabled_idle_path_is_unchanged` | 槽空且可直发 ⇒ 帧逐字节等于今天（`NonCriticalSent`，槽计数 0） |
| 有界（会话） | `coalesce_session_cap_evicts_oldest_and_counts` | 300 actor ⇒ 留 256、`overflow=44`、最旧被逐、最新留住 |
| 有界（gate） | `coalesce_gate_cap_evicts_oldest_across_sessions` | 5000 帧 ⇒ 留 4096、`overflow=904`、全局最旧被逐 |
| 键序 | `coalesce_keeps_latest_per_key_and_flushes_in_key_order` | 同键只留最新；`(session, actor, ident)` 升序 |
| 关闭透明 | `coalesce_off_is_transparent` | 关闭时 `insert` 不分配、快照全零 |
| 会话清理 | `coalesce_purge_session_removes_only_that_session` / `released_session_coalesce_residue_is_purged` | 只清该 `SessionId`，重复清理无副作用，清零后不投给复用者 |

变异实测（2026-12-08，逐条还原；`lib.rs` 改前=改后 sha256 `0e920f9d91c613a2…`，
`gate_backpressure.rs` 改前=改后 sha256 `0ac122dc3f211120…`；还原后同批 10 passed、`git status` 干净）：

| 变异 | 红掉的用例与原始断言 |
| --- | --- |
| M1 删 `maybe_coalesce` 两处接线（lib.rs） | `coalesce_turn_pair_keeps_latest_and_flushes_in_order` FAILED：`同键只留最新一对 left: 0 right: 2`（rc=101） |
| M2 `flush_coalesce` 去掉 `pending` 非空守卫（lib.rs） | `coalesce_flush_waits_for_critical_backlog` FAILED：`此阶段不得有字节上线`（rc=101，turn 对越过积压） |
| M3 会话/全局上限改成 `usize::MAX`（gate_backpressure.rs） | `coalesce_session_cap_evicts_oldest_and_counts` left 300 / right 256；`coalesce_gate_cap_evicts_oldest_across_sessions` left 5000 / right 4096（rc=101） |
| M4 开关被忽略（`new(enabled)` 恒 true，gate_backpressure.rs） | `coalesce_off_keeps_todays_drop_behavior` FAILED：`关闭时不得入槽/计数 left: current 2 / right: 0`（rc=101） |

## 8. 待办 / 翻默认开的前置

1. **真机 A/B**（R 窗口另排）：同一 botfleet 负载跑 `MIR2_GATE_COALESCE=0/1` 两跑，`MIR2_GATE_STATS_OUT`
   落盘；跑 `--before/--after` 对照 + 单跑 `--expect-coalesce on`。
2. 语义偏差登记：合并是 oracle 没有的新行为，按项目规则登记 T-*（编号待总监给）；
   依据同 oracle `SendUpdateMsg` 头-only 去重（`BaseObject.Message.cs:283-304`）的「最新值覆盖」先例。
3. 翻默认开：单独一次变更（`ENV_COALESCE` 缺省 1），附上述窗口证据；本卡保持默认关。
