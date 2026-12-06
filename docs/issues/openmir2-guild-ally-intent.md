# 卡：行会族 S5 —— `guild-ally-intent`（联盟意图臂，T-332）

> **卡**：`openmir2-guild-ally-intent`（S5；作者 `openmir2-47`，监工 `opc-fb`）
> **判级**：**R**（线上可见：768/770、104 文案、42、重启行为）；本批先落 **L 面**（模型 + 命令 + 会话层 + 构造级判据），窗口面另排。
> **基线**：`walgit/master` = `407d1d885`；设计件 `docs/issues/openmir2-guild-batch-design.md` @ `e925b0afc` §4.3 B1–B4、§5.2 A07 行。
> **裁定**：D2=A（本人开）/ D5=A（`EnableAuthAlly` 不持久化）/ D6=A（环境变量开关，缺省字面臂）/ D1 暂缓（S6 不加玩家入口，本卡不涉及）。
> **T 号**：T-332（`next_t.py` 于 `407d1d885` 取号；本地 journal 的 T-329 未落远端，作废）。

## 0. 一句话

oracle 的联盟成功链（`768`/`770`、104 文案、42、双向盟友表、`SS_207`）与 `@允许联盟` 翻转在 C# 里**整段被注释/不可达**
（`src/Modules/GameCommand/Commands/AuthallyCommand.cs:13-20`；`src/M2Server/Guild/GuildInfo.cs:1016` 的 `Add`）。
本卡按 D6=A 加 `MIR2_GUILD_INTENT=intent` 开关：**意图臂**恢复这条链，**字面臂（缺省）保持今天的逐字节行为**。

## 1. oracle 事实（本次实读）

| 事实 | 锚 |
| --- | --- |
| 1044 门序：面前对象无会/未回面 ⇒ `-1`；`posePlayer.MyGuild.EnableAuthAlly` 假 ⇒ `-4`；非双方掌门 ⇒ `-3`；双向 `IsNotWarGuild` 不成立 ⇒ `-2`；否则成功 | `src/M2Server/Player/PlayObject.Operate.cs:1465-1523` |
| 成功支：双向 `AllyGuild`（内含 `SaveGuildInfoFile`）→ 两条 `SendGuildMsg("{对方}行会已经和您的行会联盟成功。")` → 双向 `RefMemberName` → `SS_207`×2 → `768` | 同上 `:1492-1512` |
| 1045：非掌门静默；掌门且目标存在、在盟友表 ⇒ 双向 `DelAllyGuild` + 两条解除文案（`"{对方} 行会与您的行会解除联盟成功!!!"` / `"{本会} 行会解除了与您行会的联盟!!!"`）+ 双向 `RefMemberName` + `SS_207`×2 + `770`；否则 `769/0` | 同上 `:1525-1560` |
| `EnableAuthAlly` 是**行会**字段，ctor false；`@允许联盟` 的翻转与两条绿字整段被注释 | `src/Modules/GameCommand/Commands/AuthallyCommand.cs:12-21`；`src/M2Server/Guild/GuildInfo.cs:71` / `:118` |
| 绿字文案 `[允许行会联盟]` / `[禁止行会联盟]` | `src/Modules/GameCommand/CommandHelp.cs:122-123` |
| 保存侧**四段**（公告/战争/联盟/成员）**不含** `EnableAuthAlly` ⇒ 重启/重建后回 false（= D5=A 的事实依据）；联盟表本身在「联盟行会」段以 `+名` 落盘 | `src/M2Server/Guild/GuildInfo.cs:366-415` |
| `SendGuildMsg` 逐 rank/成员、空名跳过、`BanGuildChat` 反向门 | `src/M2Server/Guild/GuildInfo.cs:431-456` |
| 掌门判定读**目标 PlayObject 自己**的 `MyGuild != null && GuildRankNo == 1` | `src/M2Server/Player/PlayObject.cs:4402-4405` |

**两笔落盘分开写（D5=A 口径）**：
1. **联盟表 `GuildAllList` 随 `<名>.txt` 的「联盟行会」段落盘**——这是 oracle 原本就有的写（`AllyGuild` 内 `SaveGuildInfoFile`，`src/M2Server/Guild/GuildInfo.cs:1007-1019`），意图臂照做；
2. **`EnableAuthAlly`（同意开关）不落盘**——`SaveGuildFile` 四段与 `GuildConf` 五键都不含它，重启/读档后回 false。本卡**没有**为它新增任何持久化。

## 2. 改动

| 面 | 改动 |
| --- | --- |
| `mir2-rs/crates/shared/src/guild_intent.rs`（新增） | `GuildIntent { Literal(默认), Intent }`；`MIR2_GUILD_INTENT` 恰等于 `intent` 才开臂；`install_from_env` 启动读一次、`current()` 只读结果（仿 `oracle_defects`） |
| `mir2-rs/crates/world-bevy/src/guild.rs` | `GuildConfig.guild_intent: bool`（默认 false）；`GuildState.enable_auth_ally: bool`（ctor false，**不持久化**：`from_record` 回 false、`to_body` 不含） |
| `mir2-rs/bins/game-svr/src/gmcmd.rs` | `GmWorld.guild_intent`；`GmSession.pending_ally_toggle: Option<bool>`（execute 入口清空，一次性）；`authally` 意图臂：会长支算新值 + 绿字（常量 `ENABLE_AUTH_ALLY_GUILD`/`DISABLE_AUTH_ALLY_GUILD`），字面臂保持零帧 + note |
| `mir2-rs/bins/game-svr/src/guild_cmd.rs` | `Ctx::ally` 意图臂（`ally_intent`：完整门序 + 成功支）；`Ctx::break_ally` 意图臂（`break_ally_intent`：成功支 `770`）；新增 `guild_message`（104 扇出，复用 `guild_runtime::guild_broadcast_104` + `msg_cfg`）与 `ref_member_names`（42） |
| `mir2-rs/bins/game-svr/src/lib.rs` | 启动安装开关 + 落 `GuildConfig.guild_intent`；`apply_pending_gm_guild_commands` 消费 `pending_ally_toggle` 翻模型；4 处生产 `GmWorld` 注入开关 |

