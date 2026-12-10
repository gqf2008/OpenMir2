# `db_write_pending` 计数错配（`openmir2-db-write-pending-counter-mismatch`）

> tier L（P2 指标修正），`window_required=false`。不改协议/帧/业务分支。

## 1. 背景（G 窗归因）

G 窗（2026-12-10，wG-02 arm-A，rev 7b486721a）读到的 `ENTRY_TELEMETRY` 曲线：

- `db_write_pending` 自 17:33:17 起长期为 **1**，`db_flush_age_ms` 单调增至 **218s**（17:37:09），
  17:37:13 才归 0；
- 同期 db-srv 日志证明 1000 条取档帧**全部到达**并处理完（19.9s 内）⇒ **不是真实写卡顿**。

归因报告：`E:/UserFleet/evidence-windowG-churn-20261210/ANALYSIS-in_world124.md` §4 H5。

## 2. 机理（代码锚，改动前）

1. **顺序竞态**：`record_db_enqueued` 在 `req_tx.send` **返回后**才调用（`lib.rs` 的取档发送点：`load_human_rcd_request` 构造后紧跟的 `req_tx.send`）。
   writer 任务可能在 `send` 返回后立刻写出并先调 `record_db_written`——对计数 0 做 `fetch_sub`
   会被钳回 0（`prev <= 1 ⇒ store(0)`），随后入队的 `fetch_add` 留下**永不配对的 +1**。
2. **计数域不对称**：writer 对**每一帧**写出都递减，而入队侧只数取档帧；同一条 DB 链路上还有
   存档帧（`lib.rs` 的 `drain_zone_saves` 与 `send_save_packet` 两处 `req_tx.send`），其写出会把取档 pending 清 0。

⇒ `db_write_pending>0 且 flush_age 持续增大` 这条「写端被对端背压」判据在本窗**误触发**。
与 in_world=124 无因果（该窗瓶颈在读侧摄取 ≈10.65 帧/s），本卡只修指标。

## 3. 修法

- 三处 `req_tx.send` 统一「**先 `record_db_enqueued` 后 send**」，Err 臂用 `record_db_written`
  **回滚占位**；
- 计数域写明：`db_write_pending` = 经 `req_tx` 的**全部帧**（取档 + 各类存档），与 writer 的
  逐帧递减同源。

## 4. 牙

- `telemetry.rs`（扩 `db_write_pending_tracks_oldest_unwritten`）：
  - 负例：旧顺序「先写后记」⇒ 必挂 1（复现 G 窗成因）；
  - 新顺序：取档帧 + 存档帧 → 两次写出严格归零；
  - send 失败回滚后 pending 与队首时刻归零。
- `lib.rs` 静态牙（`db_write_pending_wiring_sits_on_both_ends`）：三处发送点前必须有
  `record_db_enqueued`、每个 `Err(_)` 臂都回滚；writer 侧递减唯一、断链归零、读侧时刻唯一。

## 5. 验证口径

- 五门（fmt/clippy/test/msgcodegen/docs_anchor）随 16l 编译批执行；本卡不单独起窗。
- G 窗旧日志**不回填**：旧实现复算即挂 1；新实现重跑同场景应维持 pending≈0（旁证，非门）。
