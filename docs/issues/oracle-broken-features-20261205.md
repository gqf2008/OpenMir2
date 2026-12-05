# 「原版自身就不可用的玩法」裁定表（给 Owner）

> 入仓副本：原件在 `E:/OPC/docs/handoffs/oracle-broken-features-20261205.md`（2026-12-05 交总监 opc-fb）。作者 openmir2-29；基线 `fd476919f`。

- 作者：openmir2-29（只读清点 + 逐条复核）；日期 2026-12-05；本文件写于 `date` 实测 2026-12-05 23:11:11 +0800。
- 基线：OpenMir2 仓 `fd476919fdec2eb0b902f8ef0e7523c507d3628a`（= `walgit/master` = 本机主检出 HEAD，工作区干净）。
- 来源：总监三片总表（G1 `server-gameplay-gaps-combat-20261205.md`、G2 `server-gameplay-gaps-social-20261205.md`、G3 `server-gameplay-gaps-items-npc-20261205.md`）+ **本文件对每一行的 oracle/部署/数据锚逐条重读**。凡本文件未重核的，一律进 §3「未核」，不进主表。
- 部署件：`E:/MirServer/M2GameSvr/`（`Server.conf` / `Envir/MapInfo.txt` / `Envir/Market_Def/` / `Envir/MonItems/` / `Castle/Castle/SabukW.txt`）。部署脚本为 GBK 编码，语料检索均用 GBK 编码字串。
- 物品数据：仓内冻结快照 `sql/mir2_data.sql`（2026-10-12）。**现网 MariaDB 未登录核对**——凡引用数据库的都按此快照，现网库差异未核。
- 两类口径：**A「原版就没有」**= oracle 代码/机制自身不通（死代码、注释掉的调用、恒假/恒真条件、必抛异常、缺写点），照搬不算缺陷；**B「原版有但现网数据缺」**= 代码本身可用，是部署配置/地图/脚本/数据没开（部署问题，不是代码缺口）。
- 计数：**主表 43 项 = A 类 28 项 + B 类 15 项**；另有未核 7 项（§3）。
- 所有「玩家看得见什么」是按冻结客户端行为写的推断；凡推断都注明。

## 1. A 类：原版就没有（照搬不算缺陷）——28 项

### 1.1 聊天 / 行会 / 组织（8 项）

