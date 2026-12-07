# openmir2-castle-request-war（攻城 S2：掌门申请攻城 `@requestcastlewarnow<n>`）

> 状态：**实现中 / needs-review（2026-12-06，作者 `openmir2-84`，派工 `opc-fb`）**。tier = **R**
> （消耗物品 + 申请表落盘；真机窗口证据待另批）。
> 上游：设计件 `docs/issues/openmir2-castle-batch-design.md` §1.5/§4.1（D1-B2 第 4 条）；
> 白名单 T-333（本卡预约）；原 T-38/T-138 的该子项反向。
> 基线 `407d1d885`（master，已含 S6/S1）；分支 `card/castle-request-war`。

## 0. 一句话

oracle 的掌门申请攻城在 `Castle.AddAttackerInfo(MyGuild)` 一步落在接口桩
`IUserCastle.AddAttackerInfo(IGuild)`（throw，`UserSelect` 的 catch 吞）上 ⇒ **点了没反应、不扣件、
不登记、不落盘**。本卡反向：真实 `AddAttackerInfo(GuildInfo)` 链 —— `InAttackerList` 查重 →
`AttackDate = 今日`（照搬 `AddDateTimeOfDay` 忽略天数的怪行为）→ 入 `AttackWarList` →
`SaveAttackSabukWall()` 落盘 → SS_212；随后 `SendDelItems` + `DelBagItem`（扣祖玛头像）+
`GotoLable("~@request_ok")`。**原子性**：重复申请（会已在战表）⇒ 红字拒绝、**不扣件**。
归属/开战/占领真链（B3 的 `can_get_castle`/`castle_war_tick`）不在本卡。

## 1. oracle 事实（冻结面）

- `GuildOfficial.ReQuestCastleWar`（`src/GameSrv/Npc/GuildOfficial.cs:206-239`）：
  - `StrToInt(sIndex,-1)` → `<0` 归 0（`:208-212`）→ `CastleMgr.GetCastle(nIndex)`（`:213`）；
  - 门 `IsGuildMaster() && !Castle.IsMember(PlayObject)`（`:214`）⇒ 否 ⇒ 红「你的请求被取消!!!」；
  - `CheckItems(Config.ZumaPiece)`（`:216`）⇒ 无 ⇒ 红「你没有<祖玛头像>!!!」；
  - `Castle.AddAttackerInfo(PlayObject.MyGuild)`（`:219`）真 ⇒ `SendDelItems(UserItem)`（`:222`，直发）
    → `DelBagItem(MakeIndex, ZumaPiece)`（`:223`）→ `GotoLable(PlayObject, this.ActorId, "~@request_ok")`
    （`:224`）；假 ⇒ 红「你现在无法请求攻城!!!」（`:227`）；
  - 接口静态类型 `IUserCastle` ⇒ oracle 实际绑定桩 `UserCastle.AddAttackerInfo(IGuild)`
    （`src/M2Server/Castle/UserCastle.cs:670-673`，`throw new NotImplementedException()`）⇒ 成功支
    整体被 `UserSelect` 的 catch 吞（原 T-38/T-138 照搬事实）。
- 真实实现 `AddAttackerInfo(GuildInfo)`（`src/M2Server/Castle/UserCastle.cs:998-1014`）：
  `InAttackerList(Guild)` 命中 ⇒ false；否则 `AttackDate = M2Share.AddDateTimeOfDay(now, StartCastleWarDays)`
  （`src/M2Server/M2Share.cs:458-493` 函数体整段注释、只 `return DateTime.Now` ⇒ **申请日 = 当天**，照搬）
  + `AttackWarList.Add` + `SaveAttackSabukWall()` + `SendServerGroupMsg(SS_212, …)`。
- 申请表写 `Castle/<ConfigDir>/AttackSabukWall.txt`（`src/M2Server/Castle/UserCastle.cs:243-296`）；行格式
  `<会名>       "<DateTime>"`（`src/Modules/...` 侧 `StringList.SaveToFile` 只写**已存在**的文件）。
