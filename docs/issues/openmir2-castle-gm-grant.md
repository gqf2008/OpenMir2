# openmir2-castle-gm-grant（攻城 S1：GM 授城 `@沙城`）

> 状态：**实现中（2026-12-06，作者 `openmir2-84`，派工 / 裁定 `opc-fb`）**。tier = **L**。
> 上游：设计件 `docs/issues/openmir2-castle-batch-design.md` §4 D1（裁定 = B1「GM 授城」）与
> D 注记 `E:/UserTemp/attack-same-batch-evidence/castle-design-D-note-20261206.md`「D1 选项 A」；
> 白名单 T-38 末句反向登记；T-131 已由 `openmir2-castle-owner-reload`（S6）反向。
> 基线 `3af12b199`（master，已含 S6）；分支 `card/castle-gm-grant`。

## 0. 一句话

oracle 的 `@沙城`（`ChangeSabukLordCommand`）在 `castle.GetCastle(guild)` 一步落在接口桩
`IUserCastle.GetCastle(IGuild)`（`throw new NotImplementedException`，外层 catch 吞）上 ⇒ **命令永远无效**：
无状态改、无帧、绿字不可达。本卡按 D1-B1 反向：命令体只装一次性请求，宿主执行真实的
`GetCastle(GuildInfo)` 链 —— 城主写入（`GuildId` 用 FNV-1a 会名稳定映射，与 S6 重启再解析同源）+
`SaveConfigFile` 落盘 + 旧/新行会各一次 `RefMemberName`（42）+ 全服 `[{城} 已被 {会} 占领]`（252）+
SS_204 日志；末尾绿字照 oracle 命令原文。GM 授城后：A10 成员折扣、管理 NPC 掌门菜单、`$OWNERGUILD`
生效，且经 S6 重启保留。

## 1. oracle 事实（冻结面）

- 命令 `src/Modules/GameCommand/Commands/ChangeSabukLordCommand.cs:14-46`：
  - 第三参存在时 `bool.Parse`（非法 ⇒ FormatException 被 catch 吞 ⇒ 零帧，先于空名检查，`:23`）；
  - 空名 ⇒ 红 `CommandHelp`（`:24-28`）；`CastleMgr.Find` 是 `OrdinalIgnoreCase`（`:29`），未命中 ⇒ 红
    `GameCommandSbkGoldCastleNotFoundMsg`（`:32`）；`FindGuild` 精确比较（`:35`），未命中 ⇒ 红
    `行会 X还没建立!!!`（`:48`）；
  - 命中 ⇒ `castle.GetCastle(guild)`（`:39`）：接收者静态类型 `IUserCastle` ⇒ 只能选接口成员
    `GetCastle(IGuild)` ⇒ `src/M2Server/Castle/UserCastle.cs:644-647` 的 `throw`，被 catch 吞；`:40-44` 的 SS_211 与绿字
    **不可达**（设计件 §1.2）。
- `GetCastle(GuildInfo)`（`src/M2Server/Castle/UserCastle.cs:539-562`）：
  `OldGuild = MasterGuild` → `MasterGuild = Guild; OwnGuild = Guild.GuildName; ChangeDate = now;
  SaveConfigFile()` → `OldGuild?.RefMemberName()` → `MasterGuild?.RefMemberName()` → 全服
  `[{sName} 已被 {OwnGuild} 占领]`（`SendBroadCastMsgExt`，`MsgType.System`）→ `SS_204` →
  `LogService.Info`。
- `RefMemberName`（`src/M2Server/Guild/GuildInfo.cs:350-364`）：逐 rank/成员，仅**在线**成员
  `RefShowName()` ⇒ `RM_USERNAME(42)`；旧会与新会各调一次（同名会调两次也照发两遍）。
- `SaveConfigFile`：`CastleConf.SaveConfig` 写 `Castle/<CastleDir>/<ConfigDir>/SabukW.txt`
  （`OwnGuild=` 键）；`StringList.SaveToFile` 只写**已存在**的文件（`Castle/List.txt` 需预置）。
- 帧面：GM 绿字 `SM_SYSMESSAGE(100)` Green Hint；全服 252 红字（不拼 `SysMsgPreFix`，部署
  `ShowPreFixMsg=0` 同口径）；跨服 `SS_211`/`SS_204` 单服无 planes 对端。

## 2. 实现（写集：`gmcmd.rs` + `lib.rs` + 白名单 + 本卡）

- `mir2-rs/bins/game-svr/src/gmcmd.rs`
  - 新增 `GmChangeLordRequest { castle_index, guild_name, bo_flag }`；`GmSession.pending_change_lord`；
    `execute` 入口清空（一次性语义）。
  - `change_sabuk_lord(parameters, world, sess)`：两门（城存在 / 会存在）过后装请求，返回绿字
    `"{castle.sName} 所属行会已经更改为 {sGuildName}"`（oracle `:44`，`sName` 取世界配置名不是参数原串）。
  - 删除 `NOTE_GET_CASTLE_NOT_IMPL` 常量（其描述的「恒零帧」已被本卡反向）。
