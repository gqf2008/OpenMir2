//! 行会状态机（`GuildInfo` / `GuildManager` 的会话态与成员/封号/公告/联盟/解散）
//! —— M3⑧-实现 4 第①片（卡 `openmir2-m3-guild-state`）。
//!
//! 盘点依据：`mir2-rs/tests/parity/m3/M3⑧公会攻城现状盘点报告-20261013.md` §1.A / §1.B / §1.C / §1.L。
//! oracle 锚（行号均在本仓库 `src/` 内实测）：
//!
//! | 本模块 | oracle |
//! | --- | --- |
//! | [`GuildState::is_member`] | `GuildInfo.cs:161-179`（逐 rank 逐 member，**大小写敏感** `==`） |
//! | [`GuildState::get_rank_name`] | `GuildInfo.cs:485-509`（`string.Compare(..., OrdinalIgnoreCase)==0`，命中即回） |
//! | [`GuildState::get_chief_name`] | `GuildInfo.cs:511-523`（`RankList[0].MemberList[0]`） |
//! | [`GuildState::set_guild_info`] | `GuildInfo.cs:463-484`（`RankList.Count==0` ⇒ 建 rank 1 掌门 + 唯一成员） |
//! | [`GuildState::add_member`] | `GuildInfo.cs:623-652`（找/建 `RankNo==99`，`GuildMemberRank`） |
//! | [`GuildState::del_member`] | `GuildInfo.cs:653-679`（首个 `==` 命中移除 + `UpdateGuildFile`） |
//! | [`GuildState::cancel_guld`] | `GuildInfo.cs:680-698`（单 rank 单成员 + `OrdinalIgnoreCase` ⇒ `BackupGuildFile`） |
//! | [`GuildState::update_rank`] | `GuildInfo.cs:708-993`（返回码 `-1..-7`；**N3**：成功路径 `RankList = 空表`） |
//! | [`GuildState::ally_guild`] / [`GuildState::del_ally_guild`] / [`GuildState::is_ally_guild`] | `GuildInfo.cs:129-159`/`:1007-1019`（`Add` 被注释 ⇒ oracle 恒空；卡 `openmir2-guild-ally-model-write` 按意图臂恢复，缺省不可达见卡面） |
//! | [`GuildState::add_war_guild`] | `GuildInfo.cs:1020-1056`（**N2**：条件反置 ⇒ 未战不生效 / 已战追加重复） |
//! | [`GuildState::end_guild_war`] | `GuildInfo.cs:1058-1061` |
//! | [`GuildState::check_save_guild_file`] | `GuildInfo.cs:525-533`（`BoChanged && >30s` ⇒ 落盘） |
//! | [`GuildState::del_human_obj_member`] | `GuildInfo.cs:534-550`（**附**：`Compare(...)==1` 而非 `!=0`） |
//! | [`GuildState::count`] / [`GuildState::is_full`] | `GuildInfo.cs:1064-1072`（`Count = Σ MemberList.Count`，`IsFull = Count >= GuildMemberMaxLimit`） |
//! | [`GuildManager`] | `GuildManager.cs:19-167`（`AddGuild`/`DelGuild`/`FindGuild`/`MemberOfGuild`/`LoadGuildInfo`/`Run`） |
//! | [`check_guild_name`] | `M2Share.cs:529-545`（**N4**：循环 `i < Length-1` ⇒ 末字符不比黑名单） |
//! | [`GuildState::member_list_text`] | `PlayObject.Operate.cs:1283-1306`（`#RankNo/*RankName/` + 逐成员 + `/`，`>5000` 截断） |
//! | [`GuildState::ref_member_name`] | `GuildInfo.cs:348-364`（逐 rank/成员，仅在线成员 `RefShowName`） |
//! | [`GuildManager::request_guild_war`] | `GuildOfficial.cs:180-199` + `PlayObject.Base.cs:3349-3385`（宣战全链；**N2** 叠加 + 先扣钱后判掌门） |
//!
//! M3⑧-实现 5（卡 `openmir2-m3-guild-war`）在本模块上追加：`ref_member_name`、
//! `GuildWarEvent`/`GuildWarRequest`/`GuildWarOutcome` 与 [`GuildManager::request_guild_war`]
//! （NPC 层 + `PlayObject` 层宣战链）；⑧-4 已落的 N2 `add_war_guild` / `run` / `end_guild_war` 原样复用。
//!
//! ## 照搬的 oracle 怪行为（硬约束 3，不是差异）
//!
//! 1. **N2 `AddWarGuild` 条件反置**（`GuildInfo.cs:1039`）：循环找到战条后把字段写进 **record struct 的副本**
//!    （不写回 `GuildWarList`），再判 `if (warGuild.WarTime > 0)`。⇒ 未在战 ⇒ 返回 `default`（`WarTick=0`）、
//!    **不生效**；已在战 ⇒ 副本 `WarTime>0` ⇒ **再追加一条重复**。本模块照搬（[`GuildState::add_war_guild`]）。
//! 2. **N3 `UpdateRank` 成功即清空成员表**（`GuildInfo.cs:970-971`）：`//RankList = guildRankList;` 被注释，
//!    实际 `RankList = rankListTmp`（空表）⇒ 成功路径把 `ranks` 置空。
//! 3. **N4 `CheckGuildName` 漏比末字符**（`M2Share.cs:536`）：循环上界 `Length-1`。
//! 4. **`DelHumanObj` 的 `Compare(...)==1`**（`GuildInfo.cs:540`）：只命中「大于」，等值/小于都不动。
//! 5. **`GuildAllList` 恒空**（`GuildInfo.cs:1016` 的 `Add` 被注释；加载分支 `:305` 同）：oracle 下
//!    `ally_guild` 只落盘不登记。本仓按卡 `openmir2-guild-ally-model-write`（S3，意图臂）恢复两处
//!    `Add`；缺省不可达（生产无调用点 + `EnableAuthAlly` 恒 false），见卡面证明。
//!
//! 第 1–4 条若将来要「修好」，另开卡；第 5 条（联盟表）已由卡
//! `openmir2-guild-ally-model-write` 按意图臂恢复两处 `Add`（缺省不可达，见卡面）。
//!
//! ## 本片范围（第①片）
//!
//! 只做 **离线 crates/world-bevy 状态机**：数据 + 全部成员/封号/公告/联盟/解散变换 + `GuildManager`，
//! 加 `check_guild_name` + 成员列表文本 + 构造级向量 + 改坏必红。
//! 明确不含：9 个 `CM_GUILD*` 收包派发、`SM_GUILD*` 帧、`MyGuild`/`GuildRankNo` 的角色侧接线、
//! 面板文本（`<KillGuilds>` 里 oracle 直接 `+` record struct 会打出 `WarGuild { Guild = … }` 字面量，
//! 属表现差异登记）、落盘 IO（走 `mir2-data` 的 `GuildStore`，由 第②片 接线）；这些是
//! [`openmir2-m3-guild-state`] 的第②片（写集含 `bins/game-svr`，等 owner 对 bins 串行序裁决）。
//!
//! ## 确定性
//!
//! 本模块**零 RNG、零墙钟**：时间全部来自调用方注入的 `now_tick`（`HUtil32.GetTickCount` 口径，
//! **i32** 与 oracle 的 `int` 一致；生产侧由 `world.clock_ms as i32` 提供）。遍历顺序 = `Vec` 序。

use std::cmp::Ordering;

use mir2_data::guild::{
    GuildConfValues, GuildFileBody, GuildRankRecord, GuildRecord, WarGuildRecord,
};
use mir2_shared::hutil32::{
    dotnet_compare_ordinal_ignore_case, get_valid_str3, str_to_int16, to_upper,
};

/// 行会消息前景色（`GameSvrConf.cs:1542` 初值 0xDB；读取点 `ServerConf.cs:335`）。
pub const GUILD_MSG_F_COLOR_DEFAULT: u8 = 0xDB;
/// 行会消息背景色（`GameSvrConf.cs:1543` 初值 0xFF；读取点 `ServerConf.cs:336`）。
pub const GUILD_MSG_B_COLOR_DEFAULT: u8 = 0xFF;
/// 行会召回时限（`GameSvrConf.cs:1701` 初值 180；读取点 `ServerConf.cs:479`）。
pub const GUILD_RECALL_TIME_DEFAULT: i32 = 180;
/// 封号名长度上限（`GameSvrConf.cs:1720` 初值 16；读取点 `ServerConf.cs:498`）。
pub const GUILD_RANK_NAME_LEN_DEFAULT: u8 = 16;
/// 掌门人封号（`GameSvrConf.cs:1855` 的 `GuildChief`，`SetGuildInfo` 用）。
pub const GUILD_CHIEF_DEFAULT: &str = "掌门人";
/// 普通成员封号（`GameSvrConf.cs:1854` 的 `GuildMemberRank`，`AddMember` 用）。
pub const GUILD_MEMBER_RANK_DEFAULT: &str = "行会成员";
/// `GuildWarTime` 初值（`GameSvrConf.cs:1447`，注释「3 小时」）。
pub const GUILD_WAR_TIME_DEFAULT: i32 = 10_800_000;
/// `GuildMemberMaxLimit` 初值（`GameSvrConf.cs:1721`）。
pub const GUILD_MEMBER_MAX_LIMIT_DEFAULT: i32 = 200;
/// `GuildNameLen` 初值（`GameSvrConf.cs` 的 `GuildNameLen`，现网 `Server.conf` = 15）。
pub const GUILD_NAME_LEN_DEFAULT: u8 = 15;

/// `PlayObject.Operate.cs:1321` 的硬编码门：`MyGuild.RankList.Count < 400`。
pub const GUILD_RANK_LIST_LIMIT: usize = 400;
/// `GuildInfo.cs:527` 的落盘节流：`(GetTickCount() - DwSaveTick) > 30 * 1000`。
pub const GUILD_SAVE_THROTTLE_MS: i32 = 30_000;
/// `GuildInfo.cs:731` 的封号名硬截断：`if (sRankName.Length > 30) sRankName = sRankName[..30]`。
pub const GUILD_RANK_NAME_MAX: usize = 30;
/// `GuildInfo.cs:781` 的单行成员上限：`count >= 10` 即停（`UpdateRank` 的 `while` 内计数）。
pub const GUILD_RANK_MEMBERS_PER_LINE: usize = 10;
/// 普通成员封号号（`GuildInfo.cs:626/637`：`RankNo == 99`）。
pub const GUILD_RANK_NO_MEMBER: i16 = 99;
/// 掌门封号号（`GuildInfo.cs:469`：`RankNo = 1`）。
pub const GUILD_RANK_NO_CHIEF: i16 = 1;
/// `LoadGuildFile` 的分词符：`new char[] { ' ', ',' }`（`GuildInfo.cs:207`）。
pub const GUILD_SPLIT: [char; 2] = [' ', ','];

/// 行会配置（host 从 `crates/data` 的 `GuildCastleConfig` + `GuildConf` 组装；默认值 = `GameSvrConf` 初值）。
///
/// **O-1 三键**（⑧-2 reviewer 从 `ServerConf.cs` 转入本卡）：`guild_msg_f_color`（`:335`）、
/// `guild_msg_b_color`（`:336`）、`guild_recall_time`（`:479`）——⑧ 盘点 §1.K 未列，本卡显式建模。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildConfig {
    /// `[Setup] GuildWarTime`（`ServerConf.cs:644`；缺键默认 `GameSvrConf.cs:1447`）。
    pub guild_war_time: i32,
    /// `[Setup] GuildMemberMaxLimit`（`ServerConf.cs:500`）。
    pub guild_member_max_limit: i32,
    /// `[Setup] GuildRankNameLen`（`ServerConf.cs:498`）。
    pub guild_rank_name_len: u8,
    /// `[Setup] GuildNameLen`（`ServerConf.cs:499`）。
    pub guild_name_len: u8,
    /// `[String] GuildChief`（`GameSvrConf.cs:1855` 的 `GuildChief`；`ServerConf` 无读取点）。
    pub guild_chief: String,
    /// `[String] GuildMemberRank`（`GameSvrConf.cs:1854` 的 `GuildMemberRank`；`ServerConf` 无读取点）。
    pub guild_member_rank: String,
    /// `[Setup] GuildMsgFColor`（`ServerConf.cs:335`）—— **O-1**。
    pub guild_msg_f_color: u8,
    /// `[Setup] GuildMsgBColor`（`ServerConf.cs:336`）—— **O-1**。
    pub guild_msg_b_color: u8,
    /// `[Setup] GuildRecallTime`（`ServerConf.cs:479`）—— **O-1**。
    pub guild_recall_time: i32,
    /// **行会意图臂**（卡 `openmir2-guild-ally-intent`，T-332；D6=A）：`true` = 意图臂。
    ///
    /// 开关在 `mir2_shared::guild_intent`（`MIR2_GUILD_INTENT=intent`，启动期读一次）；
    /// 宿主把结果放进本字段，模型/会话层只读它，不各自读环境变量。
    /// **缺省 `false` = oracle 字面臂**（1044 恒 `-4`、1045 恒 `0`、`@允许联盟` 零帧）。
    pub guild_intent: bool,
    /// **行会战宣战意图臂**（卡 `openmir2-guild-war-intent`，T-334）：`true` = 意图臂。
    ///
    /// 开关在 `mir2_shared::guild_war_intent`（`MIR2_GUILD_WAR_INTENT=intent`，启动期读一次）；
    /// 宿主把结果放进本字段，模型/宿主层只读它，不各自读环境变量。
    /// **缺省 `false` = oracle 字面臂**（N2 反置 / 读档 `WarTime=0` / N6 先扣钱 / type=1 零帧）。
    pub guild_war_intent: bool,
}

