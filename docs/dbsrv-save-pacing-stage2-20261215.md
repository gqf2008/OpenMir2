# DBSrv save/load serial — 阶段 2（T-344）周期存档节流实现记录

- 卡：`openmir2-dbsrv-save-load-serial`（阶段 2 only；设计依据 `docs/design-dbsrv-save-load-serial-R7.md` §2，双审通过）
- 分支：`feat/openmir2-dbsrv-stage2`（merge master `fd2e9f094`（含 T-342 R9 实现）；base 早期为 `bada6ac99` + T-344/345/346 预约）
- **T-342 集成**：3 个生产发送点（T-342 `drain_zone_saves_from` 批量 helper / `dispatch_load_request` / `send_save_packet`）全部保留 `record_db_enqueued` → `register_expected(qid)` → send，Err 臂 `record_db_written` + `unregister_expected(qid)`；阶段 2 单条区存档派发走 `drain_zone_save_one` 包装（不直接 send，内部调用 T-342 `drain_zone_saves_from(vec![req])` 保持总发送点 = 3）；T-342 `apply_queue_abandons`/`process_with_abandon`/shutdown ShutdownSave 短锁/LR-1..19 全部保留。
- **P3 记录**：R7 §2.2 的 helper kind 未加到 T-342 batch helper 签名（为保 LR-13 seam 与 LR-14 3 发送点）；on 路径区 k 周期经 `drain_zone_save_one` 沿用 T-342 helper 既有“（区断线）”日志文案，属条件化日志偏离，已在 verify 披露；关服排空 `PeriodicZone0` 时生产调用传入 `Some(&mut ground_sessions)`，成功派发置 `rcd_saved` 并打周期日志；`save_human_rcd` on 路径 db=None 分支同样 supersede 同 chr pending 并 end token（不编码/不打日志），已补 2-R11/R14 db=None 红牙。
- 开关：`MIR2_SAVE_PACING=<正整数>`（K=每秒正常派发上限）；未设/空/`0`/非法/解析溢出 ⇒ **off**（未设/空/0 无日志；非法非空打一次 WRN 后 off）。默认 off 逐字节现行行为、T-342 既有 admission `pop_ready` 路径不变。
- 作用范围：仅周期存档（区 0 `drain_periodic_save` + 区 k `zone_save_outbox`）；断线/小退/顶号/kick/关服直通绕过；直接保存 supersede 同 chr pending。
- 队列算法（`mir2-rs/bins/game-svr/src/save_pacing.rs` 纯状态机）：
  - token bucket 用 `u128` 中间量 + carry 余数（任意 u64 K/长时 elapsed 不回绕不 panic）；
  - 64 MiB 字节上限；同 chr pending 按净增量 `pending-old+new` 原位合并并更新 `source/save_time`；
  - 队列满按 FIFO **循环**逐个队头 bypass 直到 `pending+new<=64MiB` 或队列空；仅队列空且单包自身 >64MiB 才直发新项（WRN）；绝不越过旧项；
  - 关服：直通保存先发（supersede pending），剩余 pending 按 FIFO 绕过 token 排空并进入既有有界等待；排空不耗 token。
- 账号级顺序门（`FrontEngine::PendingSaveGate`）：
  - 入队即 `begin_pending_save(account, chr) -> token`；`in_save_rcd_list_for(account, chr)` 命中 `save_list` chr、pending token chr、或 pending token account（同账号全部角色串行）；
  - `drain_read_storage`、`ProcessHumansIsLogined`（`head.account`/`head.chr_name`）、capacity admission `drive_load_admission_with`（`pop_ready_skipping`，busy 原位保留、不改 arrival/give-up、不占槽）全部使用 account-aware 门；
  - token 唯一所有权：合并保留原 token；直接保存覆盖收集旧 token 保留最小 id、其余各 `end_pending_save` 恰一次，直通发送结束再 end 保留 token；`end_pending_save` 幂等；`pacing_pending_tokens_current` 由 begin/end 即时更新 + tick 收尾采样，两阶段均 off 恒 0。
  - 为阶段 4 预留的纯 helper：`reconcile_waiting_merge` / `reconcile_direct_override` / `take_pacing_entry_for_waiting_merge`（阶段 4 合并 `waiting_save` 时复用；本阶段不启用 OrderGate/waiting_save）。
