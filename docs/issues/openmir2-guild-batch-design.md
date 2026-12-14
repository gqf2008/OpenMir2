# 行会族设计件：A05 行会加人 / A06 行会战宣战 / A07 行会联盟

> **卡**：`openmir2-guild-batch-design`（作者 `openmir2-47`，总监 `opc-fb` 派工 2026-12-05 23:44 前后）
> **性质**：**设计件，只读分析**：没有写产品代码、没有改测试、没有跑任何构建/测试；本文是本分支唯一的改动。
> **基线**：从 `walgit/master` = `90f62ca00b4634288a47cc63511dd7a7b5fd0534` 切出（2026-12-05 23:52 核对 HEAD 一致）。
> **来源**：`E:/OPC/docs/handoffs/oracle-broken-features-20261205.md` 的 A05/A06/A07 行；
> `E:/OPC/docs/handoffs/server-gameplay-gaps-social-20261205.md` 的 P4/P5/P6；Rust `guild_cmd.rs` / `guild_official.rs` / `gmcmd.rs` / `crates/world-bevy/src/guild.rs`。
> **口径**：没读码的不下结论；推断一律标「推断」；判「已有」必须看到生产写点。
> **范围**：**不含攻城族（A08/A09）**，总监另派。

## 0. 一句话

三件事在原版服务端里都是**「代码在场、玩法不死」**：
A05 加人的门 `PlayObject.AllowGuild` 构造恒 false，唯一翻转点是权限 10 的 `@加入门派`，而权限 10 在生产不可达（A12）；
A06 宣战的战表写入条件被写反（N2），且读档又把战时长读成 0，任何宣战都只会白扣 3 万金币；
A07 联盟的三道门（`EnableAuthAlly` 恒 false、`GuildAllList.Add` 两处注释、`@允许联盟` 命令体整段注释）各自独立地挡死。
Rust 已经 1:1 照搬了 A06/A07 的线上结果（帧面逐字节），**A05 还多一处 Rust 专有的接缝断点**：
`@加入门派` 在 Rust 里只翻转 `GmSession` 镜像，从不回写到 `guild_cmd` 读的 `GuildSession`——即使将来恢复权限，Rust 也开不了加人。

## 1. oracle 事实

### 1.1 入口与帧面总表

| 动作 | 客户端入口 | 服务端入口（oracle 锚） | 直发帧 | 排队帧（优先级字节） | 跨服 |
| --- | --- | --- | --- | --- | --- |
| 加人 | `CM_GUILDADDMEMBER(1038)`（`src/OpenMir2/Messages.cs:96`） | `PlayObject.Message.cs:984` → `ClientGuildAddMember`（`PlayObject.Operate.cs:1307-1367`） | `SM_GUILDADDMEMBER_OK(757)` / `_FAIL(758,nC)`（`Messages.cs:370-371`） | 目标 `750 SM_CHANGEGUILDNAME`(61) → `42 SM_USERNAME`(165) → `100 SM_SYSMESSAGE`(252) | `SS_207(207)`：单服只走 `PlanesServer`（`WorldServer.cs:885-895`）⇒ 无客户端帧 |
| 宣战 | 比奇国王菜单 `@guildwar`（部署 `Envir/Npc_Def/比奇国王-0122.txt`） | `GuildOfficial.ReQuestGuildWar`（`src/GameSrv/Npc/GuildOfficial.cs:180-199`）→ `PlayObject.ReQuestGuildWar`（`PlayObject.Base.cs:3349-3385`） | 无成功帧；红字走 `100`（252） | `653 SM_GOLDCHANGED`(152) / `42`(165) / `104 SM_GUILDMESSAGE`(255) | `SS_207` ×2（成功支） |
| 联盟 | `CM_GUILDALLY(1044)` / `CM_GUILDBREAKALLY(1045)`（`Messages.cs:102-103`）；`@联盟` / `@取消联盟` | `PlayObject.Message.cs:1002/1005` → `ClientGuildAlly`（`Operate.cs:1465-1523`）/ `ClientGuildBreakAlly`（`Operate.cs:1525-1560`） | `768 SM_GUILDMAKEALLY_OK` / `769 _FAIL(n8)`；断盟 `770 SM_GUILDBREAKALLY_OK` / `769/0`（`Messages.cs:380-382`） | 双方成员 `104`(255)、`42`(165)（仅成功支，生产不可达） | `SS_207` ×2（成功支） |

补充事实（同一批读的）：

- `SM_GUILDMAKEALLY_FAIL` 的**失败码全族**：`-1`（面前无玩家 / 无行会 / 未回面）、`-2`（一方在战中）、`-3`（有一方不是掌门）、`-4`（对方行会 `EnableAuthAlly == false`）。
- **`771` 全仓无发点**；断盟失败发的是 `769/0`，不是 `771`。
- `SS_207` 的接收端是 planes 跨服通道，单服无客户端接收者（`WorldServer.cs:885-895` 只 `PlanesServer.Instance.SendServerSocket`）。
- 三条动作**均无 RNG 抽样**（`grep` 该三段无 `Random`/`GetRandom`）。


### 1.2 A05 行会加人：门与成功链（逐行）

`ClientGuildAddMember`（`src/M2Server/Player/PlayObject.Operate.cs:1307-1367`）的判定序（`nC` 默认 1）：

1. `IsGuildMaster()`：`MyGuild != null && GuildRankNo == 1`（`PlayObject.cs:4402`）⇒ 否则 `nC=1`（客户端文案：你没有权利使用这个命令）。
2. `GetPlayObject(sHumName)`（`OrdinalIgnoreCase`，Ghost ⇒ null）⇒ 空 `nC=2`。
3. `playObject.GetPoseCreate() == this`（**目标必须面朝掌门**）⇒ 否则 `nC=2`（想加入进来的成员应该来面对掌门人）。
4. `playObject.AllowGuild` ⇒ 否则 `nC=5`（对方不允许加入行会）。注释里留着一行被注释掉的提示：允许命令为 `@LetGuild`。
5. `!MyGuild.IsMember(sHumName)`（`GuildInfo.cs:161`，**大小写敏感** `Ordinal` 比较）⇒ 是成员则 `nC=3`（对方已经加入我们的行会）。
6. `playObject.MyGuild == null && MyGuild.RankList.Count < 400`（**硬编码 400**）⇒ 否则 `nC=4`（对方已经加入其他行会）。
7. 成功：`MyGuild.AddMember(playObject)`（`GuildInfo.cs:623`：找/建 `RankNo==99` 的 rank，`RankName = Config.GuildMemberRank`＝缺省「行会成员」，追加 `GuildMember{PlayObject, ChrName}`，末 `UpdateGuildFile()`）；
   `SS_207`；目标 `MyGuild` / `GuildRankName = GetRankName(...)` / `GuildRankNo`；`RefShowName()`；
   目标绿字 `你已加入行会: {行会名} 当前封号为: {封号}`（`MsgColor.Green, MsgType.Hint`）；`nC=0`。
