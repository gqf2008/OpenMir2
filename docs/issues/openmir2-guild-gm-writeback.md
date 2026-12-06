# 卡：行会族 S1 —— `guild-gm-writeback`（`@加入门派` / `@禁止行会信息` 的会话落地）

> **卡**：`openmir2-guild-gm-writeback`（S1；作者 `openmir2-47`，总监 `opc-fb` 派工 2026-12-06）
> **判级**：**L**（权限 0 下玩家不可达；构造级用例可全覆盖；无真机窗口）
> **基线**：`walgit/master` = `091a4893a`（2026-12-06 切出）。设计件：`docs/issues/openmir2-guild-batch-design.md`（`e925b0afc`）。
> **依赖（已满足）**：A12 GM 权限登录回填已入 master（merge `586d10abe`，`cf610db79` 是祖先）。
> A12 让 GM 经 AdminList 到 perm 10 ⇒ `@加入门派`/`@禁止行会信息` 对 GM 真可达；本卡把它们的
> **写入**补到生产读点。权限 0 的普通玩家路径本轮**不做**（D1：不改 `PerMissionMin`）。

## 0. 一句话

oracle 的命令体翻的是**同一个** `PlayObject` 字段（`src/Modules/GameCommand/Commands/LetGuildCommand.cs:12` / `src/Modules/GameCommand/Commands/BanGuildChatCommand.cs`），
消费侧直接读它；本仓的消费侧读的是 `SessionGround.guild` 缓存（1038 门 `guild_cmd::Ctx::allow_guild`、
行会聊天门 `sg.guild.ban_guild_chat`）⇒ 命令体翻 `GmSession` 镜像后**从不落地**。
本卡按仓库既有的 `pending_*` 收口法补一跳：命令体装一次性标记，宿主在
`apply_pending_gm_guild_commands` 里把镜像写进会话缓存。**不新增可达入口、不改默认值、不改门。**

## 1. 改动（文件 / 符号）

| 面 | 改动 |
| --- | --- |
| `bins/game-svr/src/gmcmd.rs` | `GmSession` 新增 `pending_allow_guild` / `pending_ban_guild_chat`（一次性；`execute` 入口清空）；`let_guild` / `ban_guild_chat` 翻转镜像后置位；族 T 段头补消费点现状（`AllowDeal` 仍不落地、`BanShout` 直读镜像） |
| `bins/game-svr/src/lib.rs` | `apply_pending_gm_guild_commands` 开头按标记把 `sg.gm.allow_guild` / `sg.gm.ban_guild_chat` 写进 `sg.guild`（纯会话写，不依赖在线表/帧）；标记复位 |
| `bins/game-svr/src/guild_cmd.rs` | 模块头两行过时说明订正（原「本仓未接 ⇒ 恒 false」改为「命令已接、S1 落地；权限 0 仍恒 false」） |

收口覆盖面：客户端 `CM_SAY` 的 `@` 支（`gm_drain_gate` 内的 `apply_pending_gm_guild_commands`）与
脚本 `GMEXECUTE` / admin 通道共用的 `command_event_tail_gm_drain` → `drain_script_gm_pendings`
（第 ⑩ 步同一函数）。两条路径都落地；`pending_*` 一次性（`execute` 入口清空）保证被权限门挡下的
命令与下一条命令不会顺带落地。

## 2. 行为等价（为什么这是等价修复，不是反向偏差）

- oracle：`AllowGuild` 是 `PlayObject` 自身字段，命令改它、加人门读它，**同一个对象**。
- 本仓：镜像（`GmSession`）+ 缓存（`GuildSession`）两处；S1 前只有镜像被改 ⇒ 抬权执行命令后
  「绿字了但加人仍 758/5」，与 oracle 在可达域内**不等价**。S1 把缓存同步到镜像 ⇒ 等价。
- 默认行为不变：现网 `Permission` 0 ⇒ 命令停在 `权限不够!!!`、不装标记 ⇒ 两字段与今日完全一致
  （用例 `gm_let_guild_permission_zero_keeps_add_member_at_758_5` 钉住）。
- 不持久化：oracle 两字段都不落库（`src/M2Server/Player/PlayObject.cs:903`（AllowGuild）与 `src/M2Server/Player/PlayObject.cs:1007`（BanGuildChat）的 ctor；`src/GameSrv/Word/WorldServer.cs` 的落库面只碰
  `AllowGuildReCall`）⇒ 重登回缺省 false / true；`guild_cmd::materialize` 用 `GuildSession::default()`
  的 `..` 展开，天然满足；用例断言。

## 3. 用例与牙（全部红过）

