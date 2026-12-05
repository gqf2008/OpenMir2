# openmir2-attack-battle-state

> 状态：**已交件、独立复核通过（2026-12-05，作者 `openmir2-d9`，派工 / 裁定 `opc-fb`；复核 `openmir2-84` 阻塞 0，两条卡面订正见 §1 末条）**。攻击批 B **段 3 + 段 4**：
> 战士攻击技能的**战斗态消费**——烈火剑法（26，`FireHitSkill`）与狂风斩（38，`TwinHitSkill`）的充能态接进
> 世界的伤害结算、消费落回会话、空挥也消费、充能会到期；顺带把动作帧口径按 oracle 求值序钉死（X1）。
> tier = **L**（纯函数 + 世界结算 + 宿主级线缆体断言；本卡不做真机对拍，R 级窗口证据不适用）。
> 上游：`docs/issues/openmir2-attack-yedo-batch-b.md`（段 1 / 段 2 已落，段 3 / 4 由本卡承接）。

## 0. 一句话

master `9e124ad2c` 上，玩家放了烈火 / 狂风斩再砍：**没有伤害加成**（世界只接了模式 3 / 9 两臂，9 臂还拿不到
充能态、公式也错），充能**永不到期**（实体那份投影没人写），没放狂风斩时 `CM_TWINHIT` 却**无条件**发
`SM_TWINHIT`。本卡把这三处对着 oracle 补齐，并把「动作帧恒 `SM_HIT`」这条反直觉口径钉死。

## 1. 裁定记录（总监 `opc-fb`，2026-12-05 16:29；d9 的 H1–H4 核对结论已由总监对码复核）

| 项 | 裁定 | 本卡落点 |
| --- | --- | --- |
| **X1** | 按 oracle 求值序，动作帧口径下 3 / 7 / 9 **恒 `RM_HIT`**。口径收在一处；谁把帧改成「命令时刻的标志」必须有测试红，失败信息指向 `:73` → `:76`；登记一条「复刻的 C# 已知行为」；原版 Delphi 引擎是否如此**未核到**，照实写 | §5.1、§6、§7；白名单 **B-120**（已登记） |
| **H1 半真** | oracle 空支 3 臂的 `nPower += HitPlus; canHit = true` 在空挥路径不可观测；可观测的是清标志 + 刷 tick，本仓空挥没复刻 ⇒ 修（写集扩展 ①，已批准） | §5.4；提交 `43f16c1e5` |
| **H2 真** | fire / twin 四个字段在生产上只有会话副本被写 ⇒ 到期恒不触发、到期也不清会话 ⇒ 修（写集扩展 ②，已批准）：施放臂、消费点各投影一次 + `drain_run_state_expiries` 增 `sessions`；必须有走生产路径的生命周期用例 | §5.5；提交 `16c83c5a5` |
| **H3** | 保持登记，不改帧时序；若接法让它更糟要说明 | §9.5 |
| **H4 真** | 现有 9 臂浮点除法且无 `(ushort)` 截断（150 / HitDouble 8 ⇒ 本仓 270、oracle 230）⇒ 接线时按 oracle 改：整除 + `Round(整数 × HitDouble × 10.0)` + `(ushort)`，复用 `hit_double_power` | §5.2 |
| **顺序** | 核心（H4 + 7 臂 + 接线 + 消费落回 + X1）先做先提交；①、② 随后各自独立提交；② 若要改到期阶段系统本身，停下报总监 | §4（② 没有改到期阶段系统） |
| **两份 `GetAttackPowerHit`**（d9 报，总监裁） | 本卡**不合成**：补生产路径那份（`apply_get_attack_power_hit`），再用全网格交叉用例钉住它与逐行移植那份（`get_attack_power_hit`）逐格相等；合并是重构、会动 `HitModeEffect` / `HitModeResult` 接口 ⇒ 登记为后续项 | §5.2、§9.6 |
| **复核结论 Y1/Y2**（复核 `openmir2-84`，2026-12-05 22:57 交件） | 阻塞 0 / 应改 2 / 建议 8 / 未核 11。两条应改都是卡面订正、**不改 Rust**：**Y1** §6 补「攻杀空挥也消费」这条玩家可见变化，并把「其余 6 条命令线上消息逐字节不变」限定为命令时刻的即时消息（结算后的受击帧探针不覆盖）；**Y2** §9.1「最多晚 200 ms」只在世界钟与墙钟 1:1 时成立（仓内自述实测 0.832×） | 本卡面提交（§6、§9.1）；建议级 J1–J7 见 `E:/OPC/docs/handoffs/attack-battle-state-review-20261205.md` |
| **构建窗口**（当日多次，非技术裁定） | 轻量构建随时可跑、前台；工作区级全量门（`clippy --workspace` / `test --workspace`）先要窗口——变异跑完、跑全量门之前单独申请 | §7.3、§8.4 |

## 2. oracle 锚（冻结面；开工时逐条重读）