8. 出口：`nC==0` ⇒ `SendDefMessage(SM_GUILDADDMEMBER_OK)`（757，直发）；否则 `758(nC)`。

成功链里 `750` 的来源不在 `ClientGuildAddMember` 里，而在 `GetRankName`（`GuildInfo.cs:485-500`）：
命中成员时 `playObject.SendMsg(playObject, RM_CHANGEGUILDNAME, ...)` ⇒ 入队 `750`（优先级 61）。
`RefShowName()` ⇒ `42`（165）；绿字 `SysMsg` ⇒ `100`（252）。**线上序 = 757 先于 750/42/100**（直发 vs 入队）。

`AddMember` 的落盘：`UpdateGuildFile()`（`GuildInfo.cs:584-588`）置 `BoChanged=true`、`DwSaveTick=now`，并**当场** `SaveGuildInfoFile()` ⇒ `GuildConf.SaveGuildConfig(this)`。

### 1.3 A06 行会战宣战：NPC → PlayObject 两层

NPC 层（`GuildOfficial.cs:180-199`，静态方法 `ReQuestGuildWar(PlayObject, sGuildName)`）：

1. `GuildMgr.FindGuild(sGuildName) != null` ⇒ 否则红字 `行会 {名} 不存在!!!`（`100`）。
2. `PlayObject.Gold >= Config.GuildWarPrice` ⇒ 否则红字 `你没有足够的金币!!!`。
3. **先** `DecGold(GuildWarPrice); GoldChanged();`（`653`），**再**进 `PlayObject.ReQuestGuildWar`。

`PlayObject` 层（`PlayObject.Base.cs:3349-3385`）：

1. 非掌门 ⇒ 红字 `只有行会掌门人才能申请!!!`（**钱已经扣了**，N6）。
2. `M2Share.ServerIndex != 0` ⇒ 红字 `这个命令不能在本服务器上使用!!!`（钱已扣）。
3. `FindGuild` 再查一次（NPC 层已查）⇒ 空 ⇒ 红字 `行会不存在!!!`（钱已扣）。
4. `warGuild = MyGuild.AddWarGuild(guild)`；`if (warGuild.WarTick > 0)`：
   - `guild.AddWarGuild(MyGuild).Guild != null` ⇒ `warGuild.WarTick = 0`（不改 `boReQuestOk`）；
   - 否则 `boReQuestOk = true`。
5. `boReQuestOk` ⇒ `SS_207` ×2。

`AddWarGuild`（`GuildInfo.cs:1020-1056`）的实际形态（N2 反置）：

- 若目标不是本会盟友（`!IsAllyGuild`）：
  - 在 `GuildWarList` 里找目标：**找到** ⇒ 刷新 `WarTick=now`、`WarTime=Config.GuildWarTime`，发 `***{名}行会战争将持续三个小时。`，`break`；
  - **然后**才判 `if (warGuild.WarTime > 0)`：找到过（`WarTime` 刚被写成配置值）⇒ **再追加一条重复战表项**，发 `***{名}行会战争开始(三个小时)`；
  - **没找到** ⇒ `warGuild` 保持 `default(WarGuild)`（`WarTick=0, WarTime=0`）⇒ 第二道 `if` 不进 ⇒ 返回 default。
- 尾部无条件 `RefMemberName()` + `UpdateGuildFile()`。
- `WarGuild` 是 `record struct`（`src/Modules/SystemModule/Data/WarGuild.cs`），`default` 全 0 ⇒ **没有空引用风险**。

读档（`GuildInfo.cs:268-290`，`LoadGuildFile` case 2）：`+{名} {remaining}` 解析后
`WarTime = HUtil32.StrToInt(s20.Trim(), 0)`——但 `s20` 在整个 `LoadGuildFile` 里只在 **case 3（联盟段）**
被赋值（`s20` 初值 `string.Empty`，`GuildInfo.cs:212`），而战段（case 2）在联盟段之前。⇒ **从服务端自己写出的文件读回，战表项 `WarTime` 恒 0**；
`WarTick` 读成 `now`。`GuildManager.Run`（`GuildManager.cs:145-166`）每 tick 判 `(now - WarTick) > WarTime` ⇒ 下一 tick 即 `EndGuildWar` + 移除。

宣战功能由此**整体不可用**：首次宣战不建战表；「已在战」分支只能来自读档（`WarTime=0` 又会让它下一 tick 结束）；
连「重复宣战追加条目」都需要一个内存里 `WarTime>0` 的战表项，而生产路径没有任何一处能造出它（见 §2.2）。

### 1.4 A07 联盟 / 断盟

`ClientGuildAlly`（`Operate.cs:1465-1523`）判定序（`n8` 默认 `-1`）：

1. `GetPoseCreate()` 非空且 `Race == Play`；`posePlayer.MyGuild != null && posePlayer.GetPoseCreate() == this`（**互面**）⇒ 否则 `-1`。
2. `posePlayer.MyGuild.EnableAuthAlly` ⇒ 否则 `-4`（`GuildInfo.cs:71` 字段，`:118` 构造恒 false）。
3. 双方 `IsGuildMaster()` ⇒ 否则 `-3`。
4. 双方 `IsNotWarGuild(对方)`（`GuildInfo.cs:995-1005`）⇒ 否则 `-2`。
5. 成功：`MyGuild.AllyGuild(pose)` + `pose.MyGuild.AllyGuild(MyGuild)`；双方 `SendGuildMsg("{对方}行会已经和您的行会联盟成功。")`；
   `RefMemberName()` ×2；`SS_207` ×2；`n8=0` ⇒ `768`。
6. 失败 ⇒ `769(n8)`。

`AllyGuild`（`GuildInfo.cs:1007-1017`）：遍历去重后，**唯一的 `GuildAllList.Add(guild)` 被注释**（`:1016`），只留 `SaveGuildInfoFile()`。
读档 case 3 的 `GuildAllList.Add` 也被注释（`:305`）⇒ 联盟表**永不写入、永不读入**。
`IsAllyGuild`（`:146-160`）/`DelAllyGuild`（`:129-143`）都遍历这张空表 ⇒ 恒 false / 无操作。
`GuildInfo.cs:71` 字段 + `:118` 构造 false；唯一取反点在 `AuthallyCommand.cs:13`（整段注释）。

