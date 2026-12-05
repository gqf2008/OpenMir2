# openmir2-attack-same-batch

> 状态：**实现中（2026-12-05，作者 `openmir2-84`，派工 / 裁定 `opc-fb`）**。
> 攻击批**同批语义**：在途消费与事件落地序。合并对象：主卡 `openmir2-attack-battle-state` 的 §9.3（先砍后放）
> + 跟进卡 J1（同击「消费 + 重新 arm」终态） + J2（同批「有目标击 → 空挥击」抢加成）。
> 依据：`docs/issues/openmir2-attack-battle-state-followups.md` §7 裁定（总监 2026-12-05）。tier = **L**。
> 基线 `fd476919f`；分支 `card/attack-same-batch`。

## 0. 一句话

oracle 的攻击在**命令处理里同步**消费战斗态（`PlayObject.Attack.cs:73`）；本仓把消费推迟到世界 tick 后的宿主排水，
且世界侧的「战斗态副本」是共享可变快照。由此三处同批语义偏离：**§9.3**（同批施放读到消费前的会话）、
**J1**（同击消费 + arm 的落地序相反）、**J2**（同批后一命令改掉前一击的世界副本）。
本卡把消费的决策点前移到**命令时刻的宿主**（会话是权威），世界结算只吃**随命令入队的按击快照**；排水只回写训练与 arm。

## 1. 范围（写集）

- `mir2-rs/bins/game-svr/src/lib.rs`：`handle_hit_cmd`（命令时刻消费 + 快照入队；空挥同支）、
  `sync_attack_battle_state` 周边、`drain_skill_train_events`（收窄职责）、相关用例。
- `mir2-rs/crates/world-bevy/src/world.rs`：`pending_hit_modes` 的值类型（按击快照）、新增
  `push_attack_battle_state`、`attack_once_impl` 的 effect 来源；`push_hit_mode` 保留为兼容包装。
- 卡面与证据。
- **不改**：oracle `src/**`；主卡已登记项（§9.1 两钟、§9.6 两份 `GetAttackPowerHit` 不合并、B-120 动作帧口径）；
  施放臂判定语义（只受益于命令时刻的会话刷新）；C 批；J3（另卡登记）。

## 2. oracle 锚（冻结面）

- `src/M2Server/Player/PlayObject.Attack.cs:73`：`GetAttackPowerHit` 在 `:76` 的 `SendAttackMsg(GetHitMode)` 与
  `:77` 的 `AttackSuccess` **之前**——消费发生在这一条命令里。
- 同文件 `:584-603`（有目标支）：3 ⇒ 清 `PowerHit` + `nPower += HitPlus` + `canHit=true`；7 / 9 ⇒ 清标志 +
  `Latest*Tick = GetTickCount()` + 加成式 + `canHit=true`。
- 同文件 `:605-622`（目标为空支）：3 仍 `nPower += HitPlus; canHit=true`（空挥不可观测）；7 / 9 只清标志 + 刷戳。
- 同文件 `:907-938`：每条 `CM_*` 在 `ClientHitXY` 里**同步**走一次 `AttackDir`；`:941-954` 的攻杀尾巴在其后
  （同一击：先消费、后 arm）。
- `src/M2Server/Player/PlayObject.Base.cs:653-664`：`AllowFireHitSkill` 的 10 s 门读的就是 `:593` 刷的那个戳。

## 3. 现状（基线 `fd476919f`）

- 宿主有目标支：`sync_attack_battle_state`（会话 → 世界副本）+ `push_hit_mode` + `attack_cmd`——**入队等 tick**；
  消费结果由 `HitModeEvent` 在下一 tick 的 POST_HEAD 排水时落回会话。
- 世界 `attack_once_impl`：从共享副本 `attack_skill_train` 组 `HitModeEffect`，消费后回写副本并推 `HitModeEvent`；
  空挥走 `swing_consume_battle_state`，同步消费同一个共享副本。
