# openmir2-small-parity-1 — G1/G3 五件小偏差（S7 车道）

> 状态：**已实现待审**（2026-12-06，车道 S7 `small-parity-1`；总监 opc-fb）。
> 车道 worktree：`.worktrees/small-parity-1`，分支 `card/small-parity-1`；起手基线 `ab459eaf2`，
> 交付前按总监要求 rebase 到最新 master（`90f62ca00`，合并结果见 §8）。
> 工作令：`E:/OPC/docs/handoffs/server-g13-impl-order-20261205.md` §S7；通用规则沿用
> `E:/OPC/docs/handoffs/server-g2-impl-order-20261205.md` 的「通用规则」「交付」两节。
> 证据目录：`E:/UserTemp/s7-smallparity-evidence/`；构建目录 `E:/UserTemp/s7-smallparity-target`（私有）。
> 白名单登记：T-323（§6 的残余缺口，不是豁免）。

## 0. 五项与提交

| 项 | 来源 | 提交 | 生产函数（改点） | 用例 / 牙 |
| --- | --- | --- | --- | --- |
| a | G1 §2 #12 | `f18c0415a` | `config.rs` 两键解析 + `lib.rs::apply_combat_timing_config`（区 0 / 区 k 各注入一次） | `config::combat_timing_config_tests::parses_deployed_combat_timing_keys`；`small_parity_1_tests::apply_combat_timing_config_wires_both_world_fields` |
| d | G3 §2 #6 | `db1724e86` | `lib.rs::handle_query_bag_cmd` 限频臂（发红字 SysMsg）；`strings.rs` 读 `[String] SQUERYBAGITEMS` | `tests::query_bagitems_throttle_30s` |
| e | G3 §2 #7 | `b67e4f802` | `lib.rs::drain_periodic_save / collect_due_zone_saves` + `PeriodicDealCancel::deal_cancel_a`（存档体编码前取消交易） | `tests::periodic_save_cancels_active_deal_before_saving` |
| c | G1 §1 #2 | `0c813b2d7` + 配套 `5613d48d8` | `combat.rs::is_attack_target_player_grouped_guild` / `is_proper_is_friend_guild`；`world.rs::guild_relation` 与各 `*_grouped/_friend` 调用点 | `combat::tests::guild_attack_mode_is_mirrored_on_both_faces`；`world::tests::{pass_through_spell,group_melee_spell}_uses_guild_relation_for_ham_guild` |
| b | G1 §1 #10 | `51cafd1c9` + 用例配套 `591b20819` | `lib.rs::handle_hit_cmd` 坐标不符支（先发 `SM_MOVEFAIL(28)` 再 `return false`） | `tests::attack_coordinate_mismatch_sends_movefail`；旧用例 `tests::hit_cmd_dispatches_ack_action_frame_and_world_attack` 段①按 oracle 更新 |

提交序（父链）：`f18c0415a → db1724e86 → b67e4f802 → 0c813b2d7 → 51cafd1c9 → 591b20819 → 5613d48d8`。
每项单独提交，提交信息带来源编号（G1/G3 行号）。

## 1. 项 a（G1 §2 #12）：毒伤周期 / 麻痹时长接部署件

**事实（阶段 0 核实）**：部署 `Server.conf` 的 `[Setup]` 有 `AttackPosionTime=4`、
`PosionDecHealthTime=2000`；Rust 侧 `World.combat_config.attack_poison_time`（缺省 5）与
`World.poison_dec_health_time`（缺省 2500）**此前没有任何生产写点**——宿主读不到这两个键，
一律吃缺省。

**改法**：
- `config.rs`：`GateConfig` 增 `attack_poison_time` / `poison_dec_health_time` 两字段与解析臂；
  `AttackPosionTime` 按 oracle 的 `ushort` 类型截断（`(v as u16) as i32`），缺省 5；
  `PosionDecHealthTime` 缺省 2500；空值按缺省（`read_i32_or_default`）。
- `lib.rs`：`EnterConfig` 携带两值；`apply_combat_timing_config` 在 `production_world(...)`（区 0）
  与区 k 的 `new_zone_state(...)` 之后各调一次——单一注入函数，两区不可能拿到不同值。

