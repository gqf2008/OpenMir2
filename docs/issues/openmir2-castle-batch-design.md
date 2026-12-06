# 攻城族设计件：A08 攻城申请/攻城战/城堡管理 · A09 雇佣守卫/弓箭手 · A10 沙巴克成员折扣

> **卡**：`openmir2-castle-batch-design`（作者 `openmir2-84`，总监 `opc-fb` 派工 2026-12-06）
> **性质**：**设计件，只读分析**：没有写产品代码、没有改测试、没有跑任何构建/测试；本文是本分支唯一的改动。
> **基线**：从 `walgit/master` = `984b13957e1da0afd110a3a9ff55e3da43dfae3b` 切出。
> **来源**：`E:/OPC/docs/handoffs/oracle-broken-features-20261205.md` 的 A08/A09/A10 行（第 25–27 行）与第 96 行第 1 条建议（「修；拆行会/攻城两批；先真机复现」）；
> 上下游既有件：`docs/castle-official-gate-20261025.md`、`docs/castle-siege-t127-frames-20261025.md`、`docs/design-castle-persistence-20261021.md`；
> 白名单 T-38 / T-40 / T-127 / T-131 / T-137 / T-138 / T-140 / T-152（只引用，不重做）。
> **口径**：没读码的不下结论；推断一律标「推断」；判「已有」必须看到生产写点（测试/fixture 不算）。
> **范围**：**不含行会族（A05/A06/A07）**——由 `openmir2-guild-batch-design` 承接；不含跨服（`ServerIndex != 0`）行为，单服部署不涉及。

## 0. 一句话

攻城族的玩家面被**同一个结构性缺陷**整体钉死：`CastleManager` / `BaseObject.Castle` 全部以接口
`IUserCastle` 暴露，而调用方（`PlayObject`、`GuildOfficial`、`CastleOfficial`、GM 命令）传的实参
都是 `IGuild` / `IPlayerActor` 静态类型 ⇒ C# 重载决议只能看见接口成员 ⇒ **10 个
`throw new NotImplementedException()` 桩**恒被选中，真实实现所在的 `GuildInfo` / `PlayObject`
重载**永远选不中**；异常被外层 `catch` 吞掉 ⇒ 申请攻城、GM 授城、自动占领、金库提取/上缴、
雇佣守卫**全部「命令有响应、零效果」**。叠加第二层：部署 `SabukW.txt` 的 `OwnGuild=` 为空，
且初始化相位（`CastleMgr.Initialize` 早于 `GuildMgr.LoadGuildInfo`）让 `MasterGuild` 即使有
`OwnGuild` 也解析成 null ⇒ 沙巴克**永无主**，A10 折扣与城堡管理菜单的掌门分支随之全死。
A09 的雇佣是**独立的第二个 bug**（`Substring` 长度实参传错），但它要求城主在位才走得到。

Rust 已把这一切 1:1 照搬成模型层的 **N1 no-op 分支**（T-38/T-40/T-131/T-138），而且**模型层的
真实现大多已写好**（`UserCastle::get_castle` / `add_attacker_info` / `run` 每日开战 / 门墙修理 /
金库...），只是生产路径从不调用 ⇒ 本设计件的核心结论：**"接口桩改实现"在 Rust 侧主要不是重写
玩法，而是把已建模的真实现接回生产调用点**（4 个调用方 + 1 个开机再解析），再按 S1..S6 切片。

## 1. oracle 事实（冻结面，逐条 file:line）

### 1.1 玩家入口与帧面总表

| 动作 | 客户端入口 | 服务端入口（oracle 锚） | 帧面 | 跨服 |
| --- | --- | --- | --- | --- |
| 申请攻城 | 行会 NPC 脚本 `@@requestcastlewarnow<n>`（部署比奇国王脚本） | `GuildOfficial.ReQuestCastleWar`（`src/GameSrv/Npc/GuildOfficial.cs:206-239`） | 红字 `100 SM_SYSMESSAGE`(252)；成功支本该扣件 + `~@request_ok` + `SS_212`（全部被吞） | `SS_212`（成功支） |
| 每日开战 | 无（定时） | `UserCastle.Run`（`src/M2Server/Castle/UserCastle.cs:340-376`） | 全服 `[{城} 攻城战已经开始]`；门帧 216/217 | `SS_212` / `SS_204` |
| 占领 | 无（站皇宫触发） | `PlayObject.Run` 的每秒块（`src/M2Server/Player/PlayObject.Message.cs:320-334`） | 全服 `[{城} 已被 {会} 占领]`；结束广播 | `SS_211` / `SS_204` |
| 城门/修理/金库 | 城堡管理员菜单（`@openmaindoor` / `@repairdoornow` / `@@withdrawal` …） | `CastleOfficial.UserSelect`（`src/GameSrv/Npc/CastleOfficial.cs:93-260`） | `RM_MENU_OK` / 门墙 `RM_*`（216/217） | — |
| 雇佣弓箭手/守卫 | 菜单 `@hirearchernow1..12` / `@hireguardnow*` | `src/GameSrv/Npc/CastleOfficial.cs:227-238` → `HireGuard`(`:264`) / `HireArcher`(`:311`) | 绿字「雇佣成功.」/ 红字 | — |
| 成员折扣 | 商店购买 | `Merchant.GetUserPrice`（`src/GameSrv/Npc/Merchant.cs:767-782`） | 价格数值（无帧） | — |