| # | 名称 | 证据（oracle path:line / 配置键 / 登记） | 现网数据是否缺 | Rust 现状 | 玩家看得见什么（不修的话） | 默认建议与理由 |
| --- | --- | --- | --- | --- | --- | --- |
| A01 | **丢弃物品恒失败**（连带死亡掉落不落地） | `src/Modules/SystemModule/Data/MapItem.cs:41` 的 `ItemId` 赋值行被注释；`src/M2Server/Maps/Envirnoment.cs:90-93` 对 `ItemId==0` 一律拒绝；`BaseObject.DropItemDown` 造出的 MapItem 恒 0。登记 T-19/T-25/T-82（`mir2-rs/tests/parity/whitelist.md:282/288/532`，真机探针 `drop_fail_item_id_zero`） | 不适用（代码侧不通） | 已在（照搬，BUG-REPLICA；`bins/game-svr/src/ground.rs::DropItemDown`） | 背包/装备**丢不出**（恒回失败帧 601）；死亡掉落与脚本掉落也都不落地——地面永远没有物品 | **修**。这是全服第一可见的「原版残废」，也挡着掉落/拾取整条玩法。单开小卡；最小改动是给 MapItem 赋 ItemId，但要先定「地面物」口径（存档、跨区、拾取） |
| A02 | **丢金币到地上恒失败** | `src/M2Server/Actor/BaseObject.cs:735-771`（`DropGoldDown` 不赋 ItemId）+ `Envirnoment.cs:88-92`；G3 P2（BUG-REPLICA 2） | 不适用（同 A01 机制） | 已在（照搬） | 金币丢不出，只能交易/存仓 | **随 A01 同卡** |
| A03 | **喊话 `!` 零帧** | `src/M2Server/Player/PlayObject.Chat.cs:222-226` 的 catch 吞 NRE；`src/GameSrv/Word/WorldServer.cs:755-764` `CryCry` 传 null；`src/M2Server/Actor/BaseObject.Message.cs:154` 解引用 null。登记 T-118 | 不适用 | 已在（照搬，`bins/game-svr/src/chat.rs`） | 喊话后**全服无人看见**，自己也没有报错提示 | **修**。T-118 已把「意图投递」的帧形状写清楚（单卡；tier=R 真机窗口） |
| A04 | **属性点加点不生效** | `src/M2Server/Player/PlayObject.Base.cs:1156-1178`：`new NakedAbility()` 全零 ⇒ `nPoint + 0 == BonusPoint` 时只重算、不加点；否则红字「非法数据调整!!！」。G3 P3（BUG-REPLICA 3） | 不适用 | 已在（照搬，`inbound.rs` 模块头） | 升级得到的属性点**加不上去**：点确定无效果，或回红字 | **修**，但要你先定口径：按客户端加点语义实现（属改数值成长）。单卡 |
| A05 | **行会加人恒失败** | `src/M2Server/Player/PlayObject.cs:903` `AllowGuild=false`（唯一写点 `LetGuildCommand.cs:12`，权限 10）+ `PlayObject.Operate.cs:1317` 门。Rust `guild_cmd.rs` 模块头「恒 758/5」 | 不适用 | 已在（照搬） | 会长「允许加入」永远 **758/5**，行会只能靠 GM 建会/加人 | **修**（行会玩法前提）；与 A12 同批，否则连 GM 命令都开不了 |
| A06 | **行会战宣战不成立** | `src/M2Server/Guild/GuildInfo.cs:1020-1056`：找到已有战争后置 `WarTime>0` 又新建一条（条件反置），未找到时 `default` 结构 WarTime=0 不建；`src/GameSrv/Npc/GuildOfficial.cs:180-199` **先扣钱**再交 `PlayObject.Base.cs:3349` 处理。T-39 / T-54 | 不适用 | 已在（照搬） | 交钱宣战：**钱扣了，仗没打起来** | **修**（随行会批） |
| A07 | **行会联盟恒拒** | `GuildInfo.cs:71/118` `EnableAuthAlly=false`（唯一写点 `AuthallyCommand.cs:13-20` 整段注释）+ `PlayObject.Operate.cs:1477` 门。Rust `guild_cmd.rs` 模块头 | 不适用 | 已在（照搬） | 联盟永远同意不了（769/-4 族） | **修**（随行会批） |
| A08 | **攻城申请 / 攻城战 / 城堡管理** | `src/M2Server/Castle/UserCastle.cs:644/670-675` 三个 `IUserCastle` 重载全部 `throw new NotImplementedException()`；可用重载是 `:539/:998/:517`（`GuildInfo` 参数），但调用方 `PlayObject.Message.cs:286/327-329` 与 `ChangeSabukLordCommand.cs:39` 的静态类型都是 `IUserCastle` ⇒ **全部落到抛异常桩**；部署 `Castle/Castle/SabukW.txt:3` `OwnGuild=` 空 ⇒ `UserCastle.cs:231` 加载后 MasterGuild=null。T-38（N1） | 数据也缺（城主行会为空） | 已在（照搬 N1；`guild_official.rs::request_castle_war`、`castle.rs`） | 沙巴克**永远无主**、攻城申请抛异常、城堡管理 NPC 全废 | **修**（最大一块；单独立项，先定「接口桩改实现」的最小集） |
| A09 | **城堡雇佣守卫 / 弓箭手** | `src/GameSrv/Npc/CastleOfficial.cs:229/235`：`sLabel.Substring(SHIREGUARDNOW.Length, sLabel.Length)` 的 length 实参传成全长 ⇒ 必抛，被 `UserSelect` 的 catch 吞。T-40（N5） | 不适用 | 已在（照搬静默无效果，T-40） | 点「雇佣守卫/弓箭手」**无反应** | **修**（随 A08） |
| A10 | **沙巴克成员折扣** | `src/GameSrv/Npc/Merchant.cs:767-772`：折扣只在 `Castle.IsMasterGuild(MyGuild)` 且 `CastleMerchant` 时生效；无城主（A08）⇒ 永不成立。Rust `lib.rs::shop_context` 的 castle_member 写死 false | 不适用（前提不存在） | 已在（等价） | 没有折扣 | **随 A08** |

### 1.2 战斗与角色状态（9 项，其中 1 项为非玩法安全面）

