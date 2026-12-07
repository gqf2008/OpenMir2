# 卡：行会族 S4 —— `guild-war-intent`（行会战宣战意图臂，T-334）

> **卡**：`openmir2-guild-war-intent`（S4；作者 `openmir2-47`，监工 `opc-fb`）
> **判级**：**R**（线上可见：宣战 653/104/42 帧、双方战表、跨重启剩余、到期删除、真实金币）。
> 本批落 L 面（模型 + 守护 + 宿主接线 + 构造级判据），真机窗口面另排。
> **基线**：`walgit/master` = `8575b35c9`；设计件 `docs/issues/openmir2-guild-batch-design.md` @ `e925b0afc`
> §4.2 B1–B3、§5.2 A06 七条判据与牙、§6.1 S4 行。
> **裁定**（总监 opc-fb，2026-12-06）：D3=A（重复宣战 = **刷新**）/ D4=A（时长跟部署 2h、文案保留原文
> 「三个小时」，按已知事实 E2 登记）/ type=1 派发**只能修派发**、意图臂下直达 `guild_official::handle_select`。
> **T 号**：T-334（`next_t.py --card openmir2-guild-war-intent` 于 `8575b35c9` 取号）。

## 0. 一句话

oracle 的宣战链「玩家能触发、会扣钱、但不打仗」由三处缺陷叠加而成：`AddWarGuild` 条件反置（N2）、
读档把战时长读成 0（`s20` 残留）、NPC 层先扣钱后判掌门（N6）；再叠加 type=1 派发在 oracle 查找阶段
抛 `InvalidCastException`（T-140）⇒ 连 NPC 入口本身都打不开。本卡按 D6 口径加
`MIR2_GUILD_WAR_INTENT=intent` 开关：**意图臂**按原意修（B1+B2+B3 + type=1 派发），
**字面臂（缺省）保持今天的逐字节行为**（T-39/T-54/T-140 四情形与三白扣向量不动）。

## 1. oracle 事实（本次实读）