| 符号 | 定义 / 读 | 写 / 发 |
| --- | --- | --- |
| `AttackDir` `src/M2Server/Player/PlayObject.Attack.cs:24-78` | `:73` `nPower = GetAttackPowerHit(wHitMode, GetBaseAttackPoewr(), attackTarget, ref canHit)`；`:76` `SendAttackMsg(GetHitMode(wHitMode), Dir, CurrX, CurrY)` | `GetAttackPowerHit` 清标志在 `:73`，`GetHitMode` 读标志在 `:76`——`GetHitMode` 全仓**唯一**调用点（`rg 'GetHitMode\(' src/` = 定义 + `:76`） |
| `GetAttackPowerHit` `src/M2Server/Player/PlayObject.Attack.cs:579-627` | — | 目标非空（`:584-601`）：3 ⇒ `PowerHit=false; nPower += HitPlus; canHit=true`；7 ⇒ `FireHitSkill=false; LatestFireHitTick=now; nPower=(ushort)(nPower+Round(nPower/100*HitDouble*10.0)); canHit=true`；9 同式换 `TwinHitSkill` / `LatestTwinHitTick`。目标为空（`:605-622`）：3 **同样** `nPower += HitPlus; canHit=true`；7 / 9 只清标志 + 刷 tick |
| `GetHitMode` `src/M2Server/Player/PlayObject.Attack.cs:80-138` | 0 / 1 / 2 无条件；3 = `PowerHit` ⇒ `RM_SPELL2`；4 / 5 / 8 = `MagicArr` 三条件；7 = `FireHitSkill` ⇒ `RM_FIREHIT`；9 = `TwinHitSkill` ⇒ `RM_TWINHIT` | 条件不满足保留初值 `RM_HIT` |
| `Round` `src/OpenMir2/HUtil32.cs:137-139` | `Math.Round(r, MidpointRounding.AwayFromZero)` | `nPower / 100` 是 **int 整除**（`nPower` 是 `int`） |
| `AllowFireHitSkill` `src/M2Server/Player/PlayObject.Base.cs:653-664` | `GetTickCount() - LatestFireHitTick > 10 * 1000` | 放行 ⇒ 刷戳 + `FireHitSkill = true` + 绿字；否则红字、`false` |
| `AllowTwinHitSkill` `src/M2Server/Player/PlayObject.Base.cs:666-672` | 恒真 | 刷戳 + `TwinHitSkill = true` + 绿字 |
| `FireHitSkill` `src/M2Server/Player/PlayObject.Message.cs:54-58` | `FireHitSkill && (GetTickCount() - LatestFireHitTick) > 20 * 1000` | 清标志 + 红字 `SpiritsGone` + `SendSocket("+UFIR")`；**不改戳** |
| `TwinHitSkill` `src/M2Server/Player/PlayObject.Message.cs:60-64` | `TwinHitSkill && (GetTickCount() - LatestTwinHitTick) > 60 * 1000` | 清标志 + `SendSocket("+UTWN")`；**没有** SysMsg、不改戳 |
| `ClientHitXY` `src/M2Server/Player/PlayObject.Attack.cs:823` | 「目标格 = 自身格」的空挥支（同方法 `:909-939` 的分派）：逐 `CM_*HIT` 调 `AttackDir(null, 模式, nDir)` | ⇒ 空挥也带着模式进 `:73` 的 `GetAttackPowerHit` |
| `AttackSuccess` `src/M2Server/Player/PlayObject.Attack.cs:215-220` | `targetObject == null` ⇒ 开头 `return` | 空挥支里 `canHit` 没有读者 |
| `_Attack` `src/M2Server/Actor/BaseObject.Attack.cs:30-35` | `targetObject == null` ⇒ `return false` | 空挥支里 `nPower`（加成后的）没有读者 |
| `SendAttackMsg` `src/M2Server/Actor/BaseObject.Attack.cs:173-176` | — | `SendRefMsg` ⇒ 附近观察者（不含自己） |

## 3. 基线事实（master `9e124ad2c`）与 H1–H4 核对

| 项 | master 上的代码事实（符号锚） | 核对结论 |
| --- | --- | --- |
| 帧 | `attackwire::rm_action_ident` 的 case 9 **无条件** `RM_TWINHIT`；`skill_ability::hit_skill_state` 把 `power_hit` / `fire_hit_skill` 写死 `false` | oracle 是 `if (TwinHitSkill)`；两个写死的 `false` 是 IT-17b 当时的批次边界 |
| 接线 | `handle_hit_cmd` 里 `world.set_attack_flags(actor_id, power_hit, /*twin*/ false, ..)`，fire 没有入口；`attack_skill_input` 的 `twin_hit_skill: false` 写死 | 烈火、双刃零加成 |
| 世界 | `combat::apply_get_attack_power_hit` 只有 3 / 9 两臂，`if !has_target { return }`；9 臂 `power += hutil::round(f64::from(power) / 100.0 * .. * 10.0)` | **H4 真**：浮点除法、无截断 |
| 空挥 | `World::attack_swing` 不调 `apply_get_attack_power_hit`；旧注释写「oracle 空支只清标志、不加成」 | **H1 半真**：转述错了（3 臂空支照样加 `HitPlus`、置 `canHit`），但那两个值在空挥路径不可观测；可观测的「清标志」本仓没做 |
| 两份副本 | 会话 `sg.magic.fire_hit_skill` / `twin_hit_skill` / 两个戳由 `warrskill` 施放臂（10 s 门）与——仅测试——直接置位；世界实体 `player_run` 的同名字段**没有任何生产写点**；`drain_run_state_expiries` 不收 `sessions` | **H2 真**：`SimPlayerRunExpiry` 阶段在生产上恒不触发；即使触发也不清会话 |
| 同 tick 双击 | B 卡 D-3 已登记帧面 | **H3**：保持登记，见 §9.5 |

## 4. 写集与提交

分支 `card/attack-battle-state`，基线 master `9e124ad2c`。Rust 写集 6 个文件：`crates/world-bevy/src/{combat,world}.rs`、
`bins/game-svr/src/{lib,attackwire,skill_ability,warrskill}.rs`。

| 提交 | 内容 | 文件 |
| --- | --- | --- |
| `2af3d67a1` fix(world) | `apply_get_attack_power_hit` 补 7 臂、9 臂按 oracle 整除 + 截断（H4）、补目标为空支；`AttackSkillInput` / `HitModeEffect` / `HitModeResult` / `HitModeEvent` 扩 `fire_hit_skill` / `fire_hit_consumed`；`World::set_attack_flags` 增形参；`attack_once_impl` 接线 | `combat.rs`、`world.rs`；`lib.rs`（仅编译适配，两处仍写死 `false`） |
| `c86fa1940` fix(game-svr) | 宿主把烈火 / 狂风斩充能态交给世界；`drain_skill_train_events` 增 `now`，消费落回会话（清标志 + 刷戳） | `lib.rs` |
| `9d460254e` fix(game-svr) | X1 帧口径：`attackwire::action_sm_ident` 收口；case 9 改条件；`hit_skill_state` 取整个会话 `MagicState` | `attackwire.rs`、`skill_ability.rs`、`lib.rs` |
| `cddaeb4c5` test(world) | 模式 9 反向臂补「别的标志顶替」格 + 三模式交叉格（变异 W17 首跑暴露） | `world.rs` |
| `e0ccfdf1c` test(game-svr) | 订正两条消费用例的「红检」说明：可观测的接缝是 `set_attack_flags` 的实参，不是冷启动快照（只动 `///`） | `lib.rs` |
| `43f16c1e5` fix(world,game-svr) | **①** 空挥也消费战斗态：`attack_swing_with_mode` + `swing_consume_battle_state`；宿主空挥支共用 `sync_attack_battle_state` | `world.rs`、`lib.rs` |
| `16c83c5a5` fix(world,game-svr) | **②** 充能态投影到实体（`project_fire_hit` / `project_twin_hit`、两个消费点）+ 到期回清会话（`drain_run_state_expiries` 增 `sessions`） | `world.rs`、`warrskill.rs`、`lib.rs` |
| `4daa72749` docs(world) | 订正 `project_fire_hit` 的文档注释（只动两行 `///`；见 §5.5） | `world.rs` |
| `e4d8852da` docs(issues) | 卡面 + 白名单 B-120 + B 卡末尾指针 | `docs/issues/*`、`whitelist.md` |
| （本提交）docs(issues) | 回填 §8.4 的门禁结果与已知抖动项（只动本文件） | 本文件 |