| # | 名称 | 证据 | 现网数据是否缺 | Rust 现状 | 玩家看得见什么 | 默认建议与理由 |
| --- | --- | --- | --- | --- | --- | --- |
| A11 | **禁言 / 取消禁言无效** | `src/Modules/GameCommand/Commands/ShutupCommand.cs:28-55` 写 `DenySayMsgList` 的整段注释；`ShutupReleaseCommand.cs:29` 的 `IsNullOrEmpty(x) \|\| !IsNullOrEmpty(x)` 恒真、永远早退；消费点 `PlayObject.Chat.cs:137`，列表无任何写点 | 不适用 | 部分（`gmcmd.rs` 只复刻参数校验/帮助帧；列表不建模 ⇒ 与 oracle 等价） | 管理员禁言**没有效果** | **修**（随 A12；运营工具） |
| A12 | **GM 权限恒 0**（连带一切权限门后的命令） | `src/M2Server/Player/PlayObject.cs:1188-1195` 登录时 `GetHumPermission` 调用被注释；`Server.conf:365` `StartPermission=0`；`WorldServer.cs:1023-1035` 的 AdminList 回填因此永不执行（部署 `Envir/AdminList.txt` 有 1 条但永不生效） | 不缺（四份部署 StartPermission 全 0） | 已在（`gmcmd.rs` 用 `startup_permission()`） | 一切 perm≥10 的命令用不了：`@ReAlive`、`@TakeOnHorse`、`@LetGuild`、`@BanShout`、`@Shutup`、GroupRecalll/UserMove/Searching 等；GM 只剩 perm 0 命令 | **修**（恢复调用/登录回填；运维必需）。注意：这目前登记为 oracle 事实，修=反向偏差，需白名单登记 |
| A13 | **麻痹（STONE）对行动无效** | `src/M2Server/Actor/BaseObject.cs:1949-1959` `StatusTimeArr` 直写注释（改走 `ActorBuffSystem`）；`BaseObject.Base.cs:249-284` 递减循环注释；`FastParalysis` 只有置 false（`:681-709`）；`MagicManager.cs:516-519` 只在已非零时写 1；门在 `PlayObject.Attack.cs:836/980/1061` | 不适用 | 已在（等价：未接玩家侧守卫，`movewire.rs` 模块头登记） | 麻痹类装备/技能**不影响行动** | **先不修**（低感知；修=新机制，先观察） |
| A14 | **红毒破防倍率无效** | `BaseObject.Base.cs:852`、`PlayObject.cs:2958` 都依赖 `StatusTimeArr[DAMAGEARMOR]` 非零，但与 A13 同一机制、无非零写点 | 不适用 | 已在（无此倍率） | 红毒只有掉血，没有破防 | **先不修** |
| A15 | **等级保护 / 换图 3 秒保护是死代码** | `PlayObject.Attack.cs:755-817`：`:760` 对玩家目标恒早退（`Race.Play=0 < Animal=50`，`src/OpenMir2/Enums/Race.cs:8/24`），后面的红名/等级/MapMoveTick 三段全不可达；部署 `Server.conf:586` `PKProtect=0` | 部署也关 | 已在（`combat::is_proper_is_friend` 登记 F2 ①） | 低级号可被高级号直接杀；换图无保护 | **先不修**（部署也关；若开需同改代码+部署） |
| A16 | **被杀者扣杀人者经验/等级** | `PlayObject.cs:788/792` 只有声明与读取（`:1749-1765`），全仓无写点 ⇒ 恒 0 | 不适用 | 缺（无玩家可见差异） | 无 | **先不修** |
| A17 | **玩家死亡后无法复活** | 复活只有 GM `@ReAlive`（`src/Modules/GameCommand/Commands/ReAliveCommand.cs:9-40`，权限 10、需名字参数）；部署脚本无 `ReAlive`（GBK 检索 Market_Def/MapQuest_def 0）；冻结客户端死亡帧处理不发复活命令（G1 记录 `ClMain.pas:10064-10090`） | 数据缺（脚本无） | 已在（`gmcmd.rs`） | 死亡后**只能小退重登**（或戴复活戒指，已对齐） | **先不修**（客户端冻结，服务端单侧给不了复活入口；除非改客户端契约） |
| A18 | **攻击/移动超速检查是死代码**（非玩法·安全面） | `CloseSpeedHackCheck` 缺省 true 且**全仓无配置读点**（`src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1920`；`:1221` 只有声明），各限速段被 `if (!CloseSpeedHackCheck)` 包住 ⇒ 恒不进 | 部署无此键 | 已在（`attackwire.rs` 模块头登记 oracle 死代码） | 无直接可见（作弊面） | **先不修**（安全面另议） |
| A19 | **技能 56 越界崩溃** | `PlayObject.cs:1041` `MagicArr = new UserMagic[50]`；`:3684` 按 `MagIdx` 无检查写入；数据 `sql/mir2_data.sql:124` 魔号 56 存在。卡 `openmir2-magic-56-oracle-index-out-of-range`（实测 `IndexOutOfRangeException`） | 数据不缺（56 在） | 已在（故意不崩：`skill_ability.rs` 跳越界 + WRN） | 原版学到/使用 56 号技能服务端**崩异常**（客户端侧表现未真机核，见 §3）；Rust 不崩、技能无效 | **保留 Rust 现状**（不照抄崩溃） |

