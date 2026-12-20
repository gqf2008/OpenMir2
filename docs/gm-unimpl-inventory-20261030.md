# GM 命令 `Imp::Unimplemented` 74 条对 oracle 钉性盘点（2026-10-30）

> **计数订正**：同日族 P（密码锁门 7）、族 T（会话开关/骑马 7）、族 Q（查询/展示 10）与
> 族 X1（禁言名单 5）已落地，现存 `Imp::Unimplemented` = **45**——见 §7；§1–§6 保留盘点时点值。
>
> **后续注记（2026-12-20）**：本文是 2026-10-30 盘点快照（§1–§6 保留时点值；§7 记 74−65=9）。
> 现行 `gmcmd.rs` 185 条中 **176 条已接线、余 9 条**（`ClearItemMap`/`EndContest`/`ServerInfo`/`SetMapMode`/`showopen`/`showunit`/`Total`/`who`/`查看周围`），
> 9 条是 oracle 过权限门后恒零帧的已对齐项，仍落 `Imp::Unimplemented` 通用零帧臂（`log_note` 口径已改为「已对齐零帧」）；
> 表头/该臂注释已由 `openmir2-code-debt-stale-comments-2`（2026-12-20）订正。文首「现存 45」与 §1 的
> 「74 条全同 / `log_note` = GM 命令体未实现」均为历史时点，不改写；现行见 `gmcmd.rs` 注释、`docs/gm-implementation-report-20261031.md` §1 与表测试 176/9。

- 卡：`openmir2-gm-unimpl-inventory`（tier=L，worker=openmir2-dev-3，分支 `card/gm-unimpl-inventory-dev3`，基线 `walgit/master` `26f88f483`）。
- 写集：仅本文档。不改 `mir2-rs/**`、不实现任何命令、不动 `Command.conf`。
- oracle = C# 参照实现 `src/Modules/GameCommand/Commands/`（185 个命令类）；rust = `mir2-rs/bins/game-svr/src/gmcmd.rs` 的 `COMMANDS` 常量表（185 行）。

## 1. 口径与证据

- **提取**：对 `gmcmd.rs` 逐 `CommandDef` 块做括号配对解析（非跨块正则），得 186 个表项块、其中 `imp: Imp::Unimplemented` 恰 **74** 块、命令名互异（无重名）。已知样例清单（+-jy/+jy/-jy/ClearCopyItem/…/setunit）全覆盖。
- **rust 现状（74 条全同）**：`execute` 命中表项 → 权限门 → `Imp::Unimplemented` 臂 ⇒ 恒零帧、恒零消息，`log_note` = 「GM 命令体未实现」。参数串不参与派发（`params` 字段仅登记 oracle `Execute` 形参个数）。
  - **历史时点说明（2026-12-20）**：上面的「74 条全同 / `log_note` = GM 命令体未实现」是 2026-10-30 盘点时点；现行 185 条中 176 已接线、余 9 条已对齐零帧（见 `docs/gm-implementation-report-20261031.md` §1；本表/§7 其余历史值不改）。
- **判定口径**（按卡面三类）：
  - **缺口**：oracle `Execute` 过权限门后存在**可观察行为**（SysMsg / 状态写 / 下行帧 / 吞异常路径的帧差），rust 恒零帧 ⇒ 至少一条输入上有帧差；
  - **已对齐**：oracle 过权限门后**恒零帧**（体整段注释 / 空体 / 死分支 / 反射异常被吞），rust 零帧 = oracle 零帧；
  - **垃圾命令**：oracle 无对应注册类 —— 本轮 **0 条**（见 §3 证伪）。
- **名字 → oracle 类映射**：rust 表项名是部署 `Command.conf` 覆盖后的现网名；逐条映射沿用设计件 §4.3 全量表（`mir2-rs/tests/parity/m3/design-gm-commands-20261023.md`，185 行现网名/出厂名/权限/参数），并回源逐类核对 `[Command]` 名与命令体原文。
- **「已对齐」不是完工态**：沿用 `gmcmd.rs` 已有惯例（`ShowEffect` 族注释「oracle 命令体整段注释；此前这段是 `Imp::Unimplemented`，现在仍是零帧但已登记」）——后续落地时把表项从 `Imp::Unimplemented` 换成带 `log_note` 的 `no_frames`（登记文案）或真实现；本文档只钉性、不改表。

## 2. 结论摘要

| 类别 | 条数 | 说明 |
|---|---:|---|
| 真缺口 | **65** | oracle 有可观察行为，rust 恒零帧有帧差；按 9 族拆实现提案（§5，已在本线程逐族签 comment） |
| 已对齐 | **9** | oracle 恒零帧，rust 零帧即等价；落地时随所在族卡顺手换成 `no_frames` 登记 |
| 垃圾命令 | **0** | 卡面假设的「fdgfdg56 等 9 条垃圾」全部证伪，见 §3 |

## 3. 「垃圾命令」假设证伪

卡面样例里的 `fdgfdg56 / fdht7ed / gfh678dfg / ghjhg6 / hjhg556 / hjhgj67 / sadsa54 / sdasdert / s` 不是垃圾：它们都是 `Command.conf` `[Command]` 段设置的**混淆现网名**，各映射到一个真实 oracle 类并带完整权限门：

| 现网名 | oracle 类 | 类所在文件 |
|---|---|---|
| `fdgfdg56` | `LockCommand`（锁定密码） | `src/Modules/GameCommand/Commands/SetPassWordCommand.cs` |
| `fdht7ed` | `SearchMasterCommand`（查询师徒位置） | `src/Modules/GameCommand/Commands/SearchMasterCommand.cs` |
| `gfh678dfg` | `UnLockCommand`（解除密码） | `src/Modules/GameCommand/Commands/SetPassWordCommand.cs` |
| `ghjhg6` | `ChgpassWordCommand`（修改登录密码） | `src/Modules/GameCommand/Commands/SetPassWordCommand.cs` |
| `hjhg556` | `UnlockStorageCommand`（解除仓库密码） | `src/Modules/GameCommand/Commands/SetPassWordCommand.cs` |
| `hjhgj67` | `SetPassWordCommand`（设置登录密码） | `src/Modules/GameCommand/Commands/SetPassWordCommand.cs` |
| `sadsa54` | `UnPasswWordCommand`（解除登录密码） | `src/Modules/GameCommand/Commands/SetPassWordCommand.cs` |
| `sdasdert` | `SearchDearCommand`（查询配偶位置） | `src/Modules/GameCommand/Commands/SearchDearCommand.cs` |
| `s` | `MakeItemCommond`（造物 `Make`） | `src/Modules/GameCommand/Commands/MakeItemCommand.cs` |

这 9 条里除 `fdht7ed`/`sdasdert` 是完整查询实现、`s` 是带 RNG 的完整造物实现外，其余 6 条全部落在**密码锁门族**（部署 `PasswordLockSystem=0` ⇒ 命令体第一句恒回红字「游戏密码保护系统还没有启用!!!」，`MessageSettings.NoPasswordLockSystemMsg`）。

## 4. 主表（74 条）

oracle 状态缩写：**缺口·全实现** = 命令体整段活跃（含副作用）；**缺口·部分** = 校验/回执活跃、核心被注释（有帧差面）；**已对齐** = 过权限门后恒零帧。族号见 §5。

### 4.1 真缺口（65 条）