**「提交的树 = 已测的树」**（sha256 对照，均在证据目录 `snap/` 下）：

- 核心提交 `9d460254e` 的 5 个文件与当时的已测终态逐文件 EQ（`snap/c3-tree-vs-final.txt`）；`c86fa1940` 按提交内容复跑
  2680 / 0 / 250（`c2r-gamesvr-lib-run.txt`）。
- ① `43f16c1e5`：`snap/s1/sha256.txt`；② `16c83c5a5`：`snap/s2/sha256.txt`（提交后 `git show HEAD:<path>` 的 sha256 与快照 EQ）。
- 最终 Rust 树：`snap/final/sha256.txt`。`16c83c5a5..4daa72749` 的 Rust 差异**只有 2 行 `///` 注释**
  （非注释行 diff = 0）⇒ §7.3 的变异证据（跑在 `16c83c5a5`）与最终树同代码。

写集边界：只动了上面点到的文件与函数 + 获批的 `warrskill::run` 两个施放臂（各加一行投影调用）。
**没有动**：`readbook.rs` 的 `MagicState` 字段、世界的到期阶段系统 `expire_player_run_state_stage_system`、
`RunStateExpiry` 枚举、`combat::get_attack_power_hit`（逐行移植那份）、`aoi.rs`（见 §9.8）。

## 5. 设计

### 5.1 动作帧口径（X1）

oracle `AttackDir` 的语句序：`:73` 的 `GetAttackPowerHit` 在模式 3 / 7 / 9 且对应标志为真时**先清标志**，
`:76` 的 `GetHitMode`（全仓唯一调用点）读到的是清**之后**的值 ⇒ 该调用点 3 / 7 / 9 恒 `RM_HIT`，
`RM_SPELL2` / `RM_FIREHIT` / `RM_TWINHIT` 在 oracle 里**不可达**。`GetHitMode` 的孤立语义（喂什么状态就按什么
状态判）保留在 `attackwire::rm_action_ident`（case 9 改成 `if (TwinHitSkill)`）。

本仓的动作帧在命令时刻发、消费在世界下一 tick ⇒ 不能等消费后再发帧，只能**就地推**「`GetAttackPowerHit`
之后」的三个战斗态。口径收在一处 `attackwire::action_sm_ident`：
先 `hit_skill_state_after_get_attack_power_hit`（只清本模式自己的那个标志；`MagicArr` 三条件不是战斗态、不动），
再 `rm_action_ident`，再过观察者的 `RM_* → SM_*` 表。只推不改：入参、会话、世界副本都不动。
空挥支的排水在发帧**之前**（消费同步完成）⇒ 那里读到的会话已经是消费后的值，与推演结果一致。

推论：过了 `hit_skill_state_after_get_attack_power_hit` 之后，`hit_skill_state` 的三个战斗态字段对动作帧**不可观测**
（3 / 7 / 9 各自那个标志恒被清、别的模式不读它们）⇒ 这三个字段只有单元用例钉（§7.1）。

**别「修」**：把帧改回直接用命令时刻的标志（「充能了就该发烈火帧」）是相对 oracle 的帧面偏离——
`host_action_frame_follows_oracle_statement_order` 与 `lib.rs` 的 `abs_hit_frame_*` 会红，
失败信息指回 `:73` → `:76`。

### 5.2 伤害（H4）

`combat::apply_get_attack_power_hit`（生产路径 `attack_with_grouped_mode` 用）逐行照 oracle 的两支：

- 目标非空：3 ⇒ `+= HitPlus` + 消费 + `canHit`；**7（新）** ⇒ 消费 + `hit_double_power` + `canHit`；9 同式；
- 目标为空（新）：3 臂同文本；7 / 9 只记消费。

`nPower / 100` 是整除、外层 `(ushort)` 截断，一律走 `hit_double_power`：150 / HitDouble 8 ⇒ **230**
（旧写法 270）；加成为 0（power < 100 或 `HitDouble == 0`）仍消费、仍置 `canHit`；和 ≥ 65536 取低 16 位。

同一个 oracle 函数在本仓有两份实现：`combat::get_attack_power_hit`（逐行移植、原地改 `AttackHitState`，
只有向量化测试 `tests/attack_skill_vectors.rs` 用它对 oracle 探针的 `aph` 行）与 `apply_get_attack_power_hit`
（生产）。本卡按裁定补后者，并加 `apply_get_attack_power_hit_agrees_with_line_by_line_port`：模式 × 三标志 ×
有无目标 × 攻击力 × `HitPlus` / `HitDouble` 全网格（12 × 8 × 2 × 10 × 4 = 7680 格）逐格相等——两份不许分叉。
`Latest*Tick` 不在纯函数里写（它没有时钟）：宿主排水时刷会话戳，世界结算点刷实体投影的戳。

### 5.3 消费落回会话

`handle_hit_cmd`（有目标支）→ `sync_attack_battle_state`：冷启动注入 + `World::set_attack_flags`（三个标志 +
两个被动，取**命令时刻**会话里的值）→ 世界下一 tick `attack_once_impl` 结算：加成、清世界副本、推
`HitModeEvent{can_hit, power_hit_consumed, fire_hit_consumed, twin_hit_consumed}` → 宿主
`drain_skill_train_events(world, online, sessions, now)`：没消费的事件先 `continue`；3 ⇒ `power_hit = false`；
7 ⇒ `fire_hit_skill = false` + `latest_fire_hit_tick = now`；9 ⇒ `twin_hit_skill = false` + `latest_twin_hit_tick = now`。