**oracle 锚**：`src/Modules/SystemModule/Conf/ServerConf.cs:502`（`AttackPosionTime` 读 `[Setup]`
并按 `ushort` 转换）、`src/Modules/SystemModule/Conf/ServerConf.cs:544`（`PosionDecHealthTime` 读 `[Setup]`）；
缺省值 `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:800`（`ushort AttackPosionTime`）、
`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1724`（`AttackPosionTime = 5`）、
`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:893`（`PosionDecHealthTime`）、
`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1766`（`PosionDecHealthTime = 2500`）；
消费点 `src/M2Server/Player/PlayObject.Attack.cs:223`（`MakePosion(PoisonState.STONE, …)`）与
`src/M2Server/ActorBuffSystem.cs:235`（绿毒周期门 `PosionDecHealthTime`）。

**用例与牙**：
- 解析：部署 4/2000、缺键 5/2500、空值缺省、`65541` ⇒ 按 ushort 截断得 5。
- 接线：`apply_combat_timing_config` 写两个字段、且两键不串。
- 牙：删掉 `world.poison_dec_health_time = …` 一行 ⇒
  `assertion left == right failed: PosionDecHealthTime ⇒ world.poison_dec_health_time  left: 2500  right: 2000`，rc=101；
  还原（sha256 相等）后绿。

## 2. 项 d（G3 §2 #6）：`CM_QUERYBAGITEMS` 限频红字

**事实**：oracle 在 30 秒限频内回 `SysMsg(MessageSettings.QUERYBAGITEMS, MsgColor.Red, MsgType.Hint)`；
Rust 限频臂此前只记日志、不发任何帧。部署 `String.conf` **没有** `sQUERYBAGITEMS` 键 ⇒ 用源码缺省文案。

**改法**：`strings.rs` 增 `DEFAULT_QUERY_BAG_ITEMS`（「一定时间内不能连续刷新背包物品...」）与
`[String] SQUERYBAGITEMS` 覆盖键；`handle_query_bag_cmd` 限频臂经 `smframe::sm_sysmessage`
发 `SM_SYSMESSAGE(100)`（`Recog`=自己、`Series=1`、`Param=MakeWord(RedMsgFColor, RedMsgBColor)`、
正文 GBK）。生产两个调用点（区 0 / 区 k）传入 `colors` 与 `string_conf.query_bag_items()`。

**oracle 锚**：`src/M2Server/Player/PlayObject.Message.cs:784-795`（`CM_QUERYBAGITEMS` 的
`QueryBagItemsTick` 30 秒门与 `SysMsg` 红字）；缺省文案
`src/Modules/SystemModule/MessageSettings.cs:222`（`QUERYBAGITEMS`）。

**用例与牙**：`tests::query_bagitems_throttle_30s` 断言 ident=100、`Recog`=角色、`Series=1`、
`Param=MakeWord(RedF,RedB)`、GBK 正文。牙：限频支不发帧 ⇒
`限频臂必须回 SM_SYSMESSAGE(100): Empty`，rc=101；还原 sha 相等后绿。

**旧断言为何错（两条既有用例，都是把缺陷钉成期望）**：
- 区 0 `tests::query_bagitems_throttle_30s` 原在限频支断言「收不到任何帧」——即把修复前
  「限频内静默丢弃」的缺陷行为当成预期；oracle 在限频内明确定发一条红字
  `SysMsg(MessageSettings.QUERYBAGITEMS, Red, Hint)`（`src/M2Server/Player/PlayObject.Message.cs:784-795`），
  该用例在 `db1724e86` 已改写为断言红字帧。
- 区 k `zone_command_tests::zonek_querybag_bagitems` 原同样断言「限频窗口内不得回帧」，
  是同一缺陷在区 k 路径上的翻版；首次交付时漏改，由总监门（`8b5a04157`，test rc=101）抓到。
  现已按 oracle 更新为：限频内**只回一帧红字 `SM_SYSMESSAGE(100)`**（逐字段断言同区 0 用例），
  **不重发 `SM_BAGITEMS(201)`**。两条路径（区 0 / 区 k）共用同一 `handle_query_bag_cmd`，
  生产调用点分别传 `colors` / `string_conf.query_bag_items()`，行为一致。

## 3. 项 e（G3 §2 #7）：周期存档前取消交易