> 入口脚本：部署 `Envir/Npc_def/沙巴克城堡管理-0150.txt` 有 `@hirearchernow1..12`（第 71–75 行一带）；
> **没有** `@hireguardnow*`（`grep -a hireguardnow` 0 命中）⇒ 部署下守卫雇佣的脚本入口不存在，
> 弓箭手雇佣可达脚本分支但被 `Substring` 打掉（推断：其它部署若带该标签，守卫分支同病，未核）。

### 1.2 核心事实：接口重载错配（10 个桩 vs 真实实现）

`IUserCastle`（`src/Modules/SystemModule/Castles/IUserCastle.cs:8-155`）声明这 10 个方法；
`UserCastle`（`src/M2Server/Castle/UserCastle.cs:16`）把**接口签名版实现成 throw**，
把真实逻辑写在 `GuildInfo` / `PlayObject` 具体重载里：

| 接口方法（桩） | 桩行 | 真实实现所在重载 | 真实实现行 | 生产调用点（静态类型 ⇒ 落桩） |
| --- | --- | --- | --- | --- |
| `WithDrawalGolds(IPlayerActor,int)` | `src/M2Server/Castle/UserCastle.cs:599-602` | `WithDrawalGolds(PlayObject,int)` | `:814-848` | `src/GameSrv/Npc/CastleOfficial.cs:157`（`Castle` 字段类型 `IUserCastle`，见 `BaseObject.cs:153`） |
| `GetCastle(IGuild)` | `:644-647` | `GetCastle(GuildInfo)` | `:539-562` | `PlayObject.Message.cs:329`、`src/Modules/GameCommand/Commands/ChangeSabukLordCommand.cs:39` |
| `AddAttackerInfo(IGuild)` | `:670-673` | `AddAttackerInfo(GuildInfo)` | `:998-1014` | `src/GameSrv/Npc/GuildOfficial.cs:219`（`MyGuild` 类型 `IGuild`，见 `src/Modules/SystemModule/Actors/IPlayerActor.cs:263`） |
| `CanGetCastle(IGuild)` | `:675-678` | `CanGetCastle(GuildInfo)` | `:517-537` | `PlayObject.Message.cs:327` |
| `CheckInPalace(int,int,IPlayerActor)` | `:707-710` | `CheckInPalace(int,int,PlayObject)` | `:664-668` | `PlayObject.Operate.cs:371` |
| `ReceiptGolds(IPlayerActor,int)` | `:911-914` | `ReceiptGolds(PlayObject,int)` | `:850-888` | `src/GameSrv/Npc/CastleOfficial.cs:179` |
| `IsAttackAllyGuild(IGuild)` | `:1040-1043` | `IsAttackAllyGuild(GuildInfo)` | `:486-500` | —（本批无生产调用点） |
| `IsAttackGuild(IGuild)` | `:1045-1048` | `IsAttackGuild(GuildInfo)` | `:502-515` | `PlayObject.Message.cs:325` |
| `IsDefenseAllyGuild(IGuild)` | `:1050-1053` | `IsDefenseAllyGuild(GuildInfo)` | `:614-627` | — |
| `IsDefenseGuild(IGuild)` | `:1055-1058` | `IsDefenseGuild(GuildInfo)` | `:629-637` | — |

为什么必然落桩（三层，缺一不可）：
1. **接收者静态类型是接口**：`CastleManager.GetCastle/Find/InCastleWarArea` 的返回类型都是 `IUserCastle`
   （`CastleManager.cs:21/38/50/194`）；`BaseObject.Castle` 也是 `IUserCastle`（`BaseObject.cs:153`）。
   C# 在接口类型接收者上做重载决议时**只看接口成员** ⇒ 具体类里的 `GuildInfo` 重载不可见。
2. **实参静态类型也是接口**：`IPlayerActor.MyGuild` 的类型是 `IGuild`（`src/Modules/SystemModule/Actors/IPlayerActor.cs:263`），
   `PlayObject.MyGuild` 实现也是 `IGuild`（`PlayObject.cs:249`）⇒ 即使接收者换成 `UserCastle`，
   `AddAttackerInfo(IGuild)` 仍会被选中。
3. **异常被吞**：`GuildOfficial.UserSelect` 的 catch（`src/GameSrv/Npc/GuildOfficial.cs:100-103`）、
   `CastleOfficial.UserSelect` 的 catch（`src/GameSrv/Npc/CastleOfficial.cs:258-261`）、`PlayObject.Run` 的
   catch、`ChangeSabukLordCommand` 的 catch 各自吞掉异常 ⇒ 玩家侧表现为「点了、没反应」。

### 1.3 部署与初始化相位（永无主的另两层）

- 部署 `E:/MirServer/M2GameSvr/Castle/Castle/SabukW.txt:3` 是 `OwnGuild=`（空）；
  `CastleConf.LoadConfig` 以空串读入（`src/M2Server/Castle/CastleConf.cs:18`）。
- `UserCastle.LoadConfig` 里 `MasterGuild = SystemShare.GuildMgr.FindGuild(OwnGuild)`
  （`src/M2Server/Castle/UserCastle.cs:230-232`）。
- 初始化序：`src/GameSrv/GameApp.cs:213` `CastleMgr.Initialize()` →（`:245`）`GuildMgr.LoadGuildInfo()`
  →（`:246`）`CastleMgr.LoadCastleList()`。**城堡配置解析早于行会装载** ⇒ 即使 `OwnGuild`
  非空，`FindGuild` 也是 null；`LoadCastleList` 只跑 `new UserCastle(行)`（ctor 不调 `LoadConfig`）
  ⇒ `MasterGuild` 保持 null。
