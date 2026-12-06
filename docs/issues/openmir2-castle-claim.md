# openmir2-castle-claim（攻城 B3：皇宫自动占领链 + 停战判定）

> 状态：**实现中 / needs-review（2026-12-06，作者 `openmir2-84`，派工 `opc-fb`）**。tier = **R**
> （授城 = 归属变更 + 落盘 + 全服红字广播；真机窗口证据待另批）。
> 上游：设计件 `docs/issues/openmir2-castle-batch-design.md`（A08 主线）与
> `E:/UserTemp/attack-same-batch-evidence/castle-design-D-note-20261206.md` 选项 B 第 5–6 条
> （D2=修、D6=保持两目录、D7=照搬、D8=写死文案）。
> 白名单 T-335（本卡预约）；原 T-38 的自动占领整链子项反向。
> 基线 `8575b35c9`（master，已含 S6/S1/S2）；分支 `card/castle-claim`。

## 0. 一句话

oracle 的皇宫自动占领链在 `castle.IsAttackGuild(MyGuild)` 一步落在接口桩
`IUserCastle.IsAttackGuild(IGuild)`（throw，外层 `catch` 吞）上 ⇒ **站皇宫再久也不会占领、
不会停战、连本 tick 的 `NameColorChanged` 块都被跳过**。本卡反向：`castle_war_tick` 的 1s 门内
走**真实 `GuildInfo` 重载语义** —— `IsAttackGuild` → `CanGetCastle`（10 分钟门 + 皇宫半径 1000
内全部活人同会）→ `GetCastle`（归属变更 + 落盘 + 旧/新会 `RefMemberName` + 全服红字 + SS_204）
→ SS_211 → `InPalaceGuildCount() <= 1` ⇒ `StopWallconquestWar`（D7：`ListC` 恒空，不换 PK/不移送）。
申请链（S2）与 GM 授城（S1）已合，不碰；A09 弓箭手雇佣（D4-B 暂缓）不碰。

## 1. oracle 事实（冻结面）

- 调用点 `PlayObject.Run` 的 1s 门（`src/M2Server/Player/PlayObject.Message.cs:319-338`，
  冻结行号以 `:280-352` 段为准）：`castle != null && castle.UnderWar` 且 `Envir == castle.PalaceEnvir`
  且 `MyGuild != null` 且 `!castle.IsMember(this)` ⇒
  `IsAttackGuild(MyGuild)` → `CanGetCastle(MyGuild)` → `GetCastle(MyGuild)` →
  `SendServerGroupMsg(SS_211, ServerIndex, MyGuild.GuildName)` →
  `if (castle.InPalaceGuildCount() <= 1) castle.StopWallconquestWar();`。
  接口静态类型 `IUserCastle` ⇒ oracle 实际绑定桩（`src/M2Server/Castle/UserCastle.cs:671-678` 的
  `CanGetCastle(IGuild)`/`GetCastle(IGuild)` 与 `:1047` 的 `IsAttackGuild(IGuild)`，均 throw），
  外层 `catch` 吞掉 ⇒ 该链在 oracle 里不可达、且本 tick 的 `NameColorChanged` 块被跳过。
- 真实实现（`GuildInfo` 重载，本卡取语义）：
  - `IsAttackGuild`（`src/M2Server/Castle/UserCastle.cs:502-515`）：`AttackGuildList` 中
    `AttackGuild != MasterGuild && AttackGuild == Guild`。
  - `CanGetCastle`（`src/M2Server/Castle/UserCastle.cs:517-537`）：
    `(GetTickCount() - StartCastleWarTick) <= Config.GetCastleTime` ⇒ false（10 分钟门）；
    `GetMapRageHuman(PalaceEnvir, 0, 0, 1000)`（`src/GameSrv/Word/WorldServer.cs:1698-1721`：
    `!Death && !Ghost && Envir == palace && |x-0| <= 1000 && |y-0| <= 1000`，**闭区间**）逐个
    `!Death && MyGuild != guild` ⇒ false；空列表 ⇒ true。
  - `GetCastle`（`src/M2Server/Castle/UserCastle.cs:539-562`）：`OldGuild = MasterGuild` →
    `MasterGuild = Guild; OwnGuild = Guild.GuildName; ChangeDate = DateTime.Now` →
    `SaveConfigFile()` → `OldGuild?.RefMemberName()` → `MasterGuild?.RefMemberName()` →
    全服 `[{castle} 已被 {guild} 占领]`（`SendBroadCastMsgExt`，252）→ SS_204 → `LogService.Info`。
  - `StopWallconquestWar`（`src/M2Server/Castle/UserCastle.cs:577-597`）：
    `UnderWar=false` + `AttackGuildList.Clear()`；`GetMapOfRangeHumanCount` 的返回值被丢弃、
    `ListC` 恒空 ⇒ `ChangePkStatus(false)` / `MapRandomMove` **从不执行**（D7 照搬）；
    广播 `[{castle} 攻城战已经结束]`（252）+ SS_204 + `LogService.Info`。
  - `InPalaceGuildCount`（`src/M2Server/Castle/UserCastle.cs:604-607`）= `AttackGuildList.Count`；
    开战时 `Run` 无条件 `AttackGuildList.Add(MasterGuild)`（`src/M2Server/Castle/UserCastle.cs:366` 附近）——
    `MasterGuild == null` 时 `List<IGuild>` 也入列一个 **null 项**（Count 照加）。