impl Default for GuildConfig {
    fn default() -> Self {
        Self {
            guild_war_time: GUILD_WAR_TIME_DEFAULT,
            guild_member_max_limit: GUILD_MEMBER_MAX_LIMIT_DEFAULT,
            guild_rank_name_len: GUILD_RANK_NAME_LEN_DEFAULT,
            guild_name_len: GUILD_NAME_LEN_DEFAULT,
            guild_chief: GUILD_CHIEF_DEFAULT.to_string(),
            guild_member_rank: GUILD_MEMBER_RANK_DEFAULT.to_string(),
            guild_msg_f_color: GUILD_MSG_F_COLOR_DEFAULT,
            guild_msg_b_color: GUILD_MSG_B_COLOR_DEFAULT,
            guild_recall_time: GUILD_RECALL_TIME_DEFAULT,
            guild_intent: false,
            guild_war_intent: false,
        }
    }
}

impl GuildConfig {
    /// 从同一份 `Server.conf` 的 [`mir2_data::guild_castle::GuildCastleConfig`] 映射生产配置
    /// （简报 §8）。
    ///
    /// - `guild_war_time` / `guild_member_max_limit` / `guild_rank_name_len` / `guild_name_len`
    ///   / `guild_chief` / `guild_member_rank` 取同源字段；
    /// - `guild_msg_f_color` / `guild_msg_b_color` / `guild_recall_time` 本仓配置层**尚未解析**
    ///   （`GateConfig` 与 `GuildCastleConfig` 都没有这三键）⇒ 沿用 `GameSvrConf` 初值
    ///   `0xDB` / `0xFF` / `180`（登记，G3 若要判 `SM_GUILDMESSAGE(104)` 必须补 `[Setup]` 三键）。
    #[must_use]
    pub fn from_guild_castle(cfg: &mir2_data::guild_castle::GuildCastleConfig) -> Self {
        Self {
            guild_war_time: cfg.guild_war_time,
            guild_member_max_limit: cfg.guild_member_max_limit,
            guild_rank_name_len: cfg.guild_rank_name_len,
            guild_name_len: cfg.guild_name_len,
            guild_chief: cfg.guild_chief.clone(),
            guild_member_rank: cfg.guild_member_rank.clone(),
            ..Self::default()
        }
    }
}

/// `SystemModule.Data.GuildRank`（`GuildInfo.cs:5-10`）。`members` 只留成员名，
/// oracle 的 `IPlayerActor` 引用由宿主按名解析（第②片）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildRank {
    /// `RankNo`（`1` = 掌门、`99` = 普通成员）。
    pub rank_no: i16,
    /// `RankName`。
    pub rank_name: String,
    /// `MemberList[*].MemberName`。
    pub members: Vec<String>,
}

/// `SystemModule.Data.WarGuild`（`WarGuild.cs`；**record struct** ⇒ `AddWarGuild` 的赋值是副本语义）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WarGuild {
    /// `Guild.GuildName`（oracle 是 `IGuild` 引用，本模块用会名）。
    pub guild_name: String,
    /// `WarTick`。
    pub war_tick: i32,
    /// `WarTime`。
    pub war_time: i32,
}

/// `AddWarGuild` 的返回（含 oracle 在此函数里发出的两条 `SendGuildMsg` 文案）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddWarGuildOutcome {
    /// oracle 返回值（`default` = `war_tick=0`/`war_time=0`）。
    pub result: WarGuild,
    /// `SendGuildMsg` 文案（顺序 = oracle 调用序）。
    pub messages: Vec<String>,
}

/// `GuildManager.Run` 的一行产出（某行会对某敌会到期结束）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildWarEnded {
    /// 本会名。
    pub guild: String,
    /// 敌会名。
    pub enemy: String,
    /// `EndGuildWar` 文案（`SendGuildMsg`）。
    pub message: String,
}

/// `GuildManager.Run` 的落盘原因（`GuildInfo.cs:584-589` 的 `UpdateGuildFile` 与
/// `:525-533` 的 `CheckSaveGuildFile`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuildSaveReason {
    /// `UpdateGuildFile`：置 `BoChanged=true` + `DwSaveTick=now` 后当场落盘。
    UpdateGuildFile,
    /// `CheckSaveGuildFile`：`BoChanged && now-DwSaveTick > 30s` ⇒ 清标记后落盘。
    CheckSaveGuildFile,
}

/// `GuildManager.Run` 的一行产出：战争结束（104 广播）或落盘请求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuildRunEvent {
    /// 某会与某敌会的战争到期（`EndGuildWar` + `RemoveAt`）。
    WarEnded {
        /// 本会名。
        guild: String,
        /// 敌会名。
        enemy: String,
        /// `EndGuildWar` 文案（`SendGuildMsg`）。
        message: String,
    },
    /// 需要落盘（`guild_runtime::save_one`），按事件顺序执行。
    Save {
        /// 会名。
        guild: String,
        /// 原因（决定 oracle 的置脏/清脏语义）。
        reason: GuildSaveReason,
    },
}

/// 行会战宣战请求的输入（M3⑧-实现 5；NPC 层 + `PlayObject` 层）。
///
/// 分两层：
/// - **NPC 层** `GuildOfficial.ReQuestGuildWar`（`GuildOfficial.cs:180-199`）：目标存在 + `GuildWarPrice` 门 + 扣金币；
/// - **PlayObject 层** `PlayObject.ReQuestGuildWar`（`PlayObject.Base.cs:3349-3385`）：掌门人 / 区号 / 目标 /
///   双向 `AddWarGuild` / `SS_207`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildWarRequest<'a> {
    /// `PlayObject.MyGuild?.GuildName`（`None` ⇒ `IsGuildMaster()==false`）。
    pub requester_guild: Option<&'a str>,
    /// `PlayObject.GuildRankNo`（`1` = 掌门，`PlayObject.cs:4402-4405`）。
    pub requester_rank_no: i16,
    /// `M2Share.ServerIndex`（`!= 0` ⇒ 非 0 区拒绝开行会战）。
    pub server_index: i32,
    /// `sGuildName`（宣战目标会名）。
    pub target_guild: &'a str,
    /// `PlayObject.Gold`（NPC 层价格门输入）。
    pub gold: i32,
    /// `SystemShare.Config.GuildWarPrice`（`crates/data` 的 `GuildCastleConfig::guild_war_price`）。
    pub war_price: i32,
}

/// 宣战请求链产生的**帧面副作用**（顺序 = oracle 调用序）。
///
/// | 事件 | oracle |
/// | --- | --- |
/// | [`GuildWarEvent::GuildMsg`] | `GuildInfo.SendGuildMsg`（`GuildInfo.cs:431-449`）——`AddWarGuild` 两处（`:1035` / `:1049`） |
/// | [`GuildWarEvent::RefShowName`] | `GuildInfo.RefMemberName` ⇒ `BaseObject.RefShowName`（`GuildInfo.cs:348-364` / `BaseObject.cs:1174-1177`；逐**在线**成员） |
/// | [`GuildWarEvent::ServerGroupMsg`] | `WorldEngine.SendServerGroupMsg(SS_207, ServerIndex, guildName)`（`PlayObject.Base.cs:3384-3385`） |
/// | [`GuildWarEvent::SysMsg`] | `SysMsg(..., Red, Hint)`（`GuildOfficial.cs:192/197`、`PlayObject.Base.cs:3353/3358/3364`） |
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuildWarEvent {
    /// `SendGuildMsg`（`text` = 入参原文；`GuildMsgPreFix` 前缀由 `SendGuildMsg` 内部加，属帧层 ②片）。
    GuildMsg { guild: String, text: String },
    /// `RefShowName`（逐在线成员，`RM_USERNAME`）。
    RefShowName { guild: String, member: String },
    /// `SS_207` 跨服消息（payload = 会名）。
    ServerGroupMsg { guild: String },
    /// `SysMsg`（`Red` / `Hint`）。
    SysMsg { text: String },
}

/// [`GuildManager::request_guild_war`] 的结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildWarOutcome {
    /// 帧面副作用（顺序 = oracle 调用序）。
    pub events: Vec<GuildWarEvent>,
    /// `DecGold(GuildWarPrice)` 的扣减额（`0` = 未扣；调用方负责从 `Gold` 扣除）。
    pub gold_spent: i32,
    /// `boReQuestOk`（`PlayObject.Base.cs:3367/3377`）：`true` 时发出两条 `SS_207`。
    pub request_ok: bool,
}

/// 一个行会的会话态（`GuildInfo` 的内存字段子集）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildState {
    /// `GuildName`。
    pub name: String,
    /// `NoticeList`。
    pub notices: Vec<String>,
    /// `GuildWarList`。
    pub wars: Vec<WarGuild>,
    /// `GuildAllList`（会名；oracle 恒空，见模块头 4）。
    pub allies: Vec<String>,
    /// `GuildInfo.EnableAuthAlly`（`src/M2Server/Guild/GuildInfo.cs:71`，ctor false）。
    ///
    /// **不持久化**（D5=A）：`SaveGuildFile` 四段与 `GuildConf` 五键都不含本字段，
    /// 读档重建后回到 `false`（与 oracle 重启一致）。意图臂（卡 `openmir2-guild-ally-intent`）
    /// 下由 `@允许联盟` 翻转；字面臂下保持 `false` ⇒ 1044 恒 `-4`。
    pub enable_auth_ally: bool,
    /// `RankList`。
    pub ranks: Vec<GuildRank>,
    /// `BoChanged`。
    pub bo_changed: bool,
    /// `DwSaveTick`。
    pub dw_save_tick: i32,
    /// `BuildPoint`。
    pub build_point: i32,
    /// `Aurae`。
    pub aurae: i32,
    /// `Stability`。
    pub stability: i32,
    /// `Flourishing`。
    pub flourishing: i32,
    /// `ChiefItemCount`。
    pub chief_item_count: i32,
}