`now` 必须是**宿主时钟**（两处调用点都传 `now_ms()`）：会话戳的唯一读者是 `AllowFireHitSkill` 的 10 s 门
（同一宿主时钟）⇒「砍出一刀烈火后 10 s 内放不出第二刀」。它不是世界时钟 `clock_ms`（起点不同）。

### 5.4 空挥消费（写集扩展 ①）

`World::attack_swing(actor_id)` = `attack_swing_with_mode(actor_id, 0)`（模式 0 不吃任何战斗态 ⇒ 没有 armed
标志时逐字节不变，既有调用方与向量化用例不动）；`attack_swing_with_mode(actor_id, hit_mode)` 抽完攻击力后走
`apply_get_attack_power_hit(effect, 0, false)` 的目标为空支：有消费 ⇒ 清世界副本 + 推一条 `can_hit = false`
的 `HitModeEvent`；**没消费 ⇒ 不动任何状态、不产事件、不抽 RNG**。空支的 `nPower += HitPlus` / `canHit = true`
**不接**（H1 裁定：不可观测）。
宿主空挥支与有目标支走**同一个** `sync_attack_battle_state`，再调 `attack_swing_with_mode(actor_id, mode)`，
下方既有的排水把消费落到会话（清标志 + 刷 7 / 9 的戳，戳 = 调用点的 `now_ms()`）。

### 5.5 两份副本的权威与投影（写集扩展 ②）

| 副本 | 权威 | 谁读 | 时钟 |
| --- | --- | --- | --- |
| 会话 `sg.magic.fire_hit_skill` / `twin_hit_skill` / `latest_fire_hit_tick` / `latest_twin_hit_tick` | **宿主侧权威**：施放门、消费、发帧都读它 | `warrskill::run` 的 10 s 门；`handle_hit_cmd` 同步给世界 | 宿主时钟 `now_ms()` |
| 世界实体 `player_run.fire_hit_skill` / `twin_hit_skill` / `latest_fire_hit_tick` / `latest_twin_hit_tick` | **给世界的投影**，只为到期阶段存在 | `expire_player_run_state_stage_system`（`PlayObject.Run` 的 20 s / 60 s） | 世界时钟 `clock_ms`（阶段拿 `SimState.clock_ms` 比） |

oracle 两处是同一个 `GetTickCount()`；本仓是两个钟（起点不同）⇒ 投影时各写各的钟，不能把会话戳抄给实体。

**投影点全表**

| # | 时机 | 代码 | 写什么 |
| --- | --- | --- | --- |
| 1 | 施放（26 的 10 s 门放行后 / 38 无条件） | `warrskill::run` 的烈火 / 双刃臂 ⇒ `World::project_fire_hit` / `World::project_twin_hit(actor_id, true)` | 标志 = true，戳 = 此刻世界时钟 |
| 2 | 有目标支消费 | `attack_once_impl` 的「② 实体投影」块 | 标志 = false，戳 = 结算 tick 的世界时钟 |
| 3 | 空挥支消费 | `swing_consume_battle_state` ⇒ `project_*_hit(actor_id, false)` | 同上 |
| 4 | 到期回清 | `expire_player_run_state_stage_system` 清实体（既有）+ 宿主 `drain_run_state_expiries(.., sessions)` 清会话 | 两边标志 = false；**戳都不动**（oracle 到期不改戳） |

② 没有改到期阶段系统本身（`expire_player_run_state_stage_system` / `RunStateExpiry` 原样）。

**两份副本不会失配的路径核对**（开工时担心过「会话保留、实体被重置」，已核对不成立，提交 `4daa72749`）：

- 登录 / 重登（含 limbo 会话重建）：`session_ground_from_login` + `new_player_entity`（全仓唯一的生产玩家实体
  构造点）⇒ 会话与实体都从记录重建，两份都是 false，与 oracle「新 PlayObject」同形；
- 世界内换图挪同一个实体；跨区迁移走实体快照，`player_run` 的四个字段在编解码两侧都带（`Entity::from_components`
  与组件读取口）；
- 「actor 不在世界」到不了：`handle_spell_cmd_with_magic` 在调施放臂之前已确认实体在场。

## 6. 合并前后线缆上的变化

**探针实测**（证据 `probe/`：同一段不入库的探针测试 `probe_abs_wire_dump` 分别跑在 master `9e124ad2c` 的 6 个
Rust 文件与改后树上；每个 CASE 一个干净夹具，经 `handle_hit_cmd` 走生产路径，打网关通道上的全部消息；
有无目标 × 7 条攻击命令 × 是否充能 = 28 个 CASE；`+GD/..` 带墙钟、两边都掩码成 `+GD/#`）：

- 28 个 CASE 里 22 个逐行相同。**线上消息（帧 / 短包）有差异的 CASE 恰 4 个，全是 `CM_TWINHIT`**
  （有无目标 × 是否充能）：master 发 `SM_TWINHIT`（帧体 ident `0x001a`），改后发 `SM_HIT`（`0x000e`）——
  master 的 case 9 无条件，与 oracle 相反；充能的那一击按语句序也是 `SM_HIT`（X1）。
- 其余 6 条命令（`CM_HIT` / `CM_POWERHIT` / `CM_FIREHIT` / `CM_LONGHIT` / `CM_WIDEHIT` / `CM_CRSHIT`）在充能与未充能
  下**命令处理时当场发的**线上消息逐字节不变（`CM_LONGHIT` / `CM_WIDEHIT` / `CM_CRSHIT` 充能时的技能帧照旧）。
  这是命令时刻的即时消息：**有目标的充能击（烈火 / 双刃）在下一 tick 结算后的受击帧里伤害不同**（攻杀有目标支的
  加成 master 上本来就在，这一层相同）；探针不调宿主排水，不覆盖结算后的伤害帧，由 §7.1 的世界结算与宿主消费用例钉。
- 另有 3 个 CASE 的**会话末态**不同：空挥充能的 `CM_POWERHIT` / `CM_FIREHIT` / `CM_TWINHIT` 之后标志被消费（= ①），
  不是线上消息。**攻杀这一条是玩家可见的变化**：master 空挥不消费，空挥后紧接着的有目标一击仍带 `+HitPlus`；本卡之后不再带。