### 1.3 物品 / NPC / 脚本 / 地图（7 项）

| # | 名称 | 证据 | 现网数据是否缺 | Rust 现状 | 玩家看得见什么 | 默认建议与理由 |
| --- | --- | --- | --- | --- | --- | --- |
| A20 | **脚本 `DELAYCALL` 不执行**（56 处 / 8 文件） | `src/Modules/ScriptEngine/Consts/ExecutionCode.cs:737` 有 `DELAYCALL` 枚举名，但注册表只把 `DelayGoto`（`:732`）挂到 `ActionOfDelayCall`（`ExecutionProcessingSys.cs:124`）；`Execute` 对未注册码直接跳过（`:173-181`）。例：`Market_Def/盟重土城/铁匠铺-0159.txt:33` | 不缺（脚本在用） | 已在（`handlers.rs` 与 oracle 一致跳过；BUG-REPLICA） | 铁匠铺**矿石冶炼扣了材料没下文**；比奇项链店打造流程卡住（见 A21） | **修**（一行注册即可恢复 56 处；但会改这些脚本的线上行为，须真机逐条验） |
| A21 | **祈福项链（比奇国王任务链）双断点** | ① 任务链 `Market_Def/比奇城/项链店-0105.txt:70-108` 用 `DelayCall` 串进度、最后 `:108 GIVE 祈福项链 1`，前置银矿冶炼同样走 DelayCall ⇒ 链断；② 即便拿到，项链分支 `PlayObject.cs:2168-2260` 没有 Shape 117 的 case（117=`RING_ANGERENERGY_ITEM` 只在戒指分支 `:2250`）；数据 `sql/mir2_data.sql:1351`（stditems 361 祈福项链 StdMode 20 Shape 117） | 数据不缺（物品在，链断） | 部分（物品/属性块这一支未做；DELAYCALL 同 oracle 跳过） | 项链店任务**做不出来**；有项链也无效果 | **先不修**（依赖 A20 + 属性块，两处都要整） |
| A22 | **`CM_OPENDOOR` 开门恒 no-op** | `PlayObject.Operate.cs:363-376` 门存在即早退；`WorldServer.cs:1466-1475` 又要求门存在 ⇒ 恒空转。T-65 / T-176 | 不适用 | 已在（BUG-REPLICA 1，`inbound.rs` 模块头；门相邻阻挡已建模） | 有门的图**门打不开** | **先不修**（影响小；若修是小改动，可随地图交互批） |
| A23 | **NPC 输入框物品流（装备回收换声望、清洗精灵头盔、加持久）** | `ConditionCode.cs:474` `CHECKDLGITEMNAME` 只有枚举没有条件处理器；`PlayObject.Base.cs:3474` `ClientMerchantItemDlgSelect` 全仓无调用点；`ExecutionProcessingSys.cs:2229` `UPGRADEDLGITEM` 注册到空体；回收 NPC 所在图 R001 无路线 | 不缺（脚本在，链断） | 缺（等价：引擎发 `SM_QUERYITEMDLG`，`CHECKDLGITEMNAME` 无派发） | 回收/清洗类 NPC **用不了** | **先不修**（死流 + NPC 不可达） |
| A24 | **`CHECKQUEST` 进图脚本不执行** | `src/GameSrv/Maps/Maps.cs:134-138` 加载 QuestNPC，但进图 `PlayObject.cs:1670-1683`、`:3729-3731` 的 `QuestNPC.Click` 全被注释；部署 `MapInfo.txt:636` 等 9 张图带 `CHECKQUEST(...)` | 不缺（9 张图在用） | 缺（等价：只有构造计数） | 任务地图的进入限制/提示不跑（例：Q003 的八卦宝石门槛） | **先不修**（等任务系统批） |
| A25 | **排行榜不计算** | `src/GameSrv/TimedService.cs:97-105` `PlayerHighestRank` 方法体与内部逻辑整段注释 | 不适用 | 缺 | 没有排行榜 | **先不做**（除非运营点名） |
| A26 | **好友 / 黑名单无服务端实现** | `src/M2Server`、`src/GameSrv` 无 `FriendList` / `BlackList` 类（检索 0）；属客户端本地功能 | 不适用 | 缺 | 好友/黑名单只在本机缓存，换机丢失 | **先不做**（无服务端契约） |
| A27 | **邮件不存在** | T-36（owner 裁决）：oracle 全仓无邮件实体、无 `CM_*`/`SM_*`、无表，只有客户端界面开关 | 不适用 | 缺 | 无邮件 | **先不做** |

