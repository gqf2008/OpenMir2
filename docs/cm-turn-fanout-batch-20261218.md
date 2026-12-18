# CM_TURN 出站扇出共享/批量 + gate 预丢弃（卡 `openmir2-cm-turn-fanout-batch-20261218`）

- 设计输入：`E:/OPC/docs/tick-p99-entry-burst-design-20261218-r3.md`（sha `ffa049ce…`；方案 A）。
- 基线：master `8a1ab244cb5e2f3a233fcf3462cfe6a9e70af5df`；分支 `card/cm-turn-fanout-batch`。
- 范围：仅 game-svr 产品侧（不改协议/帧数/收件人/顺序/阈值；不改 BotSrv；不改 Q15/遥测 schema）。

## A.1 度量

- `tick_profile::ENV_TURN3010_PROBE`（`MIR2_TURN3010_PROBE=1` 且 `MIR2_TICK_PROFILE=1`）开启 3010
  子探针：`turn3010.move_handler` / `targets_scan` / `fanout` / `encode`；默认关闭（线程局部
  `Option` 判别，关闭态不取时钟/不分配）。窗口 probes 行输出四子项；`Turn3010Scope` RAII 覆盖早退。
- `hostinbound_bench::hostinbound_bench_cm_turn`（ignored，`MIR2_HOSTINBOUND_BENCH=1`）：真实
  `World`/`OnlineRegistry`/`DisplayTable`/`handle_move_cmd`，K=0/100/500/1000；输出每次耗时、
  帧数、分配次数（测试构建 `CountingAlloc` 包装 mimalloc，默认零计数分支）与四子探针分项。
- `REFMSG_CALLS/REFMSG_TARGETS` 既有 perf 计数不变；hostinbound_bench 打印/复算对账。

## A.2 核心

- `SimToGate::SendFrameBatch { frames: Arc<[Vec<u8>]>, targets: Vec<i32> }`：`send_ref_msg_to_targets`
  将 bodies 共享为 `Arc<[Vec<u8>]>`（每广播一次 clone 成 Arc，收件人不再逐帧 clone），按 gate 线
  聚合（`BTreeMap<u8, Vec<i32>>`）为每 gate 一条 batch；targets 升序、每 target 帧序保持 bodies
  顺序；`route_to_gate`（含墓碑跳过/非法线号 WRN）仍按 target 顺序逐一执行。
- gate 侧 `apply_sim_cmd_async` 对 batch 逐 target 逐帧调用与 `SendFrame` 共用的
  `apply_sim_send_frame`（`downlink_slot` → 20B head → 既有 admission/关键性/背压路径），
  每 socket 帧字节/顺序与逐条版本一致。
- gate 预丢弃：`send_gate_msg_admitting_body_at` / `send_noncritical_body_at` 用
  `wire_identity_parts`（不分配 wire，与 `wire_identity` 同口径）先判通道；非关键纯 drop
  分支不物化 wire；仅在需要发送/入队/合并时 `build_sim_wire` 物化完整 wire。`send_noncritical`
  全部条件按原顺序复现：入口 `flush_coalesce` → `pending` 非空 `CriticalPending` drop（coalesce=1
  时物化完整 wire 入槽）→ `send_checked`（`>50ms` 清零继续、否则 `SendChecked` drop + coalesce）→
  oversize（`send_block_count==0 && threshold<=wire_len`）→ `send_direct` + `note_noncritical_sent`；
  关键帧/控制帧/短包走原 `send_gate_msg_admitting_at` + 原 `apply_sim_send_raw`。
- 测试：`a2_golden_body_path_matches_wire_path_across_matrix`（coalesce 0/1 × 状态 × 帧型，新旧路径
  wire 字节/决策/note/state/计数/JSON 逐项相等）；`a2_fanout_batch_matches_legacy_per_gate_and_socket`
  （batch vs direct 每 socket 字节/顺序、隐藏/空/墓碑/多 gate 线/Arc 共享/测试 seam）。

## A.3 固定小修（独立提交）

- `dlgselect_route_for` 调用点仅对 `CM_MERCHANTDLGSELECT` 查 `world.entities.get(recog)`。
- `DisplayTable::set_dir` 原地改 dir；`set_display_dir` 不再 `ActorDisplay::clone`（免 show_name Vec 分配）。
- `world::route_enter` 先判格内是否有 `MapRoute` 再 `collect`。
- `CM_TURN` 成功支 `send_good_tick_entry(gates, entry)` 复用已查在线条目（免再次 find_by_chr）；
  `turn_pair_nameless` 用 `Vec::with_capacity(2)`。

## 离线基准（A.1/A.2，release，本机；仅观测）

命令：`RUSTUP_TOOLCHAIN=1.99.0-x86_64-pc-windows-gnu CARGO_TARGET_DIR=E:/UserTemp/cm-turn-target MIR2_HOSTINBOUND_BENCH=1 cargo test --release -p game-svr --lib -- --ignored --nocapture hostinbound_bench_cm_turn`。

| K | 总 µs/次 | move_handler µs | targets_scan µs | fanout µs | encode µs | 分配/次 |
|---|---|---|---|---|---|---|
| 0 | 1.66 | 0.24 | 1.13 | 0.08 | 0.06 | 13.0 |
| 100 | 9.91 | 0.25 | 6.52 | 2.73 | 0.06 | 35.0 |
| 500 | 45.81 | 0.36 | 28.00 | 13.03 | 0.12 | 45.0 |
| 1000 | 93.29 | 0.74 | 76.34 | 34.16 | 0.19 | 50.1 |

主判 K=500 总 45.81µs/次 ≤200µs/次；K=1000 93.29µs/次 亦 ≤200µs。分配次数随 K 基本持平（批次共享后
不再 2K 次 clone）。子探针与总时差为 handler 其余固定部分。关闭态子探针仅线程局部 `Option` 判别。
