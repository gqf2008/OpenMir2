# DBSrv save/load serial — 阶段 3（T-345）优先级队列实现记录

- 卡：`openmir2-dbsrv-save-load-serial`（仅阶段 3；默认 off；设计依据 DESIGN-R7 §3 已双审通过）
- 分支：`feat/openmir2-dbsrv-stage3`，base master `e16030767`（含阶段 2 T-344 与 T-342 R9）
- 开关：`MIR2_DBSRV_PRIORITY` 只有**精确字面 `"1"`** 开启；未设置/空/空白/`0`/`true`/非法均 off（不产生新日志/新任务/新计数）。
- off 路径：`conn_task` 原样分派到 `conn_task_serial`，保留原读→`process`→写循环；不建 scheduler/worker/队列/新任务拆分，帧/日志/回包/probe 逐字节现行行为。
- on 路径（仅 DBSrv 6000 面，`mir2-rs/bins/db-srv/src/data.rs` + 纯状态机 `sched.rs`）：
  - 每连接 reader 任务（读 head/body、原校验日志/continue/break、probe active 时在 body 读毕且整帧解析后入队前采 `t_read_done`）+ 单 SQL worker 任务 + 单 writer 任务（保持 `mpsc::unbounded_channel<Vec<u8>>` + write_all/flush）。
  - 分类预览 `preview_request` 与 `process` 共享 `classify_request`/`process_envelope` 判定：Load 高、Save/Other 低；键仅当进入 `process_server_msg` 时从 `LoadCharacterData`/`SaveCharacterData` 的 `account`/`chr_name` 提取并 `to_ascii_lowercase` 折叠，空串/缺字段/解析失败不构造键；未知 ident/缺 Message/坏消息头/包长不足/坏签名等仍入队由 worker 调原 `process` 走原日志/回包/Close。
  - Account∪Chr 双键局部 FIFO 屏障含 in-flight；同 account 任意角色、同 chr 任意账号严格到达序；无键作业按 class 直接进 ready。
  - 4:1 加权公平：高/低均非空时高预算 4 后必选低并清零；仅高存在时额度置满，低一出现下一次立即让低。
  - 有界队列：1024 帧 / 8 MiB（含 in-flight；按请求 body 字节 `max(1, body_len)`）；满则 reader 阻塞等待容量释放，不丢/不拒绝/不跳过；TCP 自然背压。
  - 终止作业（sign 不匹配将返回 Close）在 reader 入队后停止读取，由 worker 在所有已接受普通作业之后执行；EOF/read error 无伪作业，worker 排空已接受队列后退出；非终止作业返回 Close 立即终止清理。
  - 收尾：`CONN_SHUTDOWN_DRAIN_TIMEOUT_MS=5000`（reader 停止后等待 worker 排空 + writer flush 总上限），`WRITER_FLUSH_TIMEOUT_MS=2000`（正常排空 writer 上限）；超时强制 abort 并按快照计 `priority_aborted_total` / `priority_writer_aborted_total`；in-flight 由 RAII guard 释放键防 panic/取消悬挂。