- 结论：`MasterGuild` 唯一可能非 null 的路径是运行期 `GetCastle(GuildInfo)`（`:539`），而它不可达
  （§1.2）⇒ **oracle 里沙巴克在任何时刻都无主**，与手写部署值无关。登记见白名单 T-131。

### 1.4 归属链（占领的判定与生效）

- 触发：`PlayObject.Run` 每秒块（`PlayObject.Message.cs:320-334`）：`castle = InCastleWarArea(this)`
  （`:286`）→ `UnderWar && Envir == PalaceEnvir && MyGuild != null` →
  `!IsMember(this)`（`IsMember(IPlayerActor)` **真实**，走 `IsMasterGuild(IGuild)` 真实实现
  `src/M2Server/Castle/UserCastle.cs:639-642`）→ `IsAttackGuild(MyGuild)`（**桩**，第一步就抛）⇒ 整链被吞。
- `CanGetCastle(GuildInfo)`（`:517-537`）：`(now - StartCastleWarTick) <= GetCastleTime` ⇒ false；
  皇宫图（`PalaceEnvir`，0,0 半径 1000）里**所有**玩家必须 `!Death && MyGuild == guild`。
- `GetCastle(GuildInfo)`（`:539-562`）：`MasterGuild = Guild; OwnGuild = Guild.GuildName;
  ChangeDate = now; SaveConfigFile();` 旧/新行会各 `RefMemberName()`；全服
  `[{0} 已被 {1} 占领]`（`SendBroadCastMsgExt`，`MsgType.System`）；`SS_204`；`LogService.Info`。
- `InPalaceGuildCount()` 返回的是 `AttackGuildList.Count`（`:604-607`，命名与语义不符，已登记）。
- `StopWallconquestWar`（`:577-597`）里 `GetMapOfRangeHumanCount(...)` 返回值被丢弃 ⇒ `ListC`
  恒空 ⇒ 换 PK 状态/随机移送玩家的循环**从不执行**（照搬事实，T-127 族）。

### 1.5 申请攻城（AddAttackerInfo 链）

`GuildOfficial.ReQuestCastleWar`（`src/GameSrv/Npc/GuildOfficial.cs:206-239`）：
下标解析（`< 0 ⇒ 0`）→ `PlayObject.IsGuildMaster() && !Castle.IsMember(PlayObject)` →
`CheckItems(Config.ZumaPiece)`（部署 `Server.conf:95` `祖玛头像`）→ `Castle.AddAttackerInfo(MyGuild)`
（**桩**，抛）⇒ 成功支（`SendDelItems` + `DelBagItem` + `GotoLable("~@request_ok")`，`:222-226`）
与 `else` 红字（`:227`）全部不可达；掌门+有令时玩家看到的是**零帧、零扣件**。

`AddAttackerInfo(GuildInfo)`（`:998-1014`，真实实现，但不可达）：
`InAttackerList` 查重 → `AttackDate = M2Share.AddDateTimeOfDay(now, StartCastleWarDays)` +
`AttackWarList.Add` + `SaveAttackSabukWall()` + `SS_212`。
**照搬的 oracle 怪行为**：`AddDateTimeOfDay` 函数体整段注释，最后只 `return DateTime.Now`
（`src/M2Server/M2Share.cs:458-493`）⇒ `StartCastleWarDays` 不生效，申请日 = 当天。
申请表落盘：`src/M2Server/Castle/UserCastle.cs:243-296`，路径 `Castle/<ConfigDir>/AttackSabukWall.txt`（`src/M2Server/Castle/CastleConst.cs:18`）。

### 1.6 A09：雇佣守卫/弓箭手（独立 bug）

- `src/GameSrv/Npc/CastleOfficial.cs:227-232`（守卫）与 `:233-238`（弓箭手）：
  `s20 = sLabel.Substring(ScriptFlagConst.sHIREGUARDNOW.Length, sLabel.Length);` ——
  `startIndex = 前缀长(13)`、`length = 整串长` ⇒ `start + length > sLabel.Length` **恒真** ⇒
  `ArgumentOutOfRangeException`，被 `UserSelect` 的 catch（`:258-261`）吞 ⇒ 零帧。
  正确写法应为 `Substring(prefix.Length)` 或 `(prefix.Length, sLabel.Length - prefix.Length)`。
- 前置门：整个动作 switch 在 `Castle.IsMasterGuild(PlayObject.MyGuild) && PlayObject.IsGuildMaster()`
  下（`:110`）⇒ **必须先有城主**（A08）才走得到。
- `HireGuard`（`:264-310`）：`Castle.TotalGold >= HireGuardPrice`（部署 300000，`Server.conf:306`）→
  `n10 = index-1 <= MaxCalsteGuard(4)` → 槽位空 → `!UnderWar` → `RegenMonsterByName(城图, x, y, 名)`
  （**抽 RNG**，同 `BaseObject` 构造链）→ 扣城堡金库 → `BaseObject.Castle = Castle`、
  `GuardDirection = 3` → 绿字「雇佣成功.」。`HireArcher`（`:311-356`）同构，12 槽
  （`src/M2Server/Castle/CastleConst.cs:10`），价 300000（`Server.conf:307`）。
- 常量：`sHIREGUARDNOW = "@hireguardnow"`、`sHIREARCHERNOW = "@hirearchernow"`（`src/Modules/SystemModule/Const/ScriptFlagConst.cs:82/81`）；
  前缀匹配 `HUtil32.CompareLStr`（`src/OpenMir2/HUtil32.cs:556`，大小写不敏感、允许后缀）。