- 探针不调宿主排水 ⇒ 不覆盖结算后的伤害帧；「充能后一击有 `Round(nPower/100*HitDouble*10)` 加成」由世界结算
  用例与宿主消费用例钉（§7.1）。空挥侧另有同种子全状态等式
  `unarmed_swing_with_mode_is_identical_to_plain_swing`。

充能后**新增**的是补上的缺口，不是帧面偏离：**攻杀（`CM_POWERHIT`）有目标击的 `+HitPlus` 加成 master 上本来就在**，
本卡对攻杀只改了「空挥也消费」（见上条）；烈火 26 / 双刃 38 的充能消费与伤害 `Round(nPower/100*HitDouble*10)` 是本卡新接的。
充能 20 s / 60 s 没砍出去 ⇒ 红字「召唤烈火结束!!!」+ `+UFIR` / `+UTWN`；砍出去后 10 s 内再放 26 ⇒ 红字拒绝。

**旁观者看不到攻杀 / 烈火 / 双刃消费击的特技帧**——oracle 的语句序所致，白名单 B-120 登记
（原版 Delphi 引擎 `ObjBase.pas` 没有这两个同名函数，是否原版行为**未核到**）。

## 7. 用例与牙

### 7.1 用例清单（新增 37 条：game-svr 22、world-bevy 15；按条件正反）

**X1 帧口径**

| 条件 | 用例 |
| --- | --- |
| 语句序函数只清本模式那个标志 | `attackwire::tests::statement_order_clears_only_the_own_flag_of_the_mode` |
| 充能的 3 / 7 / 9 ⇒ `SM_HIT`（单元） | `attackwire::tests::host_action_frame_follows_oracle_statement_order` |
| `GetHitMode` 六个条件各自独立、不满足回落 `RM_HIT` | `attackwire::tests::hit_mode_six_conditions_are_independent`（既有 `hit_mode_conditions_fall_back_to_rm_hit`、`action_sm_ident_matches_observer_table` 继续守） |
| 线缆：充能的 3 / 7 / 9 帧体 = `SM_HIT` 逐字节 | `tests::abs_hit_frame_charged_hit_follows_oracle_statement_order` |
| 线缆：没放狂风斩的 `CM_TWINHIT` = `SM_HIT`（master 上红） | `tests::abs_hit_frame_twin_hit_unarmed_sends_plain_hit` |
| 线缆：放了狂风斩的那一击消费、仍是 `SM_HIT` | `tests::abs_hit_frame_twin_hit_charged_consumes_but_still_sends_plain_hit` |
| 反向：`MagicArr` 三条件（12 / 25 / 34）不受语句序影响 | `tests::abs_hit_frame_magic_arr_conditions_unaffected_by_statement_order` |
| `hit_skill_state` 逐字段读会话（改名，旧名 `hit_skill_state_reads_magic_arr_only`） | `skill_ability::tests::hit_skill_state_reads_magic_arr_and_battle_state` |

**H4 伤害（世界结算，`world::weapon_durability_tests`）**

| 条件 | 用例 |
| --- | --- |
| 7 / 9 充能 ⇒ 加 `hit_double_power`、消费、置 `canHit` | `get_attack_power_hit_mode7_fire_adds_hit_double_and_consumes`、`get_attack_power_hit_mode9_twin_adds_hit_double_and_consumes` |
| 7 / 9 反向：没充能 / 别的标志顶替 ⇒ 不加成、不消费、不置 `canHit` | `get_attack_power_hit_mode7_unarmed_or_misplaced_consumes_nothing`、`get_attack_power_hit_mode9_unarmed_or_misplaced_consumes_nothing` |
| 整除 + `(ushort)`：150 / 8 ⇒ 230、加成为 0 仍消费、≥ 65536 取低 16 位 | `hit_double_bonus_follows_oracle_integer_division_and_ushort_cast` |
| 两份实现 7680 格逐格相等 | `apply_get_attack_power_hit_agrees_with_line_by_line_port` |
| 一次充能只加成一击；没充能的一击不加成 | `fire_hit_boosts_damage_once_across_two_attacks` / `unarmed_fire_hit_deals_plain_damage_and_consumes_nothing`、`twin_hit_boosts_damage_once_across_two_attacks` / `unarmed_twin_hit_deals_plain_damage_and_consumes_nothing` |
| 交叉：各标志只被自己的模式消费；三模式互不顶替 | `battle_flags_are_consumed_only_by_their_own_mode`、`battle_flags_do_not_substitute_across_modes` |

**消费落回会话（宿主，`handle_hit_cmd` 有目标支）**

| 条件 | 用例 |
| --- | --- |
| 7 / 9 消费 ⇒ 清会话标志 + 刷戳 | `tests::abs_fire_hit_consumption_clears_session_flag_and_refreshes_tick`、`tests::abs_twin_hit_consumption_clears_session_flag_and_refreshes_tick` |
| 反向：没充能的一击不动会话 | `tests::abs_unarmed_hit_consumes_nothing_and_leaves_ticks_alone` |
| 交叉：模式 0 不吃；3 只吃攻杀不刷戳；7 / 9 各刷各的戳 | `tests::abs_flags_are_consumed_only_by_their_own_mode` |

**① 空挥消费**

| 条件 | 用例 |
| --- | --- |
| 世界：三标志都充能时按模式各吃各的，事件 `can_hit = false` | `swing_consumes_each_armed_flag_by_its_own_mode` |
| 世界反向：没充能时带模式版 ≡ master 的 `attack_swing`——同种子两世界挥出的攻击力、其后取数账本、`HitModeEvent`、攻杀事件、实体、战斗态副本、下一 tick 处理记录逐值相等 | `unarmed_swing_with_mode_is_identical_to_plain_swing` |
| 宿主：`CM_FIREHIT` / `CM_TWINHIT` 空挥 ⇒ 清标志 + 戳取调用点宿主时钟，帧仍是 `SM_HIT` | `tests::abs_swing_fire_hit_charged_is_consumed_and_refreshes_gate_tick`、`tests::abs_swing_twin_hit_charged_is_consumed_and_refreshes_tick` |
| 宿主：`CM_POWERHIT` 空挥 ⇒ 清攻杀，两个戳不动 | `tests::abs_swing_power_hit_charged_is_consumed_without_touching_ticks` |
| 宿主反向：四条命令没充能时空挥不动会话 | `tests::abs_swing_unarmed_consumes_nothing_and_leaves_ticks_alone` |
| 宿主交叉 | `tests::abs_swing_flags_are_consumed_only_by_their_own_mode` |