impl GuildState {
    /// `new GuildInfo(sName)` 的字段初始化（`GuildInfo.cs:88-116`，`.ini` 副作用在 第②片）。
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            notices: Vec::new(),
            wars: Vec::new(),
            allies: Vec::new(),
            enable_auth_ally: false,
            ranks: Vec::new(),
            bo_changed: false,
            dw_save_tick: 0,
            build_point: 0,
            aurae: 0,
            stability: 0,
            flourishing: 0,
            chief_item_count: 0,
        }
    }

    /// 由 ⑧-3 的 [`GuildRecord`]（`.ini` 五键 + `.txt` 四段）物化（`GuildInfo.LoadGuild`）。
    ///
    /// `wars` 的 `war_tick` 直接沿用解析层写入的 now_tick（`GuildInfo.cs:287` 的 `WarTick` 加载时置本刻）。
    #[must_use]
    pub fn from_record(record: &GuildRecord) -> Self {
        let mut state = Self::new(record.name.clone());
        state.notices = record.body.notices.clone();
        state.wars = record
            .body
            .wars
            .iter()
            .map(|w| WarGuild {
                guild_name: w.guild_name.clone(),
                war_tick: w.war_tick,
                war_time: w.war_time,
            })
            .collect();
        state.allies = record.body.allies.clone();
        state.ranks = record
            .body
            .ranks
            .iter()
            .map(|r| GuildRank {
                rank_no: r.rank_no,
                rank_name: r.rank_name.clone(),
                members: r.members.clone(),
            })
            .collect();
        state.set_conf(&record.conf);
        state
    }

    /// 落盘侧：`GuildInfo.SaveGuildFile` 的四段输入（`war_tick` 携带当前值，序列化在 `mir2-data`）。
    #[must_use]
    pub fn to_body(&self) -> GuildFileBody {
        GuildFileBody {
            notices: self.notices.clone(),
            wars: self
                .wars
                .iter()
                .map(|w| WarGuildRecord {
                    guild_name: w.guild_name.clone(),
                    war_tick: w.war_tick,
                    war_time: w.war_time,
                })
                .collect(),
            allies: self.allies.clone(),
            ranks: self
                .ranks
                .iter()
                .map(|r| GuildRankRecord {
                    rank_no: r.rank_no,
                    rank_name: r.rank_name.clone(),
                    members: r.members.clone(),
                })
                .collect(),
        }
    }

    /// 当前内存态 → 落盘记录（`SaveGuildInfoFile` 的输入；`.ini` 五键 + `.txt` 四段）。
    #[must_use]
    pub fn to_record(&self) -> GuildRecord {
        GuildRecord {
            name: self.name.clone(),
            conf: self.conf(),
            body: self.to_body(),
        }
    }

    /// 把 `.ini` 五键写回（`GuildConf.LoadConfig(this)`，`GuildInfo.cs:203-205`）。
    ///
    /// `GuildConf.LoadConfig`（`GuildConf.cs:16-23`）经 5 个 public property setter 赋值，
    /// 而 setter 内部置 `BoChanged = true`（`GuildInfo.cs:21-48` + `:1090-1117`）
    /// ⇒ **加载后 `bo_changed == true`**（`dw_save_tick` 保持构造值 0）。
    pub fn set_conf(&mut self, conf: &GuildConfValues) {
        self.build_point = conf.build_point;
        self.aurae = conf.aurae;
        self.stability = conf.stability;
        self.flourishing = conf.flourishing;
        self.chief_item_count = conf.chief_item_count;
        self.bo_changed = true;
    }

    /// `.ini` 五键的当前值。
    #[must_use]
    pub fn conf(&self) -> GuildConfValues {
        GuildConfValues {
            build_point: self.build_point,
            aurae: self.aurae,
            stability: self.stability,
            flourishing: self.flourishing,
            chief_item_count: self.chief_item_count,
        }
    }

    /// `GuildInfo.cs:1065` 的 `Count` = `Σ RankList[*].MemberList.Count`。
    #[must_use]
    pub fn count(&self) -> usize {
        self.ranks.iter().map(|r| r.members.len()).sum()
    }

    /// （`GuildInfo.cs:1070` 的 `GuildMemberMaxLimit`）`IsFull` = `Count >= GuildMemberMaxLimit`。
    #[must_use]
    pub fn is_full(&self, cfg: &GuildConfig) -> bool {
        self.count() >= usize::try_from(cfg.guild_member_max_limit).unwrap_or(usize::MAX)
    }

    /// `GuildInfo.cs:161-179` 的 `IsMember`：逐 rank 逐 member，`MemberName == sName`（**大小写敏感**）。
    #[must_use]
    pub fn is_member(&self, name: &str) -> bool {
        for rank in &self.ranks {
            for m in &rank.members {
                if m.is_empty() {
                    continue;
                }
                if m == name {
                    return true;
                }
            }
        }
        false
    }

    /// `GuildInfo.cs:485-509` 的 `GetRankName`：`OrdinalIgnoreCase` 命中首个 ⇒ 返回 `(RankNo, RankName)`。
    #[must_use]
    pub fn get_rank_name(&self, name: &str) -> Option<(i16, String)> {
        for rank in &self.ranks {
            for m in &rank.members {
                if cmp_ignore_case(m, name) == Ordering::Equal {
                    return Some((rank.rank_no, rank.rank_name.clone()));
                }
            }
        }
        None
    }

    /// `GuildInfo.cs:511-523` 的 `GetChiefName`。
    #[must_use]
    pub fn get_chief_name(&self) -> String {
        self.ranks
            .first()
            .and_then(|r| r.members.first())
            .cloned()
            .unwrap_or_default()
    }

    /// `GuildInfo.cs:463-484` 的 `SetGuildInfo`：`ranks` 空 ⇒ 建 rank 1 掌门 + 唯一成员。
    ///
    /// oracle 末尾只调 `SaveGuildInfoFile()`（`GuildInfo.cs:366-370`），**不**碰
    /// `BoChanged`/`DwSaveTick` ⇒ 本片**不**置 `bo_changed`（IO 归 第②片）。
    pub fn set_guild_info(&mut self, chief: &str, cfg: &GuildConfig) {
        if self.ranks.is_empty() {
            self.ranks.push(GuildRank {
                rank_no: GUILD_RANK_NO_CHIEF,
                rank_name: cfg.guild_chief.clone(),
                members: vec![chief.to_string()],
            });
        }
    }

    /// `GuildInfo.cs:623-652` 的 `AddMember`：找 `RankNo==99`，无则建（`GuildMemberRank`）；追加成员 + `UpdateGuildFile`。
    pub fn add_member(&mut self, name: &str, cfg: &GuildConfig, now_tick: i32) {
        let idx = self
            .ranks
            .iter()
            .position(|r| r.rank_no == GUILD_RANK_NO_MEMBER);
        let idx = match idx {
            Some(i) => i,
            None => {
                self.ranks.push(GuildRank {
                    rank_no: GUILD_RANK_NO_MEMBER,
                    rank_name: cfg.guild_member_rank.clone(),
                    members: Vec::new(),
                });
                self.ranks.len() - 1
            }
        };
        self.ranks[idx].members.push(name.to_string());
        self.update_guild_file(now_tick);
    }

    /// `GuildInfo.cs:653-679` 的 `DelMember`：首个 `==` 命中移除；命中才 `UpdateGuildFile`。
    pub fn del_member(&mut self, name: &str, now_tick: i32) -> bool {
        let mut removed = false;
        'outer: for rank in &mut self.ranks {
            for j in 0..rank.members.len() {
                if rank.members[j] == name {
                    rank.members.remove(j);
                    removed = true;
                    break 'outer;
                }
            }
        }
        if removed {
            self.update_guild_file(now_tick);
        }
        removed
    }

    /// `GuildInfo.cs:680-698` 的 `CancelGuld`：单 rank 单成员且 `OrdinalIgnoreCase` 相等 ⇒ `BackupGuildFile`。
    pub fn cancel_guld(&mut self, name: &str) -> bool {
        if self.ranks.len() != 1 {
            return false;
        }
        let rank = &self.ranks[0];
        if rank.members.len() != 1 {
            return false;
        }
        if cmp_ignore_case(&rank.members[0], name) == Ordering::Equal {
            self.backup_guild_file();
            return true;
        }
        false
    }

    /// `GuildInfo.cs:534-550` 的 `DelHumanObj` 的**清槽段**（**照搬 `Compare(...)==1`**）：
    /// 只命中 .NET 码位差恰为 `1` 的首个槽；命中返回**被清的旧成员名**，未命中 `None`。
    ///
    /// oracle 的 `CheckSaveGuildFile()` 在清槽**之前**（`:536`），由调用方在落盘后调用本函数
    /// （`guild_runtime::on_disconnect`）；本函数是纯清，不碰 `bo_changed`/`dw_save_tick`。
    pub fn del_human_obj_member(&mut self, name: &str) -> Option<String> {
        for rank in &mut self.ranks {
            for j in 0..rank.members.len() {
                if dotnet_compare_ordinal_ignore_case(&rank.members[j], name) == 1 {
                    let old = std::mem::take(&mut rank.members[j]);
                    return Some(old);
                }
            }
        }
        None
    }

    /// `GuildInfo.cs:525-533` 的 `CheckSaveGuildFile`：命中返回 `true`（调用方落盘）。
    pub fn check_save_guild_file(&mut self, now_tick: i32) -> bool {
        if self.bo_changed && now_tick.wrapping_sub(self.dw_save_tick) > GUILD_SAVE_THROTTLE_MS {
            self.bo_changed = false;
            return true;
        }
        false
    }

    /// `GuildInfo.cs:584-589` 的 `UpdateGuildFile`：`BoChanged := true`、`DwSaveTick := now`，随后立即落盘。
    pub fn update_guild_file(&mut self, now_tick: i32) {
        self.bo_changed = true;
        self.dw_save_tick = now_tick;
    }

    /// `GuildInfo.cs:591-621` 的 `BackupGuildFile`：清空 members/ranks/notices/wars/allies 后落盘。
    ///
    /// oracle 末尾只调 `SaveGuildInfoFile()`、**不**调 UpdateGuildFile（`GuildInfo.cs:591-621` 的 `BackupGuildFile`）
    /// ⇒ 本片**不**置 `bo_changed`/`dw_save_tick`（`.bak` 文件名由 第②片 处理）。
    pub fn backup_guild_file(&mut self) {
        for rank in &mut self.ranks {
            rank.members.clear();
        }
        self.ranks.clear();
        self.notices.clear();
        self.wars.clear();
        self.allies.clear();
    }

    /// `GuildInfo.cs:129-142` 的 `DelAllyGuild`（`GuildAllList.RemoveAt` + `SaveGuildInfoFile`）。
    ///
    /// `SaveGuildInfoFile` 不碰 `BoChanged`/`DwSaveTick` ⇒ 本片**不**置 `bo_changed`。
    pub fn del_ally_guild(&mut self, name: &str) -> bool {
        let mut result = false;
        for i in 0..self.allies.len() {
            if self.allies[i] == name {
                self.allies.remove(i);
                result = true;
                break;
            }
        }
        result
    }

    /// `GuildInfo.cs:146-149` 的 `IsAllyGuild`。
    #[must_use]
    pub fn is_ally_guild(&self, name: &str) -> bool {
        self.allies.iter().any(|a| a == name)
    }

    /// `GuildInfo.cs:181-190` 的 `IsWarGuild`。
    #[must_use]
    pub fn is_war_guild(&self, name: &str) -> bool {
        self.wars.iter().any(|w| w.guild_name == name)
    }

    /// `GuildInfo.cs:995-1005` 的 `IsNotWarGuild`。
    #[must_use]
    pub fn is_not_war_guild(&self, name: &str) -> bool {
        !self.is_war_guild(name)
    }

    /// `GuildInfo.cs:1007-1019` 的 `AllyGuild`：遍历 `GuildAllList` 命中 ⇒ 直接 `return`；
    /// 否则 `Add`（oracle 该行被注释，本仓按卡 `openmir2-guild-ally-model-write` 的意图臂恢复）。
    /// 末尾 oracle 调 `SaveGuildInfoFile()`——本函数不碰 `BoChanged`/`DwSaveTick`（落盘 IO 在
    /// `mir2-data`，与 `del_ally_guild` 同口径）。
    pub fn ally_guild(&mut self, name: &str) {
        if self.is_ally_guild(name) {
            return;
        }
        self.allies.push(name.to_string());
    }

    /// `GuildInfo.cs:1020-1056` 的 `AddWarGuild`（**N2 反逻辑照搬**，见模块头 1）。
    pub fn add_war_guild(
        &mut self,
        guild_name: &str,
        cfg: &GuildConfig,
        now_tick: i32,
    ) -> AddWarGuildOutcome {
        let mut result = WarGuild::default();
        let mut war_guild = WarGuild::default();
        let mut messages = Vec::new();
        if !self.is_ally_guild(guild_name) {
            for i in 0..self.wars.len() {
                if self.wars[i].guild_name == guild_name {
                    war_guild = self.wars[i].clone();
                    war_guild.war_tick = now_tick;
                    war_guild.war_time = cfg.guild_war_time;
                    messages.push(format!("***{guild_name}行会战争将持续三个小时。"));
                    break;
                }
            }
            if war_guild.war_time > 0 {
                war_guild = WarGuild {
                    guild_name: guild_name.to_string(),
                    war_tick: now_tick,
                    war_time: cfg.guild_war_time,
                };
                self.wars.push(war_guild.clone());
                messages.push(format!("***{guild_name}行会战争开始(三个小时)"));
            }
            result = war_guild;
        }
        self.update_guild_file(now_tick);
        AddWarGuildOutcome { result, messages }
    }

    /// `AddWarGuild` 的**意图臂**（卡 `openmir2-guild-war-intent`，T-334；B1 / D3=A 刷新）：
    ///
    /// - 找到既有战表项 ⇒ **写回该项**（`WarTick=now`、`WarTime=cfg`），发
    ///   `***{名}行会战争将持续三个小时。` 一条，**不新增条目**；
    /// - 没找到 ⇒ 新建一条（`WarTick=now`、`WarTime=cfg`），发
    ///   `***{名}行会战争开始(三个小时)` 一条。
    ///
    /// 副作用（已为盟友 ⇒ 不建不刷新）与字面臂一致；`UpdateGuildFile` 照旧无条件。
    /// 字面臂 [`Self::add_war_guild`]（N2 副本语义 + 重复追加）逐字节不变。
    pub fn add_war_guild_intent(
        &mut self,
        guild_name: &str,
        cfg: &GuildConfig,
        now_tick: i32,
    ) -> AddWarGuildOutcome {
        let mut result = WarGuild::default();
        let mut messages = Vec::new();
        if !self.is_ally_guild(guild_name) {
            if let Some(war) = self.wars.iter_mut().find(|w| w.guild_name == guild_name) {
                war.war_tick = now_tick;
                war.war_time = cfg.guild_war_time;
                result = war.clone();
                messages.push(format!("***{guild_name}行会战争将持续三个小时。"));
            } else {
                result = WarGuild {
                    guild_name: guild_name.to_string(),
                    war_tick: now_tick,
                    war_time: cfg.guild_war_time,
                };
                self.wars.push(result.clone());
                messages.push(format!("***{guild_name}行会战争开始(三个小时)"));
            }
        }
        self.update_guild_file(now_tick);
        AddWarGuildOutcome { result, messages }
    }

    /// `GuildInfo.cs:1058-1061` 的 `EndGuildWar` 文案。
    #[must_use]
    pub fn end_guild_war(guild_name: &str) -> String {
        format!("***{guild_name}行会战争结束")
    }

    /// `GuildInfo.cs:348-364` 的 `RefMemberName`：逐 rank / 成员，仅对**在线**成员 `RefShowName()`
    /// （`BaseObject.cs:1174-1177` ⇒ `RM_USERNAME`）；返回被刷新的成员名（顺序 = oracle rank/member 序遍历）。
    ///
    /// `online(name)` = oracle 的 `MemberList[j].PlayObject != null`。
    #[must_use]
    pub fn ref_member_name(&self, online: impl Fn(&str) -> bool) -> Vec<String> {
        let mut out = Vec::new();
        for rank in &self.ranks {
            for member in &rank.members {
                if online(member) {
                    out.push(member.clone());
                }
            }
        }
        out
    }

    /// `PlayObject.Operate.cs:1283-1306` 的成员列表文本（`SM_SENDGUILDMEMBERLIST` 的 payload）。
    #[must_use]
    pub fn member_list_text(&self) -> String {
        let mut out = String::new();
        for rank in &self.ranks {
            out.push('#');
            out.push_str(&rank.rank_no.to_string());
            out.push_str("/*");
            out.push_str(&rank.rank_name);
            out.push('/');
            for m in &rank.members {
                // oracle `sSendMsg.Length > 5000` 是 **UTF-16 码元**计数（`PlayObject.Operate.cs:1283-1306`）；
                // 用 `encode_utf16().count()` 而非 `chars().count()`，代理对字符下才与 oracle 一致。
                if out.encode_utf16().count() > 5000 {
                    break;
                }
                out.push_str(m);
                out.push('/');
            }
        }
        out
    }

    /// `GuildInfo.cs:708-993` 的 `UpdateRank`（返回码 `-1..-7`；**N3 成功即清空**）。
    ///
    /// `online(name)` = oracle 的 `SystemShare.WorldEngine.GetPlayObject(name) != null`。
    pub fn update_rank(
        &mut self,
        rank_data: &str,
        _cfg: &GuildConfig,
        now_tick: i32,
        online: impl Fn(&str) -> bool,
    ) -> i32 {
        let mut guild_rank_list: Vec<GuildRank> = Vec::new();
        let mut guild_rank: Option<GuildRank> = None;
        let mut remaining = rank_data.to_string();
        loop {
            if remaining.is_empty() {
                break;
            }
            let (mut rank_info, rest) = get_valid_str3(&remaining, &['\r']);
            remaining = rest;
            rank_info = rank_info.trim().to_string();
            if rank_info.is_empty() {
                continue;
            }
            if rank_info.starts_with('#') {
                let body = rank_info.get(1..).unwrap_or("").to_string();
                let (rank_no_s, rest2) = get_valid_str3(&body, &[' ', '<']);
                let (rank_name_s, _rest3) = get_valid_str3(&rest2, &['<', '>']);
                let mut rank_name = rank_name_s;
                if rank_name.chars().count() > GUILD_RANK_NAME_MAX {
                    rank_name = rank_name.chars().take(GUILD_RANK_NAME_MAX).collect();
                }
                if let Some(gr) = guild_rank.take() {
                    guild_rank_list.push(gr);
                }
                guild_rank = Some(GuildRank {
                    rank_no: str_to_int16(&rank_no_s, GUILD_RANK_NO_MEMBER),
                    rank_name: rank_name.trim().to_string(),
                    members: Vec::new(),
                });
                continue;
            }
            if guild_rank.is_none() {
                continue;
            }
            let mut count = 0usize;
            let mut rem = rank_info;
            loop {
                if rem.is_empty() {
                    break;
                }
                let (member_name, next) = get_valid_str3(&rem, &GUILD_SPLIT);
                rem = next;
                if !member_name.is_empty() {
                    let _ = online(&member_name);
                    if let Some(gr) = guild_rank.as_mut() {
                        gr.members.push(member_name);
                    }
                }
                count += 1;
                if count >= GUILD_RANK_MEMBERS_PER_LINE {
                    break;
                }
            }
        }
        if let Some(gr) = guild_rank.take() {
            guild_rank_list.push(gr);
        }

        // 未变化 ⇒ -1。
        if self.ranks.len() == guild_rank_list.len() {
            let mut unchanged = true;
            for (cur, new) in self.ranks.iter().zip(guild_rank_list.iter()) {
                if cur.rank_no == new.rank_no
                    && cur.rank_name == new.rank_name
                    && cur.members.len() == new.members.len()
                {
                    if cur
                        .members
                        .iter()
                        .zip(new.members.iter())
                        .any(|(a, b)| a != b)
                    {
                        unchanged = false;
                        break;
                    }
                } else {
                    unchanged = false;
                    break;
                }
            }
            if unchanged {
                return -1;
            }
        }

        // 掌门封号检查。
        let mut result = -2;
        if let Some(gr) = guild_rank_list.first() {
            if gr.rank_no == GUILD_RANK_NO_CHIEF {
                if !gr.rank_name.is_empty() {
                    result = 0;
                } else {
                    result = -3;
                }
            }
        }

        // 掌门人在线检查。
        if result == 0 {
            let gr = &guild_rank_list[0];
            if gr.members.len() <= 2 {
                let mut n28 = gr.members.len() as i32;
                for m in &gr.members {
                    if !online(m) {
                        n28 -= 1;
                        break;
                    }
                }
                if n28 <= 0 {
                    result = -5;
                }
            } else {
                result = -4;
            }
        }

        // 老成员是否都在新表里。
        if result == 0 {
            let mut n2c = 0i32;
            let mut n30 = 0i32;
            let mut ok = true;
            'outer_old: for rank in &self.ranks {
                for m in &rank.members {
                    n2c += 1;
                    let found = guild_rank_list
                        .iter()
                        .any(|r| r.members.iter().any(|x| x == m));
                    if !found {
                        result = -6;
                        ok = false;
                        break 'outer_old;
                    }
                }
            }
            if ok {
                for rank in &guild_rank_list {
                    for m in &rank.members {
                        n30 += 1;
                        let found = guild_rank_list
                            .iter()
                            .any(|r| r.members.iter().any(|x| x == m));
                        if !found {
                            result = -6;
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        break;
                    }
                }
            }
            if result == 0 && n2c != n30 {
                result = -6;
            }
        }

        // 封号号重复/非法。
        if result == 0 {
            'outer_no: for (i, gr) in guild_rank_list.iter().enumerate() {
                let n28 = gr.rank_no;
                for other in guild_rank_list.iter().skip(i + 1) {
                    if other.rank_no == n28 || n28 <= 0 || n28 > 99 {
                        result = -7;
                        break 'outer_no;
                    }
                }
            }
        }

        if result == 0 {
            // N3：`RankList = rankListTmp`（空表）——guildRankList 被丢弃。
            self.ranks = Vec::new();
            self.update_guild_file(now_tick);
        }
        result
    }
}