### 1.7 A10：沙巴克成员折扣（A08 的推论）

`Merchant.GetUserPrice`（`src/GameSrv/Npc/Merchant.cs:767-782`）：
`CastleMerchant && Castle != null && Castle.IsMasterGuild(playObject.MyGuild)` ⇒
`rate = max(60, Round(PriceRate * CastleMemberPriceRate/100))`，否则按 `PriceRate`。
`IsMasterGuild(IGuild)` **是真实实现**（`:639-642`，不在桩名单）⇒ 折扣只依赖
**`MasterGuild != null`**（A08）。`CastleMerchant` 由 NPC 生成表决定；税入账 `IncRateGold`
（`src/GameSrv/Npc/Merchant.cs:546-554` 等）同依赖 `Castle != null`。

### 1.8 配置与部署值（已核）

| 键 | 缺省（`GameSvrConf.cs`） | 部署（`E:/MirServer/M2GameSvr/Server.conf`） |
| --- | --- | --- |
| `ZumaPiece` | 祖玛头像（`:1319`） | 祖玛头像（`:95`） |
| `StartCastleWarDays` | 4（`:1442`，**实际被注释的 `AddDateTimeOfDay` 忽略**） | 2（`:348`，同样不生效） |
| `StartCastlewarTime` | 20（`:1443`） | 20（`:380`） |
| `ShowCastleWarEndMsgTime` | 10 分钟（`:1444`） | 缺省（未覆盖）⇒ 10 分钟 |
| `CastleWarTime` | 3 小时（`:1445`） | **7200000 = 2 小时**（`:350`） |
| `GetCastleTime` | 10 分钟（`:1446`） | 600000（`:351`，同缺省） |
| `HireGuard` / `HireArcher` | 300000 / 300000（`:1790-1791`） | 300000 / 300000（`:306-307`） |
| `RepairDoor` / `RepairWall` | — | 2000000 / 500000（`:308-309`） |
| `CastleMemberPriceRate` | 80（`:1796`） | 80（`:574`） |

### 1.9 已登记偏差（本件只引用）

T-38（N1 十桩照搬）、T-40（N5 Substring）、T-127（战帧接线）、T-131（MasterGuild 相位与名字口径）、
T-137（固定 NPC 脚本）、T-138（`@@requestcastlewarnow` 派发即 N1）、T-140（UserSelect 只到脚本半）、
T-152（`ChangeDate` 格式化）。**任何意图修都要先立 `S-*` 反向登记**（章程「行为等价优先于修 bug」）。

## 2. 缺陷定性（逐条给证据）

- **A08 = 四条独立断点叠加**：①接口重载错配（§1.2，自动占领与 GM 授城都死）；
  ②部署空 + 相位（§1.3，装载期永远解析不出城主）；③**没有任何可达的授城入口**——
  `@沙城`（`src/Modules/GameCommand/Commands/ChangeSabukLordCommand.cs:39`）也走桩；④申请链断（§1.5）⇒ 即使前三修好，
  `AttackGuildList` 也永远为空 ⇒ `IsAttackGuild` 恒 false ⇒ 自动占领仍不可达。
  即：**改"接口桩→实现"只是必要条件，不是充分条件**；要玩家可玩，必须把申请链（S2）也接通，
  或者接受"只有 GM 能授城"（S1）。
- **A09 = 独立 bug**（Substring），与归属无关；但动作 switch 在掌门门下（§1.6）⇒ 修它之前需城主在位。
- **A10 = A08 的纯推论**：Rust 的定价分支已正确实现并被夹具钉住（§3），无独立代码缺口；
  城主一通，折扣自动生效（前提：该 NPC 的 `CastleMerchant=true`）。
- **不是缺陷的既有怪行为**（照搬，别顺手"修"）：`InPalaceGuildCount` 语义、`AddDateTimeOfDay`
  忽略天数、`StopWallconquestWar` 的玩家循环不可达、`Run` 里 `AttackGuildList.Add(MasterGuild)`
  可加 null。

## 3. Rust 现状与差距

### 3.1 生产写点 / 读点（判「已有」只看生产代码）

| 字段/状态 | 生产写点 | 生产读点 | 结论 |
| --- | --- | --- | --- |
| `UserCastle.master_guild` | **无**（`get_castle` 只在测试里调） | `is_master_guild_name`（Click 门、折扣门、`$OWNERGUILD`） | 恒 `None` ⇒ 与 oracle 生产等价（T-131） |
| `UserCastle.own_guild` | `hydrate_castle`（开机读 `SabukW.txt`）；`save_snapshot`（写盘） | `is_master_guild_name`（`master_guild` 非空时比对） | 读得到空串；无生产写点 |
| `attack_war_list` | **无**（`add_attacker_info` 只在测试里调） | `UserCastle::run` 每日 20:00 开战读 | 恒空 ⇒ 自动开战永不触发 |
| `under_war` | GM `@开始攻城`（`apply_pending_gm_castle_commands`） | `run`/门/墙/占领链 | 只有 GM 能起战 |
| `attack_guild_list` | `run` 开战扇入（`：`每日开战臂） | `IsAttackGuild(GuildInfo)` 真实实现 | 生产唯一非空路径是 20:00 扇入（因申请表恒空而不可达） |
| `total_gold` / `today_income` | `@SabukWallGold`、税入账 `apply_merchant_tax` | 修理/雇佣/提取 | 正常 |
| 门/墙/守卫实体 | `initialize_castle` 挂图；Run 回收 Ghost | 修理/雇佣/`main_door_control` | 正常 |