- `RefMemberName`（`src/M2Server/Guild/GuildInfo.cs:350-364`）：在线成员逐个 `RefShowName()`
  ⇒ `RM_USERNAME(42)` 逐观察者重发（S1 已验证的接线口径）。

## 2. 实现（写集：`world-bevy::castle` + `lib.rs` + 白名单 + 本卡）

- `mir2-rs/crates/world-bevy/src/castle.rs`
  - `CastleWarPlayer` 增 `death: bool`、`ghost: bool`、`guild_id: Option<GuildId>`
    （`CanGetCastle` 的 `!Death && !Ghost` 与 `MyGuild` 身份门；`guild_id` 由宿主按
    `guild_id_of_name` FNV 填，模型不复制该映射）。
  - `UserCastle::is_attack_guild(guild)`（挨着 `check_in_palace` 后的真实语义区）：
    `AttackGuildList` 中 `entry != MasterGuild && entry == guild`。
  - `UserCastle::can_get_castle(guild, players, now_ms)`：10 分钟门 + 皇宫
    `palace_map_id` 上 `|x|<=1000 && |y|<=1000`、`!death && !ghost` 的玩家
    `guild_id == Some(guild)` 门（空集 ⇒ true）。
  - `attack_guild_list` 类型 `Vec<GuildId>` → `Vec<Option<GuildId>>`：忠实表达
    `AttackGuildList.Add(MasterGuild)` 在 `MasterGuild == null` 时入列的 null 项，
    `in_palace_guild_count()` = 列表长度（含 null 项）。**牙**：主城无主（`master_guild == None`）
    + 单一攻方占领 ⇒ 计数 2 ⇒ **不**误触 `<= 1` 停战。
  - `castle_war_tick(castles: &mut [UserCastle], players, states, now: CastleNow)`：
    1s 门内皇宫支改真链，新增事件：
    `GrantCastle { castle_index, castle_name, guild, guild_name, old_guild }`（状态半已落：
    `master_guild/own_guild/change_date`）；`StopWall { castle_index, text }`（状态半已落：
    `under_war=false` + 列表清空）。真实重载不抛异常 ⇒ `NameColorChanged` 块**总是**执行。
- `mir2-rs/bins/game-svr/src/lib.rs`（PERIODIC 城堡段 `castle_war_tick` 调用点）
  - 玩家装配补 `death/ghost`（`Entity`）与 `guild_id`（`castle::guild_id_of_name`）。
  - 排水新事件：
    - `GrantCastle` ⇒ `save_all` 落盘（`CastleStore`；同 S1）→ 旧/新会各一次 `RefMemberName`
      （42，收件人 = `ref_msg_cache::targets`）→ 全服红字 `[{城} 已被 {会} 占领]`（D8 写死文案，
      252 压队）→ SS_204 日志 → SS_211 日志（会名）。
    - `StopWall` ⇒ 全服红字 `[{城} 攻城战已经结束]`（252 压队）+ SS_204 日志；PK/移送照抄不执行。
  - 旧/新会 `RefMemberName` 的 42 帧循环与 S1 同口径：抽出共享辅助函数，S1 与 B3 共用。
- `mir2-rs/tests/parity/whitelist.md`：新增 T-335 行（预约表同号，`next_t.py --card` 取号）。
- 不改：申请链（S2）、GM 授城命令体（S1）、`GetChrColor` 的 `AttackGuildNotImplemented` 分支、
  其余 9 个 N1 桩、A09 弓箭手。

## 3. 判据与红牙（世界 5 条 + 宿主 2 条）

| # | 判据 | 用例 | 牙（改坏 ⇒ 红） |
| --- | --- | --- | --- |
| 1 | `is_attack_guild`：列表命中且 != MasterGuild ⇒ true；城主自身/未登记会 ⇒ false | `is_attack_guild_matches_list_except_master` | A：去掉 `!= master` ⇒ 城主会被判攻方（后续链会走）⇒ 红 |
| 2 | `can_get_castle` 10 分钟门：`now - start <= get_castle_time` ⇒ false；严格 `>` 后才可能 true | `can_get_castle_ten_minute_gate` | B：`<=` 改 `<` / 去掉门 ⇒ 边界断言红 |
| 3 | `can_get_castle` 皇宫全同会：半径 1000 **闭区间**、`death`/`ghost` 忽略、他会/无会 ⇒ false | `can_get_castle_palace_radius_and_guild_gate` | C：半径改 999 或去掉 death/ghost 过滤 ⇒ 红 |
| 4 | `castle_war_tick` 真链：攻方站皇宫、10 分钟后 ⇒ 产出 `GrantCastle`，`master_guild/own_guild/change_date` 已落，`NameColorChanged` 仍出 2 条 766/42 事件 | `castle_war_tick_claims_castle_and_emits_two_events` | D：链改回 no-op ⇒ 无 `GrantCastle` ⇒ 红 |
| 5 | 停战：`InPalaceGuildCount() <= 1` 才 `StopWall`；无主城（null 项）单攻方 ⇒ 计数 2 ⇒ **不**停 | `castle_war_tick_stop_requires_single_attacker` | E：列表改回 `Vec<GuildId>` 口径（len=1）⇒ 误停 ⇒ 红 |
| 6 | 宿主授城：`GrantCastle` ⇒ `SabukW.txt` `OwnGuild` 落盘 + 旧/新会各一次 42（4 帧/会）+ 全服红字 252 + SS_204/SS_211 日志 | 宿主 `castle_claim_grants_castle_on_host` | F：跳过 `save_all` ⇒ 落盘断言红 |
| 7 | 宿主停战：`StopWall` ⇒ 红字 `[沙巴克 攻城战已经结束]` 压队 + 无 42/授城副作用 | 同上（第二次 tick） | G：停战不压广播 ⇒ 红 |