/// `M2Share.cs:529-545` 的 `CheckGuildName`（**N4：循环上界 `Length-1`**）。
#[must_use]
pub fn check_guild_name(name: &str, guild_name_len: u8) -> bool {
    let cs: Vec<char> = name.chars().collect();
    if cs.len() > usize::from(guild_name_len) {
        return false;
    }
    let mut result = true;
    for &c in cs.iter().take(cs.len().saturating_sub(1)) {
        if c < '0'
            || matches!(
                c,
                '/' | '\\' | ':' | '*' | ' ' | '"' | '\'' | '<' | '|' | '?' | '>'
            )
        {
            result = false;
        }
    }
    result
}

/// `PlayObject.Operate.cs:1283-1306` 的 `ClientGuildMemberList` 之外的另一条文本构造：`ClientOpenGuildDlg` 的面板
/// （`PlayObject.Operate.cs:1229-1277`，`SM_OPENGUILDDLG(753)` 的尾）。
///
/// 逐行：
/// ```text
/// sSendStr = GuildName + '\r' + ' ' + '\r';
/// sSendStr += (GuildRankNo == 1) ? "1\r" : "0\r";
/// sSendStr += "<Notice>\r";   foreach (notice, len > 5000 break) sSendStr += notice + '\r';
/// sSendStr += "<KillGuilds>\r"; foreach (war, len > 5000 break) sSendStr += war + '\r';
/// sSendStr += "<AllyGuilds>\r"; foreach (ally, len > 5000 break) sSendStr += ally + '\r';
/// ```
///
/// - 第二行是**一个空格**（`'\r' + ' ' + '\r'`），不是空行；
/// - 战表项是 `WarGuild`（record struct）的**默认 `ToString()`**：`Guild` 字段是 `IGuild`
///   引用，`GuildInfo` 未重写 `ToString` ⇒ 恒打印类型名 `M2Server.Guild.GuildInfo`；
///   `WarTick` / `WarTime` 是当前值（`src/Modules/SystemModule/Data/WarGuild.cs`）；
/// - `sSendStr.Length > 5000` 是 **UTF-16 码元**计数（与 [`GuildState::member_list_text`] 同口径）。
#[must_use]
pub fn open_dlg_text(guild: &GuildState, rank_no: i16) -> String {
    let mut out = String::new();
    out.push_str(&guild.name);
    out.push('\r');
    out.push(' ');
    out.push('\r');
    out.push(if rank_no == 1 { '1' } else { '0' });
    out.push('\r');
    out.push_str("<Notice>\r");
    for notice in &guild.notices {
        if out.encode_utf16().count() > 5000 {
            break;
        }
        out.push_str(notice);
        out.push('\r');
    }
    out.push_str("<KillGuilds>\r");
    for war in &guild.wars {
        if out.encode_utf16().count() > 5000 {
            break;
        }
        out.push_str(&war_guild_panel_line(war));
        out.push('\r');
    }
    out.push_str("<AllyGuilds>\r");
    for ally in &guild.allies {
        if out.encode_utf16().count() > 5000 {
            break;
        }
        out.push_str(ally);
        out.push('\r');
    }
    out
}

/// `WarGuild`（record struct）的默认 `ToString()`（``WarGuild { Guild = …, WarTick = …, WarTime = … }``）。
///
/// `GuildInfo` 未重写 `ToString` ⇒ `Guild` 分量是类型全名 `M2Server.Guild.GuildInfo`
/// （`GuildInfo.cs` 无 `override string ToString` 实测）。
fn war_guild_panel_line(war: &WarGuild) -> String {
    format!(
        "WarGuild {{ Guild = M2Server.Guild.GuildInfo, WarTick = {}, WarTime = {} }}",
        war.war_tick, war.war_time
    )
}

/// `PlayObject.Operate.cs:1426-1442` 的公告分段：
/// `while (!string.IsNullOrEmpty(sNotict)) { sNotict = GetValidStr3(sNotict, ref s, '\r'); NoticeList.Add(s); }`
///
/// `GetValidStr3` 的 `Split(divider, 2, RemoveEmptyEntries)` 语义：
/// - 每次取**第一段非空**子串（连续 `\r` 被跳过），余下部分进入下一轮；
/// - 尾随 `\r` 不产生空段；
/// - 空串 ⇒ `[]`；纯 `"\r"` ⇒ `[""]`（第一轮 dest 为空、余下为空，循环结束）。
#[must_use]
pub fn notices_from_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut remaining = text.to_string();
    while !remaining.is_empty() {
        let (dest, rest) = get_valid_str3(&remaining, &['\r']);
        out.push(dest);
        remaining = rest;
    }
    out
}

/// `GuildManager`（`GuildManager.cs`）—— 会表 + 加载/落盘/`Run`。落盘 IO 由 第②片 接 `GuildStore`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuildManager {
    /// `GuildList`。
    pub guilds: Vec<GuildState>,
}

impl GuildManager {
    /// 空会表。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `GuildManager.cs:19-32` 的 `AddGuild`：`CheckGuildName && FindGuild == null` ⇒ 建会 + `SetGuildInfo`。
    ///
    /// oracle 只调 `SetGuildInfo`（`SaveGuildInfoFile`，不碰 `BoChanged`/`DwSaveTick`）
    /// ⇒ 新建会 `bo_changed == false`、`dw_save_tick == 0`（`UpdateGuildFile` 不在 `AddGuild` 路径上）。
    pub fn add_guild(&mut self, name: &str, chief: &str, cfg: &GuildConfig) -> bool {
        if check_guild_name(name, cfg.guild_name_len) && self.find_guild(name).is_none() {
            let mut guild = GuildState::new(name);
            guild.set_guild_info(chief, cfg);
            self.guilds.push(guild);
            return true;
        }
        false
    }

    /// `GuildManager.cs:34-52` 的 `DelGuild`：`OrdinalIgnoreCase` 命中；`RankList.Count > 1` ⇒ `break`（拒删）。
    ///
    /// 返回被删行会**清空后**的 [`GuildRecord`]（`BackupGuildFile` 已把四段清空），供调用方
    /// 落盘空体（oracle 的 `BackupGuildFile` 在移除前写 `" "` 四段）；未命中/拒删 ⇒ `None`。
    pub fn del_guild(&mut self, name: &str) -> Option<GuildRecord> {
        for i in 0..self.guilds.len() {
            if cmp_ignore_case(&self.guilds[i].name, name) == Ordering::Equal {
                if self.guilds[i].ranks.len() > 1 {
                    return None;
                }
                self.guilds[i].backup_guild_file();
                let record = self.guilds[i].to_record();
                self.guilds.remove(i);
                return Some(record);
            }
        }
        None
    }