闸点细节：
- **申请攻城**：`guild_official.rs::request_castle_war` 逐行移植了 `src/GameSrv/Npc/GuildOfficial.cs:206-239`，
  最后一步按 N1 只 `glog!` 一条 NotImplementedException 日志 ⇒ 成功支零帧零副作用（T-138）。
- **GM 授城**：`gmcmd.rs` 的 `ChangeLord` 按 N1 零帧无状态改（`NOTE_GET_CASTLE_NOT_IMPL`）。
- **GM 起战**：`apply_pending_gm_castle_commands` 已实现 `@开始攻城`（翻转 `under_war`、
  `start_wallconquest_war` 的 165 刷新、`main_door_control(true)` 的门帧/掩码、全服广播）。
- **GM 金库**：`@SabukWallGold` 已实现（`=`/`-`/`+`，`-` 恒减 1，钳 0）。
- **Click 门**：`handle_click_npc` 的 `CastleOfficial` 支已按 oracle 接线
  （无城 ⇒ 红字；未授权 ⇒ 零帧；`IsMasterGuild || Permission>=3` ⇒ base.Click）。
- **UserSelect**：固定 NPC 类型门放行 type 2，脚本半（`base.UserSelect`）已接；
  **城堡动作 switch 未接生产**——`castle.rs::castle_official_action_exec` 只有测试调用。
- **折扣**：`handle_shop_cmd` 的 `castle_member` 经
  `MerchantCastleBinding::member_price_applies`（`CastleMerchant && Castle != null && IsMasterGuild`）
  计算，生产恒 false（T-131）；城主夹具钉住 true 臂。

### 3.2 帧面（线上可观测）

- 申请攻城：只有两条红字（`100`，掌门/令）；成功支零帧（N1）——Rust 与 oracle 逐帧相同。
- 开战/停战：`CastleEvent::{Broadcast,ServerGroupMsg,RefreshShowName,Structure}` 已按 T-127 接线。
- 占领：**不存在**（生产无调用链）。
- 雇佣：零帧（N1/N5 等价，Rust 连 switch 都不接 ⇒ 同样零帧）。
- 折扣：价格数值经 `ShopContext.castle_member` ⇒ 恒 false ⇒ 原价。

### 3.3 差距清单（Rust 专有，按修法依赖排序）

| # | 差距 | 后果 | 证据（符号锚） |
| --- | --- | --- | --- |
| G1 | 生产无 `get_castle` 调用 | 城主永不变；A10/管理菜单/`$OWNERGUILD` 全死 | `world-bevy::castle::UserCastle::get_castle`（仅测试调用） |
| G2 | 申请攻城 N1 | 申请表恒空、ZumaPiece 不扣、SS_212 不发 | `guild_official::request_castle_war` |
| G3 | 自动占领链未建模为生产行为 | 占领不可达；且**模型缺 `can_get_castle` 真实现**（只有 `_n1`） | `UserCastle::try_auto_occupy_n1`（无生产调用）；`can_get_castle_n1` |
| G4 | 城堡动作 switch 未接生产 | `@openmaindoor`/`@repairdoornow`/`@repairwallnow*`/`@hirearchernow*` 全部只显示脚本页、无动作 | `castle.rs::castle_official_action_exec`（仅测试） |
| G5 | 金库提取/上缴 N1 | `@@withdrawal`/`@@receipts` 零效果 | `src/GameSrv/Npc/CastleOfficial.cs:157/179` 调用点在 Rust 未建模 |
| G6 | 重启归属不保 | 即使 S1 写了 `OwnGuild`，重启后 `master_guild` 仍 None（oracle 同病，D2 决定是否修相位） | `hydrate_castle` 只写 `own_guild` |
| G7 | GM `@沙城` 仍 N1 | 管理员没有授城手段（与 oracle 同） | `gmcmd::Imp::ChangeLord` |
| G8 | `hire_substring` 模型按 N5 恒 Err | 接 switch 时雇佣分支必然零效果（这是**正确**的照搬；意图修要反向） | `world-bevy::castle::hire_substring` |

## 4. 修法选项与玩家可见后果（**只列，不替总监定**）

### 4.1 A08「接口桩改实现」的最小集（按层拆）

| 层 | 要动的点 | 说明 |
| --- | --- | --- |
| 接口层（oracle 语义） | **4 个桩**够最小玩法：`AddAttackerInfo` / `GetCastle` / `CanGetCastle` / `IsAttackGuild` | 其余 6 个（金库×2、`CheckInPalace(IPlayerActor)`、防御判定×2、攻方盟友）属 S5/S6 或永远不用 |
| 调用方（Rust 生产接线点） | ① `guild_official::request_castle_war` → 真实 `add_attacker_info`（+扣件+`~@request_ok`）② `gmcmd::ChangeLord` → 真实 `get_castle` ③ 宿主玩家秒 tick → 自动占领链 ④ `handle_shop_cmd` 的动作 switch → `castle_official_action_exec` | ①②④ 是现成模型函数接线；③ 需要新模型 `can_get_castle` + 逐玩家扫描 |
| 落库面 | `CastleEvent::SaveConfigFile`/`SaveAttackSabukWall` 排水点补接线；重启 `hydrate` 后按 `OwnGuild` 再解析 `master_guild`（D2） | 申请表/归属文件路径已有（`Castle/Castle` vs `Castle/0` 分裂照 oracle） |
| 守卫雇佣 | `hire_substring` 反向（`sLabel.Substring(prefix)`）+ 动作 switch 接线 + 召唤走 `RegenMonsterByName`（6 抽 RNG 账本）+ 城堡金库扣 300000 | 属 S5，**R 级**（RNG + 金库） |