`ClientGuildBreakAlly`（`Operate.cs:1525-1560`）：非掌门**静默**（零帧）；`FindGuild` 空或 `!IsAllyGuild` ⇒
`SendDefMessage(SM_GUILDMAKEALLY_FAIL, 0)`（**769/0**）；成功支（`770`）因 `IsAllyGuild` 恒 false 不可达。


### 1.5 谁能让 `AllowGuild = true`：唯一写点与它的可达性

全仓 `grep AllowGuild`（区分 `AllowGuildReCall`，那是 `@sadasd` 回城开关，`PlayObject.cs:74`）：

| 位置 | 语义 |
| --- | --- |
| `PlayObject.cs:110` | 字段声明 |
| `PlayObject.cs:903` | 构造 `AllowGuild = false` |
| `PlayObject.Operate.cs:1317` | 加人门（只读） |
| `Modules/GameCommand/Commands/LetGuildCommand.cs:12` | **唯一写点**：翻转 + 绿字 `[允许加入行会]` / `[禁止加入行会]`（`CommandHelp.cs:120-121`） |

它不进库：`WorldServer.cs:1156`/`:1305` 读写的是 `AllowGuildReCall`，不是 `AllowGuild`；`characters` 表无该列。⇒ **纯内存态，登录重置 false**。

`@加入门派` 的可达性（三条独立死路，任一足够让写点不可达）：

1. **权限门**：`LetGuild` 的 `PerMissionMin = 10`（`GameCommands.cs:368`）；部署 `Command.conf [Permission]`（217 行起）
   **没有** `LetGuild` / `Authally` / `Auth` / `AuthCancel` 键 ⇒ 用注册表默认 10。`GameCommand.Handle`（`GameCommand.cs:29-58`）
   在 `Permission < PermissionMin` 时返回 `权限不够!!!`（`CommandHelp.cs:12`）。
2. **登录权限恒 0**（A12）：`PlayObject.cs:1188-1195` 的 `GetHumPermission` 调用被注释，`Server.conf StartPermission=0`，
   AdminList 回填永不执行 ⇒ Release 生产里所有玩家（含管理员）`Permission = 0`。
3. **脚本抬权路径**：只有 NPC 脚本的 `GMEXECUTE` 会临时 `Permission = 10`（`ExecutionProcessingSys.cs:4925-4947`，
   finally 还原）。部署 `Envir` 语料里 `GMEXECUTE` 共 139 行，**0 行是 `加入门派` / `LetGuild` / `允许加入行会`**
   （`E:/MirServer/M2GameSvr/Envir` 全量 GBK 解码扫描）⇒ 也没有脚本能把写点叫起来。

> 另一条不是生产路径的路径：oracle 的 `#if DEBUG` 会在 `GameCommand.Handle` 里把 `PlayerActor.Permission` 直接写成 10
> （`GameCommand.cs:33-38`）。官方构建走 Release（`.github/workflows/main.yml` 的 `dotnet publish -c Release`），
> 所以这条只在 Debug 构建/开发机上成立——**对拍时若用 Debug 版 oracle，A05 会表现为「可用」**，别把这个当成生产事实。

结论：生产里 **`AllowGuild` 永真不了 ⇒ 加人永远 `758/5`**。

### 1.6 配置与部署值

| 键 | oracle 缺省 | 部署值 | 读点 |
| --- | --- | --- | --- |
| `[Setup] GuildWarTime` | `3*60*60*1000`（`GameSvrConf.cs:1447`） | `Server.conf:767` = `7200000`（2 小时） | `ServerConf.cs:644` |
| `[Setup] GuildWarFee` | `30000`（`GameSvrConf.cs:1449`） | `Server.conf:305` = `30000` | `ServerConf.cs:245` |
| `[Setup] GuildMemberMaxLimit` | `200`（`GameSvrConf.cs:1721`） | `Server.conf:769` = `500` | `ServerConf.cs:500`，只被 `IsFull`/`GetMemgerIsFull`（`GuildInfo.cs:1068-1071`）用；**加人门不用它，用硬编码 400** |
| `[Setup] GuildMemberRank` | `行会成员`（`GameSvrConf.cs:1854`） | 未覆盖 | — |

文案与实际时长不一致（事实）：`AddWarGuild` 的两条 `SendGuildMsg` 写死「三个小时」，而部署 `GuildWarTime` 是 2 小时。
部署 NPC 脚本 `Envir/Npc_Def/比奇国王-0122.txt` 的菜单也写「申请行会战争必须支付3万金币」「持续三小时」。
（若走「按意图修」，时长与文案是否对齐需要总监裁定，见 §4.2 的决策点。）

命令名（部署 `Command.conf [Command]`）：`LetGuild=允许加入行会`、`AuthAlly=允许联盟`、`Auth=联盟`、`AuthCancel=取消联盟`。
`@允许联盟`（`AuthallyCommand.cs`）在 oracle 是**真 no-op**：非掌门零帧；掌门体整段注释（含两条 `SysMsg`）⇒ 零帧。

### 1.7 持久化字段（行会信息文件，缺省段名见 `GameSvrConf.cs:1850-1854`）

`SaveGuildFile`（`GuildInfo.cs:384-415`）按固定段序写：`公告` → `敌对行会` → `联盟行会` → `行会成员`。

- 战表项：`+{GuildName} {WarTime - (now - WarTick)}`（**剩余毫秒**；`<=0` 的跳过）；
- 联盟项：`+{GuildName}`（只可能来自 `GuildAllList`，而它恒空）；
- 成员：`#{RankNo} {RankName}` + 逐成员行。

写盘时机：`UpdateGuildFile()`（置脏 + 当场写）；`CheckSaveGuildFile()`（`GuildInfo.cs:525-532`，`BoChanged && >30s`）。
`AddMember`、`AddWarGuild`、`AllyGuild`、`DelAllyGuild` 都各自触发写盘。
`GuildWarList` 到期删除后 `GuildManager.Run` 也 `UpdateGuildFile()`。

### 1.8 已登记偏差（本文只引用，不重做）