- 失败/断链：派发时 `!is_connected` 跳过并计 `pacing_disconnected_total`/`pacing_send_fail_total`；`db=None` 跳过计 `pacing_discarded_no_db_total`（从 sends/bypass sink 回冲，守恒不双计）；send Err 回滚占位并计 `pacing_send_fail_total`；所有路径均 `end_pending_save(token)`。
- 观测（`telemetry.rs` + `ENTRY_TELEMETRY` 汇总行新增字段）：`pacing_enqueued_total = pacing_new_total + pacing_coalesced_total`；`pacing_new_total = pacing_pending_current + pacing_sends_total + pacing_bypass_sends_total + pacing_superseded_total + pacing_discarded_no_db_total + pacing_deferred_to_waiting_total`；`pacing_send_fail_total <= pacing_sends_total + pacing_bypass_sends_total`；`pacing_pending_tokens_current`；`pacing_dispatch_delay_ms_max` / `pacing_warn_30s_total`（>30s WRN）；`pacing_shutdown_drained_total`。off 不调用同步 ⇒ 新字段恒 0、零开销。
- 静态牙：`match w.req_tx.send(frame)` 仍恰 3 处（`drain_zone_saves_from` 抽取承担区断线/区 k 周期发送，外层 `zone_save_outbox` 字面保留）；`request_sent_counter_sits_in_send_ok_arm`/`write_error_counter_sits_in_write_fail_branch`/`db_write_pending_wiring_sits_on_both_ends` 保持绿。
- 红牙：`save_pacing.rs` 纯状态测试（2-R1/2/3/4/5/11/13/14/15/16/17/18/20/21/22/24/25/27）、`fetch_promotion.rs` `r28_pop_ready_skipping_semantics`、`load.rs` `t344_r7_r26_pending_token_gate_account_and_chr`、`lib.rs` `t344_*` 集成（2-R1/6/7/8/9/10/11/12/13/14/17/18/19/21/22/23/26/28）；2-R12 DealCancelA 早于编码由既有 `periodic_save_cancels_active_deal_before_saving` + on 快照不可变测试共同钉住。
- 未做：阶段 3/4 代码（T-345/T-346）、`fetch_promotion.rs` 既有 `pop_ready` 语义改动、DB/DDL/DML、真机窗口/收益实测。依赖说明：T-342 `feat/openmir2-t342-late-reply`（R9）合并顺序若先于本分支，本分支 3 个发送点需携带 `register_expected`/`unregister_expected`（设计 R7 §5.2）；本分支未改 t342 分支。

## 验收/证据（待回填）

- A/B 执行单草案：`E:/OPC/docs/dbsrv-stage2-ab-run-draft-20261216.md`（r4，sha256 `a0c7ab29246a45501300d872b09c9a2f7486c828ae3cbbf6b28cd501173f9dea`）。
- pin：`E:/UserFleet/dbsrv-ab-pin-20261217b/`（`mir2-server.exe` sha256 `231f45011276d81bf91214a9e3e9ec8b235fe3d285b45251109fb0a3261d104f`，`rev=79888fe86` `dirty=0`；`BUILD-RECEIPT.md` sha256 `23d4430ac96b0a4ba7b55fbd7d67482bdf8957b89610a7016640e2b083b3673b`）。
- DML bench 授权请求：`E:/OPC/docs/dbsrv-stage2-ab-authorization-request-20261217.md` sha256 `6e1931fd43a7303826a2368c41062ee55d4ff63d3016c99350edd8f7c5f42915`（授权请求已呈递；授权/执行状态与 A/B 实测回执待本节回填，以授权记录与实测回执为准）。
- 实现/变异证据目录：`E:/UserFleet/evidence-dbsrv-stage2-20261215/`。