**三条路线**：

- **A. 按 oracle 字面（现状即等价）**：要动：无。玩家：申请攻城/占领/雇佣/金库全无效果；
  沙巴克永远无主；折扣不存在。风险：玩家会把「付了祖玛头像、仗没打」当服 bug 报（实际不扣件，
  只是点了没反应）。
- **B1. 仅 GM 授城（最小意图修）**：只做 S1（`@沙城` 真实现 + 保存 + 广播/日志）。
  玩家：管理员能把城给出去；该行会成员在 `CastleMerchant` 商店**开始享受 80% 折扣**；
  城堡管理 NPC 的掌门菜单变为可达（但动作 switch 未接仍无效果，除非同时 S4）。
  风险：低（GM-only、无 RNG）；改的是管理员可见状态 + 玩家折扣。
- **B2. 申请 + 自动占领（完整归属玩法）**：S1（或不要）+S2+S3。玩家：掌门用祖玛头像申请 →
  当日 20:00 自动开战（现 2 小时窗口）→ 站皇宫占领 → 全服公告 + 归属落盘 + 折扣生效。
  风险：高（物品消耗、落盘、广播、重启语义）；R 级窗口。
- **B3. 全链**：B2 + S4（雇佣/门墙动作 switch）+ S5（金库提取/上缴）。风险最高（RNG 账本 + 金库）。

- **C. 开关两臂**：缺省 A（字面），`MIR2_CASTLE_INTENT=1`（或 `Server.conf` 新键）开 B1/B2/B3；
  两臂共用同一 `world.castles`，切换在启动期固定。判据两套。

### 4.2 A09 雇佣

- **A. 字面**：不动（零帧）。玩家：点雇佣无反应。
- **B. 修 Substring**（`Substring(prefix.Length)`）+ 动作 switch 接线（S4）：
  玩家：掌门在城主在位时点 `@hirearchernowN` ⇒ 城堡金库扣 30 万 ⇒ 该槽位刷出弓箭手
  （`雇佣成功.` 绿字）。**抽 RNG**（造怪），窗口内与 C# 同序需真机对拍。
- **C. 开关两臂**：缺省 A。

### 4.3 A10 折扣

- **无独立修法**：城主一通（S1 或 S2）即生效；唯一可选项是**文案/数值**是否随 `CastleMerchant`
  的部署开关（现有实现已正确，夹具钉住 true 臂）。

### 4.4 跨项组合（供选择）

1. **仅修断点、不修玩法（零玩家可见变化）**：把 N1 日志改成显式「已登记 N1」不变；不接线。
   收益零，只防误读。**不推荐单独立项**，可并入其它卡做注释订正。
2. **GM 路线（B1，最小可验证）**：S1 一张卡；L 级。先让「城主」这个状态在现网可存在，
   再决定要不要 S2/S3。
3. **完整归属（B2）**：S1+S2+S3；R 级窗口。**注意 S3 的占领链依赖 S2**（`AttackGuildList`
   只有 20:00 扇入会填）；只做 S3 不可玩。
4. **全链（B3）**：+S4+S5；两个 R 窗口。

### 4.5 需要总监裁定的点（本文不定）

| # | 问题 | 影响 |
| --- | --- | --- |
| D1 | 走 B1（GM 授城）/ B2（申请+占领）/ B3（全链）中的哪条 | 决定切片数量与窗口；B1 最小、B2 是"玩家可玩"的最低线 |
| D2 | 重启归属：保持 oracle 相位（重启丢城主）还是修（行会装载后按 `OwnGuild` 再解析） | 改则 `S-*` 反向登记；不改则 B2 每次重启都要重新占领，GM 授城也要重授 |
| D3 | `@沙城`（GM 授城）是否算对外契约变更（管理员命令语义从「无效」变「有效」） | 需 Owner 目标层授权与否的判定 |
| D4 | A09 的入口：只修 `@hirearchernow*`（部署有标签）还是连 `@hireguardnow*` 一起（部署无标签） | 后者在本部署不可触发，只影响其它部署/夹具 |
| D5 | 开关形态与默认值（环境变量 / `Server.conf` 键；缺省必须 oracle 字面） | 契约与部署 |
| D6 | 归属/战表落盘路径保持 `Castle/Castle`（配置）+ `Castle/0`（运行时申请表）分裂，还是统一 | 影响重启与运维脚本 |
| D7 | 占领后的 PK/移送语义：`StopWallconquestWar` 的不可达循环照搬（与 oracle 同）还是修 | 改则又一条 `S-*` |
| D8 | 全服公告文案 `[{城} 已被 {会} 占领]` 是否需要客户端本地化确认（推断：原版客户端直接显示） | 玩家可见文案 |

## 5. 判据草案与牙

### 5.1 分级（按判据分级 R/L）

