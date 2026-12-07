# openmir2-admission-queue-not-reject — 5000 档准入墙：溢出改「会话级排队」不拒绝

> 状态：**实现完成（提交 1–4），单测红→绿齐备；5000 档真机验收待总监排窗口**（2026-12-07）。
> 车道：`.worktrees/admission-queue`，分支 `card/admission-queue`（principal `openmir2-e6`，
> 基线 master `546ac6b33`）。判据分级：**R**（真机对拍 5000 档由总监另排）。
> 关联：白名单 `T-338`（`mir2-rs/tests/parity/whitelist.md`）；上游行为登记
> `T-281`/`T-282`/`D-20`（网关背压 A+B / 关键性双通道）。

## 0. 背景与目标

T-282 分流后，关键帧队列溢出对「未进世界」会话仍走**立即 `GM_CLOSE` 拒绝登录**。
5000 档容量实验里这条路径是准入墙：满载窗口内刚到的登录批次被背压挤掉后直接踢线，
客户端表现为反复「连接被服务端关闭」，无法靠重试收敛。

本卡把「溢出即拒绝」改成**会话级准入等待（deferred admission）**：

1. 未进世界会话的批次溢出 ⇒ 登记等待表（**不关会话、不缓存帧**）；
2. 帧闸门丢弃该会话在等待期的帧（计数，不再静默）；`MarkInWorld` 被持有；
3. 帧队列降到低水位后按 FCFS 放行，**整段重发进入序列**（登录输入源副本，不是帧队列）；
4. 拒绝仅剩两条：**超龄**（`MIR2_ADMISSION_WAIT_BUDGET_MS`，缺省 45000ms）与
   **超容**（`max_deferred = 4 × 在册会话数`），走原 `GM_CLOSE` 链并分类计数。

## 1. 设计

### 1.1 gate 侧（`bins/game-svr/src/admission_queue.rs` + `lib.rs` 的 gate_conn）

- 每条网关线一份 `DeferredAdmission`：`budget_ms`、`entries: HashMap<session, DeferredEntry>`、
  `wait_ms_max`。`defer()`：已在表 ⇒ `AlreadyDeferred`（幂等）；已超龄 ⇒ `RejectedAge`；
  超容 ⇒ `RejectedCapacity`；否则登记并返回 `Deferred`。
- 溢出分支（`queue_or_reject`，`in_world == false`）先试等待表：Deferred/AlreadyDeferred ⇒
  用 `PendingQueue::retain` 清掉该会话在队列里的前缀帧（防放行后重复投递），记账
  `admission_frame_dropped`，返回日志 note；RejectedAge/RejectedCapacity ⇒ 落回原
  `GM_CLOSE` 拒绝链，分类计数。
- 定时巡检（`admission_housekeeping`，`ADMISSION_TICK_INTERVAL = 100ms`；表空时 select
  分支不武装 ⇒ 空闲零扫描；`admission_next` 为绝对截止时间，命令洪峰下不被推迟）：
  ① 剪枝（socket 不在槽表 / session 不符 ⇒ 摘除）；② **先**超龄拒绝（`sweep_age`，
  `claim_session_close` 去重）**后**低水位放行（`release_oldest`，严格低水位 = 帧数与
  字节都 ≤ 一半）；③ 放行发 `GateEvent::AdmissionReleased`。
- 帧闸门：等待表含该会话 ⇒ `apply_sim_cmd_async` 的 `SendFrame`/`SendRaw` 丢弃并记账；
  `MarkInWorld` 被持有（不得把会话当已进世界）。

### 1.2 sim 侧（`lib.rs`）

- `finish_login` 在发完进入批次后留 `RetainedLogin`（`EnterWorldInputs` 源数据副本 +
  line/socket/first_ms/deferred）到 `HostLoop.admission_inputs`。