### 1.4 已偏离的既有先例（1 项，列出来供拍板时参考）

| # | 名称 | 证据 | 现网数据是否缺 | Rust 现状 | 玩家看得见什么 | 默认建议与理由 |
| --- | --- | --- | --- | --- | --- | --- |
| A28 | **行会 104 收件人缓存 bug**（T-97） | `src/M2Server/Guild/GuildInfo.cs:444-448` 读 RankList 里缓存的 `PlayObject`；重绑点被注释（`:495`、`:980`）⇒ 重启后从文件加载的成员收不到任何行会消息，直到重新 `AddMember` 或 GM `ReloadAllGuild` | 不适用 | **偏离**（Rust 按在线解析收件人=修掉了缓存 bug；tier=R，窗口证据未验） | 原版重启后行会频道「没人收到」；Rust 更宽松 | **维持 Rust 现状**——这是「原版 bug 不照抄」的既有先例，可作为拍板 A01–A09 的口径参考 |

## 2. B 类：原版有但现网数据缺（部署问题，不是代码缺口）——15 项

> 这些行的共同点：oracle 代码本身可用（或 Rust 已按同一键建模），玩家看不到是因为部署配置/地图/脚本/数据没开。改部署即可开，改代码不需要；**开不开是运营口径问题**。

| # | 名称 | 证据（oracle 读点 / 部署键值） | 现网数据是否缺 | Rust 现状 | 玩家看得见什么 | 默认建议与理由 |
| --- | --- | --- | --- | --- | --- | --- |
| B01 | **饥饿 / 口渴系统** | `GameSvrConf.cs` 缺省 false；部署 `Server.conf:396` `HungerSystem=0` | 缺（关） | 已在（`config.rs` 读同一键；`lib.rs::drain_player_hunger`） | 没有饥饿/口渴 | 不改部署（按现网参数）；要开你点名 |
| B02 | **打怪按伤害给经验** | `ExpsConf.cs:47` 读 `[Exp] MonDelHptoExp`，缺省 false（`GameSvrConf.cs:1832`）；部署 `Exps.conf` 无此键 | 缺（键不在） | 已在（`crates/data/src/exps.rs` 读） | 经验只按击杀给 | 不改部署 |
| B03 | **杀人赢等级/经验（PvpDie）** | 调用点 `PlayObject.cs:1722` 门是 `IsKillHumanWinLevel/Exp` 或地图 `PKWIN/PKLOST`；部署 `Server.conf` 两键 0 命中、`MapInfo.txt` `PKWIN/PKLOST` 0 命中 | 缺（键/图旗标都没有） | 缺（等价：不实现也观察不到） | 无额外奖励/惩罚 | 不改部署 |
| B04 | **`PveServer`（安全服全可打）** | `Server.conf:16` `NonPKServer=FALSE` | 缺（关） | 缺（`combat.rs` 登记未建模） | 无 | 不改部署 |
| B05 | **彩票奖金** | 部署 `Server.conf:820-825` `WinLotteryLevel1…6` 全 0（奖金档全 0） | 缺（关） | 已在（`config.rs` 读） | 中奖也无奖金 | 要开彩票就改部署并验收 |
| B06 | **仓库密码锁** | 部署 `Server.conf:382` `PasswordLockSystem=0`、`:383` `PasswordLockDealAction=0` | 缺（关） | 部分（GM 密码锁族恒回红字，`gmcmd.rs` 注释登记；启用后的行为未做） | 无密码锁 | 不改部署 |
| B07 | **仓库付费门** | 部署 `Server.conf:11` `TestServer=TRUE`、`:352` `TryModeUseStorage=0` ⇒ `PayMent=3`、付费门恒假 | 缺（关） | 已在（`shop.rs` 模块头登记） | 仓库免费用 | 不改部署 |
| B08 | **交易锁定提示帧** | `PlayObject.cs:1458` `IsCanDeal = !Config.LockDealAction`；该字段读的键其实是 `[Setup] PasswordLockDealAction`（`ServerConf.cs:571`；Rust `crates/data/src/party.rs:91` 同名）⇒ 部署 `:383` 为 0 ⇒ 门恒真 | 缺（键=0） | 已在（`party.rs` 读同名键） | 看不到「交易被锁」提示 | 不改部署 |
| B09 | **地图禁聊 `NOCHAT`** | 部署 `Envir/MapInfo.txt` 中 `NOCHAT` 0 张 | 缺（无图） | 缺（`chat.rs` 未接清单已登记；等价） | 没有禁聊地图 | 不改部署 |
| B10 | **师徒关系脚本动作（MASTER / UNMASTER / GETMASTER）** | oracle 动作在（`ExecutionProcessingSys.cs:3147/3152/3334/3593/4328`）；语料 GBK 检索 `Market_Def` + `MapQuest_def` 0 处 | 缺（语料 0） | 缺（`dispatch.rs` 的 `IMPLEMENTED_EXECUTIONS` 不含这三个） | 无师徒玩法（没有脚本触发） | 先不做（等运营/任务批） |
| B11 | **挂机留言与 `@@` 命令（`@@offlinemsg` / `@@getmarry` / `@@getmaster` / `@prices`）** | 语料 GBK 检索四目录 0 处 | 缺（语料 0） | 部分（标志位已解析，行为支未接） | 无 | 先不做 |
| B12 | **装备改名 `@@useitemname`** | `Merchant.cs:913-917→1772-1810`；目标物品「爱情戒」「壹萬朵玫瑰」在 `sql/mir2_data.sql` 0 命中（脚本 `功能NPC/真爱-G002.txt` 有引用） | 缺（目标物品不在库） | 部分（`set_bo_change_item_name_flag` 默认空体） | 改名 NPC 无效果 | 先不做；**潜伏项**：库里一加这两件物品即变缺口 |
| B13 | **特殊 Shape 与套装物品无获取来源** | 语料 GBK 检索 `Market_Def`/`MonItems`：超负载戒指、护身/技巧/隐身/传送/记忆戒指、翼衣 均 0 处；祈祷套装要求 StdMode 126–129（`PlayObject.cs:2509-2522`），`sql/mir2_data.sql` 该 StdMode 0 行（祈祷件本身有掉落）；龙装缺头盔/靴/腰带 | 缺（无来源/无对应 StdMode） | 部分（`ability.rs` 未做清单同此） | 这些戒指/套装**拿不到或无效** | 先不做 |
| B14 | **脚本 `CHANGELEVEL`** | 仅 `Market_Def/功能NPC/比武-GA2.txt`（内部脚本测试 NPC）；`GA2` 在 `MapInfo.txt:12` 定义但无任何 `Market_Def`/`MapQuest_def` 传送入口 | 缺（无入口） | 缺（`set_abil_level` 默认空体） | 无 | 先不做 |
| B15 | **探测项链 / 记忆套装 / 传送戒指** | 都是 GM 命令、外层权限 10（`GameCommands.cs:375-378`），叠加 A12（权限恒 0） | 不缺（属于 GM 面） | 已在（`gmcmd.rs` 写死 `probe_necklace=false` / `recall_suite=false`，等价） | 普通玩家用不了 | 随 A12 修完后观察 |