**② 投影 + 到期（全部走生产路径：`handle_spell_cmd` / `warrskill::run` 施放、`handle_hit_cmd` 消费、
`World::tick` 的到期阶段 + `drain_run_state_expiries`；用例不直接写实体）**

| 条件 | 用例 |
| --- | --- |
| 世界：有目标支消费点清实体投影、刷世界时钟戳、别的那个不动 | `settled_hit_projects_consumption_to_entity_player_run` |
| 烈火：施放 ⇒ 会话与实体同时充能 ⇒ 100 tick（恰 20 s）不到期 ⇒ 第 101 tick `(SpiritsGone, FireHitSocket)` + 红字 + `+UFIR` + 会话清零 + 不改戳 ⇒ 不重复 | `tests::abs_fire_hit_cast_projects_to_entity_and_expires_after_20s` |
| 双刃：300 tick 不到期、第 301 tick 只有 `+UTWN`（oracle 无 SysMsg） | `tests::abs_twin_hit_cast_projects_to_entity_and_expires_after_60s` |
| 消费后不再到期：有目标支 / 空挥支 | `tests::abs_fire_hit_settled_hit_clears_entity_projection_so_no_expiry`、`tests::abs_twin_hit_swing_clears_entity_projection_so_no_expiry` |
| 消费后 10 s 再放门：+5 s 拒、恰 10 s 拒、10 s + 1 ms 放行（不扣 MP / 扣 MP、实体重新充能） | `tests::abs_fire_hit_recast_is_refused_for_10s_after_consumption` |

**先红后绿**：核心的帧用例在 master 上实跑为红（`red-master-abs-hit-frame.txt`：rc=101，1 passed 3 failed）；
①② 的用例用了新 API（`attack_swing_with_mode` / `project_*_hit`），在 master 上编不过，其「等价于 master 行为」的
红由变异承担：伤害核心 W02（删 7 臂）/ W07（9 臂改回浮点除法）/ W10 / W14（接线处充能态写死 `false`）；①② 的
S01 / S05（空挥不消费）、P01 / P02（施放不投影）、P08 / P09（到期不清会话）——全部 KILLED。

### 7.2 变异表（63 个，**全部 KILLED、还原后 sha256 相等**）

跑法：逐个把源文件换成变异体 → 前台 `cargo test -p <包> --lib -j 4` → 还原 → 比对 sha256。判定 KILLED = 测试 rc≠0
且**期望红名单里的用例全部变红**（期望单里多出的红另记 EXTRA，不是判定条件）。
逐个的期望单、变红清单、还原比对在 `logs/mutations.txt`（原始流水）与 `mut-summary.txt`（汇总）；
载荷 `mut-payload/`、期望单 `mut-expect/`。**跑在最终 Rust 树 `16c83c5a5` 上**（W 系列首跑在 `9d460254e` /
`cddaeb4c5`，交付前整套重放）。

| 系列 | 覆盖面 | 个数 | 代表 |
| --- | --- | --- | --- |
| W（世界核心，`combat.rs` / `world.rs`） | 7 / 9 臂的有目标支与目标为空支：删臂、只消费不加成、不置 `canHit`、空支也加成 / 也置 `canHit`、守卫读错标志、消费标志写错、改回浮点除法、去掉 `(ushort)`、删 3 臂空支；接线处充能态写死 `false`、不回写世界副本、事件不回传 `fire_hit_consumed`、两字段接反 | 19 | W07（改回浮点除法）、W10 / W14（= master）、W17（9 臂守卫读成 `FireHitSkill`） |
| G（帧口径 + 接线 + 消费落回，宿主） | case 9 改回无条件、不推语句序、语句序函数清错 / 全清 / 连 `MagicArr` 也清、守卫读错标志、`hit_skill_state` 回写死 `false` / 接错字段、`set_attack_flags` 实参写死 `false`（= master）、排水不刷戳 / 不清标志 / 臂写错 / 三臂无条件、守卫去掉 | 22 | G01（= master）、G02、G12 / G13（= master）、G20（反向牙） |
| S（① 空挥消费） | 世界：不调消费（= master）、事件 `can_hit` 写 true、不回写副本、入口多抽 RNG、带模式版多抽 RNG；宿主：仍调不带模式的 `attack_swing`、排水传 0、不同步战斗态、不排水 | 9 | S01（= master）、S04b（A/B 反向等式） |
| P（② 投影 + 到期清会话） | 施放臂不投影（= master）、投影不写标志 / 不刷戳、两个消费点不写投影、消费点多清一个标志、到期不清会话、到期顺手改戳 | 13 | P01 / P02（= master）、P08 / P09（= master 的到期不清会话） |

**首跑记过 SURVIVED 的 7 个**（原记录保留在流水里，逐条有订正说明；没有为了变绿改过任何断言或期望单以外的东西）：

- `W17` 是**真缺口**：模式 9 的反向用例缺「别的标志顶替」格 ⇒ 补格 + 新增
  `battle_flags_do_not_substitute_across_modes`（提交 `cddaeb4c5`）后 KILLED。
- `W06`、`G19`、`G20`、`S04`、`P05`、`P05b` 是**我的期望单 / 载荷描述写错**，牙本身咬住了：
  - G19（三臂无条件）前面有「没消费就 continue」的守卫 ⇒ 没消费的事件到不了三条臂，两条 unarmed 用例对它
    不可观测；「没消费的一击不许动会话」改由 G20（守卫去掉 + 三臂无条件）承担，KILLED。
  - G20 在空挥支不可观测：空挥没消费时世界**不产事件**，「空挥没充能 ⇒ 无事件」由世界侧反向等式钉。
  - S04 把多抽放在共享段入口，`attack_swing` 也走同一段 ⇒ A/B 两臂同代码；它被整数账本用例
    `yedo_redraw_consumes_exactly_one_draw_at_the_attack_position` 咬住；A/B 反向等式改由 S04b（带模式版才抽）承担。
  - P04 / P04b 与 P05 / P05b 的载荷与描述写反了（前者删的是「写标志」、后者删的是「刷戳」），按载荷真实语义
    订正期望单后 KILLED。

### 7.3 变异证据与窗口