- 事件落实：`AdmissionDeferred` ⇒ 标 deferred；`AdmissionCommitted`（非等待会话批次已进
  网关帧队列）⇒ 丢副本；`AdmissionReleased` ⇒ 取副本、删尚未排空的 `login_tails` 表项、
  `resend_admission_login` 重发 before+after 两段（after 的 AOI 槽形按放行当 tick 重算）
  并补 `MarkInWorld`。
- 清理：`Closed` 臂删副本；tick 顶 TTL 巡检（`2 × 预算`，表空零开销）兜「事件丢失 /
  该区未消费」的残留。

## 2. 不变量与计数

| 不变量 | 保证方式 |
| --- | --- |
| `close_inworld_sessions = 0` | 等待表只收 `in_world == false` 会话；`MarkInWorld` 被持有 ⇒ 等待期恒 false |
| 关键帧不静默丢 | 队列内前缀帧被清除后由放行重发覆盖；等待期新帧计 `admission_frame_dropped` |
| `rejected_sessions == rejected_by_age + rejected_by_capacity` | 每次拒绝恰好归一类；`claim_session_close` 去重（重复关闭计 `Duplicate`） |
| 同一会话重复溢出幂等 | `AlreadyDeferred`（不重复登记、不重复发事件） |

**口径（复核 F5）**：`rejected_sessions` 是本卡的**拒绝决策数**
（`rejected_by_age + rejected_by_capacity + rejected_immediate`，同一会话按
`claim_session_close` 去重），不是「`GM_CLOSE` 发送尝试数」——既有文档
`docs/gateway-multiline-sharding-20261115.md` §4 的 `rejected` 列是后者，跨批等值对比
不得直接对齐（按三类分解并扣除去重差）。

计数（`gate_backpressure::DropStats`，进 5s 汇总行与 NDJSON）：`queued_admission_sessions`、
`queued_admission_current`、`released_admission_sessions`、`rejected_by_age`、
`rejected_by_capacity`、`rejected_immediate`、`admission_wait_ms_max`、
`deferred_admission_max`、`admission_frame_dropped`。日志：`event=admission_deferred`
（IP=INF 限速） / `event=admission_released` / `event=admission_rejected reason=age|capacity`。

## 3. 写集

| 文件 | 内容 |
| --- | --- |
| `mir2-rs/bins/game-svr/src/admission_queue.rs` | 新模块：`DeferredAdmission`/`DeferredEntry`/`DeferOutcome`/`RejectReason` + 单测 |
| `mir2-rs/bins/game-svr/src/gate_backpressure.rs` | `DropStats` 准入字段 + `note_admission_*` + 汇总/NDJSON 字段 |
| `mir2-rs/bins/game-svr/src/lib.rs` | 溢出分支、`admission_housekeeping`、定时分支、事件三变体、帧闸门/`MarkInWorld` 持有、`RetainedLogin`/`resend_admission_login`、Closed 清理、TTL 巡检 + 单测 |
| `mir2-rs/tests/parity/whitelist.md` | `T-338` 登记 |
| `docs/issues/openmir2-admission-queue-not-reject.md` | 本卡 |

**不碰**：网关进程（game-gate / login-gate）收发路径、AOI 卡写集、协议/帧编码。

## 4. 提交

| 提交 | 内容 |
| --- | --- |
| `0a7842fa3` | 提交 1：模块 + 溢出分支 + 单测（M1–M8 变异牙） |
| `1d7d40818` | 提交 2：gate 侧定时巡检 + 放行/拒绝事件 + 计数（边界钉「先拒绝后放行」、空闲不空转） |
| `a13c3b49b` | 提交 3：sim 侧输入源副本 + 放行重发 + 关闭/TTL 清理（M1/M2/M4 变异牙） |
| `2810a9a9f` | 提交 4：文档 + `T-338` 登记 |
| **`f7356b053`** | **复核返工**（openmir2-84 F1/F2，approve 即在本 head）：F1 放行保留副本（重发再溢出仍能二次重发，删除点=重发批次落定后的 `AdmissionCommitted`）；F2 副本/事件按 `(chr, socket)` 配对、`Closed` 删副本移到 T-101 陈旧判定之后；新增 F1/F2 用例 |