| 事实 | 锚 |
| --- | --- |
| NPC 层 `ReQuestGuildWar`：目标不存在 ⇒ 红字 `行会 {名} 不存在!!!`；`Gold >= GuildWarPrice` ⇒ `DecGold(GuildWarPrice); GoldChanged();` **然后**才进 `PlayObject.ReQuestGuildWar`；钱不够 ⇒ 红字 `你没有足够的金币!!!` | `src/GameSrv/Npc/GuildOfficial.cs:180-199` |
| `PlayObject` 层：非掌门 ⇒ 红字 `只有行会掌门人才能申请!!!`；`M2Share.ServerIndex != 0` ⇒ 红字 `这个命令不能在本服务器上使用!!!`；`FindGuild` 再查一次 ⇒ 红字 `行会不存在!!!`；`MyGuild.AddWarGuild(target)`；`if (warGuild.WarTick > 0)` 时再对目标会 `AddWarGuild(MyGuild)`；`boReQuestOk` ⇒ `SS_207`×2 | `src/M2Server/Player/PlayObject.Base.cs:3349-3385` |
| **N2**：`AddWarGuild` 在 `GuildWarList` 里找到目标时 `warGuild = GuildWarList[i]`（record struct ⇒ **副本**），随后对副本写 `WarTick/WarTime` 只改局部变量；接着 `if (warGuild.WarTime > 0)`（副本刚被写 ⇒ 恒真）**追加一条重复条目**并发「战争开始(三个小时)」；**没找到**时 `warGuild` 保持 `default`（`WarTime=0`）⇒ 第二道门不进 ⇒ **不建战表**，返回 `default` | `src/M2Server/Guild/GuildInfo.cs:1020-1056` |
| 两条文案写死「三个小时」：「***{名}行会战争将持续三个小时。」（找到支）与「***{名}行会战争开始(三个小时)」（新建支） | `src/M2Server/Guild/GuildInfo.cs:1035` / `:1048` |
| 读档 case 2 用 `s20` 取 `WarTime`，而 `s20` 全函数只在 case 3（联盟段）赋值、初值空串、战段在前 ⇒ **从服务端自己写出的文件读回 `WarTime` 恒 0**（`WarTick` 读成本刻） | `src/M2Server/Guild/GuildInfo.cs:209-346`（case 2 / case 3 / `s20` 初值） |
| 到期：`GuildManager.Run` 每 tick 判 `(now - WarTick) > WarTime` ⇒ `EndGuildWar`（文案 `***{名}行会战争结束`）+ 移除 + `UpdateGuildFile` | `src/M2Server/Guild/GuildManager.cs:145-167`；`src/M2Server/Guild/GuildInfo.cs:1058-1061` |
| 战时长：代码缺省 `3*60*60*1000 = 10800000`（3h，注释亦为 10800000）；部署件 `E:/MirServer/M2GameSvr/Server.conf` 的 `[Setup] GuildWarTime=7200000`（2h）⇒ **文案（三个小时）与部署配置（2h）不一致**（E2） | `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1447`；`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:347` |
| type=1 派发缺口：`ActorMgr.Get<T>` 是 `(T)actor` 硬转；`GuildOfficial : NormNpc`（非 `IMerchant`）⇒ `FindMerchant` 抛 `InvalidCastException`；`?? FindNpc` 第二臂永不执行；异常被 `PlayObject.Run` 的 catch 吞掉 ⇒ 点击与对话框选择**两条入口都零帧** | `src/Modules/SystemModule/ActorManager.cs:58-61`；`src/GameSrv/Npc/GuildOfficial.cs:14`；`src/M2Server/Player/PlayObject.Base.cs:674-694`；`src/M2Server/Player/PlayObject.Operate.cs:114-128`；`src/M2Server/Player/PlayObject.Message.cs:392-400` |
| `Npcs.txt` 的 `type` 决定类：`0` Merchant / `1` GuildOfficial / `2` CastleOfficial ⇒ 部署「比奇国王」是 type=1 | `src/GameSrv/DB/LocalDB.cs:688-698` |
| 部署 `Envir/Npc_def/比奇国王-0122.txt` 的 `[@main]` 含 `<申请行会战争./@guildwar>`（GBK 编码）；客户端点击后线上标签为 `@@guildwar` | `src/Modules/SystemModule/Const/ScriptFlagConst.cs:69` |

## 2. 裁定与语义（总监已定，不再自选）

1. **D3=A 刷新**（重复宣战）：找到既有战表项 ⇒ **写回该项** `WarTick=now`、`WarTime=cfg`，只发
   「***{名}行会战争将持续三个小时。」一条，**不新增条目**；没找到 ⇒ 新建一条并发「战争开始(三个小时)」。
   **接受的副作用**：交战中重复宣战会照收 `GuildWarPrice` 把战争续满（战争可无限延长）——这是刷新的直接
   结果，卡面写明、不再加门。
2. **D4=A 时长/文案**：本卡运行的时长 = 部署 `GuildWarTime`（2h），两条消息**保留原文「三个小时」**
   （不动态生成、不中性化）。文案与实测时长不一致按已知事实 E2 单列登记；窗口判据按 **2h 到期**。
3. **type=1 派发**：只能修派发。意图臂下 `npc_type=1` 在查找结果处直接放行
   （点击 → `NormNpc.Click`；对话框选择 → `GuildOfficial` 派发）；字面臂保持 T-140 零帧。
   脚本 drain 路径（`run_script_process_request` 的区 k 装载）仍零帧（缺 guild 状态句柄，登记为残余）。

## 3. 改动