变异全程前台跑、`-p` 定向、`-j 4`，每次起编译前核空内存 ≥ 5G（`logs/meta.txt` 的 `[fg]` 行）。
世界侧一个 ≈ 30 s、宿主侧 `lib.rs` 以外的文件 ≈ 22 s、`lib.rs` ≈ 60 s。

## 8. 证据

证据目录：`E:/UserTemp/attack-battle-state-evidence/`（`*.txt` = 各门 / 各次测试的 stdout；`logs/*.err` = stderr；
`logs/meta.txt` = 每条命令的起止时间、head、rc、起编译前空内存；`logs/mutations.txt` = 变异流水）。

### 8.1 基线三元组（master `9e124ad2c` 干净树，16:42–16:46，冷编译 1 m 57 s）

game-svr `--lib` **2676 / 0 / 250**（`baseline-gamesvr-lib-list.txt`、`baseline-gamesvr-lib-run.txt`）；
world-bevy 包整包 rc=0、**1163 / 0 / 0**（其中 lib 955；`baseline-worldbevy-list.txt`、`baseline-worldbevy-run.txt`）。
逐名 diff 脚本 `scripts/pername_diff.py`（多重集口径：green→red / new / missing）。

### 8.2 改后树三元组（最终 Rust 树）

| 包 / 目标 | 三元组 | 证据 |
| --- | --- | --- |
| game-svr `--lib` | **2697 / 0 / 250**（2676 + 22 新，1 条改名） | `s2d-gamesvr-lib.txt`（head `16c83c5a5`，0 warning） |
| world-bevy 包整包 | **1178 / 0 / 0**（1163 + 15 新；其中 lib 970 / 0 / 0） | `s3-worldbevy-pkg.txt`（head `4daa72749`，0 warning） |

逐名 diff：`final-gamesvr-lib-pername.txt`（green→red 0、new 22、missing 1 =
`skill_ability::tests::hit_skill_state_reads_magic_arr_only` → 改名 `…_and_battle_state`）；
`final-worldbevy-pkg-pername.txt`（green→red 0、new 15、missing 0）。

分提交：`c2r-*`（`c86fa1940`：2680 / 0 / 250）、`c3-*`（`9d460254e`：2687 / 0 / 250 与 966 / 0 / 0）、`t1-*`
（`cddaeb4c5`：967 / 0 / 0）、`s1b-gamesvr-lib.txt`（① `43f16c1e5`：2692 / 0 / 250）与 `s1-worldbevy-lib-rerun3.txt`
（969 / 0 / 0）、`s2c-*`（② `16c83c5a5`：970 / 0 / 0 与 2697 / 0 / 250）。

### 8.3 红过留痕

- `s1-worldbevy-lib.txt`（① 树首跑）：967 passed / **2 failed**——`aoi::tests::insert_does_not_silently_drop_cap_exceeded_marks`
  与 `aoi::tests::departure_mark_hard_cap_drops_and_counts`，都是 `left: 2, right: 1`。同一份源码重跑 3 次
  （`s1-worldbevy-lib-rerun1..3.txt`）969 / 0 / 0，`aoi::tests` 串行（`s1-worldbevy-aoi-serial.txt`）53 / 0 / 0。
  定性：这两条既有用例共用进程级计数器 `DEPARTURE_MARK_HELD_PAST_CAP`（`aoi.rs` 的 static），libtest 并行下互相串；
  `aoi.rs` 不在本卡写集、本卡一行没动（见 §9.8）。
- `s2-worldbevy-lib.txt`（② 首编）：新用例里把 `EntityRef` 的 `player_run` 当字段读（实为方法）⇒ 4 个 E0615；
  `s2b-*`：实体戳夹具写成 1 / 2（太旧），到期阶段在同一 tick 把双刃当场清掉 ⇒「双刃投影不动」红——是用例夹具错，
  改成施放时刻的世界时钟后 `s2c-*` 全绿。
- `s2-clippy-2pkgs`：`unnecessary_lazy_evaluations` 1 处（`.then(|| ..)` → `.then_some(..)`），改后 `s2b-clippy-2pkgs` rc=0。
- `s1-gamesvr-lib`：`unused_mut` 1 条警告（`let mut fire_tick`），改后 `s1b-*` 0 warning。
- 核心阶段：clippy `doc_lazy_continuation` 1 处（改措辞）；中间树 C2 的 rustfmt / dead_code（`c2-*`）；变异 W06 / W17 首跑
  SURVIVED（§7.2）。

### 8.4 门禁（最终 head；每门单独跑、判 rc、不接管道）

工作区级两项跑在 `e4d8852da`（回填本节的提交只动本卡文件：其后的 head 与 `e4d8852da` 的 Rust 与白名单文件逐字节相同）。

| 门 | rc | 计数 | 证据 |
| --- | --- | --- | --- |
| `cargo fmt --all -- --check`（在 `mir2-rs/` 下） | 0 | 无输出 | `g4-fmt-check.txt` |
| `cargo clippy --workspace --all-targets -j 4 -- -D warnings` | 0 | 0 warning / 0 error（51 s） | `g7-clippy-workspace.txt`、`logs/g7-clippy-workspace.err` |
| `cargo test --workspace -j 4` | 0 | **5060 / 0 / 376**（165 段，非 ok 段 0；其中 game-svr `--lib` 2697 / 0 / 250、world-bevy `--lib` 970 / 0 / 0；编译 2 m 44 s，全程 5 m 28 s） | `g8-test-workspace.txt`、`logs/g8-test-workspace.err`、`g8-test-workspace-sections.txt` |
| `cargo run -p msgcodegen -- --check` | 0 | 604 条常量（Messages.cs 594 + Grobal2 白名单 10）与 C# 源一致 | `g5-msgcodegen.txt` |
| `tools/hygiene/docs_anchor_gate.py --prose --base walgit/master` | 0 | 检查 12 / 悬空 0 / 越界 0 / 符号缺失 0 / 高 churn 0 | `g1-docs-anchor.txt` |
| `tools/whitelist/t_reservation_gate.py check` | 0 | 预约表 299 行 / whitelist 299 号（①–⑤ 与 ⓪ 全过） | `g2-t-reservation.txt` |
| `mir2-rs/tests/parity/m3/whitelist_anchor_gate.py check` | 0 | 672 条锚 ALL PASS（B-120 的两个锚按冻结面只核文件 + 行号） | `g3-whitelist-anchor.txt` |
| `tools/hygiene/tool_selftest_gate.py`（全量，无 `--only`） | 0 | 82 项：绿 82 / 红 0 / 需人工 0 / 跳过 0 | `g6-tool-selftest.txt` |