## 5. 证据

- 门（worktree 内，`CARGO_TARGET_DIR=E:/UserTemp/admission-queue-target`，`-j 2`）：
  `cargo check -p game-svr` / `cargo clippy -p game-svr --all-targets -- -D warnings` /
  `cargo fmt --all -- --check` 全绿；
  `cargo test -p game-svr --lib admission` **21 passed / 0 failed**（提交 1–4 时 19 条；
  复核返工 `f7356b053` 新增 F1/F2 两条后 21）；
  `gate_backpressure` **20 passed / 0 failed**；
  `finish_login_enters_world_online_table_and_emits_frames` **1 passed**（含副本保留与
  重发帧数/`MarkInWorld` 断言）。
- 变异牙（逐条应用 ⇒ 红 ⇒ 还原复跑绿）：提交 1 的 M1–M8（溢出关会话、审计跳过、
  剪枝不删、放行无视低水位、证据缺口、计数器不改、`budget` 边界、`AlreadyDeferred`
  计数）；提交 3 的 M1（TTL 边界 `<=`→`<`）、M2（删放行 `MarkInWorld`）、M4（删副本登记）；
  复核返工 `f7356b053` 的 M-F1（退回「先删副本再重发」⇒ `admission_release_keeps_copy_so_second_cycle_can_resend` 红）、
  M-F2（三个 helper 退回只按 chr ⇒ `stale_socket_events_do_not_touch_new_admission_copy` 红）。
- 全量 `cargo test -p game-svr`（`f7356b053`，私有 target，`-j 2`）：**2910 passed / 0 failed**
  （复核与本卡合并候选门独立复跑）。
- 守卫：`admission_lane_has_no_dead_code_allow` 扫描三文件中的临时 `allow(dead_code)`/
  `cfg_attr(not(test), allow(dead_code))` 标记字面量，命中即红；最终 head 已清零。

## 6. 未做 / 已知观测项

1. **v1 不做 AOI 重同步**（总监裁定②）：等待窗口内其他玩家的 AOI 帧按闸门丢弃，放行时
   不补发；放行后首个 AOI tick 的普通出现/移动帧补齐视野。真机 5000 档观察记录。
2. **放行重发会重复投递半段登录帧**：等待开始时已从队列写到线上的前缀无法撤回，放行按
   源批次整段重发 ⇒ 客户端收到重复登录批次（协议面可重复消费）。真机观察记录。
3. **区 k 限制**：准入事件路由到宿主区（区 0）；区 k 实例上的 `RetainedLogin` 不会被等待
   表消费，只由 TTL 巡检清除（当前登录只在宿主区 `finish_login`，区 k 无生产写点）。
4. **5000 档真机对拍**：由总监排窗口（R 级，`window_required=true`）；本卡合并后保持
   `in-progress`/needs-review，窗口证据回填后才 `closed`。
5. **后续卡候选（复核建议，不阻塞）**：F3 `queued_admission_current` gauge 在 prune /
   KickUser 删除时未更新（只在登记/放行/拒绝处更新）；F4 卡面内存上界只数等待表条目，
   `RetainedLogin.inputs`（每会话一套进入序列源数据，4×在线条最坏）未计入估算。
6. **运维口径**：`MIR2_ADMISSION_WAIT_BUDGET_MS`（默认 45000）与 `max_deferred=4×onlin`
   是容量调参面；预算 0 = 下一次巡检即超龄（等价原立即拒绝，供回退）。

## 7. 契约

- 帧编码 / 协议 / `SM_*` 语义零改动；`GM_CLOSE` 是既有帧。
- 新环境变量 `MIR2_ADMISSION_WAIT_BUDGET_MS`（毫秒；非法/缺省回落 45000）。
- 行为差异仅在高负载溢出时（见 `T-338`）。
