# 区 k 分派接 `CM_SOFTCLOSE(1009)`——分片玩家/假人小退不再被吞

> **状态**：2026-12-08，分支 `card/zone-cm-softclose`（作者 `openmir2-2e`）。
> **上游**：总监 2026-12-08 收窗裁决第 3 条；窗口证据根
> `E:/UserFleet/evidence-a4-window-20261208/50-crossdeliv/`。
> **本卡范围**：只做「区 k 执行体接 1009」；区 0 路径行为不动，协议形状/配置不动。

## 0. 一句话结论

分片模式（`MIR2_ZONE_SLICING=1`）下，区 k 分派把 `CM_SOFTCLOSE(1009)` 落到尾部
fallthrough `note_zone_cmd_unsupported`（WRN「区 k 命令未接线：ident=1009」）⇒ 分片玩家/假人
小退无效、会话不离开世界。本卡把区 k 执行臂接到**区 0 同一个 handler**
（`handle_soft_close_cmd`，不写第二份）：三标志置位 + `world.soft_close`（oracle `MakeGhost`
的世界侧等价），并把 `CM_SOFTCLOSE` 归入区 k `Local` 分类。新增 3 个单测（行为牙 + 顺序静态牙 +
其它 ident 对照）。

## 1. 事实（R 窗口实测）

- 证据：`50-crossdeliv/10-run/stack2b-logs/game-svr.out.log` 中 8 条
  `[WRN] 区 k 命令未接线：ident=1009（zone_cmd_unsupported=1；④b 余量）`，与客户端 8 次
  `M1SOFTCLOSE sent ident=1009` 一一对应（attempt2）。
- 代码路径（改动前）：`handle_zone_command_on` 的族分支都不匹配 1009 ⇒ 尾部
  `perf_counters::note_zone_cmd_unsupported(cmd.ident)` ⇒ `ZoneCmdOutcome::Unsupported`。
- 影响：① 分片玩家软关无效果（客户端发 1009，服务端不关闭）；② X4 链
  「B softclose→槽关闭→排水丢弃」不可测（本轮 X4 `UNJUDGEABLE`，由 A 停机 tombstone 触发替代）。

## 2. oracle 链

- `src/M2Server/Player/PlayObject.Message.cs:874-884`：`if (!OffLineFlag)` ⇒
  `BoReconnection = true; BoSoftClose = true;`，`wParam == 1` 再置 `BoEmergencyClose = true`。
- 同 tick `RunNotice`（`src/M2Server/Player/PlayObject.cs:1082-1090`）走 `BoSoftClose` 支 ⇒
  `MakeGhost()`（离开世界）；`BoReconnection=true` ⇒ 跳过 `!BoReconnection && BoSoftClose`
  的行会退出提示支。
- 本仓等价物：`world.soft_close`（`stage=Left`、实体保留且 `ghost=true`、`soft_close_count += 1`，
  M-3 口径）；会话真正摘除仍由网关 `Closed` 臂完成（区 0 是 `sim_loop` 的 `Closed` 分支，
  区 k 是 `handle_zone_closed`）。

## 3. 实现（同一 handler，勿写第二份）

| 面 | 区 0 | 区 k（本卡） |
| --- | --- | --- |
| 派发点 | `dispatch_inbound_p0` 的 `CM_SOFTCLOSE` 支 | `handle_zone_command_on` 新增 1009 臂 |
| handler | `handle_soft_close_cmd` | **同一个** `handle_soft_close_cmd` |
| `wParam` | `cmd.series` | `cmd.series`（同源） |
| 会话/世界/存档 | 进程态三表 | 本区 `ground_sessions`/`world`/`saves` |
| 行会句柄 | `Some(GuildDisconnect)` | `None`（取舍见 §6） |
| 分类 | 不走区 k 分类器 | `zone_cmd_class` ⇒ `Local`（软关只写本区状态，零进程态） |

## 4. 测试与红→绿

新增 3 个 `#[test]`（`zone_command_tests`）：

1. `zone_k_cm_softclose_dispatches_and_make_ghost_path_matches_zone0`：
   区 k 派发 1009 ⇒ `Dispatched`；三标志置位（`series==0` 不置 emergency、`series==1` 置）；
   `stage=Left`、`soft_close_count` 1→2、`actor_id` 保留、实体 `ghost=true`；**零出帧**
   （`BoReconnection=true` ⇒ 无 104/SS_208）。