`walgit/master` 仍是 `9e124ad2c`（= 本卡基线，`merge-base` 相同）⇒ 上面两张「在合并目标 ref 上」的门（docs 锚门、t_reservation）
等价于在合并结果树上跑。

**已知抖动项**（合并时按已知抖动处理，不当新红——总监 2026-12-05 19:45 同意）：world-bevy `--lib` 的两条既有用例
`aoi::tests::insert_does_not_silently_drop_cap_exceeded_marks` 与 `aoi::tests::departure_mark_hard_cap_drops_and_counts`
共用进程级计数器 `DEPARTURE_MARK_HELD_PAST_CAP`（`aoi.rs` 的 static），libtest 并行下偶发互相串。失败原文：

```text
assertion `left == right` failed: 超上限被强制丢弃必须计数到 1
  left: 2
 right: 1
assertion `left == right` failed: 超硬上限被强制丢弃必须计数
  left: 2
 right: 1
```

① 树上连跑 4 次遇到 1 次（`s1-worldbevy-lib.txt`），同一份源码重跑 3 次（`s1-worldbevy-lib-rerun1..3.txt`，969 / 0 / 0）与
`aoi::tests` 串行（`s1-worldbevy-aoi-serial.txt`，53 / 0 / 0）均绿；此后非变异的整包 / 全量跑（`s2c-*`、`s3-worldbevy-pkg`、
这次全量门）与最终树上的变异重放（`logs/mutations.txt` 的变红清单里没有 `aoi::tests` 的用例）都没再出现。`aoi.rs` 本卡一行没动；
处置口径 = 原样上报失败输出 + 同一份源码重跑定性 + `--lib` 单独跑的计数，不改用例。

**白名单号**：B 号没有预约工具；B-120 由总监在**合并结果树上**核对不撞号（合并时）。

## 9. 已知偏差 / 残留（如实登记，未修）

1. **两个时钟**（§5.5）：会话戳走宿主墙钟，实体戳走世界 tick 钟（+200 ms / tick）。oracle 是同一个
   `GetTickCount()`。到期时长因此按 tick 数计（100 tick = 20 s，从施放前最后一个 tick 边界起算）。换算成墙钟的偏差
   取决于世界钟与墙钟的比值：仓内文档自述实测约 0.832×（本次未复测），此时 20 s 世界时间 ≈ 24 s 墙钟，**远不止 200 ms**；
   只有两者 1:1 时偏差才 ≤ 200 ms（+200 ms / tick 的上界）。10 s 门按墙钟计。
2. **消费时刻**：oracle 在命令处理时同步消费（`:73`）；本仓有目标支要等世界下一 tick 结算后才排水清会话
   ⇒ 会话戳最多晚 1 tick（+ 批内延迟）刷新 ⇒ 10 s 门起点略晚（更严，≤ 200 ms 量级）。
3. **同批「先砍后放」窗口**（H3 / D-3 族，未修，交总监定）：同一批命令里「攻击命令 → 紧跟着再施放」时，
   攻击的消费要等 tick 结算后的排水才落到会话，紧跟的施放读到的是消费**前**的会话：
   - 双刃（无门）：施放成功置位，随后排水把这次置位清掉。oracle（消费在前、再施放在后）终态是**充能**，
     本仓是**未充能**——窗口 ≤ 1 tick。
   - 烈火：若离上次戳已 > 10 s，本仓放行（绿字 + 扣 MP + `+FIR`），oracle 是红字拒绝；终态两边都是未充能，
     线缆不同。
   要修需要在命中命令时记下「在途消费」的施放戳、施放门感知在途消费——超出本卡写集。
4. **冷启动快照里的三个战斗态标志不可观测**：`attack_skill_input` 的 `power_hit` / `fire_hit_skill` /
   `twin_hit_skill` 在唯一调用点随后必被 `World::set_attack_flags` 按本击刷新 ⇒ 不设牙（如实登记）。
5. **H3**：同 tick 双击的帧面保持 B 卡 D-3 登记，本卡不改帧时序；本卡的接线没有让它更糟（帧口径与消费时刻
   都没动那一支）。
6. **两份 `GetAttackPowerHit`**：按裁定不合成，交叉用例钉等价；合并为后续项。
7. **`SkillAttackDamage` 在 master 上未接**（`rg 'SkillAttackDamage' mir2-rs/` 只命中两处注释：
   `skill_ability.rs` 模块头、`attackwire.rs` 里引用 oracle 语句序的文档；没有实现符号）——属 C 批，本卡不做。
   本卡在 `:73` 与 `:76` 之间不加别的步骤，接 C 批时语句序不变。
8. **`aoi::tests` 两条既有用例并行下偶发红**（非本卡写集，§8.3）：`cargo test --workspace` 有小概率因此变红，
   重跑即绿；要不要单独开卡把它们串行化 / 改成各自独立的计数器，交总监定。

## 10. 明确没做

C 批（`SkillAttackDamage` 次级攻击，模式 4 / 5 / 8 / 12）、27 `DoMotaebo` 真支、`FastTrain`、657、客户端发招
阶梯；真机对拍（本卡 L 级）；两份 `GetAttackPowerHit` 的合并（裁定不做）；工作区级全量门以外的发布动作
（不推 master、不合并）。

## 11. 残留物

| 项 | 位置 | 处置 |
| --- | --- | --- |
| worktree | `.worktrees/attack-battle-state`（内含 principal 身份标识） | **保留**，合并后也不删 |
| 分支 | `card/attack-battle-state`（只推 `walgit`） | 合并后删分支 |
| 证据目录 | `E:/UserTemp/attack-battle-state-evidence/`（各门输出、`logs/`、`snap/`、`mut/`、`mut-payload/`、`mut-expect/`、`probe/`、`scripts/`、`commits/`） | 交总监验收后由总监定去留 |
| cargo 目标目录 | `E:/UserTemp/attack-battle-state-target/` | 同上 |
| 探针 | `probe_abs_wire_dump` 只存在于证据目录（`scripts/work8/probe.rs`），**没有进提交** | — |
| 白名单号 | B-120 没有预约工具，合并前请在合并结果树上核一次没撞号 | 交总监 |