**事实**：oracle 周期存档到点先 `DealCancelA()` 再 `SaveHumanRcd()`（下线支同样）；Rust 周期存档
此前直接编码存档体——交易栏物品还没回背包，存档漏写；且 `DealCancelA` 有 `Abil.HP = WAbil.HP` 的同步。

**改法**：`lib.rs` 新增 `PeriodicDealCancel` + `deal_cancel_a(chr_name, world, sessions)`：
先把 `equip.abil.hp` 同步为 `state.wabil.hp`，再走 `deal_cancel_between(...)`（`SM_DEALCANCEL` + 绿字
+ 交易物品回背包）。`collect_due_zone_saves` 在 `periodic_save_due` 命中后、**编码存档体之前**调用；
区 0 与区 k 走同一路（`PERSIST` / `PERSIST_LOCAL` 两支都传入上下文）。

**oracle 锚**：`src/GameSrv/Word/WorldServer.cs:698-703`（周期存档支：`SaveRcdTick` 重置 ⇒
`DealCancelA` ⇒ `SaveHumanRcd`）；下线支 `src/GameSrv/Word/WorldServer.cs:707-713`（`DealCancelA` 后
再 `SaveHumanRcd`）；`src/M2Server/Player/PlayObject.Base.cs:730-752`（`DealCancel` 发 `SM_DEALCANCEL`、
`DealCreat.DealCancel`、`GetBackDealItems`、绿字 `DealActionCancelMsg`；`DealCancelA` = HP 同步 + `DealCancel`）。

**用例与牙**：`tests::periodic_save_cancels_active_deal_before_saving`（两人交易中，存档到点 ⇒
双方向 gate 各收 `SM_DEALCANCEL` + 绿字、HP 回写为 `WAbil.HP`、交易态清零、两条 DB 存档请求）。
牙：把 `DealCancelA` 改成空操作 ⇒ 「Abil.HP 3≠77」红（opc-fb 已收）。

## 4. 项 c（G1 §1 #2）：行会攻击模式两侧镜像

**事实**：`combat::is_attack_target_player_grouped` 的 `ATTACK_MODE_HAM_GUILD` 臂此前注释
「`MyGuild` 未建模」；Rust 侧其实已有 `SimState.actor_guilds` / `guild_allies`（但无 `guild_wars`），
且攻击路径从不传行会关系 ⇒ 本会成员可被打、友军面 `is_proper_is_friend` 同支也失真。

**改法**：
- `combat.rs`：新增 `GuildRelation`（攻击方行会 / 目标行会 / 行会战区域 / 攻击方战盟列表）；
  `is_attack_target_player_grouped_guild` 的 HAM_GUILD 臂：目标为人且
  （a）本会成员 ⇒ 不可打；（b）`guild_war_area` 且目标行会属攻击方战盟 ⇒ 不可打；
  `is_proper_is_friend_guild` 同支镜像（自己 / 本会 / 战盟 ⇒ 友军），其余分支逐行照旧。
  旧的公开函数保留为 `GuildRelation::NONE` 包装（无行会上下文的调用点行为不变）。
- `world.rs`：`SimState` 增 `guild_wars`（与 `guild_allies` 同口径，写侧 = 行会接线车道）；
  `World::guild_relation` 按 oracle `GetGuildRelation` 的口径求值（双方行会非空、双方都不在安全区、
  攻击方战盟列表非空 ⇒ `guild_war_area=true`）；`attack_once_impl` 与各
  `is_proper_target_grouped` / `is_proper_friend` 生产调用点改走 `*_guild` 版本。
- 配套 `5613d48d8`：`World::cast_pass_through_spell`（魔号 9/10）与
  `World::cast_group_melee_spell`（魔号 25）的直通判定两处也改走 `is_proper_target_grouped_direct_guild`
  ——这两处有完整施法者/目标上下文，原先仍走 NONE 包装属漏网。