| 现网名 | oracle 符号 | oracle 状态 | 族 | 行为要点 / 必须照抄的怪癖 |
|---|---|---|---|---|
| `+-jy` | `DisableSendMsgListCommand.Execute`（`src/Modules/GameCommand/Commands/DisableSendMsgListCommand.cs`） | 缺口·部分 | X1 | 空列表红字「禁言列表为空!!!」；非空蓝字「禁言列表:」+ 循环体整段注释（不逐条列出） |
| `+jy` | `DisableSendMsgCommand.Execute`（`src/Modules/GameCommand/Commands/DisableSendMsgCommand.cs`） | 缺口·全实现 | X1 | 目标在线置 `FilterSendMsg`；无条件加 `DisableSendMsgList` + `SaveDisableSendMsgList()`；绿字「已加入禁言列表。」；缺名红字帮助 |
| `-jy` | `EnableSendMsgCommand.Execute`（`src/Modules/GameCommand/Commands/EnableSendMsgCommand.cs`） | 缺口·部分 | X1 | 循环体整段注释 ⇒ 恒红字「没有被禁言!!!」；缺名红字帮助 |
| `ClearCopyItem` | `ClearCopyItemCommand.Execute`（`src/Modules/GameCommand/Commands/ClearCopyItemCommand.cs`） | 缺口·全实现 | X2 | 背包/仓库去重删除；怪癖：内层删除写的是 `PlayerActor.ItemList`（调用者）而非目标 ⇒ 1:1 照抄；离线红字 |
| `ContestPoint` | `ContestPointCommand.Execute`（`src/Modules/GameCommand/Commands/ContestPointCommand.cs`） | 缺口·部分 | C | 行会不存在绿字「行会: X 不存在!!!」；存在 ⇒ 得分 SysMsg 被注释 ⇒ 静默；缺参/'?' 双红字 |
| `DelNpc` | `DelNpcCommand.Execute`（`src/Modules/GameCommand/Commands/DelNpcCommand.cs`） | 缺口·部分 | X2 | 删除循环整段注释 ⇒ 无论面对什么恒红字 `CommandHelp.GameCommandDelNpcMsg`（「命令使用方法不正确，必须与NPC面对面…」） |
| `DisableFilter` | `DisableFilterCommand.Execute`（`src/Modules/GameCommand/Commands/DisableFilterCommand.cs`） | 缺口·全实现 | T | 翻转全局 `FilterWord` + 绿字二选一 |
| `MemberFuncEx` | `MemberFunctionExCommand.Execute`（`src/Modules/GameCommand/Commands/MemberFunctionExCommand.cs`） | 缺口·全实现 | X2 | `FunctionNPC.GotoLable(player, "@Member")` 脚本跳线（宿主 NPC 接缝） |
| `IP` | `HumanLocalCommand.Execute`（`src/Modules/GameCommand/Commands/HumanLocalCommand.cs`） | 缺口·部分 | Q | 怪癖：判空写反成 `IsNullOrEmpty(s) \|\| !IsNullOrEmpty(s)` 恒真 ⇒ **恒**红字帮助（永不查在线） |
| `LotteryTicket` | `LotteryTicketCommandL.Execute`（`src/Modules/GameCommand/Commands/LotteryTicketCommand.cs`，类名带尾 L） | 缺口·全实现 | Q | 一条绿字：`GameCommandLotteryTicketMsg` 格式串 + 8 个彩票配置值 |
| `Map` | `MapInfoCommand.Execute`（`src/Modules/GameCommand/Commands/MapInfoCommand.cs`） | 缺口·部分 | Q | 怪癖：直取 `@params[2]` ⇒ 实参 <3 抛越界被吞 ⇒ 零帧；足参 ⇒ 取格子属性/对象数绿字或红字失败 |
| `MapInfo` | `ShowMapInfoCommand.Execute`（`src/Modules/GameCommand/Commands/ShowMapInfoCommand.cs`） | 缺口·全实现 | Q | 两条绿字：当前地图 `GameCommandMapInfoMsg` + 尺寸 `GameCommandMapInfoSizeMsg` |
| `Mission` | `MissionCommand.Execute`（`src/Modules/GameCommand/Commands/MissionCommand.cs`） | 缺口·全实现 | X2 | 写全局 `BoMission/MissionMap/MissionX/MissionY` + 绿字确认（MobPlace 的前置） |
| `MobCountwa` | `MobCountCommand.Execute`（`src/Modules/GameCommand/Commands/MobCountCommand.cs`） | 缺口·全实现 | Q | 地图不存在红字 `GameCommandMobCountMapNotFound`；否则绿字怪物数 |
| `HumanCountwa` | `HumanCountCommand.Execute`（`src/Modules/GameCommand/Commands/HumanCountCommand.cs`） | 缺口·全实现 | Q | 地图不存在红字；否则绿字玩家数（复用 `GameCommandMobCountMonsterCount` 文案） |
| `MobNpc` | `MobNpcCommand.Execute`（`src/Modules/GameCommand/Commands/MobNpcCommand.cs`） | 缺口·部分 | M | 缺参/'?' ⇒ 红字帮助（活跃面）；足参 ⇒ 建 NPC 体整段注释 ⇒ 静默 |
| `MobPlace` | `MobPlaceCommand.Execute`（`src/Modules/GameCommand/Commands/MobPlaceCommand.cs`） | 缺口·全实现 | M | 依赖全局 Mission 目标；未设双红字；按数量 `RegenMonsterByName` + 置 Mission 标记；绿字集中确认 |
| `OffHorse` | `TakeOffHorseCommand.Execute`（`src/Modules/GameCommand/Commands/TakeOffHorseCommand.cs`） | 缺口·全实现 | T | 未骑马静默；骑马 ⇒ `OnHorse=false` + `FeatureChanged()` 外观帧 |
| `OnHorse` | `TakeOnHorseCommand.Execute`（`src/Modules/GameCommand/Commands/TakeOnHorseCommand.cs`） | 缺口·全实现 | T | `HorseType=0` 红字「骑马必须先戴上马牌!!!」；上马 + 外观帧 + `FunctionNPC.GotoLable("@OnHorse")`（宿主接缝，FunctionNPC 为空时 NRE 被吞） |
| `PasswordLock` | `PasswordLockCommand.Execute`（`src/Modules/GameCommand/Commands/PasswordLockCommand.cs`） | 缺口·部分 | P | 部署 `PasswordLockSystem=0` ⇒ 第一句恒红字「游戏密码保护系统还没有启用!!!」（`NoPasswordLockSystemMsg`）；启用分支（RM_PASSWORD 状态机）现网不可达 |
| `ReCallMobEx` | `ReCallMobExCommand.Execute`（`src/Modules/GameCommand/Commands/ReCallMobExCommand.cs`） | 缺口·全实现 | M | 怪癖：`params[1..3]` 的取参守卫全写成 `Length > 0` ⇒ 缺参越界被吞 ⇒ 零帧；足参 ⇒ `RegenMonsterByName` 召宝宝 + `SlaveExpLevel=1` + 名字颜色 |
| `Reconnection` | `ReconnectionCommand.Execute`（`src/Modules/GameCommand/Commands/ReconnectionCommand.cs`） | 缺口·全实现 | X2 | 体首 `Permission < 10` 静默 return（外门已 10 ⇒ 死分支照抄）；'?' 蓝字说明；缺参红字帮助；足参发 `RM_RECONNECTION` |
| `s` | `MakeItemCommond.Execute`（`src/Modules/GameCommand/Commands/MakeItemCommand.cs`） | 缺口·全实现 | M | 造物：perm<PermissionMax 四门（允许表/攻城区/安全区/数量=1）；`Random(MakeRandomAddValue)` **抽数调用在**（升级逻辑注释）；高价物 perm<5 且非 TestServer 拒；`SendAddItem` 背包帧；名字不存在红字 |
| `SabukWallGold` | `ShowSbkGoldCommand.Execute`（`src/Modules/GameCommand/Commands/ShowSbkGoldCommand.cs`） | 缺口·全实现 | C | 无参列全部城堡金库绿字；有参改 `TotalGold`（'=' 设值/'-' 恒减 1/'+' 加值）；怪癖：`char ctr = sCtr[1]` ⇒ 第二参长度 <2 抛越界被吞 ⇒ 零帧 |
| `sadsa54` | `UnPasswWordCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·部分 | P | 同密码锁门：部署恒红字「游戏密码保护系统还没有启用!!!」 |
| `sdasdert` | `SearchDearCommand.Execute`（`src/Modules/GameCommand/Commands/SearchDearCommand.cs`） | 缺口·全实现 | X2 | 配偶定位：未结婚红字/离线按性别红字/在线互发定位绿字（含给对方两条） |
| `fdht7ed` | `SearchMasterCommand.Execute`（`src/Modules/GameCommand/Commands/SearchMasterCommand.cs`） | 缺口·全实现 | X2 | 师徒定位：为师遍历 `MasterList` 互发，为徒查 `MasterHuman`；无师徒红字 |
| `setflag` | `SetFlagCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·全实现 | F | 怪癖：`SetQuestFlagStatus` 写在**调用者**身上（非 targetObject）；对 target 回绿字 `[n]=ON/OFF`；target 不在线 ⇒ 对 null 调 SysMsg 抛 NRE 被吞 ⇒ 零帧 |
| `setopen` | `SetOpenCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·全实现 | F | 同 setflag（写 `QuestUnitOpenStatus`，同样写调用者） |
| `setunit` | `SetUnitCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·全实现 | F | 同 setflag（写 `QuestUnitStatus`，同样写调用者） |
| `showflag` | `ShowHumanFlagCommand.Execute`（`src/Modules/GameCommand/Commands/ShowHumanFlagCommand.cs`） | 缺口·全实现 | Q | 查目标任务标志红/绿回执；离线红字 |
| `ShowMapMode` | `ShowMapModeCommand.Execute`（`src/Modules/GameCommand/Commands/ShowMapModeCommand.cs`） | 缺口·全实现 | Q | 地图不存在红字「X 不存在!!!」；否则蓝字「地图模式: …」（`GetEnvirInfo`） |
| `Showuseiteminfo` | `ShowUseItemInfoCommand.Execute`（`src/Modules/GameCommand/Commands/ShowUseItemInfoCommand.cs`） | 缺口·全实现 | Q | 怪癖：判空用 `sHumanName[1]` ⇒ 单字符名越界被吞 ⇒ 零帧；逐穿戴位蓝字——格式串是 `%s[%s]IDX[%d]…`，.NET `string.Format` 无 `{n}` 占位 ⇒ **原样字面输出** |
| `StartContest` | `StartContestCommand.Execute`（`src/Modules/GameCommand/Commands/StartContestCommand.cs`） | 缺口·全实现 | C | `Fight3Zone` 门红字；红/绿 SysMsg 各一 + 两次 `CryCry` 广播；范围内玩家 `FightZoneDieCount=0`；怪癖：`!ObMode \|\| !AdminMode`（或而非与）照抄；行会聚合 add 被注释 |
| `vv杀死` | `KillCommand.Execute`（`src/Modules/GameCommand/Commands/KillCommand.cs`） | 缺口·全实现 | X2 | 带名 ⇒ 目标 `Die()`（真杀死）；无名 ⇒ 面对面目标 `Die()`；查无此人/未面对面红字 |
| `VV给予权限` | `SetPermissionCommand.Execute`（`src/Modules/GameCommand/Commands/SetPermissionCommand.cs`） | 缺口·全实现 | X2 | 校验 0-10 + 在线 ⇒ 写目标运行时 `Permission`（L3 唯一运行时写点之一）+ 红字回执；`ShowMakeItemMsg` 开时记日志 |
| `交易` | `LetTradeCommand.Execute`（`src/Modules/GameCommand/Commands/LetTradeCommand.cs`） | 缺口·全实现 | T | 翻转 `AllowDeal` + 绿字 `[允许交易]`/`[禁止交易]` |
| `信息` | `HumanInfoCommand.Execute`（`src/Modules/GameCommand/Commands/HumanInfoCommand.cs`） | 缺口·部分 | Q | 校验红字 + 离线红字活跃；目标在线 ⇒ `GetBaseObjectInfo` SysMsg 被注释 ⇒ 静默 |
| `停止叛变` | `SpirtStopCommand.Execute`（`src/Modules/GameCommand/Commands/SpirtStopCommand.cs`） | 缺口·全实现 | X2 | 全局 `SpiritMutinyTick=0` + 绿字「祈祷叛变已停止。」 |
| `允许天地合一` | `AllowGroupReCallCommand.Execute`（`src/Modules/GameCommand/Commands/AllowGroupReCallCommand.cs`） | 缺口·全实现 | W | 翻转 `AllowGroupReCall`（**入库**列 `characters.AllowGroupReCall`，载入/存回见设计件 §4.1.5）+ 绿字 |
| `创建行会` | `AddGuildCommand.Execute`（`src/Modules/GameCommand/Commands/AddGuildCommand.cs`） | 缺口·全实现 | W | `ServerIndex≠0` 红字；掌门在线且无行会 ⇒ `GuildMgr.AddGuild` + `SS_205` 跨服通知 + 绿字；掌门身上的行会刷新段被注释 |
| `删除技能` | `DelSkillCommand.Execute`（`src/Modules/GameCommand/Commands/DelSkillCommand.cs`） | 缺口·全实现 | X2 | `All` 删全部（不发帧）；按名删 ⇒ `SendDelMagic` + 双方绿字 + `RecalcAbilitys` |
| `删除行会` | `DelGuildCommand.Execute`（`src/Modules/GameCommand/Commands/DelGuildCommand.cs`） | 缺口·全实现 | W | `ServerIndex≠0` 红字；`GuildMgr.DelGuild` 成功发 `SS_206`，失败红字「没找到…」 |
| `加入门派` | `LetGuildCommand.Execute`（`src/Modules/GameCommand/Commands/LetGuildCommand.cs`） | 缺口·全实现 | T | 翻转 `AllowGuild` + 绿字 `[允许加入行会]`/`[禁止加入行会]` |
| `复活` | `ReAliveCommand.Execute`（`src/Modules/GameCommand/Commands/ReAliveCommand.cs`） | 缺口·全实现 | X2 | 目标 `ReAlive()` + `HP=MaxHP` + `RM_ABILITY` 帧 + 双绿字；离线红字 |
| `开始攻城` | `ForcedWallconquestWarCommand.Execute`（`src/Modules/GameCommand/Commands/ForcedWallconquestWarCommand.cs`） | 缺口·全实现 | C | 翻转 `UnderWar`；开战置 `WarDate/ShowOverMsg=false` + `StartWallconquestWar` + `SS_212` + 全服广播 + `SS_204` + `MainDoorControl(true)`；停战 `StopWallconquestWar`；城堡不存在红字 |
| `怪` | `MobCommand.Execute`（`src/Modules/GameCommand/Commands/MobCommand.cs`） | 缺口·全实现 | M | 上限 64（`_MIN(64,nCount)` 再转 byte）；`GetFrontPosition` 取面前坐标；逐只 `RegenMonsterByName` + `SlaveExpLevel=nLevel`；失败红字 break |
| `拒绝组队聊天` | `LetShoutCommand.Execute`（`src/Modules/GameCommand/Commands/LetShoutCommand.cs`） | 缺口·全实现 | T | 翻转 `BanShout` + 绿字 |
| `探测` | `SearchHumanCommand.Execute`（`src/Modules/GameCommand/Commands/SearchHumanCommand.cs`） | 缺口·全实现 | X2 | `ProbeNecklace \|\| Permission>=6` 门（外门已 10 ⇒ 恒过，照抄）；10 秒节流（perm>=3 免）+ `ProbeTick` 写；在线蓝字定位（怪癖：坐标尾拼的是**调用者** `CurrY`）、离线红字 |
| `是我` | `MemberFunctionCommand.Execute`（`src/Modules/GameCommand/Commands/MemberFunctionCommand.cs`） | 缺口·全实现 | X2 | `ScriptGotoCount=0` + `ManageNPC.GotoLable("@Member")`（判空守卫在，宿主接缝） |
| `查看禁言` | `ShutupListCommand.Execute`（`src/Modules/GameCommand/Commands/ShutupListCommand.cs`） | 缺口·部分 | X1 | 列表空 ⇒ 绿字「禁言列表为空!!!」（`GameCommandShutupListIsNullMsg`）；非空 ⇒ 遍历整段注释 ⇒ 静默；`DenySayMsgList` 全仓无活跃写点 ⇒ 现网恒空 ⇒ 恒绿字 |
| `查看私聊` | `ViewWhisperCommand.Execute`（`src/Modules/GameCommand/Commands/ViewWhisperCommand.cs`） | 缺口·全实现 | X1 | 怪癖：判空用 `sChrName[1]` ⇒ 单字符名越界被吞 ⇒ 零帧；toggle 目标 `WhisperHuman` + 双向绿字/离线红字 |
| `沙城` | `ChangeSabukLordCommand.Execute`（`src/Modules/GameCommand/Commands/ChangeSabukLordCommand.cs`） | 缺口·全实现 | C | 怪癖：`bool.Parse(@params[2])` 缺第三参抛越界/非 True/False 抛异常 ⇒ 被吞 ⇒ 零帧；足参 ⇒ `castle.GetCastle(guild)`（改归属）+ `boFlag` 时 `SS_211` + 绿字；行会未建红字 |
| `清除仓库密码` | `ClearHumanPasswordCommand.Execute`（`src/Modules/GameCommand/Commands/ClearHumanPasswordCommand.cs`） | 缺口·全实现 | X2 | **不查** `PasswordLockSystem` 门；目标在线 ⇒ 清 `IsPasswordLocked/IsUnLockStoragePwd/StoragePwd`（随存档路径可见）+ 双绿字；离线静默 return |
| `清除任务` | `ClearMissionCommand.Execute`（`src/Modules/GameCommand/Commands/ClearMissionCommand.cs`） | 缺口·部分 | X2 | 全部校验活跃（'?' 蓝字说明/离线红字）；在线 ⇒ **只**发绿字「任务标志已经全部清零。」——清零代码根本不存在（非注释，是没写） ⇒ 1:1 只回执 |
| `清除怪物` | `ClearMapMonsterCommand.Execute`（`src/Modules/GameCommand/Commands/ClearMapMonsterCommand.cs`） | 缺口·部分 | X2 | 杀怪循环整段注释 ⇒ `envir` 恒 null ⇒ 足参恒红字「输入的地图不存在!!!」（「已清除怪物数: 0」在其后不可达）；缺参红字帮助 |
| `祈祷生效` | `SpirtStartCommand.Execute`（`src/Modules/GameCommand/Commands/SpirtStartCommand.cs`） | 缺口·全实现 | X2 | `SpiritMutinyTick = now + dwTime`（参>0 取参×1000，否则 `SpiritMutinyTime`）+ 绿字持续秒数 |
| `禁止行会信息` | `BanGuildChatCommand.Execute`（`src/Modules/GameCommand/Commands/BanGuildChatCommand.cs`） | 缺口·全实现 | T | 翻转 `BanGuildChat` + 绿字 |
| `退出门派` | `EndGuildCommand.Execute`（`src/Modules/GameCommand/Commands/EndGuildCommand.cs`） | 缺口·全实现 | W | 掌门（`GuildRankNo<=1`）红字拒绝；成员 ⇒ `DelMember` + `SS_207` + 清行会标记/名字刷新 + 绿字；无行会红字 |
| `fdgfdg56` | `LockCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·部分 | P | 密码锁门：部署恒红字「游戏密码保护系统还没有启用!!!」；启用分支（锁定/已锁提示）现网不可达 |
| `gfh678dfg` | `UnLockCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·部分 | P | 同上（启用分支走 RM_PASSWORD 解锁状态机） |
| `ghjhg6` | `ChgpassWordCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·部分 | P | 同上（启用分支 `PwdFailCount>3` 锁定判定 + 改密状态机） |
| `hjhg556` | `UnlockStorageCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·部分 | P | 同上（启用分支 `PasswordErrorCountLock` 门 + 解仓库锁状态机） |
| `hjhgj67` | `SetPassWordCommand.Execute`（`src/Modules/GameCommand/Commands/SetPassWordCommand.cs`） | 缺口·部分 | P | 同上（启用分支 RM_PASSWORD 设密状态机） |
| `GiveMine` | `GiveMineCommand.Execute`（`src/Modules/GameCommand/Commands/GiveMineCommand.cs`） | 缺口·全实现 | M | 怪癖：`nMineCount/nDura` 取参守卫也写成 `Length > 0` ⇒ 单参越界被吞 ⇒ 零帧；纯度未填 ⇒ **RNG** `Random(18)+3`；逐件 `CopyToUserItemFromName` + `StdMode=43` + 负重门 + `SendAddItem`；`NeedIdentify` 日志被注释 |


