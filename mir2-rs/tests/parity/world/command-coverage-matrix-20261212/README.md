# Command 族逐命令覆盖矩阵（K4-1 离线盘点，2026-12-12）

- 来源卡：`openmir2-world-ecs-p7-command-stage`（K4），W-A UNJUDGEABLE 项 1
  （`docs/window-scenario-gaps-20261208.md:53`：「Command 族逐命令未全量（现只有 `gm_batch`
  一个探针族 + 段序牙）」，处置=【离线-金标】，关联「新卡（Command 逐命令覆盖，待开）」）。
- 本文只做**覆盖矩阵与口径钉正**；不改任何代码/夹具，不代表「已覆盖」（口径：登记 ≠ 覆盖，
  判定证据仍须窗口复采，随 W-A2）。
- 原始命令输出：同目录 `commands.txt`。

## 0. 口径钉正：「20/20 命令」在仓内不存在这一枚举

- P7 卡标题「（20/20 收口）」的 20 = **TickStage 阶段数**，不是命令数：
  `mir2-rs/crates/world-bevy/src/tick.rs:158` `STAGE_ORDER: [TickStage; 20]`；
  `docs/ecs-acceptance-20261114.md:10`「20/20 个 tick 阶段已切成段系统」；
  merge_result `80f97231e`「HeadRunner 16 段 + TailRunner 4 段 = STAGE_ORDER 20 项」。
- 世界命令面 = `Command` 枚举，**10 个变体**（`mir2-rs/crates/world-bevy/src/world.rs:67-130`）：
  Enter / Leave / Walk / Attack / Kill / SpawnMonster / Push / Rush / Butch / ButchEffect。
  P5「九族」= attack/walk/enter/leave/rush/push/spawn/butch_effect/butch
  （`docs/world-ecs-migration-20261113.md:1401`），+ Kill（脚本化击杀）= 10。
- 因此逐命令判据按 **Command 变体 10/10** 计；「20/20 命令」若按字面执行，仓内没有对应清单，
  不应据此记 PASS。
- 另：W-A 窗口给 K4 的 E5 证据是 `gm_batch` 探针（GM 聊天命令 `@时间`/`@拒绝`/`@help`/
  `@LockLogin`，`tools/probe/scenarios/gm_batch.json`）——**不经过世界 `Command` 段**，不能计入
  Command 族覆盖；K4 当时的实测证据实为 E1 段序牙 + E3 world golden。

## 1. 覆盖矩阵（离线侧）

图例：golden = world 双栈 golden 场景（`tests/parity/world/scenarios` + `golden`）；
单测 = `crates/world-bevy/src/world.rs` 内世界级用例；探针 = `tools/probe/scenarios`（真机帧面）。

| # | Command 变体 | golden 场景（kind） | 世界单测锚点（world.rs） | 探针场景 | 判定 |
|---|---|---|---|---|---|
| 1 | Enter | session/combat/combat_exp_hitter_ghost/combat_exp_nofix/spawn_mongen（`enter`） | `enter_leave_stage_access_lands_and_removes_actor`:15705、`session_enter_leave_world`:17818 | 所有探针的进图前置（login_only 等） | ✅ golden |
| 2 | Leave | basic（`leave`）、session（softclose 路径） | `departure_mark_via_command_leave_emits_hide`:18136、`enter_leave_stage_access…`:15705 | softclose_relogin / softclose_save | ✅ golden |
| 3 | Walk | basic(5)/aoi_viewrange12(1)/session(2)/spawn_mongen(1)（`walk`） | `walk_stage_access_blocked_wall_keeps_coords_and_drops_source_cell`:15643、`walk_route_check_triggers_on_current_cell`:20968 | move_walk | ✅ golden |
| 4 | Attack | combat(20)/combat_exp_*(3)/spawn_mongen(13)（`attack`） | attack 族世界用例（`combat*`） | combat_hit（combat_strike 自注 BLOCKED-FIXTURE） | ✅ golden |
| 5 | Kill | session(1)（`kill`） | `pet_kill_awards_exp_to_master`:18322、`map_exp_rate_multiplies_kill_exp`:18361 等 | — | ✅ golden（窄：仅 session 一行） |
| 6 | SpawnMonster | combat(4)/session(1)/spawn_mongen(5)（`spawn`） | `spawn_stage_access_path_matches_facade_path`:15882、`spawn_monster_precomputed_consumes_no_rng`:19348、`budget_monster_drops_matches_spawn_monster_now_drop_budget`:19476 | — | ✅ golden |
| 7 | Push | `push`（push.json；卡 `openmir2-p7-push-butch-golden`） | `push_command_emits_backstep_per_step`:19612、`push_now_final_state_matches_magic_char_pushed`:19653、`rush_push_stage_access_path_matches_facade_path`:15763 | — | ✅ golden（`push` 行按场景含 push 命令开闸；被挡/夹边/`count=0` 三支） |
| 8 | Rush | `rush`（rush.json；B6 K8-③ `f4c64d61a`） | `rush_command_emits_rush_per_step`:19940、`rush_blocked_emits_rushkung_at_front_cell`:19985、`rush_push_stage_access_path…`:15763 | — | ✅ golden（逐格/被挡/对角/边界；`RushKung` 仍由单测覆盖） |
| 9 | Butch | `butch`（butch_effect.json；卡 `openmir2-p7-push-butch-golden`） | `butch_command_emits_event_at_current_cell`:20027、`butch_stage_access_path_matches_facade_path`:16062 | butch_two_draws（CM_BUTCH → 效果体两抽 + RM_BUTCH） | ✅ golden（`butch` 事件行，零抽数） |
| 10 | ButchEffect | `butcheffect`（butch_effect.json；卡 `openmir2-p7-push-butch-golden`） | `butch_effect_*` 10 例（20091–20403，含 `butch_effect_rng_draws_match_oracle_order_and_mods`:20278） | butch_two_draws | ✅ golden（门全过恰 2 抽/门负例零抽/骨架/夹 0 臂） |