## 3. 判据与牙

| 用例 | 断言 | 牙（已实测红，sha256 还原复绿） |
| --- | --- | --- |
| `mir2_shared::guild_intent::tests::*` | `from_env_value` 恰等 `intent`；键名全大写；默认字面臂 | 改键名大小写 ⇒ 红 |
| `guild::tests::enable_auth_ally_defaults_false_and_is_not_persisted` | ctor false；`to_body`→`from_record` 后仍 false（D5=A） | `from_record` 透传字段 ⇒ 红 |
| `guild::tests::guild_config_default_intent_is_literal` | 缺省 false | 默认 true ⇒ 红 |
| `gmcmd::tests::authally_intent_arm_toggles_pending_and_greens` | 字面臂零帧+note+无标记；意图臂 `[允许行会联盟]`+Some(true)；再翻 `[禁止行会联盟]`+Some(false) | 删置位 ⇒ 红；字面臂也出绿字 ⇒ 红 |
| `gmcmd::tests::authally_intent_arm_non_master_stays_zero_frames` | 非会长零帧+note+无标记 | 非会长也装标记 ⇒ 红 |
| `zone_command_tests::gm_authally_toggle_lands_on_guild_state_only_in_intent_arm` | 宿主落地翻模型；字面臂不翻；再翻回 | 删落地块 ⇒ 红 |
| `guild_cmd::tests::g2_ally_intent_gate_order_and_success` | `-4/-3/-2` 门序；成功支 `768` + 双向 104（文案逐字）+ 双向盟友入表 + `SS_207`×2 | 掌门判定改回行会成员表（会话 rank 99 仍放行）⇒ 红；文案改字 ⇒ 红 |
| `guild_cmd::tests::g2_break_ally_intent_success_and_fallback` | 非盟友 `769/0`；结盟后断盟 `770` + 双向 104 文案 + 双向删除 + `SS_207`×2 | 只删单侧 ⇒ 红 |
| `guild_cmd::tests::g2_ally_and_break_literal_arm_matches_intent_arm_bytes` | **同一条命令**两臂字节相等（1044 ⇒ `769/-4`；1045 ⇒ `769/0`） | 意图臂多一帧/改 Recog ⇒ 红 |
| `zone_command_tests::cm_guildally_intent_success_through_host` | CM 1044 生产入口：`768` + 双向 104 + 双向盟友入表 | 同门序牙 |

默认臂逐字节不变：`g2_ally_unreachable_paths`（`769/-4`）与 `g2_break_ally_769_zero`（`769/0`）原样通过；新增的跨臂用例对**同一命令**两臂对比。

**变异实测（红→sha256 逐字节还原→复绿）**：M1 删 `pending_ally_toggle` 置位 ⇒ `authally_intent_arm_toggles_pending_and_greens` 红；M2 `ally` 的意图分支改 `if false` ⇒ 门序用例红；M3 断盟只删单侧 ⇒ `g2_break_ally_intent_success_and_fallback` 红；M4 `authally` 忽略开关（字面臂走意图支）⇒ 同 M1 用例红；M5 成功文案删句号 ⇒ 门序用例文案断言红。还原后以 sha256 前 16 位核对（`gmcmd.rs` `109c466c0e71ce5e`、`guild_cmd.rs` `b4be198c8f7d89f0`）。

## 4. 门禁

| 门 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | rc=0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | rc=0 |
| `cargo test -p game-svr --lib` | **环境失败（未跑完）**：全量在后台被系统以内存不足终止（任务被 kill，未自行重启）；已按过滤器跑完全部新增与相邻用例（见 §3，全绿：`g-authally` 2 / `g2_*` 21 / `batch5a_` 3 / S2 帧相等 1 / S1 3 条），全量留总监统一门 |
| `cargo test --workspace -j 4` | 未跑（同上，环境内存不足；总监统一门） |
| `cargo run -p msgcodegen -- --check` | rc=0（604 条常量） |
| 散文锚（`--paths` 本卡） | rc=0，`检查 10 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0`，`RESULT: GREEN` |
| `t_reservation_gate check` | rc=0，`rows=314 / whitelist=312 / live=105 / landed=209 / malformed=0 / wl_dups=0 / max=T-332` |

## 5. 范围外

- **窗口面未跑**（R）：768/770 真机帧序、104 文案可见性、42 刷新、重启后联盟保留/同意开关归 false、`SS_207` 单服只落日志。窗口命令与场景另排。
- **D1 未做**：`@允许联盟` 仍 perm 10；玩家命令入口暂缓（总监报 Owner）。本卡不涉及 S6。
- **S4 未动**：宣战派发修复与 N2/s20 两臂是另一片。
- 字面臂不动任何现有行为；`MIR2_ORACLE_DEFECTS` 未触碰。

## 6. 收尾

- 分支 `card/guild-ally-intent` @ `.worktrees/guild-ally-intent`；交付到 needs-review，不自并。
- T-332 预约行首笔提交（`d4abe8470`），whitelist 登记行随实现同批。
