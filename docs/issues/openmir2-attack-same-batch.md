# openmir2-attack-same-batch

> 状态：**实现中（2026-12-05，作者 `openmir2-84`，派工 / 裁定 `opc-fb`）**。
> 攻击批**同批语义**：在途消费与事件落地序。合并对象：主卡 `openmir2-attack-battle-state` 的 §9.3（先砍后放）
> + 跟进卡 J1（同击「消费 + 重新 arm」终态） + J2（同批「有目标击 → 空挥击」抢加成）。
> 依据：跟进卡 `openmir2-attack-battle-state-followups` §7 裁定（总监 2026-12-05；该卡在分支
> `card/attack-battle-state-followups`，walgit head `91d1bb899`，与 master 的合并由总监排）。tier = **L**。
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
   空挥 `CM_FIREHIT`，同一批、无 tick；`CM_HIT` 是模式 0 **不消费**，造不出触发）：有目标击的
   `HitModeEvent.fire_hit_consumed = true`、`can_hit = true`；旧实现 `false / false`。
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
- `cargo test -p game-svr --lib`（首轮，最终见 §6.3）：**2700 passed / 1 failed / 250 ignored**，`green-game-svr-lib.txt`；
  唯一失败 `a43d_exec_cpu_tests::busy_fixture_has_cpu_close_to_wall` 是**负载红**（100% CPU / 33 build 进程下
  `cpu=31250 wall=60157`；该用例探忙等线程的 CPU 时间片，与本卡无关，`cpu-timing-rerun.txt`），安静窗口复跑。
- `cargo fmt --all -- --check`：rc=0。

### 6.3 门

- head：`7595edee2`（rebase 到 `walgit/master` = `90f62ca00` 后；`c961f8437` 卡面 + `7595edee2` 实现）。
- `cargo fmt --all -- --check`：rc=0（空输出），`gate-fmt.txt`。
- `docs_anchor_gate --prose --base walgit/master`：rc=0，检查 9 / 悬空 0 / 越界 0 / 符号缺失 0，`gate-docs-anchor.txt`。
- `t_reservation_gate check`：实现 head 上 rc=0（rows=300 / whitelist=299 / max=T-316，`gate-t-reservation.txt`）；
  并线后复跑 rc=0（**rows=303 / whitelist=303 / max=T-324 / fence ok**，`gate-t-reservation-merged.txt` /
  `gate-t-reservation-merged2.txt`——T-316 在预约表与 `whitelist.md` 各一行，两侧 1:1）。
- `whitelist_anchor_gate check`：实现 head 上 rc=0（672 条锚，`gate-whitelist-anchor.txt`）；并线补 T-316 行后复跑
  rc=0（**685 条锚全过**，`gate-whitelist-anchor-merged2.txt`）。
- `tool_selftest_gate`（全量）首轮：**rc=2**（37 绿 / 2 红 / 48 NOT-RUN——420 s 总墙钟在 S3 工作区门负载下用尽），
  `gate-tool-selftest.txt`。两红均**非本改动面**：`oid_gate` 报 baseline 条目引用未登记 principal `l25-step5-5b`
  （`tools/collab/oid_gate_baseline.json` 本卡未动；本仓 refs 库 `refs/collab/meta/principals/` 本地 0 条 ⇒ 环境/全局状态），
  `dbsnap` 15.8 s 超时（负载）。**复跑（安静窗口）：rc=0，TOTAL 82 项全绿（82/0/0/0）**，`gate-tool-selftest-rerun.txt`
  ——首轮两红确认是并发自测抢资源（另一会话同跑该门）+ 420 s 墙钟用尽所致，非本改动面。
- `cargo test -p game-svr --lib`（工作区窗口，`-j 4`，私有 target）：rc=0，**2701 passed / 0 failed / 250 ignored**，
  `gate-game-svr-lib.txt`（上次的 `a43d_exec_cpu_tests::busy_fixture_has_cpu_close_to_wall` 负载红未复现；总监另在空载单跑
  该条 `ok`（0.07 s），确认为负载红）。
- `cargo test -p mir2-world-bevy --lib`：rc=0，**971 passed / 0 failed**，`gate-world-bevy-lib.txt`。
- `cargo clippy --workspace --all-targets -j 4 -- -D warnings`：rc=0，0 条 warning/error，`gate-clippy.txt`。
- `cargo test --workspace -j 4`：rc=0，**5065 passed / 0 failed / 376 ignored**；段对齐 144 `Running` + 21 `Doc-tests` =
  165 个 `test result:` 段（stdout/stderr 分开落盘，`gate-test-workspace.txt` / `.err`）。
- `cargo run -p msgcodegen -- --check`：rc=0（604 条常量与 C# 源一致），`gate-msgcodegen.txt`。
- 逐名 diff（静态提取 `#[test]` 函数名集合，HEAD vs `90f62ca00`，`test-name-diff-vs-90f62ca00.txt`）：
  `game-svr/src` 2936 → 2940（+4 新用例、−0）；`world-bevy/src` 980 → 981（+1、−0）——**无 test 缺失**，
  多出的恰是本卡五条用例。

## 7. 明确不做 / 残留

- 不做：J3（另卡登记 T-316）；两份 `GetAttackPowerHit` 合并（主卡 §9.6 裁定）；§9.1 两钟统一；C 批；
  施放臂的其它语义；改客户端可达性。
- 残留：§4.4 的「同 tick arm→consume」登记（客户端不可达）；world 侧共享副本的 flags 字段仍保留（训练副本 + 兼容包装），
  但不再参与攻击效果。