| 编号 | 内容 | 与本文关系 |
| --- | --- | --- |
| T-39 | N2 `AddWarGuild` 反置照搬，四情形向量锁死，「将来要修另开 `S-*`」 | A06 的病灶本体 |
| T-54 | N6 先扣钱后判掌门（白扣 `GuildWarPrice` 不退还） | A06 的放大器 |
| T-96⑥② | `GuildAllList.Add` 两处均被注释 ⇒ `IsAllyGuild` 恒 false | A07 的病灶本体之一 |
| T-263 | GM `@联盟` / `@取消联盟` 会长支未建模（`GmWorld` 只读），宿主只 `log_note` | A07 在 Rust 命令层的缺口 |
| T-272 | `@允许天地合一` 的镜像/落库接缝先例（`build_save_record` 回写已修） | A05 的同类接缝先例 |
| T-97 | 行会 `104` 收件人缓存 `PlayObject`（离线条目不投递） | 成功支广播的收件人集合口径 |


## 2. 缺陷定性（逐条给证据）

### 2.1 A05 行会加人：**门挡死**（不是「没服务端」）

- 服务端逻辑完整存在：门链、成功链、帧、落盘全在（§1.2）。
- 死点只有一个：`AllowGuild` 构造 false（`PlayObject.cs:903`），唯一写点 `LetGuildCommand.cs:12` 在生产不可达（§1.5 三条独立死路）。
- 因此**玩家视角**：掌门对任何玩家执行「加人」，永远收到 `758/5`（客户端文案「对方不允许加入行会」）；
  被加的玩家即使站在掌门面前也不会发生任何事。行会只能靠 `@创建行会`（GM/脚本）先建出来，成员一个都进不去。
- 这不是「Rust 没做」，是 oracle 自身把开关锁死；Rust 侧还多一道接缝断点（§3.3 G1），性质不同，不能混算。

### 2.2 A06 宣战：**逻辑写反 ⇒ 功能死**（不是「没服务端」，也不是权限门）

- 服务端两层都在、都可达（NPC 菜单 → 扣钱 → `ReQuestGuildWar`），玩家**能**触发、**会**被扣钱。
- 死点：`AddWarGuild` 的 `if (warGuild.WarTime > 0)`（`GuildInfo.cs:1039`）写反（T-39/N2）：
  首次宣战 `warGuild = default`（`WarTime=0`）⇒ 不建战表；已在战 ⇒ 追加重复条目。
- 读档又把唯一可能的「已在战」来源打死：case 2 用未赋值的 `s20` 取 `WarTime`（§1.3）⇒ 读回恒 0 ⇒ 下一 tick 即结束。
  ⇒ 「已在战」在正常运行中**没有任何可持续的来源**（推断：除非手工改文件把联盟段放到战段前，使 `s20` 带进非零值；
  服务端自己写出的文件段序固定，不会出现）。
- 叠加 N6（T-54）：非掌门/非 0 区也会在判掌门**之前**被扣 30000 金币，不回退。
- **玩家视角（生产）**：掌门在比奇国王处填敌对行会名、付 3 万金币 → 金币减少（`653`），**没有任何其它提示**；
  没有 `SS_207`、没有行会消息、没有战表、重启后也没有战争。非掌门付钱后看到「只有行会掌门人才能申请!!!」且钱不退。

### 2.3 A07 联盟：**被门挡死 + 两处写点被注释**（不是「没服务端」）

- `ClientGuildAlly` 全链在（`Operate.cs:1465-1523`），但三道独立门全关：
  1. `EnableAuthAlly` 构造 false（`GuildInfo.cs:118`），唯一取反点整段注释（`AuthallyCommand.cs:13-20`）⇒ 生产恒 false ⇒ 1044 最多走到 `-4`；
  2. `AllyGuild` 的 `GuildAllList.Add` 注释（`GuildInfo.cs:1016`）⇒ 即使门开，联盟表也永不写入；
  3. 读档 case 3 的 `GuildAllList.Add` 注释（`GuildInfo.cs:305`）⇒ 即使写了文件也读不回来。
- `IsAllyGuild`/`DelAllyGuild` 因此恒 false/空操作 ⇒ 断盟成功支（`770`）不可达，断盟永远 `769/0`。
- **玩家视角（生产）**：两个掌门面对面互相发起「联盟」→ `769/-4`（客户端提示不允许联盟）；
  「解除联盟」→ `769/0`（失败）；`@允许联盟`/`@联盟` 因权限 10 一律 `权限不够!!!`（即使掌门）；
  `@允许联盟` 即便抬权执行也是**空操作**（命令体注释）。联盟功能在客户端界面里表现为**永远失败**。

### 2.4 顺带核出的 oracle 事实（不是新缺陷，但修法要碰到）

| # | 事实 | 证据 | 影响 |
| --- | --- | --- | --- |
| E1 | 加人上限是**硬编码 400**，不是 `GuildMemberMaxLimit`（部署 500） | `Operate.cs:1321` vs `GuildInfo.cs:1068-1071`（`IsFull` 无人用于此处） | 「按意图修」若改动上限，要显式说明用哪个值 |
| E2 | 战时长文案写死「三个小时」，部署配置 2 小时 | `GuildInfo.cs:1035/1049`；`Server.conf:767` | 意图修要决定文案跟随配置还是保持写死 |
| E3 | `AllowGuild` 不进库，登录重置 false | `PlayObject.cs:110/903`；`WorldServer.cs:1156/1305` 只碰 `AllowGuildReCall` | 任何「开关」都只能会话内，重启失效（与原版一致） |
| E4 | Debug 构建给所有人 `Permission=10` | `GameCommand.cs:33-38`；官方发布走 Release（`.github/workflows/main.yml`） | 对拍/真机窗口若用 Debug oracle，A05/A07 会「看起来能用」 |
| E5 | `@允许联盟`（`AuthallyCommand`）对掌门也是零帧空操作 | `AuthallyCommand.cs:9-23` 整段注释 | 意图修要恢复它，否则开关永远打不开 |
| E6 | `SS_207` 单服无客户端接收者 | `WorldServer.cs:885-895` | 任何成功支的「广播」都只在跨服可见；单服只记日志 |


## 3. Rust 现状与差距

### 3.1 生产写点 / 读点