**oracle 锚**：`src/M2Server/Player/PlayObject.Attack.cs:703-727`（HAM_GUILD 攻击臂：
`MyGuild.IsMember` ⇒ 假、`GuildWarArea` + `IsAllyGuild` ⇒ 假）；
`src/M2Server/Player/PlayObject.cs:4259-4278`（`IsProperFriend` 的 HAM_GUILD 友军臂同支）；
`src/M2Server/Player/PlayObject.Base.cs:3529-3560`（`GetGuildRelation`：`GuildWarArea` 的四步口径
——双方行会非空 / `InSafeArea` / `GuildWarList.Count`）；
`src/M2Server/Guild/GuildInfo.cs:146`（`IsAllyGuild`）、`src/M2Server/Guild/GuildInfo.cs:161`（`IsMember`）。

**用例与牙**：
- `combat::tests::guild_attack_mode_is_mirrored_on_both_faces`：无行会（可打/非友军）、本会（不可打/友军）、
  异会无战（可打/非友军）、行会战盟友（不可打/友军）、行会战非盟友（可打/非友军）。
  牙：`IsMember` 判定短路为 false ⇒ `left: (true, true) right: (false, true)`，rc=101；还原后绿。
- `world::tests::pass_through_spell_uses_guild_relation_for_ham_guild` /
  `group_melee_spell_uses_guild_relation_for_ham_guild`：HAM_GUILD 下同会目标不进命中集、异会目标照中。
  牙：两处改回 NONE 包装 ⇒ 命中集 `[2, 3] ≠ [3]`，两用例同红；还原后绿（world-bevy 全量 973 passed）。

## 5. 项 b（G1 §1 #10）：坐标不符回 `SM_MOVEFAIL(28)`

**事实**：oracle `ClientHitXY` 失败且 `delayTime == 0` ⇒ `SendRefMsg(RM_MOVEFAIL)`；Rust 坐标不符支
只记日志后 `return false`，客户端收不到失败回执。走 / 跑 / 坐下三条已接 `lib::send_movefail`，攻击支漏接。

**改法**：只动 `handle_hit_cmd` 坐标不符支：取实体**当前朝向**作 `Dir`（oracle 此支不改 `Dir`），
经 `send_movefail` 发 `SM_MOVEFAIL(28)`（`Recog`=ActorId、`Param/Tag`=服务器坐标、尾 `EDCode(CharDesc)`），
然后 `return false`。该 `return false` 之外无任何语义改动。

**可达性**：`delayTime != 0` 只在 `CloseSpeedHackCheck` 的限速段写（oracle `PlayObject.Attack.cs:845-895`），
本仓不建模该段（G1 U14：缺省 true、无配置读点）⇒ 可达面恒 `delayTime == 0`。

**oracle 锚**：`src/M2Server/Player/PlayObject.Message.cs:1230-1249`（失败支：`delayTime == 0` ⇒
`RM_MOVEFAIL`，否则走限速分支）；`src/M2Server/Player/PlayObject.Message.cs:1467-1475`
（`RM_MOVEFAIL` ⇒ `SM_MOVEFAIL(ActorId, CurrX, CurrY, Dir)` + `EDCode(CharDesc)`）。

**用例与牙**：`tests::attack_coordinate_mismatch_sends_movefail`（请求 (11,11) vs 当前 (10,10)，
消息 `nDir=4`、实体朝向 2 ⇒ 断言 ident=28、`Recog`=攻击者、`Param/Tag=(10,10)`、`Series` 低字节=2、
实体朝向保持 2、只回一帧）。牙：删掉 `send_movefail` 调用 ⇒
`必须回 SM_MOVEFAIL(28): Empty`，rc=101；还原 sha 相等后绿。
旧用例 `tests::hit_cmd_dispatches_ack_action_frame_and_world_attack` 的段①（目标格 (11,10) ≠ 自身 (10,10)）
**改前期望为何错**：它只断言 `rx0.try_recv().is_err()`，即「失败支不回 ack、不发任何帧」——这把当时 Rust
的缺陷行为（失败支只记日志、什么都不发）钉成了断言。但 oracle 在 `ClientHitXY` 返回 false 且
`delayTime == 0` 时**必定**经 `SendRefMsg(RM_MOVEFAIL)` 回一条 `SM_MOVEFAIL(28)`
（`src/M2Server/Player/PlayObject.Message.cs:1231-1239` 的失败分支 → `src/M2Server/Player/PlayObject.Message.cs:1468-1474`
的编码），不存在「失败且零帧」的路径；旧断言把「失败零帧」与「不发 ack / 动作帧」混成一条，粒度太粗。
它的红检①依赖「`at_self` 改恒 true ⇒ 段①红」，所以按 oracle 补发 28 后它会先红——红的是旧缺陷期望，
不是新实现。**更新（`591b20819`）**：段①改为按 socket 区分——只收发给发起者（901）的一帧 28
（`Recog` / `Param` / `Tag` / `Series` 逐字段断言），并断言没有别帧（`TryRecvError::Empty`）；
段② 成功支的「动作帧只给观察者 902、`+GD` 只给 901」原样保留；红检注释①同步改为
「`at_self` 恒 true ⇒ 段① 不回 28 必红」。生产行为不受此更新影响（生产改动在同项 `d67d46a0e`）。