| 面 | 改动 |
| --- | --- |
| `mir2-rs/crates/shared/src/guild_war_intent.rs`（新增） | `GuildWarIntent { Literal(默认), Intent }`；`MIR2_GUILD_WAR_INTENT` 恰等于 `intent` 才开臂；`install_from_env` 启动读一次、`current()` 只读结果；4 条单测钉键名/大小写/回落/默认 |
| `mir2-rs/crates/world-bevy/src/guild.rs` | `GuildConfig.guild_war_intent: bool`（默认 false）；`GuildState::add_war_guild_intent`（B1：找到⇒写回刷新、没找到⇒新建，各一条消息）；`GuildManager::request_guild_war_intent`（B3 门序：目标→掌门→0 区→目标→金币→扣钱→双向 `add_war_guild_intent`→`SS_207`×2） |
| `mir2-rs/crates/data/src/guild.rs` | `parse_guild_file_war_intent`（B2：战段 `+{名} {剩余毫秒}` 读回 `WarTime`）；`GuildStore::load_guild_war_intent` / `load_guild_info_war_intent`；字面 API 原样保留 |
| `mir2-rs/bins/game-svr/src/lib.rs` | 启动安装开关并落 `GuildConfig.guild_war_intent`；`guild_runtime::startup` 增 `war_intent` 参数选读档臂；`dlgselect_route_for` / `handle_click_npc_cmd` 增意图参数（字面臂传 false）；`ScriptProcessEnv.war_intent` |
| `mir2-rs/bins/game-svr/src/guild_official.rs` | `war_select` 意图分支：走 `request_guild_war_intent`；B3 下只有全部门过才扣钱/发 653；`intent_gate_ok` 时双方会都当场落盘；字面臂原链逐字节不变 |

## 4. 判据与牙

意图臂：

| 用例 | 断言 |
| --- | --- |
| `mir2_shared` `guild_war_intent::tests::*`（4） | 恰等 `intent`；键名全大写；默认字面臂 |
| `guild::tests::add_war_guild_intent_first_creates_single_entry` | 未在战 ⇒ 建 1 条、`WarTick=now`、`WarTime=cfg`、「开始」文案 |
| `guild::tests::add_war_guild_intent_repeat_refreshes_same_entry` | 已在战 ⇒ 仍 1 条、列表项被**写回**、「持续」文案、无「开始」 |
| `guild::tests::request_guild_war_intent_first_declaration_creates_both_and_ss207` | 双方各 1 条；两条 104 文案逐字；`SS_207`×2；`gold_spent=price` |
| `guild::tests::request_guild_war_intent_repeat_refreshes_both_sides_single_entry` | 二次宣战双方仍各 1 条、`WarTick` 刷新、「持续」×2、照收 3 万 |
| `guild::tests::request_guild_war_intent_non_master_pays_nothing` / `_no_guild_...` / `_non_zero_server_...` / `_target_missing_...` / `_insufficient_gold_...`（5） | 对应红字；`gold_spent == 0`（B3，与字面臂「白扣」相反） |
| `guild::tests::request_guild_war_intent_then_run_expires_single_entry` | 到期两面各一条 `***{名}行会战争结束` + 移除 + 置脏 |
| `data::tests::war_intent_arm_reads_remaining_ms` / `_round_trips_remaining`（2） | 字面臂恒 0；意图臂读回 123456 / 30000 |
| `guild_official_war_intent_first_declare_then_refresh_single_entry`（宿主，部署 NPC 标签入口） | 首次：帧序 `[653, 42×2, 104]`、本金 10 万 ⇒ 7 万、双方各 1 条、两侧文件当场重写；重复：`[653, 42×2, 104]` 但文案为「将持续」、双方仍各 1 条 |
| `guild_official_war_intent_gates_pay_nothing`（宿主） | 非掌门 / 非 0 区 / 目标不存在：各一条红字 100、金币不变、无战表写入 |
| `dlgselect_route_type1_intent_arm_reaches_guild_official` | 意图臂 type=1 ⇒ `GuildOfficial`；字面臂 ⇒ `NotMerchant`；type=0 仍 `Shop`、缺失仍 `Absent` |
| `click_npc_type1_intent_arm_opens_dialog` | 字面臂 `false` + 零帧；意图臂 `true` + 643 说词 |

字面臂不动：`guild_official_war_declares_and_writes_war_table`（N2 两副本 + 104 双文案）、
`guild_official_war_failures_and_gold_quirk`（T-54 三白扣向量）、`merchant_dlgselect_type1_target_routes_zero_frame`
（T-140 零帧）、world-bevy 的 `request_guild_war_non_master_still_pays_gold` / `_no_guild_...` /
`_non_zero_server_...`、`add_war_guild_n2_*` 全部原样通过。