| 字段 | 生产写点 | 生产读点 | 结论 |
| --- | --- | --- | --- |
| `GuildSession.allow_guild`（会话侧） | 只在夹具/GM 命令镜像里出现；**无生产写点** | `guild_cmd::Ctx::allow_guild`（1038 门）；`guild_official` 建会时保留原值 | 恒 false ⇒ 加人恒 `758/5`（与 oracle 生产一致） |
| `GmSession.allow_guild`（GM 镜像） | `gmcmd::let_guild`（`@加入门派` 翻转 + 绿字） | **无任何读点**（全仓 `gm.allow_guild` 0 命中） | **Rust 专有断点**：命令「成功」但会话态不变 |
| `GuildSession.ban_guild_chat` | 无生产写点 | `lib.rs` 的行会聊天门（`SG.guild.ban_guild_chat`） | 恒 true（=允许）；同族接缝 |
| `GmSession.ban_guild_chat` | `gmcmd::ban_guild_chat`（`@禁止行会信息`） | 无 | 同族断点（默认两侧等价，抬权后分叉） |
| `GuildManager` 战表 | `guild_official::war_select` → `world-bevy::GuildManager::request_guild_war` / `GuildState::add_war_guild`；`guild_runtime::run` 到期删除 | `is_not_war_guild` / `is_war_guild` / 面板/存档 | 与 oracle 1:1（含 N2/N6）；已含读档 `WarTime=0` 复刻 |
| 联盟表 | `GuildState::ally_guild` 是**空函数**（连 oracle 的 `SaveGuildInfoFile` 副作用都没有） | `is_ally_guild` / `del_ally_guild` / `ref_member_name` 之外的展示 | 生产不可达；`crates/data` 读档**丢弃**联盟段（对齐 oracle 的 `Add` 注释） |
| 会话 `guild_name/rank_no/rank_name` | 登录物化（`materialize`）、1038 成功、1039 删人、1041 改职位、建会成功 | 各 CM handler / 行会面板 | 正常 |

GM 命令层的三个相关写面（`gmcmd.rs`）：

- `@加入门派`（`let_guild`）：翻转 `GmSession.allow_guild` + 绿字——**不落地**（G1）。
- `@允许联盟`（`authally`）：两侧分支都 `no_frames`，与 oracle 注释体一致（E5）。
- `@联盟` / `@取消联盟`（`auth` / `auth_cancel`）：非掌门零帧（1:1）；**会长支只 `log_note` 点名 `ClientGuildAlly`/`T-263`**——登记不豁免（T-263）。

### 3.2 帧面（`guild_cmd.rs` / `guild_frames.rs`）

- 1038：`757`（直发）或 `758(nC)`；成功链 `750(61) → 42(165) → 100(252)`，全部对目标会话；`SS_207` 只落 `GuildServerEvent`（日志/判据）。
  nC 门序、400 上限（`crates/world-bevy::guild::GUILD_RANK_LIST_LIMIT`）、`GetRankName` 的 `750` 来源都已复刻；
  成功路径用夹具置 `allow_guild=true` 覆盖（`guild_cmd.rs` 单测 + `lib.rs` 的 `zonek_guild_add_member_*`）。
- 1044：面前对象无行会/未回面 ⇒ `769/-1`；过门 ⇒ `769/-4`（生产唯一形态）；`-2/-3/768` 不可达、不建模（注释写明）。
- 1045：非掌门零帧；掌门 ⇒ `769/0`（不是 771）；`770` 不可达。
- 宣战：`653(152) → 42(165) → 100(252) → 104(255)` 的优先级序在 `guild_official.rs` 模块头固化；成功支的两条 `SS_207` 单服只记日志。

### 3.3 差距清单（Rust 专有，按修法依赖排序）

| # | 差距 | 后果 | 证据 |
| --- | --- | --- | --- |
| G1 | `@加入门派` 只改 `GmSession.allow_guild`，无回写 | **即使恢复权限**（A12 修复 / 脚本 `GMEXECUTE` / admin 通道），`@加入门派` 会回绿字但 1038 仍恒 `758/5`——比 oracle 更死 | `gmcmd::let_guild`；全仓无 `gm.allow_guild` 读点；`lib.rs::apply_pending_gm_guild_commands` 只处理建/删/退会 |
| G2 | `@禁止行会信息` 同族断点（镜像不被聊天门读） | 抬权后「禁止行会信息」绿字但不生效；默认态两侧一致（true=允许） | `gmcmd::ban_guild_chat`；`lib.rs` 行会聊天门读 `GuildSession.ban_guild_chat` |
| G3 | `@联盟`/`@取消联盟` 会长支未建模（T-263） | 命令层永远零帧 + note；客户端 1044/1045 路径不受影响 | `gmcmd::auth` / `auth_cancel`；T-263 |
| G4 | `GuildState::ally_guild` 空函数（连落盘副作用都没有） | 当前不可达；若意图修只改门不改这里，联盟仍不会入表 | `crates/world-bevy/src/guild.rs` 的 `ally_guild`；`crates/data` 读档丢弃联盟段 |
| G5 | 战表模型与默认臂共用（`request_guild_war` / `add_war_guild` / 读档） | 意图修必须两臂共存：默认臂保持 N2/N6，意图臂走新路径，不能就地改共享函数 | `world-bevy::GuildManager::request_guild_war`；`guild_runtime` 读档注释「oracle 残留 s20」 |
| G6 | 战时长文案写死「三个小时」 | 与 E2 同源；意图修要决定文案是否跟配置 | `GuildState::add_war_guild` 的两条消息 |

> **G1 是本文最重要的新事实**：`guild_cmd.rs` 模块头写的「`allow_guild` 唯一生产写点是 GM `@Letguild`，本仓未接 ⇒ 恒 false」
> 在**结果上**仍然成立，但原因已过时——命令本体已经接了（`gmcmd.rs`），断的是**回写这一跳**。
> 这意味着 A05 的修法不能只做「放开权限」，必须同时补一条 `GmSession → GuildSession` 的落地（或把 1038 门改成读 GM 镜像，二选一，见 §4.1）。


## 4. 修法选项与玩家可见后果（**只列，不替总监定**）

三个动作各有三种打法：**A 按 oracle 字面**（行为不动）、**B 按意图修**（`S-*` 登记反向偏差）、**C 开关两臂**（缺省 = 字面）。
每项下列出「要动什么 / 玩家会看到什么 / 风险」。最后给跨项组合与需要裁定的点。

### 4.1 A05 加人

**A. 按 oracle 字面（现状即等价）**
- 要动：无（可选：把 `guild_cmd.rs` 模块头那句「本仓未接」改成「命令已接、回写未接」，避免误导后续派工）。
- 玩家：**加人永远失败**（758/5）；行会建了也进不去人。
- 风险：G1 是**潜在分叉**——一旦有人修 A12/给权限，Rust 与 oracle 行为不同（Rust 回字面但会话不变）。字面臂也建议补 G1 以消除分叉，见 4.4。

