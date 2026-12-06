# openmir2-guild-ally-model-write（S3：G4 联盟模型补写面 + 读档 `Add`）

- **状态**：实现已写，定向测试绿；待全量门（fmt / clippy / workspace test / msgcodegen）+ 总监门。
- **分级**：L（构造级；缺省玩家可见行为零变化）。
- **基线**：`091a4893a`（master，C0 合并后）。
- **分支 / worktree**：`card/guild-ally-model-write` @ `E:/Users/gxh/Documents/GitHub/OpenMir2/.worktrees/guild-ally-model`。
- **依据（原文先读）**：`docs/issues/openmir2-guild-batch-design.md` @ `e925b0afc`
  §1.4（联盟/断盟 oracle 事实）、§4.3 B2/B4、§5.2 的 `ally_model_add_and_reload` 行、§6.1 的 S3 行。

## 1. oracle 事实（本卡只碰模型层两处）

`GuildInfo.AllyGuild`（`src/M2Server/Guild/GuildInfo.cs:1007`）遍历 `GuildAllList` 去重后，
唯一的 `//GuildAllList.Add(guild);`（`src/M2Server/Guild/GuildInfo.cs:1016`）**被注释**，
末尾只 `SaveGuildInfoFile()`。读档 `LoadGuildFile` 的 case 3（`src/M2Server/Guild/GuildInfo.cs:295-309`）里
`//GuildAllList.Add(guild);`（`src/M2Server/Guild/GuildInfo.cs:305`）同样被注释 ⇒
**联盟表永不写入、永不读入**；`IsAllyGuild` / `DelAllyGuild` 遍历空表 ⇒ 恒 false / 无操作。

设计件把「G4 联盟模型补写面 + 读档 `Add`」定为 S3（接缝补写路线，§4.4 路线 1）：
只补模型面，**不动**任何入口门，缺省仍不可达。

## 2. 本卡范围（只动模型层）

| 文件 | 改动 |
| --- | --- |
| `crates/world-bevy/src/guild.rs` | `GuildState::ally_guild` 恢复 `Add`：`is_ally_guild` 命中直接 `return`，否则入 `allies`；不置 `bo_changed`/`dw_save_tick`（oracle `SaveGuildInfoFile` 不碰二者，锚 `src/M2Server/Guild/GuildInfo.cs:366-379`）。 |
| `crates/data/src/guild.rs` | `parse_guild_file` 的 case 3 恢复 `Add`，保留 oracle 的 `FindGuild(s1C) != null` 门（`guild_exists` 回调）；保存侧 `+<名>` 写法不变。 |

**不碰**：`bins/game-svr/src/gmcmd.rs` / `lib.rs`（S1 的 GM 接缝）、`guild_cmd.rs`（S2 的会话层）。
`GuildState.allies` 字段与 `to_record`/序列化的 `+名` 通路原本就在，本卡只补读/写两端。

## 3. 谁在什么条件下能触发 + 缺省仍不可达的证明

**触发面**：模型 API `GuildState::ally_guild(name)` 是公开函数，但——

1. **生产调用点 = 0**：在基线上 `git grep -n "\.ally_guild(" 091a4893a -- mir2-rs/bins mir2-rs/crates`
   ⇒ 除 `crates/world-bevy/src/guild.rs` 自身的定义与测试外，**无任何调用**。
2. **1044 联盟门恒关**：`CM_GUILDALLY` 的会话层在 `EnableAuthAlly` 门处直接置 `n8 = -4`
   后发 `769/-4`（`bins/game-svr/src/guild_cmd.rs` 的 `Ctx::ally`）；
   `EnableAuthAlly` 构造恒 `false`（`src/M2Server/Guild/GuildInfo.cs:71` / `src/M2Server/Guild/GuildInfo.cs:118`），唯一取反点
   `src/Modules/GameCommand/Commands/AuthallyCommand.cs:13` 整段被注释，GM `@允许联盟` 也是真 no-op（`gmcmd.rs` 已登记）。
3. **1045 断盟恒 `769/0`**：`Ctx::break_ally` 不读联盟表，直接发 `769/0`；
   且 oracle 下 `IsAllyGuild` 恒 false ⇒ 成功支（`770`）本就不可达。
4. **部署数据面**：`E:/MirServer/M2GameSvr/GuildBase/GuildList.txt` 为 0 字节（**0 个行会**）⇒
   读档路径在现网无输入；且 oracle 保存侧盟友表恒空（`Add` 被注释）⇒ oracle 写出的任何
   `<名>.txt` 都不会有联盟段 `+` 行。读档恢复只对「手工构造的 `+` 行」生效。