- 三处偏离：
  - **§9.3**：同批「命中 → 施放」时施放读到消费前的会话（烈火 10 s 门误放行；双刃施放置位被随后的排水清掉）。
  - **J1**：同一击「消费 + arm」时，排水固定「先 yedo（置真）、后 skill_train（清假）」⇒ 终态未充能，oracle 是充能。
  - **J2**：同批有目标击入队后，空挥/施放的命令处理会把共享副本改掉/消费掉 ⇒ 有目标击在 tick 结算时加成丢失。

## 4. 设计

### 4.1 命令时刻消费（宿主权威）

- 每条攻击命令（有目标 / 空挥）在 `handle_hit_cmd` 里，用 `combat::apply_get_attack_power_hit` 从**会话**
  按 oracle 的对应支路（`has_target = target_id.is_some()`）算出 `consumed`；
- **立即**落会话：清对应标志；7 / 9 刷 `latest_fire_hit_tick` / `latest_twin_hit_tick = now`（宿主墙钟，由调用方传参，
  生产传 `now_ms()`）；同一刻投影实体 `player_run`（`World::project_fire_hit` / `project_twin_hit`）。
- 动作帧仍走 `attackwire::action_sm_ident`（内含 `:73`→`:76` 的语句序；3 / 7 / 9 恒 `SM_HIT`，B-120 不变）。
  消费已提前落会话不影响该口径（`hit_skill_state_after_get_attack_power_hit` 幂等）。

### 4.2 按击快照（世界不再吃共享副本）

- 新增 `AttackBattleState { mode, power_hit, fire_hit_skill, twin_hit_skill, hit_plus, hit_double }`；
- `pending_hit_modes` 的队列元素改为该快照；宿主在消费**之前**取会话值构造快照、随 `attack_cmd` 入队；
- `attack_once_impl` 从弹出的快照组 `HitModeEffect`；共享副本的三个标志不再参与本击效果（保留给 `push_hit_mode`
  兼容包装与既有世界用例）。`push_hit_mode` = 「按当前共享副本取快照」的兼容包装。

### 4.3 排水职责收窄

- `drain_skill_train_events` 不再回写战斗态标志 / 戳（训练回写保留；`drain_hit_mode` 仍排水，但不落会话）；
- `drain_yedo_events` 不变（arm ⇒ 会话 `power_hit = true` + `+PWR`）。

### 4.4 结果

- **§9.3 关**：同批施放读到已消费的会话——烈火 10 s 门拒绝、双刃置位不再被排水清掉。
- **J1 关**：命令时刻先清（消费）→ tick 尾巴 arm → 排水只置真 ⇒ 终态=充能，与 oracle 一致。
- **J2 关**：有目标击的快照在入队时冻结；同批后一命令（空挥 / 施放 / 同步）改共享副本或会话都不影响它。
- **残留（登记）**：同一 tick 两击「第 1 击 arm、第 2 击模式 3 消费」——oracle 是同一对象立即可见（第 2 击加成 +
  终态未充能）；本仓第 2 击的快照在 arm 落地前已取（第 2 击不加成、终态充能）。
  **可达性**：正常客户端只在收到 `+PWR` 后才发 `CM_POWERHIT`，同一批里不可能先看到本批 arm 产生的 `+PWR`
  ⇒ 原版客户端不可达；改客户端可构造。登记，不修（不扩写集）。

## 5. 判据（三条，缺一不可；每条都要能红的牙）

1. **① 同批「有目标击 → 空挥击」不丢加成**：用**真实命令组合**造（有目标 `CM_FIREHIT` → `CM_WALK` 走位使前方格清空 →
   空挥 `CM_HIT`，同一批、无 tick）：有目标击的 `HitModeEvent.fire_hit_consumed = true`、`can_hit = true`；
   旧实现 `false / false`。