    /// 存活会名（`GuildManager.cs:124` 的 `SaveGuildList` 输入），保持 `GuildList` 序。
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.guilds.iter().map(|g| g.name.clone()).collect()
    }

    /// `GuildManager.cs:63-72` 的 `FindGuild`（**大小写敏感** `==`）。
    #[must_use]
    pub fn find_guild(&self, name: &str) -> Option<&GuildState> {
        self.guilds.iter().find(|g| g.name == name)
    }

    /// 可变版 `FindGuild`。
    pub fn find_guild_mut(&mut self, name: &str) -> Option<&mut GuildState> {
        self.guilds.iter_mut().find(|g| g.name == name)
    }

    /// `GuildManager.cs:110-120` 的 `MemberOfGuild`：首个 `IsMember` 命中。
    #[must_use]
    pub fn member_of_guild(&self, name: &str) -> Option<&str> {
        self.guilds
            .iter()
            .find(|g| g.is_member(name))
            .map(|g| g.name.as_str())
    }

    /// `GuildManager.cs:74-108` 的 `LoadGuildInfo`：已由 ⑧-3 解析出的存活记录物化进会表。
    pub fn load_guild_info(&mut self, records: &[GuildRecord]) {
        self.guilds = records.iter().map(GuildState::from_record).collect();
    }

    /// `GuildManager.cs:145-167` 的 `Run`：逐会倒序扫 `GuildWarList`，到期 `EndGuildWar` + 移除；
    /// 随后 `UpdateGuildFile`（有战结束）与 `CheckSaveGuildFile`（30s 门）。
    ///
    /// 事件序 = **每会**：`WarEnded*`（倒序扫序）→ `Save{UpdateGuildFile}`（若有战结束）→
    /// `Save{CheckSaveGuildFile}`（若 30s 门命中）。落盘由调用方按事件顺序执行（`guild_runtime::step`），
    /// 与 oracle「`UpdateGuildFile` 当场写、`CheckSave` 再写」的可观测字节序一致。
    pub fn run(&mut self, now_tick: i32) -> Vec<GuildRunEvent> {
        let mut events = Vec::new();
        for guild in &mut self.guilds {
            let mut bo_changed = false;
            let mut j = guild.wars.len();
            while j > 0 {
                j -= 1;
                let war = &guild.wars[j];
                if now_tick.wrapping_sub(war.war_tick) > war.war_time {
                    events.push(GuildRunEvent::WarEnded {
                        guild: guild.name.clone(),
                        enemy: war.guild_name.clone(),
                        message: GuildState::end_guild_war(&war.guild_name),
                    });
                    guild.wars.remove(j);
                    bo_changed = true;
                }
            }
            if bo_changed {
                guild.update_guild_file(now_tick);
                events.push(GuildRunEvent::Save {
                    guild: guild.name.clone(),
                    reason: GuildSaveReason::UpdateGuildFile,
                });
            }
            if guild.check_save_guild_file(now_tick) {
                events.push(GuildRunEvent::Save {
                    guild: guild.name.clone(),
                    reason: GuildSaveReason::CheckSaveGuildFile,
                });
            }
        }
        events
    }

    /// 行会战宣战全链（NPC 层 + `PlayObject` 层；`GuildOfficial.cs:180-199` + `PlayObject.Base.cs:3349-3385`）。
    ///
    /// **顺序**：先 NPC 层（目标存在 ⇒ `GuildWarPrice` 门 ⇒ 扣金币），**再** `PlayObject` 层
    /// （`IsGuildMaster` ⇒ `ServerIndex` ⇒ `FindGuild` ⇒ `MyGuild.AddWarGuild` ⇒ 反向 `AddWarGuild` ⇒ `SS_207`）。
    ///
    /// **照搬的 oracle 怪行为**：金币在**掌门人判定之前**就扣（`GuildOfficial.cs:186` 先于
    /// `PlayObject.Base.cs:3351` 的 `IsGuildMaster`）⇒ 非掌门 / 非 0 区 / 目标缺失也会白扣 `GuildWarPrice`。
    /// 与 ⑧-4 的 **N2** `AddWarGuild` 反逻辑叠加后，只有「本会与目标已处于战态、但目标未把本会列入战表」
    /// 这一种非对称态才会令 `boReQuestOk = true`（发出 `SS_207`）。
    ///
    /// `online(name)` 供 `RefMemberName` 判定在线；`gold_spent` 由调用方从 `Gold` 扣除。
    pub fn request_guild_war(
        &mut self,
        req: &GuildWarRequest<'_>,
        cfg: &GuildConfig,
        now_tick: i32,
        online: impl Fn(&str) -> bool,
    ) -> GuildWarOutcome {
        let mut events = Vec::new();
        // ---- 第 1 层：NPC `GuildOfficial.ReQuestGuildWar`（`GuildOfficial.cs:180-199`）----
        if self.find_guild(req.target_guild).is_none() {
            events.push(GuildWarEvent::SysMsg {
                text: format!("行会 {} 不存在!!!", req.target_guild),
            });
            return GuildWarOutcome {
                events,
                gold_spent: 0,
                request_ok: false,
            };
        }
        if req.gold < req.war_price {
            events.push(GuildWarEvent::SysMsg {
                text: "你没有足够的金币!!!".to_string(),
            });
            return GuildWarOutcome {
                events,
                gold_spent: 0,
                request_ok: false,
            };
        }
        // `DecGold(GuildWarPrice); GoldChanged();`（`:186-187`）先于掌门人判定。
        let gold_spent = req.war_price;

        // ---- 第 2 层：`PlayObject.ReQuestGuildWar`（`PlayObject.Base.cs:3349-3385`）----
        if req.requester_guild.is_none() || req.requester_rank_no != 1 {
            events.push(GuildWarEvent::SysMsg {
                text: "只有行会掌门人才能申请!!!".to_string(),
            });
            return GuildWarOutcome {
                events,
                gold_spent,
                request_ok: false,
            };
        }
        if req.server_index != 0 {
            events.push(GuildWarEvent::SysMsg {
                text: "这个命令不能在本服务器上使用!!!".to_string(),
            });
            return GuildWarOutcome {
                events,
                gold_spent,
                request_ok: false,
            };
        }
        // `IGuild guild = FindGuild(sGuildName)`（`:3361`）——NPC 层已查过一次，此处 oracle 再查。
        if self.find_guild(req.target_guild).is_none() {
            events.push(GuildWarEvent::SysMsg {
                text: "行会不存在!!!".to_string(),
            });
            return GuildWarOutcome {
                events,
                gold_spent,
                request_ok: false,
            };
        }
        // 掌门人必然 `MyGuild != null`；本会须在会表内（生产路径 = `MemberOfGuild` 结果）。
        let my_name = req.requester_guild.unwrap_or_default();
        let Some(my_idx) = self.guilds.iter().position(|g| g.name == my_name) else {
            return GuildWarOutcome {
                events,
                gold_spent,
                request_ok: false,
            };
        };
        let target_idx = self
            .guilds
            .iter()
            .position(|g| g.name == req.target_guild)
            .expect("target checked above");

        // `MyGuild.AddWarGuild(guild)`（`:3368`）；其内无条件 `RefMemberName()` + `UpdateGuildFile()`。
        let first = self.guilds[my_idx].add_war_guild(req.target_guild, cfg, now_tick);
        for text in &first.messages {
            events.push(GuildWarEvent::GuildMsg {
                guild: my_name.to_string(),
                text: text.clone(),
            });
        }
        for member in self.guilds[my_idx].ref_member_name(&online) {
            events.push(GuildWarEvent::RefShowName {
                guild: my_name.to_string(),
                member,
            });
        }

        // `if (warGuild.WarTick > 0)`（`:3369`）——只有 N2 的「已战追加重复」路径会给非 0 `WarTick`。
        let mut request_ok = false;
        // 0=unset 哨兵（卡 openmir2-negativetick-family-fix）：负 tick 域下开战写入为负，
        // `> 0` 会把「已开战」误判成「未开战」⇒ 对向 AddWarGuild 跳过、申请静默失败。
        if first.result.war_tick != 0 {
            let second = self.guilds[target_idx].add_war_guild(my_name, cfg, now_tick);
            for text in &second.messages {
                events.push(GuildWarEvent::GuildMsg {
                    guild: req.target_guild.to_string(),
                    text: text.clone(),
                });
            }
            for member in self.guilds[target_idx].ref_member_name(&online) {
                events.push(GuildWarEvent::RefShowName {
                    guild: req.target_guild.to_string(),
                    member,
                });
            }
            if second.result.guild_name.is_empty() {
                request_ok = true;
            }
            // else：oracle `warGuild.WarTick = 0;`（`:3373`）是对 **本地副本** 赋值
            //（`WarGuild` 是 record struct）⇒ 列表零副作用，仅令 `boReQuestOk` 保持 false。
        }
        if request_ok {
            events.push(GuildWarEvent::ServerGroupMsg {
                guild: my_name.to_string(),
            });
            events.push(GuildWarEvent::ServerGroupMsg {
                guild: req.target_guild.to_string(),
            });
        }
        GuildWarOutcome {
            events,
            gold_spent,
            request_ok,
        }
    }

    /// 行会战宣战全链的**意图臂**（卡 `openmir2-guild-war-intent`，T-334；B1+B2+B3，D3=A 刷新）。
    ///
    /// 与字面臂 [`Self::request_guild_war`] 的文字与帧面同源，但门序按 B3 修 N6：
    /// **先判目标 / 掌门 / 0 区 / 钱，再扣钱**（非掌门 / 非 0 区 / 目标缺失不再白扣）。
    /// 双向 `AddWarGuild` 走 [`GuildState::add_war_guild_intent`]（B1：找到 ⇒ 刷新该项、
    /// 没找到 ⇒ 新建；均只发一条消息、**不追加重复条目**）。`SS_207` 在双向都成功后发两条。
    ///
    /// **接受的副作用**（D3=A 刷新的直接结果，卡面写明）：交战中重复宣战会付 `GuildWarPrice`
    /// 把战争续满（可无限延长）。
    pub fn request_guild_war_intent(
        &mut self,
        req: &GuildWarRequest<'_>,
        cfg: &GuildConfig,
        now_tick: i32,
        online: impl Fn(&str) -> bool,
    ) -> GuildWarOutcome {
        let mut events = Vec::new();
        // ---- 第 1 层（B3 门序）：目标存在 ----
        if self.find_guild(req.target_guild).is_none() {
            events.push(GuildWarEvent::SysMsg {
                text: format!("行会 {} 不存在!!!", req.target_guild),
            });
            return GuildWarOutcome {
                events,
                gold_spent: 0,
                request_ok: false,
            };
        }
        // ---- 第 2 层：`PlayObject.ReQuestGuildWar` 的三道门（B3：全部先于扣钱）----
        if req.requester_guild.is_none() || req.requester_rank_no != 1 {
            events.push(GuildWarEvent::SysMsg {
                text: "只有行会掌门人才能申请!!!".to_string(),
            });
            return GuildWarOutcome {
                events,
                gold_spent: 0,
                request_ok: false,
            };
        }
        if req.server_index != 0 {
            events.push(GuildWarEvent::SysMsg {
                text: "这个命令不能在本服务器上使用!!!".to_string(),
            });
            return GuildWarOutcome {
                events,
                gold_spent: 0,
                request_ok: false,
            };
        }
        if self.find_guild(req.target_guild).is_none() {
            events.push(GuildWarEvent::SysMsg {
                text: "行会不存在!!!".to_string(),
            });
            return GuildWarOutcome {
                events,
                gold_spent: 0,
                request_ok: false,
            };
        }
        // ---- 金币门（NPC 层）：过了才扣（B3）----
        if req.gold < req.war_price {
            events.push(GuildWarEvent::SysMsg {
                text: "你没有足够的金币!!!".to_string(),
            });
            return GuildWarOutcome {
                events,
                gold_spent: 0,
                request_ok: false,
            };
        }
        let gold_spent = req.war_price;

        let my_name = req.requester_guild.unwrap_or_default();
        let Some(my_idx) = self.guilds.iter().position(|g| g.name == my_name) else {
            return GuildWarOutcome {
                events,
                gold_spent,
                request_ok: false,
            };
        };
        let target_idx = self
            .guilds
            .iter()
            .position(|g| g.name == req.target_guild)
            .expect("target checked above");

        let first = self.guilds[my_idx].add_war_guild_intent(req.target_guild, cfg, now_tick);
        for text in &first.messages {
            events.push(GuildWarEvent::GuildMsg {
                guild: my_name.to_string(),
                text: text.clone(),
            });
        }
        for member in self.guilds[my_idx].ref_member_name(&online) {
            events.push(GuildWarEvent::RefShowName {
                guild: my_name.to_string(),
                member,
            });
        }

        // 双向：目标会也建/刷新对本会的战表项（意图臂下每次都返回真实条目）。
        let second = self.guilds[target_idx].add_war_guild_intent(my_name, cfg, now_tick);
        for text in &second.messages {
            events.push(GuildWarEvent::GuildMsg {
                guild: req.target_guild.to_string(),
                text: text.clone(),
            });
        }
        for member in self.guilds[target_idx].ref_member_name(&online) {
            events.push(GuildWarEvent::RefShowName {
                guild: req.target_guild.to_string(),
                member,
            });
        }
        // 字面臂的 `boReQuestOk` 条件（反向后战表本不存在 ⇒ 目标会返回 default）在意图臂下
        // 退化为「反向条目是否真的写入」——写入了（非盟友）就是成功。
        let request_ok = !second.result.guild_name.is_empty();
        if request_ok {
            events.push(GuildWarEvent::ServerGroupMsg {
                guild: my_name.to_string(),
            });
            events.push(GuildWarEvent::ServerGroupMsg {
                guild: req.target_guild.to_string(),
            });
        }
        GuildWarOutcome {
            events,
            gold_spent,
            request_ok,
        }
    }
}