**结论**：默认玩家可见行为零变化；本卡只把将来 S-* 意图臂（S5）需要的模型面补齐。

## 4. 判据（K1–K5）

| # | 用例 | 断言 |
| --- | --- | --- |
| K1 | `guild::tests::ally_guild_registers_and_dedupes`（world-bevy） | 入表；重复调用去重；`del_ally_guild` 命中删/未命中 false |
| K2 | `guild::tests::ally_guild_reaches_record_body`（world-bevy） | `to_record().body.allies` 透传（落盘体的输入） |
| K3 | `guild::tests::allies_section_round_trips`（data） | 读档：存活会名入表、`FindGuild` 落空丢弃；保存侧写出 `+名`；序列化→解析自往返 |
| K4 | `guild::tests::f1_ally_ops_do_not_mark_dirty`（world-bevy，保持） | `ally_guild`/`del_ally_guild` 不置 `bo_changed`（oracle `SaveGuildInfoFile` 语义；事实锚 `src/M2Server/Guild/GuildInfo.cs:366-379`） |
| K5 | §3 四条不可达证据（grep / 门 / 断盟 / 部署数据） | 默认行为不变 |

## 5. 旧断言订正说明（缺陷态订正，不是迁就实现）

- `ally_guild_is_not_registered`（旧）断言「`Add` 被注释 ⇒ 联盟恒空」，钉的正是
  `src/M2Server/Guild/GuildInfo.cs:1016` 的注释态；
- `allies_section_is_discarded`（旧）断言「读档丢弃」，钉的是
  `src/M2Server/Guild/GuildInfo.cs:305` 的注释态。

设计件 §4.3 B2 与 §5.2 S3 行明确把这两处 `Add` 列为意图臂要恢复的点；本卡是
**缺陷态订正**，两条旧断言已改名重写并在用例注释里引用上述两行原文。

## 6. 牙（改坏必须红，红→绿记录）

- **牙 A**：把 `ally_guild` 改回空函数 ⇒ `ally_guild_registers_and_dedupes` 红
  （panic「意图臂：Add 入表」）、`ally_guild_reaches_record_body` 红
  （`left: []  right: ["友"]`）；复原后 3/3 绿。
- **牙 B**：把读档 case 3 改回丢弃 ⇒ `allies_section_round_trips` 红
  （`left: []  right: ["丙会"]`）；复原后 data 的 guild 用例 9/9 绿。
- 证据文件：`E:/UserTemp/attack-battle-state-evidence/s3-teeth-a.txt`、`s3-teeth-b.txt`
  （改坏输出），复原命令 `git checkout -- <file>` 后 `git status --porcelain` 为空。

## 7. 白名单登记

本卡对 oracle 字面（两处注释 `Add`）是**有意的意图臂偏离**，已按总监口径用
`tools/whitelist/next_t.py --card openmir2-guild-ally-model-write` 取号，登记为
**T-328**（`mir2-rs/tests/parity/whitelist.md` 新节，含两条牙与 §3 不可达证明；
设计件里的 `S-*` 只是概念名，本表实际编号为 `T-*` / `D-*`）。合并前由总监复核该行。

## 8. 提交与证据

- `a46e7cc22` feat(guild)：`ally_guild` 恢复 `Add` + K1/K2 + 旧断言订正。
- `e6db05826` feat(data)：读档 case 3 恢复 `Add` + K3 + 旧断言订正。
- `cb4d69348` style(guild)：fmt 折行（用例两处）。
- 本卡面提交：卡面 + `whitelist.md` A-14 锚行随 `gbk` 位移 678→685（`fcd54e9a7`）。
- `d09821ee1` / `146449aee` docs(whitelist)：T-328 登记行 + `T-RESERVATIONS.md` 预约行。
- 定向测试：`cargo test -p mir2-data --lib guild` = 9 passed / 0 failed；
  `cargo test -p mir2-world-bevy --lib guild` = 55 passed / 0 failed；
  `cargo test -p mir2-world-bevy --lib ally_guild` = 3 passed / 0 failed。
- 非编译门（本 head 已跑）：`cargo fmt --all -- --check` rc=0；
  `cargo run -p msgcodegen -- --check` rc=0；
  散文锚 `docs_anchor_gate.py --prose --base 091a4893a` rc=0（11 检查 / 0 悬空）；
  `whitelist_anchor_gate.py check` rc=0（705 ALL PASS）；
  `t_reservation_gate.py check` rc=0。
- 待编译窗口（向总监申请；S1 也在编译）：`cargo clippy --workspace --all-targets -- -D warnings`
  与 `cargo test --workspace`。