- `~@request_ok` 是固定 NPC 脚本标签（部署 `Envir/Npc_Def/比奇国王-0122.txt` 内有该标签；
  `$CASTLEWARDATE` 展开走既有脚本引擎 `src/M2Server/Npc/NormNpc.cs:805-831` 同口径）。

## 2. 实现（写集：`guild_official.rs` + `lib.rs` + 白名单 + 本卡）

- `mir2-rs/bins/game-svr/src/guild_official.rs`
  - `request_castle_war` 改真链：`world: &mut World`（不再是 `&[UserCastle]`）；`check_items` 命中后
    取 `BagItem`；`GuildId = crate::castle::guild_id_of_name(会名)`（FNV-1a，**与 S6 重启再解析、
    S1 授城同一映射**，不用运行期下标）；`add_attacker_info(id, name, CastleNow{今日,钟点,clock_ms})`；
    `added == false` ⇒ 红「你现在无法请求攻城!!!」并 **return（不扣件）**；`true` ⇒
    `SendDelItems`（`delitem_frame` → 直发 202）→ `DelBagItem`（`del_bag_item` 命中 ⇒ 622 入队）
    → `GotoLable("~@request_ok")`（`script.goto_label`，说词/脚本帧经 `queue_script_output` 入队，
    并重建 `CanJmpScriptLableMap`）。
  - `handle_select` 增 `castle_store: Option<&crate::castle::CastleStore>`（申请表落盘通道）。
- **排水点**：`add_attacker_info` 返回的 `CastleEvent::SaveAttackSabukWall` / `ServerGroupMsg{SS_212}`
  在 `request_castle_war` 内**当场**消费（`store.save_attack(&world.castles[idx])`；无 store ⇒
  `WRN` 登记；SS_212 单服只记日志）。**不是** PERIODIC tick 的 `UserCastle::Run` 那条排水
  （那条服务每日开战的 `SaveAttackSabukWall`，两者互不替代）。
- `mir2-rs/bins/game-svr/src/lib.rs`：事件主路径 `handle_select` 调用点传 `svc.castle_store`
  （S1 已引入的绑定）；测试夹具传 `None`（或临时 `CastleStore`，见判据 6）。
- `mir2-rs/tests/parity/whitelist.md`：新增 T-333 行（预约表同号，`next_t.py --card` 取号）。
- 不改：`@@guildwar`（行会战）、`@沙城`（S1）、占领/开战/广播（B3）——本文不碰。

## 3. 判据与红牙（每支一条，`guild_official::tests`）

| # | 判据 | 用例 | 牙（改坏 ⇒ 红） |
| --- | --- | --- | --- |
| 1 | 登记：`AttackWarList` 一条，`guild_name="A"`、`guild=GuildId(FNV)`、`attack_date=今日` | `t333_master_with_piece_registers_attacker_and_consumes_item` | A：登记改 no-op ⇒ 战表空 ⇒ 红 |
| 2 | 扣件：`bag_len=0`，帧含 `SM_DELITEM(202)` + `SM_WEIGHTCHANGED(622)`，无 100 红字 | 同上 | A：同上（扣件在登记成功后才执行，no-op 支即红） |
| 3 | FNV id 稳定（不是运行期下标；重启再解析同一映射） | 同上（id 断言） | C：`GuildId(castle_index)` ⇒ `left GuildId(1)` vs FNV ⇒ 红 |
| 4 | 原子性：重复申请 ⇒ 红「你现在无法请求攻城!!!」、`bag_len=1`、战表不重复 | `t333_duplicate_request_rejected_without_consuming_item` | B：false 支内加扣件 ⇒ `bag_len=0` ⇒ 红 |
| 5 | 落盘：`CastleStore` 传入 ⇒ `AttackSabukWall.txt` 写入 `<会名>       "<日期>…"`（预置空文件，`StringList` 怪行为） | `t333_save_attack_sabuk_wall_writes_store_file` | D：`SaveAttackSabukWall` 排水跳过 ⇒ 文件为空 ⇒ 红 |
| 6 | goto：成功支 `GotoLable("~@request_ok")` ⇒ `SM_MERCHANTSAY(643)` | `t333_request_ok_goto_emits_say`（`RequestOkScript` 记录桩） | E：删 goto 调用 ⇒ 说词无 + `seen` 空 ⇒ 红 |