/// `string.Compare(a, b, StringComparison.OrdinalIgnoreCase)` 的 `Ordering` 口径。
///
/// oracle 逐 UTF-16 码元比（先 `ToUpper`）；本仓会名/成员名为 BMP，`String` 的字节序与
/// UTF-16 码元序一致，故用 [`to_upper`] 后比较。
fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    to_upper(a).cmp(&to_upper(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_data::guild::{
        GuildConfValues, GuildFileBody, GuildRankRecord, GuildRecord, WarGuildRecord,
    };

    fn cfg() -> GuildConfig {
        GuildConfig::default()
    }

    fn record(name: &str, ranks: Vec<GuildRankRecord>, wars: Vec<WarGuildRecord>) -> GuildRecord {
        GuildRecord {
            name: name.to_string(),
            conf: GuildConfValues::default(),
            body: GuildFileBody {
                notices: vec!["n1".into()],
                wars,
                allies: Vec::new(),
                ranks,
            },
        }
    }

    // ---- check_guild_name（N4） ----

    #[test]
    fn check_guild_name_rejects_over_length() {
        assert!(check_guild_name("123456789012345", 15)); // 15 字符 = 上限内
        assert!(!check_guild_name("1234567890123456", 15)); // 16 > 15
    }

    #[test]
    fn check_guild_name_rejects_forbidden_chars_except_last() {
        // 首字符非法 ⇒ false。
        assert!(!check_guild_name(" 会名", 15));
        assert!(!check_guild_name("/会名", 15));
        assert!(!check_guild_name("<>会名", 15));
        // N4：末字符非法但循环不比它 ⇒ true（照搬）。
        assert!(check_guild_name("会名>", 15));
        assert!(check_guild_name("会名 ", 15));
        // 单字符名：循环上界 0 ⇒ 恒 true（照搬）。
        assert!(check_guild_name(">", 15));
    }

    // ---- IsMember / GetRankName / GetChiefName ----

    #[test]
    fn is_member_is_case_sensitive_but_rank_name_is_not() {
        let mut g = GuildState::new("会");
        g.ranks.push(GuildRank {
            rank_no: 1,
            rank_name: "掌门人".into(),
            members: vec!["Alice".into()],
        });
        assert!(g.is_member("Alice"));
        assert!(!g.is_member("alice"), "IsMember 用 ==（大小写敏感）");
        assert_eq!(g.get_rank_name("alice"), Some((1, "掌门人".to_string())));
        assert_eq!(g.get_rank_name("ALICE"), Some((1, "掌门人".to_string())));
        assert_eq!(g.get_rank_name("Bob"), None);
    }

    #[test]
    fn chief_name_and_count() {
        let g = GuildState::new("会");
        assert_eq!(g.get_chief_name(), "");
        assert_eq!(g.count(), 0);
        let g2 = GuildState::from_record(&record(
            "会",
            vec![
                GuildRankRecord {
                    rank_no: 1,
                    rank_name: "掌门人".into(),
                    members: vec!["A".into()],
                },
                GuildRankRecord {
                    rank_no: 99,
                    rank_name: "行会成员".into(),
                    members: vec!["B".into(), "C".into()],
                },
            ],
            Vec::new(),
        ));
        assert_eq!(g2.get_chief_name(), "A");
        assert_eq!(g2.count(), 3);
        assert!(!g2.is_full(&GuildConfig {
            guild_member_max_limit: 4,
            ..cfg()
        }));
        assert!(g2.is_full(&GuildConfig {
            guild_member_max_limit: 3,
            ..cfg()
        }));
    }

    // ---- SetGuildInfo / AddMember / DelMember / CancelGuld ----

    #[test]
    fn set_guild_info_only_when_empty() {
        let mut g = GuildState::new("会");
        g.set_guild_info("A", &cfg());
        assert_eq!(g.ranks.len(), 1);
        assert_eq!(g.ranks[0].rank_no, 1);
        assert_eq!(g.ranks[0].rank_name, "掌门人");
        assert_eq!(g.ranks[0].members, vec!["A".to_string()]);
        g.set_guild_info("B", &cfg());
        assert_eq!(g.ranks[0].members, vec!["A".to_string()], "非空不改");
    }

    #[test]
    fn add_member_creates_rank_99() {
        let mut g = GuildState::new("会");
        g.set_guild_info("A", &cfg());
        g.add_member("B", &cfg(), 100);
        assert_eq!(g.ranks.len(), 2);
        assert_eq!(g.ranks[1].rank_no, 99);
        assert_eq!(g.ranks[1].rank_name, "行会成员");
        assert_eq!(g.ranks[1].members, vec!["B".to_string()]);
        assert!(g.bo_changed, "AddMember 调 UpdateGuildFile");
        assert_eq!(g.dw_save_tick, 100);
        g.add_member("C", &cfg(), 200);
        assert_eq!(g.ranks.len(), 2, "复用已有 99 封号");
        assert_eq!(g.ranks[1].members, vec!["B".to_string(), "C".to_string()]);
    }

    #[test]
    fn del_member_first_exact_match_only() {
        let mut g = GuildState::new("会");
        g.ranks.push(GuildRank {
            rank_no: 1,
            rank_name: "掌门人".into(),
            members: vec!["A".into()],
        });
        g.ranks.push(GuildRank {
            rank_no: 99,
            rank_name: "行会成员".into(),
            members: vec!["B".into(), "B".into()],
        });
        assert!(g.del_member("B", 10));
        assert_eq!(g.ranks[1].members, vec!["B".to_string()], "只删首个命中");
        assert!(!g.del_member("b", 20), "大小写敏感 ⇒ 不命中");
        assert!(g.del_member("A", 30));
        assert!(g.ranks[0].members.is_empty());
    }

    #[test]
    fn cancel_guld_requires_single_rank_single_member() {
        let mut g = GuildState::new("会");
        g.set_guild_info("A", &cfg());
        assert!(!g.cancel_guld("B"));
        assert!(g.cancel_guld("a"), "OrdinalIgnoreCase");
        assert!(g.ranks.is_empty(), "BackupGuildFile 清空");
        assert!(g.notices.is_empty());
    }

    #[test]
    fn del_human_obj_member_compare_equals_one_quirk() {
        let mut g = GuildState::new("会");
        g.ranks.push(GuildRank {
            rank_no: 1,
            rank_name: "掌门人".into(),
            members: vec!["b".into()],
        });
        // 等值 ⇒ Compare == 0 ⇒ 不动（照搬 oracle 附注）。
        assert_eq!(g.del_human_obj_member("b"), None);
        assert_eq!(g.ranks[0].members, vec!["b".to_string()]);
        // 小于目标 ⇒ Compare == -1 ⇒ 不动。
        assert_eq!(g.del_human_obj_member("c"), None);
        assert_eq!(g.ranks[0].members, vec!["b".to_string()]);
        // 大于目标且差恰为 1 ⇒ 命中，置默认（空名占位），返回旧名。
        assert_eq!(g.del_human_obj_member("a"), Some("b".to_string()));
        assert_eq!(g.ranks[0].members, vec![String::new()]);
        // 差为 2（`c/a`）⇒ 不命中（`Ordering::Greater` 会误清）。
        assert_eq!(g.del_human_obj_member("a"), None);
    }

    // ---- AddWarGuild（N2） ----

    #[test]
    fn add_war_guild_n2_not_in_war_is_noop() {
        let mut g = GuildState::new("会");
        let out = g.add_war_guild("敌", &cfg(), 500);
        assert!(g.wars.is_empty(), "N2：未在战 ⇒ 不生效");
        assert_eq!(out.result.war_tick, 0);
        assert_eq!(out.result.war_time, 0);
        assert!(out.messages.is_empty(), "未命中循环 ⇒ 不发消息");
        assert!(g.bo_changed);
    }

    #[test]
    fn add_war_guild_n2_already_at_war_duplicates() {
        let mut g = GuildState::new("会");
        g.wars.push(WarGuild {
            guild_name: "敌".into(),
            war_tick: 1,
            war_time: 100,
        });
        let out = g.add_war_guild("敌", &cfg(), 500);
        assert_eq!(g.wars.len(), 2, "N2：已在战 ⇒ 追加重复");
        assert_eq!(out.result.war_tick, 500);
        assert_eq!(out.result.war_time, 10_800_000);
        assert_eq!(out.messages.len(), 2);
        assert_eq!(out.messages[1], "***敌行会战争开始(三个小时)");
    }

    /// 卡 `openmir2-guild-ally-model-write`（S3）：`ally_guild` 按意图臂恢复 `Add`。
    ///
    /// 旧断言（`!is_ally_guild("友")`）钉的是 oracle **注释态**（`GuildInfo.cs:1016`
    /// 的 `//GuildAllList.Add(guild);`）——本卡是缺陷态订正，不是为迁就实现改期望；
    /// 「缺省仍不可达」的证明在卡面（生产无调用点 + `EnableAuthAlly` 恒 false）。
    #[test]
    fn ally_guild_registers_and_dedupes() {
        let mut g = GuildState::new("会");
        g.ally_guild("友");
        assert!(g.is_ally_guild("友"), "意图臂：Add 入表");
        g.ally_guild("友");
        assert_eq!(
            g.allies,
            vec!["友".to_string()],
            "已在表 ⇒ 直接 return（去重）"
        );
        assert!(g.del_ally_guild("友"), "命中 ⇒ 删");
        assert!(!g.is_ally_guild("友"));
        assert!(
            !g.del_ally_guild("友"),
            "未命中 ⇒ false（oracle RemoveAt 分支不命中）"
        );
    }

    /// 落盘面：`to_record` 把 `GuildAllList` 透传给 `mir2-data` 的保存体
    /// （`+名` 字节与读档往返见 `mir2-data` 的 `allies_section_round_trips`）。
    #[test]
    fn ally_guild_reaches_record_body() {
        let mut g = GuildState::new("会");
        g.ally_guild("友");
        assert_eq!(g.to_record().body.allies, vec!["友".to_string()]);
    }

    // ---- UpdateRank ----

    fn two_rank_guild() -> GuildState {
        let mut g = GuildState::new("会");
        g.ranks.push(GuildRank {
            rank_no: 1,
            rank_name: "掌门人".into(),
            members: vec!["A".into()],
        });
        g.ranks.push(GuildRank {
            rank_no: 99,
            rank_name: "行会成员".into(),
            members: vec!["B".into()],
        });
        g
    }

    #[test]
    fn update_rank_unchanged_returns_minus_one() {
        let mut g = two_rank_guild();
        let data = "#1 掌门人\rA\r#99 行会成员\rB\r";
        assert_eq!(g.update_rank(data, &cfg(), 0, |_| true), -1);
        assert_eq!(g.ranks.len(), 2, "未变化不改");
    }

    #[test]
    fn update_rank_success_clears_ranks_n3() {
        let mut g = two_rank_guild();
        let data = "#1 掌门人甲\rA\r#99 行会成员\rB\r";
        assert_eq!(g.update_rank(data, &cfg(), 7, |_| true), 0);
        assert!(g.ranks.is_empty(), "N3：成功路径 RankList 置空");
        assert!(g.bo_changed);
        assert_eq!(g.dw_save_tick, 7);
    }

    #[test]
    fn update_rank_no_chief_returns_minus_two_or_three() {
        let mut g = two_rank_guild();
        assert_eq!(g.update_rank("#99 行会成员\rB\r", &cfg(), 0, |_| true), -2);
        assert_eq!(g.update_rank("#1 \rA\r", &cfg(), 0, |_| true), -3);
    }

    #[test]
    fn update_rank_chief_member_count_gate() {
        let mut g = two_rank_guild();
        // 3 名掌门成员 ⇒ -4（Count > 2）。
        let data = "#1 掌门人\rA A2 A3\r";
        assert_eq!(g.update_rank(data, &cfg(), 0, |_| true), -4);
        // 1 名掌门成员且离线 ⇒ n28 = 1-1 = 0 ⇒ -5。
        assert_eq!(g.update_rank("#1 掌门人\rA\r", &cfg(), 0, |_| false), -5);
    }

    #[test]
    fn update_rank_missing_old_member_returns_minus_six() {
        let mut g = two_rank_guild();
        // 新表少了 B ⇒ -6。
        let data = "#1 掌门人\rA\r";
        assert_eq!(g.update_rank(data, &cfg(), 0, |_| true), -6);
    }

    #[test]
    fn update_rank_duplicate_rank_no_returns_minus_seven() {
        let mut g = two_rank_guild();
        let data = "#1 掌门人\rA\r#1 副掌门\rB\r";
        assert_eq!(g.update_rank(data, &cfg(), 0, |_| true), -7);
    }

    #[test]
    fn update_rank_parses_rank_name_with_angle_and_space() {
        let mut g = GuildState::new("会");
        g.ranks.push(GuildRank {
            rank_no: 1,
            rank_name: "旧名".into(),
            members: vec!["A".into()],
        });
        // `#1 <张三` ⇒ RankNo=1、RankName=「张三」（`<` 为分隔符）；成功。
        let data = "#1 <张三\rA\r";
        assert_eq!(g.update_rank(data, &cfg(), 0, |_| true), 0);
        assert!(g.ranks.is_empty());
    }

    // ---- GuildManager ----

    #[test]
    fn manager_add_del_find_and_case_sensitivity() {
        let mut m = GuildManager::new();
        assert!(m.add_guild("会甲", "A", &cfg()));
        assert!(!m.add_guild("会甲", "B", &cfg()), "重名（大小写敏感）");
        assert!(m.add_guild("会丙", "C", &cfg()), "可建第二会");
        assert!(m.find_guild("会甲").is_some());
        assert!(m.find_guild("会甲").unwrap().is_member("A"));
        assert_eq!(m.member_of_guild("A"), Some("会甲"));
        // DelGuild：rankCount > 1 ⇒ 拒删。
        m.find_guild_mut("会甲").unwrap().add_member("B", &cfg(), 1);
        assert!(m.del_guild("会甲").is_none());
        // 单 rank ⇒ 可删（大小写不敏感）；返回清空后的记录。
        let removed = m.del_guild("会丙").expect("单 rank 可删");
        assert_eq!(removed.name, "会丙");
        assert!(removed.body.ranks.is_empty(), "BackupGuildFile 清空");
        assert!(m.find_guild("会丙").is_none());
    }

    #[test]
    fn manager_run_ends_expired_wars() {
        let mut m = GuildManager::new();
        m.add_guild("会甲", "A", &cfg());
        m.find_guild_mut("会甲").unwrap().wars.push(WarGuild {
            guild_name: "敌".into(),
            war_tick: 100,
            war_time: 50,
        });
        // now=140 ⇒ 140-100=40 <= 50 ⇒ 未完。
        assert!(m.run(140).is_empty());
        // now=151 ⇒ 51 > 50 ⇒ 结束；事件序 = WarEnded → Save{UpdateGuildFile}。
        let events = m.run(151);
        assert_eq!(events.len(), 2);
        let GuildRunEvent::WarEnded { enemy, message, .. } = &events[0] else {
            panic!("首事件必须是 WarEnded");
        };
        assert_eq!(enemy, "敌");
        assert_eq!(message, "***敌行会战争结束");
        assert_eq!(
            events[1],
            GuildRunEvent::Save {
                guild: "会甲".into(),
                reason: GuildSaveReason::UpdateGuildFile
            }
        );
        assert!(m.find_guild("会甲").unwrap().wars.is_empty());
    }

    // ---- F-1：bo_changed / dw_save_tick 与 oracle GuildInfo.BoChanged / DwSaveTick 等价 ----

    #[test]
    fn f1_load_marks_ini_dirty() {
        let g = GuildState::from_record(&record("会", Vec::new(), Vec::new()));
        assert!(
            g.bo_changed,
            "LoadGuild → GuildConf.LoadConfig 经 5 个 setter ⇒ BoChanged=true"
        );
        assert_eq!(g.dw_save_tick, 0, "加载不推 DwSaveTick");
    }

    #[test]
    fn f1_create_guild_is_clean() {
        let mut m = GuildManager::new();
        assert!(m.add_guild("会甲", "A", &cfg()));
        let g = m.find_guild("会甲").unwrap();
        assert!(!g.bo_changed, "AddGuild 只 SetGuildInfo ⇒ BoChanged=false");
        assert_eq!(g.dw_save_tick, 0, "AddGuild 不推 DwSaveTick");
        assert!(g.is_member("A"));
    }

    #[test]
    fn f1_set_guild_info_does_not_mark_dirty() {
        let mut g = GuildState::new("会");
        g.set_guild_info("A", &cfg());
        assert!(!g.bo_changed, "SetGuildInfo 只 SaveGuildInfoFile");
        assert_eq!(g.dw_save_tick, 0);
    }

    #[test]
    fn f1_ally_ops_do_not_mark_dirty() {
        let mut g = GuildState::from_record(&record("会", Vec::new(), Vec::new()));
        g.bo_changed = false; // 加载后为 true，本用例只验证 ally 路径不置位
        g.ally_guild("友");
        assert!(!g.bo_changed, "AllyGuild 只 SaveGuildInfoFile");
        g.del_ally_guild("友");
        assert!(!g.bo_changed, "DelAllyGuild 只 SaveGuildInfoFile");
    }

    #[test]
    fn f1_backup_does_not_mark_dirty() {
        let mut g = GuildState::new("会");
        g.set_guild_info("A", &cfg());
        g.bo_changed = false;
        g.dw_save_tick = 0;
        g.backup_guild_file();
        assert!(g.ranks.is_empty());
        assert!(!g.bo_changed, "BackupGuildFile 只 SaveGuildInfoFile");
        assert_eq!(g.dw_save_tick, 0);
    }

    #[test]
    fn f1_check_save_guild_file_throttle() {
        let mut g = GuildState::from_record(&record("会", Vec::new(), Vec::new()));
        assert!(g.bo_changed);
        assert!(!g.check_save_guild_file(30_000), "差值 == 30000 不 > 阈");
        assert!(g.check_save_guild_file(30_001), "> 30000 ⇒ 落盘 + 清标记");
        assert!(!g.bo_changed);
        assert!(!g.check_save_guild_file(60_000), "已清 ⇒ 不再落盘");
    }

    // ---- 加载/落盘 往返 ----

    #[test]
    fn from_record_to_body_roundtrip() {
        let rec = record(
            "会",
            vec![GuildRankRecord {
                rank_no: 1,
                rank_name: "掌门人".into(),
                members: vec!["A".into(), "A2".into()],
            }],
            vec![WarGuildRecord {
                guild_name: "敌".into(),
                war_tick: 42,
                war_time: 0,
            }],
        );
        let g = GuildState::from_record(&rec);
        assert_eq!(g.count(), 2);
        assert_eq!(g.wars.len(), 1);
        let back = g.to_body();
        assert_eq!(back, rec.body);
    }

    // ---- ⑧-5 宣战全链（NPC 层 + `PlayObject` 层） ----

    fn guild_with_chief(name: &str, chief: &str) -> GuildState {
        let mut g = GuildState::new(name);
        g.set_guild_info(chief, &cfg());
        g
    }

    fn war_req<'a>(
        my: Option<&'a str>,
        rank: i16,
        server: i32,
        target: &'a str,
        gold: i32,
        price: i32,
    ) -> GuildWarRequest<'a> {
        GuildWarRequest {
            requester_guild: my,
            requester_rank_no: rank,
            server_index: server,
            target_guild: target,
            gold,
            war_price: price,
        }
    }

    #[test]
    fn request_guild_war_target_missing() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 0, "无此会", 50_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "行会 无此会 不存在!!!".into()
            }]
        );
        assert_eq!(out.gold_spent, 0);
        assert!(!out.request_ok);
    }

    #[test]
    fn request_guild_war_insufficient_gold() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 0, "会B", 29_999, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "你没有足够的金币!!!".into()
            }]
        );
        assert_eq!(out.gold_spent, 0);
        assert!(!out.request_ok);
    }

    #[test]
    fn request_guild_war_non_master_still_pays_gold() {
        // oracle 怪行为：`GuildOfficial.cs:186` 先扣钱，`:188` 才判掌门 ⇒ 非掌门也白扣。
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 99, 0, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "只有行会掌门人才能申请!!!".into()
            }]
        );
        assert_eq!(out.gold_spent, 30_000, "非掌门也扣 GuildWarPrice");
        assert!(!out.request_ok);
        assert!(mgr.guilds[0].wars.is_empty());
    }

    #[test]
    fn request_guild_war_no_guild_still_pays_gold() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war(
            &war_req(None, 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "只有行会掌门人才能申请!!!".into()
            }]
        );
        assert_eq!(out.gold_spent, 30_000);
    }

    #[test]
    fn request_guild_war_non_zero_server_still_pays_gold() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 3, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "这个命令不能在本服务器上使用!!!".into()
            }]
        );
        assert_eq!(out.gold_spent, 30_000);
    }

    #[test]
    fn request_guild_war_not_at_war_is_n2_noop() {
        // N2 反逻辑：未在战 ⇒ `AddWarGuild` 返回 `default`（`WarTick=0`）⇒ 宣战不生效。
        let mut mgr = GuildManager::new();
        let mut a = guild_with_chief("会A", "A1");
        a.ranks[0].members.push("A2".into());
        mgr.guilds.push(a);
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert!(!out.request_ok);
        assert_eq!(out.gold_spent, 30_000);
        assert!(mgr.guilds[0].wars.is_empty(), "N2：未战宣战不生效");
        assert!(mgr.guilds[1].wars.is_empty());
        assert!(!out
            .events
            .iter()
            .any(|e| matches!(e, GuildWarEvent::GuildMsg { .. })));
        assert!(!out
            .events
            .iter()
            .any(|e| matches!(e, GuildWarEvent::ServerGroupMsg { .. })));
        // `AddWarGuild` 无条件调 `RefMemberName` ⇒ 本会在线成员各一条 `RefShowName`。
        assert_eq!(
            out.events,
            vec![
                GuildWarEvent::RefShowName {
                    guild: "会A".into(),
                    member: "A1".into()
                },
                GuildWarEvent::RefShowName {
                    guild: "会A".into(),
                    member: "A2".into()
                },
            ]
        );
    }

    #[test]
    fn request_guild_war_asymmetric_duplicates_and_broadcasts_ss207() {
        // 非对称态（本会已战、目标未列本会）⇒ N2 追加重复 + `warGuild.WarTick>0` ⇒ 反向默认值 ⇒ `boReQuestOk`。
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        mgr.guilds[0].wars.push(WarGuild {
            guild_name: "会B".into(),
            war_tick: 100,
            war_time: 10_800_000,
        });
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            2_000,
            |_| true,
        );
        assert!(out.request_ok);
        assert_eq!(mgr.guilds[0].wars.len(), 2, "N2：已战 ⇒ 追加重复条目");
        assert_eq!(mgr.guilds[0].wars[1].war_tick, 2_000);
        assert_eq!(mgr.guilds[0].wars[1].war_time, GUILD_WAR_TIME_DEFAULT);
        assert!(
            mgr.guilds[1].wars.is_empty(),
            "目标未在战 ⇒ 反向默认值，不追加"
        );
        assert_eq!(
            out.events,
            vec![
                GuildWarEvent::GuildMsg {
                    guild: "会A".into(),
                    text: "***会B行会战争将持续三个小时。".into()
                },
                GuildWarEvent::GuildMsg {
                    guild: "会A".into(),
                    text: "***会B行会战争开始(三个小时)".into()
                },
                GuildWarEvent::RefShowName {
                    guild: "会A".into(),
                    member: "A1".into()
                },
                GuildWarEvent::RefShowName {
                    guild: "会B".into(),
                    member: "B1".into()
                },
                GuildWarEvent::ServerGroupMsg {
                    guild: "会A".into()
                },
                GuildWarEvent::ServerGroupMsg {
                    guild: "会B".into()
                },
            ]
        );
    }

    /// 牙（卡 `openmir2-negativetick-family-fix`，总监 2026-12-13 追加裁定 ②(b)）：
    /// 负 tick 域下「已战」写入为负，0=unset 哨兵必须把负 `war_tick` 视为已战
    /// （修前 `war_tick > 0` 会整段跳过反向 `AddWarGuild` ⇒ 掌门申请静默失败、无 `SS_207`）。
    ///
    /// 三条牙：① 负域开战申请成功并出现 SS_207×2；② `war_tick == 0` 视为未开战；
    /// ③ 到期自解路径不变（`now_tick.wrapping_sub(war_tick) > war_time`，负域差值正常）。
    #[test]
    fn request_guild_war_negative_tick_still_broadcasts_ss207() {
        const NEG: i32 = -1_143_801_328; // 本机 2026-12-13 `Environment.TickCount` 形态
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        mgr.guilds[0].wars.push(WarGuild {
            guild_name: "会B".into(),
            war_tick: NEG,
            war_time: 10_800_000,
        });
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            NEG + 1_000,
            |_| true,
        );
        assert!(
            out.request_ok,
            "负域已战必须进入反向 AddWarGuild 臂（0=unset 哨兵）"
        );
        assert_eq!(mgr.guilds[0].wars.len(), 2, "N2：已战 ⇒ 追加重复条目");
        assert_eq!(mgr.guilds[0].wars[1].war_tick, NEG + 1_000);
        assert!(mgr.guilds[1].wars.is_empty(), "目标未在战 ⇒ 不追加");
        let ss207 = out
            .events
            .iter()
            .filter(|e| matches!(e, GuildWarEvent::ServerGroupMsg { .. }))
            .count();
        assert_eq!(ss207, 2, "SS_207 = 2（A/B 两侧；修前为 0）");

        // 牙 ②：返回的 `war_tick == 0`（= now_tick 恰为 0 的退化窗口）视为 unset ⇒ 反向臂不触发。
        // （`add_war_guild` 会把命中条目的 `war_tick` 覆写为 now_tick，因此只有 now_tick==0 才可能返回 0。）
        let mut mgr0 = GuildManager::new();
        mgr0.guilds.push(guild_with_chief("会A", "A1"));
        mgr0.guilds.push(guild_with_chief("会B", "B1"));
        mgr0.guilds[0].wars.push(WarGuild {
            guild_name: "会B".into(),
            war_tick: 1,
            war_time: 10_800_000,
        });
        let out0 = mgr0.request_guild_war(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            0,
            |_| true,
        );
        assert!(!out0.request_ok, "war_tick == 0（unset）⇒ 不发 SS_207");

        // 牙 ③：到期自解按 wrapping 差值；负域内 now - war_tick 为正常小正。
        let mut mgr3 = GuildManager::new();
        mgr3.guilds.push(guild_with_chief("会A", "A1"));
        mgr3.guilds[0].wars.push(WarGuild {
            guild_name: "会B".into(),
            war_tick: NEG,
            war_time: 1_000,
        });
        let ev = mgr3.run(NEG + 1_001); // wrapping 差值 1001 > war_time 1000（严格 >）
        assert!(
            ev.iter()
                .any(|e| matches!(e, GuildRunEvent::WarEnded { .. })),
            "负域到期自解必须仍然生效"
        );
    }

    #[test]
    fn request_guild_war_both_at_war_duplicates_without_ss207() {
        // 对称战态 ⇒ 反向 `AddWarGuild` 命中 ⇒ `result.Guild != null` ⇒ `WarTick=0`（副本）⇒ 不发 `SS_207`。
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        mgr.guilds[0].wars.push(WarGuild {
            guild_name: "会B".into(),
            war_tick: 100,
            war_time: 10_800_000,
        });
        mgr.guilds[1].wars.push(WarGuild {
            guild_name: "会A".into(),
            war_tick: 100,
            war_time: 10_800_000,
        });
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            2_000,
            |_| true,
        );
        assert!(!out.request_ok, "反向命中 ⇒ boReQuestOk 保持 false");
        assert_eq!(mgr.guilds[0].wars.len(), 2);
        assert_eq!(mgr.guilds[1].wars.len(), 2);
        assert_eq!(
            out.events
                .iter()
                .filter(|e| matches!(e, GuildWarEvent::GuildMsg { .. }))
                .count(),
            4,
            "两次 AddWarGuild 各两条"
        );
        assert!(!out
            .events
            .iter()
            .any(|e| matches!(e, GuildWarEvent::ServerGroupMsg { .. })));
    }

    #[test]
    fn request_guild_war_ally_is_skipped_by_add_war_guild() {
        let mut mgr = GuildManager::new();
        let mut a = guild_with_chief("会A", "A1");
        a.allies.push("会B".into());
        mgr.guilds.push(a);
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert!(!out.request_ok);
        assert_eq!(out.gold_spent, 30_000);
        assert!(
            mgr.guilds[0].wars.is_empty(),
            "盟友 ⇒ AddWarGuild body 跳过"
        );
        assert_eq!(
            out.events,
            vec![GuildWarEvent::RefShowName {
                guild: "会A".into(),
                member: "A1".into()
            }]
        );
    }

    #[test]
    fn request_then_run_expires_war_n2() {
        let mut conf = cfg();
        conf.guild_war_time = 1_000;
        let mut mgr = GuildManager::new();
        let mut a = guild_with_chief("会A", "A1");
        a.wars.push(WarGuild {
            guild_name: "会B".into(),
            war_tick: 2_000,
            war_time: 1_000,
        });
        mgr.guilds.push(a);
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &conf,
            2_000,
            |_| true,
        );
        assert!(out.request_ok);
        assert_eq!(mgr.guilds[0].wars.len(), 2);
        // 原始 + 重复两条 `war_tick == 2000` ⇒ 同刻到期。
        assert!(mgr.run(3_000).is_empty(), "差 == WarTime 不过期");
        assert_eq!(mgr.guilds[0].wars.len(), 2);
        let events = mgr.run(3_001);
        let ended: Vec<(&str, &str, &str)> = events
            .iter()
            .filter_map(|e| match e {
                GuildRunEvent::WarEnded {
                    guild,
                    enemy,
                    message,
                } => Some((guild.as_str(), enemy.as_str(), message.as_str())),
                GuildRunEvent::Save { .. } => None,
            })
            .collect();
        assert_eq!(ended.len(), 2);
        assert_eq!(ended[0].0, "会A");
        assert_eq!(ended[0].1, "会B");
        assert_eq!(ended[0].2, "***会B行会战争结束");
        assert!(mgr.guilds[0].wars.is_empty());
        assert!(mgr.guilds[0].bo_changed, "Run 到期 ⇒ UpdateGuildFile 置脏");
    }

    // ---- 意图臂（T-334）：B1 刷新 / B3 先判后扣 ----

    #[test]
    fn add_war_guild_intent_first_creates_single_entry() {
        let mut g = GuildState::new("会");
        let out = g.add_war_guild_intent("敌", &cfg(), 500);
        assert_eq!(g.wars.len(), 1, "意图臂：未在战 ⇒ 建一条");
        assert_eq!(g.wars[0].war_tick, 500);
        assert_eq!(g.wars[0].war_time, cfg().guild_war_time);
        assert_eq!(out.result.guild_name, "敌");
        assert_eq!(
            out.messages,
            vec!["***敌行会战争开始(三个小时)".to_string()]
        );
        assert!(g.bo_changed);
    }

    #[test]
    fn add_war_guild_intent_repeat_refreshes_same_entry() {
        let mut g = GuildState::new("会");
        g.wars.push(WarGuild {
            guild_name: "敌".into(),
            war_tick: 1,
            war_time: 100,
        });
        let out = g.add_war_guild_intent("敌", &cfg(), 500);
        assert_eq!(g.wars.len(), 1, "D3=A 刷新：不追加重复条目");
        assert_eq!(g.wars[0].war_tick, 500, "列表项被真正写回（不是副本语义）");
        assert_eq!(g.wars[0].war_time, cfg().guild_war_time);
        assert_eq!(out.result.war_tick, 500);
        assert_eq!(
            out.messages,
            vec!["***敌行会战争将持续三个小时。".to_string()]
        );
    }

    #[test]
    fn request_guild_war_intent_non_master_pays_nothing() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war_intent(
            &war_req(Some("会A"), 99, 0, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "只有行会掌门人才能申请!!!".into()
            }]
        );
        assert_eq!(out.gold_spent, 0, "B3：判掌门在扣钱之前 ⇒ 不白扣");
        assert!(!out.request_ok);
        assert!(mgr.guilds[0].wars.is_empty());
    }

    #[test]
    fn request_guild_war_intent_no_guild_pays_nothing() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war_intent(
            &war_req(None, 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(out.gold_spent, 0);
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "只有行会掌门人才能申请!!!".into()
            }]
        );
    }

    #[test]
    fn request_guild_war_intent_non_zero_server_pays_nothing() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war_intent(
            &war_req(Some("会A"), 1, 3, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(out.gold_spent, 0);
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "这个命令不能在本服务器上使用!!!".into()
            }]
        );
    }

    #[test]
    fn request_guild_war_intent_target_missing_pays_nothing() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        let out = mgr.request_guild_war_intent(
            &war_req(Some("会A"), 1, 0, "无此会", 50_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(out.gold_spent, 0);
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "行会 无此会 不存在!!!".into()
            }]
        );
    }

    #[test]
    fn request_guild_war_intent_insufficient_gold_pays_nothing() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war_intent(
            &war_req(Some("会A"), 1, 0, "会B", 29_999, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(out.gold_spent, 0);
        assert_eq!(
            out.events,
            vec![GuildWarEvent::SysMsg {
                text: "你没有足够的金币!!!".into()
            }]
        );
    }

    #[test]
    fn request_guild_war_intent_first_declaration_creates_both_and_ss207() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war_intent(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert_eq!(out.gold_spent, 30_000);
        assert!(out.request_ok, "双向建表成功 ⇒ SS_207");
        assert_eq!(mgr.guilds[0].wars.len(), 1);
        assert_eq!(mgr.guilds[1].wars.len(), 1);
        assert_eq!(mgr.guilds[0].wars[0].guild_name, "会B");
        assert_eq!(mgr.guilds[1].wars[0].guild_name, "会A");
        assert_eq!(mgr.guilds[0].wars[0].war_tick, 1_000);
        assert_eq!(mgr.guilds[1].wars[0].war_tick, 1_000);
        let msgs: Vec<(&str, &str)> = out
            .events
            .iter()
            .filter_map(|e| match e {
                GuildWarEvent::GuildMsg { guild, text } => Some((guild.as_str(), text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            msgs,
            vec![
                ("会A", "***会B行会战争开始(三个小时)"),
                ("会B", "***会A行会战争开始(三个小时)"),
            ]
        );
        let ss207 = out
            .events
            .iter()
            .filter(|e| matches!(e, GuildWarEvent::ServerGroupMsg { .. }))
            .count();
        assert_eq!(ss207, 2, "SS_207 ×2（本会 + 目标会）");
    }

    #[test]
    fn request_guild_war_intent_repeat_refreshes_both_sides_single_entry() {
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let first = mgr.request_guild_war_intent(
            &war_req(Some("会A"), 1, 0, "会B", 60_000, 30_000),
            &cfg(),
            1_000,
            |_| true,
        );
        assert!(first.request_ok);
        // 第二次宣战（tick 1_500）：两面各刷新一条，不新增。
        let second = mgr.request_guild_war_intent(
            &war_req(Some("会A"), 1, 0, "会B", 60_000, 30_000),
            &cfg(),
            1_500,
            |_| true,
        );
        assert_eq!(
            second.gold_spent, 30_000,
            "刷新语义下重复宣战照收 3 万（卡面写明）"
        );
        assert_eq!(mgr.guilds[0].wars.len(), 1);
        assert_eq!(mgr.guilds[1].wars.len(), 1);
        assert_eq!(mgr.guilds[0].wars[0].war_tick, 1_500);
        assert_eq!(mgr.guilds[1].wars[0].war_tick, 1_500);
        let msgs: Vec<(&str, &str)> = second
            .events
            .iter()
            .filter_map(|e| match e {
                GuildWarEvent::GuildMsg { guild, text } => Some((guild.as_str(), text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(
            msgs,
            vec![
                ("会A", "***会B行会战争将持续三个小时。"),
                ("会B", "***会A行会战争将持续三个小时。"),
            ]
        );
    }

    #[test]
    fn request_guild_war_intent_then_run_expires_single_entry() {
        let mut conf = cfg();
        conf.guild_war_time = 1_000;
        let mut mgr = GuildManager::new();
        mgr.guilds.push(guild_with_chief("会A", "A1"));
        mgr.guilds.push(guild_with_chief("会B", "B1"));
        let out = mgr.request_guild_war_intent(
            &war_req(Some("会A"), 1, 0, "会B", 30_000, 30_000),
            &conf,
            2_000,
            |_| true,
        );
        assert!(out.request_ok);
        assert_eq!(mgr.guilds[0].wars.len(), 1);
        assert!(mgr.run(3_000).is_empty(), "差 == WarTime 不过期");
        let events = mgr.run(3_001);
        let ended: Vec<(&str, &str, &str)> = events
            .iter()
            .filter_map(|e| match e {
                GuildRunEvent::WarEnded {
                    guild,
                    enemy,
                    message,
                } => Some((guild.as_str(), enemy.as_str(), message.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(ended.len(), 2, "两面各到期一条（每面单条）");
        assert_eq!(ended[0], ("会A", "会B", "***会B行会战争结束"));
        assert!(mgr.guilds[0].wars.is_empty());
    }

    /// T6（简报 §4）：公告分段 = `GetValidStr3(..., '\r')` + `RemoveEmptyEntries` 语义。
    /// 牙：换成朴素 `split('\r')` ⇒ `"a\r\rb"` 会多一个空段、`"\r"` 会得两个空段 ⇒ 红。
    #[test]
    fn notice_segments_follow_get_valid_str3_semantics() {
        assert_eq!(notices_from_text("a\rb\r"), vec!["a", "b"]);
        assert_eq!(notices_from_text("a\r\rb"), vec!["a", "b"]);
        assert_eq!(notices_from_text("\r"), vec![""]);
        assert_eq!(notices_from_text(""), Vec::<String>::new());
        assert_eq!(notices_from_text("公告一"), vec!["公告一"]);
        // 连续 3 个分隔符 + 尾随：仍只取非空段。
        assert_eq!(notices_from_text("a\r\r\rb\r\r"), vec!["a", "b"]);
    }

    /// T2（简报 §4）：753 面板逐字节文本 = oracle `ClientOpenGuildDlg` 的拼接序。
    /// 牙：`\r \r` 改成 `\r\r`；战表只打会名；rank 1/99 互换 ⇒ 红。
    #[test]
    fn open_dlg_text_matches_oracle_panel_layout() {
        let mut g = guild_with_chief("测试会", "甲");
        g.notices.push("公告一".into());
        g.notices.push("公告二".into());
        g.wars.push(WarGuild {
            guild_name: "敌会".into(),
            war_tick: 123,
            war_time: 45,
        });
        let panel = open_dlg_text(&g, 1);
        assert_eq!(
            panel,
            "测试会\r \r1\r<Notice>\r公告一\r公告二\r<KillGuilds>\rWarGuild { Guild = M2Server.Guild.GuildInfo, WarTick = 123, WarTime = 45 }\r<AllyGuilds>\r"
        );
        let panel99 = open_dlg_text(&g, 99);
        assert!(panel99.starts_with("测试会\r \r0\r<Notice>\r"));
        assert!(!panel99.contains("\r\r"), "第二行必须是一个空格");
    }

    /// T2（截断）：`sSendStr.Length > 5000` 是 UTF-16 码元门，超过后不再追加后续公告。
    #[test]
    fn open_dlg_text_stops_after_5000_utf16_units() {
        let mut g = guild_with_chief("会", "甲");
        g.notices.push("x".repeat(5_001));
        g.notices.push("后续".into());
        let panel = open_dlg_text(&g, 1);
        assert!(!panel.contains("后续"), ">5000 后必须 break");
        assert_eq!(panel.matches('x').count(), 5_001);
    }

    /// `GuildConfig::from_guild_castle`：同源映射 + 三键未解析 ⇒ 沿用 `GameSvrConf` 初值。
    #[test]
    fn guild_config_from_castle_config_maps_same_file() {
        let c = mir2_data::guild_castle::GuildCastleConfig {
            guild_war_time: 7_777,
            guild_member_max_limit: 321,
            guild_rank_name_len: 12,
            guild_name_len: 9,
            guild_chief: "会长".into(),
            guild_member_rank: "会员".into(),
            ..Default::default()
        };
        let cfg = GuildConfig::from_guild_castle(&c);
        assert_eq!(cfg.guild_war_time, 7_777);
        assert_eq!(cfg.guild_member_max_limit, 321);
        assert_eq!(cfg.guild_rank_name_len, 12);
        assert_eq!(cfg.guild_name_len, 9);
        assert_eq!(cfg.guild_chief, "会长");
        assert_eq!(cfg.guild_member_rank, "会员");
        // 三键本仓配置层未解析（登记）⇒ 初值。
        assert_eq!(cfg.guild_msg_f_color, GUILD_MSG_F_COLOR_DEFAULT);
        assert_eq!(cfg.guild_msg_b_color, GUILD_MSG_B_COLOR_DEFAULT);
        assert_eq!(cfg.guild_recall_time, GUILD_RECALL_TIME_DEFAULT);
    }

    #[test]
    fn ref_member_name_only_online() {
        let mut g = guild_with_chief("会A", "A1");
        g.ranks[0].members.push("A2".into());
        g.ranks[0].members.push("A3".into());
        let out = g.ref_member_name(|n| n == "A1" || n == "A3");
        assert_eq!(out, vec!["A1".to_string(), "A3".to_string()]);
    }

    /// **卡 `openmir2-guild-ally-intent`（T-332；D5=A）**：`EnableAuthAlly` 缺省 false，
    /// 且**不持久化**——读档重建后回 false（oracle `src/M2Server/Guild/GuildInfo.cs:71/118`；
    /// `SaveGuildFile` 四段与 `GuildConf` 五键都没有该字段）。
    #[test]
    fn enable_auth_ally_defaults_false_and_is_not_persisted() {
        let mut g = GuildState::new("会");
        assert!(!g.enable_auth_ally, "ctor false");
        g.enable_auth_ally = true;
        let back = GuildState::from_record(&GuildRecord {
            name: "会".to_string(),
            conf: GuildConfValues::default(),
            body: g.to_body(),
        });
        assert!(!back.enable_auth_ally, "读档重建必须回 false（不持久化）");
    }

    /// 开关默认值 = 字面臂（卡 `openmir2-guild-ally-intent`，D6=A）。
    #[test]
    fn guild_config_default_intent_is_literal() {
        assert!(!GuildConfig::default().guild_intent, "缺省 = oracle 字面臂");
    }
}