### 4.2 已对齐（9 条，oracle 过权限门后恒零帧）

| 现网名 | oracle 符号 | 恒零帧原因 |
|---|---|---|
| `ClearItemMap` | `ClearItemMapCommand.Execute`（`src/Modules/GameCommand/Commands/ClearItemMapCommand.cs`） | 校验不过静默 return（SysMsg 被注释）；校验过后清地物核心整段注释、`if (sItemName == "ALL") {}` 空支 |
| `EndContest` | `EndContestCommand.Execute`（`src/Modules/GameCommand/Commands/EndContestCommand.cs`） | 方法体整段注释（含声明） |
| `ServerInfo` | `ServerInfoCommand.Execute`（`src/Modules/GameCommand/Commands/ServerInfoCommand.cs`） | 方法体整段注释（StringBuilder 空转） |
| `SetMapMode` | `SetMapModeCommamd.Execute`（`src/Modules/GameCommand/Commands/SetMapModeCommamd.cs`） | 活跃面只有取参与 `Permission<6` 内门（外门已 10 ⇒ 不可达）；全部地图模式分支与回执整段注释 |
| `showopen` | `ShowHumanUnitOpenCommand.Execute`（`src/Modules/GameCommand/Commands/ShowHumanUnitOpenCommand.cs`） | 空方法体 |
| `showunit` | `ShowUnitCommand.Execute`（`src/Modules/GameCommand/Commands/ShowUnitCommand.cs`） | 空体且 `Execute()` 零形参 ⇒ `GameCommand.Handle` 走 default 支以 2 实参反射调用 ⇒ `TargetParameterCountException` 被 `ProcessUserLineMsg` 吞 ⇒ 零帧（同 `@commands` 活标本，设计件 §1.3） |
| `Total` | `TotalCommand.Execute`（`src/Modules/GameCommand/Commands/TotalCommand.cs`） | 唯一行（HearMsg 总在线数）被注释 |
| `who` | `WhoCommand.Execute`（`src/Modules/GameCommand/Commands/WhoCommand.cs`） | 唯一行（HearMsg 本服在线数）被注释 |
| `查看周围` | `MobLevelCommand.Execute`（`src/Modules/GameCommand/Commands/MobLevelCommand.cs`） | 只做 `GetRangeBaseObject` 收集 + 列表清空；逐对象 SysMsg 被注释 ⇒ 无可观察行为 |

