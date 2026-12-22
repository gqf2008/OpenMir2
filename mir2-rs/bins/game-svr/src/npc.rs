//! NPC 脚本运行时宿主（M3⑥-实现 3 第①片：**离线核心**）——`openmir2-m3-quest-dialog-wiring`。
//!
//! 本模块把 `crates/script` 的引擎（M4 已交付）接到 GameSvr 的**世界宿主**这一侧：
//! 装载隐藏任务 NPC 的脚本、按 oracle 的 `NpcGotoLable` 口径进入 `GotoLable`，并把
//! `GotoLableSendMerChantSayMsg` 的说词收成可下发帧。**本片不碰 `lib.rs` 的会话接线**
//! （`SessionGround`/`World` → [`NpcPlayer`] 的映射、socket 下发）——那是第②片。
//!
//! # oracle 锚（逐行）
//!
//! ```text
//! 进世界 @Login（PlayObject.cs:1440）：
//!   if (SystemShare.ManageNPC != null) SystemShare.ManageNPC.GotoLable(this, "@Login", false);
//!     └─ INormNpc.GotoLable（NormNpc.cs:1889）→ ScriptEngine.GotoLable（ScriptEngine.cs:38）
//!   NpcGotoLable（PlayObject.cs:4880）先把 ScriptGotoCount 清零再转发（本模块的 goto_count_limit 同源）
//!
//! 用物品 @StdModeFunc*（PlayObject.Base.cs:1072 UseStdModeFunItem）：
//!   if (SystemShare.FunctionNPC != null) { FunctionNPC.GotoLable(this, "@StdModeFunc" + stdItem.AniCount, false); }
//!     └─ FunctionNPC = QFunction（`Market_Def/QFunction-0.txt`，Merchant 装载）
//!
//! 说词帧（ScriptEngine.cs:987-998 GotoLableSendMerChantSayMsg）：
//!   sMsg = normNpc.GetLineVariableText(playerActor, sMsg);
//!   playerActor.GetScriptLabel(sMsg);
//!   boFlag ⇒ SendPriorityMsg(RM_MERCHANTSAY, 0,0,0,0, normNpc.ChrName + '/' + sMsg, High)
//!   否则   ⇒ SendMsg(normNpc, RM_MERCHANTSAY, 0,0,0,0, normNpc.ChrName + '/' + sMsg)
//! 下行（PlayObject.Message.cs:1702-1724）：
//!   SM_MERCHANTSAY(643) = MakeMessage(SM_MERCHANTSAY, ActorId, MakeWord(nParam1,nParam2), 0, 1)
//!                         尾 = EDCode.EncodeString(ChrName + '/' + sMsg)
//!
//! 脚本装载（NormNpc.cs:1591 LoadNPCScript / Merchant.cs:1094）：
//!   任务 NPC：ScriptParsers.LoadScript(this, FilePath, ChrName)  ⇒ boFlag = false（ScriptParsers.cs:65-72）
//!   QFunction：ScriptParsers.LoadScriptFile(this, "Market_Def", scriptPath, true) ⇒ boFlag = true
//! ```
//!
//! # 与 oracle 的边界（本片登记，不在本片范围）
//!
//! - `playerActor.GetScriptLabel(sMsg)`（`<$...>`/`@...` 链的登记表）未建模：本片只产说词行。
//! - [`NpcPlayer`] 的字段目前由**调用方**（第②片：`SessionGround`/`World` 适配）填充；
//!   本片只保证「引擎 → 适配器 → 说词」这条链的取数/次序与 oracle 一致。
//! - 隐藏 NPC 的 `ActorId`：oracle 里三只（`QManage`/`QFunction`/`RobotManage`）是 `new Merchant`
//!   （`LocalDB.cs:210/268/312`）——由 `ActorMgr` 分配**真实 `ActorId`**、`NpCinitialize` 落
//!   `Envir=FindMap("0")`（`WorldServer.Merchant.cs:37-62`）。本模块的 [`NpcHost::goto_label`]
//!   （`@Login`/`@StdModeFunc` 入口）沿用 `ActorId=0`/`Envir=null` 的旧口径（登记）；
//!   **click/select 入口**（卡 `openmir2-hidden-npc-world-entities`）走世界实体 id + 商人脚本表，
//!   与 oracle 的真实 `ActorId` 口径一致。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use crate::gmcmd;
use mir2_envir::mapquest::QuestNpcRecord;
use mir2_script::engine::quest_state::QuestBitmap;
use mir2_script::engine::vars::get_val_name_no;
use mir2_script::engine::{Engine, PoseInfo, ScriptNpc, ScriptPlayer};
use mir2_script::{LocalFs, ScriptInfo, ScriptParsers};
use mir2_shared::hutil32::{arrest_string_ex_ref, compare_lstr_prefix, ArrestWrite};

/// `GotoLableSendMerChantSayMsg`（`ScriptEngine.cs:991/996`）的说词行：`normNpc.ChrName + '/' + sMsg`。
#[must_use]
pub fn merchant_say_text(chr_name: &str, msg: &str) -> String {
    format!("{chr_name}/{msg}")
}

/// 说词行的 **GBK 原文**（`normNpc.ChrName + '/' + sMsg` 的字节编码）。
///
/// **F-2 订正**（reviewer-5 `b164fa48`）：这**不是** oracle 线上字节。线上尾 =
/// `SendSocket(ClientMsg, EDCode.EncodeString(processMsg.Msg))`（`PlayObject.Message.cs:1724`）
/// ⇒ `edcode::encode(self)`（6-bit 变换，`EncryptUtil.cs:108-140`）；本仓权威移植 =
/// `crates/protocol::edcode::encode`。本函数只产**未编码的 GBK 原文**，编码在
/// [`crate::smframe::sm_merchantsay`] 里做（与 `sm_hear` 同结构）。
#[must_use]
pub fn merchant_say_gbk(chr_name: &str, msg: &str) -> Vec<u8> {
    let text = merchant_say_text(chr_name, msg);
    encoding_rs::GBK.encode(&text).0.into_owned()
}

/// `MsgType.Cust`（`src/Modules/SystemModule/Enums/MsgType.cs`：`System,Notice,Hint,Say,Castle,Cust,...` ⇒ 5）。
///
/// 只用于 `BaseObject.SysMsg` 的 default 支判定（`BaseObject.cs:1670-1680`）。
const MSG_TYPE_CUST: i32 = 5;

/// `(byte)MessagePriority.High`（`src/OpenMir2/Enums/MessagePriority.cs:20`）。
const PRIO_HIGH: u8 = 0;
/// `(byte)RM_MERCHANTSAY` = `11009 & 0xFF` = 1（`BaseObject.Message.cs:181` 的 `(byte)wIdent`）。
const PRIO_RM_MERCHANTSAY: u8 = (mir2_protocol::messages::RM_MERCHANTSAY & 0xFF) as u8;

/// 一条待下发的 `RM_MERCHANTSAY`（`ScriptEngine.cs:991/996` 的两个入队点）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SayMsg {
    /// `normNpc.ChrName`（说词前缀）。
    pub npc_name: String,
    /// 引擎产出的**原始**说词（`GetLineVariableText` 之后；未加 `ChrName + '/'`）。
    pub raw_msg: String,
    /// 线上行 = `npc_name + '/' + raw_msg`（[`merchant_say_text`]）。
    pub text: String,
    /// `true` = `SendPriorityMsg(..., High)`（`:993`）；`false` = `SendMsg`（`:997`）。
    pub priority: bool,
    /// 说这句话的 NPC 的 `ActorId`（`baseObject.ActorId`，`BaseObject.Message.cs:154`）。
    /// 非 priority 支的 `SM_MERCHANTSAY.Recog` 用它（G-4：旧实现恒 0）。
    pub npc_actor_id: i32,
}

/// oracle `MsgQueue` 的**出队序**（`BaseObject.Base.cs:25-32` 的 `while (GetMessage(...))` +
/// `BaseObject.Message.cs:337` 的 `TryDequeue`）：
///
/// - `SendPriorityMsg(..., MessagePriority.High)` 入队优先级 = `(byte)High = 0`（`BaseObject.Message.cs:30`）；
/// - `SendMsg(normNpc, ...)` 入队优先级 = `(byte)RM_MERCHANTSAY = 11009 & 0xFF = 1`（`:181`）。
///
/// ⇒ 出队是**优先级字节升序**：`High` 组（0）先、`SendMsg` 组（1）后。但 oracle 用的是
/// `PriorityQueue<SendMessage, byte>`（.NET 8 **四叉最小堆**，`ActorEntity.cs:16`）：**同优先级
/// 不是入队序**（3 条等优先级出队 `[0,2,1]`、4 条 `[0,3,2,1]`；dotnet 实跑 = 本仓
/// [`game_svr::msgqueue::NetPriorityQueue`]）。脚本连续多条 `SendMsg`/`SendPriorityMsg` 是**常态**
/// （一段 NPC 对白逐行出队）⇒ 组内必须按堆序，不能按引擎调用序。
///
/// 实现：整批说词按入队序灌一份堆再出队（0 < 1 ⇒ 两个组天然分成前后两段，组内是各自的 sift 序）。
/// 卡 `openmir2-frame-drain-order-audit` 之前是「priority 组 ++ 非 priority 组」= 稳定退化。
#[must_use]
pub fn dequeue_order(says: &[SayMsg]) -> Vec<&SayMsg> {
    let mut heap: game_svr::msgqueue::NetPriorityQueue<&SayMsg> =
        game_svr::msgqueue::NetPriorityQueue::new();
    for s in says {
        // `SendPriorityMsg(..., High)` ⇒ `(byte)MessagePriority.High` = 0；`SendMsg` ⇒ `(byte)wIdent` = 1。
        let priority = if s.priority {
            PRIO_HIGH
        } else {
            PRIO_RM_MERCHANTSAY
        };
        heap.enqueue(s, priority);
    }
    let mut out = Vec::with_capacity(says.len());
    while let Some(s) = heap.dequeue() {
        out.push(s);
    }
    out
}

/// 脚本引擎 `playerActor.SendMsg(...)` 一次调用的原始实参（供第②片按 `MsgQueue` 出队序落帧）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendMsg {
    pub ident: i32,
    pub w_param: i32,
    pub n_param1: i32,
    pub n_param2: i32,
    pub n_param3: i32,
    pub msg: Option<String>,
}

/// 脚本文件装载失败（`LoadPanic`：C# 异常穿透，调用方登记；不静默吞）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NpcLoadFailure {
    pub chr_name: String,
    pub file_path: String,
    pub script_name: String,
    pub reason: String,
}

/// 脚本装载**中止**（oracle 异常穿透 `NpCinitialize` 整条初始化链）时携带的部分状态。
///
/// 卡 `openmir2-quests-parity` §10.7：调用方必须**保留** [`Self::partial`]（oracle 异常前已
/// `new` 出来的前缀 NPC 留在内存里），而不是丢弃整批——否则「中止后前缀集合」无法与 oracle
/// 对拍，且 `partial` 会变成死代码。
#[derive(Debug)]
pub struct NpcLoadAbort {
    /// 触发中止的解析异常（`LoadScriptFile` 穿透）。
    pub panic: mir2_script::LoadPanic,
    /// 异常前已成功装载的前缀宿主（`defs` 顺序 = oracle 的构造顺序）。
    pub partial: NpcHost,
    /// 失败脚本的身份（oracle 的异常栈不带这些；由探针按「异常时正在装载的那条」记录，两侧对拍）。
    pub failing: NpcLoadFailure,
}

/// 一个 NPC 的**运行时**记录（身份 + 脚本）。
#[derive(Debug)]
pub struct NpcDef {
    /// `NormNpc.ChrName`。
    pub chr_name: String,
    /// `NormNpc.FilePath`（`MapQuest_def`/`Market_Def`/`Robot_def`）。
    pub file_path: String,
    /// `Merchant.ScriptName`（仅 `QFunction` 为 `Some("QFunction")`）。
    pub script_name: Option<String>,
    pub is_hide: bool,
    pub is_quest: bool,
    /// `NormNpc.ScriptList`（装载顺序 = 文件里出现的顺序）。
    pub scripts: Vec<ScriptInfo>,
    /// 脚本文件是否实际存在（oracle `File.Exists` 口径；缺 ⇒ 不解析、不报错、`ScriptList` 为空）。
    pub loaded: bool,
    /// `BaseObject.ActorId`（`ActorEntity()` 构造时的 `ActorMgr.GetNextIdentity()`）。
    ///
    /// 本宿主按装载序赋稳定正整数（1..），**不复刻** oracle 的全局 ActorMgr 流水号：
    /// 那需要整个世界（怪物/商人/玩家）的构造序；客户端只用它关联说话 NPC（`g_nCurMerchant`），
    /// 只要非 0 且稳定即可（G-4；精确数值登记为口径差）。
    pub actor_id: i32,
}

/// `NormNpc.Castle` 的只读快照（`$OWNERGUILD/$LORD/$CASTLENAME/...` 展开用）。
///
/// 城堡家族（⑧）尚未在宿主落地 ⇒ 生产恒 `None`（= oracle `Castle == null` 的 `"????"` 支）；
/// 本结构只为把 oracle 的**非 null 分支**也能被构造级用例钉住。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct CastleVars {
    /// `Castle.sName`（`$CASTLENAME`）。
    pub name: String,
    /// `Castle.OwnGuild`（`$OWNERGUILD`；oracle 空串 ⇒ `"游戏管理"`）。
    pub own_guild: String,
    /// `Castle.MasterGuild.GetChiefName()`（`$LORD`；`None` = MasterGuild 为 null ⇒ `"管理员"`）。
    pub lord: Option<String>,
    /// `Castle.TotalGold`（`$CASTLEGOLD`；`CastleOfficial.cs:44-47`）。
    pub total_gold: i32,
    /// `Castle.TodayIncome`（`$TODAYINCOME`；`:48-51`）。
    pub today_income: i32,
    /// `$CASTLEDOORSTATE` 的三分支文本（`:52-69`，由宿主用
    /// [`mir2_world_bevy::castle::door_state_text`] 从 `MainDoor` 实体算出）。
    ///
    /// **`None` = `Castle.MainDoor.BaseObject == null`** ⇒ oracle 在该 token 处抛
    /// `NullReferenceException`（无 null 检查）⇒ 整页说词中止（见
    /// [`ScriptPlayer::take_say_abort`]）。
    pub main_door_state: Option<&'static str>,
    /// `Castle.UnderWar`（`$CASTLEWARDATE` 的 `NormNpc.cs:805-831` 门）。
    pub under_war: bool,
    /// `Castle.GetWarDate()`（`UserCastle.cs:712-725`）：`AttackWarList` 空 ⇒ `""`。
    pub war_date_text: String,
    /// `Castle.GetAttackWarList()`（`UserCastle.cs:727-...`）：空 ⇒ `""`。
    pub war_list_text: String,
    /// `HUtil32.GetDayCount(DateTime.Now, Castle.ChangeDate)`（`$CASTLEGETDAYS`）；
    /// `None` = `ChangeDate` 解析不出（登记，保留 token 原样）。
    pub get_days: Option<i32>,
    /// `Castle.ChangeDate.ToString("yyyy-MM-dd HH:mm:ss")`（`$CASTLECHANGEDATE`，
    /// `NormNpc.cs:856-870`）。
    pub change_date_text: Option<String>,
}

/// `NormNpc.GetVariableText` / `Merchant.GetVariableText` 需要的**非玩家**取值。
///
/// oracle 的变量表一半来自 `SystemShare.Config`（服务器名、货币名、升级费…），一半来自
/// NPC 自身（`PriceRate`、`Castle`）；本结构把这些在说词展开前一次性喂给 [`NpcPlayer`]。
/// 缺省值 = oracle `GameSvrConf` ctor（`GameSvrConf.cs:1233/1320/1321/1420`）。
#[derive(Clone, Debug)]
pub struct NpcVars {
    /// `$GLOBAL` 动态变量表（oracle `SystemShare.DynamicVarList`：**服务器级、跨玩家共享**）。
    ///
    /// `Rc<RefCell<…>>` ⇒ `NpcVars::clone()`（`lib.rs` 的 `p.vars = vars.clone()`）仍指向同一张表；
    /// 单线程世界由 `no_parallel` 守卫，`RefCell` 只用来提供 `&mut`（卡 `openmir2-script-dyn-var-host`）。
    pub global_dyn_vars: std::rc::Rc<std::cell::RefCell<crate::DynVarStore>>,
    /// `$HUMAN`/`$ACCOUNT` 的**按角色**动态变量表（oracle `PlayObject.DynamicVarMap`，两者同表）。
    ///
    /// 键 = `ChrName` 大写折叠；`Rc<RefCell<…>>` ⇒ `NpcVars::clone()` 仍指向同一张宿主表，
    /// 脚本漏斗无需改签名即可读写。**偏差**：oracle 生命周期 = `PlayObject`（登出即销毁），
    /// 本仓为进程级 ⇒ 登出清账点未接（T-222 登记）。
    pub session_dyn_vars:
        std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<String, crate::DynVarStore>>>,
    /// `SystemShare.Config.ServerName`（缺省 `SKY引擎`）。
    pub server_name: String,
    /// `SystemShare.Config.GameGoldName`（缺省 `元宝`）。
    pub game_gold_name: String,
    /// `SystemShare.Config.GamePointName`（缺省 `游戏点`）。
    pub game_point_name: String,
    /// `SystemShare.Config.UpgradeWeaponPrice`（缺省 `10000`；`$UPGRADEWEAPONFEE`）。
    pub upgrade_weapon_price: i32,
    /// `SystemShare.Config.HumanMaxGold`（`GameSvrConf.cs:1451` 缺省 `10000000`）——
    /// `PlayObject.IncGold`（`PlayObject.Base.cs:168-175`）的上限。脚本 `GIVE 金币` 与
    /// 拾取/交易共用同一个配置项；本字段是脚本侧 `NpcPlayer` 快照的取值源。
    pub human_max_gold: i32,
    /// `Merchant.PriceRate`（`$PRICERATE`）。
    pub price_rate: i32,
    /// `NormNpc.Castle`（`$OWNERGUILD/$LORD/$CASTLENAME/...`）。
    pub castle: Option<CastleVars>,
    /// 本 NPC 是否为 `CastleOfficial`（`Npcs.txt` type 2）⇒ `GetVariableText` 走
    /// `CastleOfficial` 的覆写（`CastleOfficial.cs:33-91`：base 之后 `Castle==null ⇒ "????"`，
    /// 再 8 个 token）。
    pub castle_official: bool,
    /// `SystemShare.Config.RepairDoorPrice`（`$REPAIRDOORGOLD`，`CastleOfficial.cs:70-73`；
    /// 缺省 = `GameSvrConf.cs:1794` 的 `2000000`，部署 `Server.conf:308` 同值）。
    pub repair_door_price: i32,
    /// `RepairWallPrice`（`$REPAIRWALLGOLD`；缺省 `500000`，部署 `:309`）。
    pub repair_wall_price: i32,
    /// `HireGuardPrice`（`$GUARDFEE`；缺省 `300000`，部署 `:306`）。
    pub hire_guard_price: i32,
    /// `HireArcherPrice`（`$ARCHERFEE`；缺省 `300000`，部署 `:307`）。
    pub hire_archer_price: i32,
    /// `CastleMgr.GetCastle(0)` 的实时快照（`NormNpc.cs:805-818` 的 `$CASTLEWARDATE` 回退源）。
    pub castle_zero: Option<CastleVars>,
    /// 本 NPC 的 `ActorId`（`$CASTLEWARDATE` 命中的「`Castle = GetCastle(0)` 写回」按它记账）。
    pub npc_actor_id: i32,
    /// **`Castle` 回退写回的持久集**：`$CASTLEWARDATE` 在 `Castle == null` 时把 NPC 的 `Castle`
    /// 改成 `GetCastle(0)`（oracle 是字段赋值，**跨次对话保留**）⇒ 本表记录「已写过回退」的 NPC，
    /// 宿主下次解析该 NPC 的城堡时优先用它。`Rc<RefCell<…>>` ⇒ `NpcVars::clone()` 仍共享。
    pub castle_zero_sticky: std::rc::Rc<std::cell::RefCell<std::collections::BTreeSet<i32>>>,
    /// `DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss")` 的注入串（`$DATETIME`，
    /// `NormNpc.cs:356-359` 的墙钟）。宿主在每次脚本入口重填（oracle 在展开时刻读时钟）。
    pub wall_clock: String,
    /// `UseItems[Weapon]` 的展示名（`$USERWEAPON`；`None`/空 = `无`）。
    pub user_weapon: Option<String>,
    /// `PlayObject.MyGuild?.GuildName`（`$GUILDNAME`）。
    pub guild_name: Option<String>,
    /// `SystemShare.Config.GlobalVal`（`int[500]`）。
    pub global_val: Vec<i32>,
    /// `SystemShare.Config.GlobaDyMval`（`int[500]`）。
    pub globa_dy_mval: Vec<i32>,
    /// `SystemShare.Config.GlobalAVal`（`string[500]`）。
    pub global_a_val: Vec<String>,
    /// `M2Share.High*Human` 的 `GetMyInfo()`；`None` = 无人 ⇒ `????`（`NormNpc.cs:362-435`）。
    pub high_level_info: Option<String>,
    pub high_pk_info: Option<String>,
    pub high_dc_info: Option<String>,
    pub high_mc_info: Option<String>,
    pub high_sc_info: Option<String>,
    pub high_online_info: Option<String>,
    /// `SystemShare.MapMgr` 已装载地图的逻辑名表（脚本 `SETMPAMODE` 的
    /// `MapMgr.FindMap(sMapName) != null` 门；宿主从 [`mir2_envir::MapRegistry`] 灌入）。
    /// 缺省空 ⇒ `map_exists` 恒 `false`（与「无注册表」同口径）。
    pub map_names: Vec<String>,
    /// `SendBroadCastMsg` 的 `SystemShare.Config` 半边（`ShowPreFixMsg`/`SysMsgPreFix`）：
    /// 脚本 `SENDMSG 0-3`（`world_broadcast`）在**全部收件人**的正文前拼的那段前缀。
    pub broadcast: BroadcastCfg,
    /// `SystemShare.Config.{Red,Green,Blue}CustMsgF/BColor`（`BaseObject.SysMsg` 的
    /// `SM_SYSMESSAGE` 色词；见 [`SysMsgCfg`]）。
    pub sys_msg: SysMsgCfg,
    /// 脚本引擎消费的 10 个字符串模板（`String.conf [String]` T-306..T-315；卡
    /// `openmir2-string-template-config-20261221`）。`Default` = `MessageSettings` 源码缺省；
    /// 生产由 `npc_vars_from` 从 `EnterConfig.string_conf.script_templates()` 灌入。
    pub script_templates: mir2_script::engine::ScriptTemplates,
}

/// `WorldServer.SendBroadCastMsg`（`WorldServer.cs:1867`）读的 `SystemShare.Config` 半边。
///
/// **`EnableChatServer`（`GameSvrConf.cs:110`，ctor `:1279` = false）不建模**：该字段在本 oracle
/// 树上**没有任何配置读点**（`grep -rn EnableChatServer src/ --include=*.cs` 只有字段声明与 ctor
/// 赋值）⇒ 恒 `false` ⇒ `SendBroadCastMsg` 的 `else` 支（逐玩家 `SysMsg`）恒走，省略等价
/// （与 `FrnEngn.IsFull()` 恒 false 的 O-4 登记同口径）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroadcastCfg {
    /// `SystemShare.Config.ShowPreFixMsg`（`ServerConf.cs:529` 的 `[Setup] ShowPreFixMsg`；
    /// 现网 `Server.conf:778` = `0` ⇒ 前缀支不可达）。
    pub show_prefix_msg: bool,
    /// `SystemShare.Config.SysMsgPreFix`（`String.conf:67` 的 `[String] SysMsgPreFix`；
    /// oracle 源码缺省 `〖系统〗`，见 `GameSvrConf.cs:1842`）。
    ///
    /// **登记**：本仓 `String.conf [String]` 装载器（`enter.rs::MessageSettings`）尚未解析该键
    /// ⇒ 生产取源码缺省；现网值为 `系统：`，但 `ShowPreFixMsg=0` 使该差异**不可达**
    /// （与 `line_notice` 的 `LineNoticePreFix` 同一登记口径）。
    pub sys_msg_prefix: String,
    /// `SystemShare.Config.CustMsgPreFix`（`GameSvrConf.cs:1062`，ctor `:1848` = `〖祝福〗`）：
    /// `MsgType.Cust` 广播的前缀（`WorldServer.cs:1756-1758`）。
    ///
    /// **登记**：本仓 `String.conf [String]` 装载器尚未解析该键 ⇒ 生产取源码缺省；
    /// 现网 `ShowPreFixMsg=0` 使该差异不可达（同 `sys_msg_prefix` 登记口径）。
    pub cust_msg_prefix: String,
}

impl Default for BroadcastCfg {
    fn default() -> Self {
        Self {
            // `GameSvrConf.cs:1751` 的 ctor 缺省。
            show_prefix_msg: false,
            // `GameSvrConf.cs:1842` 的 ctor 缺省。
            sys_msg_prefix: "〖系统〗".to_string(),
            cust_msg_prefix: "〖祝福〗".to_string(),
        }
    }
}

/// `BaseObject.SysMsg`（`BaseObject.cs:1588-1686`，**非 `MsgType.Notice` 支**）用的色词。
///
/// oracle 取值源 = `SystemShare.Config` 的颜色缺省（`GameSvrConf.cs:1536` 的 `GreenMsgFColor` 一族；
/// `ServerConf.cs:329-343` 的 `ReadWriteByte("Setup", ...)` 覆盖）。本仓由宿主按 `[Setup]`
/// 灌入；缺省 = oracle 缺省。
///
/// **未建模**：`MsgType.Notice` 的 `[`/`<`/`{` 三支（`RM_MOVEMESSAGE`/`RM_SYSMESSAGE` 彩色公告 +
/// `ShowPreFixMsg`/`LineNoticePreFix` 前缀）。脚本引擎（`ExecutionProcessingSys.cs` /
/// `ConditionProcessingSys.cs`）**没有任何 `MsgType.Notice` 调用点**（grep 0 命中）⇒ 该支对脚本
/// 不可达；宿主另有 `line_notice` 模块承载公告下行。`MsgType.Cust` 同样不在脚本调用面上
/// （保留 [`SysMsgCfg::cust`] 只为逐支对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SysMsgCfg {
    /// `RedMsgFColor/RedMsgBColor`（oracle 缺省 `0xFF/0x38`）。
    pub red: (u8, u8),
    /// `GreenMsgFColor/GreenMsgBColor`（缺省 `0xDB/0xFF`）。
    pub green: (u8, u8),
    /// `BlueMsgFColor/BlueMsgBColor`（缺省 `0xFF/0xFC`）。
    pub blue: (u8, u8),
    /// `CustMsgFColor/CustMsgBColor`（缺省 `0xFC/0xFF`）。
    pub cust: (u8, u8),
    /// `HearMsgFColor/HearMsgBColor`（`BaseObject.Base.cs:478` 的 `btHearMsgFColor/BColor`；
    /// oracle 缺省 `0x00/0xFF`，现网 `Server.conf:592/593` = `0/255`）——
    /// 脚本 `SENDMSG 4`（`normNpc.SendSayMsg` ⇒ `SendRefMsg(RM_HEAR, …)`）的 `Param` 色词。
    pub hear: (u8, u8),
}

impl Default for SysMsgCfg {
    fn default() -> Self {
        Self {
            red: (0xFF, 0x38),
            green: (0xDB, 0xFF),
            blue: (0xFF, 0xFC),
            cust: (0xFC, 0xFF),
            hear: (0x00, 0xFF),
        }
    }
}

impl Default for NpcVars {
    fn default() -> Self {
        Self {
            global_dyn_vars: std::rc::Rc::new(std::cell::RefCell::new(
                crate::DynVarStore::default(),
            )),
            session_dyn_vars: std::rc::Rc::new(std::cell::RefCell::new(
                std::collections::BTreeMap::new(),
            )),
            server_name: "SKY引擎".to_string(),
            game_gold_name: "元宝".to_string(),
            game_point_name: "游戏点".to_string(),
            upgrade_weapon_price: 10_000,
            human_max_gold: 10_000_000,
            price_rate: 100,
            castle: None,
            castle_official: false,
            castle_zero: None,
            npc_actor_id: 0,
            castle_zero_sticky: std::rc::Rc::new(std::cell::RefCell::new(
                std::collections::BTreeSet::new(),
            )),
            repair_door_price: 2_000_000,
            repair_wall_price: 500_000,
            hire_guard_price: 300_000,
            hire_archer_price: 300_000,
            wall_clock: String::new(),
            user_weapon: None,
            guild_name: None,
            global_val: vec![0; 500],
            globa_dy_mval: vec![0; 500],
            global_a_val: vec![String::new(); 500],
            high_level_info: None,
            high_pk_info: None,
            high_dc_info: None,
            high_mc_info: None,
            high_sc_info: None,
            high_online_info: None,
            map_names: Vec::new(),
            broadcast: BroadcastCfg::default(),
            sys_msg: SysMsgCfg::default(),
            script_templates: mir2_script::engine::ScriptTemplates::default(),
        }
    }
}

/// 一个**商人**的运行时脚本条目（`Merchant.ScriptList` + 变量展开所需的 NPC 侧字段）。
#[derive(Debug)]
pub struct MerchantNpc {
    /// `Merchant.ScriptList` 与身份（`file_path` = `Market_Def`，`actor_id` = 世界实体 id）。
    pub def: std::rc::Rc<NpcDef>,
    /// `Merchant.PriceRate`（构造默认 100；脚本 `%` 行覆盖）。
    pub price_rate: i32,
    /// `NormNpc.Castle`（`Initialize` 的 `InCastleWarArea`；本宿主未建模 ⇒ `None`）。
    pub castle: Option<CastleVars>,
    pub map_name: String,
    pub curr_x: i32,
    pub curr_y: i32,
    /// 该条目的 `Envir` 根（`SCRIPTNAMELIST`/`ADDNAMELIST` 等文件列表类条件/动作拼绝对路径用）。
    ///
    /// `Merchant.txt` 商人路径**不注入**（`None`；与接线前逐字节相同，T-220 登记）；隐藏脚本 NPC
    /// （`QManage`/`QFunction`/`RobotManage`）由宿主在建实体时注入真实 `Envir` 根——它们与
    /// `NpcHost::goto_label`（`@Login`/`@StdModeFunc`）走**同一份** `NpcDef`，两入口必须同源。
    pub envir_root: Option<std::path::PathBuf>,
}

/// 商人脚本表（`ActorId → Merchant.ScriptList`）。
///
/// oracle 用 `SystemShare.ActorMgr.Get<INormNpc>(actorId)` 找脚本；本宿主以世界实体 id
/// （= `ActorId`）为键。`ScriptInfo` 不 Clone ⇒ 表只在装载时建一次，宿主按引用使用
/// （**禁止**每次 `GotoLable` 重新 `load_script_file`，见 `crates/envir::LoadedMerchant`）。
#[derive(Debug, Default)]
pub struct MerchantScriptBook {
    /// `SystemShare.Config.ScriptGotoCountLimit`。
    pub goto_count_limit: i32,
    by_actor: BTreeMap<i32, MerchantNpc>,
}

impl MerchantScriptBook {
    #[must_use]
    pub fn new(goto_count_limit: i32) -> Self {
        Self {
            goto_count_limit,
            by_actor: BTreeMap::new(),
        }
    }

    pub fn insert(&mut self, entry: MerchantNpc) {
        self.by_actor.insert(entry.def.actor_id, entry);
    }

    /// **L2-5 ④b-1**：把**另一个区**的商人脚本表并入本表（进程级单实例宿主）。
    ///
    /// 键 = `ActorId`；多区时各区 id 段互斥（`zone_id_base`）⇒ 正常情况下两表键集不相交。
    /// 撞键 ⇒ **panic（fail-closed）**：那意味着两个区拿到同一实体 id（段隔离已坏），
    /// 静默覆盖会让脚本表指向错误实体。
    pub fn merge(&mut self, other: MerchantScriptBook) {
        for (id, npc) in other.by_actor {
            assert!(
                !self.by_actor.contains_key(&id),
                "商人脚本表 ActorId 撞键 {id}：跨区 id 段隔离被破坏（fail-closed）"
            );
            self.by_actor.insert(id, npc);
        }
    }

    /// **隐藏脚本 NPC 的脚本登记**（卡 `openmir2-hidden-npc-world-entities`）。
    ///
    /// 把 `NpcHost` 的**同一份** `NpcDef`（[`NpcHost::def_rc`] 给出的 `Rc` 共享）以
    /// `def.actor_id`（= 世界实体 id，[`NpcHost::set_actor_id`] 已改写）为键挂进本表。
    ///
    /// oracle 里"脚本表"就是 `ActorMgr` 里的那个 `Merchant` 对象本身：`@Login`/`@StdModeFunc`
    /// 走 `SystemShare.ManageNPC`/`FunctionNPC`，`CM_CLICKNPC`/`CM_MERCHANTDLGSELECT` 走
    /// `FindMerchant(actorId)`——**同一个对象、同一份 `ScriptList`**。本表用 `Rc` 共享复刻
    /// 这一点（禁止二次解析：重名 label 会重抽 `rename_rand`，见 `crates/envir::LoadedMerchant`）。
    ///
    /// `price_rate` = `Merchant` ctor 缺省 100（`Merchant.cs:82-110`）；`castle` = `None`
    /// （`NormNpc.Initialize` 的 `InCastleWarArea` 对 `(0,0)` 恒 `null`，部署件同）。
    pub fn insert_host_def(
        &mut self,
        def: std::rc::Rc<NpcDef>,
        map_name: String,
        curr_x: i32,
        curr_y: i32,
        envir_root: Option<std::path::PathBuf>,
    ) {
        let actor_id = def.actor_id;
        self.by_actor.insert(
            actor_id,
            MerchantNpc {
                def,
                price_rate: 100,
                castle: None,
                map_name,
                curr_x,
                curr_y,
                envir_root,
            },
        );
    }

    #[must_use]
    pub fn get(&self, actor_id: i32) -> Option<&MerchantNpc> {
        self.by_actor.get(&actor_id)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.by_actor.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_actor.is_empty()
    }

    /// `ScriptEngine.GotoLable(player, actorId, label, boExtJmp)`（`ScriptEngine.cs:38-129`）
    /// 的商人侧入口：按实体 id 取 `ScriptList`，跑引擎并收说词。
    ///
    /// `None` = `ActorMgr.Get(actorId)` 为 null（未装载脚本/非商人）——oracle 的
    /// `if (normNpc == null) return;`（`ScriptEngine.cs:131-136`）。
    pub fn goto_label(
        &self,
        actor_id: i32,
        player: &mut NpcPlayer<'_, '_>,
        label: &str,
        bo_ext_jmp: bool,
    ) -> Option<Vec<SayMsg>> {
        let entry = self.get(actor_id)?;
        // `Merchant.GetVariableText` 覆写在基类之后读 `PriceRate`；`NormNpc` 的 `Castle` 支读
        // `Initialize` 落下的城堡快照。两者都由本表在入口注入。
        player.vars.price_rate = entry.price_rate;
        // `NormNpc.Castle` 是**对象引用**（oracle 每次展开读实时值）；宿主在脚本入口用
        // `world.castles[i]` 的实时快照预填 `player.vars.castle`，这里只在装载期就带快照的
        // 条目（商人配置）上覆写，避免把宿主的实时值清回 `None`。
        if entry.castle.is_some() {
            player.vars.castle = entry.castle.clone();
        }
        let (map_name, curr_x, curr_y) = (entry.map_name.clone(), entry.curr_x, entry.curr_y);
        Some(run_goto_label(
            &entry.def,
            actor_id,
            &map_name,
            curr_x,
            curr_y,
            self.goto_count_limit,
            // 商人路径恒 `None` ⇒ 文件列表类条件按「文件不存在」（与接线前逐字节相同；T-220 登记）。
            // 隐藏脚本 NPC 条目由宿主注入真实 Envir 根（[`MerchantScriptBook::insert_host_def`]）。
            entry.envir_root.as_deref(),
            player,
            label,
            bo_ext_jmp,
            // 商人/固定 NPC 挂在世界里 ⇒ `Envir != null`。
            true,
        ))
    }
}

/// **隐藏任务 NPC 的世界实体**（卡 `openmir2-hidden-npc-world-entities`；`QuestNpcList` 侧）。
///
/// oracle 事实（逐行）：
/// - `QMangeNpc()`/`RobotNpc()`（`LocalDB.cs:236/293`）把 `MapQuest_def/QManage.txt`、
///   `Robot_def/RobotManage.txt` 建成 `new Merchant { MapName="0", CurrX=0, CurrY=0, IsHide=true }`
///   并 `AddQuestNpc`（`:270/317`）⇒ 它们在 `ActorMgr` 里有**真实 `ActorId`**，
///   `NpCinitialize`（`WorldServer.Merchant.cs:37`）给它们 `Envir = FindMap("0")` 并 `Initialize()`。
/// - 部署件 `0.map` 的 `(0,0)` 是 `HighWall` ⇒ `CanWalk` 假 ⇒ `AddToMap` 不执行 ⇒ 挂图失败；
///   `AddtoMapSuccess && !IsHide` 不成立（`IsHide=true`）⇒ **留在列表**、不在任何格 `obj_list`
///   ⇒ 不进他人 AOI。
/// - `FindMerchant(actorId)` 命中的是**同一批** `Merchant` 对象 ⇒ 用它们的 `ActorId` 发
///   `CM_CLICKNPC`/`CM_MERCHANTDLGSELECT` 会执行其 `ScriptList`（`NormNpc.Click`/`UserSelect`）。
///
/// 本函数建 `npc` 态实体（`npc_type = 0` = `Merchant`，`merchant_lookup` ⇒ `Merchant`；
/// `npc_tick` 的 type 0 支 = `Merchant.Run`），ctor 4 抽**由调用方从构造段账本预置**
/// （[`mir2_world_bevy::World::insert_npc_pre_drawn`]，不重抽）。
#[must_use]
pub fn insert_hidden_quest_npc(
    world: &mut mir2_world_bevy::World,
    record: &mir2_envir::QuestNpcRecord,
    map_id: usize,
    ctor: mir2_world_bevy::BaseAnimalCtorDraws,
) -> Option<i32> {
    world.insert_npc_pre_drawn(
        mir2_world_bevy::npc::NpcSpawn {
            name: record.chr_name.clone(),
            x: i32::from(record.curr_x),
            y: i32::from(record.curr_y),
            map_id,
            state: mir2_world_bevy::npc::NpcState {
                // `LocalDB.cs:210/268/312` 三只都是 `new Merchant` ⇒ `LoadNpcs` 的 switch 口径
                // 对应 `case 0`（`Merchant`）；`IsHide` 来自记录（oracle 恒 true）。
                npc_type: mir2_world_bevy::npc::NPC_TYPE_MERCHANT,
                npc_flag: record.npc_flag,
                appr: record.appr,
                is_hide: record.is_hide,
                ..mir2_world_bevy::npc::NpcState::default()
            },
        },
        ctor,
    )
}

/// NPC 脚本运行时宿主。
#[derive(Debug, Default)]
pub struct NpcHost {
    /// Envir 根（`ScriptParsers.LoadScriptFile` 的 `envir_root`）。
    pub envir_root: PathBuf,
    /// 已装载的 NPC（顺序 = `add_quest_npc` 先、`add_merchant` 后）。
    pub defs: Vec<std::rc::Rc<NpcDef>>,
    /// 装载失败的脚本（`LoadPanic`）。
    pub failures: Vec<NpcLoadFailure>,
    /// `SystemShare.Config.ScriptGotoCountLimit`（`ScriptNpc::script_goto_count_limit`）。
    pub goto_count_limit: i32,
}

impl NpcHost {
    /// 按 oracle 的装载口径建宿主：任务 NPC 走 `LoadScript`（`boFlag=false`），
    /// `QFunction` 走 `Merchant.LoadScriptFile(..., true)`（`boFlag=true`）。
    ///
    /// `rename_rand` 是解析器重名 label 改名用的随机源（oracle `RandomNumber.GetRandomNumber(1,200)`；
    /// 生产路径必须传**世界同一条** RNG，见 R-4/Claim B）。
    /// 返回 `Err` = **整批中止**：oracle 的 `LoadScriptFile` 抛异常时，
    /// `WorldServer.Initialize → MerchantInitialize → NpCinitialize` 全链没有 try/catch，
    /// 异常会穿出并中止整批 NPC/商家装载（卡 `openmir2-quests-parity` §10.6）。
    ///
    /// 中止时**不丢弃**已装载的结果：`Err(NpcLoadAbort)` 携带异常前的前缀宿主（`partial`）
    /// 与失败脚本身份（`failing`）——oracle 的异常只中止**后续**装载，已 `new` 的 NPC 留在
    /// 内存里（§10.7 裁决②），调用方据此保留部分宿主并与 oracle 对拍前缀集合。
    pub fn load(
        envir_root: &Path,
        quest_npcs: &[QuestNpcRecord],
        merchants: &[QuestNpcRecord],
        goto_count_limit: i32,
        rename_rand: &mut dyn FnMut(i32, i32) -> i32,
    ) -> Result<Self, Box<NpcLoadAbort>> {
        let parsers = ScriptParsers::new();
        let fs = LocalFs;
        let mut defs: Vec<std::rc::Rc<NpcDef>> = Vec::new();
        let failures: Vec<NpcLoadFailure> = Vec::new();
        // oracle 装载序：`MapQuestManager` 的 `AddQuestNpc` 记录先，`AddMerchant`（QFunction）后。
        for (idx, record) in quest_npcs.iter().chain(merchants.iter()).enumerate() {
            // `Merchant`（ScriptName 非空）走 `LoadScriptFile(..., boFlag=true)`；其余 `LoadScript` ⇒ false。
            let bo_flag = record.script_name.is_some();
            let script_name = record
                .script_name
                .clone()
                .unwrap_or_else(|| record.chr_name.clone());
            let (scripts, loaded) = match parsers.load_script_file(
                &fs,
                envir_root,
                &record.file_path,
                &script_name,
                bo_flag,
                rename_rand,
            ) {
                Ok(Some(outcome)) => (outcome.scripts, true),
                Ok(None) => (Vec::new(), false),
                Err(panic) => {
                    // 行为与 oracle 一致：整批中止（不记录后继续）。日志不算偏离。
                    // 但**保留前缀**：异常前已装载的 NPC 在 oracle 里已经 `new` 出来、留在内存里
                    // （§10.7 裁决②），调用方据此保留部分宿主并与 oracle 对拍前缀集合。
                    let failing = NpcLoadFailure {
                        chr_name: record.chr_name.clone(),
                        file_path: record.file_path.clone(),
                        script_name: script_name.clone(),
                        reason: panic.to_string(),
                    };
                    eprintln!(
                        "ERR NPC 脚本装载中止：chr_name={} file_path={} script_name={} reason={} 已装载={} 条",
                        failing.chr_name,
                        failing.file_path,
                        failing.script_name,
                        failing.reason,
                        defs.len()
                    );
                    return Err(Box::new(NpcLoadAbort {
                        panic,
                        partial: NpcHost {
                            envir_root: envir_root.to_path_buf(),
                            defs,
                            failures,
                            goto_count_limit,
                        },
                        failing,
                    }));
                }
            };
            defs.push(std::rc::Rc::new(NpcDef {
                chr_name: record.chr_name.clone(),
                file_path: record.file_path.clone(),
                script_name: record.script_name.clone(),
                is_hide: record.is_hide,
                is_quest: record.is_quest,
                scripts,
                loaded,
                // 稳定非 0（见字段文档；oracle 的精确流水号不复刻，登记）。
                actor_id: i32::try_from(idx + 1).unwrap_or(i32::MAX),
            }));
        }
        Ok(NpcHost {
            envir_root: envir_root.to_path_buf(),
            defs,
            failures,
            goto_count_limit,
        })
    }

    /// `QuestNpcList`/`MerchantList` 的 `FindNPC`/`GetNpc` 口径（`ChrName`，大小写不敏感）。
    #[must_use]
    pub fn find(&self, chr_name: &str) -> Option<usize> {
        self.defs
            .iter()
            .position(|d| d.chr_name.eq_ignore_ascii_case(chr_name))
    }

    /// `SystemShare.ManageNPC != null`（`WorldServer` 装载 `QManage` 后置位）：
    /// `@Login` 的守卫（`PlayObject.cs:1440` 的 `if (SystemShare.ManageNPC != null)`）。
    #[must_use]
    pub fn has_manage_npc(&self) -> bool {
        self.find("QManage").is_some_and(|i| self.defs[i].loaded)
    }

    /// `SystemShare.FunctionNPC != null`（`QFunction` 装载后置位）：
    /// `UseStdModeFunItem` 的守卫（`PlayObject.Base.cs:1072`）。
    #[must_use]
    pub fn has_function_npc(&self) -> bool {
        self.find("QFunction").is_some_and(|i| self.defs[i].loaded)
    }

    /// `PlayObject.NpcGotoLable` → `INormNpc.GotoLable` 的等价物（`bo_ext_jmp` 恒 `false` 的两处入口）。
    ///
    /// 返回该 NPC 本次产出的说词；`None` = 找不到该 `ChrName`（oracle `actor != null` 的守卫）。
    pub fn goto_label(
        &self,
        chr_name: &str,
        player: &mut NpcPlayer<'_, '_>,
        label: &str,
        bo_ext_jmp: bool,
    ) -> Option<Vec<SayMsg>> {
        let idx = self.find(chr_name)?;
        let def = &self.defs[idx];
        // 本入口（`@Login`/`@StdModeFunc`）沿用 `ActorId=0` 的旧口径（登记，见模块头）；
        // click/select 入口走 [`MerchantScriptBook::insert_host_def`] 的真实实体 id。
        Some(run_goto_label(
            def,
            0,
            "0",
            0,
            0,
            self.goto_count_limit,
            Some(self.envir_root.as_path()),
            player,
            label,
            bo_ext_jmp,
            // 本入口按 `Envir == null` 处理（登记；click/select 入口的条目 `envir_root` 已注入，
            // 但 `has_envir` 仍由世界实体身份决定——oracle 里它有 `Envir`，见卡面的历史登记）。
            false,
        ))
    }

    /// `@Login`（`PlayObject.cs:1440` 用 `SystemShare.ManageNPC`，即 `QManage`）。
    pub fn run_login(&self, player: &mut NpcPlayer<'_, '_>) -> Option<Vec<SayMsg>> {
        self.goto_label("QManage", player, "@Login", false)
    }

    /// 取某 `ChrName` 的 `NpcDef`（**共享 `Rc`**）：隐藏脚本 NPC 的"脚本表"在世界侧
    /// （本宿主）与商人书（[`MerchantScriptBook`]）之间是**同一份**——不复制 `ScriptInfo`
    /// （`crates/script` 的类型不 `Clone`，且二次解析会重抽 `rename_rand`）。
    #[must_use]
    pub fn def_rc(&self, chr_name: &str) -> Option<std::rc::Rc<NpcDef>> {
        self.find(chr_name)
            .map(|i| std::rc::Rc::clone(&self.defs[i]))
    }

    /// 把某 `ChrName` 的 `NpcDef::actor_id` 改写为**世界实体 id**（oracle `new Merchant` 的
    /// `ActorId` 由 `ActorMgr` 分配，就是 `CM_CLICKNPC`/`CM_MERCHANTDLGSELECT` 的 `Recog`）。
    ///
    /// 返回 `None` = 无此 `ChrName`，或该 `Rc` 已被共享（`Rc::get_mut` 失败）——正常装载序下
    /// 不会发生（宿主在把 def 交给商人书之前持有唯一所有权）。
    pub fn set_actor_id(&mut self, chr_name: &str, actor_id: i32) -> Option<std::rc::Rc<NpcDef>> {
        let idx = self.find(chr_name)?;
        std::rc::Rc::get_mut(&mut self.defs[idx])?.actor_id = actor_id;
        Some(std::rc::Rc::clone(&self.defs[idx]))
    }

    /// `@StdModeFunc<N>`（`PlayObject.Base.cs:1075` 用 `SystemShare.FunctionNPC`，即 `QFunction`）。
    #[cfg(test)]
    pub fn run_std_mode_func(
        &self,
        ani_count: i32,
        player: &mut NpcPlayer<'_, '_>,
    ) -> Option<Vec<SayMsg>> {
        self.goto_label(
            "QFunction",
            player,
            &format!("@StdModeFunc{ani_count}"),
            false,
        )
    }
}

/// `ScriptNpc` 适配：借 [`NpcDef`] 的脚本表 + 调用方给的实体身份，收集说词。
struct HostNpc<'a> {
    def: &'a NpcDef,
    says: Vec<SayMsg>,
    /// `SystemShare.Config.btHearMsgFColor/BColor`（`SENDMSG 4` 的 `SendRefMsg(RM_HEAR, …)`
    /// 色词；由 [`run_goto_label`] 从 `NpcPlayer.sys_msg_cfg.hear` 抄入——oracle 读的是全局
    /// `SystemShare.Config`，两侧同源）。
    hear: (u8, u8),
    /// `normNpc.Envir != null`（`BaseObject.Message.cs:385-389` 的 `SendRefMsg` 首门）。
    has_envir: bool,
    goto_count_limit: i32,
    /// `BaseObject.ActorId`（隐藏 NPC 0；商人 = 世界实体 id）。
    actor_id: i32,
    map_name: String,
    curr_x: i32,
    curr_y: i32,
    /// Envir 根（`NpcHost::envir_root` 注入；文件列表类条件/动作用它拼绝对路径）。
    /// 空串/未注入 ⇒ `None`（`check_string_list` 按「文件不存在」处理并记错误）。
    envir_root: Option<String>,
}

/// **卡 A29**：脚本动作未实现错误的限速器（同一 `label+动作` 每分钟 ≤1 条 WRN）。
static SCRIPT_ERR_WRN_LIMITER: std::sync::Mutex<
    Option<HashMap<(String, String), std::time::Instant>>,
> = std::sync::Mutex::new(None);

fn script_err_wrn_allowed(label: &str, action: &str) -> bool {
    const WINDOW: std::time::Duration = std::time::Duration::from_secs(60);
    let mut guard = SCRIPT_ERR_WRN_LIMITER
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    let key = (label.to_string(), action.to_string());
    let now = std::time::Instant::now();
    match map.get(&key) {
        Some(last) if now.duration_since(*last) < WINDOW => false,
        _ => {
            map.insert(key, now);
            true
        }
    }
}

/// **卡 A29**：把 `Engine::errors` 里**动作类** `NotImplemented` 消费成计数 + 限速 WRN。
///
/// 以前 `run_goto_label` 直接丢弃 `Engine::errors` ⇒ `UPGRADEITEM` 等未实现动作在生产脚本里
/// 完全静默（无日志、无计数）。这里只做"让错误可见"：不改动作语义、不实现那些动作。
fn surface_script_action_errors(
    errors: &[mir2_script::engine::EngineError],
    chr_name: &str,
    label: &str,
) {
    for e in errors {
        if let mir2_script::engine::EngineError::NotImplemented {
            kind,
            code,
            handler,
        } = e
        {
            if !kind.starts_with("action") {
                continue;
            }
            let n = crate::perf_counters::note_script_action_error();
            if script_err_wrn_allowed(label, handler) {
                crate::perf_counters::note_script_action_error_wrn();
                crate::glog!(
                    "WRN",
                    "脚本动作未实现：ChrName={chr_name} label={label} 动作={handler} code={code}（script_action_errors={n}；同一 label+动作每分钟最多 1 条）"
                );
            }
        }
    }
}

/// 跑一次 `ScriptEngine.GotoLable` 并收说词（[`NpcHost`] 与 [`MerchantScriptBook`] 共用）。
#[allow(clippy::too_many_arguments)]
fn run_goto_label(
    def: &NpcDef,
    actor_id: i32,
    map_name: &str,
    curr_x: i32,
    curr_y: i32,
    goto_count_limit: i32,
    // `SystemShare.GetEnvirFilePath` 的根（宿主注入；`None` ⇒ 文件列表类按「文件不存在」）。
    envir_root: Option<&std::path::Path>,
    player: &mut NpcPlayer<'_, '_>,
    label: &str,
    bo_ext_jmp: bool,
    // `normNpc.Envir != null`：商人/固定 NPC（挂在 `world.entities` 上）为真；隐藏 NPC
    // （`QManage`/`QFunction`，不经地图）为假 ⇒ `SendRefMsg` 首行 return（零帧）。
    has_envir: bool,
) -> Vec<SayMsg> {
    let mut npc = HostNpc {
        def,
        says: Vec::new(),
        hear: player.sys_msg_cfg.hear,
        has_envir,
        goto_count_limit,
        actor_id,
        map_name: map_name.to_string(),
        curr_x,
        curr_y,
        envir_root: envir_root
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_string_lossy().into_owned()),
    };
    {
        let mut engine = Engine::new(&mut npc, player);
        engine.goto_label(label, bo_ext_jmp);
        surface_script_action_errors(&engine.errors, &def.chr_name, label);
    }
    npc.says
}

impl ScriptNpc for HostNpc<'_> {
    fn actor_id(&self) -> i32 {
        self.actor_id
    }

    /// `SystemShare.GetEnvirFilePath` 的根（卡 `openmir2-script-envir-root-host`）：
    /// `NpcHost.envir_root` 由宿主注入 ⇒ `CHECKNAMELIST`/`ADDNAMELIST` 等文件列表类条件/动作
    /// 才能按 oracle 拼出 `Path.Combine(BasePath, EnvirDir, rel)`；未注入 ⇒ 缺省 `None`。
    fn envir_root(&self) -> Option<String> {
        self.envir_root.clone()
    }
    fn chr_name(&self) -> String {
        self.def.chr_name.clone()
    }
    fn map_name(&self) -> String {
        self.map_name.clone()
    }
    fn curr_x(&self) -> i32 {
        self.curr_x
    }
    fn curr_y(&self) -> i32 {
        self.curr_y
    }
    fn script_list(&self) -> &Vec<ScriptInfo> {
        &self.def.scripts
    }
    fn send_say(&mut self, msg: &str, priority: bool) {
        // `ScriptEngine.cs:989-998`：`normNpc.ChrName + '/' + sMsg`。
        self.says.push(SayMsg {
            npc_name: self.def.chr_name.clone(),
            raw_msg: msg.to_string(),
            text: merchant_say_text(&self.def.chr_name, msg),
            priority,
            npc_actor_id: self.def.actor_id,
        });
    }
    fn script_goto_count_limit(&self) -> i32 {
        self.goto_count_limit
    }
    fn path(&self) -> String {
        self.def.file_path.clone()
    }

    /// `NormNpc.SendSayMsg(msg)`（`NormNpc.cs:76-79` ⇒ `BaseObject.Base.cs:475-478`）：
    ///
    /// ```text
    /// sChrName = Race == Play ? ChrName : M2Share.FilterShowName(ChrName);
    /// SendRefMsg(RM_HEAR, 0, Config.btHearMsgFColor, Config.btHearMsgBColor, 0, sChrName + ':' + sMsg);
    /// ```
    ///
    /// **`Envir == null` ⇒ 零帧**：`SendRefMsg` 首行 `if (Envir == null) { LogService.Error(...);
    /// return; }`（`BaseObject.Message.cs:385-389` 的 `Envir == null` 早退）。隐藏 NPC（`QManage`/`QFunction`，本宿主
    /// 的 [`NpcHost::goto_label`] 传 `map_name = "0"`、`actor_id = 0`）就落这一支 ⇒ 返回 `None`。
    /// 商人/固定 NPC 都挂在 `world.entities` 上（`normNpc.Envir != null`）⇒ 返回 `Some`。
    ///
    /// 本函数**只组文本**（`FilterShowName(ChrName) + ':' + msg`）+ 带出色词；投递由引擎压进
    /// 本例玩家的帧表、由宿主在排水点扇出给 ±`SendRefMsgRange` 内的其余 `Race == Play` 玩家
    /// （`SendRefMsg` 的格子扫描，含视距内的本例玩家）。
    fn send_say_msg(&mut self, msg: &str) -> Option<mir2_script::engine::HearSay> {
        // 隐藏 NPC：`Envir == null` ⇒ oracle 记 Error 后 return（`BaseObject.Message.cs:385-389`）。
        // 判别口径 = `has_envir`（由 [`run_goto_label`] 的调用方给出：`MerchantScriptBook`
        // 的商人在 `world.entities` 上 ⇒ true；`NpcHost` 的 `QManage`/`QFunction` 不经地图 ⇒ false）。
        // **不能用 `map_name == "0"` 判**：`"0"` 是合法地图名（地图 id 0），部署 `0.map` 就存在。
        if !self.has_envir {
            return None;
        }
        let chr_name = crate::downlink::filter_show_name(&self.def.chr_name);
        Some(mir2_script::engine::HearSay {
            text: format!("{chr_name}:{msg}"),
            f_color: i32::from(self.hear.0),
            b_color: i32::from(self.hear.1),
        })
    }
}

/// `PlayObject.Permission` / `PlayObject.ProcessUserLineMsg(line)` 的**宿主跳线**
/// （卡 `openmir2-gm-script-host-seam`，whitelist T-210）。
///
/// oracle 里这两步都是**同一个 `PlayObject`** 的成员（`PlayObject.cs:58` 的 `Permission`；
/// `PlayObject.Chat.cs:229-406` 的 `ProcessUserLineMsg`）——脚本动作
/// `ActionOfGmExecute`（`ExecutionProcessingSys.cs:4925-4947`）只是调用方：
/// `Permission = 10` ⇒ `ProcessUserLineMsg("@<cmd> …")` ⇒ `finally` 还原。
///
/// 本仓的 [`NpcPlayer`] 是每次脚本调用重建的**快照**，`Permission` 的权威在宿主
/// `SessionGround.gm`（[`gmcmd::GmSession::permission`]）⇒ 有桥时 `permission()`/`set_permission()`
/// 直接读写那份；无桥（其它构造点/用例）退回快照自带字段，且 `process_user_line_msg` 保持
/// `ScriptPlayer` 缺省 no-op 语义。
///
/// **抬权只有一处**：脚本动作 `crates/script/src/engine/actions.rs` 的 `PermissionGuard`
/// （oracle 同址）。本桥**不再抬权**——旧门面 `gmcmd::execute_script_line` 自己再抬一次的那份
/// 已随本卡删除，避免同一次执行抬/还两次。
pub struct NpcGm<'r> {
    /// `PlayObject` 的命令会话态（`Permission` 等）。
    pub sess: &'r mut gmcmd::GmSession,
    /// `SystemShare.Config` 的 GM 半边（`GmConfig`；与 `ChatHost.gm_cfg` 同源）。
    pub cfg: &'r gmcmd::GmConfig,
    /// 命令体要读的世界视图（行会/地图/实体表/时钟）。`Copy`，按值持有。
    pub world: gmcmd::GmWorld<'r>,
    /// 该会话此刻是否在**仓库/登录密码状态机**里（`PlayObject.Chat.cs:241-362` 的四支）。
    ///
    /// 宿主从会话层 `inbound::PwdSession`（`CM_PASSWORD` 驱动）算出来注入。oracle 在 `@` 分支
    /// **之前**判密码态：命中时整条线被密码支吃掉 ⇒ 命令体不执行。跳线据此拒绝执行，
    /// 不把 oracle 的拦截绕过去（reviewer-3 在 review `841be8bf` 点名的 M-1）。
    pub pwd_busy: bool,
}

/// 脚本 `MAPMOVE`/`MAP` 产生的**待落地传送**（会话级 pending，卡
/// `openmir2-npc-script-teleport-wiring`）。
///
/// oracle 的 `ActionOfMapMove`/`ActionOfMap`（`ExecutionProcessingSys.cs:2169-2180`）在动作里
/// **当场**调 `playerActor.SpaceMove`/`MapRandomMove`；本宿主的脚本快照（[`NpcPlayer`]）拿不到
/// `&mut World` ⇒ 先记录，脚本跑完由宿主按**动作序**应用（同 `SETMPAMODE` 的
/// `MapModeWrite` 先例，但传送是**会话级**状态迁移，故队列挂在 `ShopSession`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingSpaceMove {
    /// `MAPMOVE <map> <x> <y>` ⇒ `SpaceMove(map, x, y, 0)`（`BaseObject.cs:1103-1168` 同服支）。
    /// 落点以 `(x, y)` 为起点跑 `SpaceMoveGetRandXY`（落点可走 ⇒ 0 抽）。
    Fixed { map: String, x: i16, y: i16 },
    /// `MAP <map>` ⇒ `MapRandomMove(map, 0)`（`BaseObject.cs:1214-1237`）：两次随机起点 + 移位环。
    Random { map: String },
}

/// `GetPoseCreate()` 的生产快照里**对方会话侧**的字段（oracle 两者是同一个对象引用，
/// 本仓脚本快照拿不到别的会话 ⇒ 宿主在命令入口把对方的关键字段拷进来，脚本后按
/// [`MarryEffect`] 队列按序写回）。
#[derive(Clone, Debug, Default)]
pub struct PoseHostPlayer {
    /// `poseHuman.ActorId`
    pub actor_id: i32,
    /// `GetPoseCreate()` 的其余读面（`race/gender/level/is_mutual/chr_name/dear_name/master_name/is_master`）。
    ///
    /// `info.chr_name` 是 **`ChrName`**（会话名，会话查找键），不是 `GetShowName()` 的展示名。
    pub info: PoseInfo,
    /// `poseHuman.IsStartMarry`（跨脚本调用保持于对方 `ShopSession`）。
    pub is_start_marry: bool,
    /// `poseHuman.IsStartUnMarry`。
    pub is_start_un_marry: bool,
    /// `poseHuman.IsStartMaster`（`PlayObject.cs:710`；B3b 师徒 4 动作）。
    pub is_start_master: bool,
    /// `poseHuman.IsStartUnMaster`（`PlayObject.cs:712`）。
    pub is_start_un_master: bool,
    /// `poseHuman.PoseBaseObject`（`PlayObject.cs:666`）。
    pub pose_base_object: i32,
}

/// 一次对**别的会话/世界**的写请求（oracle 在动作里当场写同一个对象；本仓 `NpcPlayer` 是
/// 快照 ⇒ 按动作序入队 [`NpcPlayer::marry_effects`]，宿主在同一条命令处理完后按序应用）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarryEffect {
    /// 目标会话 `ChrName`（空 ⇒ 应用时丢弃并记 WRN）。
    pub target_chr: String,
    /// 目标 `ActorId`（`0` = 应用时按 `target_chr` 在在线表解析）。
    pub target_id: i32,
    pub op: MarryOp,
}

/// [`MarryEffect`] 的操作面（逐条对应 oracle `ExecutionProcessingSys.cs:3214-3693` 的写点）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarryOp {
    /// `normNpc.GotoLable(target, label, false)`：用**同一**商人脚本跑该标签（对方会话）。
    GotoLabel(String),
    /// `target.IsStartMarry = v`
    SetIsStartMarry(bool),
    /// `target.IsStartUnMarry = v`
    SetIsStartUnMarry(bool),
    /// `target.DearName = v`
    SetDearName(String),
    /// `target.MarryCount++`
    IncMarryCount,
    /// `target.DearHuman = counterpart`（oracle 的对象引用；本仓落到 `Entity.pvp.dear_human`）。
    /// `counterpart_id == 0` ⇒ 应用时按 `counterpart_chr` 解析。
    BindDearHuman {
        counterpart_chr: String,
        counterpart_id: i32,
    },
    /// `target.RefShowName()`：重算 `GetShowName()` 并给同屏玩家刷 `SM_USERNAME(42)`。
    RefShowName,
    // ---- B3b 师徒脚本 4 动作的效应（沿用 MarryEffect/pending_marry 管道）----
    /// `target.MasterName = v`：写 `GmSession.master_name`（目标在线才写）+ 同步世界表
    /// `ActorMasterState.master_name`（保留 `is_master`）。
    SetMasterName(String),
    /// `target.IsMaster = v`：写 `GmSession.is_master`（目标在线才写）+ 同步世界表
    /// `ActorMasterState.is_master`（保留 `master_name`）。
    SetIsMaster(bool),
    /// `target.IsStartMaster = v`（只写在线目标的 `ShopSession`）。
    SetIsStartMaster(bool),
    /// `target.IsStartUnMaster = v`（只写在线目标的 `ShopSession`）。
    SetIsStartUnMaster(bool),
    /// `target.PoseBaseObject = v`（只写在线目标的 `ShopSession`）。
    SetPoseBaseObject(i32),
    /// `playerActor.MasterList.Add(poseHuman)`：对目标（= self/师父）`World::master_add_student`。
    AddMasterListStudent { student_id: i32 },
    /// `ActionOfUnMaster` FORCE：按名 `GetPlayObject(master)` 在线清其 `MasterName` +
    /// 世界表清名 + `RefShowName`；离线无动作（oracle `UnForceMasterList` 两行被注释）。
    ForceClearMasterName(String),
}

/// `IPlayerActor` 的宿主适配（第①片：字段由调用方填充；默认值与 C# flow 夹具一致）。
///
/// 生产路径（第②片）在进世界时用 `SessionGround`/`World` 的快照填这些字段，运行后把
/// 变更（金币/物品/任务位/`LastNpc`/`Script`/`ScriptGotoCount`）写回；红检/用例直接用字段。
pub struct NpcPlayer<'r, 'g> {
    pub actor_id: i32,
    pub chr_name: String,
    /// `playerActor.UserAccount`（`PlayObject` 字段；`CHECKACCOUNTLIST`/`DELACCOUNTLIST` 的读源）。
    pub user_account: String,
    pub map_name: String,
    pub level: i32,
    /// `playerActor.Gold`
    pub gold: i32,
    /// `playerActor.GameGold`（`$GAMEGOLD`；`OPENYBDEAL` 等动作的读源）。
    pub game_gold: i32,
    /// `playerActor.GamePoint`（`$GAMEPOINT`）。
    pub game_point: i32,
    /// `playerActor.CreditPoint`（`$CREDITPOINT`）。
    pub credit_point: i32,
    /// `playerActor.PkPoint`（`PlayObject.cs:239`，`int`）。
    ///
    /// **生活态权威 = 实体 `pvp_state.pk_point`**（战斗结算 / GM / 脚本写穿同源，与 1d 的
    /// PK 结算卡对齐）；本字段是脚本执行期的快照：宿主脚本前从实体 seed、脚本后写回
    /// （`ShopSession::pending_pk_point` → 实体）。登录/存档两端见 `lib.rs` 的
    /// 登录/存档两端见 `lib.rs` 的 apply_login_record_scalars（装载 `CreditPoint`：`WorldServer.cs:1261`）与 build_save_record（保存 `:1416`）。
    pub pk_point: i32,
    /// `RefNameColor`（`BaseObject.cs:730`）的请求位：引擎在 `CHANGEPKPOINT`
    /// 跨 `PvpLevel` 档时调用；宿主写回后据此发 `SM_CHANGENAMECOLOR(656)`（含发送者自己）。
    pub ref_name_color_requested: bool,
    /// `PlayObject.BoKickFlag`（`ActionOfKick` 三标志位之一，`ExecutionProcessingSys.cs:5265-5269`）。
    /// 只记「脚本要求踢」；宿主在脚本尾把会话三标志置真并由 `collect_script_kick_pending`
    /// 收口到 `kick_pending`（走既有 `drain_kicks`：528 → KickUser → MakeGhost → 存档）。
    pub kick_requested: bool,
    /// `playerActor.HasLevelUp(oldLevel)`（`PlayObject.cs:5242-5252`）的请求位
    /// （`ActionOfChangeLevel`，`ExecutionProcessingSys.cs:2907-2952` 在 `boChgOk` 时调用）。
    /// 脚本侧只写 `Abil.Level` + 置本位；`MaxExp`/`RecalcLevelAbilitys`/`RecalcAbilitys`/
    /// `RM_LEVELUP` 由宿主事件末 `apply_pending_level_up` 落地（与 `@Level0` 同源）。
    pub level_up_requested: bool,
    /// `PlayObject.BoSendMsgFlag`（`PlayObject.cs:758`；ctor false `:980`）。
    /// 脚本 `SETSENDMSGFLAG`（`ActionOfSetSendMsgFlag`，`ExecutionProcessingSys.cs:2320`）置真、
    /// `SETSCRIPTFLAG 0 n`（`:3508-3512`）按 `n==1` 置/清；宿主 `@@sendmsg` 广播后清位
    /// （`NormNpc.SendCustemMsg`，`NormNpc.cs:1662`）。**跨脚本存活** ⇒ 由宿主
    /// `ShopSession` 承载（脚本前 seed、脚本后写回）。
    pub bo_send_msg_flag: bool,
    /// `playerActor.ReLevel`（`$RELEVEL`）。
    pub re_level: i32,
    /// `playerActor.Abil.Exp`（`$EXP` 与 `SM_WINEXP.Recog` 的读源，T-207）。
    ///
    /// `NpcPlayer` 是每次调用重建的快照 ⇒ 宿主在脚本前 seed（`sg.equip.abil.exp`）、
    /// 脚本后写回 `sg.state.wabil.exp` 与 `sg.equip.abil.exp`（oracle `playerActor.Abil = abil`）。
    pub abil_exp: i32,
    /// 说词变量展开的非玩家取值（`NormNpc.GetVariableText` 的 `SystemShare.Config`/NPC 侧）。
    pub vars: NpcVars,
    /// `PlayObject.LastNpc`
    pub last_npc: i32,
    /// `playerActor.Script`（脚本下标）
    pub script_index: Option<usize>,
    /// `playerActor.ScriptGotoCount`
    pub script_goto_count: i32,
    /// `PlayObject.QuestFlag`（`PlayObject.cs:1040` 的 `QuestFlag = new byte[128]`）。
    ///
    /// **F-1 订正**：oracle 三组任务态是 `byte[128]` + **位运算**（`128 >> n`，MSB-first；`nFlag -= 1`），
    /// 不是按字节下标直存。本仓库的权威移植 = `crates/script::engine::quest_state::QuestBitmap`
    /// （`quest_state.rs`，含 `tests/parity/m3/quest-state-probe` 真身向量）——三类数组**直接复用它**。
    pub quest_flag: QuestBitmap,
    /// `playerActor.QuestUnit`（同 `QuestFlag` 位语义）。
    pub quest_unit: QuestBitmap,
    /// `playerActor.QuestUnitOpen`（同 `QuestFlag` 位语义）。
    pub quest_unit_open: QuestBitmap,
    /// `playerActor.ItemList`（名 → 件数）
    pub items: Vec<(String, i32)>,
    /// `playerActor.UseItems`（位置名 → 是否佩戴）
    pub worn: HashMap<String, bool>,
    /// `playerActor.SlaveList.Count`
    pub slaves: i32,
    /// `playerActor.GroupOwner`（0 = 无组）。§1.O `recall-ext` 读侧，由宿主快照填入。
    pub group_owner: i32,
    /// `playerActor.GroupMembers[i].Job`（`PlayerJob` 值：0/1/2）。
    pub group_member_jobs: Vec<i32>,
    pub mn_val: [i32; 100],
    pub mn_integer: [i32; 100],
    pub mdy_val: HashMap<usize, i32>,
    pub mnmval: HashMap<usize, i32>,
    pub ms_string: HashMap<usize, String>,
    /// `PlayObject.ServerStrVal[string[100]]`（`$STR` 1600..1699）。
    pub server_str_val: Vec<String>,
    /// `PlayObject.ServerIntVal[int[100]]`（`$STR` 1700..1799）。
    pub server_int_val: Vec<i32>,
    /// 引擎调用 `SendMsg` 的实参序列（保序）。
    pub frames: Vec<SendMsg>,
    /// `RandomNumber.Random` —— 必须**世界同一条流**（R-4/Claim B 的输入）。
    pub rng: &'r mut dyn FnMut(i32) -> i32,
    /// `PlayObject.KillMonExpRate`（`PlayObject.cs:720`；ctor 100）——P27 / 脚本 197 的写回源。
    pub kill_mon_exp_rate: i32,
    /// `PlayObject.KillMonExpRateTime`（`PlayObject.cs:725`；ctor 0）。
    pub kill_mon_exp_rate_time: i32,
    /// `PlayObject.PowerRate`（`PlayObject.cs:724`；ctor 100）——P27 / 脚本 198。
    pub power_rate: i32,
    /// `PlayObject.PowerRateTime`（`PlayObject.cs:726`；ctor 0）。
    pub power_rate_time: i32,
    /// `PlayObject.AutoGetExpTime`（`PlayObject.cs:805`；ctor 0；脚本 `SETAUTOGETEXP`
    /// 写 `nTime * 1000`）。**P31**：宿主 `SessionGround` 是唯一真源，脚本跑前 seed、跑后写回。
    pub auto_get_exp_time: i32,
    /// `PlayObject.AutoGetExpPoint`（`PlayObject.cs:806`；ctor 0）。
    pub auto_get_exp_point: i32,
    /// `PlayObject.AutoGetExpEnvir`（`PlayObject.cs:807`；ctor `null`）。C# 存的是
    /// `IEnvirnoment` 引用，Rust 这里存地图名（宿主再解析成 `map_id` 做同一性比较）。
    pub auto_get_exp_envir: Option<String>,
    /// `PlayObject.AutoGetExpInSafeZone`（`PlayObject.cs:808`；ctor false）。
    pub auto_get_exp_in_safe_zone: bool,
    /// `PlayObject.OffLineFlag`（`PlayObject.cs:306`；**未初始化自动属性 ⇒ ctor 默认 false**）。
    /// 脚本动作 SETOFFLINE 置 `OffLineFlag`（`ExecutionProcessingSys.cs:2727`）为 `true`。
    pub off_line_flag: bool,
    /// `PlayObject.KickOffLineTick`（`PlayObject.cs:302`；ctor 默认 0）。
    /// `SETOFFLINE` 写 `GetTickCount() + nKickOffLine * 60 * 1000`（`ExecutionProcessingSys.cs:2728`）。
    pub kick_off_line_tick: i32,
    /// `HUtil32.GetTickCount()`（oracle `Environment.TickCount`，`int` 毫秒）的宿主注入值：
    /// 脚本动作 SETOFFLINE 写 `KickOffLineTick`（`ExecutionProcessingSys.cs:2728`）；TIMERECALL（`:2138`）/
    /// `DELAYCALL`（`:3754`）的时间基准，经 `ScriptPlayer::tick_count()` 读取。
    /// 宿主构造快照时注入 `now_ms() as i32`（**与 P31 的 `host_now = now_ms()` 同域**；
    /// 不是 `world.clock_ms`——后者未注入时钟时从 0 起）。缺省 0 = 未注入（用例可直接赋值）。
    pub tick: i32,
    /// `PlayObject` 的脚本延时跳转两半（`IsTimeGoto/TimeGotoTick/TimeGotoLable/TimeGotoNpc` +
    /// `DelayCall/DelayCallTick/IsDelayCall/DelayCallLabel/DelayCallNpc`，`PlayObject.cs:526-530/820-824`）。
    ///
    /// oracle 里这些是 `PlayObject` **自身**的字段：`ActionOfDelayCall`
    /// （`ExecutionProcessingSys.cs:3754-3780`）写、`PlayObject.Run` 的到点检查
    /// （`PlayObject.Message.cs:229-248`）读同一个对象。本仓 `NpcPlayer` 是每次脚本调用重建的
    /// 快照 ⇒ 宿主 `SessionGround.delay` 是唯一真源：脚本跑前 seed、跑后写回
    /// （与 `SETOFFLINE`/`SaleDeal` 同法）。轮询/清除的按臂语义见 `crate::delaycall`。
    pub delay: crate::delaycall::DelayState,
    /// `PlayObject.BoIncGameGold`（`PlayObject.cs:772`；ctor false）：脚本 192
    /// `AUTOADDGAMEGOLD` 的 STOP 写点（START 在当前 oracle 源码下不可达，见 `actions.rs`）。
    /// 宿主 `SessionGround.p22` 是唯一真源：脚本跑前 seed、跑后写回。
    pub bo_inc_game_gold: bool,
    /// `PlayObject.BoDecGameGold`（`PlayObject.cs:767`；ctor false）：脚本 193 的 STOP 写点。
    pub bo_dec_game_gold: bool,
    /// `PlayObject.SaleDeal`（`PlayObject.cs:856`，**未初始化自动属性 ⇒ 默认 false**；
    /// 全仓唯一赋值是 `ExecutionProcessingSys.cs:2346` 的 `= true`）——是否已开通元宝寄售。
    ///
    /// 读点：`ActionOfOpenSaleDeal` 前置（`ExecutionProcessingSys.cs:2334`）、
    /// `UserSelectOpenDealOffForm`（`Merchant.cs:1040`）、`GoldDealService.cs:18`。
    /// 唯一写点：`ActionOfOpenSaleDeal` 成功路径 `:2346`（**失败/已开通路径不写**）。
    /// 生产侧唯一真源 = 宿主 [`game_svr::selloff::SellOffState::sale_deal`]：脚本跑前 seed、
    /// 跑后写回（与 oracle 的同一个 `PlayObject` 字段同义）。
    pub sale_deal: bool,
    /// `PlayObject.PlayDiceLabel`（`PlayObject.cs:588`，**未初始化自动属性 ⇒ null**）。
    ///
    /// 写点：`ActionOfPlayDice`（`ExecutionProcessingSys.cs:2030`）写 `sParam2`；
    /// 读点/清点：`LableIsCanJmp` 第三支（`PlayObject.Base.cs:2824-2828`，命中即
    /// `PlayDiceLabel = string.Empty`，一次性）。`None` = C# `null`（永不匹配任何非 null 标签）。
    /// 生产侧跨调用保持于宿主 `ShopSession::play_dice_label`。
    pub play_dice_label: Option<String>,
    /// `SystemShare.Config.HumanMaxGold`（`IncGold` 上限，`PlayObject.Base.cs:168-175`）。
    /// 由 [`NpcVars::human_max_gold`] 注入（`SystemShare.Config` 的同源值）。
    pub human_max_gold: i32,
    /// `playerActor.UseItems`（13 槽；`None` = oracle 的 `null` 槽）——`TAKEW` 的读/写面。
    ///
    /// oracle 里 `GotoLableTakeWItem`（`ScriptEngine.cs:748-790`）直接改**同一个**
    /// `PlayObject.UseItems`，`MakeSaveRcd` 落 `hum_items`；本仓 `NpcPlayer` 是每次调用重建的
    /// 快照 ⇒ 由宿主在脚本前 seed、脚本后按槽位对账写回 `SessionGround.use_items`。
    pub use_items: Vec<Option<crate::bag::BagItem>>,
    /// 模板目录（`SystemShare.ItemSystem`）：`GetStdItemName(UseItems[i].Index)` 与
    /// `GIVE` 满包支的 `CopyToUserItemFromName` 都要按 Index 查名/查模板。
    /// `None` = 用例/无目录（对应 oracle 空 `StdItemList`）。
    pub catalog: Option<&'r dyn crate::ability::ItemCatalog>,
    /// `GotoLableGiveItem` 满包支被路由到 `DropItemDown` 的件名（按脚本执行序）。
    /// 宿主在写回阶段逐件 `CopyToUserItemFromName`（消费 `MakeIndex`）并走
    /// [`crate::ground::drop_item_down_give`]——oracle 的掉落路径在本 oracle 树上恒失败
    /// （`T-19`），但计数与 RNG 抽数必须补齐。
    pub full_bag_drops: Vec<String>,
    /// **A27-2**：脚本动作里 `SendDelItems(UseItems[i])` 的**摘下前快照**（`TAKEW` /
    /// `UPGRADEITEMSEX` 破碎支）。引擎在 `set_use_item_index(i, 0)` **之前**调用
    /// `send_del_use_item` ⇒ 此处拷下原件，由宿主写回后直发 `SM_DELITEM(202)`（T-157/A27-2）。
    pub del_use_items: Vec<crate::bag::BagItem>,
    /// **A27-3**：`SendUpdateItem(UseItems[i])` 的**更新后快照**（`UPGRADEITEMSEX` 成功支）。
    /// 引擎在改完 `Desc`/`DuraMax` 之后调用 `send_update_item` ⇒ 此处拷下成品，宿主写回后直发
    /// `SM_UPDATEITEM(203)`（T-157/A27-3）。
    pub update_use_items: Vec<crate::bag::BagItem>,
    /// `SystemShare.MapMgr` 已装载地图的逻辑名表（`map_exists` = `FindMap(name) != null`）。
    /// 宿主经 [`NpcVars::map_names`] 灌入；缺省空 ⇒ 恒 `false`（`SETMPAMODE` 因此走
    /// `ScriptActionError` 支，与「注册表未装载」同口径）。
    pub map_names: Vec<String>,
    /// `SystemShare.Config.*MsgFColor/BColor`（`sys_msg` 的 `SM_SYSMESSAGE` 色词）。
    pub sys_msg_cfg: SysMsgCfg,
    /// `SendBroadCastMsg` 的 `ShowPreFixMsg`/`SysMsgPreFix`（前缀在**全部收件人**的正文前拼）。
    pub broadcast_cfg: BroadcastCfg,
    /// `SystemShare.WorldEngine.SendBroadCastMsg` 的**扇出清单**（`SENDMSG 0-3` 的正文，已拼前缀）。
    ///
    /// 本例玩家自己的那一份**不在这里**——它已作为 `RM_SYSMESSAGE` 帧压进 [`Self::frames`]
    /// （入队序 = 动作序，与其它脚本帧共用同一次 `NetPriorityQueue` 排水）。本表只给宿主在排水点
    /// 扇出给**其余** `!Ghost` 在线玩家（每个收件人各建一个 `NetPriorityQueue` 出队，
    /// 同 ident 多帧的四叉堆序与 oracle 的 `MsgQueue` 一致）。
    pub world_broadcasts: Vec<String>,
    /// **卡 `openmir2-clearmapmon-impl`**：脚本里 `CLEARMAPMON`/`MONGENEX` 产生的世界副作用请求
    /// （[`mir2_script::engine::WorldAction`]，**按脚本动作序**排队）。宿主在脚本跑完后
    /// [`ScriptPlayer::take_world_actions`] 取走，并在**同一条队列**上按序应用（清场 → 刷怪），
    /// 避免「先刷后清」把新刷的怪一起清掉（oracle 是动作内同步执行，见卡面 amendment）。
    pub world_actions: Vec<mir2_script::engine::WorldAction>,
    /// 是否把 `CLEARMAPMON`/`MONGENEX` 排进 [`Self::world_actions`]（生产接线 = `true`）。
    ///
    /// `false` ⇒ 与接线前**逐字节相同**：`regen_monster` 返回 `false`（`ActionOfMonGenEx` 循环
    /// 首轮即 break）、`clear_map_monsters` 不产生请求。用例/未接线路径保持旧语料。
    ///
    /// **登记偏差（R 窗口项）**：接线后 `regen_monster` 在排队时恒返回 `true`——oracle 的
    /// `RegenMonsterByName == null`（未知地图/模板/31 次移位失败）会让循环 break，本实现在
    /// 应用阶段才知道成败 ⇒ 失败输入下**多抽**后续迭代的 x/y 随机数。部署两处（T118/Q001）
    /// 模板与地图都存在，窗口对拍应含一条无效 MONGENEX 场景。
    pub mon_gen_enabled: bool,
    /// `SETMPAMODE` 的待落写队列（[`crate::map_mode::MapModeWrite`]）。
    ///
    /// oracle 在 `ActionOfSetMapMode`（`ExecutionProcessingSys.cs:4423-4881`）里**当场**写
    /// `envir.Flag`；脚本执行期 `NpcPlayer` 拿不到 `&mut MapRegistry` ⇒ 先记录，宿主在命令
    /// 处理完之后、P25 消费点之前落库（等价性论证见 `map_mode` 模块头）。
    pub map_mode_writes: Vec<crate::map_mode::MapModeWrite>,
    /// `MAPMOVE`/`MAP` 的待落地传送（[`PendingSpaceMove`]；卡
    /// `openmir2-npc-script-teleport-wiring`）。
    ///
    /// 与 `map_mode_writes` 同一模式：脚本执行期只记录、宿主在脚本跑完后按**动作序**应用
    /// （`ShopSession::pending_space_moves`）。未接线的漏斗（QFunction 等）保持宿主丢弃
    ///（与 `SETMPAMODE` 的登记同口径，见 `run_std_mode_func_script` 文档）。
    pub space_moves: Vec<PendingSpaceMove>,
    /// `PlayObject.Permission`（`PlayObject.cs:58`，`byte`；宿主缺省 0）。
    ///
    /// **只在无 [`Self::gm`] 桥时**是本快照的存储；有桥时读写都落到 `GmSession.permission`
    /// （同一次脚本执行里的唯一真源，见 [`NpcGm`]）。
    pub permission: i32,
    /// `GotoLableSendMerChantSayMsg` 的变量展开抛过异常（`CastleOfficial.$CASTLEDOORSTATE`
    /// 的 NRE）⇒ 引擎取走后中止整个 `GotoLable`（见 `ScriptPlayer::take_say_abort`）。
    pub say_abort: bool,
    /// `ProcessUserLineMsg`/`Permission` 的宿主跳线；`None` ⇒ 与 `ScriptPlayer` 缺省 no-op 同口径。
    pub gm: Option<NpcGm<'g>>,
    /// `SendDefMessage`（**不**经 `MsgQueue` 的直发帧，oracle 语义：命令体执行时立即下发）。
    ///
    /// 目前唯一来源是 `gmcmd::GmFrame::AttackMode`（`ChangeAttackModeCommand.cs:65`）；宿主在
    /// 脚本返回后、排 `MsgQueue` 投影（[`Self::frames`]）**之前**下发，保持 oracle 的先后。
    pub gm_direct_frames: Vec<gmcmd::GmFrame>,
    /// 跳线里被 oracle `try/catch` 吞掉/本仓未接的路径登记（宿主记 DBG，不静默丢弃）。
    pub gm_notes: Vec<&'static str>,
    // ---- 婚姻/师徒的 `PlayObject` 字段与对象引用（卡 `openmir2-marry-pose`）----
    /// `PlayObject.Gender`（`PlayerGender`：0 男 / 1 女；宿主从 `GmSession.gender` 灌入）。
    pub gender: i32,
    /// `PlayObject.DearName`（`PlayObject.cs:644` 同族；ctor ""）。
    pub dear_name: String,
    /// `PlayObject.MasterName`（`WorldServer.cs:1263` 由记录装入）。
    pub master_name: String,
    /// `PlayObject.IsMaster`（`WorldServer.cs:1264`）。
    pub is_master: bool,
    /// `PlayObject.IsStartMarry`（`PlayObject.cs:709`；宿主 `ShopSession` 是唯一跨调用真源）。
    pub is_start_marry: bool,
    /// `PlayObject.IsStartUnMarry`（`PlayObject.cs:711`）。
    pub is_start_un_marry: bool,
    /// `PlayObject.IsStartMaster`（`PlayObject.cs:710`；跨 `ShopSession` 保持）。
    pub is_start_master: bool,
    /// `PlayObject.IsStartUnMaster`（`PlayObject.cs:712`）。
    pub is_start_un_master: bool,
    /// `PlayObject.PoseBaseObject`（`PlayObject.cs:666`，`int`）。
    pub pose_base_object: i32,
    /// `PlayObject.MarryCount`（`PlayObject.cs:674`，`byte`）。
    pub marry_count: u8,
    /// `GetPoseCreate()` 的对方快照（`None` = 无面向对象，同 oracle `null`）。
    pub pose_host: Option<PoseHostPlayer>,
    /// 本次脚本对其它会话/世界的**有序**写请求（`Vec::take` 后由宿主按序应用）。
    pub marry_effects: Vec<MarryEffect>,
}

impl NpcPlayer<'_, '_> {
    /// 空会话（用例/第②片快照的起点）。
    pub fn empty<'r, 'g>(rng: &'r mut dyn FnMut(i32) -> i32) -> NpcPlayer<'r, 'g> {
        NpcPlayer {
            actor_id: 0,
            chr_name: String::new(),
            user_account: String::new(),
            map_name: String::new(),
            level: 1,
            gold: 0,
            game_gold: 0,
            game_point: 0,
            credit_point: 0,
            // `PlayObject.PkPoint`（`PlayObject.cs:239`，未初始化自动属性 ⇒ ctor 0）。
            pk_point: 0,
            ref_name_color_requested: false,
            kick_requested: false,
            level_up_requested: false,
            bo_send_msg_flag: false,
            re_level: 0,
            abil_exp: 0,
            vars: NpcVars::default(),
            last_npc: 0,
            script_index: None,
            script_goto_count: 0,
            quest_flag: QuestBitmap::new(),
            quest_unit: QuestBitmap::new(),
            quest_unit_open: QuestBitmap::new(),
            items: Vec::new(),
            worn: HashMap::new(),
            slaves: 0,
            group_owner: 0,
            group_member_jobs: Vec::new(),
            mn_val: [0; 100],
            mn_integer: [0; 100],
            mdy_val: HashMap::new(),
            mnmval: HashMap::new(),
            ms_string: HashMap::new(),
            server_str_val: vec![String::new(); 100],
            server_int_val: vec![0; 100],
            frames: Vec::new(),
            rng,
            // `PlayObject.cs:941/943` 的 ctor 初值 + 两个 `Time` 的零初值。
            kill_mon_exp_rate: 100,
            kill_mon_exp_rate_time: 0,
            power_rate: 100,
            power_rate_time: 0,
            // P31：`PlayObject.cs:1009-1012` 的 ctor 初值（`AutoGetExpTick` 由宿主
            // `SessionGround` 持有；这里只有脚本可写的四个字段）。
            auto_get_exp_time: 0,
            auto_get_exp_point: 0,
            auto_get_exp_envir: None,
            auto_get_exp_in_safe_zone: false,
            // `PlayObject.cs:302/306`：`KickOffLineTick` ctor 默认 0、`OffLineFlag` 是未初始化
            // 自动属性（默认 false）——`SETOFFLINE` 之前两者都不该被写成别的值。
            off_line_flag: false,
            kick_off_line_tick: 0,
            // `HUtil32.GetTickCount()` 由宿主注入（`ScriptPlayer::tick_count()`）；用例缺省 0。
            tick: 0,
            // `PlayObject` 的延时跳转两半：ctor 全零（与 oracle 未初始化/`ClearDelayGoto` 后同形）。
            delay: crate::delaycall::DelayState::default(),
            // `PlayObject.cs:965/970` 的 ctor 初值。
            bo_inc_game_gold: false,
            bo_dec_game_gold: false,
            // C# 未初始化自动属性的默认值：SaleDeal=false（`PlayObject.cs:856`）、
            // PlayDiceLabel=null（`:588`）——ctor 里没有对两者赋值。
            sale_deal: false,
            play_dice_label: None,
            human_max_gold: 10_000_000,
            use_items: vec![None; crate::ability::USE_ITEMS_LEN],
            catalog: None,
            full_bag_drops: Vec::new(),
            del_use_items: Vec::new(),
            update_use_items: Vec::new(),
            map_names: Vec::new(),
            sys_msg_cfg: SysMsgCfg::default(),
            broadcast_cfg: BroadcastCfg::default(),
            world_broadcasts: Vec::new(),
            world_actions: Vec::new(),
            mon_gen_enabled: false,
            map_mode_writes: Vec::new(),
            space_moves: Vec::new(),
            // `PlayObject.Permission` 的 ctor 缺省（`PlayObject.cs:58` 未初始化 ⇒ 0）；
            // 跳线未接 = 缺省 no-op（与 `ScriptPlayer` 缺省一致）。
            permission: 0,
            say_abort: false,
            gm: None,
            gm_direct_frames: Vec::new(),
            gm_notes: Vec::new(),
            // `PlayObject` ctor 缺省：Gender=Man(0)、DearName/MasterName=""、IsMaster/IsStartMarry/
            // IsStartUnMarry=false、MarryCount=0（`PlayObject.cs:26/645/674/709/711`）。
            gender: mir2_script::engine::GENDER_MAN,
            dear_name: String::new(),
            master_name: String::new(),
            is_master: false,
            is_start_marry: false,
            is_start_un_marry: false,
            is_start_master: false,
            is_start_un_master: false,
            pose_base_object: 0,
            marry_count: 0,
            pose_host: None,
            marry_effects: Vec::new(),
        }
    }
}

/// `NormNpc.ReplaceVariableText`（`NormNpc.cs:1618-1633`）：`IndexOf(sStr, OrdinalIgnoreCase)`
/// 命中**第一处**后用 `sText` 替换（只替换一次）。
fn replace_variable_text(msg: &str, token: &str, text: &str) -> String {
    if token.is_empty() || token.len() > msg.len() {
        return msg.to_string();
    }
    let Some(pos) = msg
        .as_bytes()
        .windows(token.len())
        .position(|w| w.eq_ignore_ascii_case(token.as_bytes()))
    else {
        return msg.to_string();
    };
    let mut out = String::with_capacity(msg.len() + text.len());
    out.push_str(&msg[..pos]);
    out.push_str(text);
    out.push_str(&msg[pos + token.len()..]);
    out
}

/// `GrobalVarProcessingSys.CombineStr`（`GrobalVarProcessingSys.cs:1811-1827`）：
/// `sMsg.IndexOf(sStr)` 命中**第一处**后把该处换成 `sText`，未命中返回原串。
///
/// oracle 的 `IndexOf(string)` 是 **culture-sensitive**；本函数的 token 只由
/// `<` / `$` / ASCII 数字 / `+` / `-` / 空白组成，文化规则不改变命中位置
/// ⇒ 用 ordinal 的 [`str::find`]（逐字节等价）。注意 `sStr == ""` 时 C#
/// `IndexOf("")` 返回 0 ⇒ 结果是 `sText + sMsg`；Rust 的 `find("")` 同样返回 `Some(0)`，
/// 两侧同形（本路径的 token 由 `format!("<{variable}>")` 生成，永不空）。
fn combine_str(msg: &str, token: &str, text: &str) -> String {
    let Some(pos) = msg.find(token) else {
        return msg.to_string();
    };
    let mut out = String::with_capacity(msg.len() + text.len());
    out.push_str(&msg[..pos]);
    out.push_str(text);
    out.push_str(&msg[pos + token.len()..]);
    out
}

impl NpcPlayer<'_, '_> {
    /// 取走本次脚本对其它会话/世界的有序写请求（宿主 `run_merchant_goto` 写回会话时调用）。
    #[must_use]
    pub fn take_marry_effects(&mut self) -> Vec<MarryEffect> {
        std::mem::take(&mut self.marry_effects)
    }

    /// `NormNpc.GetVariableText` + `Merchant.GetVariableText` 的 1:1 移植（说词侧）。
    ///
    /// 口径（逐条对应 oracle）：
    /// - `switch (sVariable)` 是 **C# 字符串 switch ⇒ 大小写敏感**（`$username` 不命中）；
    /// - 替换用 `ReplaceVariableText` ⇒ **只替换第一处**、且 token 查找 `OrdinalIgnoreCase`；
    /// - `$GUILDNAME` 无行会时 oracle **把整条说词置为 `"无"`**（不是替换 token）；
    /// - `Castle == null` 时 `$OWNERGUILD/$LORD/$CASTLENAME/...` 展开为 `"????"`
    ///   （`NormNpc.cs:749-894`）；
    /// - `$STR(...)` 按 `GetValNameNo` 的 12 段槽位映射（说词侧：800..1199 偏移 **-700**）；
    /// - oracle 没有 `$GAMEGIRD`/`$GAMEDIAMOND` 分支 ⇒ **原样保留**（部署件 23/20 次，照搬）。
    pub fn get_variable_text(&mut self, s_variable: &str, s_msg: &mut String) {
        // **`CastleOfficial.GetVariableText`（`CastleOfficial.cs:33-91`）**：先 `base`，再
        // `if (Castle == null) { sMsg = "????"; return; }`（**整行覆盖**，不是只换 token），
        // 最后 8 个城堡 token。非 CastleOfficial（`Merchant`/`NormNpc`）没有这层覆写。
        self.base_variable_text(s_variable, s_msg);
        if !self.vars.castle_official {
            return;
        }
        let Some(castle) = self.vars.castle.clone() else {
            *s_msg = "????".to_string();
            return;
        };
        let token = |name: &str| format!("<{name}>");
        match s_variable {
            "$CASTLEGOLD" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$CASTLEGOLD"),
                    &castle.total_gold.to_string(),
                );
            }
            "$TODAYINCOME" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$TODAYINCOME"),
                    &castle.today_income.to_string(),
                );
            }
            "$CASTLEDOORSTATE" => {
                // `CastleDoor castleDoor = (CastleDoor)Castle.MainDoor.BaseObject;` —— **无 null
                // 检查**（`CastleOfficial.cs:54`）⇒ 部署 `MainDoor.BaseObject == null` 时抛 NRE。
                let Some(state) = castle.main_door_state else {
                    self.say_abort = true;
                    return;
                };
                *s_msg = replace_variable_text(s_msg, &token("$CASTLEDOORSTATE"), state);
            }
            "$REPAIRDOORGOLD" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$REPAIRDOORGOLD"),
                    &self.vars.repair_door_price.to_string(),
                );
            }
            "$REPAIRWALLGOLD" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$REPAIRWALLGOLD"),
                    &self.vars.repair_wall_price.to_string(),
                );
            }
            "$GUARDFEE" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$GUARDFEE"),
                    &self.vars.hire_guard_price.to_string(),
                );
            }
            "$ARCHERFEE" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$ARCHERFEE"),
                    &self.vars.hire_archer_price.to_string(),
                );
            }
            "$GUARDRULE" => {
                // `CastleOfficial.cs:86-89`：常量 `"无效"`。
                *s_msg = replace_variable_text(s_msg, &token("$GUARDRULE"), "无效");
            }
            _ => {}
        }
    }

    /// `NormNpc.GetVariableText` + `Merchant.GetVariableText` 的 **base 半**
    /// （即 `CastleOfficial.GetVariableText` 开头那次 `base.GetVariableText`）。
    fn base_variable_text(&mut self, s_variable: &str, s_msg: &mut String) {
        let token = |name: &str| format!("<{name}>");
        match s_variable {
            "$SERVERNAME" => {
                *s_msg =
                    replace_variable_text(s_msg, &token("$SERVERNAME"), &self.vars.server_name);
            }
            "$GAMEGOLDNAME" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$GAMEGOLDNAME"),
                    &self.vars.game_gold_name,
                );
            }
            "$GAMEPOINTNAME" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$GAMEPOINTNAME"),
                    &self.vars.game_point_name,
                );
            }
            "$USERNAME" => {
                *s_msg = replace_variable_text(s_msg, &token("$USERNAME"), &self.chr_name);
            }
            "$GAMEGOLD" => {
                *s_msg =
                    replace_variable_text(s_msg, &token("$GAMEGOLD"), &self.game_gold.to_string());
            }
            "$GAMEPOINT" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$GAMEPOINT"),
                    &self.game_point.to_string(),
                );
            }
            "$CREDITPOINT" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$CREDITPOINT"),
                    &self.credit_point.to_string(),
                );
            }
            "$RELEVEL" => {
                *s_msg =
                    replace_variable_text(s_msg, &token("$RELEVEL"), &self.re_level.to_string());
            }
            "$LEVEL" => {
                *s_msg = replace_variable_text(s_msg, &token("$LEVEL"), &self.level.to_string());
            }
            "$GUILDNAME" => {
                // `NormNpc.cs:486-497`：**无行会时整条说词 = "无"**（怪异点，照搬）。
                if let Some(g) = &self.vars.guild_name {
                    *s_msg = replace_variable_text(s_msg, &token("$GUILDNAME"), g);
                } else {
                    *s_msg = "无".to_string();
                }
            }
            "$OWNERGUILD" => {
                let text = match &self.vars.castle {
                    Some(c) if !c.own_guild.is_empty() => c.own_guild.clone(),
                    Some(_) => "游戏管理".to_string(),
                    None => "????".to_string(),
                };
                *s_msg = replace_variable_text(s_msg, &token("$OWNERGUILD"), &text);
            }
            "$LORD" => {
                let text = match &self.vars.castle {
                    Some(c) => c.lord.clone().unwrap_or_else(|| "管理员".to_string()),
                    None => "????".to_string(),
                };
                *s_msg = replace_variable_text(s_msg, &token("$LORD"), &text);
            }
            "$CASTLENAME" => {
                let text = match &self.vars.castle {
                    Some(c) => c.name.clone(),
                    None => "????".to_string(),
                };
                *s_msg = replace_variable_text(s_msg, &token("$CASTLENAME"), &text);
            }
            "$USERWEAPON" => {
                let text = self
                    .vars
                    .user_weapon
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("无")
                    .to_string();
                *s_msg = replace_variable_text(s_msg, &token("$USERWEAPON"), &text);
            }
            "$PRICERATE" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$PRICERATE"),
                    &self.vars.price_rate.to_string(),
                );
            }
            "$UPGRADEWEAPONFEE" => {
                *s_msg = replace_variable_text(
                    s_msg,
                    &token("$UPGRADEWEAPONFEE"),
                    &self.vars.upgrade_weapon_price.to_string(),
                );
            }
            "$HIGHLEVELINFO" => {
                let t = self
                    .vars
                    .high_level_info
                    .clone()
                    .unwrap_or_else(|| "????".into());
                *s_msg = replace_variable_text(s_msg, &token("$HIGHLEVELINFO"), &t);
            }
            "$HIGHPKINFO" => {
                let t = self
                    .vars
                    .high_pk_info
                    .clone()
                    .unwrap_or_else(|| "????".into());
                *s_msg = replace_variable_text(s_msg, &token("$HIGHPKINFO"), &t);
            }
            "$HIGHDCINFO" => {
                let t = self
                    .vars
                    .high_dc_info
                    .clone()
                    .unwrap_or_else(|| "????".into());
                *s_msg = replace_variable_text(s_msg, &token("$HIGHDCINFO"), &t);
            }
            "$HIGHMCINFO" => {
                let t = self
                    .vars
                    .high_mc_info
                    .clone()
                    .unwrap_or_else(|| "????".into());
                *s_msg = replace_variable_text(s_msg, &token("$HIGHMCINFO"), &t);
            }
            "$HIGHSCINFO" => {
                let t = self
                    .vars
                    .high_sc_info
                    .clone()
                    .unwrap_or_else(|| "????".into());
                *s_msg = replace_variable_text(s_msg, &token("$HIGHSCINFO"), &t);
            }
            "$HIGHONLINEINFO" => {
                let t = self
                    .vars
                    .high_online_info
                    .clone()
                    .unwrap_or_else(|| "????".into());
                *s_msg = replace_variable_text(s_msg, &token("$HIGHONLINEINFO"), &t);
            }
            // `$DATETIME`（`NormNpc.cs:356-359`）：`DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss")`。
            // 墙钟由宿主在每次脚本入口注入（oracle 在展开时刻读 `DateTime.Now`）。
            "$DATETIME" => {
                let t = self.vars.wall_clock.clone();
                *s_msg = replace_variable_text(s_msg, &token("$DATETIME"), &t);
            }
            // `$CASTLEWARDATE`（`NormNpc.cs:805-831`）：**整行替换**语义——
            // `Castle == null ⇒ Castle = CastleMgr.GetCastle(0)`（回落下标 0）；
            // `!UnderWar`：`GetWarDate()` 非空 ⇒ 替换 token，空 ⇒ **整行**换成
            // `"暂时没有行会攻城 .\\ \\<返回/@main>"`；`UnderWar` ⇒ 整行 `"正在攻城当中..."`。
            "$CASTLEWARDATE" => {
                // `NormNpc.cs:805-818`：`if (Castle == null) { Castle = CastleMgr.GetCastle(0); }`
                // ——注意是**字段赋值**（写回），跨次对话保留 ⇒ 本实现在此处落 `castle_zero_sticky`，
                // 宿主下次解析该 NPC 的 `Castle` 时以它为准（`run_merchant_goto`）。
                if self.vars.castle.is_none() {
                    if let Some(zero) = self.vars.castle_zero.clone() {
                        self.vars.castle = Some(zero);
                        self.vars
                            .castle_zero_sticky
                            .borrow_mut()
                            .insert(self.vars.npc_actor_id);
                    }
                }
                if let Some(c) = self.vars.castle.clone() {
                    if !c.under_war {
                        if c.war_date_text.is_empty() {
                            *s_msg = "暂时没有行会攻城 .\\ \\<返回/@main>".to_string();
                        } else {
                            *s_msg = replace_variable_text(
                                s_msg,
                                &token("$CASTLEWARDATE"),
                                &c.war_date_text,
                            );
                        }
                    } else {
                        *s_msg = "正在攻城当中.\\ \\<返回/@main>".to_string();
                    }
                }
            }
            // `$LISTOFWAR`（`NormNpc.cs:832-877`）：`GetAttackWarList()` 空 ⇒ **整行**换
            // `"暂时没有行会攻城 .\\ \\<返回/@main>"`；非空 ⇒ 替换 token。
            "$LISTOFWAR" => {
                let castle = self.vars.castle.clone();
                match castle {
                    Some(c) => {
                        if c.war_list_text.is_empty() {
                            *s_msg = "暂时没有行会攻城 .\\ \\<返回/@main>".to_string();
                        } else {
                            *s_msg = replace_variable_text(
                                s_msg,
                                &token("$LISTOFWAR"),
                                &c.war_list_text,
                            );
                        }
                    }
                    None => {
                        *s_msg = replace_variable_text(s_msg, &token("$LISTOFWAR"), "????");
                    }
                }
            }
            // `$CASTLECHANGEDATE`（`NormNpc.cs:856-870`）：`Castle != null` ⇒
            // `ChangeDate.ToString("yyyy-MM-dd HH:mm:ss")`，否则 `"????"`（**无** 0 号城回退）。
            "$CASTLECHANGEDATE" => {
                let t = match self
                    .vars
                    .castle
                    .as_ref()
                    .and_then(|c| c.change_date_text.clone())
                {
                    Some(t) => t,
                    None => "????".to_string(),
                };
                *s_msg = replace_variable_text(s_msg, &token("$CASTLECHANGEDATE"), &t);
            }
            // `$CASTLEGETDAYS`（`NormNpc.cs:878-890`）：`HUtil32.GetDayCount(Now, ChangeDate)`。
            "$CASTLEGETDAYS" => {
                let t = match self.vars.castle.as_ref().and_then(|c| c.get_days) {
                    Some(days) => days.to_string(),
                    None => "????".to_string(),
                };
                *s_msg = replace_variable_text(s_msg, &token("$CASTLEGETDAYS"), &t);
            }
            _ => {
                // `$STR(...)`（`NormNpc.cs:1532-1587`）。`CompareLStr` 只看前 5 字符。
                if compare_lstr_prefix(s_variable, "$STR(", 5) {
                    let (ArrestWrite::Value(inner), _) = arrest_string_ex_ref(s_variable, '(', ')')
                    else {
                        return;
                    };
                    let n = get_val_name_no(&inner);
                    let text = match n {
                        0..=99 => self.mn_val(n as usize).to_string(),
                        100..=199 => self
                            .vars
                            .global_val
                            .get((n - 100) as usize)
                            .copied()
                            .unwrap_or(0)
                            .to_string(),
                        200..=299 => self.mdy_val((n - 200) as usize).to_string(),
                        300..=399 => self.mnmval((n - 300) as usize).to_string(),
                        400..=499 => self
                            .vars
                            .globa_dy_mval
                            .get((n - 400) as usize)
                            .copied()
                            .unwrap_or(0)
                            .to_string(),
                        500..=599 => self.mn_integer((n - 500) as usize).to_string(),
                        600..=699 => self.ms_string((n - 600) as usize),
                        700..=799 => self
                            .vars
                            .global_a_val
                            .get((n - 700) as usize)
                            .cloned()
                            .unwrap_or_default(),
                        // 说词侧偏移是 **-700**（不是 -800；`NormNpc.cs:1565-1568`）。
                        800..=1199 => self
                            .vars
                            .global_val
                            .get((n - 700) as usize)
                            .copied()
                            .unwrap_or(0)
                            .to_string(),
                        1200..=1599 => self
                            .vars
                            .global_a_val
                            .get((n - 1100) as usize)
                            .cloned()
                            .unwrap_or_default(),
                        1600..=1699 => self
                            .server_str_val
                            .get((n - 1600) as usize)
                            .cloned()
                            .unwrap_or_default(),
                        1700..=1799 => self
                            .server_int_val
                            .get((n - 1700) as usize)
                            .copied()
                            .unwrap_or(0)
                            .to_string(),
                        // 槽位号 `< 0`（或越界）⇒ **不替换**（原样保留，`NormNpc.cs:1534`）。
                        _ => return,
                    };
                    *s_msg = replace_variable_text(s_msg, &format!("<{s_variable}>"), &text);
                }
            }
        }
    }
}

/// `BaseObject.SysMsg(msg, color, Hint)` ⇒ `SendMsg(RM_SYSMESSAGE, 0, FColor, BColor, 0, msg)`
/// （`BaseObject.cs:1666-1686`）——与 [`NpcPlayer`] 的 `sys_msg` 同一入队形状。
fn push_sys_msg(frames: &mut Vec<SendMsg>, f: u8, b: u8, text: String) {
    frames.push(SendMsg {
        ident: i32::from(mir2_protocol::messages::RM_SYSMESSAGE),
        w_param: 0,
        n_param1: i32::from(f),
        n_param2: i32::from(b),
        n_param3: 0,
        msg: Some(text),
    });
}

impl ScriptPlayer for NpcPlayer<'_, '_> {
    /// `playerActor.Abil.Exp`（`ExecutionProcessingSys.cs:2858` 的 `+` 支读/写同一字段）。
    /// `GetDynamicVarMap` 的 HUMAN/Account 支（oracle 两者同表）；GLOBAL/GUILD 未接。
    fn dyn_var_get(
        &self,
        kind: mir2_script::engine::vars::DynVarKind,
        name: &str,
    ) -> Option<mir2_script::engine::vars::DynVar> {
        match kind {
            mir2_script::engine::vars::DynVarKind::Human
            | mir2_script::engine::vars::DynVarKind::Account => {
                let key = self.chr_name.to_uppercase();
                self.vars.session_dyn_vars.borrow().get(&key)?.get(name)
            }
            mir2_script::engine::vars::DynVarKind::Global => {
                self.vars.global_dyn_vars.borrow().get(name)
            }
            mir2_script::engine::vars::DynVarKind::Guild => None,
        }
    }
    fn dyn_var_set(
        &mut self,
        kind: mir2_script::engine::vars::DynVarKind,
        name: &str,
        v: mir2_script::engine::vars::DynVar,
    ) -> bool {
        match kind {
            mir2_script::engine::vars::DynVarKind::Human
            | mir2_script::engine::vars::DynVarKind::Account => {
                let key = self.chr_name.to_uppercase();
                self.vars
                    .session_dyn_vars
                    .borrow_mut()
                    .entry(key)
                    .or_default()
                    .set(name, v)
            }
            mir2_script::engine::vars::DynVarKind::Global => {
                self.vars.global_dyn_vars.borrow_mut().set(name, v)
            }
            mir2_script::engine::vars::DynVarKind::Guild => false,
        }
    }
    fn dyn_var_insert(
        &mut self,
        kind: mir2_script::engine::vars::DynVarKind,
        name: &str,
        v: mir2_script::engine::vars::DynVar,
    ) -> bool {
        match kind {
            mir2_script::engine::vars::DynVarKind::Human
            | mir2_script::engine::vars::DynVarKind::Account => {
                let key = self.chr_name.to_uppercase();
                self.vars
                    .session_dyn_vars
                    .borrow_mut()
                    .entry(key)
                    .or_default()
                    .insert(name, v)
            }
            mir2_script::engine::vars::DynVarKind::Global => {
                self.vars.global_dyn_vars.borrow_mut().insert(name, v)
            }
            mir2_script::engine::vars::DynVarKind::Guild => false,
        }
    }

    /// `playerActor.UserAccount`（卡 `openmir2-script-user-account`）。
    fn user_account(&self) -> String {
        self.user_account.clone()
    }
    fn abil_exp(&self) -> i32 {
        self.abil_exp
    }
    fn set_abil_exp(&mut self, v: i32) {
        self.abil_exp = v;
    }
    fn last_npc(&self) -> i32 {
        self.last_npc
    }
    fn set_last_npc(&mut self, actor_id: i32) {
        self.last_npc = actor_id;
    }
    fn script_index(&self) -> Option<usize> {
        self.script_index
    }
    fn set_script_index(&mut self, idx: Option<usize>) {
        self.script_index = idx;
    }
    fn script_goto_count(&self) -> i32 {
        self.script_goto_count
    }
    fn set_script_goto_count(&mut self, v: i32) {
        self.script_goto_count = v;
    }
    fn quest_flag_status(&self, flag: i16) -> u8 {
        // `GetQuestFalgStatus`（`PlayObject.cs:3966`）：`nFlag -= 1` + `128 >> n` 位提取。
        u8::try_from(self.quest_flag.get(i32::from(flag))).unwrap_or(0)
    }
    fn quest_unit_status(&self, flag: i16) -> u8 {
        // `GetQuestUnitStatus`（`PlayObject.cs:4060`），与 QuestFlag 同形。
        u8::try_from(self.quest_unit.get(i32::from(flag))).unwrap_or(0)
    }
    fn quest_unit_open_status(&self, flag: i16) -> u8 {
        // `GetQuestUnitOpenStatus`（`PlayObject.cs:4013`），与 QuestFlag 同形。
        u8::try_from(self.quest_unit_open.get(i32::from(flag))).unwrap_or(0)
    }
    fn gold(&self) -> i32 {
        self.gold
    }
    /// `PlayObject.DecGold`（`PlayObject.Base.cs:754-763`）：`Gold >= nGold` 才扣，否则**不动**。
    /// oracle 返回 `bool`（调用点 `GotoLableTakeItem` 丢弃返回值），本 trait 无返回值。
    fn dec_gold(&mut self, n: i32) {
        // C# 是无检查 int 减法（溢出回绕）⇒ 赋值也用 `wrapping_sub`，debug 构建不 panic。
        if self.gold >= n {
            self.gold = self.gold.wrapping_sub(n);
        }
    }
    /// `PlayObject.IncGold`（`PlayObject.Base.cs:168-175`）：`Gold + tGold <= HumanMaxGold` 才加。
    fn inc_gold(&mut self, n: i32) {
        // C# 是无检查 int 加法（溢出回绕）⇒ 用 `wrapping_add` 复刻，不 panic。
        if self.gold.wrapping_add(n) <= self.human_max_gold {
            self.gold = self.gold.wrapping_add(n);
        }
    }
    /// `BaseObject.GoldChanged`（`BaseObject.cs:585-591`）：`Race == ActorRace.Play` ⇒
    /// `SendUpdateMsg(RM_GOLDCHANGED, 0, 0, 0, 0, "")`。本适配器只承载玩家 ⇒ 恒发。
    ///
    /// `SendUpdateMsg`（`BaseObject.Message.cs:283-303`）先丢掉队列里**同 ident** 的旧条目
    /// 再入队（`GameGoldChanged` 同口径）；消息泵翻成
    /// `SendDefMessage(SM_GOLDCHANGED, Gold, LoWord(GameGold), HiWord(GameGold), 0)`
    /// （`PlayObject.Message.cs:1833-1835`），取值是**排水时**的 `Gold` ⇒ 宿主在写回之后排水。
    fn gold_changed(&mut self) {
        let ident = i32::from(mir2_protocol::messages::RM_GOLDCHANGED);
        self.frames.retain(|f| f.ident != ident);
        self.send_msg(ident, 0, 0, 0, 0, Some(""));
    }
    fn actor_id(&self) -> i32 {
        self.actor_id
    }
    fn chr_name(&self) -> String {
        self.chr_name.clone()
    }
    /// `playerActor.Permission`（`PlayObject.cs:58`，`byte`）。
    ///
    /// 有 [`Self::gm`] 桥时读 `GmSession.permission`（宿主的唯一真源）；否则读快照字段。
    fn permission(&self) -> i32 {
        match &self.gm {
            Some(g) => i32::from(g.sess.permission),
            None => self.permission,
        }
    }
    /// `playerActor.Permission = v`：C# 字段是 `byte` ⇒ 赋值按 `unchecked` 截断低 8 位。
    ///
    /// **不在这里抬权**：抬权是脚本动作 `ActionOfGmExecute` 的事（oracle 同址，
    /// `ExecutionProcessingSys.cs:4938-4947`，由 `actions.rs` 的 `PermissionGuard` 还原）。
    fn set_permission(&mut self, v: i32) {
        match &mut self.gm {
            Some(g) => g.sess.permission = v as u8,
            None => self.permission = v,
        }
    }
    /// `playerActor.ProcessUserLineMsg(line)`（`PlayObject.Chat.cs:229-406`）的宿主跳线。
    ///
    /// oracle 的分支顺序与落位：
    /// - `:241-362` 仓库/登录密码状态机（`IsSetStoragePwd`/`IsReConfigPwd`/
    ///   `IsUnLockPwd||IsUnLockStoragePwd`/`IsCheckOldPwd`）——命中即整条线被吃掉，**不到 `@` 支**；
    /// - `:363-367` 非 `@` ⇒ `ProcessSayMsg(sData)`；
    /// - `:368-370` `@` ⇒ `CommandSystem.Execute(this, sData)`，命中即返回；
    /// - `:372-400` 未命中 ⇒ `@{sCMD}此命令不正确，或没有足够的权限!!!`（Red/Hint）；
    /// - `:402-406` 整段 `try/catch`：命令体异常被吞（零帧，设计件 §4.5）。
    ///
    /// **拦截层的落位**：密码状态机在本仓属于**会话层**（`inbound::process_client_password`，
    /// `CM_PASSWORD` 驱动）⇒ 宿主把「该会话正在密码流里」注入 [`NpcGm::pwd_busy`]，本跳线据此
    /// **拒绝执行**（与 oracle「命令体执行不到」同口径）。绝不因为走脚本跳线而绕过它。
    ///
    /// 未接线（`gm == None`）⇒ 保持 `ScriptPlayer` 缺省 no-op（其它实现方/用例不受影响）。
    fn process_user_line_msg(&mut self, line: &str) {
        // 拆字段借用：`gm` 要 `&mut`，而结果落到 `frames`/`gm_*`（互不重叠的字段）。
        let NpcPlayer {
            gm,
            frames,
            sys_msg_cfg,
            gm_direct_frames,
            gm_notes,
            ..
        } = self;
        let Some(bridge) = gm.as_mut() else {
            return;
        };
        if bridge.pwd_busy {
            gm_notes.push("ProcessUserLineMsg：会话在密码状态机（Chat.cs:241-362）⇒ 命令体不执行");
            return;
        }
        if !line.starts_with('@') {
            gm_notes
                .push("ProcessUserLineMsg：非 `@` 行（Chat.cs:363-367 的 ProcessSayMsg 支未接）");
            return;
        }
        let result = crate::gmcmd::execute(bridge.sess, bridge.cfg, &bridge.world, line);
        // B3 follow-up：`@fdgh56j` 会翻转说话者 `GmSession.can_master_recall`；把执行后的活值
        // 写回共享 `RefCell` 视图，让同一脚本后续 `GMEXECUTE` 的 `@jkt76` 按执行时读取
        // （oracle 读对方 `IPlayerActor.CanMasterRecall` 字段本身，不是事件入口快照）。
        if let Some(map) = bridge.world.master_can_recall {
            map.borrow_mut().insert(
                bridge.world.speaker.to_string(),
                bridge.sess.can_master_recall,
            );
        }
        // T-167 同形：`@fdght7` 翻转 `can_dear_recall`，写回共享视图供同脚本后续 `@dsfsdt546` 读取。
        if let Some(map) = bridge.world.dear_can_recall {
            map.borrow_mut().insert(
                bridge.world.speaker.to_string(),
                bridge.sess.can_dear_recall,
            );
        }
        if let Some(note) = result.log_note {
            gm_notes.push(note);
        }
        // `CommandSystem.Execute` 的输出回帧（`CommandSystem.cs:191-194`）：`SysMsg(_, Red, Hint)`。
        for msg in &result.msgs {
            let (f, b) = match msg.color {
                crate::gmcmd::GmColor::Red => sys_msg_cfg.red,
                crate::gmcmd::GmColor::Green => sys_msg_cfg.green,
                crate::gmcmd::GmColor::Blue => sys_msg_cfg.blue,
            };
            push_sys_msg(frames, f, b, msg.text.clone());
        }
        // `PlayObject.Chat.cs:372-400` 的未知命令回落（第二条帧，Red/Hint）。`Permission` 读的是
        // **执行当下**的值（oracle 的 `finally` 还没跑，仍是抬权后的 10）。
        if !result.found && result.parsed {
            let text = crate::gmcmd::incorrect_msg(bridge.sess.permission, line);
            let (f, b) = sys_msg_cfg.red;
            push_sys_msg(frames, f, b, text);
        }
        // `SendDefMessage`（直发，不经 `MsgQueue`）：宿主在排脚本帧之前下发。
        gm_direct_frames.extend(result.frames);
    }
    /// `playerActor.GameGold = v`（`BaseObject.GameGold`）：唯一生产写点
    /// `ActionOfOpenSaleDeal` 成功扣费（`ExecutionProcessingSys.cs:2345` 的 `GameGold`）；`GAMEGOLD`
    /// 动作（`ActionOfGameGold`，`:3058-3083`，写点 `:3073/3078/3082`）同源。
    /// 写回 `SessionGround.game_gold`（存档 `build_save_record` 已落 `rec.data.game_gold`）。
    fn set_game_gold(&mut self, v: i32) {
        self.game_gold = v;
    }
    fn game_gold(&self) -> i32 {
        self.game_gold
    }
    /// `playerActor.GameGoldChanged()`（`BaseObject.cs:593-599`）：`Race == ActorRace.Play`
    /// 时 `SendUpdateMsg(RM_GAMEGOLDCHANGED, 0, 0, 0, 0, "")`。`SendUpdateMsg`
    /// （`BaseObject.Message.cs:283-303`）先丢掉队列里**同 ident** 的旧条目再入队（合并），
    /// 随后由消息泵翻成 `SendGoldInfo(false)`（`PlayObject.Message.cs:1836-1837`）。
    ///
    /// 本仓 `NpcPlayer.frames` 是 `MsgQueue` 的脚本侧投影 ⇒ 同样先做同 ident 合并再入队；
    /// 宿主按 `MsgQueue` 优先级排水（说词 `RM_MERCHANTSAY` = 11009&0xFF = 1 先于
    /// 本帧 8084&0xFF = 148），见宿主 `emit_script_frames`。
    fn game_gold_changed(&mut self) {
        let ident = i32::from(mir2_protocol::messages::RM_GAMEGOLDCHANGED);
        // `SendUpdateMsg`（`BaseObject.Message.cs:283-303`）的**头-only**去重：循环里每次
        // `TryPeek` 都看**队首**（最小优先级），只有队首 ident 命中才 `TryDequeue`；说词
        // （优先级 1）插在两条 GAMEGOLD（148）之间时，队首是说词 ⇒ 旧 GAMEGOLD **保留**。
        // `Count <= i` 预算还允许一次调用**连删多条**（3 条队首同 ident ⇒ 删 2 留 1，再入队 1）；
        // 旧实现 `retain` 全删会在「说词夹帧」场景少发 1（T-142 ⑩③），而只删最后一条会在
        // 「多条队首同 ident」场景多发（reviewer-21 P-1 / reviewer-20 F3）。
        let mut q: game_svr::msgqueue::NetPriorityQueue<usize> =
            game_svr::msgqueue::NetPriorityQueue::new();
        for (i, f) in self.frames.iter().enumerate() {
            q.enqueue(i, f.ident as u8);
        }
        // 按堆出队序收集**全部**被 `TryDequeue` 的下标；倒序 `remove` 保证前面的下标仍有效。
        let mut victims: Vec<usize> = Vec::new();
        let mut i = 0usize;
        while q.len() > i {
            if let Some(&idx) = q.peek() {
                if self.frames[idx].ident == ident {
                    if let Some(v) = q.dequeue() {
                        victims.push(v);
                    }
                }
            }
            i += 1;
        }
        for idx in victims.into_iter().rev() {
            self.frames.remove(idx);
        }
        self.send_msg(ident, 0, 0, 0, 0, Some(""));
    }
    /// `playerActor.SaleDeal`（`PlayObject.cs:856`，未初始化自动属性 ⇒ false）。
    fn sale_deal(&self) -> bool {
        self.sale_deal
    }
    /// `playerActor.SaleDeal = v`（唯一写点 `ExecutionProcessingSys.cs:2346`：OPENYBDEAL 成功）。
    fn set_sale_deal(&mut self, v: bool) {
        self.sale_deal = v;
    }
    /// `SystemShare.Config.GameGoldName`（`ServerConf.cs:108` 读 `[Names]/GameGold`；缺省
    /// "元宝" `GameSvrConf.cs:1320`）：宿主经 [`NpcVars::game_gold_name`] 注入部署值。
    fn config_game_gold_name(&self) -> String {
        self.vars.game_gold_name.clone()
    }
    /// `MessageSettings.*` 字符串模板（`StringConf.cs:155-164/252-253` 读键；缺键=源码缺省）。
    fn script_template(&self, key: mir2_script::engine::ScriptTemplateKey) -> &str {
        self.vars.script_templates.get(key)
    }
    /// `playerActor.GamePoint = v`（`ActionOfGamePoint`，`ExecutionProcessingSys.cs:3105/3112/3117`）。
    /// 写 `NpcPlayer.game_point`；宿主 `write_back_player_gold_deal` 回写 `SessionGround.game_point`。
    fn set_game_point(&mut self, v: i32) {
        self.game_point = v;
    }
    fn game_point(&self) -> i32 {
        self.game_point
    }
    fn credit_point(&self) -> i32 {
        self.credit_point
    }
    /// `playerActor.CreditPoint = v`（`ActionOfChangeCreditPoint`，`ExecutionProcessingSys.cs:2756`；
    /// C# 字段类型 `byte`，引擎侧已按 oracle 截断到 0..=255）。
    ///
    /// 宿主 `write_back_player_gold_deal` 回写 `SessionGround.equip.credit_point`；
    /// 存档由 `build_save_record` 落 `playerInfo.CreditPoint`（`WorldServer.cs:1416`），
    /// 登录侧种入见 `WorldServer.cs:1132`。
    fn set_credit_point(&mut self, v: i32) {
        self.credit_point = v;
    }
    /// `playerActor.PkPoint`（`PlayObject.cs:239`）。
    fn pk_point(&self) -> i32 {
        self.pk_point
    }
    /// `playerActor.PkPoint = v`（`ActionOfChangePkPoint`，`ExecutionProcessingSys.cs:2949`；
    /// C# `int`，边界处理在引擎侧照抄 `_MAX(0, …)`）。
    fn set_pk_point(&mut self, v: i32) {
        self.pk_point = v;
    }
    /// `playerActor.PvpLevel()`（`PlayObject.cs:4352-4355`）：C# `(byte)(PkPoint / 100)`。
    ///
    /// 除法向零截断 + unchecked 取低 8 位（负值 ⇒ 231..255 仍红名；25600 ⇒ 0 不红），
    /// 与 `lib.rs::apply_get_start_point_to_record` 的 `rem_euclid(256)` 逐位等价。
    fn pvp_level(&self) -> i32 {
        (self.pk_point / 100).rem_euclid(256)
    }
    /// `playerActor.RefNameColor()`（`BaseObject.cs:730-733`）：只置请求位，宿主在脚本写回后
    /// 按 oracle 的 `SendRefMsg(RM_CHANGENAMECOLOR)` 发 `SM_CHANGENAMECOLOR(656)`。
    fn ref_name_color(&mut self) {
        self.ref_name_color_requested = true;
    }
    /// `playerActor.BoKickFlag = BoReconnection = BoSoftClose = true`（`ActionOfKick`，
    /// `ExecutionProcessingSys.cs:5265-5269`）。三标志的落地在宿主（`drain_kicks` 读会话标志）。
    fn set_kick_flags(&mut self) {
        self.kick_requested = true;
    }
    /// `playerActor.BoSendMsgFlag = v`（`ActionOfSetSendMsgFlag`，`ExecutionProcessingSys.cs:2320`；
    /// `ActionOfSetScriptFlag` 的 `nWhere == 0` 支，`:3508-3512`：`v = (StrToInt(param2) == 1)`）。
    fn set_bo_send_msg_flag(&mut self, v: bool) {
        self.bo_send_msg_flag = v;
    }
    fn re_level(&self) -> i32 {
        self.re_level
    }
    fn guild_name(&self) -> Option<String> {
        self.vars.guild_name.clone()
    }
    /// `playerActor.PlayDiceLabel = v`（`ActionOfPlayDice`，`ExecutionProcessingSys.cs:2030`；
    /// `sParam2` 是客户端随后回跳的标签）。
    fn set_play_dice_label(&mut self, label: &str) {
        self.play_dice_label = Some(label.to_string());
    }
    /// `playerActor.PlayDiceLabel`（`LableIsCanJmp` 第三支取数口，`PlayObject.Base.cs:2824`）。
    fn play_dice_label(&self) -> Option<String> {
        self.play_dice_label.clone()
    }
    /// `NormNpc.GetLineVariableText`（`src/M2Server/Npc/NormNpc.cs:245-273`；说词路径
    /// `ScriptEngine.GotoLableSendMerChantSayMsg` 在 `ScriptEngine.cs:989` 调用它，
    /// 行公告 `WorldServer.cs:674` 也走同一支）：
    ///
    /// ```text
    /// while (sMsg.IndexOf('>') >= 1) {                     // `>` 在位置 0 / 没有 `>` ⇒ 立即中止
    ///     HUtil32.ArrestStringEx(sMsg, "<", ">", ref sVariable);   // 每轮重抓「第一个」<...>
    ///     if (sVariable[0] == '$') GetVariableText(..., ref sMsg); // 只有它改写 sMsg
    ///     if (++nCount >= 101) break;
    /// }
    /// ```
    ///
    /// **扫描不前进**：`ArrestStringEx` 明明返回剩余串（`HUtil32.cs:488-545`），oracle
    /// 却没把它赋回 `sMsg` ⇒ 每轮都重抓同一个首 token。只有 `$` 变量被替换时 `sMsg`
    /// 才被改写、首 token 才被顶掉，下一轮才「自然」看到后一个 token。
    ///
    /// 语义后果（**照搬，不是 bug 修复对象**）：消息里 `<...>` token 的前缀必须全是已实现的
    /// `$` 变量才会继续展开；一旦首个 `<...>` 是非 `$` token（`<返回/@main>` 这类链接），
    /// 循环原地空转 101 轮后返回 ⇒ 后面的 `<$GAMEGOLD>` 等**原样上线**。r7 真机
    /// （赌场 `@main` 页首 token 是 `<开始-下注/@kaiz>` 链接）看到的 `<$GAMEGOLD>` 字面量
    /// 就是这条路径的必然结果，属 oracle 行为等价，**不是缺陷**。
    ///
    /// 对照：脚本**动作参数**走另一支 `ProcessingBase.GetLineVariableText`
    /// （`ProcessingBase.cs:1438-1459`，`tempstr = ArrestStringEx(...)` 才是前进扫描），
    /// 两者不可混用——把本函数改成前进扫描会偏离 oracle（见 whitelist 判据与卡
    /// `openmir2-say-variable-expansion` 的复核结论）。动作侧入口是
    /// [`ScriptPlayer::action_line_variable_text`]（`crates/script/src/engine/mod.rs`）。
    ///
    /// **两支的展开器也不是同一张表**（卡 `openmir2-action-line-variable-text` 的复核）：
    /// 本函数用的 [`NpcPlayer::get_variable_text`] 对应 `NormNpc.GetVariableText`
    /// （`NormNpc.cs:275-1630` 的大 `switch`）；动作侧调用的是
    /// `ProcessingBase.GetVariableText`（`ProcessingBase.cs:1463-1660`），它开头是
    ///
    /// ```text
    /// if (HUtil32.IsStringNumber(sVariable)) {          // `IsStringNumber` 的 `||` 缺陷
    ///     string sIdx = sVariable[1..];                  //   ⇒ 任意非空串都为真（HUtil32.cs:475-478）
    ///     int nIdx = HUtil32.StrToInt(sIdx, -1);
    ///     if (nIdx == -1) return;                        // 非纯数字 ⇒ 直接 return
    ///     GrobalVarProcessingSys.Handler(playerActor, nIdx, sVariable, ref sMsg);
    ///     return;
    /// }
    /// ```
    ///
    /// ⇒ `$USERNAME` / `$STR(S1)` / `$SERVERNAME` 这类**命名变量在动作参数里一律不展开**
    /// （不是本仓的缺陷，是 oracle 的既有行为，照搬不修）；后面的
    /// `$CMD_*` / `$HUMAN(` / `$GUILD(` / `$GLOBAL(` / `$STR(` 分支**不可达**。
    /// 唯一可达的展开是 `$<整数>` → `GrobalVarProcessingSys.Handler`
    /// （`GrobalVarProcessingSys.cs:129-143` 的 `ProcessGrobalMessage`，按 `GrobalVarCode.nVAR_*` 表分发），
    /// 本仓尚未实现该表 ⇒ 目前整条动作路径「什么都不换」（whitelist T-161）。
    /// 所以 `ScriptPlayer::action_variable_text` 保持**缺省空实现**——**不要**拿本函数顶替它。
    /// 反证：`ActionOfLineMsg` 专门给 `SENDMSG`/`LINEMSG` 补了 `%s`→玩家名、`%d`→NPC 名
    /// （`ActionOfLineMsg`，`ExecutionProcessingSys.cs:3162-3166`），正因为动作参数里 `<$USERNAME>` 不生效。
    ///
    /// `ArrestStringEx` 失败时 C# 不覆盖 `sVariable`（保留上一次的值）——本实现照搬
    /// （`ArrestWrite::Unchanged`）；最多 101 轮。
    fn take_say_abort(&mut self) -> bool {
        let aborted = self.say_abort;
        self.say_abort = false;
        aborted
    }
    fn line_variable_text(&mut self, msg: &str) -> String {
        let mut s = msg.to_string();
        let mut variable = String::new();
        let mut count = 0i32;
        loop {
            if s.find('>').is_none_or(|p| p < 1) {
                break;
            }
            match mir2_shared::hutil32::arrest_string_ex_ref(&s, '<', '>') {
                (mir2_shared::hutil32::ArrestWrite::Value(v), _) => variable = v,
                (mir2_shared::hutil32::ArrestWrite::Unchanged, _) => {}
            }
            if !variable.is_empty() && variable.starts_with('$') {
                self.get_variable_text(&variable.clone(), &mut s);
            }
            count += 1;
            if count >= 101 {
                break;
            }
        }
        s
    }
    /// `ProcessingBase.GetVariableText(playerActor, ref sMsg, sVariable)` 的宿主实现
    /// （`ProcessingBase.cs:1463-1631`）——**动作 / 条件参数**的展开器。
    /// 逐分支的 oracle 对照见 `docs/script-action-var-text-audit-20261023.md`。
    ///
    /// ## 1. 可达性：命名变量在动作参数里**本来就不展开**
    ///
    /// ```text
    /// :1468  if (HUtil32.IsStringNumber(sVariable)) {        // `!IsNullOrEmpty || regex`
    /// :1470      string sIdx = sVariable[1..];                //   缺陷 ⇒ 任意非空串恒真（B-9）
    /// :1471      int nIdx = HUtil32.StrToInt(sIdx, -1);       //   ⇒ 一定进这一支
    /// :1472      if (nIdx == -1) return;                      // 非纯整数 ⇒ 原样返回
    /// :1475      GrobalVarProcessingSys.Handler(...);         // 唯一可达的展开
    /// ```
    ///
    /// `IsStringNumber` = `!string.IsNullOrEmpty(str) || ValidationNumber().IsMatch(str)`
    /// （`HUtil32.cs:475-478`，whitelist B-9）⇒ 任意非空串为真；调用方
    /// `GetLineVariableText` 只在 `sText[0] == '$'` 时才进来（`:1449-1453`）⇒
    /// **只有 `$` 后整体是整数**（`$1` / `$22` / `$01` / `$+22`）能走到 Handler。
    /// `$USERNAME` / `$STR(S1)` / `$HUMAN(X)` / `$125/S1` 全部在 `:1474` 直接 return
    /// （文本原样上线）——这是 oracle 的既有行为，不是本仓的缺口：
    /// 真机窗口已确认 C# 系统广播里命名变量原样（`openmir2-action-line-variable-text`），
    /// 这也是 `ActionOfLineMsg` 要补 `%s`/`%d` 的原因（`ExecutionProcessingSys.cs:3165-3166`）。
    /// ⇒ 参数里那段 `$CMD_*` / `$HUMAN(` / `$GUILD(` / `$GLOBAL(` / `$STR(`
    /// （`:1479-1630`，含 `IntegerList` / `m_StringList` / `DynamicVarMap`）是**死代码**；
    /// 在这里实现它们会让「C# 原样 / Rust 展开」分叉，**禁止**。
    ///
    /// ## 2. `GrobalVarProcessingSys.Handler` 的逐码覆盖
    ///
    /// 注册表（`GrobalVarProcessingSys.cs:20-135`）里能真正改动文本的，只有
    /// 「handler 用 `$"<{sVariable}>"` 拼 token」的那批；其余 handler 拼的是**硬编码符号
    /// token**（`"<$GAMEGOLD>"` 等，永远匹配不到 `<$46>`），或函数体为空（`CMD_*` 全被
    /// 注释、`GetUserCount` 空体）⇒ 照搬 = **不替换**。本宿主覆盖：
    ///
    /// | 码 | oracle handler | 本宿主取值源 |
    /// | --- | --- | --- |
    /// | 1 | `GetServerName`（`:203-207`） | `SystemShare.Config.ServerName` → `vars.server_name` |
    /// | 22 | `GetUserName`（`:234-240`） | `playerActor.ChrName` → `chr_name()` |
    /// | 26 | `GetLevel`（`:767-772`） | `playerActor.Abil.Level` → `level()` |
    ///
    /// 判定可展开、但**数据面不在本宿主** ⇒ 保持原样并登记 whitelist **T-213**：
    /// `<$3>`(sWebSite) / `<$21>`(`DateTime.Now`，无注入时钟) / `<$23>`(`Envir.MapDesc`) /
    /// `<$25>`(GuildRankName) / `<$27..30>`(WAbil.HP/MP/MaxHP/MaxMP——`ScriptPlayer` 缺省回 0，
    /// 接上会把 0 发给玩家，比原样更糟) / `<$48>`/`<$49>`(LogonTime) / `<$67..70>`(行会四点) /
    /// `<$75>`/`<$77>`(`playerActor.Castle`——**不是** `NpcVars::castle` 承载的
    /// `NormNpc.Castle`，两个对象) / `<$80>`/`<$81>`/`<$82>`/`<$84>`(攻城列表与城堡日期字段)。
    ///
    /// 部署等价：`E:/MirServer/Mir200/Envir` 全树 `grep -rEoh '<\$[0-9]+>'` = **0** 行
    /// （与 T-165 计数一致）⇒ 当前内容下本方法无可观测差异。
    ///
    /// **牙**：把本覆写删掉（回落 `crates/script` 的缺省空实现）⇒ 数字码用例全红；
    /// 把 `_ => return` 改成写成空串 ⇒ 「未接线/未注册码原样」用例红。
    fn action_variable_text(&mut self, variable: &str, s_msg: &mut String) {
        // `:1470-1472`：`sVariable[1..]` + `StrToInt(..., -1)`；非纯整数 ⇒ 原样返回。
        // 调用方只在 `sText[0] == '$'` 时进来（`:1449-1453`），故 `strip_prefix` 的
        // `None` 支不可达（照搬 oracle：`sVariable[1..]` 无条件截首字符）。
        let Some(rest) = variable.strip_prefix('$') else {
            return;
        };
        // C# `int.TryParse`（`NumberStyles.Integer`）容忍首尾空白与 `+`/`-` 号。
        let Ok(n_idx) = rest.trim().parse::<i32>() else {
            return;
        };
        // `:1475` `GrobalVarProcessingSys.Handler` —— 只列**真能换文本**的码（见上表）。
        let text = match n_idx {
            1 => self.vars.server_name.clone(),
            22 => self.chr_name(),
            26 => self.level().to_string(),
            _ => return,
        };
        // 各 handler 的 token 形状 = `CombineStr(sMsg, $"<{sVariable}>", sText)`
        // （`:203` / `:234` / `:767`）：大小写敏感、只换第一处。
        *s_msg = combine_str(s_msg, &format!("<{variable}>"), &text);
    }
    fn group_owner(&self) -> i32 {
        self.group_owner
    }
    fn group_member_jobs(&self) -> Vec<i32> {
        self.group_member_jobs.clone()
    }
    fn level(&self) -> i32 {
        self.level
    }
    /// `playerActor.Abil.Level = v`（`ActionOfChangeLevel`，`ExecutionProcessingSys.cs:2925/2935/2941`）。
    /// 引擎只在 `boChgOk` 时调用本方法（`'='` 越界不写、`'+'`/`'-'` 先钳 0..=MAX_LEVEL）。
    fn set_abil_level(&mut self, v: i32) {
        self.level = v;
    }
    /// `playerActor.HasLevelUp(oldLevel)`（`PlayObject.cs:5242-5252`）：只记请求位；
    /// 重算/`RM_LEVELUP` 由宿主 `apply_pending_level_up` 在事件末落地（帧序登记见卡面）。
    fn has_level_up(&mut self, _old_level: i32) {
        self.level_up_requested = true;
    }
    fn random(&mut self, value: i32) -> i32 {
        (self.rng)(value)
    }
    /// `SystemShare.WorldEngine.RegenMonsterByName(...) != null`（`ExecutionProcessingSys.cs:5480`）：
    /// 排队一条 [`mir2_script::engine::WorldAction::RegenMonster`]，由宿主脚本结束后按序应用。
    ///
    /// **未接线**（[`Self::mon_gen_enabled`] = false）⇒ 返回 `false`（与 trait 缺省同口径，
    /// 旧用例逐字节不变）。
    fn regen_monster(&mut self, map: &str, x: i32, y: i32, name: &str) -> bool {
        if !self.mon_gen_enabled {
            return false;
        }
        self.world_actions
            .push(mir2_script::engine::WorldAction::RegenMonster {
                map: map.to_string(),
                x,
                y,
                name: name.to_string(),
            });
        true
    }
    /// `ActionOfClearMapMon`（`:2983-3003`）：排队一条
    /// [`mir2_script::engine::WorldAction::ClearMapMonsters`]（未接线 ⇒ no-op）。
    fn clear_map_monsters(&mut self, map: &str) {
        if !self.mon_gen_enabled {
            return;
        }
        self.world_actions
            .push(mir2_script::engine::WorldAction::ClearMapMonsters {
                map: map.to_string(),
            });
    }
    fn take_world_actions(&mut self) -> Vec<mir2_script::engine::WorldAction> {
        std::mem::take(&mut self.world_actions)
    }
    fn set_kill_mon_exp_rate(&mut self, rate: i32, time: i32) {
        self.kill_mon_exp_rate = rate;
        self.kill_mon_exp_rate_time = time;
    }
    fn set_power_rate(&mut self, rate: i32, time: i32) {
        self.power_rate = rate;
        self.power_rate_time = time;
    }
    fn set_bo_inc_game_gold(&mut self, v: bool) {
        self.bo_inc_game_gold = v;
    }
    fn set_bo_dec_game_gold(&mut self, v: bool) {
        self.bo_dec_game_gold = v;
    }
    fn set_auto_get_exp(
        &mut self,
        safe_zone: bool,
        envir_map: Option<&str>,
        time_ms: i32,
        point: i32,
    ) {
        // `ExecutionProcessingSys.cs:2707-2710`：四字段按 oracle 次序写入
        //（InSafeZone → Envir → Time → Point）。`envir_map = None` 对应 oracle 的
        // `AutoGetExpEnvir = null`（`FindMap` 返回 null 或 `sMap` 非空 —— 后者是
        // `:2698` 的条件写反导致的既有缺陷，照搬）。
        self.auto_get_exp_in_safe_zone = safe_zone;
        self.auto_get_exp_envir = envir_map.map(str::to_string);
        self.auto_get_exp_time = time_ms;
        self.auto_get_exp_point = point;
    }
    fn set_offline(&mut self, envir_map: Option<&str>, time_ms: i32, point: i32, kick_tick: i32) {
        // `ExecutionProcessingSys.cs:2716`（`ActionOfOffLine`）：
        // `AutoGetExpInSafeZone = true`（**恒 true，不看任何入参**）；
        // `AutoGetExpEnvir = playerActor.Envir`（宿主传当前地图名）；
        // `AutoGetExpTime = nTime * 1000` / `AutoGetExpPoint = nPoint`（调用点已乘）；
        // `OffLineFlag = true`；`KickOffLineTick = GetTickCount() + nKickOffLine * 60 * 1000`
        // （调用点已加）。写入次序与 oracle 一致（四个 AutoGetExp 字段在前，两个离线字段在后）。
        self.auto_get_exp_in_safe_zone = true;
        self.auto_get_exp_envir = envir_map.map(str::to_string);
        self.auto_get_exp_time = time_ms;
        self.auto_get_exp_point = point;
        self.off_line_flag = true;
        self.kick_off_line_tick = kick_tick;
    }
    /// `playerActor.Envir` 的地图名（`AutoGetExpEnvir` / `ISONMAP` 的取值源）。
    ///
    /// oracle 存的是 `IEnvirnoment` 引用：`ActionOfOffLine` 的
    /// `playerActor.AutoGetExpEnvir = playerActor.Envir`（`ExecutionProcessingSys.cs:2724`）
    /// 与 `ConditionOfIosnMap` 的 `playerActor.Envir == envir`（`ConditionProcessingSys.cs:1051`）
    /// 读的都是**同一个**当前图引用。本适配器把引用压平成地图名
    /// （`map_name` = 宿主 `SessionGround`/`World` 快照里的当前图，见 `npc_player_from*`）。
    /// `None` = `Envir == null`（不在任何地图）。
    fn envir_map_name(&self) -> Option<String> {
        if self.map_name.is_empty() {
            None
        } else {
            Some(self.map_name.clone())
        }
    }
    /// `HUtil32.GetTickCount()`：宿主注入的 [`NpcPlayer::tick`]（毫秒，`int` 域）。
    fn tick_count(&self) -> i32 {
        self.tick
    }
    /// `ActionOfDelayCall`（`ExecutionProcessingSys.cs:3754-3780`）：一次写**两半**字段
    /// （见 `crate::delaycall::DelayState::set_delay_call`）。两次 `GetTickCount()` 在 oracle 里
    /// 分开取；本仓用同一个 [`NpcPlayer::tick`]（同一脚本动作内差异不可观测，登记于卡面）。
    fn set_delay_call(&mut self, delay: i32, label: &str, npc_id: i32, goto_tick: i32) {
        self.delay
            .set_delay_call(delay, label, npc_id, goto_tick, self.tick);
    }

    /// `ActionOfClearDelayGoto`（`ExecutionProcessingSys.cs:2125-2130`）：literal 只清
    /// TimeGoto 半边（oracle 原文）；fixed 两半一起清（白名单 T-326）。
    fn clear_delay_goto(&mut self) {
        crate::delaycall::clear_delay_goto(&mut self.delay, mir2_shared::oracle_defects::current());
    }
    /// `SystemShare.MapMgr.FindMap(sMap) != null`（`ActionOfSetMapMode` 的第一道门，
    /// `ExecutionProcessingSys.cs:4429-4434`）。oracle 的 `FindMap` 按 ASCII 大小写不敏感
    /// （`MapRegistry::id_of` 的 `normalize_name` 同口径）。
    fn map_exists(&self, map: &str) -> bool {
        self.map_names.iter().any(|n| n.eq_ignore_ascii_case(map))
    }

    /// `ActionOfSetMapMode`（`ExecutionProcessingSys.cs:4423-4881`）的**记录侧**：
    /// 只把四参数原样入队，分支表由宿主 [`crate::map_mode::apply_set_map_mode`] 落库
    /// （脚本执行期拿不到 `&mut MapRegistry`；等价性见 `map_mode` 模块头）。
    ///
    /// 引擎已在调用本钩子前用 `map_exists` 过 `FindMap` 门与 `sMapMode` 非空门
    /// （`actions.rs` 的 `"ActionOfSetMapMode"` 支）；本钩子不再重复判定。
    fn set_map_mode(&mut self, map_name: &str, mode: &str, param1: &str, param2: &str) {
        self.map_mode_writes.push(crate::map_mode::MapModeWrite {
            map_name: map_name.to_string(),
            mode: mode.to_string(),
            param1: param1.to_string(),
            param2: param2.to_string(),
        });
    }

    /// `BaseObject.SysMsg(msg, color, msgType)`（`BaseObject.cs:1588-1686`）的
    /// **非 `MsgType.Notice` 支**：
    ///
    /// ```text
    /// switch (msgColor) {
    ///   case Green: SendMsg(RM_SYSMESSAGE, 0, GreenMsgFColor, GreenMsgBColor, 0, sMsg);
    ///   case Blue:  SendMsg(RM_SYSMESSAGE, 0, BlueMsgFColor,  BlueMsgBColor,  0, sMsg);
    ///   default:    msgType == Cust
    ///                 ? SendMsg(..., CustMsgFColor, CustMsgBColor, 0, sMsg)
    ///                 : SendMsg(..., RedMsgFColor,  RedMsgBColor,  0, sMsg);
    /// }
    /// ```
    ///
    /// `msgType` **只**参与 `Cust` 判定（不是 `Cust` 时 Hint/Say/System 的帧完全相同）。
    /// `Notice` 支（`[`/`<`/`{`）对脚本不可达（脚本引擎 0 处 `MsgType.Notice`），宿主公告
    /// 下行另有 `line_notice` 模块——见 [`SysMsgCfg`] 的残余说明。
    fn sys_msg(&mut self, msg: &str, color: i32, msg_type: i32) {
        let (f, b) = match color {
            mir2_script::engine::actions::MSG_COLOR_GREEN => self.sys_msg_cfg.green,
            mir2_script::engine::actions::MSG_COLOR_BLUE => self.sys_msg_cfg.blue,
            _ => {
                if msg_type == MSG_TYPE_CUST {
                    self.sys_msg_cfg.cust
                } else {
                    self.sys_msg_cfg.red
                }
            }
        };
        self.send_msg(
            i32::from(mir2_protocol::messages::RM_SYSMESSAGE),
            0,
            i32::from(f),
            i32::from(b),
            0,
            Some(msg),
        );
    }

    /// `SystemShare.WorldEngine.SendBroadCastMsg(msg, msgType)`（`WorldServer.cs:1738-1765`）。
    ///
    /// 逐段照 oracle：
    /// 1. `if (Config.ShowPreFixMsg)` ⇒ 按 `msgType` 拼前缀。脚本可达的只有 `MsgType.System`
    ///    （`ActionOfLineMsg` case 0-3）——拼 `SysMsgPreFix`；`MsgType.Say`（`ActionOfMarry`
    ///    等）在 oracle 的 switch 里**没有分支** ⇒ 不拼。其余 `Mon/Hint/GameManger/Cust/Castle`
    ///    的前缀配置源（`*MsgPreFix`）未建模，**脚本侧不可达**（登记）。
    /// 2. `if (Config.EnableChatServer)` ⇒ 唯一分支体是注释掉的跨服调用 ⇒ **零帧**；该字段在本
    ///    oracle 树上无配置读点、恒 false（见 [`BroadcastCfg`]）⇒ 恒走 else 支。
    /// 3. `else` ⇒ `for (PlayObjectList)` 里每个 `!Ghost` 的玩家 `SysMsg(sMsg, MsgColor.Red,
    ///    msgType)`。`SysMsg` 的非 `Notice` 支（`BaseObject.cs:1666-1686`）：`Cust` 用 Cust 色词、
    ///    其余一律 `RedMsgFColor/RedMsgBColor`。
    ///
    /// **本例玩家自己**那一份在本函数内直接压进 [`Self::frames`]（`RM_SYSMESSAGE`）——
    /// 这样它与同一次脚本执行里的其它帧共用同一个 `NetPriorityQueue` 出队（入队序 = 动作序），
    /// 与 oracle「同一条 `PlayObject.MsgQueue`」同口径。其余在线玩家的那一份记进
    /// [`Self::world_broadcasts`]，由宿主在排水点逐收件人各建一个 `NetPriorityQueue` 扇出
    /// （`SM_SYSMESSAGE` 的 `Recog` = **收件人自己**的 `ActorId`）。
    fn world_broadcast(&mut self, msg: &str, msg_type: i32) {
        use mir2_script::engine::actions::{MSG_TYPE_CUST, MSG_TYPE_SYSTEM};
        let text = if self.broadcast_cfg.show_prefix_msg && msg_type == MSG_TYPE_SYSTEM {
            format!("{}{}", self.broadcast_cfg.sys_msg_prefix, msg)
        } else {
            msg.to_string()
        };
        let (f, b) = if msg_type == MSG_TYPE_CUST {
            self.sys_msg_cfg.cust
        } else {
            self.sys_msg_cfg.red
        };
        self.send_msg(
            i32::from(mir2_protocol::messages::RM_SYSMESSAGE),
            0,
            i32::from(f),
            i32::from(b),
            0,
            Some(&text),
        );
        self.world_broadcasts.push(text);
    }

    /// `IPlayerActor.SpaceMove`（`ActionOfMapMove`，`ExecutionProcessingSys.cs:2175-2179`）。
    ///
    /// trait 缺省实现是空操作（flow 夹具口径）；生产适配层在这里把目标图/坐标排进
    /// [`Self::space_moves`]，由宿主在脚本跑完后应用（见 [`PendingSpaceMove`]）。
    fn space_move(&mut self, map: &str, x: i16, y: i16) {
        self.space_moves.push(PendingSpaceMove::Fixed {
            map: map.to_string(),
            x,
            y,
        });
    }

    /// `IPlayerActor.MapRandomMove`（`ActionOfMap`，`ExecutionProcessingSys.cs:2169-2173`）。
    ///
    /// `range` 在 C# 调用点恒为 0（`MapRandomMove(questActionInfo.sParam1, 0)`）⇒ 本仓不入队。
    fn map_random_move(&mut self, map: &str, _range: i32) {
        self.space_moves.push(PendingSpaceMove::Random {
            map: map.to_string(),
        });
    }

    fn send_msg(
        &mut self,
        ident: i32,
        w_param: i32,
        n_param1: i32,
        n_param2: i32,
        n_param3: i32,
        msg: Option<&str>,
    ) {
        self.frames.push(SendMsg {
            ident,
            w_param,
            n_param1,
            n_param2,
            n_param3,
            msg: msg.map(str::to_string),
        });
    }
    fn mn_val(&self, n: usize) -> i32 {
        self.mn_val.get(n).copied().unwrap_or(0)
    }
    fn set_mn_val(&mut self, n: usize, v: i32) {
        if let Some(slot) = self.mn_val.get_mut(n) {
            *slot = v;
        }
    }
    fn mdy_val(&self, n: usize) -> i32 {
        self.mdy_val.get(&n).copied().unwrap_or(0)
    }
    fn mnmval(&self, n: usize) -> i32 {
        self.mnmval.get(&n).copied().unwrap_or(0)
    }
    fn mn_integer(&self, n: usize) -> i32 {
        self.mn_integer.get(n).copied().unwrap_or(0)
    }
    fn ms_string(&self, n: usize) -> String {
        self.ms_string.get(&n).cloned().unwrap_or_default()
    }
    fn global_val(&self, n: usize) -> i32 {
        self.vars.global_val.get(n).copied().unwrap_or(0)
    }
    fn globa_dy_mval(&self, n: usize) -> i32 {
        self.vars.globa_dy_mval.get(n).copied().unwrap_or(0)
    }
    fn global_a_val(&self, n: usize) -> String {
        self.vars.global_a_val.get(n).cloned().unwrap_or_default()
    }
    fn server_int_val(&self, n: usize) -> i32 {
        self.server_int_val.get(n).copied().unwrap_or(0)
    }
    fn server_str_val(&self, n: usize) -> String {
        self.server_str_val.get(n).cloned().unwrap_or_default()
    }
    // ---- `$STR` 槽位写侧（`NormNpc.cs:1532-1587` 的读侧对面）----
    //
    // 复验 Important 2：这些 setter 是脚本 `MOV/INC/DEC/SET` 的唯一落点
    // （`crates/script/src/engine/{actions,mod}.rs`），默认实现为空 ⇒ 200..1799 槽
    // 在生产路径恒 0/""，说词 `<$STR(...)>` 全部展开成 0/空。这里按槽位写进与
    // [`Self::get_variable_text`] 读取的**同一存储**（全局槽在 `vars`，玩家槽在自身字段）。
    fn set_mdy_val(&mut self, n: usize, v: i32) {
        self.mdy_val.insert(n, v);
    }
    fn set_mnmval(&mut self, n: usize, v: i32) {
        self.mnmval.insert(n, v);
    }
    fn set_mn_integer(&mut self, n: usize, v: i32) {
        if let Some(slot) = self.mn_integer.get_mut(n) {
            *slot = v;
        }
    }
    fn set_ms_string(&mut self, n: usize, v: String) {
        self.ms_string.insert(n, v);
    }
    fn set_global_val(&mut self, n: usize, v: i32) {
        if let Some(slot) = self.vars.global_val.get_mut(n) {
            *slot = v;
        }
    }
    fn set_globa_dy_mval(&mut self, n: usize, v: i32) {
        if let Some(slot) = self.vars.globa_dy_mval.get_mut(n) {
            *slot = v;
        }
    }
    fn set_global_a_val(&mut self, n: usize, v: String) {
        if let Some(slot) = self.vars.global_a_val.get_mut(n) {
            *slot = v;
        }
    }
    fn set_server_int_val(&mut self, n: usize, v: i32) {
        if let Some(slot) = self.server_int_val.get_mut(n) {
            *slot = v;
        }
    }
    fn set_server_str_val(&mut self, n: usize, v: String) {
        if let Some(slot) = self.server_str_val.get_mut(n) {
            *slot = v;
        }
    }
    fn set_quest_unit_status(&mut self, index: i32, value: i32) {
        // `SetQuestUnitStatus`（`PlayObject.cs:4084`）：位语义在实现侧。
        self.quest_unit.set(index, value);
    }
    fn set_quest_flag_status(&mut self, flag: i32, value: i32) {
        // `SetQuestFlagStatus`（`PlayObject.cs:3990`）：`nFlag -= 1` + `128 >> n` 位写入。
        self.quest_flag.set(flag, value);
    }
    fn set_quest_unit_open_status(&mut self, index: i32, value: i32) {
        // `SetQuestUnitOpenStatus`（`PlayObject.cs:4037`）：位语义在实现侧。
        self.quest_unit_open.set(index, value);
    }
    /// `ScriptEngine.cs:674` 的 `string.Compare(..., OrdinalIgnoreCase)`：模板名比较
    /// **不区分大小写**（脚本名与模板名大小写不一致时引擎层也必须摘件）。
    fn item_count(&self, name: &str) -> i32 {
        self.items
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, c)| *c)
            .sum()
    }
    /// **A30**：`PlayObject.CheckItemCount`（`PlayObject.cs:5332`）——**只扫佩戴位 `UseItems`**：
    /// oracle 首行 `if (UseItems[i] == null) continue;` ⇒ **空槽跳过、不参与比较**；非空槽按
    /// `GetStdItemName(Index)`（`Index == 0`/未知模板 ⇒ `""`，`GameItemSystem.cs:82`）比较。
    /// 比较用 `eq_ignore_ascii_case`（≡ `OrdinalIgnoreCase` 的前提：物品名只含 ASCII/CJK）。
    fn use_item_name_count(&self, name: &str) -> i32 {
        let mut n = 0;
        for it in &self.use_items {
            // oracle `CheckItemCount`：`UseItems[i] == null ⇒ continue`（**空槽不计数**）。
            let Some(it) = it.as_ref() else {
                continue;
            };
            // `GetStdItemName(Index)`：`Index == 0`/未知模板取空名 ⇒ 空参数只命中
            // 「非空但名解析为空」的槽（oracle 同形）。
            let slot_name = self
                .catalog
                .and_then(|c| c.name(it.index))
                .map_or_else(String::new, str::to_string);
            if slot_name.eq_ignore_ascii_case(name) {
                n += 1;
            }
        }
        n
    }
    fn slave_count(&self) -> i32 {
        self.slaves
    }
    /// `PlayObject.ItemList.Count`（`IsEnoughBag` 的 `< MaxBagItem` 判定，`PlayObject.Base.cs:183`）。
    /// `items` 按**件**计（`give_item` 逐件 push，`(name, n)` 形态只来自显式构造）。
    fn bag_count(&self) -> i32 {
        self.items.iter().map(|(_, c)| *c).sum()
    }
    fn has_worn(&self, location: &str) -> bool {
        self.worn.get(location).copied().unwrap_or(false)
    }
    /// `playerActor.UseItems.Length`（`PlayObject.UseItems = new UserItem[13]`）。
    fn use_items_len(&self) -> i32 {
        i32::try_from(self.use_items.len()).unwrap_or(0)
    }
    /// `playerActor.UseItems.GetUpperBound(0)`（声明在基类 `CharacterObject.cs:89` 的
    /// `UseItems = new UserItem[13]` ⇒ 12）。
    ///
    /// **根因修复（卡 `openmir2-npcplayer-use-items-upper-bound`）**：此前未覆写 ⇒ 继承 trait
    /// 缺省 `-1`（`engine/mod.rs`）⇒ `cond_check_use_item` 的 `nWhere > bound` 恒真 ⇒
    /// `CHECKUSEITEM` 对任何佩戴位恒走 `ScriptConditionError` 恒假 ⇒ 部署件
    /// `[@confirmupgrade]` 恒走 `#elsesay`「手上没拿武器」（run4 n17 分诊，triage 卡
    /// comment `09c813f6`；oracle 关键行：`ConditionProcessingSys.cs:4378`）。
    fn use_items_upper_bound(&self) -> i32 {
        self.use_items_len() - 1
    }
    fn use_item_index(&self, i: i32) -> i32 {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.use_items.get(i))
            .and_then(Option::as_ref)
            .map_or(0, |it| i32::from(it.index))
    }
    /// `UseItems[i].Index = v`（`GotoLableTakeWItem` 的摘除：`Index = 0`，其余字段不动）。
    fn set_use_item_index(&mut self, i: i32, v: i32) {
        let Ok(idx) = usize::try_from(i) else {
            return;
        };
        if let Some(Some(it)) = self.use_items.get_mut(idx) {
            it.index = u16::try_from(v).unwrap_or(0);
        }
    }
    /// `UseItems[i] != null`（`UseItems = new UserItem[13]` 全 null 数组；oracle 直接解引用
    /// 空槽会抛 `NullReferenceException`）。
    fn use_item_slot_present(&self, i: i32) -> bool {
        usize::try_from(i)
            .ok()
            .and_then(|idx| self.use_items.get(idx))
            .is_some_and(Option::is_some)
    }
    /// `UseItems[i].Desc[attr]`（oracle `UserItem.Desc` 是 `byte[14]`）。空槽/越界 ⇒ 0。
    ///
    /// **A27 P1**：此前未覆写 ⇒ 继承 trait 缺省 0 ⇒ `UPGRADEITEM` 的 Desc 增量读不到槽对象。
    fn use_item_desc(&self, i: i32, attr: i32) -> i32 {
        let (Ok(idx), Ok(a)) = (usize::try_from(i), usize::try_from(attr)) else {
            return 0;
        };
        self.use_items
            .get(idx)
            .and_then(Option::as_ref)
            .map_or(0, |it| i32::from(it.desc.get(a).copied().unwrap_or(0)))
    }
    /// `UseItems[i].Desc[attr] = v`（C# `(byte)` 赋值 ⇒ 取低 8 位；引擎侧已钳 255）。
    fn set_use_item_desc(&mut self, i: i32, attr: i32, v: i32) {
        let (Ok(idx), Ok(a)) = (usize::try_from(i), usize::try_from(attr)) else {
            return;
        };
        if let Some(Some(it)) = self.use_items.get_mut(idx) {
            if let Some(cell) = it.desc.get_mut(a) {
                *cell = u8::try_from(v & 0xFF).unwrap_or(0);
            }
        }
    }
    /// `UseItems[i].Dura`（`ushort`）。
    fn use_item_dura(&self, i: i32) -> i32 {
        let Ok(idx) = usize::try_from(i) else {
            return 0;
        };
        self.use_items
            .get(idx)
            .and_then(Option::as_ref)
            .map_or(0, |it| i32::from(it.dura))
    }
    /// `UseItems[i].DuraMax`（`ushort`）。
    fn use_item_dura_max(&self, i: i32) -> i32 {
        let Ok(idx) = usize::try_from(i) else {
            return 0;
        };
        self.use_items
            .get(idx)
            .and_then(Option::as_ref)
            .map_or(0, |it| i32::from(it.dura_max))
    }
    /// `UseItems[i].Dura = v`（C# `UserItem.Dura` 是 `ushort` ⇒ `(ushort)` 取低 16 位）。
    ///
    /// **A31①**：此前未覆写 ⇒ trait 缺省 no-op ⇒ `REPAIRALLITEM` 只把 `DuraMax` 写进
    /// `RM_DURACHANGE` 帧、快照 `Dura` 不变 ⇒ `write_back_player_use_items` 见
    /// `prev == slot` 直接跳过 ⇒ 客户端显示已修、会话/DB 仍旧。
    fn set_use_item_dura(&mut self, i: i32, v: i32) {
        let Ok(idx) = usize::try_from(i) else {
            return;
        };
        if let Some(Some(it)) = self.use_items.get_mut(idx) {
            it.dura = u16::try_from(v & 0xFFFF).unwrap_or(0);
        }
    }
    /// `UseItems[i].DuraMax = v`（C# `ushort` 赋值 ⇒ 取低 16 位；引擎侧已钳 `u16::MAX`）。
    fn set_use_item_dura_max(&mut self, i: i32, v: i32) {
        let Ok(idx) = usize::try_from(i) else {
            return;
        };
        if let Some(Some(it)) = self.use_items.get_mut(idx) {
            it.dura_max = u16::try_from(v & 0xFFFF).unwrap_or(0);
        }
    }
    /// `SystemShare.ItemSystem.GetStdItem(UseItems[i].Index) != null`。
    ///
    /// **A31②**：此前未覆写 ⇒ trait 缺省 `use_item_index(i) > 0` ⇒ 槽 `Index>0` 但 `catalog`
    /// 无该模板时误判"模板存在"；oracle 此支是红字 + **零抽**，Rust 会 3 抽 + 写 `Desc` +
    /// 发 203 + 空名蓝字。覆写 = 槽存在且 `catalog` 查得到该 `Index`（`GetStdItem` 的非 null 面）。
    fn use_item_std_item_present(&self, i: i32) -> bool {
        let Ok(idx) = usize::try_from(i) else {
            return false;
        };
        let Some(it) = self.use_items.get(idx).and_then(Option::as_ref) else {
            return false;
        };
        self.catalog.is_some_and(|c| c.name(it.index).is_some())
    }
    /// `SystemShare.ItemSystem.GetStdItemName(UseItems[i].Index)`。
    fn use_item_std_name(&self, i: i32) -> String {
        let Ok(idx) = usize::try_from(i) else {
            return String::new();
        };
        let Some(it) = self.use_items.get(idx).and_then(Option::as_ref) else {
            return String::new();
        };
        self.catalog
            .and_then(|c| c.name(it.index))
            .map_or_else(String::new, str::to_string)
    }
    /// `playerActor.SendDelItems(UseItems[i])`（`ScriptEngine.cs:755` 等，摘佩戴位前的线上帧）。
    ///
    /// **A27-2**：摘下前的快照入 `del_use_items`（本函数在 `set_use_item_index(i, 0)` **之前**
    /// 被引擎调用 ⇒ 此刻 `Index` 仍有效）。宿主写回后逐件直发 `SM_DELITEM(202)`；
    /// 持久化面不受影响（`UseItems` 槽在写回后落 `hum_items`）。
    fn send_del_use_item(&mut self, i: i32) {
        if let Ok(idx) = usize::try_from(i) {
            if let Some(Some(it)) = self.use_items.get(idx) {
                self.del_use_items.push(it.clone());
            }
        }
    }
    /// **A27-3**：`SendUpdateItem(UseItems[i])`（引擎在改完 `Desc`/`DuraMax` 之后调用）⇒
    /// 快照成品入 `update_use_items`；宿主写回后直发 `SM_UPDATEITEM(203)`。
    fn send_update_item(&mut self, i: i32) {
        if let Ok(idx) = usize::try_from(i) {
            if let Some(Some(it)) = self.use_items.get(idx) {
                self.update_use_items.push(it.clone());
            }
        }
    }
    /// `GotoLableGiveItem` 的入包支：`ItemList.Add(userItem)`——**每件一个 `UserItem`**
    /// （`ItemList.Count` 按件增长，`IsEnoughBag` 的判定依赖它）。
    fn give_item(&mut self, name: &str, count: i32) {
        for _ in 0..count.max(0) {
            self.items.push((name.to_string(), 1));
        }
    }
    /// `GotoLableGiveItem` 的满包支：`CopyToUserItemFromName` + `DropItemDown`，**不进背包**。
    /// 记录件名，由宿主写回阶段补齐 `MakeIndex` 计数与掉落路径（见字段注释）。
    fn drop_item_on_full_bag(&mut self, name: &str) {
        self.full_bag_drops.push(name.to_string());
    }
    /// `GotoLableTakeItem`（`ScriptEngine.cs:653-683`）的摘件：按名从**尾往前**摘，最多 `count` 件。
    /// 名比较 `OrdinalIgnoreCase`（`:669`）。
    fn remove_item(&mut self, name: &str, count: i32) -> i32 {
        let mut removed = 0;
        let mut i = self.items.len();
        while i > 0 && removed < count {
            i -= 1;
            if self.items[i].0.eq_ignore_ascii_case(name) {
                let take = self.items[i].1.min(count - removed);
                self.items[i].1 -= take;
                removed += take;
                if self.items[i].1 == 0 {
                    self.items.remove(i);
                }
            }
        }
        removed
    }

    // ---- 婚姻/师徒面（卡 `openmir2-marry-pose`；逐条对应 oracle 的 `PlayObject` 字段）----
    /// `playerActor.Gender`（`PlayObject.cs:26`；宿主从 `GmSession.gender` 灌入，值直通 0/1）。
    fn gender(&self) -> i32 {
        self.gender
    }
    /// `playerActor.DearName`（`ConditionOfCheckMarry`/`ActionOfMarry` 的门）。
    fn dear_name(&self) -> String {
        self.dear_name.clone()
    }
    /// `playerActor.MasterName`。
    fn master_name(&self) -> String {
        self.master_name.clone()
    }
    /// `playerActor.IsMaster`。
    fn is_master(&self) -> bool {
        self.is_master
    }
    /// `playerActor.DearName = v`（同一次脚本内的后续读点看本字段；脚本尾宿主写回
    /// `GmSession.dear_name` ⇒ 存档/登录展示名同源）。
    fn set_dear_name(&mut self, v: &str) {
        self.dear_name = v.to_string();
    }
    fn is_start_marry(&self) -> bool {
        self.is_start_marry
    }
    fn set_is_start_marry(&mut self, v: bool) {
        self.is_start_marry = v;
    }
    fn is_start_un_marry(&self) -> bool {
        self.is_start_un_marry
    }
    fn set_is_start_un_marry(&mut self, v: bool) {
        self.is_start_un_marry = v;
    }
    /// `playerActor.MarryCount++`（C# `byte`，unchecked 回绕）。
    fn inc_marry_count(&mut self) {
        self.marry_count = self.marry_count.wrapping_add(1);
    }
    /// `playerActor.GetPoseCreate()`：宿主入口快照（含 `is_mutual` 与对方 `DearName`），
    /// `None` = oracle `null`。
    fn pose(&self) -> Option<PoseInfo> {
        self.pose_host.as_ref().map(|p| p.info.clone())
    }
    fn pose_actor_id(&self) -> i32 {
        self.pose_host.as_ref().map_or(0, |p| p.actor_id)
    }
    fn pose_dear_name(&self) -> String {
        self.pose_host
            .as_ref()
            .map_or_else(String::new, |p| p.info.dear_name.clone())
    }
    /// `poseHuman.DearName = v`：快照内同步（本次脚本后续读点）+ 入效应队列（脚本尾写回对方会话）。
    fn set_pose_dear_name(&mut self, v: &str) {
        if let Some(p) = self.pose_host.as_mut() {
            p.info.dear_name = v.to_string();
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::SetDearName(v.to_string()),
            });
        }
    }
    fn pose_is_start_marry(&self) -> bool {
        self.pose_host.as_ref().is_some_and(|p| p.is_start_marry)
    }
    fn set_pose_is_start_marry(&mut self, v: bool) {
        if let Some(p) = self.pose_host.as_mut() {
            p.is_start_marry = v;
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::SetIsStartMarry(v),
            });
        }
    }
    fn pose_is_start_un_marry(&self) -> bool {
        self.pose_host.as_ref().is_some_and(|p| p.is_start_un_marry)
    }
    fn set_pose_is_start_un_marry(&mut self, v: bool) {
        if let Some(p) = self.pose_host.as_mut() {
            p.is_start_un_marry = v;
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::SetIsStartUnMarry(v),
            });
        }
    }
    /// `poseHuman.MarryCount++`（入队；脚本内无读点，不需要快照字段）。
    fn inc_pose_marry_count(&mut self) {
        if let Some(p) = self.pose_host.as_ref() {
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::IncMarryCount,
            });
        }
    }
    /// `poseHuman.RefShowName()`：对方展示名重算 + 同屏 `SM_USERNAME(42)`（脚本尾排水）。
    fn pose_ref_show_name(&mut self) {
        if let Some(p) = self.pose_host.as_ref() {
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::RefShowName,
            });
        }
    }
    /// `normNpc.GotoLable(poseHuman, label, false)`：对方会话用**同一**商人脚本跑该标签
    /// （脚本尾按动作序执行；执行点差异见卡面 `pose-label 执行点`）。
    fn pose_goto_label(&mut self, label: &str) {
        if let Some(p) = self.pose_host.as_ref() {
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::GotoLabel(label.to_string()),
            });
        }
    }
    /// `playerActor.DearHuman = poseHuman`（`ExecutionProcessingSys.cs:3309`）。
    fn bind_dear_human(&mut self) {
        if let Some(p) = self.pose_host.as_ref() {
            self.marry_effects.push(MarryEffect {
                target_chr: self.chr_name.clone(),
                target_id: self.actor_id,
                op: MarryOp::BindDearHuman {
                    counterpart_chr: p.info.chr_name.clone(),
                    counterpart_id: p.actor_id,
                },
            });
        }
    }
    /// `poseHuman.DearHuman = playerActor`（`ExecutionProcessingSys.cs:3311`）。
    fn bind_pose_dear_human(&mut self) {
        if let Some(p) = self.pose_host.as_ref() {
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::BindDearHuman {
                    counterpart_chr: self.chr_name.clone(),
                    counterpart_id: self.actor_id,
                },
            });
        }
    }
    /// `playerActor.RefShowName()`（`BaseObject.Base.cs:1174-1177`）。
    fn ref_show_name(&mut self) {
        self.marry_effects.push(MarryEffect {
            target_chr: self.chr_name.clone(),
            target_id: self.actor_id,
            op: MarryOp::RefShowName,
        });
    }
    /// `ActionOfUnMarry` FORCE 支的 `poseHuman = GetPlayObject(DearName)`
    /// （`ExecutionProcessingSys.cs:3663-3671`）：对方**在线**时清其 `DearName`、
    /// `MarryCount++`、`RefShowName()`。离线 ⇒ 无动作（oracle 的 `UnMarry.txt` 追加整段
    /// 被注释）；应用阶段按名解析 ⇒ 这里无条件入队，解析不到即丢弃。
    fn clear_force_un_marry_dear(&mut self) {
        if self.dear_name.is_empty() {
            return;
        }
        let dear = self.dear_name.clone();
        for op in [
            MarryOp::SetDearName(String::new()),
            MarryOp::IncMarryCount,
            MarryOp::RefShowName,
        ] {
            self.marry_effects.push(MarryEffect {
                target_chr: dear.clone(),
                target_id: 0,
                op,
            });
        }
    }

    // ---- B3b 师徒脚本 4 动作（ExecutionProcessingSys.cs:3147-3160/3334-3414/4328-4421/5334-5338）----
    fn is_start_master(&self) -> bool {
        self.is_start_master
    }
    fn set_is_start_master(&mut self, v: bool) {
        self.is_start_master = v;
    }
    fn is_start_un_master(&self) -> bool {
        self.is_start_un_master
    }
    fn set_is_start_un_master(&mut self, v: bool) {
        self.is_start_un_master = v;
    }
    fn my_pose_base_object(&self) -> i32 {
        self.pose_base_object
    }
    fn set_my_pose_base_object(&mut self, v: i32) {
        self.pose_base_object = v;
    }
    /// `playerActor.MasterName = v`：本地同步（同脚本后续读点）+ self 效应（写会话/世界表）。
    fn set_master_name(&mut self, v: &str) {
        self.master_name = v.to_string();
        self.marry_effects.push(MarryEffect {
            target_chr: self.chr_name.clone(),
            target_id: self.actor_id,
            op: MarryOp::SetMasterName(v.to_string()),
        });
    }
    /// `playerActor.IsMaster = v`：本地同步 + self 效应（写会话/世界表）。
    fn set_is_master(&mut self, v: bool) {
        self.is_master = v;
        self.marry_effects.push(MarryEffect {
            target_chr: self.chr_name.clone(),
            target_id: self.actor_id,
            op: MarryOp::SetIsMaster(v),
        });
    }
    fn pose_is_start_master(&self) -> bool {
        self.pose_host.as_ref().is_some_and(|p| p.is_start_master)
    }
    fn set_pose_is_start_master(&mut self, v: bool) {
        if let Some(p) = self.pose_host.as_mut() {
            p.is_start_master = v;
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::SetIsStartMaster(v),
            });
        }
    }
    fn pose_is_start_un_master(&self) -> bool {
        self.pose_host
            .as_ref()
            .is_some_and(|p| p.is_start_un_master)
    }
    fn set_pose_is_start_un_master(&mut self, v: bool) {
        if let Some(p) = self.pose_host.as_mut() {
            p.is_start_un_master = v;
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::SetIsStartUnMaster(v),
            });
        }
    }
    fn pose_base_object(&self) -> i32 {
        self.pose_host.as_ref().map_or(0, |p| p.pose_base_object)
    }
    fn set_pose_base_object(&mut self, v: i32) {
        if let Some(p) = self.pose_host.as_mut() {
            p.pose_base_object = v;
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::SetPoseBaseObject(v),
            });
        }
    }
    fn set_pose_master_name(&mut self, v: &str) {
        if let Some(p) = self.pose_host.as_mut() {
            p.info.master_name = v.to_string();
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::SetMasterName(v.to_string()),
            });
        }
    }
    fn set_pose_is_master(&mut self, v: bool) {
        if let Some(p) = self.pose_host.as_mut() {
            p.info.is_master = v;
            self.marry_effects.push(MarryEffect {
                target_chr: p.info.chr_name.clone(),
                target_id: p.actor_id,
                op: MarryOp::SetIsMaster(v),
            });
        }
    }
    /// `playerActor.MasterList.Add(poseHuman)`：目标 = self（师父），学生 id 取 pose 快照。
    fn add_pose_to_master_list(&mut self) {
        if let Some(p) = self.pose_host.as_ref() {
            self.marry_effects.push(MarryEffect {
                target_chr: self.chr_name.clone(),
                target_id: self.actor_id,
                op: MarryOp::AddMasterListStudent {
                    student_id: p.actor_id,
                },
            });
        }
    }
    /// `ActionOfUnMaster` FORCE 支：`WorldEngine.GetPlayObject(player.MasterName)`；这里按当前
    /// `master_name` 入队，应用阶段在线解析（离线不建会话、不置 refresh、不写 UnForceMasterList）。
    fn clear_force_un_master_target(&mut self) {
        if self.master_name.is_empty() {
            return;
        }
        self.marry_effects.push(MarryEffect {
            target_chr: self.master_name.clone(),
            target_id: 0,
            op: MarryOp::ForceClearMasterName(self.master_name.clone()),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_script::{QuestActionInfo, SayingProcedure, SayingRecord};

    fn script_with(label: &str, say: &str) -> ScriptInfo {
        ScriptInfo {
            is_quest: false,
            quest_info: Default::default(),
            record_list: vec![SayingRecord {
                s_label: label.to_string(),
                procedure_list: vec![SayingProcedure {
                    condition_list: Vec::new(),
                    action_list: Vec::new(),
                    else_action_list: Vec::new(),
                    s_say_msg: say.to_string(),
                    s_else_say_msg: String::new(),
                }],
                bo_ext_jmp: false,
            }],
            quest_count: 0,
        }
    }

    /// **A30 牙 `use_item_name_count_skips_empty_slots`**：`CheckItemCount`（`PlayObject.cs:5332`）
    /// 首行 `UseItems[i] == null ⇒ continue`——**空槽不计数**；只有 `Some(Index=0)`（非空但
    /// `GetStdItemName` 解析为空）才会被空参数命中。
    ///
    /// 变异：把 `None` 分支改回"用 `use_item_std_name`（空槽返回 `""`）比空名" ⇒ 本牙第 1/3 条红。
    #[test]
    fn use_item_name_count_skips_empty_slots() {
        let mut catalog = crate::ability::StdItemCatalog::new();
        catalog.insert(
            1,
            mir2_data::StdItem {
                name: "木剑".to_string(),
                ..mir2_data::StdItem::default()
            },
        );
        let mut rng = |_v: i32| 0;
        let mut p = NpcPlayer::empty(&mut rng);
        p.catalog = Some(&catalog);
        let empty_named = |idx: i32, index: u16| crate::bag::BagItem {
            make_index: idx,
            index,
            dura: 0,
            dura_max: 0,
            desc: [0; 14],
        };

        // 空名 + 空槽 + 一个 `Some(Index=0)` ⇒ 恰好 1（空槽跳过；该槽名解析为 ""）。
        p.use_items[1] = Some(empty_named(1, 0));
        assert_eq!(
            p.use_item_name_count(""),
            1,
            "空槽不得计数；只有 Some(Index=0) 计 1"
        );

        // 全空槽 + 空名 ⇒ 0（变异点：数了空槽就是 12）。
        p.use_items.fill(None);
        assert_eq!(p.use_item_name_count(""), 0, "空槽一律不计数");

        // 非空槽（有名模板）+ 空名 ⇒ 0（名字非空、不命中）。
        p.use_items[3] = Some(empty_named(3, 1));
        assert_eq!(p.use_item_name_count(""), 0, "有名槽不命中空参数");

        // 名字型按模板名计 1。
        assert_eq!(p.use_item_name_count("木剑"), 1);
    }

    fn host_with(defs: Vec<NpcDef>) -> NpcHost {
        NpcHost {
            envir_root: PathBuf::new(),
            defs: defs.into_iter().map(std::rc::Rc::new).collect(),
            failures: Vec::new(),
            goto_count_limit: 40,
        }
    }

    fn def(chr_name: &str, label: &str, say: &str) -> NpcDef {
        NpcDef {
            chr_name: chr_name.to_string(),
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
            scripts: vec![script_with(label, say)],
            loaded: true,
            actor_id: 1,
        }
    }

    fn no_rng() -> impl FnMut(i32) -> i32 {
        |_v| 0
    }

    /// `GotoLableSendMerChantSayMsg` 的行格式：`ChrName + '/' + sMsg`（`ScriptEngine.cs:991/996`）。
    ///
    /// **F-2 订正**：本用例只锁**GBK 原文**；线上尾是它的 EDCode 编码
    /// （`edcode::encode`），由 `smframe::tests::sm_merchantsay_header_and_tail` 锁。
    #[test]
    fn merchant_say_text_and_gbk_bytes() {
        assert_eq!(merchant_say_text("QManage", "欢迎"), "QManage/欢迎");
        // ASCII 段在 GBK 下逐字节不变；中文按 GBK 双字节编。
        let gbk = merchant_say_gbk("QManage", "hi");
        assert_eq!(gbk, b"QManage/hi");
        let cn = merchant_say_gbk("QManage", "欢迎");
        assert_eq!(&cn[..8], b"QManage/");
        assert_eq!(&cn[8..], &[0xBB, 0xB6, 0xD3, 0xAD], "「欢迎」的 GBK 字节");
        // 明确不是线上字节：线上尾 = edcode::encode(gbk)（6-bit 变换会改变字节）。
        assert_ne!(
            mir2_protocol::edcode::encode(&cn),
            cn,
            "线上尾不是裸 GBK（EDCode 会变换）"
        );
    }

    /// `@Login` 经 `QManage` 产出说词，前缀 = NPC 名（`PlayObject.cs:1440` + `ScriptEngine.cs:991`）。
    #[test]
    fn run_login_emits_say_with_chrname_prefix() {
        let host = host_with(vec![def("QManage", "@Login", "登录脚本运行成功")]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "hero".to_string();
        let says = host.run_login(&mut player).expect("QManage 必须可解析");
        assert_eq!(says.len(), 1);
        assert_eq!(says[0].npc_name, "QManage");
        assert_eq!(says[0].raw_msg, "登录脚本运行成功");
        assert_eq!(says[0].text, "QManage/登录脚本运行成功");
        assert!(!says[0].priority, "`@Login` 走 SendMsg（非优先）");
        // 引擎把 LastNpc 指向该 NPC（`ScriptEngine.GotoLable` 的 `SetLastNpc`）。
        assert_eq!(player.last_npc, 0, "隐藏 NPC ActorId 恒 0");
    }

    /// **卡 A29**：未实现动作（`UPGRADEITEM` = 212；C# 已注册、Rust 未实现）⇒
    /// `script_action_errors` +1 且打出 1 条限速 WRN（`--nocapture` 可见原文）。
    #[test]
    fn unimplemented_action_is_counted_and_warned_once() {
        let _c = crate::perf_counters::test_zone_counters_scope();
        assert!(
            mir2_script::engine::dispatch::execution_registered(209),
            "前置：209（CLEARNEEDITEMS）在 C# 注册表内"
        );
        assert!(
            !mir2_script::engine::dispatch::execution_implemented(209),
            "前置：209 在 Rust 侧仍未实现（A27 P1 明确不动 209/210/19）"
        );
        let mut d = def("QManage", "@A29Once", "说词");
        d.scripts[0].record_list[0].procedure_list[0].action_list = vec![QuestActionInfo {
            n_cmd_code: 209,
            ..Default::default()
        }];
        let host = host_with(vec![d]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "hero".to_string();
        let _ = host.goto_label("QManage", &mut player, "@A29Once", false);
        assert_eq!(
            crate::perf_counters::script_action_errors(),
            1,
            "未实现动作必须计数（以前 errors 被丢弃 ⇒ 0）"
        );
        assert_eq!(
            crate::perf_counters::script_action_error_wrns(),
            1,
            "首次触发必须打出 1 条限速 WRN"
        );
    }

    /// **卡 A29 负例**：已实现动作（`GIVE` = 3）⇒ `script_action_errors` 不增。
    #[test]
    fn implemented_action_does_not_count_as_script_action_error() {
        let _c = crate::perf_counters::test_zone_counters_scope();
        assert!(mir2_script::engine::dispatch::execution_implemented(3));
        let mut d = def("QManage", "@A29Give", "说词");
        d.scripts[0].record_list[0].procedure_list[0].action_list = vec![QuestActionInfo {
            n_cmd_code: 3,
            s_param1: "金币".to_string(),
            n_param1: 1,
            ..Default::default()
        }];
        let host = host_with(vec![d]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "hero".to_string();
        let _ = host.goto_label("QManage", &mut player, "@A29Give", false);
        assert_eq!(
            crate::perf_counters::script_action_errors(),
            0,
            "已实现动作不得计入未实现动作错误"
        );
    }

    /// **A27 P1 对 A29 的回归牙**：同一 `label` 用 **212**（`UPGRADEITEM`）——
    /// 实现**前**该夹具计数 `+1`（旧 `unimplemented_action_is_counted_and_warned_once`
    /// 即以 212 为例）；P1 把 212 放进 `IMPLEMENTED_EXECUTIONS` 后，同一夹具必须 **`+0`**。
    #[test]
    fn implemented_upgrade_item_212_no_longer_counts() {
        let _c = crate::perf_counters::test_zone_counters_scope();
        assert!(
            mir2_script::engine::dispatch::execution_implemented(212),
            "前置：A27 P1 后 212 必须已实现"
        );
        let mut d = def("QManage", "@A29P1", "说词");
        d.scripts[0].record_list[0].procedure_list[0].action_list = vec![QuestActionInfo {
            n_cmd_code: 212,
            ..Default::default()
        }];
        let host = host_with(vec![d]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "hero".to_string();
        let _ = host.goto_label("QManage", &mut player, "@A29P1", false);
        assert_eq!(
            crate::perf_counters::script_action_errors(),
            0,
            "212 已实现 ⇒ 不得再计入未实现动作错误（实现前为 +1）"
        );
        assert_eq!(crate::perf_counters::script_action_error_wrns(), 0);
    }

    /// **卡 A29 限速**：同一 `label+动作` 连触发 5 次 ⇒ 计数 5、WRN 仍只有 1 条。
    #[test]
    fn repeated_unimplemented_action_counts_five_but_warns_once() {
        let _c = crate::perf_counters::test_zone_counters_scope();
        let mut d = def("QManage", "@A29Rate", "说词");
        d.scripts[0].record_list[0].procedure_list[0].action_list = vec![QuestActionInfo {
            n_cmd_code: 209,
            ..Default::default()
        }];
        let host = host_with(vec![d]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "hero".to_string();
        for _ in 0..5 {
            let _ = host.goto_label("QManage", &mut player, "@A29Rate", false);
        }
        assert_eq!(
            crate::perf_counters::script_action_errors(),
            5,
            "每次触发都计数"
        );
        assert_eq!(
            crate::perf_counters::script_action_error_wrns(),
            1,
            "同一 label+动作每分钟最多 1 条 WRN"
        );
    }

    /// `@StdModeFunc<N>` 经 `UseStdModeFunItem`（`PlayObject.Base.cs:1072`）。
    #[test]
    fn run_std_mode_func_uses_numeric_label() {
        let host = host_with(vec![def("QFunction", "@StdModeFunc7", "功能脚本")]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        let says = host
            .run_std_mode_func(7, &mut player)
            .expect("QFunction 必须可解析");
        assert_eq!(says.len(), 1);
        assert_eq!(says[0].text, "QFunction/功能脚本");
        // 未定义的 AniCount ⇒ 该 label 不存在 ⇒ 无说词（oracle 找不到 record 直接 return）。
        let mut rng2 = no_rng();
        let mut p2 = NpcPlayer::empty(&mut rng2);
        assert!(host.run_std_mode_func(9, &mut p2).unwrap().is_empty());
    }

    /// `send_msg` 实参保序（第②片据此进入 `MsgQueue` 并按出队序落帧）。
    #[test]
    fn send_msg_args_are_recorded_in_order() {
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.send_msg(44, 1, 2, 3, 4, Some("x"));
        player.send_msg(45, 0, 0, 0, 0, None);
        assert_eq!(player.frames.len(), 2);
        assert_eq!(player.frames[0].ident, 44);
        assert_eq!(player.frames[0].msg.as_deref(), Some("x"));
        assert_eq!(player.frames[1].ident, 45);
    }

    /// 从磁盘装载隐藏 NPC（`NormNpc.LoadNPCScript` 的文件名口径）并运行 `@Login`。
    #[test]
    fn loads_from_disk_and_runs_login() {
        let root = std::env::temp_dir().join(format!("gs-npc-{}", std::process::id()));
        let dir = root.join("Envir").join("MapQuest_def");
        std::fs::create_dir_all(&dir).unwrap();
        // 脚本语法：`[@Login]` 段 + `#say` 行（parser 会把 say 文本收进 s_say_msg）。
        std::fs::write(
            dir.join("QManage.txt"),
            "[@Login]\r\n#say\r\nhello from QManage\r\n",
        )
        .unwrap();
        let record = QuestNpcRecord {
            map_name: "0".to_string(),
            curr_x: 0,
            curr_y: 0,
            chr_name: "QManage".to_string(),
            npc_flag: 0,
            appr: 0,
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
        };
        let mut rng = no_rng();
        let mut rename = move |_min: i32, _max: i32| 1;
        let host = NpcHost::load(&root.join("Envir"), &[record], &[], 40, &mut rename)
            .expect("脚本装载中止");
        assert!(host.failures.is_empty(), "{:?}", host.failures);
        assert_eq!(host.defs.len(), 1);
        assert!(host.defs[0].loaded, "QManage.txt 必须被解析");
        let mut player = NpcPlayer::empty(&mut rng);
        let says = host.run_login(&mut player).expect("QManage 可解析");
        assert!(
            says.iter().any(|s| s.text.contains("hello from QManage")),
            "说词应含脚本文本：{:?}",
            says
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// 缺脚本文件 ⇒ `loaded=false` 且**不报错**（oracle `File.Exists` 早退），`@Login` 无说词。
    #[test]
    fn missing_script_is_not_an_error() {
        let root = std::env::temp_dir().join(format!("gs-npc-miss-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Envir")).unwrap();
        let record = QuestNpcRecord {
            map_name: "0".to_string(),
            curr_x: 0,
            curr_y: 0,
            chr_name: "QManage".to_string(),
            npc_flag: 0,
            appr: 0,
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
        };
        let mut rename = move |_min: i32, _max: i32| 1;
        let host = NpcHost::load(&root.join("Envir"), &[record], &[], 40, &mut rename)
            .expect("脚本装载中止");
        assert!(host.failures.is_empty());
        assert!(!host.defs[0].loaded);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        assert!(host.run_login(&mut player).unwrap().is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    /// **中止范围（卡 `openmir2-quests-parity` §10.7 ①）**：坏脚本**之前**的 good 留在
    /// `NpcLoadAbort.partial` 里，坏脚本**之后**的 good 不得装载；失败脚本身份随 `Err` 返回。
    ///
    /// 红检：把 [`NpcHost::load`] 的致命分支改回「记录后继续」⇒ 本用例拿不到 `Err` ⇒ 必红。
    #[test]
    fn load_abort_keeps_loaded_prefix() {
        let root = std::env::temp_dir().join(format!("gs-npc-abort-{}", std::process::id()));
        let dir = root.join("Envir").join("AbortScope");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("good_a.txt"), "[@main]\n#SAY\nok a\n").unwrap();
        // `SET [5] " "`：oracle `CaptureString` 在 `i == len` 越界（§10.3 事实②）⇒ 解析期中止。
        std::fs::write(dir.join("bad.txt"), "[@main]\n#ACT\nSET [5] \" \"\n").unwrap();
        std::fs::write(dir.join("good_b.txt"), "[@main]\n#SAY\nok b\n").unwrap();
        let rec = |name: &str| QuestNpcRecord {
            map_name: "0".to_string(),
            curr_x: 0,
            curr_y: 0,
            chr_name: name.to_string(),
            npc_flag: 0,
            appr: 0,
            file_path: "AbortScope".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
        };
        let records = vec![rec("good_a"), rec("bad"), rec("good_b")];
        let mut rename = move |_min: i32, _max: i32| 1;
        let err = NpcHost::load(&root.join("Envir"), &records, &[], 40, &mut rename)
            .expect_err("坏脚本必须让整批中止");
        assert_eq!(err.failing.chr_name, "bad", "失败脚本身份必须是 bad");
        assert!(
            err.failing.reason.contains("IndexOutOfRangeException"),
            "失败原因必须是解析器越界：{}",
            err.failing.reason
        );
        let names: Vec<&str> = err
            .partial
            .defs
            .iter()
            .map(|d| d.chr_name.as_str())
            .collect();
        assert_eq!(names, ["good_a"], "前缀集合必须只含坏脚本之前的 good");
        std::fs::remove_dir_all(&root).ok();
    }

    /// **牙齿**：说词行必须带 `ChrName + '/'` 前缀（去掉前缀 ⇒ 本用例必红）。
    #[test]
    fn say_text_must_carry_chrname_prefix() {
        let host = host_with(vec![def("QManage", "@Login", "x")]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        let says = host.run_login(&mut player).unwrap();
        assert!(says[0].text.starts_with("QManage/"));
        assert_ne!(says[0].text, says[0].raw_msg, "前缀不能被吞");
    }

    fn say(m: &str, priority: bool) -> SayMsg {
        SayMsg {
            npc_name: "QManage".to_string(),
            raw_msg: m.to_string(),
            text: merchant_say_text("QManage", m),
            priority,
            npc_actor_id: 1,
        }
    }

    /// **M3⑥-实现 3 第②片 + 卡 `openmir2-frame-drain-order-audit`**：oracle `MsgQueue` 出队序——
    /// `SendPriorityMsg(..., High)` 的入队优先级 = 0（`BaseObject.Message.cs:30` 的 `MsgQueue.Enqueue`），`SendMsg` 的 =
    /// `(byte)RM_MERCHANTSAY = 1`（`:181`）⇒ **High 组先出、SendMsg 组后出**。
    ///
    /// 组**内**不是入队序：整批按入队序灌 .NET 8 四叉堆后出队（`[a,b,c,d]` ⇒ 堆出队
    /// `[b,d,c,a]`）。旧期望 `[b,d,a,c]` 是「两个组各自保持入队序」的稳定分组产物——那正是本卡
    /// 修掉的退化：堆里混着另一优先级的元素时，同优先级元素的相对序**会**被 sift 改变
    /// （`[a(1),b(0),c(1),d(0)]` 的堆布局见 `msgqueue.rs` 的 dotnet 实跑用例）。
    ///
    /// 红检：把 `dequeue_order` 改回「priority 组 ++ 非 priority 组」⇒ 得 `[b,d,a,c]`，断言红。
    #[test]
    fn dequeue_order_puts_priority_high_first() {
        let says = vec![
            say("a", false),
            say("b", true),
            say("c", false),
            say("d", true),
        ];
        let order: Vec<&str> = dequeue_order(&says)
            .iter()
            .map(|s| s.raw_msg.as_str())
            .collect();
        assert_eq!(
            order,
            vec!["b", "d", "c", "a"],
            "High(0) 组先、SendMsg(1) 组后"
        );
    }

    /// **卡 `openmir2-frame-drain-order-audit` 判据**：同优先级（同组）多条出队是 .NET 8 四叉堆序
    /// ——3 条 `[0,2,1]`、4 条 `[0,3,2,1]`（dotnet 实跑）。NPC 一段对白连续 3/4 条 `SendMsg`
    /// 是部署常态（`QManage`/`Market_Def` 脚本逐行说词），稳定分组会退化成入队序。
    ///
    /// 牙（改坏必红）：`dequeue_order` 改回稳定分组 ⇒ `[0,1,2]`/`[0,1,2,3]`，断言红。
    #[test]
    fn dequeue_order_same_priority_follows_four_ary_heap() {
        for (n, want) in [
            (3usize, vec!["s0", "s2", "s1"]),
            (4, vec!["s0", "s3", "s2", "s1"]),
        ] {
            let says: Vec<SayMsg> = (0..n).map(|i| say(&format!("s{i}"), false)).collect();
            let order: Vec<&str> = dequeue_order(&says)
                .iter()
                .map(|s| s.raw_msg.as_str())
                .collect();
            assert_eq!(order, want, "n={n}：同优先级出队序必须是四叉堆序");
        }
    }

    /// `has_manage_npc`/`has_function_npc` = oracle `SystemShare.ManageNPC/FunctionNPC != null`
    /// 的宿主等价物：**未装载**（`loaded=false`，脚本文件缺）不算 `!= null`。
    ///
    /// 红检：把 `has_manage_npc` 的 `loaded` 守卫删掉（只看 `find`）⇒ 本用例必红。
    #[test]
    fn manage_and_function_npc_gates_require_loaded() {
        let mut qm = def("QManage", "@Login", "x");
        qm.loaded = false;
        let host = host_with(vec![qm, def("QFunction", "@StdModeFunc7", "y")]);
        assert!(!host.has_manage_npc(), "QManage 未装载 ⇒ ManageNPC == null");
        assert!(
            host.has_function_npc(),
            "QFunction 已装载 ⇒ FunctionNPC != null"
        );
    }

    /// **F-1 返工**（reviewer-5 `b164fa48`）：`NpcPlayer` 的三组任务位图必须走 oracle **位语义**
    /// （`nFlag -= 1` + `128 >> n`，MSB-first），并复用本仓已合入的
    /// `crates/script::engine::quest_state::QuestBitmap`（真身向量 `tests/parity/m3/quest-state-probe`）。
    ///
    /// 红检：把 `set_quest_flag_status` 改回 `quest_flag[index] = value`（去掉位运算）⇒ 本用例必红。
    #[test]
    fn quest_flag_and_unit_use_oracle_bit_semantics() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        // flag 8 ⇒ nFlag=7 ⇒ 字节 0、位 `128>>7 = 1`（`PlayObject.cs:3990`）。
        p.set_quest_flag_status(8, 1);
        assert_eq!(p.quest_flag_status(8), 1);
        assert_eq!(
            p.quest_flag.as_bytes()[0],
            0x01,
            "flag 8 落在字节 0 的最低位"
        );
        p.set_quest_flag_status(8, 0);
        assert_eq!(p.quest_flag_status(8), 0);
        // `nFlag < 0` / 越界 ⇒ no-op / 返回 0（oracle `quest_state.rs` 顶部表）。
        p.set_quest_flag_status(0, 1);
        p.set_quest_flag_status(-1, 1);
        assert_eq!(p.quest_flag_status(0), 0);
        assert_eq!(p.quest_flag_status(-1), 0);
        // `QuestUnit` / `QuestUnitOpen` 与 `QuestFlag` 同形（reviewer 点名的 `quest_unit_status` 恒 0 缺口）。
        p.set_quest_unit_status(8, 1);
        p.set_quest_unit_open_status(8, 1);
        assert_eq!(p.quest_unit_status(8), 1);
        assert_eq!(p.quest_unit_open_status(8), 1);
        assert_eq!(p.quest_unit.as_bytes()[0], 0x01);
        assert_eq!(p.quest_unit_open.as_bytes()[0], 0x01);
    }

    /// **PL-2 / P31**：`ScriptPlayer::set_auto_get_exp`（oracle `ExecutionProcessingSys.cs:2707-2710`）
    /// 写四字段；`None` 地图形参 = `AutoGetExpEnvir null`。
    #[test]
    fn npc_player_set_auto_get_exp_writes_four_fields() {
        let mut rng = |_v: i32| 0;
        let mut p = NpcPlayer::empty(&mut rng);
        // ctor 缺省（`PlayObject.cs:1009-1012`）。
        assert_eq!(p.auto_get_exp_time, 0);
        assert_eq!(p.auto_get_exp_point, 0);
        assert!(p.auto_get_exp_envir.is_none());
        assert!(!p.auto_get_exp_in_safe_zone);
        p.set_auto_get_exp(true, None, 1_400_000, 1);
        assert_eq!(
            (
                p.auto_get_exp_in_safe_zone,
                p.auto_get_exp_envir.clone(),
                p.auto_get_exp_time,
                p.auto_get_exp_point
            ),
            (true, None, 1_400_000, 1)
        );
        p.set_auto_get_exp(false, Some("A"), 5_000, 20);
        assert_eq!(
            (
                p.auto_get_exp_in_safe_zone,
                p.auto_get_exp_envir.clone(),
                p.auto_get_exp_time,
                p.auto_get_exp_point
            ),
            (false, Some("A".to_string()), 5_000, 20)
        );
    }

    /// **A-10 / T-86**：`ScriptPlayer::set_offline`（oracle `ExecutionProcessingSys.cs:2723-2728`
    /// 的 `ActionOfOffLine`）写 AutoGetExp 四字段 + `OffLineFlag` + `KickOffLineTick`；
    /// `AutoGetExpInSafeZone` **恒 true**（oracle 硬写 true，不读入参）。
    ///
    /// 牙：删掉 `NpcPlayer` 的 `set_offline` 覆写（回落 trait 空默认）⇒ 本用例红。
    #[test]
    fn npc_player_set_offline_writes_six_fields() {
        let mut rng = |_v: i32| 0;
        let mut p = NpcPlayer::empty(&mut rng);
        // ctor 缺省（`PlayObject.cs:302/306/1009-1012`）。
        assert!(!p.off_line_flag);
        assert_eq!(p.kick_off_line_tick, 0);
        assert!(!p.auto_get_exp_in_safe_zone);
        assert!(p.envir_map_name().is_none(), "未进图 ⇒ Envir == null");
        assert_eq!(p.tick_count(), 0, "tick 未注入 ⇒ 0");
        p.set_offline(Some("0"), 5_000, 500, 123_456);
        assert_eq!(
            (
                p.auto_get_exp_in_safe_zone,
                p.auto_get_exp_envir.clone(),
                p.auto_get_exp_time,
                p.auto_get_exp_point
            ),
            (true, Some("0".to_string()), 5_000, 500)
        );
        assert!(p.off_line_flag);
        assert_eq!(p.kick_off_line_tick, 123_456);
        // 再调一次：地图形参 `None` ⇒ `AutoGetExpEnvir = null`（oracle `Envir` 为空）。
        p.set_offline(None, 1_000, 1, 0);
        assert!(p.auto_get_exp_envir.is_none());
        assert_eq!((p.auto_get_exp_time, p.auto_get_exp_point), (1_000, 1));
        assert!(p.off_line_flag);
        assert_eq!(p.kick_off_line_tick, 0);
        // **I-1**：`envir_map_name()` = `playerActor.Envir`（引用压平成当前图名）。
        p.map_name = "0103".to_string();
        assert_eq!(p.envir_map_name().as_deref(), Some("0103"));
        p.map_name.clear();
        assert!(p.envir_map_name().is_none(), "Envir == null ⇒ None");
        // **I-3**：`tick_count()` = `HUtil32.GetTickCount()`（宿主注入域）。
        p.tick = 1_234_567;
        assert_eq!(p.tick_count(), 1_234_567);
    }

    /// `SETOFFLINE 时间 点数 踢号分钟`（`n_cmd_code = 337` = `ExecutionCode.OffLine`；
    /// `ScriptParsers.cs:554` 的三段参数落 `sParam1..3`）。
    fn offline_act(p1: &str, p2: &str, p3: &str) -> mir2_script::QuestActionInfo {
        mir2_script::QuestActionInfo {
            n_cmd_code: 337,
            s_param1: p1.into(),
            s_param2: p2.into(),
            s_param3: p3.into(),
            ..Default::default()
        }
    }

    /// **I-2 生产入口（脚本动作分派）**：`SETOFFLINE 2 300 10` 经
    /// `MerchantScriptBook::goto_label` → `Engine` → `ActionOfOffLine`（`actions.rs`）→
    /// `NpcPlayer::set_offline`，**六字段**逐项断言。
    /// `envir` 来自 `envir_map_name()`（oracle `playerActor.Envir`，`:2724`），
    /// `tick` 来自宿主注入的 `tick_count()`（oracle `HUtil32.GetTickCount()`，`:2728`）——
    /// 即 I-1/I-3 的两处接缝本身，不是直接调 `set_offline`。
    ///
    /// 牙①：删 `NpcPlayer::set_offline` 覆写 ⇒ 六条断言全红（trait 空默认）。
    /// 牙②：删 `envir_map_name()` 覆写 ⇒ `envir` 断言红（恒 `None`）。
    /// 牙③：删 `tick_count()` 覆写 ⇒ `kick_off_line_tick` 断言红（基准退回 0）。
    #[test]
    fn action_offline_lands_six_fields_through_script_dispatch() {
        let mut rng = |_v: i32| 0;
        let mut p = NpcPlayer::empty(&mut rng);
        p.map_name = "0103".to_string();
        p.tick = 1_000;
        let book = book_with_actions(
            8,
            "挂机商",
            &[("@main", "开始挂机", vec![offline_act("2", "300", "10")])],
        );
        let says = book.goto_label(8, &mut p, "@main", false);
        assert!(says.is_some(), "商人脚本已装载");
        assert!(p.auto_get_exp_in_safe_zone, "InSafeZone = true（:2723）");
        assert_eq!(
            p.auto_get_exp_envir.as_deref(),
            Some("0103"),
            "Envir = playerActor.Envir（:2724）"
        );
        assert_eq!(p.auto_get_exp_time, 2_000, "nTime * 1000（:2725）");
        assert_eq!(p.auto_get_exp_point, 300, "nPoint（:2726）");
        assert!(p.off_line_flag, "OffLineFlag = true（:2727）");
        assert_eq!(
            p.kick_off_line_tick,
            1_000 + 10 * 60_000,
            "GetTickCount() + nKick*60*1000（:2728）"
        );

        // 空参数 ⇒ oracle 缺省 `5` / `500` / `1440*15`（`ExecutionProcessingSys.cs:2720-2722`）。
        let mut p2 = NpcPlayer::empty(&mut rng);
        p2.map_name = "0103".to_string();
        p2.tick = 1_000;
        let book = book_with_actions(8, "挂机商", &[("@main", "", vec![offline_act("", "", "")])]);
        let _ = book.goto_label(8, &mut p2, "@main", false);
        assert_eq!(
            (
                p2.auto_get_exp_time,
                p2.auto_get_exp_point,
                p2.kick_off_line_tick
            ),
            (5_000, 500, 1_000 + 1_440 * 15 * 60_000),
            "缺省 5 秒 / 500 点 / 1440*15 分钟"
        );
    }

    /// `@main` 带一条 `ISONMAP` 条件（code 190 = `ConditionCode.ISONMAP`）的商人脚本。
    fn book_with_isonmap(actor_id: i32, chr_name: &str, script_map: &str) -> MerchantScriptBook {
        let mut book = MerchantScriptBook::new(30);
        book.insert(MerchantNpc {
            def: std::rc::Rc::new(NpcDef {
                chr_name: chr_name.to_string(),
                file_path: "Market_Def".to_string(),
                script_name: Some("挂机商-0103".to_string()),
                is_hide: false,
                is_quest: false,
                scripts: vec![ScriptInfo {
                    is_quest: false,
                    quest_info: Default::default(),
                    record_list: vec![SayingRecord {
                        s_label: "@main".to_string(),
                        procedure_list: vec![SayingProcedure {
                            condition_list: vec![mir2_script::QuestConditionInfo {
                                cmd_code: 190,
                                s_param1: script_map.to_string(),
                                ..Default::default()
                            }],
                            action_list: Vec::new(),
                            else_action_list: Vec::new(),
                            s_say_msg: "挂机中".to_string(),
                            s_else_say_msg: String::new(),
                        }],
                        bo_ext_jmp: false,
                    }],
                    quest_count: 0,
                }],
                loaded: true,
                actor_id,
            }),
            price_rate: 100,
            castle: None,
            map_name: "0103".to_string(),
            curr_x: 9,
            curr_y: 12,

            envir_root: None,
        });
        book
    }

    /// **卡 `openmir2-script-envir-root-host`**：`HostNpc::envir_root` 覆写后，
    /// `CHECKNAMELIST`（condition 36 → `ProcessingBase.GotoLableCheckStringList`）按 Envir 根
    /// 拼路径读名单（`Trim()` + 忽略大小写）；未注入根 ⇒ 按「文件不存在」恒假（接线前行为）。
    ///
    /// 牙：删掉 `HostNpc` 的 `ScriptNpc` 覆写里的 `fn envir_root`（即 `HostNpc::envir_root`）⇒ 第一段由 hit 变 miss ⇒ 红。
    #[test]
    fn host_npc_envir_root_enables_check_name_list() {
        let root = std::env::temp_dir().join(format!("gs-envir-root-{}", std::process::id()));
        let envir = root.join("Envir");
        std::fs::create_dir_all(&envir).unwrap();
        // 名单：首尾空白 + 大小写混写 ⇒ oracle `Trim()` 后 OrdinalIgnoreCase 命中。
        std::fs::write(
            envir.join("TestList.txt"),
            "  Hero  
Other
",
        )
        .unwrap();
        let makes = || NpcDef {
            chr_name: "QFunction".to_string(),
            file_path: "Market_Def".to_string(),
            script_name: Some("QFunction-0".to_string()),
            is_hide: true,
            is_quest: false,
            loaded: true,
            actor_id: 0,
            scripts: vec![mir2_script::ScriptInfo {
                is_quest: false,
                quest_info: Default::default(),
                record_list: vec![mir2_script::SayingRecord {
                    s_label: "@main".to_string(),
                    procedure_list: vec![mir2_script::SayingProcedure {
                        condition_list: vec![mir2_script::QuestConditionInfo {
                            cmd_code: 36, // `CHECKNAMELIST`（`codes.rs:56`）
                            s_param1: "TestList.txt".to_string(),
                            ..Default::default()
                        }],
                        action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 31, // `SENDMSG`
                            n_param1: 5,
                            s_param2: "hit".to_string(),
                            ..Default::default()
                        }],
                        else_action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 31,
                            n_param1: 5,
                            s_param2: "miss".to_string(),
                            ..Default::default()
                        }],
                        s_say_msg: String::new(),
                        s_else_say_msg: String::new(),
                    }],
                    bo_ext_jmp: false,
                }],
                quest_count: 0,
            }],
        };
        let run_dotted = |envir_root: std::path::PathBuf, chr: &str| {
            let mut def = makes();
            def.scripts[0].record_list[0].procedure_list[0].condition_list[0].s_param1 =
                r"..\TestList.txt".to_string();
            let host = NpcHost {
                envir_root,
                defs: vec![std::rc::Rc::new(def)],
                failures: Vec::new(),
                goto_count_limit: 40,
            };
            let mut rng = |_v: i32| 0;
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = chr.to_string();
            let _ = host.goto_label("QFunction", &mut player, "@main", false);
            player
                .frames
                .iter()
                .filter_map(|f| f.msg.clone())
                .collect::<Vec<_>>()
        };
        let run = |envir_root: std::path::PathBuf, chr: &str| {
            let host = NpcHost {
                envir_root,
                defs: vec![std::rc::Rc::new(makes())],
                failures: Vec::new(),
                goto_count_limit: 40,
            };
            let mut rng = |_v: i32| 0;
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = chr.to_string();
            let _ = host.goto_label("QFunction", &mut player, "@main", false);
            player
                .frames
                .iter()
                .filter_map(|f| f.msg.clone())
                .collect::<Vec<_>>()
        };
        // 注入 Envir 根：命中（Trim + 忽略大小写）。
        assert_eq!(run(envir.clone(), "HERO"), vec!["hit".to_string()]);
        // **I-1 回归（review `51132242`）**：部署形态 `..\…` 前缀必须被剥离（oracle
        // `SystemShare.cs:1989-1992` 丢弃前 3 字符）⇒ 同一份名单照样命中；不剥离时
        // `envir/../TestList.txt` 落在 Envir 之外 ⇒ miss。
        assert_eq!(
            run_dotted(envir.clone(), "HERO"),
            vec!["hit".to_string()],
            "两字符前缀 (..) 必须剥离后再拼 Envir 根"
        );
        // 未命中 ⇒ else 支。
        assert_eq!(run(envir.clone(), "Nobody"), vec!["miss".to_string()]);
        // 未注入根（空 PathBuf）⇒ 按「文件不存在」⇒ 恒假（接线前行为，也是牙的红条件）。
        assert_eq!(
            run(std::path::PathBuf::new(), "HERO"),
            vec!["miss".to_string()]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// **M-1（review `51132242`）**：`ADDNAMELIST`（action 45）经宿主 `envir_root` **真写盘**。
    ///
    /// oracle：`ActionOfAddNameList`/`ActionOfDelNameList` 共用落盘体（`del_from_string_list`：
    /// 逐行 Trim + `OrdinalIgnoreCase` 找首个命中、删该行、CRLF 重写）；路径经 `envir_file_path`
    /// ⇒ 两点前缀同样被剥离。内容用**字节数组**写死，避免源码转义干扰。
    #[test]
    fn host_npc_envir_root_name_list_action_writes_to_disk() {
        let root = std::env::temp_dir().join(format!("gs-envir-write-{}", std::process::id()));
        let envir = root.join("Envir");
        std::fs::create_dir_all(&envir).unwrap();
        let list = envir.join("WriteList.txt");
        // 初始内容 = "HERO\r\nother\r\n"
        let seed: Vec<u8> = vec![72, 69, 82, 79, 13, 10, 111, 116, 104, 101, 114, 13, 10];
        std::fs::write(&list, &seed).unwrap();
        let def = NpcDef {
            chr_name: "QFunction".to_string(),
            file_path: String::new(),
            script_name: Some("QFunction-0".to_string()),
            is_hide: true,
            is_quest: false,
            loaded: true,
            actor_id: 0,
            scripts: vec![mir2_script::ScriptInfo {
                is_quest: false,
                quest_info: Default::default(),
                record_list: vec![mir2_script::SayingRecord {
                    s_label: "@main".to_string(),
                    procedure_list: vec![mir2_script::SayingProcedure {
                        condition_list: Vec::new(),
                        action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 45, // `ADDNAMELIST`
                            s_param1: r"..\WriteList.txt".to_string(),
                            ..Default::default()
                        }],
                        else_action_list: Vec::new(),
                        s_say_msg: String::new(),
                        s_else_say_msg: String::new(),
                    }],
                    bo_ext_jmp: false,
                }],
                quest_count: 0,
            }],
        };
        let host = NpcHost {
            envir_root: envir.clone(),
            defs: vec![std::rc::Rc::new(def)],
            failures: Vec::new(),
            goto_count_limit: 40,
        };
        let mut rng = |_v: i32| 0;
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "hero".to_string();
        let _ = host.goto_label("QFunction", &mut player, "@main", false);
        // 命中行被删、其余行 + CRLF 逐字节保持（两点前缀先被剥离）。
        assert_eq!(
            std::fs::read(&list).expect("名单文件仍在"),
            vec![111, 116, 104, 101, 114, 13, 10],
            "两点前缀剥离后命中 hero 行，重写为 other + CRLF"
        );
        // 第二遍：名字已不在 ⇒ 早退、文件不变（幂等）。
        let mut player2 = NpcPlayer::empty(&mut rng);
        player2.chr_name = "hero".to_string();
        let _ = host.goto_label("QFunction", &mut player2, "@main", false);
        assert_eq!(
            std::fs::read(&list).unwrap(),
            vec![111, 116, 104, 101, 114, 13, 10]
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// **I-1 回归（review `40109056`）**：`ADDUSERDATE`(335) 的**部署形态**不得写盘。
    ///
    /// oracle `ExecutionProcessingSys.cs:5842-5846`：先 `sListFileName = normNpc.Path + sParam1`，
    /// 之后才调**单参** `SystemShare.GetEnvirFilePath(sListFileName)`。
    /// 部署 `Market_Def/QFunction-0.txt:82/84`（`[@StdModeFunc11]` 月卡充值）传
    /// `..\QuestDiary\月卡\月卡记录.txt` ⇒ 拼成 `Market_Def..\QuestDiary\…`，不以 `..` 开头
    /// ⇒ 单参口径**不剥前缀** ⇒ 指向 `<Envir>/Market_Def../…`（Win32 去尾点后
    /// `<Envir>/Market_Def/QuestDiary/…`，该目录不存在）⇒ `File.Exists` false、
    /// `SaveToFile` 抛异常被 catch ⇒ **不写盘**。
    ///
    /// 回归含义：若把本动作改回**两参** `envir_file_path_with_dir(npc.path(), s_param1)`
    /// （review I-1 描述的错误实现），`..` 前缀会被剥离并写到真实文件
    /// `<Envir>/QuestDiary/月卡/月卡记录.txt` ⇒ 本用例第一条断言必红。
    ///
    /// 正向对照：`npc.path()` 为空时 `rel = s_param1` ⇒ 动作仍能正常写盘（没有被过度禁用）。
    #[test]
    fn host_npc_envir_root_add_use_date_list_deployment_form_does_not_write() {
        let root = std::env::temp_dir().join(format!("gs-envir-addusedate-{}", std::process::id()));
        let envir = root.join("Envir");
        let diary = envir.join("QuestDiary").join("月卡");
        std::fs::create_dir_all(&diary).unwrap();
        // 部署里该文件存在且为 0 字节（`ls -l Envir/QuestDiary/月卡/月卡记录.txt`）。
        let target = diary.join("月卡记录.txt");
        let seed: Vec<u8> = Vec::new();
        std::fs::write(&target, &seed).unwrap();
        let makes = |file_path: &str, param: &str| NpcDef {
            chr_name: "QFunction".to_string(),
            file_path: file_path.to_string(),
            script_name: Some("QFunction-0".to_string()),
            is_hide: true,
            is_quest: false,
            loaded: true,
            actor_id: 0,
            scripts: vec![mir2_script::ScriptInfo {
                is_quest: false,
                quest_info: Default::default(),
                record_list: vec![mir2_script::SayingRecord {
                    s_label: "@main".to_string(),
                    procedure_list: vec![mir2_script::SayingProcedure {
                        condition_list: Vec::new(),
                        action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 335, // `ADDUSERDATE`（`codes.rs:567`）
                            s_param1: param.to_string(),
                            ..Default::default()
                        }],
                        else_action_list: Vec::new(),
                        s_say_msg: String::new(),
                        s_else_say_msg: String::new(),
                    }],
                    bo_ext_jmp: false,
                }],
                quest_count: 0,
            }],
        };
        let run = |def: NpcDef| {
            let host = NpcHost {
                envir_root: envir.clone(),
                defs: vec![std::rc::Rc::new(def)],
                failures: Vec::new(),
                goto_count_limit: 40,
            };
            let mut rng = |_v: i32| 0;
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = "hero".to_string();
            let _ = host.goto_label("QFunction", &mut player, "@main", false);
        };
        // ① 部署形态（含 `..\`）：oracle 拼接后不以 `..` 开头 ⇒ 不剥 ⇒ 目标文件必须逐字节不变。
        run(makes("Market_Def", r"..\QuestDiary\月卡\月卡记录.txt"));
        assert_eq!(
            std::fs::read(&target).expect("部署形态的目标文件仍在"),
            seed,
            "oracle 先拼 Market_Def.. 再接 … 再单参 ⇒ 不剥前缀 ⇒ 不写盘"
        );
        // ② 非 `..` 形态：oracle 无分隔符拼接 ⇒ `<Envir>/Market_DefQuestDiary/…` 不存在 ⇒ 同样不写盘。
        run(makes("Market_Def", r"QuestDiary\月卡\月卡记录.txt"));
        assert_eq!(
            std::fs::read(&target).unwrap(),
            seed,
            "无分隔符拼接路径不存在 ⇒ 不写盘"
        );
        // ③ 正向对照：NPC 路径为空 ⇒ `rel = s_param1` ⇒ 正常追加一行（动作仍能写盘）。
        run(makes("", "UserDate.txt"));
        let written = std::fs::read(envir.join("UserDate.txt")).expect("空 NPC 路径应写盘");
        assert!(
            written.starts_with(b"hero    "),
            "写入应为 `hero    <date>` + CRLF，实际 {:?}",
            written
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// **卡 `openmir2-script-dyn-var-host`**：`NpcPlayer` 的 `dyn_var_get/set/insert` 覆写。
    ///
    /// oracle 口径（`ProcessingBase.cs:1020-1045` + `PlayObject.cs:1023`）：
    /// ① `$HUMAN` 与 `$ACCOUNT` **共用一张** `DynamicVarMap`（`OrdinalIgnoreCase`）；
    /// ② `VAR` = 不存在才插入；③ `SetMovDataDynamicVarValue` = 存在且**类型相同**才写回。
    ///
    /// 牙：删 `dyn_var_get` 覆写（回缺省 `None`）⇒ 本用例红（实测 left None vs right Some(5)）。
    #[test]
    fn npc_player_dynamic_var_map_matches_oracle_semantics() {
        use mir2_script::engine::vars::{DynVar, DynVarKind};
        let mut rng = |_v: i32| 0;
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "hero".to_string();
        assert!(p.dyn_var_insert(DynVarKind::Human, "m1", DynVar::Integer(5)));
        assert!(!p.dyn_var_insert(DynVarKind::Human, "m1", DynVar::Integer(9)));
        assert_eq!(
            p.dyn_var_get(DynVarKind::Human, "m1"),
            Some(DynVar::Integer(5))
        );
        assert_eq!(
            p.dyn_var_get(DynVarKind::Account, "m1"),
            Some(DynVar::Integer(5))
        );
        assert_eq!(
            p.dyn_var_get(DynVarKind::Human, "M1"),
            Some(DynVar::Integer(5))
        );
        assert!(p.dyn_var_set(DynVarKind::Human, "m1", DynVar::Integer(42)));
        assert_eq!(
            p.dyn_var_get(DynVarKind::Human, "m1"),
            Some(DynVar::Integer(42))
        );
        assert!(!p.dyn_var_set(DynVarKind::Human, "m1", DynVar::Str("x".into())));
        assert_eq!(
            p.dyn_var_get(DynVarKind::Human, "m1"),
            Some(DynVar::Integer(42))
        );
        assert!(!p.dyn_var_set(DynVarKind::Human, "nope", DynVar::Integer(1)));
        assert_eq!(p.dyn_var_get(DynVarKind::Human, "nope"), None);
        // GLOBAL：**服务器级**（oracle `SystemShare.DynamicVarList`）⇒ 克隆 `NpcVars` 的两个玩家同表。
        assert_eq!(p.dyn_var_get(DynVarKind::Global, "g"), None);
        assert!(p.dyn_var_insert(DynVarKind::Global, "g", DynVar::Integer(1)));
        let mut rng2 = |_v: i32| 0;
        let mut q = NpcPlayer::empty(&mut rng2);
        q.vars = p.vars.clone();
        assert_eq!(
            q.dyn_var_get(DynVarKind::Global, "G"),
            Some(DynVar::Integer(1)),
            "GLOBAL 表跨玩家共享（`NpcVars` 克隆共享同一 `Rc`），且大小写不敏感"
        );
        assert!(!q.dyn_var_insert(DynVarKind::Global, "g", DynVar::Integer(2)));
        // 另一个角色看不到 hero 的 HUMAN 表（按角色寻址）。
        let mut rng3 = |_v: i32| 0;
        let mut other = NpcPlayer::empty(&mut rng3);
        other.chr_name = "someone".to_string();
        other.vars = p.vars.clone();
        assert_eq!(other.dyn_var_get(DynVarKind::Human, "m1"), None);
    }

    /// **卡 `openmir2-script-dyn-var-host`（review M-1）**：同账号两个角色的 HUMAN/ACCOUNT
    /// 表互不可见（oracle 各自一个 `PlayObject`，隔离靠「每人一张表」）；同角色内键按
    /// `OrdinalIgnoreCase` 折叠命中同一格。
    ///
    /// 牙：把 `DynVarStore::key` 的 `to_uppercase()` 换成 `name.to_string()` ⇒ 本条
    /// 的 `M1` 断言与上面那条用例的 `M1` 断言一起红。
    #[test]
    fn dyn_var_human_table_is_per_character_and_case_folded() {
        use mir2_script::engine::vars::{DynVar, DynVarKind};
        let mut rng = |_v: i32| 0;
        let mut a = NpcPlayer::empty(&mut rng);
        a.chr_name = "hero".to_string();
        assert!(a.dyn_var_insert(DynVarKind::Human, "m1", DynVar::Integer(10)));
        assert!(a.dyn_var_insert(DynVarKind::Human, "时长", DynVar::Integer(7)));
        // 同角色：大小写折叠 + ACCOUNT 与 HUMAN 同表。
        assert_eq!(
            a.dyn_var_get(DynVarKind::Human, "M1"),
            Some(DynVar::Integer(10))
        );
        assert_eq!(
            a.dyn_var_get(DynVarKind::Account, "M1"),
            Some(DynVar::Integer(10))
        );
        // 同账号的另一角色（共享同一 `NpcVars` 克隆）：两向都互不可见。
        let mut rng2 = |_v: i32| 0;
        let mut b = NpcPlayer::empty(&mut rng2);
        b.chr_name = "alt".to_string();
        b.vars = a.vars.clone();
        assert_eq!(b.dyn_var_get(DynVarKind::Human, "m1"), None);
        assert_eq!(b.dyn_var_get(DynVarKind::Human, "时长"), None);
        assert!(b.dyn_var_insert(DynVarKind::Human, "m1", DynVar::Integer(99)));
        assert_eq!(
            a.dyn_var_get(DynVarKind::Human, "m1"),
            Some(DynVar::Integer(10)),
            "同名变量在不同角色的表里各自独立"
        );
        assert_eq!(
            b.dyn_var_get(DynVarKind::Human, "M1"),
            Some(DynVar::Integer(99))
        );
    }

    /// 卡 `openmir2-checkvar-account-oracle-parity-20261222` 宿主面：
    /// `NpcPlayer` 的 Human/Account 共用同一张 DynamicVarMap；oracle `CHECKVAR ACCOUNT`
    /// 走 `GeDynamicVarList`（无 Account）⇒ 条件失败 + `#ELSEACT`，即使 Account 表里有该变量；
    /// `CHECKVAR HUMAN` 仍命中。
    #[test]
    fn host_checkvar_account_rejected_and_human_still_hits() {
        use mir2_script::engine::vars::{DynVar, DynVarKind};
        use mir2_script::engine::ScriptPlayer;
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "hero".to_string();
        p.user_account = "ua".to_string();
        assert!(p.dyn_var_insert(DynVarKind::Account, "时长", DynVar::Integer(200)));
        let cond = |typ: &str| mir2_script::QuestConditionInfo {
            cmd_code: 139, // CHECKVAR
            s_param1: typ.to_string(),
            s_param2: "时长".to_string(),
            s_param3: ">=".to_string(),
            s_param4: "200".to_string(),
            ..Default::default()
        };
        let proc = |typ: &str, say: &str, else_say: &str| SayingProcedure {
            condition_list: vec![cond(typ)],
            action_list: Vec::new(),
            else_action_list: Vec::new(),
            s_say_msg: say.to_string(),
            s_else_say_msg: else_say.to_string(),
        };
        let def = NpcDef {
            chr_name: "QManage".to_string(),
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
            loaded: true,
            actor_id: 0,
            scripts: vec![ScriptInfo {
                is_quest: false,
                quest_info: Default::default(),
                record_list: vec![
                    SayingRecord {
                        s_label: "@Login".to_string(),
                        procedure_list: vec![proc("ACCOUNT", "HIT", "MISS")],
                        bo_ext_jmp: false,
                    },
                    SayingRecord {
                        s_label: "@human".to_string(),
                        procedure_list: vec![proc("HUMAN", "HIT_H", "MISS_H")],
                        bo_ext_jmp: false,
                    },
                ],
                quest_count: 0,
            }],
        };
        let host = NpcHost {
            envir_root: std::path::PathBuf::new(),
            defs: vec![std::rc::Rc::new(def)],
            failures: Vec::new(),
            goto_count_limit: 40,
        };
        let says = host.run_login(&mut p).expect("QManage 可解析");
        assert!(says.iter().any(|s| s.text.contains("MISS")), "{says:?}");
        assert!(!says.iter().any(|s| s.text.contains("HIT")), "{says:?}");
        let says_h = host
            .goto_label("QManage", &mut p, "@human", false)
            .expect("QManage 可解析");
        assert!(
            says_h.iter().any(|s| s.text.contains("HIT_H")),
            "{says_h:?}"
        );
        assert!(
            !says_h.iter().any(|s| s.text.contains("MISS_H")),
            "{says_h:?}"
        );
    }

    /// **卡 `openmir2-script-user-account`**：`NpcPlayer::user_account` 覆写返回注入的账号名
    /// （缺省空串给其它实现方；不 Trim/不改大小写）。牙：删覆写 ⇒ 注入段红。
    #[test]
    fn npc_player_user_account_reads_injected_account() {
        use mir2_script::engine::ScriptPlayer;
        let mut rng = |_v: i32| 0;
        let mut player = NpcPlayer::empty(&mut rng);
        assert_eq!(player.user_account(), "", "缺省空串（接线前行为）");
        player.user_account = "ua".to_string();
        assert_eq!(player.user_account(), "ua", "注入后原样返回");
    }

    /// **端到端（依赖 T-220 的 `envir_root`）**：`CHECKACCOUNTLIST`(77) 与 `DELACCOUNTLIST`(50)
    /// 经 `HostNpc::envir_root` 解析 `..\` 前缀后命中/写盘（oracle `check_string_list` 的
    /// Trim + OrdinalIgnoreCase 口径；`del_from_string_list` 的 CRLF 重写）。
    #[test]
    fn npc_player_user_account_check_and_del_account_list_end_to_end() {
        let root = std::env::temp_dir().join(format!("gs-acct-e2e-{}", std::process::id()));
        let envir = root.join("Envir");
        std::fs::create_dir_all(&envir).unwrap();
        let list = envir.join("AccountList.txt");
        // 初始内容 = "  UA  \r\nother\r\n"
        let seed: Vec<u8> = vec![
            32, 32, 85, 65, 32, 32, 13, 10, 111, 116, 104, 101, 114, 13, 10,
        ];
        std::fs::write(&list, &seed).unwrap();
        let cond_def = NpcDef {
            chr_name: "QFunction".to_string(),
            file_path: String::new(),
            script_name: Some("QFunction-0".to_string()),
            is_hide: true,
            is_quest: false,
            loaded: true,
            actor_id: 0,
            scripts: vec![mir2_script::ScriptInfo {
                is_quest: false,
                quest_info: Default::default(),
                record_list: vec![mir2_script::SayingRecord {
                    s_label: "@main".to_string(),
                    procedure_list: vec![mir2_script::SayingProcedure {
                        condition_list: vec![mir2_script::QuestConditionInfo {
                            cmd_code: 77, // `CHECKACCOUNTLIST`
                            s_param1: r"..\AccountList.txt".to_string(),
                            ..Default::default()
                        }],
                        action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 31,
                            n_param1: 5,
                            s_param2: "hit".to_string(),
                            ..Default::default()
                        }],
                        else_action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 31,
                            n_param1: 5,
                            s_param2: "miss".to_string(),
                            ..Default::default()
                        }],
                        s_say_msg: String::new(),
                        s_else_say_msg: String::new(),
                    }],
                    bo_ext_jmp: false,
                }],
                quest_count: 0,
            }],
        };
        let host = NpcHost {
            envir_root: envir.clone(),
            defs: vec![std::rc::Rc::new(cond_def)],
            failures: Vec::new(),
            goto_count_limit: 40,
        };
        let run = |acct: &str| {
            let mut rng = |_v: i32| 0;
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = "hero".to_string();
            player.user_account = acct.to_string();
            let _ = host.goto_label("QFunction", &mut player, "@main", false);
            player
                .frames
                .iter()
                .filter_map(|f| f.msg.clone())
                .collect::<Vec<_>>()
        };
        // 名单是 "  UA  "；账号 "ua" ⇒ Trim + 忽略大小写 ⇒ 命中；两点前缀被剥离。
        assert_eq!(run("ua"), vec!["hit".to_string()]);
        assert_eq!(run("nobody"), vec!["miss".to_string()]);
        assert_eq!(run(""), vec!["miss".to_string()], "空账号 ⇒ 恒假");
        // `DELACCOUNTLIST`(50)：删掉账号行，逐字节重写为 other + CRLF。
        let del_def = NpcDef {
            chr_name: "QFunction".to_string(),
            file_path: String::new(),
            script_name: Some("QFunction-0".to_string()),
            is_hide: true,
            is_quest: false,
            loaded: true,
            actor_id: 0,
            scripts: vec![mir2_script::ScriptInfo {
                is_quest: false,
                quest_info: Default::default(),
                record_list: vec![mir2_script::SayingRecord {
                    s_label: "@main".to_string(),
                    procedure_list: vec![mir2_script::SayingProcedure {
                        condition_list: Vec::new(),
                        action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 50, // `DELACCOUNTLIST`
                            s_param1: r"..\AccountList.txt".to_string(),
                            ..Default::default()
                        }],
                        else_action_list: Vec::new(),
                        s_say_msg: String::new(),
                        s_else_say_msg: String::new(),
                    }],
                    bo_ext_jmp: false,
                }],
                quest_count: 0,
            }],
        };
        let del_host = NpcHost {
            envir_root: envir.clone(),
            defs: vec![std::rc::Rc::new(del_def)],
            failures: Vec::new(),
            goto_count_limit: 40,
        };
        let mut rng = |_v: i32| 0;
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "hero".to_string();
        player.user_account = "UA".to_string();
        let _ = del_host.goto_label("QFunction", &mut player, "@main", false);
        assert_eq!(
            std::fs::read(&list).expect("名单仍在"),
            vec![111, 116, 104, 101, 114, 13, 10],
            "DELACCOUNTLIST 后逐字节 = other + CRLF"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// **I-1 连带面（`ISONMAP`）**：`cond_is_on_map`（`conditions.rs:394`）读的
    /// `envir_map_name()` 与 `ActionOfOffLine` 读的是**同一个**当前图 ⇒ 接通覆写后
    /// ISONMAP 随之生效。oracle `ConditionOfIosnMap`（`ConditionProcessingSys.cs:1032-1055`）：
    /// `envir = MapMgr.FindMap(sMapName)`；`if (playerActor.Envir == envir) success = true;`
    /// ⇒ 在图上 true、不在图上 false、`Envir == null` 时 false。
    ///
    /// 牙：删 `envir_map_name()` 覆写（回落 `None`）⇒ 中间那条「在图上」断言红。
    /// 残余（既有未建模，非本片引入）：`map_exists` 缺省 false ⇒ oracle 在真实地图上不会走的
    /// `ScriptConditionError` 错误支本仓会记录；**判定结果**等价（`None`/异名 ⇒ false）。
    #[test]
    fn isonmap_uses_current_map_after_envir_map_name_override() {
        let mut rng = |_v: i32| 0;
        let mut p = NpcPlayer::empty(&mut rng);
        let book = book_with_isonmap(8, "挂机商", "0103");
        // 未进图：`Envir == null` ⇒ ISONMAP 不成立。
        assert!(p.envir_map_name().is_none());
        let says = book
            .goto_label(8, &mut p, "@main", false)
            .expect("脚本存在");
        assert!(
            says.iter().all(|s| !s.text.contains("挂机中")),
            "Envir=null ⇒ ISONMAP 不成立，说词不播：{says:?}"
        );
        // 在图上：`playerActor.Envir == FindMap("0103")` ⇒ 成立。
        p.map_name = "0103".to_string();
        let says = book
            .goto_label(8, &mut p, "@main", false)
            .expect("脚本存在");
        assert!(
            says.iter().any(|s| s.text.contains("挂机中")),
            "Envir == 当前图 ⇒ ISONMAP 成立：{says:?}"
        );
        // 换到别的图：引用不同 ⇒ 不成立。
        p.map_name = "0".to_string();
        let says = book
            .goto_label(8, &mut p, "@main", false)
            .expect("脚本存在");
        assert!(
            says.iter().all(|s| !s.text.contains("挂机中")),
            "Envir != 脚本图 ⇒ ISONMAP 不成立：{says:?}"
        );
    }

    // ---- lane marketdef：商人脚本表 / GotoLable 说词 / GetVariableText ----

    fn merchant_script(pairs: &[(&str, &str)]) -> ScriptInfo {
        ScriptInfo {
            is_quest: false,
            quest_info: Default::default(),
            record_list: pairs
                .iter()
                .map(|(label, say)| SayingRecord {
                    s_label: (*label).to_string(),
                    procedure_list: vec![SayingProcedure {
                        condition_list: Vec::new(),
                        action_list: Vec::new(),
                        else_action_list: Vec::new(),
                        s_say_msg: (*say).to_string(),
                        s_else_say_msg: String::new(),
                    }],
                    bo_ext_jmp: false,
                })
                .collect(),
            quest_count: 0,
        }
    }

    fn merchant_book(
        actor_id: i32,
        chr_name: &str,
        price_rate: i32,
        pairs: &[(&str, &str)],
    ) -> MerchantScriptBook {
        let mut book = MerchantScriptBook::new(30);
        book.insert(MerchantNpc {
            def: std::rc::Rc::new(NpcDef {
                chr_name: chr_name.to_string(),
                file_path: "Market_Def".to_string(),
                script_name: Some("卫家店-0103".to_string()),
                is_hide: false,
                is_quest: false,
                scripts: vec![merchant_script(pairs)],
                loaded: true,
                actor_id,
            }),
            price_rate,
            castle: None,
            map_name: "0103".to_string(),
            curr_x: 9,
            curr_y: 12,

            envir_root: None,
        });
        book
    }

    /// **C2 `merchant_click_main_say`**：`GotoLable("@main")` 的说词经 `GetLineVariableText`
    /// 展开后收进 [`SayMsg`]：前缀 `NPC 名 + '/'`、`npc_actor_id` = 真实实体 id、
    /// `priority=false`（`ScriptEngine.cs:997` 的 `SendMsg(normNpc)` 支）。
    ///
    /// 牙：不种 `price_rate`（`$PRICERATE` 不展开）/ 不实现变量展开 / 用 0 当 NPC id ⇒ 红。
    #[test]
    fn merchant_click_main_say_expands_player_and_npc_vars() {
        let book = merchant_book(
            42,
            "卫家店",
            120,
            &[(
                "@main",
                "你好<$USERNAME>！元宝<$GAMEGOLD> 价格比例<$PRICERATE> \\ <返回/@Main>",
            )],
        );
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        p.game_gold = 7;
        let says = book
            .goto_label(42, &mut p, "@main", false)
            .expect("商人已装载");
        assert_eq!(says.len(), 1);
        assert_eq!(
            says[0].raw_msg,
            "你好张三！元宝7 价格比例120 \\ <返回/@Main>"
        );
        assert_eq!(says[0].npc_name, "卫家店");
        assert_eq!(
            says[0].text,
            "卫家店/你好张三！元宝7 价格比例120 \\ <返回/@Main>"
        );
        assert!(!says[0].priority, "最终说词走 SendMsg（非 High）");
        assert_eq!(says[0].npc_actor_id, 42, "Recog 必须是商人实体 id（G-4）");
        // `GotoLable` 选脚本/LastNpc（`ScriptEngine.cs:41-70`）。
        assert_eq!(p.script_index, Some(0));
        assert_eq!(p.last_npc, 42);
    }

    /// **C4 `merchant_dialog_label_gate`**：`GetScriptLabel` 从说词重建的标签表使
    /// `<修理/@repair>` 可跳；冷标签（`@upgradenow`）仍被拒（`PlayObject.Base.cs:2814-2826`）。
    ///
    /// 牙：不重建 / 删掉 `@main` 特判 / 大小写比较改成敏感 ⇒ 红。
    #[test]
    fn merchant_dialog_label_gate() {
        let labels = crate::shop::get_script_label("欢迎 <购买/@buy> <修理/@repair> <离开/@exit>");
        assert_eq!(labels, vec!["@buy", "@repair", "@exit"]);
        let mut dice = None;
        assert!(crate::shop::lable_is_can_jmp(&labels, &mut dice, "@main"));
        assert!(crate::shop::lable_is_can_jmp(&labels, &mut dice, "@BUY"));
        assert!(!crate::shop::lable_is_can_jmp(
            &labels,
            &mut dice,
            "@upgradenow"
        ));
        // 空的表只放行 `@main`（未说词前的冷直发）。
        assert!(!crate::shop::lable_is_can_jmp(&[], &mut dice, "@repair"));
    }

    /// 商人的 `ScriptInfo`：每个 label 带一条动作（`QuestActionInfo`，`n_cmd_code` =
    /// `codes.rs` 的 `field_index`，与 C# 枚举值相等）。
    fn merchant_script_with_actions(
        pairs: &[(&str, &str, Vec<mir2_script::QuestActionInfo>)],
    ) -> ScriptInfo {
        ScriptInfo {
            is_quest: false,
            quest_info: Default::default(),
            record_list: pairs
                .iter()
                .map(|(label, say, actions)| SayingRecord {
                    s_label: (*label).to_string(),
                    procedure_list: vec![SayingProcedure {
                        condition_list: Vec::new(),
                        action_list: actions.clone(),
                        else_action_list: Vec::new(),
                        s_say_msg: (*say).to_string(),
                        s_else_say_msg: String::new(),
                    }],
                    bo_ext_jmp: false,
                })
                .collect(),
            quest_count: 0,
        }
    }

    fn book_with_actions(
        actor_id: i32,
        chr_name: &str,
        pairs: &[(&str, &str, Vec<mir2_script::QuestActionInfo>)],
    ) -> MerchantScriptBook {
        let mut book = MerchantScriptBook::new(30);
        book.insert(MerchantNpc {
            def: std::rc::Rc::new(NpcDef {
                chr_name: chr_name.to_string(),
                file_path: "Market_Def".to_string(),
                script_name: Some("寄售商-0103".to_string()),
                is_hide: false,
                is_quest: false,
                scripts: vec![merchant_script_with_actions(pairs)],
                loaded: true,
                actor_id,
            }),
            price_rate: 100,
            castle: None,
            map_name: "0103".to_string(),
            curr_x: 9,
            curr_y: 12,

            envir_root: None,
        });
        book
    }

    fn act(code: i32, p1: &str, p2: &str) -> mir2_script::QuestActionInfo {
        mir2_script::QuestActionInfo {
            n_cmd_code: code,
            s_param1: p1.into(),
            s_param2: p2.into(),
            ..Default::default()
        }
    }

    /// **T-142 宿主接线（牙 a）**：`PLAYDICE`（`ActionOfPlayDice`，
    /// `ExecutionProcessingSys.cs:2030-2034`）把 `sParam2` 写进 `PlayObject.PlayDiceLabel`
    /// （`PlayObject.cs:588` 的 `PlayDiceLabel`）并下发 `RM_PLAYDICE`；客户端随后回跳该标签时
    /// `LableIsCanJmp` 第三支（`PlayObject.Base.cs:2824-2828`）放行**一次**。
    ///
    /// 牙：删掉 `NpcPlayer::set_play_dice_label` 覆写（回落 trait 默认 no-op）⇒
    /// 第一条断言红（永远 `None`）。
    #[test]
    fn t142_play_dice_label_lands_in_host_and_is_consumed_once() {
        let book = book_with_actions(
            9,
            "掷骰商",
            &[("@main", r"掷骰子\ <返回/@main>", vec![act(42, "", "@dice")])],
        );
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        book.goto_label(9, &mut p, "@main", false)
            .expect("商人已装载");
        assert_eq!(
            p.play_dice_label(),
            Some("@dice".to_string()),
            "PLAYDICE 的 sParam2 必须落到宿主（trait 默认 no-op 会永远 None）"
        );
        // 同一动作还下发 `RM_PLAYDICE(10500)`（`ExecutionProcessingSys.cs:2033`）。
        assert!(
            p.frames.iter().any(|f| f.ident == 10500),
            "RM_PLAYDICE 帧必须下发：{:?}",
            p.frames
        );
        // 客户端把 `<.../@dice>` 发回：第三支命中并**一次性消费**（清成 string.Empty）。
        let mut label = p.play_dice_label();
        assert!(crate::shop::lable_is_can_jmp(&[], &mut label, "@DICE"));
        assert_eq!(label, Some(String::new()), "命中即清 `string.Empty`");
        assert!(
            !crate::shop::lable_is_can_jmp(&[], &mut label, "@dice"),
            "PlayDiceLabel 只能用一次"
        );
    }

    /// **T-142 宿主接线（牙 c）**：`OPENYBDEAL`（`ActionOfOpenSaleDeal`，
    /// `ExecutionProcessingSys.cs:2329-2357`）成功路径扣 `GameGold`（`:2345`）并置
    /// `SaleDeal = true`（`:2346`）；已开通（`:2334-2338`）与不足（`:2349-2353`）两路
    /// **不动** `SaleDeal`/`GameGold`。不足提示用宿主注入的 `GameGoldName`（`ServerConf.cs:108`）。
    ///
    /// 牙：删掉 `NpcPlayer::set_sale_deal` 的 `self.sale_deal = v` ⇒ 成功路径断言红。
    #[test]
    fn t142_openybdeal_sale_deal_and_game_gold_side_effects() {
        let book = book_with_actions(
            11,
            "寄售商",
            &[(
                "@open",
                r"开通结果\ <返回/@main>",
                vec![act(342, "100", "")],
            )],
        );
        let mut rng = no_rng();
        // 成功：150 >= 100 ⇒ 扣 100 + SaleDeal=true。
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        p.game_gold = 150;
        book.goto_label(11, &mut p, "@open", false)
            .expect("商人已装载");
        assert!(p.sale_deal(), "成功路径必须置 SaleDeal（`:2346`）");
        assert_eq!(p.game_gold, 50, "成功路径扣 nGameGold（`:2345`）");
        // 已开通：不扣费、不重写。
        book.goto_label(11, &mut p, "@open", false).unwrap();
        assert!(p.sale_deal());
        assert_eq!(p.game_gold, 50, "已开通路径不得再扣费（`:2334-2338`）");
        // 不足：SaleDeal 保持 false、GameGold 不动，提示用配置的 GameGoldName。
        let mut p2 = NpcPlayer::empty(&mut rng);
        p2.chr_name = "李四".to_string();
        p2.game_gold = 99;
        p2.vars.game_gold_name = "灵符".to_string();
        book.goto_label(11, &mut p2, "@open", false).unwrap();
        assert!(!p2.sale_deal(), "不足路径不得置 SaleDeal（`:2349-2353`）");
        assert_eq!(p2.game_gold, 99);
        assert!(
            p2.frames
                .iter()
                .any(|f| f.msg.as_deref().is_some_and(|m| m.contains("灵符"))),
            "不足提示必须用宿主注入的 GameGoldName（默认只给 \"元宝\"）：{:?}",
            p2.frames
        );
    }

    /// **C6 `merchant_repair_ok_label`**：修理成功后 `GotoLable("~@repair")` / `"~@s_repair"`
    /// 的标签与说词（`Merchant.cs:1652/1659`）。脚本无该标签时**无说词但不 panic**；
    /// 未装载（actor 不在表里）⇒ `None`（oracle `normNpc == null ⇒ return`）。
    ///
    /// 牙：把 `~@repair` 写成 `@repair`（前缀错）/ 未装载时返回 Some ⇒ 红。
    #[test]
    fn merchant_repair_ok_label_say_and_degrade() {
        let book = merchant_book(
            7,
            "恶魔布衣",
            100,
            &[
                ("~@repair", "修得还算不错。\\ \\ \\ <返 回/@Main>"),
                ("~@s_repair", "特殊修理完成。\\ \\ \\ <返 回/@Main>"),
            ],
        );
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        let says = book.goto_label(7, &mut p, "~@repair", false).unwrap();
        assert_eq!(says.len(), 1);
        assert_eq!(says[0].raw_msg, "修得还算不错。\\ \\ \\ <返 回/@Main>");
        let says = book.goto_label(7, &mut p, "~@s_repair", false).unwrap();
        assert_eq!(says[0].raw_msg, "特殊修理完成。\\ \\ \\ <返 回/@Main>");
        // 未装载脚本（actor 不在表里）：oracle `ActorMgr.Get` 为 null ⇒ 直接 return。
        assert!(book.goto_label(999, &mut p, "~@repair", false).is_none());
        // 已装载但脚本无该标签：`RecordList.TryGetValue` 失败 ⇒ 无说词（不是 None）。
        let empty_book = merchant_book(8, "空店", 100, &[("@main", "hi")]);
        assert_eq!(
            empty_book.goto_label(8, &mut p, "~@repair", false).unwrap(),
            Vec::new()
        );
    }

    /// **C7 `merchant_variable_text_vectors`**：`NormNpc.GetVariableText` 的边界口径。
    ///
    /// 牙（任一破坏 ⇒ 红）：
    /// - switch **大小写敏感**（`$username` 不展开）；
    /// - `ReplaceVariableText` **只替换第一处**；
    /// - 未知 token（`$GAMEGIRD/$GAMEDIAMOND`，oracle 无分支）**原样保留**；
    /// - `Castle == null` ⇒ `????`；`$GUILDNAME` 无行会 ⇒ **整条 = "无"**；
    /// - `$STR` 12 段槽位（含 800..1199 的 -700 偏移与 `G12` 的 C# 长度怪点）；
    /// - `IndexOf('>') < 1` 的**门**（无 `>` / 位置 0 ⇒ 中止）与 101 次上限。
    #[test]
    fn merchant_variable_text_vectors() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        // 大小写敏感：C# 字符串 switch。
        assert_eq!(p.line_variable_text("<$username>"), "<$username>");
        // 未知 token 原样（oracle 没有这两个分支；部署件各出现 23/20 次）。
        assert_eq!(
            p.line_variable_text("<$GAMEGIRD>/<$GAMEDIAMOND>"),
            "<$GAMEGIRD>/<$GAMEDIAMOND>"
        );
        // 首次替换（直接调 GetVariableText：同一条里有两次只换第一处）。
        let mut msg = "x<$USERNAME>y<$USERNAME>".to_string();
        p.get_variable_text("$USERNAME", &mut msg);
        assert_eq!(msg, "x张三y<$USERNAME>");
        // `GetLineVariableText` 循环会把第二个也换掉。
        assert_eq!(
            p.line_variable_text("x<$USERNAME>y<$USERNAME>"),
            "x张三y张三"
        );
        // 门：没有 `>` ⇒ 中止；`>` 在位置 0 ⇒ 中止。
        assert_eq!(
            p.line_variable_text("没有闭合 <$USERNAME"),
            "没有闭合 <$USERNAME"
        );
        assert_eq!(p.line_variable_text(">abc"), ">abc");
        // 101 次上限：`>` 存在但 ArrestStringEx 失败（无 `<` 在 `>` 前）⇒ 不挂死、原样返回。
        assert_eq!(p.line_variable_text("a>b"), "a>b");
        // Castle == null ⇒ "????"（`NormNpc.cs:749-894`）。
        assert_eq!(
            p.line_variable_text("<$OWNERGUILD>|<$LORD>|<$CASTLENAME>"),
            "????|????|????"
        );
        // Castle 非 null 的三支。
        p.vars.castle = Some(CastleVars {
            name: "沙巴克".to_string(),
            own_guild: String::new(),
            lord: None,
            ..CastleVars::default()
        });
        assert_eq!(
            p.line_variable_text("<$OWNERGUILD>|<$LORD>|<$CASTLENAME>"),
            "游戏管理|管理员|沙巴克"
        );
        p.vars.castle = Some(CastleVars {
            name: "沙巴克".to_string(),
            own_guild: "王者".to_string(),
            lord: Some("老大".to_string()),
            ..CastleVars::default()
        });
        assert_eq!(p.line_variable_text("<$OWNERGUILD>|<$LORD>"), "王者|老大");
        // `$GUILDNAME` 无行会 ⇒ **整条说词 = "无"**（怪异点，照搬）。
        assert_eq!(p.line_variable_text("前缀<$GUILDNAME>后缀"), "无");
        p.vars.guild_name = Some("行会甲".to_string());
        assert_eq!(
            p.line_variable_text("前缀<$GUILDNAME>后缀"),
            "前缀行会甲后缀"
        );
        // 商人覆写：`$USERWEAPON` / `$UPGRADEWEAPONFEE`。
        assert_eq!(p.line_variable_text("<$USERWEAPON>"), "无");
        p.vars.user_weapon = Some("炼狱".to_string());
        assert_eq!(p.line_variable_text("<$USERWEAPON>"), "炼狱");
        p.vars.upgrade_weapon_price = 25_000;
        assert_eq!(p.line_variable_text("<$UPGRADEWEAPONFEE>"), "25000");
        // `$STR` 12 段（说词侧，`NormNpc.cs:1532-1587`）。
        // 复验 Important 2：只经 `ScriptPlayer` 的 setter 写（脚本动作的唯一落点），
        // **不直接写字段**——否则测的是读侧，掩掉写侧空默认的缺陷。
        p.set_mn_val(9, 11);
        p.set_mdy_val(4, 22);
        p.set_mnmval(9, 33);
        p.set_ms_string(9, "S9值".to_string());
        p.set_mn_integer(5, 66);
        p.set_global_val(5, 55);
        p.set_global_val(1, 99);
        p.set_globa_dy_mval(3, 44);
        p.set_global_a_val(5, "A5值".to_string());
        p.set_server_str_val(7, "E7值".to_string());
        p.set_server_int_val(7, 77);
        assert_eq!(
            p.line_variable_text("<$STR(M9)>"),
            "33",
            "300..399 → MNMval"
        );
        assert_eq!(
            p.line_variable_text("<$STR(D4)>"),
            "22",
            "200..299 → MDyVal"
        );
        assert_eq!(
            p.line_variable_text("<$STR(S9)>"),
            "S9值",
            "600..699 → MSString"
        );
        assert_eq!(
            p.line_variable_text("<$STR(N5)>"),
            "66",
            "500..599 → MNInteger"
        );
        assert_eq!(
            p.line_variable_text("<$STR(G5)>"),
            "55",
            "100..199 → GlobalVal"
        );
        assert_eq!(
            p.line_variable_text("<$STR(I3)>"),
            "44",
            "400..499 → GlobaDyMval"
        );
        assert_eq!(
            p.line_variable_text("<$STR(A5)>"),
            "A5值",
            "700..799 → GlobalAVal"
        );
        assert_eq!(
            p.line_variable_text("<$STR(E7)>"),
            "E7值",
            "1600..1699 → ServerStrVal"
        );
        assert_eq!(
            p.line_variable_text("<$STR(W7)>"),
            "77",
            "1700..1799 → ServerIntVal"
        );
        // **BUG-REPLICA**：`G12` 长度 3 ⇒ 槽 112（GlobalVal[12]），不是 812。
        p.set_global_val(12, 12);
        assert_eq!(p.line_variable_text("<$STR(G12)>"), "12");
        // 槽位号 < 0 ⇒ 不替换。
        assert_eq!(p.line_variable_text("<$STR(Z1)>"), "<$STR(Z1)>");
    }

    /// **说词展开按 oracle 字面循环「不前进」（BUG-REPLICA）**：`NormNpc.GetLineVariableText`
    /// 每轮重抓同一个首个 `<...>`；只有 `$` 变量被替换后首 token 才会被顶掉 ⇒ 前缀连续的
    /// `$` 变量会展开，一旦首个 `<...>` 是非 `$` 链接，后面的变量**永不展开**
    ///（r7 赌场 `@main` 页的 `<$GAMEGOLD>` 字面量正是此行为，非缺陷）。
    ///
    /// 牙：把循环改成前进扫描（经典 `TNormNpc.GotoLable_SendMerChantSayMsg` 的
    /// `s14 = ArrestStringEx(s14, ...)` 写法）⇒ 本用例三条「原样」断言全变成长展开值 ⇒ 红。
    #[test]
    fn line_variable_text_stops_at_first_non_variable_token() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        p.level = 33;
        // 首 token 是链接 ⇒ 后面一个都不展开（oracle 字面循环的必然结果）。
        assert_eq!(
            p.line_variable_text("<进入/@main>\\ \\ 玩家:<$USERNAME> 元宝:<$GAMEGOLD>"),
            "<进入/@main>\\ \\ 玩家:<$USERNAME> 元宝:<$GAMEGOLD>"
        );
        // 首个 token 大小写不命中（C# `switch` 大小写敏感）⇒ 无替换 ⇒ 原地空转到 101。
        assert_eq!(
            p.line_variable_text("<$username>|<$USERNAME>"),
            "<$username>|<$USERNAME>"
        );
        // 前缀连续 `$` 变量：每次替换顶掉首 token ⇒ 「隐式前进」，全部展开。
        assert_eq!(p.line_variable_text("<$USERNAME><$GAMEGOLD>"), "张三0");
        // 展开到第一个非 `$` token 为止，其后的 `<$LEVEL>` 原样留下。
        assert_eq!(
            p.line_variable_text("<$USERNAME><返回/@main><$LEVEL>"),
            "张三<返回/@main><$LEVEL>"
        );
    }

    /// **动作参数展开（`ProcessingBase.GetLineVariableText`）**：同一文本在两条路径下结果不同。
    ///
    /// oracle 两支的**循环**不同（动作侧前进、说词侧不前进），**展开器**也不同：
    /// `ProcessingBase.GetVariableText` 开头的 `IsStringNumber` 的 `||` 缺陷
    /// （`HUtil32.cs:365`）让任意非空串为真 ⇒ 非纯数字变量在 `StrToInt(...,-1)` 处
    /// **直接 return ⇒ 不展开**（详见 [`ScriptPlayer::action_line_variable_text`] 与
    /// `line_variable_text` 的文档）。
    ///
    /// 牙：把 `action_line_variable_text` 的缺省实现改回 `line_variable_text`
    ///（或给 `NpcPlayer` 补一个走 `get_variable_text` 的 `action_variable_text` 覆写）
    /// ⇒ 前两条「原样」断言红。
    #[test]
    fn action_line_variable_text_keeps_named_variables_literal() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        p.level = 33;
        p.game_gold = 4242;
        p.set_mnmval(9, 88);
        // ① 同一文本、两条路径、**不同**结果（各钉一条）。
        assert_eq!(
            p.line_variable_text("<$USERNAME><$GAMEGOLD>"),
            "张三4242",
            "说词路径：`$` 变量逐个展开（隐式前进）"
        );
        assert_eq!(
            p.action_line_variable_text("<$USERNAME><$GAMEGOLD>"),
            "<$USERNAME><$GAMEGOLD>",
            "动作路径：ProcessingBase.GetVariableText 不认命名变量"
        );
        // ② 链接在前：说词侧卡死（不前进），动作侧能扫过去——但扫到的变量也不展开。
        const LINK_FIRST: &str = r"<进入/@main>\ \ 玩家:<$USERNAME> 元宝:<$GAMEGOLD>";
        assert_eq!(p.line_variable_text(LINK_FIRST), LINK_FIRST);
        assert_eq!(p.action_line_variable_text(LINK_FIRST), LINK_FIRST);
        // ③ `$STR(...)` 在动作侧同样不可达；说词侧展开。
        assert_eq!(p.line_variable_text("<$STR(M9)>"), "88");
        assert_eq!(p.action_line_variable_text("<$STR(M9)>"), "<$STR(M9)>");
        // ④ `$<整数>` 是动作侧唯一可达分支（`GrobalVarProcessingSys`）。能换文本的码里
        //    本宿主只接了 1/22/26（见 `action_variable_text` 文档表）；
        //    `<$46>` 的 handler 拼的是**硬编码** `<$GAMEGOLD>` token
        //    （`GrobalVarProcessingSys.cs:1066-1070`）⇒ oracle 对 `<$46>` 同样不替换。
        //    展开侧的用例见下方 `action_variable_text_*` 系列。
        assert_eq!(p.action_line_variable_text("<$46>"), "<$46>");
        // ⑤ 边界：`>` 在位置 0 / 未闭合 ⇒ 原样（与说词版同门）。
        assert_eq!(p.action_line_variable_text(">abc"), ">abc");
        assert_eq!(
            p.action_line_variable_text("没有闭合 <$USERNAME"),
            "没有闭合 <$USERNAME"
        );
    }

    /// **动作参数展开 · 数字码（`ProcessingBase.GetVariableText` → `GrobalVarProcessingSys`）**。
    ///
    /// 每个变量类各一条，断言**展开后的字节**（`as_bytes()`），不只看「有没有调函数」：
    /// - `<$1>` → `SystemShare.Config.ServerName`（`GrobalVarProcessingSys.cs:203-207`）
    /// - `<$22>` → `playerActor.ChrName`（`:234-240`）
    /// - `<$26>` → `playerActor.Abil.Level`（`:767-772`）
    ///
    /// 牙：删 `NpcPlayer::action_variable_text` 覆写（回落 `crates/script` 缺省空实现）
    /// ⇒ 三条断言全红（原样返回）。
    #[test]
    fn action_variable_text_expands_numeric_codes_bytewise() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        p.level = 33;
        // 码 1：缺省 `ServerName` = `SKY引擎`（`GameSvrConf` ctor 缺省，NpcVars::default）。
        assert_eq!(
            p.action_line_variable_text("<$1>").as_bytes(),
            "SKY引擎".as_bytes()
        );
        assert_eq!(
            p.action_line_variable_text("服务器:<$1>。").as_bytes(),
            "服务器:SKY引擎。".as_bytes()
        );
        // 码 22：玩家名。
        assert_eq!(
            p.action_line_variable_text("<$22>").as_bytes(),
            "张三".as_bytes()
        );
        // 码 26：等级（`Abil.Level`）。
        assert_eq!(
            p.action_line_variable_text("等级<$26>").as_bytes(),
            "等级33".as_bytes()
        );
    }

    /// **动作参数展开 · 前进扫描 + 重复变量**：动作侧的循环把 `ArrestStringEx` 的剩余串
    /// 赋回 `tempstr`（`ProcessingBase.cs:1449`）⇒ 首个非 `$` token 不挡路；同一变量出现
    /// 两次时 `CombineStr` 每次只换「当前第一处」⇒ 两处都展开。
    ///
    /// 牙：把 `expand_action_line_variable_text` 的 `tempstr = rest;` 删掉（退回说词写法）
    /// ⇒ 第一条（链接在前）红。
    #[test]
    fn action_variable_text_repeated_values_expand_and_scan_advances() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        p.level = 33;
        assert_eq!(
            p.action_line_variable_text("<进入/@main><$22>").as_bytes(),
            "<进入/@main>张三".as_bytes(),
            "前进扫描：链接在前不影响后面的变量"
        );
        assert_eq!(
            p.action_line_variable_text("<$22>|<$22>").as_bytes(),
            "张三|张三".as_bytes(),
            "同一变量两次出现：CombineStr 逐次换当前第一处"
        );
        assert_eq!(
            p.action_line_variable_text("<$22>-<$26>").as_bytes(),
            "张三-33".as_bytes()
        );
        assert_eq!(
            p.action_line_variable_text("<$1><$1>").as_bytes(),
            "SKY引擎SKY引擎".as_bytes()
        );
    }

    /// **动作参数展开 · 未接线 / 未注册的数字码一律原样**（不是静默空串）。
    ///
    /// - `<$27>` 已注册但数据面未接（`WAbil.HP`；`ScriptPlayer` 缺省 0，接上会发 0）；
    /// - `<$46>` 已注册但 handler 拼的是硬编码 `<$GAMEGOLD>`（`:1066-1070`）⇒ oracle 不换；
    /// - `<$9999>` 未注册（`Handler` 的 `ContainsKey` 不命中）；
    /// - `<$125>` 是 `GetGrobalVarStr`，但 `sVariable[1..]` 后按 `/` 切出的 `sID` = `""`
    ///   ⇒ `GetValNameNo("") < 0` ⇒ 什么都不换（`:145-186`）；
    /// - `<$125/S1>` 在 `StrToInt` 处就失败（`:1471-1474`）。
    ///
    /// 牙：把 `action_variable_text` 的 `_ => return` 改成「把 token 换成空串」⇒ 全红。
    #[test]
    fn action_variable_text_leaves_unwired_and_unknown_codes_literal() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        for text in [
            "<$27>",
            "<$46>",
            "<$9999>",
            "<$125>",
            "<$125/S1>",
            "<$0>",
            "<$-5>",
        ] {
            assert_eq!(
                p.action_line_variable_text(text).as_bytes(),
                text.as_bytes(),
                "{text} 必须原样（T-213）"
            );
        }
    }

    /// **动作参数展开 · 命名 / 表达式变量原样**（oracle 的 `IsStringNumber` 缺陷）。
    ///
    /// `$USERNAME` / `$GAMEGOLD` / `$STR(S1)` / `$HUMAN(X)` / `$GLOBAL(Y)` / `$ACCOUNT`
    /// 全部在 `ProcessingBase.cs:1474` 直接 return ⇒ **不展开**；说词侧同一文本会展开
    /// （对照断言在 `action_line_variable_text_keeps_named_variables_literal`）。
    ///
    /// 牙：把 `action_variable_text` 改成调 `get_variable_text`（说词展开器）⇒ 这里全红。
    #[test]
    fn action_variable_text_leaves_named_and_expression_variables_literal() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        p.game_gold = 4242;
        p.set_mnmval(9, 88);
        for text in [
            "<$USERNAME>",
            "<$GAMEGOLD>",
            "<$STR(S1)>",
            "<$HUMAN(HP)>",
            "<$GLOBAL(X)>",
            "<$GUILD(G)>",
            "<$ACCOUNT>",
            "<$CMD_ATTACKMODE>",
            "<$USERNAME><$GAMEGOLD>",
        ] {
            assert_eq!(
                p.action_line_variable_text(text).as_bytes(),
                text.as_bytes(),
                "{text} 在动作参数里必须原样（非本仓缺口）"
            );
        }
    }

    /// **动作参数展开 · 数字解析口径 = C# `int.TryParse`（`NumberStyles.Integer`）**：
    /// 容忍前导 `0`、`+` 号与首尾空白；带尾巴 / 空 / 只有符号 ⇒ `StrToInt(...,-1)` ⇒ 原样。
    #[test]
    fn action_variable_text_parses_numbers_like_str_to_int() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        assert_eq!(
            p.action_line_variable_text("<$022>").as_bytes(),
            "张三".as_bytes(),
            "前导零：StrToInt(\"022\") = 22，token 仍是 `<$022>`"
        );
        assert_eq!(
            p.action_line_variable_text("<$+22>").as_bytes(),
            "张三".as_bytes()
        );
        assert_eq!(
            p.action_line_variable_text("<$ 22 >").as_bytes(),
            "张三".as_bytes()
        );
        for text in ["<$22x>", "<$>", "<$->", "<$1.5>"] {
            assert_eq!(
                p.action_line_variable_text(text).as_bytes(),
                text.as_bytes(),
                "{text}：StrToInt 失败 ⇒ 原样"
            );
        }
    }

    /// **动作参数（生产入口 → GBK → EDCode 尾逐字节）· 数字码展开**：
    /// `messagebox 服务器:<$1>玩家:<$22>等级:<$26>元宝:<$46>` 经解析器 →
    /// （脚本参数按空白切分 ⇒ 用例文本**不含空格**，否则只有第一个 token 进 sParam1）→
    /// `ActionOfMessageBox`（`ExecutionProcessingSys.cs:3416`）→
    /// `SendMsg(RM_MENU_OK, 0, ActorId, 0, 0, GetLineVariableText(sParam1))`。
    ///
    /// 断言：帧字段、展开后的文本、cp936 原文逐字节、`SM_MENU_OK(767)` 的 EDCode 尾逐字节。
    /// 注意 `<$46>` **原样**（handler 拼硬编码 `<$GAMEGOLD>` token）——与 oracle 同形。
    #[test]
    fn action_variables_expand_through_messagebox_gbk_and_edcode() {
        const EXPANDED: &str = "服务器:SKY引擎玩家:张三等级:33元宝:<$46>";
        // cp936（硬编码，不用被测编码器自证）：
        // 服务器=B7FE CEF1 C6F7 / 引擎=D2FD C7E6 / 玩家=CDE6 BCD2 / 张三=D5C5 C8FD
        // 等级=B5C8 BCB6 / 元宝=D4AA B1A6
        const EXPECTED_GBK: &[u8] = &[
            0xb7, 0xfe, 0xce, 0xf1, 0xc6, 0xf7, 0x3a, // 服务器:
            0x53, 0x4b, 0x59, 0xd2, 0xfd, 0xc7, 0xe6, // SKY引擎
            0xcd, 0xe6, 0xbc, 0xd2, 0x3a, // 玩家:
            0xd5, 0xc5, 0xc8, 0xfd, // 张三
            0xb5, 0xc8, 0xbc, 0xb6, 0x3a, 0x33, 0x33, // 等级:33
            0xd4, 0xaa, 0xb1, 0xa6, 0x3a, // 元宝:
            0x3c, 0x24, 0x34, 0x36, 0x3e, // <$46>
        ];
        let root = std::env::temp_dir().join(format!("gs-npc-actvar-num-{}", std::process::id()));
        let dir = root.join("Envir").join("MapQuest_def");
        std::fs::create_dir_all(&dir).unwrap();
        // 生产 Envir 文件是 cp936：按 GBK 写盘，走 `NpcHost::load` 的真实解码路径。
        let script = concat!(
            "[@Login]\r\n",
            "#ACT\r\n",
            "messagebox 服务器:<$1>玩家:<$22>等级:<$26>元宝:<$46>\r\n",
        );
        let script_bytes = encoding_rs::GBK.encode(script).0.into_owned();
        std::fs::write(dir.join("QManage.txt"), script_bytes).unwrap();
        let record = QuestNpcRecord {
            map_name: "0".to_string(),
            curr_x: 0,
            curr_y: 0,
            chr_name: "QManage".to_string(),
            npc_flag: 0,
            appr: 0,
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
        };
        let mut rename = move |_min: i32, _max: i32| 1;
        let host = NpcHost::load(&root.join("Envir"), &[record], &[], 40, &mut rename)
            .expect("脚本装载中止");
        assert!(host.failures.is_empty(), "{:?}", host.failures);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "张三".to_string();
        player.level = 33;
        let _ = host.run_login(&mut player).expect("QManage 必须可加载");
        let frame = player
            .frames
            .iter()
            .find(|f| f.ident == mir2_script::engine::actions::RM_MENU_OK)
            .expect("MESSAGEBOX 必须发 RM_MENU_OK 帧");
        assert_eq!(
            frame.msg.as_deref(),
            Some(EXPANDED),
            "数字码在动作参数里展开；未接线的 `<$46>` 原样"
        );
        let gbk = encoding_rs::GBK.encode(EXPANDED).0.into_owned();
        assert_eq!(gbk, EXPECTED_GBK, "cp936 展开后文本逐字节");
        let wire = crate::smframe::sm_menu_ok(frame.n_param1, &gbk);
        assert_eq!(
            &wire[12..],
            mir2_protocol::edcode::encode(EXPECTED_GBK).as_slice(),
            "767 尾 = EDCode.EncodeString(GBK 展开后文本) 逐字节"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// **动作参数（生产入口 → GBK → EDCode 尾逐字节）**：`messagebox` 经解析器 →
    /// `ActionOfMessageBox`（`ExecutionProcessingSys.cs:3416`）→
    /// `SendMsg(RM_MENU_OK, 0, ActorId, 0, 0, GetLineVariableText(sParam1))`。
    ///
    /// 断言：帧字段、文本**原样**（命名变量不展开）、cp936 原文逐字节、
    /// `SM_MENU_OK(767)` 的 EDCode 尾逐字节。走生产函数（`NpcHost::load` → `run_login` →
    /// `smframe::sm_menu_ok`），不碰字段。
    #[test]
    fn action_parameters_stay_literal_through_messagebox_gbk_and_edcode() {
        const TEXT: &str = "玩家:<$USERNAME>元宝:<$GAMEGOLD>";
        // cp936：玩家 = CDE6 BCD2；元宝 = D4AA B1A6；其余 ASCII。
        const EXPECTED_GBK: &[u8] = &[
            0xcd, 0xe6, 0xbc, 0xd2, 0x3a, // 玩家:
            0x3c, 0x24, 0x55, 0x53, 0x45, 0x52, 0x4e, 0x41, 0x4d, 0x45, 0x3e, // <$USERNAME>
            0xd4, 0xaa, 0xb1, 0xa6, 0x3a, // 元宝:
            0x3c, 0x24, 0x47, 0x41, 0x4d, 0x45, 0x47, 0x4f, 0x4c, 0x44, 0x3e, // <$GAMEGOLD>
        ];
        let root = std::env::temp_dir().join(format!("gs-npc-actvar-{}", std::process::id()));
        let dir = root.join("Envir").join("MapQuest_def");
        std::fs::create_dir_all(&dir).unwrap();
        // 生产 Envir 文件是 cp936：按 GBK 写盘，走 `NpcHost::load` 的真实解码路径。
        let script = concat!(
            "[@Login]\r\n",
            "#ACT\r\n",
            "messagebox 玩家:<$USERNAME>元宝:<$GAMEGOLD>\r\n",
        );
        let script_bytes = encoding_rs::GBK.encode(script).0.into_owned();
        std::fs::write(dir.join("QManage.txt"), script_bytes).unwrap();
        let record = QuestNpcRecord {
            map_name: "0".to_string(),
            curr_x: 0,
            curr_y: 0,
            chr_name: "QManage".to_string(),
            npc_flag: 0,
            appr: 0,
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
        };
        let mut rename = move |_min: i32, _max: i32| 1;
        let host = NpcHost::load(&root.join("Envir"), &[record], &[], 40, &mut rename)
            .expect("脚本装载中止");
        assert!(host.failures.is_empty(), "{:?}", host.failures);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "张三".to_string();
        player.game_gold = 4242;
        player.level = 33;
        let _ = host.run_login(&mut player).expect("QManage 必须可加载");
        let frame = player
            .frames
            .iter()
            .find(|f| f.ident == mir2_script::engine::actions::RM_MENU_OK)
            .expect("MESSAGEBOX 必须发 RM_MENU_OK 帧");
        assert_eq!(frame.w_param, 0);
        assert_eq!(frame.n_param1, player.actor_id(), "nParam1 = ActorId");
        assert_eq!(frame.n_param2, 0);
        assert_eq!(frame.n_param3, 0);
        assert_eq!(
            frame.msg.as_deref(),
            Some(TEXT),
            "动作参数里命名变量原样（ProcessingBase.GetVariableText 不展开）"
        );
        let gbk = encoding_rs::GBK.encode(TEXT).0.into_owned();
        assert_eq!(gbk, EXPECTED_GBK, "cp936 原文逐字节");
        let wire = crate::smframe::sm_menu_ok(frame.n_param1, &gbk);
        assert_eq!(
            &wire[12..],
            mir2_protocol::edcode::encode(EXPECTED_GBK).as_slice(),
            "767 尾 = EDCode.EncodeString(GBK 原文) 逐字节"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// **说词展开（生产入口 → GBK → EDCode 尾逐字节）**：走
    /// [`MerchantScriptBook::goto_label`]（`lib.rs` 点击 `@main` 用的同一条生产函数）。
    ///
    /// 两支说词各一条标签：
    /// ① `@main` 以变量开头 ⇒ 7 个变量全部展开，断言文本 / `ChrName + '/' + 说词` 的
    ///    cp936 原文 / `SM_MERCHANTSAY(643)` 的 EDCode 尾；
    /// ② `@dice` 以链接开头（r7 赌场页形状）⇒ oracle 字面循环卡在链接上，整条（含
    ///    `<$GAMEGOLD>`）**原样上线**——行为等价，不是缺陷。
    ///
    /// 牙：删 `$GAMEGOLD` 分支 ⇒ ① 红；把循环改成前进扫描 ⇒ ② 红。
    #[test]
    fn say_variables_expand_through_merchant_goto_gbk_and_edcode() {
        const SAY: &str = "玩家:<$USERNAME> 等级:<$LEVEL> 元宝:<$GAMEGOLD> 积分:<$GAMEPOINT> 声望:<$CREDITPOINT> 转生:<$RELEVEL> 槽:<$STR(M9)>";
        const EXPANDED: &str = "玩家:张三 等级:33 元宝:4242 积分:7 声望:11 转生:2 槽:88";
        // r7 赌场页形状：首 token 是链接 ⇒ 后面全部原样。
        const DICE: &str = "<开始-下注/@kaiz>\\ \\ 您当前的元宝为:<$GAMEGOLD>个";
        // "赌场/" + EXPANDED 的 cp936 字节（硬编码，不用被测编码器自证）。
        const EXPECTED_GBK: &[u8] = &[
            0xb6, 0xc4, 0xb3, 0xa1, 0x2f, 0xcd, 0xe6, 0xbc, 0xd2, 0x3a, 0xd5, 0xc5, 0xc8, 0xfd,
            0x20, 0xb5, 0xc8, 0xbc, 0xb6, 0x3a, 0x33, 0x33, 0x20, 0xd4, 0xaa, 0xb1, 0xa6, 0x3a,
            0x34, 0x32, 0x34, 0x32, 0x20, 0xbb, 0xfd, 0xb7, 0xd6, 0x3a, 0x37, 0x20, 0xc9, 0xf9,
            0xcd, 0xfb, 0x3a, 0x31, 0x31, 0x20, 0xd7, 0xaa, 0xc9, 0xfa, 0x3a, 0x32, 0x20, 0xb2,
            0xdb, 0x3a, 0x38, 0x38,
        ];
        let book = merchant_book(8, "赌场", 100, &[("@main", SAY), ("@dice", DICE)]);
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.chr_name = "张三".to_string();
        p.level = 33;
        p.game_gold = 4242;
        p.game_point = 7;
        p.credit_point = 11;
        p.re_level = 2;
        p.set_mnmval(9, 88);
        let says = book
            .goto_label(8, &mut p, "@main", false)
            .expect("商人必须可解析");
        assert_eq!(says.len(), 1);
        assert_eq!(
            says[0].raw_msg, EXPANDED,
            "$ 变量按 oracle 表展开（首 token 是变量 ⇒ 隐式前进）"
        );
        let gbk = merchant_say_gbk(&says[0].npc_name, &says[0].raw_msg);
        assert_eq!(gbk, EXPECTED_GBK, "ChrName + '/' + 说词的 cp936 原文逐字节");
        // `SM_MERCHANTSAY` 头 12B + `EDCode.EncodeString(GBK 原文)`（`PlayObject.Message.cs:1724`）。
        let frame = crate::smframe::sm_merchantsay(8, 0, 0, &gbk);
        assert_eq!(
            &frame[12..],
            mir2_protocol::edcode::encode(EXPECTED_GBK).as_slice(),
            "643 尾 = EDCode.EncodeString(GBK 原文) 逐字节"
        );
        // ② 链接开头 ⇒ oracle 不前进循环卡死在首 token ⇒ 整条原样（含 `<$GAMEGOLD>`）。
        let dice = book
            .goto_label(8, &mut p, "@dice", false)
            .expect("商人必须可解析");
        assert_eq!(dice.len(), 1);
        assert_eq!(
            dice[0].raw_msg, DICE,
            "链接开头 ⇒ 变量原样上线（oracle 行为）"
        );
    }

    /// **复验 Important 2（生产路径）**：脚本 `#ACT` 的 `MOV/INC/DEC` 经引擎落到
    /// `ScriptPlayer::set_*`，随后 `#SAY` 的 `<$STR(...)>` 必须展开成写入值。
    ///
    /// 走「文件解析 → `Engine::goto_label` → setter → `GetLineVariableText`」，**不碰字段**。
    /// oracle `GotoLableQuestActionProcess` 对**已注册动作**执行一条即 return
    /// （`ScriptEngine.cs:884-893` 的 `GotoLableQuestActionProcess`）⇒ 每条动作各放一个 `#IF/#ACT/#SAY` procedure。
    /// 红检：删任一 `NpcPlayer::set_*` 覆写 ⇒ 对应槽回落到空默认（`0`/`""`）⇒ 本用例红。
    #[test]
    fn str_slots_set_by_script_actions_reach_say_text() {
        let root = std::env::temp_dir().join(format!("gs-npc-str-{}", std::process::id()));
        let dir = root.join("Envir").join("MapQuest_def");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("QManage.txt"),
            concat!(
                "[@Login]\r\n",
                "#ACT\r\n",
                "MOV D4 22\r\n",
                "#SAY\r\n",
                "D4=<$STR(D4)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "MOV M9 33\r\n",
                "#SAY\r\n",
                "M9=<$STR(M9)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "INC M9 1\r\n",
                "#SAY\r\n",
                "M9b=<$STR(M9)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "MOV N5 66\r\n",
                "#SAY\r\n",
                "N5=<$STR(N5)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "MOV S9 S9v\r\n",
                "#SAY\r\n",
                "S9=<$STR(S9)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "MOV G5 55\r\n",
                "#SAY\r\n",
                "G5=<$STR(G5)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "DEC G5 5\r\n",
                "#SAY\r\n",
                "G5b=<$STR(G5)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "MOV I3 44\r\n",
                "#SAY\r\n",
                "I3=<$STR(I3)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "MOV A5 A5v\r\n",
                "#SAY\r\n",
                "A5=<$STR(A5)>|\r\n",
                "#IF\r\n",
                "#ACT\r\n",
                "MOV G12 12\r\n",
                "#SAY\r\n",
                "G12=<$STR(G12)>\r\n",
            ),
        )
        .unwrap();
        let record = QuestNpcRecord {
            map_name: "0".to_string(),
            curr_x: 0,
            curr_y: 0,
            chr_name: "QManage".to_string(),
            npc_flag: 0,
            appr: 0,
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
        };
        let mut rename = move |_min: i32, _max: i32| 1;
        let host = NpcHost::load(&root.join("Envir"), &[record], &[], 40, &mut rename)
            .expect("脚本装载中止");
        assert!(host.failures.is_empty(), "{:?}", host.failures);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        let says = host.run_login(&mut player).expect("QManage 必须可加载");
        assert_eq!(says.len(), 1);
        assert_eq!(
            says[0].raw_msg,
            concat!(
                "D4=22|M9=34|M9b=34|N5=66|S9=S9v|G5=50|G5b=50|",
                "I3=44|A5=A5v|G12=12"
            ),
            "MOV/INC/DEC 写入的 $STR 槽必须在 #SAY 里取到"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    // ─────────── 卡 `openmir2-gm-script-host-seam`（T-210）：GMEXECUTE 宿主跳线 ───────────

    /// `GMEXECUTE`（`ExecutionCode.GmExecute = 229`）的动作记录。
    fn gmexec_action(param1: &str, param2: &str, param3: &str) -> QuestActionInfo {
        QuestActionInfo {
            n_cmd_code: 229,
            s_param1: param1.to_string(),
            s_param2: param2.to_string(),
            s_param3: param3.to_string(),
            ..QuestActionInfo::default()
        }
    }

    fn script_with_actions(label: &str, actions: Vec<QuestActionInfo>) -> ScriptInfo {
        ScriptInfo {
            is_quest: false,
            quest_info: Default::default(),
            record_list: vec![SayingRecord {
                s_label: label.to_string(),
                procedure_list: vec![SayingProcedure {
                    condition_list: Vec::new(),
                    action_list: actions,
                    else_action_list: Vec::new(),
                    s_say_msg: String::new(),
                    s_else_say_msg: String::new(),
                }],
                bo_ext_jmp: false,
            }],
            quest_count: 0,
        }
    }

    fn def_with_actions(chr_name: &str, label: &str, actions: Vec<QuestActionInfo>) -> NpcDef {
        NpcDef {
            chr_name: chr_name.to_string(),
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
            scripts: vec![script_with_actions(label, actions)],
            loaded: true,
            actor_id: 1,
        }
    }

    /// `RM_SYSMESSAGE` 投影的 `(正文, FColor, BColor)`（按入队序）。
    fn sys_frames(frames: &[SendMsg]) -> Vec<(&str, i32, i32)> {
        frames
            .iter()
            .filter(|f| f.ident == i32::from(mir2_protocol::messages::RM_SYSMESSAGE))
            .map(|f| (f.msg.as_deref().unwrap_or(""), f.n_param1, f.n_param2))
            .collect()
    }

    /// 跑一次 `@Login`：脚本里只有一条 `GMEXECUTE` 动作，宿主按生产同法装 GM 跳线。
    ///
    /// 返回 `(脚本帧, 执行后的会话 Permission, 跳线登记, 直发帧)`。
    fn run_login_gm(
        chr_name: &str,
        entering_permission: u8,
        action: QuestActionInfo,
    ) -> (Vec<SendMsg>, u8, Vec<&'static str>, Vec<gmcmd::GmFrame>) {
        let host = host_with(vec![def_with_actions("QManage", "@Login", vec![action])]);
        let guilds = mir2_world_bevy::GuildManager::new();
        let world = gmcmd::GmWorld::new(&guilds);
        let cfg = gmcmd::GmConfig::default();
        let mut sess = gmcmd::GmSession {
            permission: entering_permission,
            ..gmcmd::GmSession::default()
        };
        let mut rng = no_rng();
        let (frames, notes, direct) = {
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = chr_name.to_string();
            player.gm = Some(NpcGm {
                sess: &mut sess,
                cfg: &cfg,
                world,
                pwd_busy: false,
            });
            let _ = host.run_login(&mut player).expect("QManage 必须可解析");
            (
                std::mem::take(&mut player.frames),
                std::mem::take(&mut player.gm_notes),
                std::mem::take(&mut player.gm_direct_frames),
            )
        };
        (frames, sess.permission, notes, direct)
    }

    /// ① 抬权后命令真执行（载体 = 已实现的 `@禁言`）：**零帧**（扫盲卡
    /// `openmir2-gm-systemshare-null-sweep`，X1 F1 同款运行层真相——`ShutupCommand.cs:30`
    /// `EnterCriticalSection(SystemShare.DenySayMsgList)` 对 null 表即 NRE ⇒ 被
    /// `PlayObject.Chat.cs:402` 顶层 catch 吞 ⇒ `:56` 红字真机不可达）。
    /// 牙 #1：删掉 `actions.rs` 的 `set_permission(10)` ⇒ 本用例变 `权限不够!!!` 必红。
    #[test]
    fn gmexecute_seam_shutup_self_emits_exactly_one_sysmsg() {
        // `sParam2 = Self`（OrdinalIgnoreCase）⇒ 角色名「新人」，与部署 `@Login` 的调用同形。
        let (frames, permission, notes, direct) =
            run_login_gm("新人", 0, gmexec_action("禁言", "self", "10000"));
        assert!(
            frames.is_empty(),
            "真机零帧：命令体 :30 触 null 表即 NRE，红字回执不可达"
        );
        assert!(
            notes
                .iter()
                .any(|n| n.contains("声明即 null") && n.contains("零帧")),
            "零帧必须登记 NRE 触点：{notes:?}"
        );
        assert!(direct.is_empty(), "`@禁言` 无 `SendDefMessage` 直发帧");
        assert_eq!(permission, 0, "抬权必须还回进入前的值");
    }

    /// ⑤ 目标解析：`self`（→ 角色名）与显式名字两条路（真机均零帧，见
    /// `gmexecute_seam_shutup_self_emits_exactly_one_sysmsg`；这里钉「两条路都命中命令体」）。
    #[test]
    fn gmexecute_seam_target_resolution_self_and_explicit_name() {
        // `self`：`sParam2` 按 `OrdinalIgnoreCase` 折成 `ChrName`。
        let (via_self, _, notes_self, _) =
            run_login_gm("新人", 0, gmexec_action("禁言", "Self", "30"));
        assert!(via_self.is_empty(), "真机零帧");
        assert!(notes_self
            .iter()
            .any(|n| n.contains("声明即 null") && n.contains("零帧")));
        // 显式名字：原样进命令行（`@禁言 张三 30`），不回填角色名；同样零帧。
        let (via_name, _, notes_name, _) =
            run_login_gm("新人", 0, gmexec_action("禁言", "张三", "30"));
        assert!(via_name.is_empty(), "显式名同样零帧");
        assert!(notes_name
            .iter()
            .any(|n| n.contains("声明即 null") && n.contains("零帧")));
    }

    /// ② `finally` 还原：进入前的值 **7** ⇒ 执行后仍是 7（不是 0）。帧面为零帧
    /// （`@禁言` 真机零帧，见 `gmexecute_seam_shutup_self_emits_exactly_one_sysmsg`）。
    ///
    /// oracle `:4938` 是 `byte btOldPermission = playerActor.Permission`——还原的是**进入前的值**。
    #[test]
    fn gmexecute_seam_restores_entering_permission_seven() {
        let (frames, permission, notes, _) =
            run_login_gm("新人", 7, gmexec_action("禁言", "self", "5"));
        assert!(frames.is_empty(), "真机零帧");
        assert!(notes
            .iter()
            .any(|n| n.contains("声明即 null") && n.contains("零帧")));
        assert_eq!(permission, 7, "还原到进入前的 7，不是常量 0");
    }

    /// ② 第二个进入值 **10** ⇒ 执行后仍是 10（幂等：抬权不把 10 变成别的）。帧面为零帧。
    #[test]
    fn gmexecute_seam_restores_entering_permission_ten() {
        let (frames, permission, notes, _) =
            run_login_gm("新人", 10, gmexec_action("禁言", "self", "5"));
        assert!(frames.is_empty(), "真机零帧");
        assert!(notes
            .iter()
            .any(|n| n.contains("声明即 null") && n.contains("零帧")));
        assert_eq!(permission, 10);
    }

    /// ④ 未抬权时同一命令仍是 `权限不够!!!`：抬权只发生在 `GMEXECUTE` 动作里，不泄漏成全局。
    ///
    /// 直接调跳线（不经动作，`Permission` 保持进入值 0）⇒ `GameCommand.cs:37-39` 的权限门。
    #[test]
    fn gmexecute_seam_without_lift_is_permission_too_low() {
        let guilds = mir2_world_bevy::GuildManager::new();
        let world = gmcmd::GmWorld::new(&guilds);
        let cfg = gmcmd::GmConfig::default();
        let mut sess = gmcmd::GmSession::default();
        let mut rng = no_rng();
        let (frames, permission) = {
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = "新人".to_string();
            player.gm = Some(NpcGm {
                sess: &mut sess,
                cfg: &cfg,
                world,
                pwd_busy: false,
            });
            player.process_user_line_msg("@禁言 新人 30");
            (std::mem::take(&mut player.frames), player.permission())
        };
        assert_eq!(
            sys_frames(&frames),
            vec![("权限不够!!!", 0xFF, 0x38)],
            "未抬权 ⇒ 命令体零贡献，只有权限门那一条"
        );
        assert_eq!(permission, 0);
        assert_eq!(sess.permission, 0, "跳线不写权限");
    }

    /// ③ 命令内部出错（未知命令的回落支）仍然还原：两条 Red（`未知命令:` + 回落）。
    ///
    /// oracle `PlayObject.Chat.cs:368-400`：`CommandSystem.Execute` 返回 false ⇒ 第二条
    /// `@{sCMD}此命令不正确，或没有足够的权限!!!`。异常/失败路径也必须走 `finally`。
    #[test]
    fn gmexecute_seam_unknown_command_still_restores_permission() {
        let (frames, permission, ..) =
            run_login_gm("新人", 3, gmexec_action("NoSuchCmd", "x", "1"));
        let texts: Vec<&str> = sys_frames(&frames).into_iter().map(|(t, ..)| t).collect();
        assert_eq!(
            texts,
            vec![
                "未知命令: NoSuchCmd x 1",
                "@@NoSuchCmd此命令不正确，或没有足够的权限!!!"
            ],
            "两个字段都逐字节（`CommandSystem.cs:185-188` + `Chat.cs:400`）"
        );
        assert_eq!(permission, 3, "失败路径同样还原到进入前的 3");
    }

    /// 拦截层：会话在密码状态机里时，跳线**不执行**命令体（oracle `Chat.cs:241-362` 先于 `@` 支）。
    #[test]
    fn gmexecute_seam_is_blocked_by_password_state_machine() {
        let guilds = mir2_world_bevy::GuildManager::new();
        let world = gmcmd::GmWorld::new(&guilds);
        let cfg = gmcmd::GmConfig::default();
        let mut sess = gmcmd::GmSession::default();
        let mut rng = no_rng();
        {
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = "新人".to_string();
            player.gm = Some(NpcGm {
                sess: &mut sess,
                cfg: &cfg,
                world,
                pwd_busy: true,
            });
            // 有桥时 `player.permission` 是死字段（读写走 `GmSession.permission`）——
            // 本用例只依赖 `pwd_busy`，不再做无效赋值（reviewer-6 M-3）。
            player.process_user_line_msg("@禁言 新人 30");
            assert!(player.frames.is_empty(), "命令体不得执行（无任何帧）");
            assert_eq!(player.gm_notes.len(), 1, "登记被密码支吃掉的路径");
        }
        assert_eq!(sess.permission, 0);
    }

    /// **followups #2（B3 P3）**：脚本桥 `GMEXECUTE @fdgh56j` 翻转说话者 `CanMasterRecall`
    /// 后，必须把执行时活值写回共享 `RefCell` 视图（oracle 执行时读 `PlayObject` 字段本身；
    /// 同一脚本后续 `GMEXECUTE @jkt76` 读这份视图）。
    #[test]
    fn gmexecute_refreshes_live_master_can_recall_view_after_toggle() {
        let guilds = mir2_world_bevy::GuildManager::new();
        let mut can = std::collections::HashMap::new();
        can.insert("新人".to_string(), false);
        let can = std::cell::RefCell::new(can);
        let world = gmcmd::GmWorld::new(&guilds)
            .with_speaker("新人")
            .with_master_can_recall(&can);
        let cfg = gmcmd::GmConfig::default();
        let mut sess = gmcmd::GmSession {
            permission: 10,
            ..gmcmd::GmSession::default()
        };
        let mut rng = no_rng();
        {
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = "新人".to_string();
            player.gm = Some(NpcGm {
                sess: &mut sess,
                cfg: &cfg,
                world,
                pwd_busy: false,
            });
            player.process_user_line_msg("@fdgh56j");
        }
        assert!(sess.can_master_recall, "@fdgh56j 翻转会话位");
        assert_eq!(
            can.borrow().get("新人"),
            Some(&true),
            "执行后视图已刷新为活值（同脚本后续 @jkt76 读它）"
        );
    }

    /// 「无泄漏」探针（reviewer-6 I-2）：脚本抬权执行后，**客户端直呼**同一条 perm-10 命令
    /// 仍必须被权限门挡住 —— 读的是同一个 `GmSession.permission`。
    ///
    /// 这是窗口判据的代码侧镜像：客户端 `@` 走 `handle_say` → `gmcmd::execute`，
    /// 权限取 `sg.gm.permission`；GMEXECUTE 的抬权写的是同一个字段 ⇒ 若还原失败，
    /// 下面这条直呼会真的执行并回命令体文本（`@禁言` 真机零帧，见扫盲卡
    /// `openmir2-gm-systemshare-null-sweep`；而不是 `权限不够!!!`）。
    #[test]
    fn gmexecute_seam_does_not_leak_permission_to_client_commands() {
        let host = host_with(vec![def_with_actions(
            "QManage",
            "@Login",
            vec![gmexec_action("禁言", "self", "10000")],
        )]);
        let guilds = mir2_world_bevy::GuildManager::new();
        let world = gmcmd::GmWorld::new(&guilds);
        let cfg = gmcmd::GmConfig::default();
        let mut sess = gmcmd::GmSession::default();
        let mut rng = no_rng();
        {
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = "新人".to_string();
            player.gm = Some(NpcGm {
                sess: &mut sess,
                cfg: &cfg,
                world,
                pwd_busy: false,
            });
            let _ = host.run_login(&mut player).expect("QManage 必须可解析");
            // 脚本路径真机零帧（`@禁言` 触 null 表 NRE，见扫盲卡）——但命令**确实命中**
            // （notes 有登记），非权限门挡下。
            assert!(player.frames.is_empty(), "真机零帧");
            assert!(
                player
                    .gm_notes
                    .iter()
                    .any(|n| n.contains("声明即 null") && n.contains("零帧")),
                "脚本路径确实执行了命令体：{:?}",
                player.gm_notes
            );
        }
        assert_eq!(sess.permission, 0, "脚本路径结束后会话权限已还原");
        // 客户端直呼：应停在权限门（若 10 泄漏到会话态，这里会真的执行）。
        let direct = gmcmd::execute(&mut sess, &cfg, &world, "@禁言 新人 30");
        assert_eq!(direct.msgs.len(), 1);
        assert_eq!(direct.msgs[0].text, "权限不够!!!");
        assert_eq!(sess.permission, 0);
    }

    /// 未接线（`gm == None`）⇒ 保持 `ScriptPlayer` 缺省 no-op（其它构造点/用例零影响）。
    #[test]
    fn gmexecute_seam_without_bridge_is_noop() {
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.set_permission(4);
        assert_eq!(player.permission(), 4, "无桥时读写快照字段");
        player.process_user_line_msg("@禁言 新人 30");
        assert!(player.frames.is_empty());
        assert!(player.gm_notes.is_empty());
        assert!(player.gm_direct_frames.is_empty());
    }
    /// **I-3（review `ac78b56a`）**：`CHECKNAMEDATELIST` 的两参 `GetEnvirFilePath` 口径。
    ///
    /// oracle `ConditionProcessingSys.cs:642` 调 `SystemShare.GetEnvirFilePath(normNpc.Path, sParam1)`
    /// （`M2Share.cs:1979-1982` 的 `GetEnvirFilePath`）：`sParam1` 以 `..` 开头 ⇒ **忽略 NPC 路径**、剥前 3 字符后拼 Envir 根；
    /// 否则才拼 `Envir/<npc.Path>/<sParam1>`。部署形态 `..\QuestDiary\月卡\月卡记录.txt` 来自
    /// `MapQuest_def/QManage.txt` 的 `#CALL` 链（QManage = HostNpc 漏斗）。
    ///
    /// 牙：把同一份名单只放在「先拼再单参」会指向的 `Envir/MapQuest_def../…` ⇒ 必须 miss。
    #[test]
    fn host_npc_envir_root_check_name_date_list_uses_two_arg_envir_path() {
        let root = std::env::temp_dir().join(format!("gs-envir-2arg-{}", std::process::id()));
        let envir = root.join("Envir");
        let good = envir.join("QuestDiary").join("月卡");
        std::fs::create_dir_all(&good).unwrap();
        let file = good.join("月卡记录.txt");
        std::fs::write(
            &file,
            mir2_script::textfile::encode_gb2312("hero\t2020-01-01\r\n"),
        )
        .unwrap();
        let makes = || NpcDef {
            chr_name: "QManage".to_string(),
            file_path: "MapQuest_def".to_string(),
            script_name: Some("QManage".to_string()),
            is_hide: true,
            is_quest: false,
            loaded: true,
            actor_id: 0,
            scripts: vec![mir2_script::ScriptInfo {
                is_quest: false,
                quest_info: Default::default(),
                record_list: vec![mir2_script::SayingRecord {
                    s_label: "@main".to_string(),
                    procedure_list: vec![mir2_script::SayingProcedure {
                        condition_list: vec![mir2_script::QuestConditionInfo {
                            cmd_code: 144, // `CHECKNAMEDATELIST` / `CHECKUSERDATE`
                            s_param1: r"..\QuestDiary\月卡\月卡记录.txt".to_string(),
                            s_param2: ">".to_string(),
                            s_param3: "30".to_string(),
                            s_param4: "p0".to_string(),
                            s_param5: "p1".to_string(),
                            ..Default::default()
                        }],
                        action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 31,
                            n_param1: 5,
                            s_param2: "hit".to_string(),
                            ..Default::default()
                        }],
                        else_action_list: vec![mir2_script::QuestActionInfo {
                            n_cmd_code: 31,
                            n_param1: 5,
                            s_param2: "miss".to_string(),
                            ..Default::default()
                        }],
                        s_say_msg: String::new(),
                        s_else_say_msg: String::new(),
                    }],
                    bo_ext_jmp: false,
                }],
                quest_count: 0,
            }],
        };
        let run = |envir_root: std::path::PathBuf| {
            let host = NpcHost {
                envir_root,
                defs: vec![std::rc::Rc::new(makes())],
                failures: Vec::new(),
                goto_count_limit: 40,
            };
            let mut rng = |_v: i32| 0;
            let mut player = NpcPlayer::empty(&mut rng);
            player.chr_name = "hero".to_string();
            let _ = host.goto_label("QManage", &mut player, "@main", false);
            player
                .frames
                .iter()
                .filter_map(|f| f.msg.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            run(envir.clone()),
            vec!["hit".to_string()],
            "两参口径：.. 前缀忽略 NPC 路径"
        );
        // 牙（正向即牙）：旧写法「先拼 MapQuest_def..\… 再单参」不以两个点开头 ⇒ 不剥离
        // ⇒ 指向不存在的路径 ⇒ 本断言在修复前必红。这里再补一条「文件不在 ⇒ miss」的对照。
        std::fs::remove_file(&file).unwrap();
        assert_eq!(
            run(envir.clone()),
            vec!["miss".to_string()],
            "文件不在 ⇒ miss（fail-closed，不猜）"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// **M-1 回归（review `ac78b56a`）**：商人 `MerchantScriptBook` 不注入 Envir 根
    /// （`goto_label` 传 `None`）⇒ `CHECKNAMELIST` 按「文件不存在」恒假、且**不写盘**。
    ///
    /// 与 `HostNpc` 漏斗（有注入）相对照，钉住两条漏斗的差异不被后续改动抹平。
    #[test]
    fn merchant_script_book_without_envir_root_keeps_check_name_list_false() {
        let root = std::env::temp_dir().join(format!("gs-merchant-none-{}", std::process::id()));
        let envir = root.join("Envir");
        std::fs::create_dir_all(&envir).unwrap();
        let list = envir.join("MerchantList.txt");
        let mut book = MerchantScriptBook::new(30);
        book.insert(MerchantNpc {
            def: std::rc::Rc::new(NpcDef {
                chr_name: "商人".to_string(),
                file_path: "Market_Def".to_string(),
                script_name: Some("挂机商-0103".to_string()),
                is_hide: false,
                is_quest: false,
                loaded: true,
                actor_id: 4242,
                scripts: vec![mir2_script::ScriptInfo {
                    is_quest: false,
                    quest_info: Default::default(),
                    record_list: vec![mir2_script::SayingRecord {
                        s_label: "@main".to_string(),
                        procedure_list: vec![mir2_script::SayingProcedure {
                            condition_list: vec![mir2_script::QuestConditionInfo {
                                cmd_code: 36, // `CHECKNAMELIST`
                                s_param1: r"..\MerchantList.txt".to_string(),
                                ..Default::default()
                            }],
                            action_list: vec![mir2_script::QuestActionInfo {
                                n_cmd_code: 31,
                                n_param1: 5,
                                s_param2: "hit".to_string(),
                                ..Default::default()
                            }],
                            else_action_list: vec![mir2_script::QuestActionInfo {
                                n_cmd_code: 31,
                                n_param1: 5,
                                s_param2: "miss".to_string(),
                                ..Default::default()
                            }],
                            s_say_msg: String::new(),
                            s_else_say_msg: String::new(),
                        }],
                        bo_ext_jmp: false,
                    }],
                    quest_count: 0,
                }],
            }),
            price_rate: 100,
            castle: None,
            map_name: "0103".to_string(),
            curr_x: 9,
            curr_y: 12,

            envir_root: None,
        });
        // 名单**存在且命中**——但商人漏斗没有 Envir 根 ⇒ 恒 miss。
        std::fs::write(&list, "hero\r\n").unwrap();
        let mut rng = |_v: i32| 0;
        let mut player = NpcPlayer::empty(&mut rng);
        player.chr_name = "hero".to_string();
        let _ = book
            .goto_label(4242, &mut player, "@main", false)
            .expect("商人脚本在表里");
        let msgs: Vec<String> = player.frames.iter().filter_map(|f| f.msg.clone()).collect();
        assert_eq!(
            msgs,
            vec!["miss".to_string()],
            "无 Envir 根 ⇒ CHECKNAMELIST 恒假"
        );
        assert_eq!(
            std::fs::read(&list).unwrap(),
            b"hero\r\n".to_vec(),
            "不写盘"
        );
        std::fs::remove_dir_all(&root).ok();
    }
    /// **F3 牙 a（队首-only 去重的「说词挡住」形态）**：说词（优先级 1）在队首时，
    /// `SendUpdateMsg` 的循环永远 peek 到说词 ⇒ 旧 `GAMEGOLDCHANGED`(148) **保留**，
    /// 只追加新帧 ⇒ 共 2 条。
    ///
    /// 红检（改坏必红）：把 `game_gold_changed` 的队首-only 去重回退成旧
    /// `frames.retain(|f| f.ident != ident)`（全删）⇒ 只剩新帧 1 条 ⇒ 断言必红。
    #[test]
    fn gold_dedupe_keeps_old_frame_when_says_blocks_queue_head() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        p.send_msg(
            i32::from(mir2_protocol::messages::RM_MERCHANTSAY),
            0,
            0,
            0,
            0,
            Some("说词"),
        );
        p.send_msg(
            i32::from(mir2_protocol::messages::RM_GAMEGOLDCHANGED),
            0,
            0,
            0,
            0,
            Some(""),
        );
        p.game_gold_changed();
        let golds = p
            .frames
            .iter()
            .filter(|f| f.ident == i32::from(mir2_protocol::messages::RM_GAMEGOLDCHANGED))
            .count();
        assert_eq!(
            golds, 2,
            "说词挡住队首 ⇒ 旧 GAMEGOLD 保留 + 新帧 = 2（retain 全删会得 1）"
        );
    }

    /// **F3 牙 b（P-1 边界：3 条队首同 ident）**：oracle `SendUpdateMsg` 的
    /// `Count <= i` 预算在 3 条队首同 ident 时删 `ceil(3/2)=2`、留 1，再入队 1 ⇒ 共 2 条。
    /// 旧实现只把**最后一次** dequeue 的下标从 `frames` 删掉 ⇒ 留 3 条。
    ///
    /// 红检（改坏必红）：把 `victims: Vec<usize>` 倒序删改回「只删最后一条」⇒ 本用例必红。
    #[test]
    fn gold_dedupe_three_queue_head_entries_match_oracle_budget() {
        let mut rng = no_rng();
        let mut p = NpcPlayer::empty(&mut rng);
        for _ in 0..3 {
            p.send_msg(
                i32::from(mir2_protocol::messages::RM_GAMEGOLDCHANGED),
                0,
                0,
                0,
                0,
                Some(""),
            );
        }
        p.game_gold_changed();
        let golds = p
            .frames
            .iter()
            .filter(|f| f.ident == i32::from(mir2_protocol::messages::RM_GAMEGOLDCHANGED))
            .count();
        assert_eq!(
            golds, 2,
            "oracle Count<=i: 3 条队首同 ident 删 2 留 1 + 新帧 = 2（旧实现 3）"
        );
    }

    /// `#if CHECKUSEITEM <n>` 的单条条件脚本（`codes.rs` 的 `CHECKUSEITEM` = 110）。
    fn check_use_item_def(where_: &str, say: &str, else_say: &str) -> NpcDef {
        NpcDef {
            chr_name: "铁匠".to_string(),
            file_path: "Market_Def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
            loaded: true,
            actor_id: 1,
            scripts: vec![ScriptInfo {
                is_quest: false,
                quest_info: Default::default(),
                record_list: vec![SayingRecord {
                    s_label: "@t".to_string(),
                    procedure_list: vec![SayingProcedure {
                        condition_list: vec![mir2_script::QuestConditionInfo {
                            cmd_code: 110,
                            s_param1: where_.to_string(),
                            ..Default::default()
                        }],
                        action_list: Vec::new(),
                        else_action_list: Vec::new(),
                        s_say_msg: say.to_string(),
                        s_else_say_msg: else_say.to_string(),
                    }],
                    bo_ext_jmp: false,
                }],
                quest_count: 0,
            }],
        }
    }

    /// **A1 + A2（卡 `openmir2-npcplayer-use-items-upper-bound`）**：`CHECKUSEITEM` 的
    /// 佩戴位上界与读取。
    ///
    /// - 布局等价：oracle `PlayObject.UseItems = new UserItem[13]`
    ///   （`ConditionProcessingSys.cs:4378` 的 `GetUpperBound(0)` = 12）⇒ 本仓
    ///   `USE_ITEMS_LEN` 必须 = 13、覆写后 `use_items_upper_bound()` = 12；
    /// - 位 1（U_WEAPON）有武器 ⇒ 命中页；同位空 ⇒ `#elsesay`（负例：不是「恒真」牙）；
    /// - 越界（13）⇒ oracle 的 `ScriptConditionError` 早退 ⇒ 判假（不得 panic）。
    ///
    /// 牙（红检实测）：删 `use_items_upper_bound` 覆写（回归 trait 缺省 `-1`）⇒
    /// 位 1 有武器那格恒走错误路径 ⇒ 本用例 RED。
    #[test]
    fn check_use_item_in_bound_reads_worn_slot() {
        use mir2_script::engine::ScriptPlayer;
        assert_eq!(crate::ability::USE_ITEMS_LEN, 13, "与 oracle 13 槽等价");
        let mut rng = no_rng();
        let probe = NpcPlayer::empty(&mut rng);
        assert_eq!(
            ScriptPlayer::use_items_upper_bound(&probe),
            12,
            "GetUpperBound(0) = Length-1 = 12（缺省 -1 会让 CHECKUSEITEM 恒假）"
        );

        // 位 1 有武器 ⇒ 命中。
        let host = host_with(vec![check_use_item_def("1", "HIT", "ELSE")]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.use_items[1] = Some(crate::bag::BagItem::new(5001, 207));
        let says = host
            .goto_label("铁匠", &mut player, "@t", false)
            .expect("脚本可解析");
        assert_eq!(says.len(), 1);
        assert_eq!(says[0].raw_msg, "HIT", "位 1 有武器 ⇒ CHECKUSEITEM 判真");

        // 位 1 空 ⇒ #elsesay。
        let host = host_with(vec![check_use_item_def("1", "HIT", "ELSE")]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        let says = host
            .goto_label("铁匠", &mut player, "@t", false)
            .expect("脚本可解析");
        assert_eq!(says[0].raw_msg, "ELSE", "位 1 空 ⇒ 判假");

        // 越界（13 > 12）⇒ ScriptConditionError 早退 ⇒ 判假（不得 panic）。
        let host = host_with(vec![check_use_item_def("13", "HIT", "ELSE")]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.use_items[1] = Some(crate::bag::BagItem::new(5001, 207));
        let says = host
            .goto_label("铁匠", &mut player, "@t", false)
            .expect("脚本可解析");
        assert_eq!(says[0].raw_msg, "ELSE", "越界 ⇒ 错误路径判假");

        // **review N1 边界格**：位 12 = `GetUpperBound(0)`（最高合法位）必须命中——
        // 把早退条件 `>` 变异成 `>=`（错误拒绝最高位）时，本格必须红；
        // 位 0（U_DRESS）为最低合法位，同格覆盖。
        for slot in [12_u16, 0] {
            let host = host_with(vec![check_use_item_def(&slot.to_string(), "HIT", "ELSE")]);
            let mut rng = no_rng();
            let mut player = NpcPlayer::empty(&mut rng);
            player.use_items[usize::from(slot)] = Some(crate::bag::BagItem::new(5001, 207));
            let says = host
                .goto_label("铁匠", &mut player, "@t", false)
                .expect("脚本可解析");
            assert_eq!(
                says[0].raw_msg, "HIT",
                "位 {slot}（合法边界）有武器 ⇒ 必须命中（`>=` 变异在此红）"
            );
        }
    }

    /// **A3（同卡）**：`[@confirmupgrade]` 命中页**逐字节**——C# run4 实测 268B 解码文
    /// （triage 卡 comment `09c813f6`）：第一处 `$USERWEAPON` 展开「木剑」、第二处
    /// （`<请求修炼/@upgradenow>` 行内链接之后）保持**未展开字面量** `「<$USERWEAPON>」`
    /// ——`replace_variable_text` 镜像 C# `IndexOf` 只换第一处，两侧同形。
    ///
    /// 期望帧 = C# 268B 命中页原文照抄（禁改写、禁把第二处也展开）。
    #[test]
    fn confirmupgrade_hit_page_is_byte_exact() {
        const RAW_PAGE: &str = r"你当前想要修炼的是你手中的那把「<$USERWEAPON>」吗？\我想从你的包里取得更多的饰品和黑铁矿石。\如果你有重要的物品，在你寄存在仓库后请回来。\ \<请求修炼/@upgradenow>「<$USERWEAPON>」\ \<在安排好以后再回来/@exit>";
        const CSHARP_268B: &str = r"你当前想要修炼的是你手中的那把「木剑」吗？\我想从你的包里取得更多的饰品和黑铁矿石。\如果你有重要的物品，在你寄存在仓库后请回来。\ \<请求修炼/@upgradenow>「<$USERWEAPON>」\ \<在安排好以后再回来/@exit>";
        let host = host_with(vec![check_use_item_def(
            "1",
            RAW_PAGE,
            "你的手上没拿任何武器",
        )]);
        let mut rng = no_rng();
        let mut player = NpcPlayer::empty(&mut rng);
        player.use_items[1] = Some(crate::bag::BagItem::new(5001, 207));
        player.vars.user_weapon = Some("木剑".to_string());
        let says = host
            .goto_label("铁匠", &mut player, "@t", false)
            .expect("脚本可解析");
        assert_eq!(says.len(), 1);
        assert_eq!(
            says[0].raw_msg, CSHARP_268B,
            "命中页必须逐字节等于 C# 268B 实测（第一处展开、第二处字面量）"
        );
    }
}
