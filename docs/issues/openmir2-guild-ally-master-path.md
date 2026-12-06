# 卡：行会族 S2 —— `guild-ally-master-path`（`@联盟` / `@取消联盟` 会长支收口）

> **卡**：`openmir2-guild-ally-master-path`（S2；作者 `openmir2-47`，总监 `opc-fb` 派工 2026-12-06）
> **判级**：**L**（命令入口 perm 10；缺省权限 0 不可达；构造级用例可全覆盖）
> **基线**：`walgit/master` = `6d5698cc0`；设计件 `docs/issues/openmir2-guild-batch-design.md`（`e925b0afc`）§4.2 B4 与 §5.2。
> **依赖**：S1 `openmir2-guild-gm-writeback` 已入 master；S3 `openmir2-guild-ally-model-write`（`cdb7bae8e`，T-328）已在树。

## 0. 一句话

T-263：`@联盟` / `@取消联盟` 的会长支在 oracle 会进 `ClientGuildAlly` / `ClientGuildBreakAlly`
（`src/M2Server/Player/PlayObject.Operate.cs:1465-1523` / `:1525-1560`），本仓此前只留 `log_note`。
S2 把命令体改成一次性 `pending_ally` / `pending_break_ally`，宿主复用 **CM 1044/1045 的同一份
会话层实现**（`guild_cmd::handle_guild_cmd`）出帧 ⇒ 会长支帧面与客户端路径逐字节同形，note 消失。

## 1. 改动

| 面 | 改动 |
| --- | --- |
| `mir2-rs/bins/game-svr/src/gmcmd.rs` | `GmSession` 新增 `pending_ally: bool` / `pending_break_ally: Option<String>`（`execute` 入口清空）；`auth` 会长支置位（入口判定 `src/Modules/GameCommand/Commands/AuthCommand.cs:14` 不变）、`auth_cancel` 会长支取 `@params[0]`（`src/Modules/GameCommand/Commands/AuthCancelCommand.cs:18-21`）；两处会长支的 `log_note` 移除；新增 `silent_hit()`（命中且命令体零帧） |
| `mir2-rs/bins/game-svr/src/lib.rs` | `apply_pending_gm_guild_commands` 在会话借用块里取出两个标记；有标记时按 `CM_GUILDALLY` / `CM_GUILDBREAKALLY` 调 `guild_cmd::handle_guild_cmd`（`msg_cfg` 由 `GuildConfig` 构造，本臂不消费 104 前缀），`SS_207` 事件只记日志。**帧构造只有 `guild_cmd::handle_guild_cmd` 一处，GM 臂无第二份逻辑** |
| `mir2-rs/tests/parity/whitelist.md` / `T-RESERVATIONS.md` | T-263 收口注记；预约表状态 `在用` → `已落地`（不新取 T 号） |

两处生产 call site（符号锚，高 churn 文件不写行号）：
`mir2-rs/bins/game-svr/src/lib.rs::run_guild_command`（CM 1044/1045 共用装配点，1 次调用）
与 `mir2-rs/bins/game-svr/src/lib.rs::apply_pending_gm_guild_commands`（GM 落地，1044/1045 各一次）。
锚卫 `guild_runtime::tests::g3_anchor_a4_production_wiring` 由「全局恰一处」改为**点名集合恰两处**
（第三处调用 ⇒ 红；删掉 GM 新点 ⇒ 红），并断言帧构造实现 `mir2-rs/bins/game-svr/src/guild_cmd.rs::handle_guild_cmd`
只有一份定义、GM 函数体内不得出现 `SM_GUILDMAKEALLY*` 手搓帧。

默认臂不变：`EnableAuthAlly` 生产恒 false（`src/M2Server/Guild/GuildInfo.cs:71/118`）⇒ `@联盟`
停在 `769/-4`（面前有会）/`769/-1`（无会/未回面）；`@取消联盟` 掌门 ⇒ `769/0`；`768`/`770` 与
`-2`/`-3` 仍不可达、不建模。`MIR2_ORACLE_DEFECTS` 未触碰。

## 2. 用例与牙（全部红过）

| 用例 | 断言 | 变异（已实测红） |
| --- | --- | --- |
| `guild_runtime::tests::g3_anchor_a4_production_wiring` | `handle_guild_cmd` 生产调用点 = 点名集合 `{run_guild_command × 1, apply_pending_gm_guild_commands × 2}`，帧构造定义恰一份 | 注释掉 GM 联盟调用 ⇒ 红（in_gm=1） |
| `gmcmd::tests::batch5a_guild_master_path_is_registered_not_silent` | 会长支 `@联盟`/`@取消联盟 测试会`：命中、零帧、**note 为空**；前者装 `pending_ally`，后者装 `pending_break_ally=@params[0]`；第二条清空第一条 | 删 `sess.pending_ally = true;` ⇒ 红 |
| `zone_command_tests::gm_ally_master_path_reuses_cm_frames` | 命令路径经宿主落地后，`769` 帧**逐字节**等于 CM 1044 / CM 1045 路径（默认臂：`-4` 与 `0`） | 把 apply 的联盟分支禁用 ⇒ 红（帧集合不等） |
| `gmcmd::tests::batch5a_noops_permission_gate_and_zero_frames` | perm 0 六条仍只回 `权限不够!!!`；非会长/空参仍零帧零消息 + note；**两段都断言 `pending_ally=false` 且 `pending_break_ally=None`**（默认臂零变化） | 把 `@联盟` 的会长判定改成恒真 ⇒ 红 |

## 3. 门禁

| 门 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | rc=0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | rc=0 |
| `cargo run -p msgcodegen -- --check` | rc=0（604 条常量） |
| `cargo test -p game-svr --lib` | rc=0，**2779 passed / 0 failed / 250 ignored**（2026-12-06 本机实跑；含锚卫 `g3_anchor_a4_production_wiring`） |
| `cargo test --workspace -j 4` | **环境失败（未跑）**：S1 时该命令被系统以内存不足杀死；按派工约定报「环境失败」，由总监统一门跑 |
| 散文锚（`--paths` 本卡） | rc=0，`检查 3 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0`，`RESULT: GREEN` |
| `t_reservation_gate check` | rc=0（rows=311 / whitelist=311 / landed=209） |

## 4. 范围外

- G4/联盟表逻辑不动（S3 已合）；成功支（`768`/`770`、`SS_207`、行会态改写）仍不可达，等 S5 意图臂。
- 未改权限/契约；未跑真机窗口（L 级）。