### 4.3 缺口分族索引（65 条）

| 族 | 条数 | 成员（现网名） | tier 提案 |
|---|---:|---|---|
| P 密码锁门 | 7 | hjhgj67 / sadsa54 / ghjhg6 / hjhg556 / gfh678dfg / fdgfdg56 / PasswordLock | L |
| Q 查询/展示 | 10 | HumanCountwa / MobCountwa / Map / MapInfo / ShowMapMode / showflag / IP / 信息 / Showuseiteminfo / LotteryTicket | L |
| T 会话开关/骑马 | 7 | 交易 / 加入门派 / 拒绝组队聊天 / 禁止行会信息 / OffHorse / OnHorse / DisableFilter | L |
| F 脚本标志 | 3 | setflag / setopen / setunit | R（标志写随存档落库；文本面可按 L 审） |
| M 刷怪/造物 | 6 | MobNpc / MobPlace / ReCallMobEx / 怪 / GiveMine / s | R |
| C 城堡/赛事 | 5 | ContestPoint / SabukWallGold / 沙城 / 开始攻城 / StartContest | R |
| W 行会 | 4 | 创建行会 / 删除行会 / 退出门派 / 允许天地合一 | R |
| X1 禁言名单 | 5 | +jy / +-jy / -jy / 查看禁言 / 查看私聊 | L |
| X2 目标玩家控制/杂项 | 18 | ClearCopyItem / DelNpc / Mission / 删除技能 / Reconnection / vv杀死 / 复活 / VV给予权限 / fdht7ed / sdasdert / 探测 / MemberFuncEx / 是我 / 清除仓库密码 / 清除任务 / 清除怪物 / 祈祷生效 / 停止叛变 | R（其中 DelNpc/清除任务/清除怪物/Mission/祈祷生效/停止叛变为纯文本或内存全局，可在卡内按 L 子项先行） |