2. **② 同击「消费 + 重新 arm」终态 = 充能**：会话 `power_hit` 预置真、攻杀 `count=2 / point=1` ⇒ 本击递减后 arm；
   发有目标 `CM_POWERHIT`，tick + 排水后会话 `power_hit = true` 且 `+PWR` 恰一帧；旧实现为 `false`。
3. **③ §9.3「先砍后放」窗口关掉**：同批「有目标命中 → 施放」——烈火 10 s 门红字拒绝（旧实现放行 `+FIR`）；
   双刃终态=充能（旧实现被排水清掉）。

牙：每条用例在旧实现上先红（红过留痕落证据目录）；改回旧实现（或逐支变异）⇒ 指定用例红。共用块其它叶仍绿：
`game-svr --lib` 与 `world-bevy` 包全量逐名 diff（passed / ignored，无 new missing）。

## 6. 证据

证据目录：`E:/UserTemp/attack-same-batch-evidence/`（专用 target：`E:/UserTemp/att-same-batch-target`）。

### 6.1 先红（旧实现，回退前）

| 用例 | 结果 | 失败原文（摘要） | 日志 |
| --- | --- | --- | --- |
| `same_batch_targeted_then_swing_keeps_charged_bonus`（①，命令级） | 红 | `同批空挥不得抢走有目标击的烈火消费`（`fire_hit_consumed=false`） | `red-host-dedicated.txt` / `red-j2.txt` |
| `same_attack_consume_and_rearm_ends_charged`（②，J1） | 红 | `同击消费 + 重新 arm ⇒ 终态=充能`（实得 false） | `red-host-dedicated.txt` |
| `same_batch_fire_cast_after_charged_hit_is_refused`（③a） | 红 | `同批再放不得 +FIR（10 s 门）`（旧实现误放行） | 同上 |
| `same_batch_twin_cast_after_charged_hit_ends_charged`（③b） | 红 | `双刃终态=充能`（实得 false，被排水清掉） | 同上 |
| `queued_attack_battle_state_is_immune_to_later_flag_sync`（世界侧） | 红 | `struck_power` 1000 ≠ 2200（快照没生效） | `red-world.txt`（强制重编）/ 专用目录复跑 |

> 首次复现时 ① 用了 `CM_HIT`（模式 0 本来不消费）⇒ 旧实现也绿。**真实触发**是充能模式的空挥：
> `CM_FIREHIT`（有目标）→ `CM_WALK` 走位使前方格清空 → `CM_FIREHIT`（空挥）。这是 §5 未核项 2 的答案。

### 6.2 后绿（本实现）

- `cargo test -p game-svr --lib same_`：**39 passed / 0 failed**（含 4 条新用例），`green-host.txt`。
- `cargo test -p mir2-world-bevy --lib`：**971 passed / 0 failed / 0 ignored**，`green-world-lib.txt`（基线 970 + 新增 1）。
- `cargo test -p game-svr --lib`：**2700 passed / 1 failed / 250 ignored**，`green-game-svr-lib.txt`；
  唯一失败 `a43d_exec_cpu_tests::busy_fixture_has_cpu_close_to_wall` 是**负载红**（100% CPU / 33 build 进程下
  `cpu=31250 wall=60157`；该用例探忙等线程的 CPU 时间片，与本卡无关，`cpu-timing-rerun.txt`），安静窗口复跑。
- `cargo fmt --all -- --check`：rc=0。

### 6.3 门（待回填最终 head）

head / clippy / workspace test / msgcodegen / docs 锚门 / t_reservation / whitelist 锚门 / tool_selftest / 逐名 diff。

## 7. 明确不做 / 残留

- 不做：J3（另卡登记 T-316）；两份 `GetAttackPowerHit` 合并（主卡 §9.6 裁定）；§9.1 两钟统一；C 批；
  施放臂的其它语义；改客户端可达性。
- 残留：§4.4 的「同 tick arm→consume」登记（客户端不可达）；world 侧共享副本的 flags 字段仍保留（训练副本 + 兼容包装），
  但不再参与攻击效果。