- 计数（仅 on，本地快照 + 进程级镜像，off 全 0/不采集）：`priority_enqueued_total`、`priority_high_dispatched_total`、`priority_low_dispatched_total`、`priority_dispatched_total`（=high+low）、`priority_completed_total`、`priority_process_err_total`、`priority_aborted_total`、`priority_writer_aborted_total`、`priority_queued_current`、`priority_queued_bytes_current`、`priority_in_flight_current`、`priority_queue_wait_ms_max`。守恒：`dispatched=completed+process_err`，`enqueued=dispatched+aborted+queued+inflight`；forced abort 的 in-flight 归入 aborted、不计入 dispatched。进程级镜像用单锁读写（`sched::global_snapshot()` 得到一致快照，无跨字段撕裂）。
- **P3 补口 — 生产 on-path 可读统计出口（窗口用）**：
  - 新 env `MIR2_DBSRV_PRIORITY_STATS`：只有**精确字面 `"1"` 且 `MIR2_DBSRV_PRIORITY=1`** 时生效；未设置/其它值/priority off ⇒ 不建统计任务、不输出任何行、off 行为逐字节不变。
  - 可选 `MIR2_DBSRV_PRIORITY_STATS_EVERY_MS`：正整数毫秒，缺省 `5000`；缺失/非法/`0` 回落 `5000`（与既有一致性 env 的 fail-closed 口径）。
  - 输出行（`log::info`，独立 `[DBPRIO]` 前缀，**不改 `[DB6000]`/`[DB6000_SQL]`/`[DB6000_SUM]` 行格式**）：
    `[DBPRIO] scope=<start|periodic|conn_close> priority_enqueued_total=<n> priority_high_dispatched_total=<n> priority_low_dispatched_total=<n> priority_dispatched_total=<n> priority_completed_total=<n> priority_process_err_total=<n> priority_aborted_total=<n> priority_writer_aborted_total=<n> priority_queued_current=<n> priority_queued_bytes_current=<n> priority_in_flight_current=<n> priority_queue_wait_ms_max=<n> conserved=<0|1>`
  - 触发：`data::run` 启动时若双 env 开则输出一条 `scope=start` 并启动周期任务（间隔 `EVERY_MS`，输出 `scope=periodic`）；每个 on 路径连接收尾输出一条 `scope=conn_close`。`conserved` 是两条守恒式的派生标志（`dispatched=completed+process_err=high+low` 且 `enqueued=dispatched+aborted+queued+inflight`）。
  - 窗口判据用 `[DBPRIO]` 行核对队列深度/字节/等待/守恒与 `priority_*` 累计；默认 off 不采集/不输出，on 但未设 `MIR2_DBSRV_PRIORITY_STATS=1` 也不新增日志。
- probe：复用现有 `db6000probe::begin/scope/note`，不改行格式；on 时 `queue_ms` 覆盖 body 读毕→worker begin 的排队时间，`service_ms` 不含排队，`conn_no` 每连接恒定，`ident/chr/sql_n` 归属 worker scope；off 保持原 `~0` 语义。
- 红牙：`sched.rs` 单元测试 + `data.rs::priority_tests` 集成/对照测试覆盖 3-R1..3-R19；变异实跑 19/19 KILLED（证据见 `E:/UserFleet/evidence-dbsrv-stage3-20261216` 对应日期目录）。
- **P3 补口测试（第二阶段分支 `feat/openmir2-dbsrv-stage3-p3`）**：`sched::tests::stats_line_has_all_fields_and_conserved_flag`（行格式/守恒标志）；`data::priority_tests::priority_stats_gate_interval_and_active_combo`（env 字面 `"1"` + priority off 不生效 + 周期解析）；`data::priority_tests::off_serial_end_to_end_matches_priority_envelope_frames_and_probe`（真实 `conn_task_serial` vs `conn_task_priority` 经 loopback ephemeral 对照：缺 Message/坏消息头/FailReply/未知 ident/坏 packet_code/坏 ServerRequestData body/坏 sign Close 的回包逐字节相同、probe `ident/chr/ok` 归属一致；测试用 `Db::lazy_for_tests` 惰性池不建连接，不走 DB 路径；timing/conn_no 属连接序号/墙钟差异不逐字节比较）。
- 窗口/env 债：tier=R（`window_required: true`），收益未实测；窗口需记录实际 env（`MIR2_DBSRV_PRIORITY`、`MIR2_DB6000_PROBE` 等）与 `priority_*` 计数/队列等待/守恒，并核对同 account 任意角色与同 chr 顺序、`load_rcd` 终态与无额外 `[非法请求]` WARN、回包 qid/body 逐字节一致、低队列 save 不饿死、无丢帧/拒绝/背压超时。移除条件：窗口证明无需优先级（索引/阶段 2/4 足够）后评审删除 env（含 `MIR2_DBSRV_PRIORITY_STATS`/`MIR2_DBSRV_PRIORITY_STATS_EVERY_MS`、统计任务与 `[DBPRIO]` 行）与 `sched.rs`/priority 编排；回退只需移除/改 env 并重启 DBSrv，无 DB 迁移。
- 未做：阶段 4（T-346）多连接/分片、GameSrv 改动、协议/事务/池配置变更；真机窗口另排。