## 5. 缺口族拆卡提案（已逐族在本线程签 `comment`）

每族一条 issue 提案 comment（字段：goal / write_set / oracle / acceptance 牙 / forbidden / tier / members），待 owner/Leader 裁决后再开正式卡。提案要点汇总：

- **族 P（7，L）**：write_set 仅 `gmcmd.rs`。oracle：`SetPassWordCommand.cs`（6 类同文件）+ `PasswordLockCommand.cs`。验收牙：每条固定红字文本「游戏密码保护系统还没有启用!!!」+ 零副作用断言（删配置门变异必红）。forbidden：不实现 RM_PASSWORD 密码状态机（部署门恒 0 ⇒ 不可达面）。
- **族 Q（10，L）**：write_set 仅 `gmcmd.rs`（地图只读视图走既有 `GmWorld`）。oracle：各查询类 .cs。验收牙：每条红/绿回执文本 + 怪癖支（IP 恒红帮助；信息在线静默；Map 足参/缺参两支；Showuseiteminfo `%s` 字面输出与单字符名越界零帧）。forbidden：不做任何状态写。
- **族 T（7，L）**：write_set `gmcmd.rs` + 会话开关字段（`AllowDeal/AllowGuild/BanShout/BanGuildChat/OnHorse` 等会话内布尔）。oracle：`LetTradeCommand.cs` 等。验收牙：toggle 双绿字往返 + OffHorse/OnHorse 的 `FeatureChanged` 外观帧到位（宿主已接则断言帧，未接登记）；OnHorse 的马牌红字。forbidden：不接 `@OnHorse` NPC 脚本跳线的实现面（登记接缝，脚本行为归脚本卡）。
- **族 F（3，R）**：write_set `gmcmd.rs` + quest flag 存取（宿主已有 quest flag 面则只加命令体）。oracle：`SetPassWordCommand.cs` 内 `SetFlagCommand/SetOpenCommand/SetUnitCommand`。验收牙：标志写/读回执绿字 ON/OFF + 「写的是调用者」怪癖断言 + target 离线零帧（NRE 被吞）。tier=R 理由：标志位随存档落库（字段级 diff 面）。
- **族 M（6，R）**：write_set `gmcmd.rs` + 世界刷怪/背包通道（`RegenMonsterByName`、`CopyToUserItemFromName`/`SendAddItem` 宿主已有能力）。oracle：`MobNpcCommand.cs/MobPlaceCommand.cs/ReCallMobExCommand.cs/MobCommand.cs/GiveMineCommand.cs/MakeItemCommand.cs`。验收牙：抽数序列（GiveMine 纯度 `Random(18)`、Make `Random(MakeRandomAddValue)`）、上限 64、四门逐支、缺参越界零帧怪癖（ReCallMobEx/GiveMine 的 `Length>0` 守卫）。forbidden：不「修」oracle 注释掉的升级/日志面。
- **族 C（5，R）**：write_set `gmcmd.rs` + 城堡通道（`castle.rs` 已有 UnderWar/TotalGold 面）。oracle：`ContestPointCommand.cs/ShowSbkGoldCommand.cs/ChangeSabukLordCommand.cs/ForcedWallconquestWarCommand.cs/StartContestCommand.cs`。验收牙：城堡不存在红字、TotalGold 三操作符（'-' 恒减 1）、越界怪癖（`sCtr[1]`/`bool.Parse`）零帧、广播帧序。SS_204/211/212 单服登记不实现（沿用设计件 G5 口径）。
- **族 W（4，R）**：write_set `gmcmd.rs` + 行会通道（`guild.rs` add/del/del_member 已有）+ `AllowGroupReCall` 落库列（`playerdata.rs` 已有）。oracle：`AddGuildCommand.cs/DelGuildCommand.cs/EndGuildCommand.cs/AllowGroupReCallCommand.cs`。验收牙：ServerIndex 门红字、SS_205/206/207 登记、掌门拒退红字、toggle 双绿字 + 落库字段 diff（窗口项）。
- **族 X1（5，L）**：write_set `gmcmd.rs` + 全局禁言名单容器（内存面）+ `WhisperHuman` 监听位。oracle：`DisableSendMsgCommand.cs/DisableSendMsgListCommand.cs/EnableSendMsgCommand.cs/ShutupListCommand.cs/ViewWhisperCommand.cs`。验收牙：`-jy` 恒红「没有被禁言!!!」、`+-jy` 空列表红/非空蓝头、`查看禁言` 恒绿「禁言列表为空!!!」、`查看私聊` 单字符名越界零帧。`SaveDisableSendMsgList` 落盘面登记（宿主未接 ⇒ log_note）。
- **族 X2（18，R）**：write_set `gmcmd.rs` + 目标玩家状态通道（Die/ReAlive/Permission/魔法列表/密码字段/全局 Mission/SpiritMutinyTick）。oracle：见主表逐行。验收牙：每条回执文本 + 真副作用面（`vv杀死` 目标死亡、`复活` HP=Max + RM_ABILITY、`VV给予权限` 运行时权限写、`删除技能` SendDelMagic + RecalcAbilitys）；纯文本子项（DelNpc/清除任务/清除怪物）恒字断言。forbidden：不给 `清除任务` 补真清零（oracle 就没有）。

## 6. 统计

- 解析：`CommandDef` 表项 186；`Imp::Unimplemented` **74**（名字互异；**盘点时点值**，落地进度见 §7）。
- 处置：**真缺口 65**（P7 + Q10 + T7 + F3 + M6 + C5 + W4 + X1 5 + X2 18）；**已对齐 9**；**垃圾命令 0**。
- tier 提案分布：L 族 4 个（P/Q/T/X1，共 29 条）；R 族 5 个（F/M/C/W/X2，共 36 条）。
- 证伪记录：卡面「垃圾命令 9 条」假设不成立——9 条混淆名全部映射到真实 oracle 类（§3），其中 6 条归密码锁门族、2 条师徒/配偶查询、1 条造物。

## 7. 计数订正（2026-10-30 落地进度）

本文 §1–§6 是**盘点时点**（基线 `26f88f483`）的快照，数字不随落地改写；本节记落地后的现存计数。

- **族 P 7 条已落地**：卡 `openmir2-gm-family-p-passwordlock`（worker-85，commit `6791fe991`，
  merge `e16572145`）——`Imp::PasswordLockGate`，部署 `PasswordLockSystem=0` 恒红字 + 零副作用牙。