- `mir2-rs/bins/game-svr/src/lib.rs`
  - `SayEnv` 增 `castle_store: Option<&CastleStore>`；`apply_pending_gm_castle_commands` 增
    `guilds: &GuildManager`、`castle_store`、`ref_range` 三参（函数已有 `too_many_arguments` allow）。
  - 新支 ④：`OldGuild = master_guild.is_some().then(own_guild)` → `GuildId = guild_id_of_name(会名)`
    （FNV-1a，**不用运行期下标**）→ `UserCastle::get_castle` → `save_all`（与 PERIODIC 10min 块同一
    `CastleStore` 调用形态）→ 旧/新会各 `ref_member_name(|n| 在线)` 逐成员发 42（`ref_msg_cache::targets`
    方格扫描，含自己）→ 广播正文压队（tick head 后 252 扇出）+ `SS_204`/`SS_211` 日志。
  - `castle_store` 经 `drain_script_gm_pendings` → `command_event_tail_gm_drain` → `execute_admin_gm_command`
    线程参数化：事件主路径与 zone-k 控制邮箱传 `svc.castle_store`；脚本桥/测试无 store ⇒ `None`
    （落地跳过并记 `WRN`，登记）。
- `mir2-rs/tests/parity/whitelist.md`：T-38 条目末句追加 2026-12-06 反向登记（L，本卡）。
- 不改：模型 `UserCastle`（`get_castle` 口径、T-152 的 `HH:00:00` 时分秒登记不动）、其余 9 个桩。

## 3. 判据与牙

| 判据 | 用例 | 牙（改坏 ⇒ 红） |
| --- | --- | --- |
| ① 状态：`master_guild = guild_id_of_name(会名)`、`own_guild`/`change_date` 写入 | `gm_c_change_lord_grants_castle` | B：`GuildId` 用运行期下标 ⇒ `left: Some(GuildId(0))` vs `Some(GuildId(5236708109316233551))` 红 |
| ② 落盘：`Castle/Castle/SabukW.txt` 的 `OwnGuild` 读回 = 新会（临时根 + `CastleStore`） | 同上（`load_base`/`parse_sabuk_w_bytes`） | A：删落地支 ⇒ `own_guild` 断言红 |
| ③ 帧：旧/新会各一次 `RefMemberName`，两成员互为收件人共 4 条 42 | 同上 | A |
| ④ 广播：`[{城} 已被 {会} 占领]` 压队 | 同上 | A |
| ⑤ 命令体：bool.Parse 非法零帧 / 空名与未命中红 / 命中装请求 + 绿字 / 入口清空 | `c_change_sabuk_lord_stages_grant` | （直接断言各支与 `pending_change_lord`） |

分级 = **L**：GM-only 命令，无 RNG；帧面只有 42/100/252 三类，数值面只有归属字段与落盘。
真机本卡可验：GM `@沙城 <城> <会>` 后会内成员折扣、掌门菜单可达、重启后保留（S6）。

## 4. 证据（红→绿 + 门）

证据目录：`E:/UserTemp/castle-owner-reload-evidence/`（私有 target `E:/UserTemp/att-same-batch-target`）。

### 4.1 牙（变异 → 红 → 还原）

| 变异 | 结果 | 原文摘要 | 日志 |
| --- | --- | --- | --- |
| A：落地支改 `None`（= 删掉整支） | **红**（rc=101）：`master_guild` 断言失败，状态/帧/广播全无 | `left: None` | `s1-red-mut-a.txt` |
| B：`guild_id_of_name` → `GuildId(castle_index)` | **红**（rc=101）：`left: Some(GuildId(0))` vs `right: Some(GuildId(5236708109316233551))` | 运行期下标 ≠ FNV（重启后 id 会漂，与 S6 牙同口径） | `s1-red-mut-b.txt` |
| 还原（sha256 `558a79c4…` 与备份逐字节相同）+ 复跑 | **绿**：`game-svr --lib` 2784 passed / 0 failed / 250 ignored，rc=0 | | `s1-green-full.txt` |

### 4.2 基线与门

- `cargo test -p game-svr --lib`：**2784 passed / 0 failed / 250 ignored**，rc=0（`s1-green-full.txt`）。
- `cargo fmt --all -- --check`：rc=0（`s1-gate-fmt.txt`）。
- `cargo clippy -p game-svr --all-targets -- -D warnings`：rc=0（`s1-gate-clippy-pkg.txt`）；
  workspace 级 clippy/test 交总监统一门。
- `cargo run -p msgcodegen -- --check`：rc=0，604 条常量一致（`s1-gate-msgcodegen.txt`）。
- 白名单锚门 `whitelist_anchor_gate.py check`：**ALL PASS（712 条锚）**（`s1-gate-whitelist-anchor.txt`）。
- 散文锚 `docs_anchor_gate.py --prose --base walgit/master`：**rc=0，GREEN**（4 检查 / 0 悬空 / 0 越界；`s1-gate-docs-anchor.txt`）。

## 5. 不做 / 残留

- 其余 9 个 `IUserCastle` 桩仍照搬 N1（T-38）：`AddAttackerInfo`/`CanGetCastle`/`CheckInPalace`/
  `ReceiptGolds`/`WithDrawalGolds`/`IsAttackAllyGuild`/`IsAttackGuild`/`IsDefenseAllyGuild`/`IsDefenseGuild`
  ——攻城申请（S2）与占领/开战真链（S3）另卡。
- `ChangeDate` 的时分秒仍 `HH:00:00`（模型 `get_castle` 口径；白名单 T-152 登记不变）。
- 广播（252 压队到 tick head 后扇出）与 GM 绿字（命令帧事件末直发）同 ident 的先后：施令者会先见
  绿字、再见全服广播；oracle 是逐人 `MsgQueue` 同键（四叉堆不保序）——登记，与 `@开始攻城` 同口径。
- 脚本 `GMEXECUTE`/本机 admin 通道若走到本支而未接 `CastleStore`：落盘跳过并记 `WRN`（生产事件主
  路径与 zone-k 控制邮箱均已传 store）。