**变异实测（红 rc=101 → sha256 逐字节还原 → 复绿 rc=0）**：

| 变异 | 红掉的用例 |
| --- | --- |
| M1 删 `add_war_guild_intent` 刷新态的 `war_tick/war_time` 写回 | `add_war_guild_intent_repeat_refreshes_same_entry` |
| M2 刷新支再 push 一条副本（复原 N2 追加） | 同上（战表条数断言） |
| M3 意图臂非掌门返回 `gold_spent = req.war_price`（复原 N6 白扣） | `request_guild_war_intent_non_master_pays_nothing` |
| M4 意图臂「开始」文案改「两小时」 | 宿主 `guild_official_war_intent_first_declare_then_refresh_single_entry`（端到端帧文案牙） |
| M5 意图臂读档 `war_time = 0`（复原 s20 缺陷） | `war_intent_arm_reads_remaining_ms` + `war_intent_arm_round_trips_remaining` |
| M6 route 意图分支改 `if false` | `dlgselect_route_type1_intent_arm_reaches_guild_official` |
| M7 click 意图门 `war_intent` 改 `false` | `click_npc_type1_intent_arm_opens_dialog` |

每条还原后与该文件改前字节 sha256 相同（`crates/world-bevy/src/guild.rs` =
`a9c98c027d4fc9013ace30c0ac4d91a603668e57a2f37e85d542f27ebbcebce6`；其余三文件逐条 `sha_equal=yes`），
还原后同一过滤器复跑全绿。

## 5. 门禁

| 门 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | **rc=0**（全仓；另对本卡 8 个改动文件单独 `rustfmt --check` rc=0） |
| `cargo clippy` | **定向 rc=0**：`-p mir2-shared -p mir2-data -p mir2-world-bevy -p game-svr --all-targets -- -D warnings`（34s）；全 workspace 版交总监 8 门 |
| `cargo test -p game-svr --lib` | **定向过滤器全绿**：`guild_official_war` 4 / `guild_runtime::tests` 43 / `merchant_dlgselect` 5 / `dlgselect_route_type1` 1 / `click_npc_type1_intent_arm` 1 / `dlgselect_zero_frame_arms` 1（全量未跑，避免与总监门争用；总监统一门） |
| `cargo test --workspace` | 未跑（同上；总监统一门） |
| `cargo run -p msgcodegen -- --check` | **rc=0**（604 条常量） |
| 散文锚（`--paths docs/issues/openmir2-guild-war-intent.md`） | **rc=0**：`检查 16 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0`，`RESULT: GREEN`；whitelist 单跑 GREEN（新增行无 path:line 锚） |
| `t_reservation_gate check` | **rc=0**：`rows=316 / whitelist=315 / live=106 / landed=210 / malformed=0 / wl_dups=0 / max=T-334` |

## 6. 范围外

- **R 级窗口面未跑**：真机 `@@guildwar` 全链帧序（653/104/42/SS_207）、2h 到期、跨重启剩余、影子 `GuildBase` 双栈对拍、文案「三个小时」与 2h 实测不一致的可见性。窗口命令/场景在实现卡给，不在设计件写死。
- **脚本 drain 路径（区 k）**：`run_script_process_request` 的 type=1 `CM_MERCHANTDLGSELECT` 仍零帧（该 seam 没搬 `guilds`/`guild_store`），登记为残余；玩家点击走的 1011 / 点击入口已修。
- **D1 未做**：`@允许联盟` 等命令入口不属本卡；A05/A07 权限面未动。
- 字面臂不动任何现有行为；`MIR2_GUILD_INTENT` 与 `MIR2_ORACLE_DEFECTS` 未触碰。

## 7. 收尾

- 分支 `card/guild-war-intent` @ `.worktrees/guild-war-intent`；交付 needs-review，不自并。
- T-334 预约行首笔提交，whitelist 登记行随实现同批。