## 3. 未核（不进主表）

1. **脚本动作 61 个 / 条件 62 个「未实现 + 语料 0」**：G3 P9 的数，本文件只确认 dispatch 口径存在，没有在四目录语料上重数，也没有逐名重核。
2. **技能 56 的客户端侧实际表现**（卡面只说 oracle 服务端抛 `IndexOutOfRangeException`）：没起栈，没看客户端。
3. **行会提示码 758/5、769/-4 的逐字节出帧**：引 G2 清点原文，未重跑真机；Rust 侧只核了会话字段初值（`guild_cmd.rs` 模块头）。
4. **龙装缺件清单**（G3 P14 的龙装部分）：没有逐件核 `ApplyItemParametersByJob`（`PlayObject.cs:4889`）需要的件数与库里现有件数。
5. **彩票中奖逻辑的 Rust 完整等价**：`parity-gap-items.json` 已标 verified，本文件只核了部署六档为 0。
6. **城堡商人（`CastleMerchant`）在现网部署里是否存在**：A10 只核了折扣门本身。
7. **现网 MariaDB 与 `sql/mir2_data.sql` 的差异**：B12/B13 的「物品不在库」按仓内快照；现网库未登录核。

## 4. 需要 Owner 拍板（每行一个问题 + 我建议的默认）