| 切片 | 建议分级 | 理由 |
| --- | --- | --- |
| S1 GM 授城（`get_castle` 真实现 + 保存） | **L**（若含广播可升 R） | GM-only 入口；无 RNG；状态 + 单文件写 |
| S2 申请攻城（`add_attacker_info` + 扣件 + `~@request_ok`） | **R** | 玩家可见物品消耗 + 落盘 + 申请行 |
| S3 自动占领（新 `can_get_castle` + 玩家秒 tick + `GetCastle` + 广播） | **R** | 归属变更/全服广播/`RefMemberName`；真机对拍 |
| S4 城堡动作 switch（门/墙/雇佣） | **R** | 造怪 RNG 账本；金库扣费；帧面 |
| S5 金库提取/上缴 | **R** | 金币移动；`-2/-3/-4/1` 码位 |
| S6 重启再解析 `master_guild`（若 D2=修） | **L** | 装载期一函数；构造级用例 |

### 5.2 向量与牙（每条「改坏必须红」）

**S1**
- `gm_change_lord_sets_master_and_saves`：`@沙城 沙巴克 会A` ⇒ `master_guild=Some(会A)`、
  `own_guild="会A"`、`SabukW.txt` 的 `OwnGuild` 行写出、绿字（oracle `src/Modules/GameCommand/Commands/ChangeSabukLordCommand.cs:41`）。
  牙：把 `get_castle` 改回 `get_castle_n1` ⇒ 红；只写内存不落盘 ⇒ 红。
- `castle_member_discount_after_grant`：授城后 `@buy` 价格 = `max(60, Round(rate*80/100))`
  （夹具 420→400 类）；改回 `castle_member=false` ⇒ 红。
- `castle_official_master_menu_authorized_after_grant`：授城后 Click 门放行、`@main` 菜单可见；
  `IsMasterGuild=false` 时零帧 ⇒ 两条互咬。

**S2**
- `request_castle_war_consumes_zuma_and_persists`：掌门 + 祖玛头像 + 非成员 ⇒ 背包少 1 件、
  `AttackSabukWall.txt` 一行、`~@request_ok` 页、SS_212 日志；改回 N1 ⇒ 红。
- `request_castle_war_denies_member_and_nonmaster`：掌门已是成员 ⇒ 红字「你的请求被取消!!!」且**不扣件**；
  非掌门 ⇒ 同红字；无令 ⇒「你没有祖玛头像!!!」。
- `attack_war_list_survives_restart`：写表 → 重启 → 20:00 扇入（用注入时钟）读到申请行。

**S3**
- `can_get_castle_blocks_first_10_minutes`：`now - StartCastleWarTick <= GetCastleTime` ⇒ false
  （与 oracle 同边界，`<=`）；边界 +1ms ⇒ true。
- `can_get_castle_requires_palace_same_guild`：皇宫里混入异会/死亡玩家 ⇒ false。
- `auto_occupy_grants_castle_and_broadcasts`：开战 → 攻方站皇宫 → 秒 tick ⇒ `master_guild` 变、
  全服公告逐字节、`OwnGuild` 落盘、`InPalaceGuildCount<=1` 时停战；牙：把占领链改回
  `try_auto_occupy_n1` ⇒ 红；`IsAttackGuild` 走 `_n1` ⇒ 红。

**S4**
- `hire_archer_spends_castle_gold_and_spawns`：城主 + 金库 ≥30 万 + 槽空 + 非战 ⇒ 扣 30 万、
  刷出弓箭手实体、`Castle` 绑定、绿字；牙：`hire_substring` 恢复整串长度 ⇒ 红（复用 N5 用例反向）。
- `repair_door_now_charges_and_heals`：已有 `official_repair_door` 用例，接生产后补「经 NPC 派发」一条。
- `hire_denied_when_under_war_or_slot_filled`：战时/槽满/整数错误三支红字。

**S5**
- `withdrawal_and_receipt_gold_code_points`：`-4/-3/-2/-1/1` 六路码位；牙：改回 `_n1` ⇒ 红。

**共用牙纪律**：每条切片在旧实现（N1 分支）上先红、接线后绿；`game-svr --lib` 与
`world-bevy --lib` 全量逐名 diff（无 new missing）；R 级片给真机窗口判据（不写死命令）。

### 5.3 证据留痕

- 红→绿原文入卡面 work；两臂（若 D5 选开关）各跑一套计数。
- 文档锚门：`python -I -B tools/hygiene/docs_anchor_gate.py --prose --base <目标 ref>`（rc=0 才算过）。
- R 级窗口：双栈影子 `Castle/Castle`（配置）+ `Castle/0`（申请表）+ 行会 `GuildBase`；
  窗口命令与场景由实现卡给，本文不写死。

## 6. 建议提交切分与依赖

| 序 | 卡（建议名） | 内容 | 分级 | 依赖 |
| --- | --- | --- | --- | --- |
| S1 | `castle-grant-lord` | `@沙城` 真实现：`get_castle` + 保存 + （可选）广播/`RefMemberName` | L | D1/D3 |
| S2 | `castle-war-request` | 申请攻城真实现：`add_attacker_info` + 扣祖玛头像 + `~@request_ok` + 申请表落盘 | R | D1 |
| S3 | `castle-occupation` | 新 `can_get_castle` 模型 + 玩家秒 tick 自动占领 + 全服公告 + 停战判定 | R | S2 |
| S4 | `castle-official-actions` | `castle_official_action_exec` 接生产 + `hire_substring` 反向 + 造怪 RNG 账本 | R | S1 |
| S5 | `castle-treasury` | 金库提取/上缴（`WithDrawalGolds`/`ReceiptGolds` 真实现接线） | R | S1 |
| S6 | `castle-owner-reload` | 重启后按 `OwnGuild` 再解析 `master_guild`（D2=修时） | L | S1 |