**B. 按意图修（S-*）**——三步缺一不可：
1. **开关可达**：决定 `@加入门派` 由谁执行（见 4.5 D1/D2）。候选：恢复 A12（AdminList/GetHumPermission）⇒ GM 可开；或把 `LetGuild` 的 `PerMissionMin` 从 10 降到 0（玩家自助，**契约变更**）；或建会/入会时默认允许。
2. **回写**（G1）：`GmSession.allow_guild` 落回 `GuildSession.allow_guild`（或用 `apply_pending_gm_*` 同法）。
3. **1038 门**保持不变（读会话 `AllowGuild`）。
- 玩家：被加人者可先 `@加入门派` 开绿灯，掌门面对他加人成功（757 + 750/42/100，绿字「你已加入行会: … 当前封号为: …」），行会面板列出成员，重启仍在（成员写 .txt）。
- 风险：权限/契约变更影响所有 perm-10 命令（不止加人）；Debug 构建会遮住问题（E4）。

**C. 开关两臂**
- 缺省 = A（字面，758/5）；`MIR2_GUILD_INTENT=1` 或 Server.conf 新键 = B。
- 玩家：缺省无变化；开窗后见 B。
- 风险：两臂共用同一会话字段，切换语义要在启动期固定（不支持热切）；判据要两套。

### 4.2 A06 宣战

**A. 按 oracle 字面（现状即等价）**
- 要动：无。
- 玩家：掌门付 3 万金币，**钱没了、仗不打**；非掌门被白扣后看到「只有行会掌门人才能申请!!!」。
- 风险：这是「付费但零效果」，玩家会当成服 bug 报上来；需要一个对外口径（公告/客服口径）。

**B. 按意图修（S-*）**——三处一组，按需取子集：
- B1 **N2 反置**：未在战才建战表项；已在战则刷新计时（或按 oracle 注释意图「重复宣战重置三小时」）。功能立刻可用，但重启丢战（读档 `WarTime=0`）、非掌门仍白扣。
- B2 **+读档**：case 2 用剩余毫秒正确取 `WarTime`（修 `s20`），重启后战继续。
- B3 **+N6**：先判掌门/0 区/目标，再扣钱（非掌门不再白扣；与 T-54 登记相反）。
- 成功支另需：`SS_207` ×2（单服无客户端帧）、双方战表、`104` 两条消息、落盘 `+名 剩余`。
- 玩家（B1+B2+B3）：宣战成功 → 双方行会收到「***X行会战争开始(三个小时)」，战表存在、重启后继续，到期收到「***X行会战争结束」；非掌门不再掉钱。
- 风险：T-39/T-54 的既有向量与「照搬」登记要改成两臂；T-39 明确写了「将来要修另开 `S-*`」——流程上要先立 `S-*` 号。

**C. 开关两臂**：缺省 = A（N2/N6/读档全照搬，T-39/T-54 向量不动）；开关 = B3（完整意图）。判据两套。

### 4.3 A07 联盟

**A. 按 oracle 字面（现状即等价）**
- 要动：无。
- 玩家：联盟永远失败（`769/-4` 或 `-1`）；断盟失败（`769/0`）；`@允许联盟` 无效果。

**B. 按意图修（S-*）**——**四处一组**，缺一不可：
- B1 **同意开关可开**：恢复 `AuthallyCommand` 的翻转 + 两条绿字（E5），并解决它的权限可达性（同 D1；注意 `EnableAuthAlly` **不进库**，登录重置 false ⇒ 每次上线都要重开，意图修要不要持久化是决策点 D6）；
- B2 **联盟表写入**：`AllyGuild` 的 `Add`（`GuildInfo.cs:1016`）+ 读档 case 3 的 `Add`（`:305`）；
- B3 **成功/断盟支**：`768`/`770`、双方 `104` 文案（逐字节）、`RefMemberName` 的 `42`、`SS_207`、落盘 `+名`；
- B4 **Rust 命令层**：G3（`@联盟`/`@取消联盟` 会长支，从 log_note 升级为真实调用），以及 G4（`ally_guild` 空函数补 `Add` + 落盘）。
- 玩家：A 会掌门 `@允许联盟`（或恢复后的入口）开绿灯 → 与 B 会掌门面对面互相发起 → 双方收到「X行会已经和您的行会联盟成功。」、行会名刷新、联盟关系落盘（重启后若 B2 顺带读了回来则保留）；断盟同理，收到两条解除文案。
- 风险：**联盟与战态互斥**（`IsNotWarGuild` 双方门）；若同时开 A06 意图臂，要先定「联盟中能否宣战/宣战中能否联盟」的期望。另：`@允许联盟` 的权限问题是与 A05 同一颗钉子（D1），**不解决它，B2/B3 修完联盟仍然不可用**。

**C. 开关两臂**：缺省 = A；开关 = B1–B4。判据两套。

### 4.4 跨项组合（三条路线，供选择）

1. **只补接缝（最小、零玩家可见变化）**：先落 G1（allow_guild 回写）+ G2（ban_guild_chat 回写）+ G3（联盟命令会长支）+ G4（联盟模型补写面）。
   缺省行为仍是 oracle 字面（权限 0 ⇒ 谁也用不了），**但将来任何 A12/意图修都不会再踩 Rust 专有断点**。
   玩家：无变化。风险：低。判级：L（构造级 + 现有用例不红）。
2. **直接意图修（一个开关三件事）**：S-* + 开关，一次把 A05/A06/A07 的意图臂做完。
   玩家：三件玩法全部可用。风险：高（金钱、持久化、跨重启、广播、权限契约都动）；需要 R 级窗口与双栈对拍。
3. **混合**：先 1 再 2；或先只做 A06（不需要权限，NPC 入口就可达、不依赖 `@命令`），A05/A07 等权限裁定。
   注意 **A06 是三者里唯一不被权限门挡住的**（入口是 NPC 菜单），若想先给玩家一件完整玩法，A06 代价最低。

### 4.5 需要总监裁定的点（本文不定）