- **族 T 7 条已落地**：卡 `openmir2-gm-family-t-toggle-horse`（worker-85，merge `0bdf71ad4`）——四条 toggle
  绿字往返 + `OffHorse`/`OnHorse` 的 `FeatureChanged` 外观帧（`SM_FEATURECHANGED(41)` 宿主落地）+
  `DisableFilter` 全局 `FilterWord` 翻转（`Cell` 全局单元注入）。
- **族 Q 10 条已落地**：卡 `openmir2-gm-family-q-query-display`（worker-85，本卡）——四怪癖逐条照抄
  （IP 判空恒真 / 信息在线零帧 / Map 越界零帧+图不存在与格子无效静默 / Showuseiteminfo 单字符名
  越界零帧+%s 格式串字面输出）+ LotteryTicket 8 配置值（部署全 0，格式串尾随空格照抄）+ 其余
  红绿回执逐字节；`showflag` 的目标 QuestFlag 位阵在宿主未建模 ⇒ 恒零值模型（seam
  `target_quest_flag_status`，在线恒走 OFF 支；族 F 落地时接真位阵后 ON 支可达）。
- **族 X1 5 条已落地**：卡 `openmir2-gm-family-x1-denywhisper`（worker-85，本卡；
  reviewer-21 request_changes 后 rework）——**运行层真相（review F1，Leader 复核成立）**：
  `SystemShare.DisableSendMsgList/DenySayMsgList` 声明即 null（`SystemShare.cs:103/:64`）
  全仓零赋值 ⇒ 触表的四命令体（`+jy` 非空支/`-jy` 非空支/`+-jy`/`查看禁言`）真机 NRE 被
  `PlayObject.Chat.cs:402` 顶层 catch 吞 ⇒ **零帧**（源文本恒字/绿字分支真机不可达；
  首轮误按源文本建模恒字帧，已改零帧+log_note）；`+jy` 在线目标 `FilterSendMsg=true`
  为 NRE 前真实副作用（非帧，note 记语义）；`+jy`/`-jy` 空名红帮助与 `查看私聊` 全支
  （只触已初始化 WorldEngine/actor 字段）可达。同镜头盲区（批次 5 `@禁言` 等触
  SystemShare 集合的命令体）已开 follow-up 卡 `openmir2-gm-systemshare-null-sweep`。
- **族 X2 批 A 12 条已落地**：卡 `openmir2-gm-family-x2-target-control`（worker-85）——
  L 子项 6 恒字面（DelNpc 恒红=删除循环注释 / 清除任务四支含清零代码不存在只回执 /
  清除怪物恒红=杀怪循环注释 / Mission 写全局四元+绿字 / 祈祷生效 SpiritMutinyTick 三形态 /
  停止叛变 tick=0）+ 轻 R 子项 6（探测：门+10s ProbeTick（perm≥3 免）+蓝字尾坐标 y 用
  **调用者 CurrY** 怪癖/离线红；fdht7ed 师徒（MasterList 在线徒弟互发，对方消息接缝登记）/
  sdasdert 配偶（性别分支含「他」字怪癖）；Reconnection：RM_RECONNECTION ⇒ 宿主
  `sm_reconnect` 出 SM_RECONNECT 线上帧；MemberFuncEx/是我 GotoLable 接缝 log_note）。
- **族 X2 批 B 6 条已落地**（同卡，重 R 真副作用写面；reviewer-20 复审 b6a3962b 后 rework）：
  vv杀死（带名离线红/无参 `GetPoseCreate` 双支——宿主 `pose_create` 注入 `pose_target`，
  面前有人 ⇒ Die、无人红「必须与角色面对面站好!!!」；Die 的 `RM_DEATH`⇒`SM_DEATH` 由死亡
  结算广播=观察者帧，命令体零帧，下一 tick 结算归窗口项）/复活（`death_settled` 清零 +
  death=false + HP=MaxHP + 会话 `wabil.hp/max_hp` 同步 + `SM_ABILITY(52)` 投**被复活者
  本人** socket（oracle 收件人自投）+ `SM_ALIVE(27)` 视距广播（oracle `ReAlive()` 的
  `SendRefMsg(RM_ALIVE)`）+ 双绿字 ASCII 句点 vs 全角句号怪癖）/VV给予权限（校验 0..=10+
  写目标会话运行时 Permission+Red 回执；会话键用 GetPlayObject 语义的**规范名**）/
  删除技能（MagicList=`saves.record.data.magic` 真实实现：212 投目标+双方绿字+
  `recalc_session_ability`；All 清空不发帧不发字；T-189 不覆盖本命令，rework 接线）/
  ClearCopyItem（去重误删调用者背包/仓库怪癖照抄，**调用者==目标时活表迭代**（oracle 删
  正在遍历的同一张表）、非自目标快照等价、越界异常停止，两路零 SysMsg）/
  清除仓库密码（空名/? 两条红/离线精确静默/在线清三字段+双绿字；规范名键）。
  宿主收口 `apply_pending_gm_target_ops`（pending_* 同事件落地）。
- **族 F 3 条已落地**：卡 `openmir2-gm-family-f-script-flags`（worker-85，tier=R）——
  `setflag`/`setopen`/`setunit` 写**调用者**的 `QuestFlag`/`QuestUnitOpen`/`QuestUnit`
  位阵（怪癖照抄：`PlayerActor.SetQuest*Status`，**不是** targetObject）+ 对**目标**回绿字
  `{ChrName}: [n] = ON/OFF`（按**写后读回**判定）；target 离线/空名/实参 <3 ⇒ null 调
  `SysMsg` 的 NRE / 下标越界被 `PlayObject.Chat.cs` 外层 catch 吞 ⇒ 零帧零写。运行时真身 =
  `saves.record.data.quest_*`（oracle 会话内 `CharacterData`，**不落库**，db-srv 门
  `quest_no_persist` 已固化）⇒ 无 DB 列/不新增存储列、未动 `crates/world`；宿主
  `apply_pending_gm_target_ops` 同一事件内把调用者位阵整组落回会话记录，并把
  `SM_SYSMESSAGE(100)`（Green，Recog=目标 ActorId）投**目标** socket。`showflag` 的
  `target_quest_flag_status` 由恒零接缝换成真位阵读 ⇒ **ON 支可达**（Q 条目的接缝说明
  到此被取代）。脚本桥 `GmWorld.quests=None` ⇒ 退化零帧 + `log_note`（部署脚本三条均
  unreachable）。牙：A1 写调用者/目标位不混入 + A2 离线/缺参零帧零写 + A3 open/unit 同构 +
  A4 写后读回 + 宿主级 saves 只落调用者且目标 socket 恰一条 100；变异 6 发全红。