1. **原版核心玩法缺陷（A05 行会加人 / A06 宣战 / A07 联盟 → A08 攻城城堡 / A09 雇佣）要不要修？** 建议默认：**修**，拆「行会」「攻城」两批，先真机复现再改，改后按反向偏差登记白名单。
2. **A01/A02 丢弃物品与金币恒失败要不要修？** 建议默认：**修**，单开小卡（全服第一可见，且挡着掉落/拾取玩法）。
3. **A04 属性点加点无效要不要修？** 建议默认：**修**，但请先定口径——按客户端加点语义实现（属改数值成长）。
4. **A03 喊话零帧 + A12 GM 权限恒 0（含 @ReAlive/@LetGuild/@传送命令）要不要修？** 建议默认：**都修**，两个小卡（一个是 NRE 修复，一个是恢复 AdminList 回填）。
5. **A20 `DELAYCALL` 一行修复（恢复 56 处脚本、含比奇项链店任务链）要不要做？** 建议默认：**修**，但要真机逐条验受影响的脚本链。
6. **A13–A19（麻痹/红毒/等级保护/死亡复活/技能 56 等「死支」）是否照抄现状？** 建议默认：**保持现状**（Rust 不崩、无效果），不新做；若将来开某系统再单独立项。
7. **B 类部署开关（饥饿、彩票奖金、仓库密码/付费、交易锁定提示、NOCHAT、PK 奖励开关）要不要打开？** 建议默认：**不改部署**（按现网运营参数），只登记；你若要开哪个系统，点名后改部署并验收。
8. **原版无服务端或语料 0 的玩法（邮件、好友/黑名单、排行榜、师徒脚本、任务进图、装备改名）要不要做？** 建议默认：**不做**，除非运营有明确需求。

## 5. 复核方法与读过的文件

- 每行 oracle 锚均用 `sed -n '<行>p'` 重读原文；部署键用 `grep`/`iconv` 核 `E:/MirServer/M2GameSvr/`；数据用 `sql/mir2_data.sql`。
- 读过：三片总表（G1 §1/§3、G2 §1b/§3、G3 §2/§3）；`mir2-rs/tests/parity/whitelist.md` 的 T-19/T-25/T-36/T-37/T-40/T-82/T-97/T-118/T-297；卡 `openmir2-magic-56-oracle-index-out-of-range`；oracle `PlayObject.cs` / `PlayObject.Chat.cs` / `PlayObject.Base.cs` / `PlayObject.Attack.cs` / `PlayObject.Operate.cs` / `PlayObject.Message.cs` / `BaseObject.cs` / `BaseObject.Base.cs` / `BaseObject.Message.cs` / `WorldServer.cs` / `GuildInfo.cs` / `GuildOfficial.cs` / `CastleOfficial.cs` / `UserCastle.cs` / `Merchant.cs` / `MagicManager.cs` / `ExecutionProcessingSys.cs` / `ExecutionCode.cs` / `ShutupCommand.cs` / `ShutupReleaseCommand.cs` / `ChangeSabukLordCommand.cs` / `ReAliveCommand.cs` / `TimedService.cs` / `GameSvrConf.cs` / `ServerConf.cs` / `ExpsConf.cs`；Rust `chat.rs` / `guild_cmd.rs` / `gmcmd.rs` / `queryuser.rs` / `config.rs` / `exps.rs` / `party.rs` / `shop.rs` / `attackwire.rs` / `skill_ability.rs` / `inbound.rs` 模块头与相关函数。