| # | 问题 | 影响 |
| --- | --- | --- |
| D1 | `@加入门派`/`@允许联盟` 的可达性怎么解决：恢复 A12 / 降 `PerMissionMin` 到 0（契约变更）/ 加非命令入口 / 维持不可达 | 决定 A05、A07 能否按意图修；契约变更需 Owner 目标层授权 |
| D2 | A05 的开关语义：本人开（oracle）/ GM 开 / 建会即开 | 决定帧面与判据 |
| D3 | A06 意图修取 B1 / B1+B2 / B1+B2+B3 | 决定是否动 N6（T-54 反向）与读档 |
| D4 | 战时长与文案：配置 2h vs 文案「三个小时」 | 玩家可见文案 |
| D5 | 联盟同意是否持久化（oracle 不持久化，登录重置） | 玩法体验与落盘面 |
| D6 | 开关形态与默认值（环境变量 / Server.conf 键；缺省必须 oracle 字面） | 契约与部署 |
| D7 | G2（`@禁止行会信息`）是否并入同一接缝卡 | 范围 |


## 5. 判据草案与牙

### 5.1 分级（按判据分级 R/L）

| 工作 | 建议分级 | 理由 |
| --- | --- | --- |
| 接缝补齐（G1/G2/G3/G4，缺省行为不变） | **L** | 权限 0 下玩家不可达；构造级用例可全覆盖；但仍要在 review 里写明「谁在什么条件下能触发」 |
| A06 意图臂（开关） | **R** | 真实金钱、跨重启持久化、行会消息广播、到期删除；必须真机双栈 + 影子 GuildBase |
| A07 意图臂（开关） | **R** | 持久化联盟、双向消息、与战态互斥、重启行为 |
| A05 意图臂（开关） | **R**（若动权限/契约）；否则 L | 权限契约变更属对外契约，需 Owner 目标层授权 |

### 5.2 向量与牙（每条「改坏必须红」）

**接缝卡（S1/S2/S3）**

| 用例 | 断言 | 牙（改坏点） |
| --- | --- | --- |
| `gm_let_guild_lands_on_guild_session` | GM（perm 10）执行 `@加入门派` ⇒ 绿字 `[允许加入行会]`，且 `SessionGround.guild.allow_guild == true`；再执行一次回 false + `[禁止加入行会]` | 只翻 `GmSession` 不回写 ⇒ 红；回写方向写反 ⇒ 红 |
| `add_member_after_gm_let_guild_reaches_757` | 上一条之后，1038 成功链 `757 → 750 → 42 → 100`，目标会话 `guild_name/rank_no/rank_name` 正确 | 门改回恒 false ⇒ 红；帧序调换 ⇒ 红 |
| `gm_ban_guild_chat_lands_on_chat_gate` | `@禁止行会信息` 后该玩家 `104` 断流，再开恢复 | 只翻镜像 ⇒ 红 |
| `gm_auth_master_path_enters_client_guild_ally` | 掌门 + 互面 + 对方有会 ⇒ `769/-4`（与客户端 1044 同形态）；非掌门零帧 | 会长支改回 `log_note` ⇒ 红；note 还在 ⇒ 红（note 只允许出现在跨服/未建模分支） |
| `ally_model_add_and_reload`（仅模型） | `ally_guild` 入表 + 落盘 `+名`；读档按（意图臂的）`Add` 恢复 | `ally_guild` 回空函数 ⇒ 红；读档丢弃 ⇒ 红 |

**A06 意图臂（S4，两臂各一套）**

- 默认臂（不变）：T-39 四情形（未战/首次/重复/到期）+ T-54 三白扣向量原样全绿。
- 意图臂：①首次宣战 ⇒ 战表一条、`WarTick=now`、`WarTime=cfg`、双方各一条、两条 `104` 文案逐字节；②重复宣战 ⇒ 按 D3 选定语义（刷新/无视）断言；③到期 ⇒ `***X行会战争结束` + 删除 + 落盘；④重启 ⇒ 读回剩余毫秒继续；⑤非掌门 ⇒ 红字 + **不扣钱**（B3）；⑥非 0 区 ⇒ 红字；⑦目标不存在 ⇒ NPC 层红字、不扣钱。
- 牙：`war_time` 恒 0 ⇒ 红；`400`/上限值换错 ⇒ 红；消息文案改字 ⇒ 红；把扣钱挪到掌门判定之后但只改一处（两臂串味）⇒ 两臂各红一条。

**A07 意图臂（S5，两臂各一套）**

- 默认臂：现有 `zonek_guild_del_member_self_delete_and_ally_forms` 的 `769/-4`、`769/0` 断言不变。
- 意图臂：①`@允许联盟` 翻转 + 两条绿字；②双掌门互面 + 双方已开 ⇒ `768`、双方 `104` 文案逐字节、`42` 刷新、联盟落盘；③断盟 ⇒ `770` + 两条解除文案 + 双向删除 + 落盘；④门序：未开 ⇒ `-4`、非掌门 ⇒ `-3`、战中 ⇒ `-2`、无会/未回面 ⇒ `-1`；⑤重启后联盟按 D5 断言；⑥`@联盟`/`@取消联盟` 会长支与 1044/1045 同源实现（不许两套逻辑）。
- 牙：两处 `Add` 任一注释 ⇒ 红；`104` 文案改字 ⇒ 红；`EnableAuthAlly` 门删掉 ⇒ `-4` 用例红。

**A05 意图臂（S6）**：权限/契约按 D1 定；成功链同 §5.2 第二行；再加「被加人者离线/不面朝/已有会/已是成员/rank 满 400」五条码位断言（1/2/2/3/4/5 顺序）。

### 5.3 证据留痕

- 红→绿：每条牙先给出「改坏后失败输出」再复原（red log 入卡面 work）。
- 两臂：同一 test binary 的默认臂用例与意图臂用例分别跑，报告两套计数（不许只跑意图臂）。
- 文档锚门：`python -I -B tools/hygiene/docs_anchor_gate.py --prose --base <目标 ref>`（rc=0 才算过；rc=2 是「判不了」，按失败处理）。
- R 级窗口：影子 `GuildBase`（`GuildList.txt` + `<名>.txt`）+ 双栈对拍；A06/A07 的窗口命令与场景在实现卡里给，不在设计件里写死。

## 6. 建议提交切分与依赖车道

### 6.1 切分（6 张卡，可合并）