- **族 M 6 条已落地**：卡 `openmir2-gm-family-m-spawn-make`（worker-85，tier=R）——
  MobNpc（缺参/`?` ⇒ 红帮助；足参**静默**——建 NPC 体整段注释）/MobPlace（Mission 未设或图
  不存在 ⇒ **两条红**；已设 ⇒ `_MIN(500,n)` 只 `RegenMonsterByName` + 带 Mission 三元的绿字；
  `Mission/MissionX/MissionY` 三元宿主 `Entity` **未建模**（无字段；oracle 有消费者：
  `MonsterObject` 无目标时回集中点、`SuperGuard` 忽略 Mission 目标 ⇒ 真实 AI 缺口，
  但 `@MobPlace` 生产不可达）⇒ 只刷怪，偏离登记白名单 **T-271**）/
  ReCallMobEx（守卫 `Length>0` 怪癖：实参 <4 越界零帧；足参 ⇒ 刷一只 + `Master=调用者` +
  `SlaveExpLevel=1` + `NameColor` 钳 [0,255] + `RecalcAbilitys` + `RefNameColor(656)` +
  `SlaveList.Add`，**不置 IsSlave/不补 HP**）/怪（`(byte)_MIN(64,n)` + `nLevel=(byte)` 后
  `>10⇒0` + 说话者面前格刷怪；任一失败 ⇒ 红 `GameCommandMobMsg` + break）/
  GiveMine（守卫 `Length>0` 怪癖：实参 <3 越界零帧；`nDura<=0 ⇒ Random(18)+3` **恰一次**
  （宿主同一事件、世界同一条 RNG 流）+ `StdMode==43` 门 + 负重门 + `Dura=nDura*1000` 钳
  DuraMax、`Convert.ToUInt16` 越界中止）/s（Make：`nCount` 夹 `1..=10`；权限 10 下四门
  **不可达**（`CanMakeItem` oracle 函数体整段注释 ⇒ 恒 false；结构照抄）；满包停 /
  `CopyToUserItemFromName` 未命中红 / 高价物门 / `Random(MakeRandomAddValue=100)` **每件一次** /
  `perm>=PermissionMax ⇒ GetItemNumberEx` 重取 MakeIndex）。宿主
  `apply_pending_gm_m_commands` 同事件落地；RNG 站点在 `bins/game-svr/src/lib.rs` 以唯一
  标记登记，牙用 `rng_trace` 按 `file:line` 断言**次数与参数**（GiveMine 恰 1 抽 arg=18；
  Make 每件 1 抽 arg=100）。变异 8 发全红（钳位/颜色钳/抽数参数/删抽数/删 MakeIndex 重取/
  负重门/MobPlace 绿字/SlaveExpLevel 写）。
- **族 C 5 条已落地**：卡 `openmir2-gm-family-c-castle`（worker-85，tier=R）——
  ContestPoint（空名/`?` ⇒ 两条红；行会不存在 ⇒ 绿；存在 ⇒ **静默**，得分 SysMsg 注释）/
  SabukWallGold（**无参 ⇒ 零帧**：`CastleManager.GetCastleGoldInfo` 的 `List.Add` 整段注释 ⇒
  list 恒空；`?`/非法运算符/金币越界 ⇒ 红；`char ctr = sCtr[1]` ⇒ 第二参 <2 个 UTF-16 码元
  **越界零帧**；`=` 设值 / `-` **恒减 1**（忽略 nGold）/ `+` 加值 + `TotalGold<0` 钳 0）/
  沙城（第三参 `bool.Parse` 非法 ⇒ Zero帧，先于空名检查；空名 ⇒ 红 Help；城堡/行会不存在 ⇒ 红；
  两者都在 ⇒ `castle.GetCastle(guild)` 静态类型 `IUserCastle` 只声明 `GetCastle(IGuild)`，而
  `UserCastle.GetCastle(IGuild)` 是 `throw new NotImplementedException()`（`UserCastle.cs:644-647`）
  ⇒ **零帧、无状态改**，归属改写/SS_211/绿字不可达）/开始攻城（空名/城堡不存在红；`UnderWar`
  翻转；开战支 `ShowOverMsg=false`/`WarDate`/`StartCastleWarTick`/`StartWallconquestWar`
  （RefShowName）/SS_212/**全服广播**/SS_204/`MainDoorControl(true)`；帧序按 oracle MsgQueue
  优先级：`SM_USERNAME(42,165)` → 门 `SM_DIGDOWN(21,217)` → `SM_SYSMESSAGE(100,252)`；
  门 `door_close()` 的 12 条 `SetMapXyFlag(1)` 按 Run 支口径**当场落到该城地图**
  （review I1：只入 `queue_structure_ref_msg` 会丢门格掩码，主门仍可走且不自愈）；
  `SS_212/204` 是 planes 跨服通道，单服只记日志（T-127）；再发一次 = 停战 + 结束广播）/
  StartContest（`Fight3Zone` 门红；红「开始行会争霸赛。」+ 范围 1000（**闭区间**）内
  `!Death && !Ghost` 玩家在 `!ObMode || !AdminMode`（**或**语义）时 `FightZoneDieCount=0` +
  绿「行会争霸赛已经开始。」；随后 `CryCry` 的 `playObject.SendMsg(null, RM_CRY, …)` 对 null
  `ActorId` 解引用抛 NRE ⇒ 命令中止、**零 cry 帧**（有匹配玩家时第二次 CryCry 不可达；无匹配时
  两次均零帧））。宿主 `apply_pending_gm_castle_commands`：广播正文压入
  `pending_gm_castle_broadcasts`，并入 `castle_broadcast_texts` 在 tick head（门帧 216/217）
  之后由 `fan_out_sysmessage_to_all` 扇出。变异 5 发全红（帧序/停战/钳 0/或语义/范围门）。
- **族 W 4 条已落地**：卡 `openmir2-gm-family-w-guild`（worker-85，tier=R）——
  创建行会（`ServerIndex!=0` 红死分支 / 空名红 / 掌门离线红 / `MemberOfGuild!=null` ⇒ **静默** /
  成功 `AddGuild` + `GuildConf` 建 `.ini` + `SaveGuildInfoFile`（`save_one`；缺 `<名>.txt`
  时记「保存行会信息失败!!!」日志、不阻断，sibling `guild_official` 同法）+ `SaveGuildList`
  + SS_205 登记 + 绿字
  「行会名称: X 掌门人: Y」；掌门身上的行会刷新段 oracle 整段注释 ⇒ 不补）/删除行会
  （`ServerIndex!=0` 红 / 空名红 / `DelGuild` 成功 ⇒ `BackupGuildFile` 空体 + RemoveAt +
  `SaveGuildList` + SS_206；失败含 `RankList.Count>1` 拒删 ⇒ 红「没找到X这个行会!!!」）/
  退出门派（无行会红 / 掌门 `GuildRankNo<=1` 拒退红 / 成员 `DelMember` 成功 ⇒ SS_207 +
  清 `MyGuild` + `RefRankInfo(0,"")`(750,61) → `RefShowName`(42,165) → 绿字(100,252)；
  `IsMember==false` ⇒ `&&` 短路静默）/允许天地合一（toggle 双绿字 `[允许天地合一]`/
  `[禁止天地合一]`；翻的是**独立** `PlayObject.AllowGroupReCall`——与 `@sadasd` 的
  `AllowGuildReCall` 是两个字段（review I1），首翻当前值取 `characters.AllowGroupReCall`
  （登录 `from_character`）——并写 `Entity.allow_group_re_call`（`@天地合一` 成员门）+
  `EntityDerived` 在**会话内存 record** 往返；oracle 的 `characters.AllowGroupReCall` 列在
  SQL 层绑 `hd.AllowGroup` 且不随本命令变化（Rust db-srv 照抄 bug-for-bug）⇒ **DB 列不变属
  oracle 原样**，不以列 diff 为锚（T-272 登记，含 `build_save_record` 未回写 live
  `AllowGroup` 的既有偏差；**2026-12-21 注：该回写已由 openmir2-save-allowgroup-writeback / a46d3e3c3 修复，T-272 已落地；本清单保留 2026-10-30 历史口径**））。
  宿主 `apply_pending_gm_guild_commands`（GuildMgr 写 + 行会文件/列表落盘 + SS 单服登记 +
  750→42→100 帧序）。变异 12 发全红。
- **现存 `Imp::Unimplemented` = 74 − 65 = 9**（= 机器台账 `gmcmd.rs::tests::batch2_table_wires_
  thirty_command_bodies` 的 176 已接 / 9 未接断言；改坏任一计数 ⇒ 该测试红）。
- 剩余缺口族：无（§4.3 分族索引不变；X2 18 / F 3 / M 6 / C 5 / W 4 全结；余 9 条为结构不可达/垃圾命令，见 §4.2）。