世界用例在 `world-bevy::castle::tests`；宿主用例在 `game-svr` 城堡宿主测试（复用 `CastleStore` 临时根，
`Castle/List.txt`/`Castle/0/SabukW.txt` 预置——`StringList.SaveToFile` 只写已存在文件的 oracle 怪行为）。

## 4. 证据（红→绿 + 门）

证据目录：`E:/UserTemp/castle-owner-reload-evidence/`（私有 target `E:/UserTemp/att-same-batch-target`）。

### 4.1 牙（逐支变异 → 红 → 还原 sha256 一致 → 复绿）

| 变异 | 红在哪 | 日志 |
| --- | --- | --- |
| A `is_attack_guild` 去掉 `!= MasterGuild` | `is_attack_guild_matches_list_except_master` FAILED，rc=101 | `b3-red-a.txt` |
| B 10 分钟门 `<=` 改 `<` | `can_get_castle_ten_minute_gate_and_palace_gate` FAILED（600_000 边界），rc=101 | `b3-red-b.txt` |
| C 去掉 `death/ghost` 过滤 | 同上 FAILED，rc=101 | `b3-red-c.txt` |
| D 占领链改 `false &&`（no-op） | `castle_war_tick_claims_castle_and_emits_two_events` FAILED（无 `GrantCastle`），rc=101 | `b3-red-d.txt` |
| E `in_palace_guild_count` 丢掉 null 城主槽 | `castle_war_tick_stop_requires_single_attacker_slot` FAILED（5a 误停），rc=101 | `b3-red-e.txt` |
| F 授城排水跳过 `save_all` | `castle_claim_grants_castle_on_host` FAILED（`SabukW 已写: NotFound`），rc=101 | `b3-red-f.txt` |
| G 停战不压广播 | 同上第二段 FAILED，rc=101 | `b3-red-g.txt` |
| 还原 | 最终 head 上重放：`castle.rs` sha256 `b8961266…`、`lib.rs` sha256 `74e7bd14…` 与备份一致（`b3-final-baseline.sha256`） | — |

### 4.2 绿（还原后）

- `cargo test -p mir2-world-bevy --lib`：**1025 passed / 0 failed**，rc=0（`b3-green-world.txt`）。
- `cargo test -p game-svr --lib`：**2796 passed / 0 failed / 250 ignored**，rc=0（`b3-green-gamesvr.txt`）。

### 4.3 门

- `cargo fmt --all -- --check`：rc=0（`b3-gate-fmt.txt`）。
- `t_reservation_gate.py check`：**GREEN**（预约表 316 行 / whitelist 315 号，max T-335）（`b3-gate-t-reservation.txt`）。
- 白名单锚门：**ALL PASS（727 条锚）**（`b3-gate-whitelist-anchor.txt`）。
- 散文锚 `docs_anchor_gate.py --prose --base walgit/master`：**rc=0，GREEN**（检查 0 / 悬空 0 / 越界 0）（`b3-gate-docs-anchor.txt`）。
- `cargo clippy -p mir2-world-bevy --all-targets -- -D warnings`：rc=0（`b3-gate-clippy-world.txt`）。
- `cargo clippy -p game-svr --all-targets -- -D warnings`：rc=0（`b3-gate-clippy-gamesvr.txt`）。
- `cargo run -p msgcodegen -- --check`：rc=0，604 条常量一致（`b3-gate-msgcodegen.txt`）。
- workspace 级 clippy/test 8 门：由总监在最终 head 上统一跑。

## 5. 不做 / 残留

- A09 弓箭手雇佣（D4-B 暂缓）。
- `GetChrColor` 的 `AttackGuildNotImplemented` 分支（名字色逐观察者口径另卡）。
- `ChangeDate` 时分秒照模型现状 `HH:00:00`（白名单 T-152 登记不变）。
- 真机 R 窗口：攻方行会站皇宫满 10 分钟 ⇒ 占领红字 + 归属落盘 + 双方成员名牌 42；
  与 C# 双栈对拍（待另批）。