| 用例 | 断言 | 变异（已实测红） |
| --- | --- | --- |
| `gmcmd::tests::guild_toggles_set_one_shot_landing_flags` | 两条 toggle 各装标记 + 绿字逐字节；下一条命令清旧标记；perm 0 被挡 ⇒ 零翻转零标记 | 删 `sess.pending_allow_guild = true;` ⇒ 该用例红 |
| `zone_command_tests::gm_let_guild_lands_then_1038_succeeds` | perm 10 执行 `@加入门派` → 落地 → 1038 生产读点看到 ⇒ 掌门 757、目标 750 → 42 → 100、名册/会话/落盘写入；重登回 false/true | 删 `apply_pending_gm_guild_commands` 落地块 ⇒ 红（「落地必须写进 1038 读的会话字段」）；删 setter ⇒ 红（`must be true`） |
| `zone_command_tests::gm_let_guild_permission_zero_keeps_add_member_at_758_5` | perm 0 ⇒ 恰一条 `权限不够!!!`、不翻不装；误调落地也是 no-op；1038 仍 `758/5`、不进名册 | 与上两条同源（默认行为不变是同一机制的负向断言） |
| `zone_command_tests::gm_ban_guild_chat_lands_and_mutes_104` | 缺省 A/B 各收一条 104；A 执行 `@禁止行会信息` + 落地 ⇒ A 断流、仅说话者 B 收 1 条；重登回 true | 删 `sess.pending_ban_guild_chat = true;` ⇒ 红（A 仍收 104） |

牙的实测失败点（原文摘录）：删落地块 ⇒ `panicked at ...: 落地必须写进 1038 读的会话字段`；
删 `pending_allow_guild` 置位 ⇒ `must be true` 与 `zone_command_tests` 用例各一红；
删 `pending_ban_guild_chat` 置位 ⇒ `A 断流；仅说话者 B 自己收 104` 断言红。改回后四条全绿。

## 4. 门禁

| 门 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check` | rc=0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | rc=0 |
| `cargo test --workspace -j 4` | **未过（未跑完）**：后台运行到编译阶段被系统以「内存不足」杀死（`killed`，非测试失败），按后台任务约束未自行重启；见 §4.1 |
| `cargo run -p msgcodegen -- --check` | rc=0（604 条常量） |
| 散文锚门 `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base 091a4893a` | 见 §4.2 |
| 白名单锚门 / T 预约 | 无白名单改动、未加 T 号（等价修复，不产生反向偏差） |

### 4.1 workspace 全量

**未完成**：`cargo test --workspace -j 4` 在后台运行，日志停在依赖编译阶段（未见任何 `test result` 行），
随后被 Claude Code 以「系统内存不足」杀掉（任务状态 `killed`，**不是测试失败**）。按后台任务约束
（内存不足时不得自行重启）未重跑。已完成的证据面：4 条新用例全绿（见 §3）、`cargo fmt --check` rc=0、
`cargo clippy --workspace --all-targets -D warnings` rc=0、`msgcodegen --check` rc=0。
**workspace 全量这一门需在内存恢复后由用户/总监授权重跑**；本卡按 L 级交件，但把该门列为未过。

### 4.2 散文锚

`python -I -B tools/hygiene/docs_anchor_gate.py --prose --base 091a4893a --paths docs/issues/openmir2-guild-gm-writeback.md`
→ **rc=0**，原文：`prose-anchor gate：检查 3 / 悬空 0 / 越界 0 / 符号缺失 0 / 高churn 0` / `RESULT: GREEN`。
（初版卡面的 oracle 命令文件锚写成裸文件名（无 `src/...` 前缀）被同一门判
`PROSE_ANCHOR_PATH_MISSING` 红；已全部改为相对仓库根全路径：`src/Modules/GameCommand/Commands/LetGuildCommand.cs:12`、
`src/Modules/GameCommand/Commands/BanGuildChatCommand.cs`、`src/M2Server/Player/PlayObject.cs:903/1007`、
`src/GameSrv/Word/WorldServer.cs`。）
白名单侧：`python -I -B tools/whitelist/t_reservation_gate.py check` → rc=0
（`rows=310 whitelist=310 live=102 landed=208`，本卡未加 T 号、未改白名单）。

## 5. 范围外 / 已知限制

- **不做** G3（`@联盟`/`@取消联盟` 会长支，T-263 收口 = S2）、G4（联盟模型，S3）、`@交易`（`AllowDeal`）
  的会话落地——同族但不在 S1 派工内；`AllowDeal` 目前仍只翻镜像（交易门读 `trade::DealState`），
  已在族 T 段头如实写明。
- `@Login`/QManage 脚本里的 `GMEXECUTE` 不走命令事件尾 drain（既有面，所有 `pending_*` 同此），
  本轮不扩；部署语料无「加入门派」的 `GMEXECUTE`。
- 未跑真机窗口（L 级）；未改权限/契约。

## 6. 收尾

- 分支 `card/guild-gm-writeback`（worktree `.worktrees/guild-gm-writeback`）；不合并、不自行 approve。
- 清理：仅本卡临时文件（无）；测试临时目录由用例自清。