**单提交粒度**：模型 → 宿主接线 → 用例/牙 → 白名单反向登记（`S-*`/T-* 更新）；每个提交可构建。

**依赖车道**：A12（GM 权限，**已在 master**）是 S1/S4 的管理员入口前提；
T-127 战帧与 A-22 持久化已就位（本批不改）；行会族设计件（A05–A07）的 S1/S3 与本题 S1 的
「归属→行会成员」读取点同源，但互不阻塞。

## 7. 读码范围与没来得及看的

### 7.1 读了什么（逐行/逐段）

| 面 | 文件 / 符号 |
| --- | --- |
| oracle 接口与桩 | `IUserCastle.cs`（全 166 行）；`UserCastle.cs` 的 ctor/`Initialize`/`LoadConfig`/`Run`/`GetCastle`/`CanGetCastle`/`AddAttackerInfo`/`WithDrawalGolds`/`ReceiptGolds`/`StartWallconquestWar`/`StopWallconquestWar`/`MainDoorControl`/`RepairDoor`/`RepairWall`/10 个桩 |
| oracle 调用方 | `PlayObject.Message.cs:278-345`（城堡块）；`PlayObject.Operate.cs:363-374`（开门）；`src/GameSrv/Npc/GuildOfficial.cs:206-239`；`src/GameSrv/Npc/CastleOfficial.cs:93-260`（Click/UserSelect/Substring）；`src/GameSrv/Npc/Merchant.cs:29/546-554/767-782`；`ChangeSabukLordCommand.cs`；`ForcedWallconquestWarCommand.cs`；`StartContestCommand.cs` |
| oracle 装载/配置 | `src/GameSrv/GameApp.cs:213/245-246`；`CastleManager.cs`（Find/InCastleWarArea/Initialize/LoadCastleList/GetCastle）；`CastleConf.cs:17-23/96-128`；`GameSvrConf.cs:1319/1442-1446/1790-1796`；`src/Modules/SystemModule/Const/ScriptFlagConst.cs:73-82`；`src/OpenMir2/HUtil32.cs:556`；`CastleConst.cs`；`src/M2Server/M2Share.cs:458-493` |
| 部署件 | `E:/MirServer/M2GameSvr/Castle/Castle/SabukW.txt`（`OwnGuild=` 空）；`Server.conf` 攻城族键；`Npc_def/沙巴克城堡管理-0150.txt`（标签面） |
| Rust 模型 | `crates/world-bevy/src/castle.rs`（`UserCastle::run`/`get_castle`/`add_attacker_info`/`is_master_guild_name`/`check_in_palace`/`hire_substring`/`castle_official_action`/`official_repair_*`/N1 十桩/`try_auto_occupy_n1`/`save_snapshot`）；`castle_tax.rs::MerchantCastleBinding` |
| Rust 宿主 | `bins/game-svr/src/guild_official.rs::request_castle_war`；`gmcmd.rs`（`ChangeLord`/`ForcedWallWar`/`SbkGold` 及其 NOTE 常量）；`castle.rs::castle_official_action_exec`/`hydrate_castle`/`startup_finish`；`lib.rs::apply_pending_gm_castle_commands`/`handle_click_npc` 的 CastleOfficial 支/`handle_shop_cmd` 的 castle_member/城堡装载与保存点 |
| 台账 | `whitelist.md` T-38/T-40/T-127/T-131/T-137/T-138/T-140/T-152；`docs/castle-official-gate-20261025.md`、`docs/castle-siege-t127-frames-20261025.md`、`docs/design-castle-persistence-20261021.md` |

### 7.2 没来得及看的 / 未核

- **冻结客户端是否真的发这些标签**（`@hirearchernowN`、`@openmaindoor`…）：推断原版客户端按
  脚本标签发 `CM_MERCHANTDLGSELECT`，本仓无法验证冻结客户端；部署脚本存在这些标签是唯一证据。
- **其它部署的 `@hireguardnow*`**：只核了本部署脚本（无该标签）；守卫分支的线上可达性按部署而异。
- **`CastleMerchant` 的实际生成来源**：`Merchant` 子类/存档 NPC 表决定；本部署哪些商人带该标志未逐一核
  （A10 的线上可见范围取决于此）。
- **跨服（`ServerIndex != 0`）**：SS_211/SS_212/SS_204 的 planes 接收端未核；单服部署不涉及。
- **`GetMapRageHuman`/`GetMapOfRangeHumanCount` 的闭区间与 Z 轴过滤**：按既有 T-96 口径引用，本文未重核。
- **`MainDoorControl` 的 12 格掩码细节**：已有 T-127 帧用例，本文未重跑。

## 8. 门禁记录

- 本文是设计件，**不在** `tools/hygiene/docs_anchor_registry.toml` 的注册表里；按项目口径仍跑一遍锚门留痕：
  `python -I -B tools/hygiene/docs_anchor_gate.py --prose --base walgit/master`，rc 见交件报告（rc=0 才算过；rc=2 按失败处理）。
- 未跑构建 / 测试 / clippy / fmt：本分支只有文档改动。
- oracle 行锚全部由 `grep -n`/`sed -n` 带行号复核；Rust 高 churn 文件一律符号锚，不写行号。
- 反斜杠自检：`python -I -B -c "print(open('docs/issues/openmir2-castle-batch-design.md','rb').read().count(bytes([92])))"` 应为 0。