## 6. 已知限制 / 可达性前提（都不是豁免）

1. **项 c 的生产可达性前提 = 行会写侧落地**：`actor_guilds` / `guild_allies` / `guild_wars` 在
   game-svr 生产侧**没有写点**（`World::set_actor_guild` 在全仓的唯一调用在
   `mir2-rs/bins/game-svr/src/eat_move.rs` 的探针夹具里，synthetic），攻击模式也需 GM 切换。
   ⇒ 两侧判定本身正确、用例绿，但现网仍不可达；行会写侧车道落地后本项才真正可见。
   **不得把本卡的绿用例读成「现网已生效」。**
2. **T-323（残余缺口，已登记白名单）**：`world.rs::sim_map_events_stage_system` 的 Phase 2
   （火墙 / 地图事件伤害目标过滤）仍走 `crate::combat::is_proper_target_grouped_direct`
   （`GuildRelation::NONE`）。调用路径：tick 的 `SimMapEvents` 阶段驱动该函数 → 其 Phase 2 循环对
   每个 `(owner, target)` 调 `is_proper_target_grouped_direct`。该段在 `StageEntities` 借用下
   无法同时读 `SimState`（行会数据），**这是唯一剩下的有玩家施法者上下文却走 NONE 包装的漏网**；
   `monai.rs` 的直通调用点攻方恒为怪（`is_attack_target_base` 不读行会），不是缺口。
3. **项 b**：oracle 的 `delayTime != 0` 限速段未建模（与 G1 U14 登记一致）；本卡只覆盖可达面。
4. **项 d**：部署 `String.conf` 无 `sQUERYBAGITEMS` 键 ⇒ 一律源码缺省文案；键接上了才可覆盖。
5. **项 a**：只灌世界侧两个字段；区 k 与区 0 用同一 `apply_combat_timing_config`，配置热更不重灌
   （与既有启动注入同口径）。
6. **项 e**：周期存档路径已覆盖；「卡 `attack-battle-state` 的 `handle_hit_cmd` 改动」与本卡 b 换行相邻，
   rebase 冲突按总监通知处理，不改对方语义。

## 7. 未做清单

- 未跑工作区级全量门（`clippy --workspace --all-targets`、`cargo test --workspace`、`msgcodegen --check`）
  ——按工作令由总监跑；车道跑了 `cargo fmt --all -- --check`（rc=0）、定向用例与 `mir2-world-bevy` 全量。
- 火墙事件段的行会关系接线（§6 第 2 条，T-323）。
- 行会写侧（入会 / 退会 / 宣战 / 停战写 `actor_guilds` / `guild_allies` / `guild_wars`）——行会接线车道。
- 项 b 的限速段（`CloseSpeedHackCheck=false` 才可达）——未建模，维持既有登记。

## 8. 门禁与证据

- `cargo fmt --all -- --check`：rc=0（最终树）。
- 定向用例（每项各 1 passed / 0 failed）：`apply_combat_timing_config_wires_both_world_fields`、
  `query_bagitems_throttle_30s`、`periodic_save_cancels_active_deal_before_saving`、
  `attack_coordinate_mismatch_sends_movefail`、`attack` 过滤 37 passed、`mir2-world-bevy` 全量 973 passed。
- 牙表与首红原句：`E:/UserTemp/s7-smallparity-evidence/evidence-20261206.md`。
- 散文锚门 / 预约门 / 白名单锚门：本卡提交后在新 head 上跑，结果见交付消息（§8 追加由总监复核）。
- 交付 head 与 rebase 结果：见交付消息（40 hex 与 `git merge-base` 关系）。