## 8. SystemShare null 字段扫盲（卡 `openmir2-gm-systemshare-null-sweep`，tier=R）

X1 审查（review F1）发现「源文本建模 vs 运行行为」镜头盲区后的系统化推广：对
`SystemShare.cs` 全部**声明即 null** 的字段（34 个）逐字段 grep 全仓赋值点，与已落地
rust 命令交叉，找「rust 按源文本发帧、oracle 真机 NRE 零帧」的偏差。

### 8.1 A1 字段穷举（grep 赋值点=0 逐字段列明）

34 个 null 声明字段中 **3 个有赋值**（`ManageNPC`/`RobotNPC`/`FunctionNPC`，各恰 4 处：
`LocalDB.cs` 210/227/232/268/284/289/312/328/333 与 `GameApp.cs:85-87`）、**31 个
NULL-FOREVER**（全仓零赋值）。31 个 NULL-FOREVER 中**有读点**的 11 个、零读点 20 个：

| 字段 | 声明行 | 读点文件 |
|---|---|---|
| DenySayMsgList | :64 | ShutupCommand / ShutupListCommand / ShutupReleaseCommand |
| SellOffItemList | :66 | GoldDealService / ExecutionProcessingSys（**非命令体**，寄售系统；rust selloff 用宿主侧独立表 ⇒ 附注不属本卡） |
| DynamicVarList | :75 | ProcessingBase.cs（脚本 `$GLOBAL`；rust DynVarStore 宿主独立表 ⇒ T-222 已登记 ⇒ 附注不属本卡） |
| DisableSendMsgList | :103 | DisableSendMsg / DisableSendMsgList / EnableSendMsg 三命令 |
| ItemBindIPaddr / ItemBindAccount / ItemBindChrName / ItemBindDieNoDropName | :112-115 | BindUseItemCommand |
| DenyIPAddrList / DenyChrNameList / DenyAccountList | :135/:139/:143 | Del+Show Deny 六命令 |

其余 20 个 NULL-FOREVER 字段全仓零读点（MakeItemList/StartPointList/ServerTableList/
AbuseTextList/MiniMapList/LogonCostLogList/UnbindList/LineNoticeList/MonSayMsgList/
DisableMakeItemList/EnableMakeItemList/DisableSellOffList/DisableMoveMapList/
MonDropLimitLIst/DisableTakeOffList/UnMasterList/UnForceMasterList/GameLogItemNameList/
NoClearMonLIst/NoHptoexpMonLIst）⇒ 无命令交叉面。

### 8.2 A2 偏差清单（oracle 真机零帧 × rust 现行为）

| # | 命令 | oracle 真机（NRE 行号） | rust 首轮行为 | 修复 |
|---|---|---|---|---|
| 1 | `@禁言`（批次5 ShutupCommand） | :30 `EnterCriticalSection(DenySayMsgList)`（null）在 :56 SysMsg 之前 ⇒ NRE 吞 ⇒ 零帧；:33-50 名单写段本就全注释 | 红字「X 已被禁言N分钟」 | 红字支 → 零帧+NOTE（校验失败红帮助在 Enter 前仍可达） |
| 2 | `@-jid`（DelDenyAccountLogon） | :25 for-init 读 DenyAccountList ⇒ NRE ⇒ 零帧 | 绿「X 没有被禁止登录。」（:41） | 绿支 → 零帧+NOTE（空名红帮助在触表前仍可达） |
| 3 | `@DelDenyChrNameLogon` | :26 同构（DenyChrNameList） | 绿同 | 同上 |
| 4 | `@-jip`（DelDenyIPaddrLogon） | :26 倒序 for-init 同构（DenyIPAddrList；文件 53 行） | 绿同（:50） | 同上 |
| 5 | `@+-jid`（ShowDenyAccountLogon） | :19 Count ⇒ NRE ⇒ 零帧（:13 有 perm<6 内门：<10 调用方被外门挡；≥10 调用方——客户端 GM 与脚本抬权——都到达触表点） | 绿「禁止登录帐号列表为空。」 | 绿支 → 零帧+NOTE（perm<6 静默门保留） |
| 6 | `@ShowDenyChrNameLogon` | :15 同构（DenyChrNameList，无内门） | 绿同 | 绿支 → 零帧+NOTE |
| 7 | `@+-jip`（ShowDenyIPaddrLogon） | :16 同构（DenyIPAddrList，无内门） | 绿同（表空提示沿用角色文案怪癖随之不可达） | 同上 |
| 8 | `@Binduseitem`（BindUseItemCommand） | 合法槽名输入类（review ac8c3ab2 F1 补）：`GetUseItemIdx`（`SystemShare.cs:1834-1891`）是**编译期常量表**（13 个 `MessageSettings` const 槽名，`MessageSettings.cs:15-27`），无宿主依赖 ⇒ 门（:42）后三支：离线 ⇒ 红「现在不在线…」（:50）；在线空槽（`UseItems[n].Index==0`）⇒ 红 `{名}的{槽}没有戴物品!!!`（`CommandHelp.cs:102`，:53-59）；在线已穿戴 ⇒ `switch(nBind)` 触 `SystemShare.ItemBind*`（`SystemShare.cs:112-115`，null）⇒ `EnterCriticalSection(null)` NRE ⇒ 零帧 | 首轮误判「无偏差」（`GetUseItemIdx` 宿主未接恒 -1 只描述 rust 侧；对照输入「项链」恰在偏差类）；rust 恒红帮助 | 落 13 名常量表 + 三支（离线红/空槽红/已穿戴零帧+NOTE） |
| — | `@取消禁言`（ShutupReleaseCommand） | :20-22 `A‖!A` 恒真早退在 :25 Enter **之前** ⇒ 帮助文本可达 | 帮助 ✓ | 不修 |

### 8.3 R 级真机台账（帧面偏差，挂窗口项）

| 偏差 ID | 命令 | 真机判据（窗口时核） |
|---|---|---|
| SW-1 | `@禁言 zhangsan 30` | 真机客户端**零帧**（无「已被禁言30分钟」红字）；参数非法时帮助红字可达 |
| SW-2 | `@-jid acct` | 真机**零帧**（无「acct没有被禁止登录。」绿字）；空名时帮助红字可达 |
| SW-3 | `@DelDenyChrNameLogon 张三` / `@-jip 1.2.3.4` | 同 SW-2 |
| SW-4 | `@+-jid` / `@ShowDenyChrNameLogon` / `@+-jip` | 真机**零帧**（无「列表为空。」绿字）；≥10 调用方（客户端 GM 与脚本抬权）都到达触表点 |
| SW-6 | `@Binduseitem bob 项链 帐号`（在线已穿戴） | 真机**零帧**（无绑定成功/已绑定文本）；离线 ⇒ 红「现在不在线…」；在线空槽 ⇒ 红「{名}的{槽}没有戴物品!!!」（review ac8c3ab2 F1 第 8 条偏差） |

### 8.4 附注（不属本卡写集的读点）

> 台账口径：`@查看私聊` 的 toggle 行为不触 null 表，属 X1/F3 面（卡
> `openmir2-gm-family-x1-denywhisper` review F3 登记），不在本扫盲台账内（review M4）。

- `SellOffItemList`（:66）：GoldDealService/ExecutionProcessingSys 读（寄售系统+脚本，非
  GameCommand 命令体）；rust `selloff` 用宿主侧独立表。oracle 活跃表是 M2Share 孪生字段
  （寄售开卡时需同镜头核对，附注在此）。
- `DynamicVarList`（:75）：ProcessingBase.cs 读（脚本 `$GLOBAL`）；rust `DynVarStore`
  宿主独立表，T-222 已登记 `$GLOBAL` 未接。
- 批次 5 `@取消禁言`：`A‖!A` 恒真早退在 :25 Enter **之前** ⇒ 帮助可达 ⇒ rust 一致，无偏差。