2. `zone_k_cm_softclose_branch_precedes_unsupported_counter`：静态牙——1009 臂必须位于兜底
   `note_zone_cmd_unsupported` 之前（否则 `Dispatched` 与 WRN 并存）。
3. `zone_k_cm_softclose_wiring_leaves_other_idents_unchanged`：分类对照表（§5）+ 无臂 ident
   运行时仍 `Unsupported` 且兜底计数增量 > 0、零帧。

**红→绿**：删区 k 的 1009 臂 ⇒ ① 的 `Dispatched` 与 ② 的「臂缺失」各红一次；恢复后全绿。

## 5. 对照表（其它 ident 行为不变）

| ident | 分类 | 运行时处置 | 改动前后 |
| --- | --- | --- | --- |
| `CM_SOFTCLOSE`(1009) | `Unsupported` → **`Local`** | 兜底丢弃 → `handle_soft_close_cmd` | **本卡唯一变化** |
| `CM_SITDOWN`(3012) | `Local` | 区 k 本地执行 | 不变 |
| `CM_LOGINNOTICEOK`(1018) | `Local` | 写 `client_tick` | 不变 |
| `CM_MERCHANTDLGSELECT`(1011) | `Process` | 回区 0 | 不变 |
| `CM_CLICKNPC`(1010) | `Process` | 回区 0 | 不变 |
| `CM_USERREPAIRITEM` | `Unsupported` | 兜底 + 计数 | 不变 |
| `CM_LEVELRANK` | `Local`（无臂） | 兜底 + 计数 | 不变（既有登记） |

## 6. 已知边界 / 登记

1. **行会句柄 `None`**：区 k 的 `Closed` 臂（`handle_zone_closed`）本身不带行会生命周期
   （区 k 目前不具备组队/交易/入会前置，见该函数文档的「不在本函数」清单）⇒ 1009 在区 k
   不跑 `guild_runtime::on_disconnect`。这是**既有区 k 差异**，不是本卡引入；`BoReconnection=true`
   的「跳过 104/SS_208」语义在区 k 无落点（无帧可发），行为牙按零出帧钉住。
2. `OffLineFlag`（挂机态）未建模 ⇒ 门恒真，与区 0 同口径。
3. **真机复测**：分片窗口 8×1009 复测（X4 链）由总监随下一轮 cross-delivered 窗口排期，
   **不并入本卡关闭条件**（总监卡面原文）。
4. 区 k 的 `world.soft_close` 与区 0 共用同一世界侧实现（`crates/world-bevy`），本卡不新增
   第二套状态机。

## 7. 验证（窗口解除后回填）

```
cd mir2-rs && cargo fmt --all -- --check
cd mir2-rs && cargo clippy --workspace --all-targets -- -D warnings
cd mir2-rs && cargo test --workspace
cd mir2-rs && cargo run -p msgcodegen -- --check
python -I -B tools/hygiene/docs_anchor_gate.py --prose --base <合并目标 ref>
```

- 实跑（2026-12-08，本 worktree `.worktrees/zone-cm-softclose`，私有 `CARGO_TARGET_DIR`；
  证据在 `E:/UserTemp/zone-softclose-gates/`）：
  - `cargo fmt --all -- --check` ⇒ rc=0；
  - `cargo clippy --workspace --all-targets -- -D warnings` ⇒ rc=0；
  - 定向 `cargo test -p game-svr --lib zone_k_cm_softclose` ⇒ 3 passed / 0 failed；
  - `cargo test --workspace --no-fail-fast` ⇒ 166 段，**5341 passed / 0 failed / 376 ignored**；
  - `cargo run -p msgcodegen -- --check` ⇒ rc=0；
  - `docs_anchor_gate --prose --base walgit/master` ⇒ 检查 2 / 悬空 0 / GREEN。
- **首轮红→绿（静态牙自身假红，非产品代码）**：首跑
  `zone_k_cm_softclose_branch_precedes_unsupported_counter` 用 `find` 命中了 `CM_SAY` 支更靠前的
  两处早退计数（`@`/越界「到达即按未接线处置」），`arm < tail` 假红；改 `rfind` 锚**尾部兜底**
  并登记这两个早退点（commit `233e3ec36`）后重跑全套门全绿。