汇总：**golden 10/10**（Enter/Leave/Walk/Attack/Kill/SpawnMonster + Push/Rush/Butch/ButchEffect）；
**单测 10/10**；**探针 3/10 直接 + 1 间接**（Walk/Attack/ButchEffect/Butch；Push/Rush 无探针）。
口径：golden 覆盖 = World 层双栈事件/状态对拍；**不等于** p7 的 R 级真机窗口判定
（`SM_BACKSTEP(9)`/`SM_BUTCH(637)`/`SM_SKELETON(33)` 的真机帧面仍随 W-A2 窗口复采）。
`same_cell_push` 的 golden 覆盖 `Command::Push` 与 SimDup 共用的 `char_pushed_core`（逐格推进体，
`world.rs:13839`），但**不覆盖 `Command::Push` 的入队→段处理入口**。

## 2. 缺口与离线补法（工程量）

> **2026-12-13 状态**：§2.1 由 B6 K8-③（rush，`f4c64d61a`）+ 卡 `openmir2-p7-push-butch-golden`
> （push）交付；§2.2 由同一 p7 卡交付（`butch_effect.json` + `butch`/`butcheffect` 命令与
> `butch`/`skeleton`/`animal` 输出行）。下表保留当时的估算原文。

### 2.1 Push / Rush（可离线补双栈 golden，位置面可观测）

`ent` 行即含坐标，Push/Rush 的移动结果**不需要新输出行型**：

- Rust runner（`tests/parity/tests/common/mod.rs:274-278` 附近）：加 `"push"` / `"rush"` kind →
  `world.enqueue(Command::Push{actor_id,dir,count})` / `Command::Rush{actor_id,dir,steps}`
  （`World::enqueue` 是 pub，`world.rs:9518`）。
- C# golden 驱动（`tests/parity/csharp/WorldGolden/Program.cs:253-341`）：
  - `push`：`a.CharPushed((byte)dir, (byte)count)` —— `Stubs.cs:232` 已有逐字拷贝；
  - `rush`：按 oracle `PlayObject.DoMotaebo` 无正前目标支（`src/M2Server/Player/PlayObject.Base.cs:1443-1467`）
    移植 ~30 行到 `ActorStub`（用现成 `Envir.CanWalk(nX,nY,true)` / `MoveToMovingObject`）。
- 新场景 JSON + `dotnet run --project tests/parity/csharp/WorldGolden` 重生成 golden + parity 用例。
- 估计：**~2–3 h**（含 golden 重生成与对拍），须独占一个 dotnet+cargo 构建/运行槽。

### 2.2 Butch / ButchEffect（golden 面要改夹具契约，**建议新卡**）

- 两族的效果面（`body_leathery` / `meat_quality` / `skeleton` + 两抽
  `Random(16)+5`、`Random(201)+100`）在 world golden 输出里**无字段**；要补须在双栈各加一种
  输出行型（可用既有 `extended` 开关门控，不动 7 份既有 golden）。
- C# 驱动还缺 `ClientGetButchItem` + 效果体（`PlayObject.Operate.cs:702-750`）的桩。
- 估计：**0.5–1 人日**（与 INVENTORY K4-1 的估计一致）→ 对应 `docs/window-scenario-gaps-20261208.md:53`
  「新卡（Command 逐命令覆盖，待开）」。

### 2.3 探针侧（窗口）

Push/Rush 的命令级帧面（`SM_BACKSTEP(9)` / `SM_RUSH(8092)` / `SM_RUSHKUNG`）与 Butch 两族的
真机逐条复采属 W-A2 窗口；离线只准备场景，不得据此记覆盖。

## 3. 复采纪律提醒

- 本轮不改卡 status；本矩阵不是覆盖证据，只是「可跑/未跑」清单。
- K4 的窗口复采判据仍以 `docs/window-scenario-gaps-20261208.md:53` 为准
  （14591 已在 master 修复后的干净 E5 + 本矩阵所列 goldens 的窗口复跑）。