| 序 | 卡（建议名） | 内容 | 分级 | 依赖 |
| --- | --- | --- | --- | --- |
| S1 | `guild-gm-writeback` | G1 + G2：`GmSession` 的 `allow_guild` / `ban_guild_chat` 落地（`apply_pending_gm_*` 同法），默认行为不变 | L | 无 |
| S2 | `guild-ally-master-path` | G3：`@联盟`/`@取消联盟` 会长支从 `log_note` 升级为真实调用（抽出 `guild_cmd` 的会话层实现复用；gmcmd 只投 `pending_*`） | L | 无（T-263 收口） |
| S3 | `guild-ally-model-write` | G4 + 读档 `Add`（模型层，缺省仍不可达） | L | 无 |
| S4 | `guild-war-intent` | A06 意图臂（开关；B1–B3 按 D3） | R | 无（入口是 NPC） |
| S5 | `guild-ally-intent` | A07 意图臂（开关；B1–B4） | R | S2、S3、D1 |
| S6 | `guild-addmember-intent` | A05 意图臂（开关；权限按 D1） | R/L | S1、D1 |

**单提交粒度**：每张卡内按「模型 → 宿主接线 → 用例/牙 → 白名单登记（S-* / T-* 更新）」切小步；每个提交可构建。

### 6.2 依赖车道

- **A12 权限卡**（`GM 权限恒 0`，`oracle-broken-features` 的 A12 行）：S5/S6 的「命令可达性」依赖它或 D1 的替代方案。
  没有它，S5/S6 只能做成「缺省关闭的开关」，且开启后仍需要另一种入口才能叫起来。
- **T-263**：S2 是它的收口；S2 之后 `gmcmd` 的 `auth_note` 断言要改（note 不得再出现在会长支）。
- **T-97（104 收件人缓存）**：A06/A07 意图臂的 `104` 收件人集合按既有缓存口径，不另立。
- **G11 跨服**：单服部署下 `SS_207` 只记日志（E6）；若将来多区，联盟/战表要补跨服同步，不在本批。
- **契约**：D1 若选「降 `PerMissionMin` 到 0」，属对外契约变更（部署 `Command.conf` 语义变化），需 Owner 目标层授权。


## 7. 读码范围与没来得及看的

### 7.1 读了什么（逐行/逐段）

| 面 | 文件 / 符号 |
| --- | --- |
| oracle 加人 | `PlayObject.Operate.cs::ClientGuildAddMember`；`GuildInfo.cs::AddMember` / `IsMember` / `GetRankName` / `UpdateGuildFile` / `SaveGuildFile` |
| oracle 宣战 | `GuildOfficial.cs::ReQuestGuildWar`；`PlayObject.Base.cs::ReQuestGuildWar`；`GuildInfo.cs::AddWarGuild` / `IsNotWarGuild` / `IsAllyGuild` / `EndGuildWar` / `LoadGuildFile`（case 2/3）；`GuildManager.cs::Run`；`SystemModule/Data/WarGuild.cs` |
| oracle 联盟 | `PlayObject.Operate.cs::ClientGuildAlly` / `ClientGuildBreakAlly`；`GuildInfo.cs::AllyGuild` / `DelAllyGuild` / `IsAllyGuild` / `SendGuildMsg` / `EnableAuthAlly`；`AuthallyCommand` / `AuthCommand` / `AuthCancelCommand` |
| oracle 权限/命令 | `GameCommand.cs::Handle`（含 `#if DEBUG`）；`GameCommands.cs` 权限注册；`CommandSystem.cs`；`CommandHelp.cs`；`ExecutionProcessingSys.cs::ActionOfGmExecute` |
| oracle 配置/部署 | `GameSvrConf.cs` / `ServerConf.cs` 的 Guild 键；部署 `Server.conf` / `Command.conf` / `Envir/Npc_Def/比奇国王-0122.txt`；`Envir` 全量 `GMEXECUTE` 扫描 |
| Rust | `bins/game-svr/src/guild_cmd.rs`（模块头 + `Ctx::add_member` / `finish_add_member` / `ally` / `break_ally`）、`guild_frames.rs`、`guild_official.rs`（模块头 + `war_select` / `war_events_to_frames`）、`guild_runtime.rs`、`gmcmd.rs`（`let_guild` / `authally` / `auth` / `auth_cancel` / `GmSession`）、`lib.rs`（`SessionGround` / `apply_pending_gm_guild_commands` / 聊天门 / `zonek_guild_*` 用例）、`crates/world-bevy/src/guild.rs`、`crates/data/src/guild.rs`、`crates/data/src/guild_castle.rs` |
| 台账 | `whitelist.md` T-39 / T-54 / T-96⑥② / T-97 / T-263 / T-272（引用不重做）；`docs/gm-batch-5a-guild-20261023.md`；`docs/m3-remaining-inventory-20261022.md` C-16 |

### 7.2 没来得及看的 / 未核

- **冻结核客户端**是否会从 UI 发 `CM_GUILDALLY` / `CM_GUILDBREAKALLY` / `CM_GUILDADDMEMBER`：仓内只有 BotSrv 夹具发送（标注「M3⑧ 夹具最小驱动新增」）；
  推断：原版客户端行会面板的「联盟/解除/加人」按钮会发这三条，但本仓无法验证冻结客户端。
- `GuildManager.Run` 的调度频率（线程 timer 还是主循环）：只影响战争到期的延迟量级，不影响「战不会成立」的结论。
- `RefShowName` / `42` 的 ±range 与 500ms 缓存的细节：按 T-287 残余 #18 口径引用，本文未重核。
- 多区（`ServerIndex != 0`）下的联盟/战表行为：单服部署不涉及；只核了 `ReQuestGuildWar` 的 `ServerIndex` 门。
- 部署 `Envir/AdminList.txt` 的内容没有读（A12 已给出「1 条但永不生效」的结论）。
- `GuildConf` 的持久化面：`[Guild]` 段存 BuildPoint / Aurae / Stability / Flourishing / ChiefItemCount（`GuildConf.cs:18-31`），**`EnableAuthAlly` 不在内** ⇒ 联盟同意态不落盘。

## 8. 门禁记录

- 本文是设计件，**不在** `tools/hygiene/docs_anchor_registry.toml` 的注册表里；按项目口径仍跑一遍锚门留痕：
  命令 `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base 90f62ca00`，退出码见文末提交报告（rc=0 才算过；rc=2 按失败处理）。
- 未跑构建 / 测试 / clippy / fmt：本分支只有文档改动，且总监门窗口内（按派工要求不构建）。
- oracle 行锚全部由 `sed -n` 带行号复核过（每条都在其 `path:line` 上）；Rust 高 churn 文件（`bins/game-svr/**`、`crates/world-bevy/**`）
  一律**符号锚**，不写行号。
- 反斜杠自检：`python -I -B -c "print(open('docs/issues/openmir2-guild-batch-design.md','rb').read().count(bytes([92])))"` 应为 0。