原 T-138 的 5 条（非掌门取消 / 无申请令 / 下标解析 / 越界 NRE / 直调 `str_to_int`）原样保留并继续绿。

## 4. 证据（红→绿 + 门）

证据目录：`E:/UserTemp/castle-owner-reload-evidence/`（私有 target `E:/UserTemp/att-same-batch-target`）。

### 4.1 牙（逐支变异 → 红 → 还原 sha256 一致 → 复绿）

| 变异 | 红在哪 | 日志 |
| --- | --- | --- |
| A 登记 no-op（`(true, Vec::new())`） | 判据 1/2 用例（*_registers_*）FAILED，rc=101 | `s2-red-a.txt` |
| B false 支内扣件（先扣后判） | 判据 4（*_duplicate_*）FAILED，rc=101 | `s2-red-b.txt` |
| C `GuildId(castle_index)` | 判据 1：`left: GuildId(1)` vs `right: GuildId(12638222384927744748)` | `s2-red-c.txt` |
| D `SaveAttackSabukWall` 排水跳过 | 判据 5（*_store_file）FAILED，rc=101 | `s2-red-d.txt` |
| E 删 goto 调用 | 判据 6（*_goto_emits_say）FAILED，rc=101 | `s2-red-e.txt` |
| 还原 | sha256 `7bf2b953…` 与备份一致；`game-svr --lib` **2787 passed / 0 failed / 250 ignored**，rc=0 | `s2-green-restored.txt` |

### 4.2 门

- `cargo test -p game-svr --lib`：**2787 passed / 0 failed / 250 ignored**，rc=0（`s2-green-restored.txt`）。
- `cargo fmt --all -- --check`：rc=0（`s2-gate-fmt.txt`）。
- `cargo clippy -p game-svr --all-targets -- -D warnings`：rc=0（`s2-gate-clippy-pkg.txt`）；
  workspace 级 clippy/test 交总监统一门。
- `cargo run -p msgcodegen -- --check`：rc=0，604 条常量一致（`s2-gate-msgcodegen.txt`）。
- `t_reservation_gate.py check`：**GREEN**（预约表 314 行 / whitelist 312 号，max T-333）（`s2-gate-t-reservation.txt`）。
- 白名单锚门：**ALL PASS（715 条锚）**（`s2-gate-whitelist-anchor.txt`）。
- 散文锚 `docs_anchor_gate.py --prose --base walgit/master`：**rc=0，GREEN**（6 检查 / 0 悬空 / 0 越界；`s2-gate-docs-anchor.txt`）。

## 5. 不做 / 残留

- B3：`can_get_castle` / `castle_war_tick` 真链（占领/开战/公告/归属变更）另卡。
- A09 弓箭手雇佣（D4-B 暂缓）。
- 申请日 = 当天（`AddDateTimeOfDay` 忽略 `StartCastleWarDays`）是**照搬**的 oracle 怪行为，不修。
- `AttackSabukWall.txt` 只写已存在文件（`StringList.SaveToFile` 口径）：部署件已存在；缺失时
  写失败记 `ERR` 不阻断（与 `CastleStore` 既有口径一致）。
- 脚本 `GMEXECUTE`/管理通道走到本支而未接 `CastleStore` ⇒ 落盘跳过记 `WRN`（生产事件主路径已接）。
- 真机 R 窗口：掌门用祖玛头像申请 → 扣件 + `~@request_ok` 说词 + 申请表落盘，与 C# 双栈对拍（待另批）。
