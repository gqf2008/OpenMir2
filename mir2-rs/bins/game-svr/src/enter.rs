//! 入图帧的**世界/配置层输入装配**（`openmir2-m2-enter-world-frames` 的判据②「生产路径」层）。
//!
//! 编码层（`game_svr::smframe::EnterWorldInputs::frames()`）已逐字节对上 M0 金标准；本模块
//! 只做一件事：把 **Envir 真地图的 `Envir.Flag`/`MapDesc`**（`crates/envir`，`openmir2-m2-envir-inputs`）
//! 与 **`Server.conf` 配置层**（同卡）以及**角色记录全字段**（`record.rs`，`openmir2-m2-record-fields`）
//! 装配成 `EnterWorldInputs` 的 `Some` 字段。缺输入的帧**保持 `None`（跳过并登记），绝不猜尾字节**。
//!
//! 逐条对照 oracle（字段序与门都按行号，不按公式重推）：
//! - `766 SM_AREASTATE` ← `RefUserState()`（`PlayObject.Base.cs:270-286`）：`n8 = FightZone|1 | SafeArea|2 | InGuildWarArea|4`；
//! - `54 SM_MAPDESCRIPTION` ← `SendMapDescription()`（`:887-895`）：`nMusicid = Flag.Music ? Flag.MusicId : -1`，尾 = `MapDesc`；
//! - `46 SM_DAYCHANGING` ← `RM_DAYCHANGING`（`PlayObject.Message.cs:1740`）：`Bright = M2Share.GameTime`，`DayBright()`（`Base.cs:244-269`）；
//! - `11029 SM_SERVERCONFIG` ← `SendServerConfig()`（`PlayObject.Base.cs:941-971`）：`SoftVersionDateEx == 0` 时**直接 return**；
//! - `5008 SM_GAMEGOLDNAME` ← `SendGoldInfo(true)`（`PlayObject.Base.cs:921-939`）：同样门 `SoftVersionDateEx == 0`；
//! - `1106 SM_VERSION_FAIL` ← RM_LOGON（`PlayObject.Message.cs:1690-1692` 的 `SM_VERSION_FAIL`）：**无门**，尾恒 `"<<<<<<"`，CRC 来自 `Config`（恒 0）；
//! - `811 SM_ADJUST_BONUS` ← `SendAdjustBonus()`（`PlayObject.Base.cs:1193-1210`）：按 `Job` 取 `Config.BonusAbilofXxx` / 角色 `BonusAbil` / `Config.NakedAbilofXxx`。
//!
//! **本片已接线**：`42 SM_USERNAME`（`GetShowName()` + `String.conf` 模板）、`46 SM_DAYCHANGING`
//! （`Bright = M2Share.GameTime` 按**真实本地小时**算，`SystemProcessor.cs:98-134` 的 `GetGameTime` 1:1），
//! 以及 `50 SM_LOGON` / `41 SM_FEATURECHANGED` / `213 SM_ATTACKMODE` **同组**三条
//! （`SendLogon()`，`PlayObject.cs:1128-1147`；`GetFeatureToLong`/`GetFeatureEx` 复用已合入的
//! `game_svr::feature`）。
//!
//! **本片已接线（52/752）**：`52 SM_ABILITY` / `752 SM_SUBABILITY`——发帧点 = 登录后
//! `PlayObject.cs:1385-1386`（`SendPriorityMsg(RM_ABILITY/RM_SUBABILITY)` → `Message.cs:1732-1735` /
//! `:1935`），输入由 **已合入的 `game_svr::ability::recalc_abilitys`**（`PlayObject.RecalcAbilitys()` 的
//! 纯函数等价物，`openmir2-m3-bag-equip-alignment` 交付）产出：`WAbil` → `record::encode_ability` →
//! `smframe::sm_ability`；`SubAbility::to_frame_bytes()` → `smframe::sm_subability`。
//!
//! **仍缺输入（本片登记，不接线）**：
//! - `50/41` 的 `UseItems[Dress/Weapon].StdItem.Shape` **已接线**（查表只有一份：`game_svr::ability`
//!   的 `StdItemCatalog`，由 `crate::items::catalog_from` 从直连 MySQL 读到的 `stditems` 顺序表构造，
//!   1-based + 空名按缺）；仅 `CharStatus` 的 buff 部分（`ActorBuffSystem`）未移植，会话初生恒 0
//!   （金标准 #3 印证）。
//! - `10 SM_TURN`：oracle **对自身不发的**（`PlayObject.cs:3225` 的 `if (baseObject != this)` 门）；
//!   金标准 #16 的 `Recog` 是**同屏另一个 actor**（msg = `稻草人/255`）而非本会话 `ActorId`
//!   ⇒ 这条帧属**世界侧 AOI/同屏 actor 展示**路径，不在「自身进世界」这条链上（台账 §3 已更正）。
//!
//! `GameTimeChanged()`（`PlayObject.Base.cs:824-830`，游戏时间变化时广播 `RM_DAYCHANGING`）的
//! **触发点**属世界 tick 侧（未接，登记）；本片只实现登录时那一条 46。

use mir2_envir::{GameSvrConf, MapInfoFlag, NakedAbility as ConfNakedAbility};

use crate::record::{Ability, MagicRcd, NakedAbility, ServerUserItem};
use crate::strings::{NameTemplateFormat, StringConf};
use game_svr::ability::{self, ItemCatalog, ItemInstance, RecalcInputs};
use game_svr::feature::{feature_ex, human_feature, make_long, make_word};
use game_svr::smframe::{EnterWorldInputs, VersionGateHit};

/// 装配入图帧额外输入所需的世界/配置层数据（`None` = 该层未就绪，对应帧**跳过并登记**）。
#[derive(Clone, Copy, Default)]
pub struct WorldFrameInputs<'a> {
    /// 当前地图的 `Envir.Flag`（`MapRegistry::flag_of(map_id)`；无 Envir 时 `None`）。
    pub flag: Option<&'a MapInfoFlag>,
    /// 当前地图的 `Envir.MapDesc`（`MapRegistry::map_desc_of(map_id)`）。
    pub map_desc: Option<&'a str>,
    /// `Server.conf` 的配置层（`GameSvrConf::load`；读不到时 `None`）。
    pub conf: Option<&'a GameSvrConf>,
    /// 角色记录的 `BonusAbil`（帧 811 的 B 段；`CharacterData.bonus_abil`）。
    pub bonus_abil: Option<&'a NakedAbility>,
    /// oracle `PlayObject.SoftVersionDateEx`（= `LoadDBInfo.SoftVersionDate`，客户端登录版本）。
    /// `0` ⇒ 帧 11029/5008 不发（`Base.cs:930/943` 的 `if (SoftVersionDateEx == 0) return;`）。
    pub soft_version_date: i32,
    /// 帧 5008 的 `GameGold`（角色记录 `game_gold`）。
    pub game_gold: i32,
    /// 帧 5008 的 `GamePoint`（角色记录 `game_point`）。
    pub game_point: i32,
    /// 帧 811 的 `Job`（角色记录 `job`，`PlayerJob`：0 战士 / 1 法师 / 2 道士）。
    pub job: u8,
    /// 帧 811 的 `BonusPoint`（角色记录 `bonus_point`）。
    pub bonus_point: i32,
    /// oracle `M2Share.GameTime`（世界时钟）。生产已接线（`lib.rs:44332` 进世界、`lib.rs:30265` `drain_map_change`）；`None` 仅测试/缺省路径。
    pub game_time: Option<u8>,
    /// `String.conf` 的展示名模板（帧 42 的 `GetShowName()`，见 [`show_name`]）。
    pub strings: Option<&'a StringConf>,
    /// 帧 42 的展示名输入（`None` ⇒ 帧 42 跳过并登记）。
    pub show_name: Option<ShowNameInputs<'a>>,
    /// 帧 50/41/213 的输入（`PlayObject.SendLogon()`，`PlayObject.cs:1128-1147` 同组连发三条）。
    /// `None`（未解析出角色记录全字段）⇒ 三条同组跳过并登记，绝不单发半组。
    pub logon: Option<LogonInputs>,
    /// 帧 52/752 的输入（`PlayObject.cs:1385-1386` 登录后的 `SendPriorityMsg(RM_ABILITY/RM_SUBABILITY)`）。
    /// `None` ⇒ 两条同组跳过并登记（`RecalcAbilitys` 的输入接缝未就绪）。
    pub ability: Option<AbilityInputs<'a>>,
    /// `[Setup] GreenMsgFColor/GreenMsgBColor`（登录 `SysMsg(..., MsgColor.Green, ...)` 的
    /// `Param = make_word(f, b)`；`Server.conf` 现网 219/255 ⇒ `Param=0xFFDB`）。
    pub green_msg: (u8, u8),
    /// `[Server] TestServer`（`ServerConf.cs:23` 的 `TestServer`）：第三条登录 `SysMsg`（`StartNoticeMsg`）的门。
    pub test_server: bool,
    /// `[Server] ServiceMode`（`ServerConf.cs:27` 的 `ServiceMode`）：与 `TestServer` 一同把 `PayMent` 覆盖成 3。
    pub service_mode: bool,
    /// `LoadDBInfo.PayMent`（`PlayObject.cs:1168-1170` 覆盖前的值；`TestServer||ServiceMode` ⇒ 3）。
    pub pay_ment: i32,
    /// **G3**：`WorldEngine.PlayObjectCount`（`WorldServer.cs:107` 的 `GetUserCount()` =
    /// `PlayObjectList.Count`，**含本会话**——oracle 的玩家在 `UserLogon` 前已进列表）。
    pub play_object_count: i32,
    /// **G3**：登录时刻的 `PlayObject.Permission`。oracle `UserLogon` 里的内联
    /// `GetHumPermission` 调用被注释（`PlayObject.cs:1188`）⇒ 生产恒初始值；Rust 侧与
    /// `SessionGround` 同源（`gmcmd::startup_permission`，测试缝默认关）。
    pub permission: u8,
    /// **G3**：`MsgColor.Red` 的色词对（`[Setup] RedMsgFColor/RedMsgBColor`，缺省 0xFF/0x38）。
    pub red_msg: (u8, u8),
    /// **G2**：`MsgColor.Blue` 的色词对（`[Setup] BlueMsgFColor/BlueMsgBColor`，
    /// 缺省 0xFF/0xFC）——槽 9 的 `SM_SYSMESSAGE.Param`。
    pub blue_msg: (u8, u8),
    /// **G4**：`Abil.Level`（oracle `PlayObject.Abil.Level`；记录 `abil.level` 同源）。
    pub abil_level: u8,
    /// **G5**：禁登名单命中（`check_deny_logon` 的结果；生产恒 `None`——
    /// oracle 比较体被注释 ⇒ 恒不命中，BUG-REPLICA 死结构）。
    pub deny_logon_hit: Option<DenyLogonHit>,
}

/// `PlayObject.RecalcAbilitys()`（`BaseObject.Abil.cs:15` + `PlayObject.cs:2008`）的一次输入。
///
/// 装备/卸下层的纯函数是**已合入的** [`game_svr::ability::recalc_abilitys`]（m3bag 交付），本结构只
/// 负责把**角色记录 + `stditems` 目录**接进去（`brief-m2svr-next.md` §18：禁止复制第二份实现）。
#[derive(Clone, Copy)]
pub struct AbilityInputs<'a> {
    /// `stditems` 查表目录（`crate::items::catalog_from`；oracle `SystemShare.ItemSystem`）。
    pub catalog: &'a dyn ItemCatalog,
    /// `BaseObject.Abil`（角色记录 `CharacterData.abil`）。
    pub abil: &'a Ability,
    /// `PlayObject.BonusAbil`（角色记录 `CharacterData.bonus_abil`）。
    pub bonus_abil: &'a NakedAbility,
    /// `Config.BonusAbilofXxx.Hit`（`RecalcHitSpeed` 的除数；见 [`bonus_tick`]）。
    pub bonus_tick_hit: u8,
    /// `Config.BonusAbilofXxx.Speed`（同上）。
    pub bonus_tick_speed: i32,
    /// `UseItems[13]`（角色记录 `hum_items`）。
    pub use_items: Option<&'a [Option<ServerUserItem>]>,
    /// 背包物品（角色记录 `bag_items`；只用于 `WAbil.Weight`）。
    pub bag_items: Option<&'a [Option<ServerUserItem>]>,
    /// `PlayObject.MagicList`（角色记录 `magic`）：`SM_SENDMYMAGIC(211)` 的逐条输入。
    pub magics: Option<&'a [Option<MagicRcd>]>,
    /// `M2Share.MagicList` 查表面（`magics::load_magics`）：`ClientMagic.Def` 的模板。
    pub magic_table: Option<&'a game_svr::magics::MagicTable>,
    /// `Gold`（`SM_ABILITY` 的 `Recog`）。
    pub gold: i32,
    /// 帧 52 尾的布局：`true` ⇒ 冻结客户端的 58B `TAbility`（`HIGHHP=True`，
    /// [`crate::record::encode_ability_client`]）；`false` ⇒ oracle 的 40B `EncodeMessage(WAbil)`。
    /// 由 `MIR2_CLIENT_ABILITY_LAYOUT` 决定（**默认 `true`** = 冻结客户端可玩；`=0|false` ⇒
    /// oracle 逐字节，供金标准/对拍夹具）。
    pub client_ability_layout: bool,
}

/// `PlayObject.SendLogon()`（`PlayObject.cs:1128-1147`）一次产三条帧所需的输入。
#[derive(Debug, Clone, Copy, Default)]
pub struct LogonInputs {
    /// `GetFeatureToLong()` / `GetFeatureEx()` 的输入（帧 50 的 `Param1` + 帧 41 的 `nRecog`/`Series`）。
    pub feature: FeatureInputs,
    /// `PlayObject.CharStatus`（帧 50 的 `Param2`；`GetCharStatus()`）。
    pub char_status: i32,
    /// `PlayObject.AllowGroup`（帧 50 的 `Tag1` 门；`WorldServer.cs:1275` = 记录 `AllowGroup > 0`）。
    pub allow_group: bool,
    /// `PlayObject.AttatckMode`（帧 213 的 `Recog`；`WorldServer.cs:1147` = 记录 `attatck_mode`）。
    pub attack_mode: u8,
}

/// `PlayObject.GetFeature(null)`（`PlayObject.cs:3395` 的 `GetFeature`）与 `CharacterObject.GetFeatureEx()`
/// （`CharacterObject.cs:146`）的输入；纯函数实现复用已合入的 [`game_svr::feature`]。
#[derive(Debug, Clone, Copy, Default)]
pub struct FeatureInputs {
    /// `UseItems[ItemLocation::Dress]` 的 `StdItem.Shape`（未穿 / `Index == 0` / `GetStdItem == null` ⇒ `None`）。
    pub dress_shape: Option<u8>,
    /// `UseItems[ItemLocation::Weapon]` 的 `StdItem.Shape`。
    pub weapon_shape: Option<u8>,
    /// `Gender`（记录 `sex`；`PlayerGender`：0 `Man` / 1 `WoMan`）。
    pub gender: u8,
    /// `Hair`（记录 `hair`）。
    pub hair: u8,
    /// `CharacterObject.OnHorse`。
    pub on_horse: bool,
    /// `CharacterObject.HorseType`。
    pub horse_type: u8,
    /// `CharacterObject.DressEffType`。
    pub dress_eff_type: u8,
}

/// `PlayObject.RecalcAbilitys()` 的一次求值（`ability::recalc_abilitys` 的接线，**不复制第二份实现**）：
/// 把 [`AbilityInputs`] 转成 [`ability::RecalcOutput`]。`apply` 与本模块外的会话态
/// （如 `CM_PICKUP`/`CM_DROPITEM` 的 `GroundState.wabil`）共用本函数。
#[must_use]
pub fn recalc_for_session(a: &AbilityInputs<'_>, job: u8) -> ability::RecalcOutput {
    recalc_for_session_with_skills(a, job, game_svr::skill_ability::SkillPassives::default())
}

/// [`recalc_for_session`] 的**技能被动**版（IT-17b）：`skill` = `RecalcHitSpeed` 的技能循环增量
/// （登录时由记录的 `magic` 列表算出；`752` 的 `Tag=MakeWord(HitPoint,SpeedPoint)` 因此带上技能）。
#[must_use]
pub fn recalc_for_session_with_skills(
    a: &AbilityInputs<'_>,
    job: u8,
    skill: game_svr::skill_ability::SkillPassives,
) -> ability::RecalcOutput {
    let use_items = to_instances(a.use_items);
    let bag = bag_indices(a.bag_items);
    ability::recalc_abilitys_with_prior_and_skills(
        a.catalog,
        &RecalcInputs {
            job,
            abil: a.abil,
            bonus_abil: a.bonus_abil,
            bonus_tick_hit: a.bonus_tick_hit,
            bonus_tick_speed: a.bonus_tick_speed,
            // `WAbil.HP/MP` 是**调用前**的当前值，被 `RecalcAbilitys` 保留（`BaseObject.Abil.cs:21-24`）。
            cur_hp: a.abil.hp,
            cur_mp: a.abil.mp,
            use_items: &use_items,
            bag: &bag,
        },
        &ability::SubAbility::first_call(),
        skill,
    )
}

/// **Lane B**：`RecalcAbilitys()` 主循环里 Ringl/Ringr 槽的 `Shape 115/116` 命中
/// （`PlayObject.cs:2226-2247` 的 `Shape` 分支；`Dura==0` 在 `:2105-2120` 已 `continue`）。
///
/// 登录期在构造完整 `AbilityInputs` 之外需要这个轻量判定，以驱动 `Del/AddItemSkill` 尾段。
#[must_use]
pub fn ring_hits(
    catalog: &dyn ItemCatalog,
    use_items: Option<&[Option<ServerUserItem>]>,
) -> (bool, bool) {
    ability::ring_flags(catalog, &to_instances(use_items))
}

/// `PlayObject.GetShowName()`（`PlayObject.cs:3300-3388`）的输入。
#[derive(Debug, Clone, Copy)]
pub struct ShowNameInputs<'a> {
    /// `ChrName`（记录 `chr_name`）。
    pub chr_name: &'a str,
    /// `ReLevel`（记录 `re_level`）。
    pub re_level: u8,
    /// `Job`（记录 `job`；`PlayerJob`：0 战士 / 1 法师 / 2 道士）。
    pub job: u8,
    /// `Gender`（记录 `sex`；`PlayerGender`：0 `Man` / 1 `WoMan`）。
    pub sex: u8,
    /// `DearName`（记录 `dear_name`）。
    pub dear_name: &'a str,
    /// `MasterName`（记录 `master_name`）。
    pub master_name: &'a str,
    /// `IsMaster`（记录 `is_master`）。
    pub is_master: bool,
    /// `SystemShare.Config.ShowRankLevelName`（`Server.conf [Setup]`）。
    pub show_rank_level_name: bool,
}

/// `GetChrColor()`（`PlayObject.cs:3585-3656`）对**玩家**的返回值。
///
/// oracle 分支的输入（PK 红名 / 行会关系 / 城堡战区域）在本骨架都不触发：
/// - `result = baseObject.NameColor`，而 `NameColor` **只在构造器赋过 255**
///   （`BaseObject.cs:385`；全仓 grep `NameColor =` 仅此一处）⇒ 恒 `255`；
/// - `PvpFlag`/`GetGuildRelation`/`Envir.Flag.Fight3Zone`/`CastleMgr.InCastleWarArea` 仅改 `result`，
///   在「新号/无行会/无城堡」形态下全部落空（本骨架无 PK 红名/行会/城堡系统）。
///
/// 金标准 #7 的 `Param == 255` 印证。若今后接入红名/行会，需在此补 oracle 的分支。
pub const PLAY_NAME_COLOR: u8 = 255;

/// `DateTime.Now.Hour` → `M2Share.GameTime`（`SystemProcessor.cs:98-134` 的 `GetGameTime`，1:1）。
///
/// `1`=白天、`2`=日落、`0`=日出、`3`=夜晚；24 小时全覆盖（`_` 支兜住 0/1/2/3/12/13/14/22
/// 以及非法入参 ≥24）。
#[must_use]
pub fn game_time_from_hour(hour: u32) -> u8 {
    match hour {
        5..=10 | 16..=19 | 21 => 1,
        11 | 20 | 23 => 2,
        4 | 15 => 0,
        _ => 3,
    }
}

/// 真实本地时钟的 `GameTime`。
///
/// oracle 的 `M2Share.GameTime` 由 `SystemProcessor` 每 50ms 用 `DateTime.Now.Hour` 刷新
/// （`SystemProcessor.cs:48/98-134`），登录时读到的就是这个桶值 ⇒ 这里按同一口径读**真实本地时钟**
/// （不是假时钟；`chrono::Local` 走系统时区）。每次登录算一次与 oracle 的 50ms 刷新在小时桶上等价。
#[must_use]
pub fn game_time_now() -> u8 {
    let hour = chrono::Timelike::hour(&chrono::Local::now());
    game_time_from_hour(hour)
}

/// `.NET` `string.Format`（单参数形态）的**最小 1:1**：处理 `{0}`、`{{`/`}}`；
/// 其余复合格式（`{0,5}` 对齐 / `{0:X}` 格式说明符 / 尾随参数越界）在 oracle 侧会抛
/// `FormatException`（`GetShowName` 的整个 `try` 被 catch ⇒ 返回空串）。
///
/// 现网 `String.conf` 的 `RankLevelName=%s\` 等值**不含花括号** ⇒ `string.Format` 原样返回
/// （`%s` 不是占位符），本函数按同一结果返回——**这是默认模式**（`MIR2_NAME_TEMPLATE_FORMAT`
/// 未设/非 `delphi`，白名单 D-*：默认行为逐字节不变）。原版服务端（Delphi）里 `%s` 是占位符
/// ⇒ 显示真名；`delphi` 模式改走 [`delphi_format_1`]。
pub(crate) fn dotnet_format_1(fmt: &str, arg: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    out.push('{');
                    continue;
                }
                let mut idx = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(d) if d.is_ascii_digit() => idx.push(d),
                        _ => return None, // 对齐/格式说明符/未闭合 ⇒ 同 oracle 抛错
                    }
                }
                if idx != "0" {
                    return None; // 只有 0 号参数（尾随参数越界 ⇒ FormatException）
                }
                out.push_str(arg);
            }
            '}' => {
                if chars.peek() == Some(&'}') {
                    chars.next();
                    out.push('}');
                } else {
                    return None;
                }
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// Delphi `SysUtils.Format(模板, [单个字符串实参])` 的 1:1（白名单 D-*：`delphi` 模式——原版
/// 服务端 `TPlayObject.GetShowName` 五处 `format(模板, [名字])` 的语义，
/// `EM2Engine/ObjBase.pas` 的 `GetShowName`；`ObjBase.pas` 的 `uses` 含 `SysUtils`、无本地重载）。
///
/// 说明符语法（`SysUtils.FormatBuf`）：`% [index ':'] ['-'] [width] ['.' prec] conv`。
///
/// - `%%` ⇒ 字面 `%`；
/// - `%s`（可带 `-` / 宽度 / 精度）⇒ 实参：精度 `N` ⇒ 截到前 N 个字符（`%.0s` ⇒ 空串）；
///   宽度 `W` ⇒ 不足 W 时补空格到 W 宽（默认右对齐＝左侧补；`-` ⇒ 右侧补）；
/// - 实参**只有一个**：第一个需要实参的说明符消费后，再出现任何需要实参的说明符 ⇒ 实参越界
///   （`EConvertError`）；索引形式 `%0:s` 合法，`%1:s` 及以上 ⇒ 越界；
/// - 其它转换符（`d` / `u` / `x` / `X` / `e` / `E` / `f` / `g` / `G` / `n` / `m` / `p`，含大写
///   `S`——Delphi 的转换符判定大小写敏感）配字符串实参 ⇒ 类型错（`EConvertError`）；
///   `%*s`（宽度取自实参）在 Delphi 侧读变体的整数槽属**未定义行为**，不做垃圾复刻，按异常
///   分支同效；宽度/精度数字 > 9999 ⇒ `EConvertError`（`FormatBuf` 同判）；
/// - 串尾孤立 `%` / 说明符在串尾截断 ⇒ `EConvertError`；
/// - `{` `}` 在 Delphi `Format` 里**不是**占位符，原样输出。
///
/// 所有 `EConvertError` 情形返回 `None`——与 `GetShowName` 的 `except` 分支同效（显示名空串）。
///
/// **登记不改的边界**：原版是 AnsiString（GBK 字节），精度截断/宽度补白按**字节**计；本函数
/// 按 Unicode 字符计——只在「带显式精度/宽度 **且** 名字含多字节字符」时分叉（原版会把一个
/// 汉字截成半个字节，属垃圾输出，不复刻；现网五模板无宽度/精度 ⇒ 不可达）。
pub(crate) fn delphi_format_1(fmt: &str, arg: &str) -> Option<String> {
    delphi_format_with(fmt, |spec| {
        // ⑤ 转换符：只有 `s` 配字符串实参合法；其余 ⇒ 类型错。
        if spec.conv != 's' {
            return None;
        }
        let mut s: String = match spec.prec {
            Some(p) => arg.chars().take(p).collect(),
            None => arg.to_string(),
        };
        pad_width(&mut s, spec);
        Some(s)
    })
}

/// Delphi `SysUtils.Format(模板, [单个整数实参])` 的 1:1 子集（白名单 D-22：喊话两道门提示的
/// `delphi` 模式——原版 `EM2Engine/ObjBase.pas` 喊话两道门的 `format(g_sYouNeedLevelMsg, [等级])` 与
/// `format(g_sYouCanSendCyCyLaterMsg, [秒])`）。
///
/// - 只建模 `%d`（原版两个调用点的写法）：可带索引 `0:`、`-`、宽度（空格补白，同字符串分支）；
/// - `%%` ⇒ 字面 `%`；`{` `}` 不是占位符，原样输出；模板里没有 `%` 说明符 ⇒ 原样返回
///   （实参未被消费，不报错）；
/// - 其余一切 ⇒ `None`（= Delphi `EConvertError`）：转换符不是 `d`（`%s` / `%u` / `%x` / 大写 `D`
///   等配整数实参的类型规则未逐一核实，一律按异常分支）、带精度（`%.2d`）、补零宽度（`%05d`——
///   Delphi 侧语义未核实）、`%*d`、数字 > 9999、说明符在串尾截断、串尾孤立 `%`、实参索引 ≠ 0、
///   第二个要实参的说明符。
///
/// 原版这两处 `SysMsg(format(...))` 外没有 `try/except`：`format` 抛异常 ⇒ 那条提示**不发**
/// （调用方按 `None` 不出帧）。
pub(crate) fn delphi_format_int(fmt: &str, arg: i32) -> Option<String> {
    delphi_format_with(fmt, |spec| {
        if spec.conv != 'd' || spec.prec.is_some() || spec.zero_pad {
            return None;
        }
        let mut s = arg.to_string();
        pad_width(&mut s, spec);
        Some(s)
    })
}

/// Delphi `FormatBuf`：说明符里的数字 > 9999 ⇒ `ConversionError`。
const DELPHI_MAX_SPEC_NUM: usize = 9999;

/// Delphi `FormatBuf` 解析出的一个说明符（`%` 之后、转换符为止）：
/// `[index ':'] ['-'] [width] ['.' prec] conv`。
struct DelphiSpec {
    index: Option<usize>,
    left_align: bool,
    /// 宽度数字的首位是 `0`（Delphi 对数值转换的补零标志；字符串转换不用）。
    zero_pad: bool,
    width: usize,
    prec: Option<usize>,
    conv: char,
}

/// Delphi `Format(模板, [单个实参])` 的扫描器：`%%` ⇒ 字面 `%`；其余说明符逐个经
/// [`parse_delphi_spec`] 解析，实参由 `render` 按类型渲染（字符串 = [`delphi_format_1`]，
/// 整数 = [`delphi_format_int`]）。
///
/// 返回 `None` 的情形（= Delphi `EConvertError`）：串尾孤立 `%`、`%*`（宽度取自实参——Delphi 侧
/// 读变体整数槽属未定义行为，不做垃圾复刻，按异常分支同效）、说明符里的数字 > 9999、说明符在
/// 串尾截断、实参索引不是 0、唯一的实参已被消费后还要实参、`render` 判类型错。
fn delphi_format_with(fmt: &str, render: impl Fn(&DelphiSpec) -> Option<String>) -> Option<String> {
    let src: Vec<char> = fmt.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    // 唯一的实参是否已被消费（Delphi 的自动索引在消费后 +1 ⇒ 再要实参即越界）。
    let mut arg_used = false;
    while i < src.len() {
        let c = src[i];
        i += 1;
        if c != '%' {
            out.push(c);
            continue;
        }
        // 串尾孤立 `%` ⇒ `EConvertError`。
        let spec = *src.get(i)?;
        i += 1;
        if spec == '%' {
            out.push('%');
            continue;
        }
        // `%*s`：宽度取自实参——Delphi 侧未定义行为 ⇒ 按异常分支同效。
        if spec == '*' {
            return None;
        }
        let parsed = parse_delphi_spec(&src, &mut i, spec)?;
        // 实参越界：索引形式给的不是 0，或唯一的实参已被消费。
        if parsed.index.unwrap_or(0) != 0 || arg_used {
            return None;
        }
        arg_used = true;
        out.push_str(&render(&parsed)?);
    }
    Some(out)
}

/// 从 `spec`（`%` 的下一个字符，已排除 `%%` 与 `*`）起解析说明符的剩余部分；成功时 `i` 指向
/// 转换符之后。说明符里的数字 > 9999（`FormatBuf` 同判）或说明符在串尾截断 ⇒ `None`。
fn parse_delphi_spec(src: &[char], i: &mut usize, mut spec: char) -> Option<DelphiSpec> {
    /// 读一段十进制数字 ⇒ `(值, 首位是否为 0)`；结束时 `spec` 是数字后的第一个字符、`i` 在它之后。
    fn read_num(src: &[char], i: &mut usize, spec: &mut char) -> Option<(usize, bool)> {
        let leading_zero = *spec == '0';
        let mut num = 0usize;
        while spec.is_ascii_digit() {
            num = num
                .checked_mul(10)?
                .checked_add(usize::from(*spec as u8 - b'0'))?;
            if num > DELPHI_MAX_SPEC_NUM {
                return None;
            }
            *spec = *src.get(*i)?;
            *i += 1;
        }
        Some((num, leading_zero))
    }

    let mut index: Option<usize> = None;
    let mut left_align = false;
    let mut zero_pad = false;
    let mut width = 0usize;
    let mut prec: Option<usize> = None;
    // ① 首段数字：后跟 `:` ⇒ 实参索引；否则 ⇒ 宽度（首位 `0` = 数值转换的补零标志）。
    if spec.is_ascii_digit() {
        let (num, lead0) = read_num(src, i, &mut spec)?;
        if spec == ':' {
            index = Some(num);
            spec = *src.get(*i)?;
            *i += 1;
        } else {
            width = num;
            zero_pad = lead0;
        }
    }
    // ② 左对齐标志。
    if spec == '-' {
        left_align = true;
        spec = *src.get(*i)?;
        *i += 1;
    }
    // ③ 第二段宽度（`%5-3s` 形态：后者覆盖前者，`FormatBuf` 同）。
    if spec.is_ascii_digit() {
        let (num, lead0) = read_num(src, i, &mut spec)?;
        width = num;
        zero_pad |= lead0;
    }
    // ④ 精度：`.` 后无数字 ⇒ 精度 0（`FormatBuf` 的 `Prec := 0`）。
    if spec == '.' {
        prec = Some(0);
        if let Some(&d) = src.get(*i) {
            if d.is_ascii_digit() {
                let mut num = 0usize;
                while let Some(&d) = src.get(*i) {
                    if !d.is_ascii_digit() {
                        break;
                    }
                    num = num
                        .checked_mul(10)?
                        .checked_add(usize::from(d as u8 - b'0'))?;
                    if num > DELPHI_MAX_SPEC_NUM {
                        return None;
                    }
                    *i += 1;
                }
                prec = Some(num);
            }
        }
        spec = *src.get(*i)?;
        *i += 1;
    }
    Some(DelphiSpec {
        index,
        left_align,
        zero_pad,
        width,
        prec,
        conv: spec,
    })
}

/// 宽度不足时补空格（默认右对齐＝左侧补；`-` ⇒ 右侧补）。长度按 Unicode 字符计。
fn pad_width(s: &mut String, spec: &DelphiSpec) {
    let len = s.chars().count();
    if len < spec.width {
        let pad = " ".repeat(spec.width - len);
        if spec.left_align {
            s.push_str(&pad);
        } else {
            *s = pad + s.as_str();
        }
    }
}

/// `PlayObject.GetShowName()`（`PlayObject.cs:3300-3388`）的 1:1。
///
/// 本骨架无行会系统 ⇒ `MyGuild == null` ⇒ `sGuildName` 恒空（`ShowGuildName` 分支不可达，登记）。
/// `Format` 抛错时 oracle 的 `catch` 让 `result` 保持空串 ⇒ 这里同样返回空串。
///
/// **五模板的占位符语义随 `cfg` 入参**（白名单 D-*，部署开关 `MIR2_NAME_TEMPLATE_FORMAT`）：
/// [`NameTemplateFormat::DotNet`]（默认）= 上面三处 `Format` 走 [`dotnet_format_1`]
/// （`%s` 不是占位符 ⇒ 玩家头顶名字是字面量 `%s`——C# oracle 的缺陷复刻，默认行为逐字节不变）；
/// [`NameTemplateFormat::Delphi`] = 走 [`delphi_format_1`]（原版服务端语义 ⇒ `%s` 替换为真名）。
/// 五模板（`RankLevelName` / `ManDearName` / `WoManDearName` / `MasterName` / `NoMasterName`）
/// **同一规则**；`HumanShowName` 的 `%chrname` 等拼装是 `Replace` 不是 `Format`，两种模式不变。
/// 本函数保持纯函数——不读进程环境。
#[must_use]
pub fn show_name(cfg: &StringConf, input: &ShowNameInputs<'_>) -> String {
    let format_1: fn(&str, &str) -> Option<String> = match cfg.name_template_format() {
        NameTemplateFormat::DotNet => dotnet_format_1,
        NameTemplateFormat::Delphi => delphi_format_1,
    };
    let s_chr_name = if input.show_rank_level_name {
        match format_1(cfg.rank_level_name(), input.chr_name) {
            Some(s) => s,
            None => return String::new(),
        }
    } else if input.re_level > 0 {
        // `switch (Job)` 无 `default` ⇒ 不在 {0,1,2} 时 `sChrName` 保持初值空串。
        match input.job {
            0 => cfg.warr_re_new_name().replace("%chrname", input.chr_name),
            1 => cfg.wizard_re_new_name().replace("%chrname", input.chr_name),
            2 => cfg.taos_re_new_name().replace("%chrname", input.chr_name),
            _ => String::new(),
        }
    } else {
        input.chr_name.to_string()
    };
    let s_dear_name = if input.dear_name.is_empty() {
        String::new()
    } else {
        let tpl = if input.sex == 0 {
            cfg.man_dear_name()
        } else {
            cfg.wo_man_dear_name()
        };
        match format_1(tpl, input.dear_name) {
            Some(s) => s,
            None => return String::new(),
        }
    };
    let s_master_name = if input.master_name.is_empty() {
        String::new()
    } else {
        let tpl = if input.is_master {
            cfg.master_name()
        } else {
            cfg.no_master_name()
        };
        match format_1(tpl, input.master_name) {
            Some(s) => s,
            None => return String::new(),
        }
    };
    cfg.human_show_name()
        .replace("%chrname", &s_chr_name)
        .replace("%guildname", "")
        .replace("%dearname", &s_dear_name)
        .replace("%mastername", &s_master_name)
}

/// `PlayObject.DayBright()`（`PlayObject.Base.cs:244-269`）的 1:1。
///
/// `Envir.Flag.DayLight` ⇒ 0；`Envir.Flag.boDarkness` ⇒ 1；否则按 `Bright`（= `M2Share.GameTime`）
/// 映射（1→0、3→1、其它→2）。`game_time = None`（仅测试/缺省路径；生产已接线 `lib.rs:44332`/`lib.rs:30265`）⇒ `None`（调用方记 WRN 并用既有占位值）。
#[must_use]
pub fn day_bright(flag: &MapInfoFlag, game_time: Option<u8>) -> Option<u16> {
    if flag.day_light {
        return Some(0);
    }
    if flag.bo_darkness {
        return Some(1);
    }
    game_time.map(|bright| match bright {
        1 => 0,
        3 => 1,
        _ => 2,
    })
}

/// `RefUserState()`（`PlayObject.Base.cs:270-286`）的 `n8`。
///
/// `InGuildWarArea` 在本骨架恒 `false`（无行会战系统）⇒ 只算 `FightZone|1`、`SafeArea|2`。
#[must_use]
pub fn area_state(flag: &MapInfoFlag) -> u16 {
    let mut n8 = 0u16;
    if flag.fight_zone {
        n8 |= 1;
    }
    if flag.safe_area {
        n8 |= 2;
    }
    n8
}

/// `SendMapDescription()`（`PlayObject.Base.cs:887-895`）的 `nMusicid`。
#[must_use]
pub fn music_id(flag: &MapInfoFlag) -> i32 {
    if flag.music {
        flag.music_id
    } else {
        -1
    }
}

/// 线上文本一律按 **GB2312/GBK 字节**（`HUtil32.GetBytes` = `Encoding.GetEncoding("gb2312")`，
/// `EDCode.EncodeString` 编码的就是它）——本层不做 UTF-8 线上转换。
#[must_use]
pub fn gbk(s: &str) -> Vec<u8> {
    game_svr::downlink::gbk(s)
}

/// `SM_LEVELRANK(1108)` —— **登记偏差 T-275**（oracle 无此帧；`git grep LEVELRANK` 零命中）。
///
/// 客户端契约（冻结 Delphi `Grobal2.pas` 的 `THumanLevelRank` / `THeroLevelRank`；Zig 客户端
/// `gui/rank.zig` 的 `parseHumanRanksDecoded` / `parseHeroRanksDecoded` 是逐字节解析真源）：
/// 头 `Recog = page`（≥ 0）、`Param = kind`（`0..=3` 人物排行，`4..=7` 英雄排行）；
/// 尾 = `EDCode.Encode(体)`：人物 **240B**、英雄 **340B**。
///
/// 人物每行 24B：
///
/// ```text
/// [1] name_len + [15] name（GBK，右补 0x00）+ [4] level（int32 LE）+ [4] index（int32 LE）
/// ```
///
/// 行序 = 在线玩家按 `Abil.Level` **降序**、同等级按 `ChrName` 的 **GBK 字节升序**；
/// 不足 10 行补空行（`name_len=0`/`level=0`/`index=0`）；`index` = 玩家 `ActorId`。
///
/// **缺省关闭**：`[Setup] LevelRankOnLogin` 缺省 0 ⇒ 一帧都不发（parity 基线逐字节不变）。
pub const SM_LEVELRANK: u16 = 1108;
/// `SM_LEVELRANK` 的**人物排行** `kind` 下界（`0..=3` 人物；`4..=7` 英雄）。
pub const LEVEL_RANK_KIND_HUMAN: u16 = 0;
/// `SM_LEVELRANK` 的**英雄排行** `kind` 下界（`4..=7`；职业/全部映射见 `hero_rank_body`）。
pub const LEVEL_RANK_KIND_HERO: u16 = 4;
/// 固定 10 行（人物/英雄共用）。
pub const LEVEL_RANK_ROWS: usize = 10;
/// 人物每行 24 字节。
pub const LEVEL_RANK_ROW_LEN: usize = 24;
/// 人物名字字段 15 字节。
pub const LEVEL_RANK_NAME_LEN: usize = 15;
/// 人物体长 = 10 × 24 = 240 字节。
pub const LEVEL_RANK_BODY_LEN: usize = LEVEL_RANK_ROWS * LEVEL_RANK_ROW_LEN;
/// 英雄每行 34 字节：`[1] master_len + [14] master + [1] hero_len + [14] hero + [2] level(LE) + [2] index(LE)`。
pub const HERO_RANK_ROW_LEN: usize = 34;
/// 英雄名字字段 14 字节（Delphi `string[14]`，两个）。
pub const HERO_RANK_NAME_LEN: usize = 14;
/// 英雄体长 = 10 × 34 = 340 字节。
pub const HERO_RANK_BODY_LEN: usize = LEVEL_RANK_ROWS * HERO_RANK_ROW_LEN;

/// `CM_LEVELRANK(1060)` —— **T-275 扩展**：客户端打开排行窗口/点职业/翻页时向服务端
/// 重新拉取（oracle 无 1060/1108；客户端 `DBotLevelRankClick` 打开窗口先清表，登录帧被清掉）。
///
/// 线缆映射：请求头 `Recog = page`（≥ 0）、`Param = kind`（`0..=3` 人物、`4..=7` 英雄）。
/// 仅当 `[Setup] LevelRankOnLogin != 0` 时处理；只回**请求者自己**一帧 `SM_LEVELRANK(1108)`。
pub const CM_LEVELRANK: u16 = 1060;

/// `CM_LEVELRANK` 接受的 `kind` 上界（`4..=7` 英雄排行；`> 7` = 非法 ⇒ 零帧 + WRN）。
pub const LEVEL_RANK_KIND_MAX: u16 = 7;

/// 名字字段的**字符安全**截断长度：`≤ LEVEL_RANK_NAME_LEN`，且不落在 GBK 双字节字符中间。
///
/// GB2312/GBK 的双字节字符首字节是 `0x81..=0xFE`；ASCII 单字节 `< 0x80`（CP936 的 `0x80`
/// 也是单字节）。从 0 开始按「首字节定宽」推进，若下一个字符会跨过第 15 字节就停在上一个
/// 字符边界——16 字节中文名（8 个汉字）因此截到 **14**（7 个完整汉字），不会留下半个汉字。
fn name_field_len(name: &[u8]) -> usize {
    name_field_len_cap(name, LEVEL_RANK_NAME_LEN)
}

/// [`name_field_len`] 的通用形态：按 GBK 字符边界推进到不超过 `cap` 字节。
///
/// 人物榜 `cap = 15`（`LEVEL_RANK_NAME_LEN`），英雄榜 `cap = 14`（`HERO_RANK_NAME_LEN`）。
/// 两者共用同一 lead 判定与同一 `min(name.len())` 兜底，避免第二份截断实现。
fn name_field_len_cap(name: &[u8], cap: usize) -> usize {
    let mut end = 0;
    while end < name.len() {
        // lead 判定必须与上面的区间一致：`0x81..=0xFE`。用 `>= 0x81` 会把非法
        // `0xFF` 当成 lead，令 `end` 越过 `name.len()`（`[0x81]→2/1`），
        // 后面 `&name[..n]` 就会 panic。
        let width = if (0x81..=0xFE).contains(&name[end]) {
            2
        } else {
            1
        };
        if end + width > cap {
            break;
        }
        end += width;
    }
    // 兜底：孤立 lead（如末尾的 `0x81`）会让 `end + width` 超过输入长度（但未超过
    // `cap` 上限），此时返回长度必须夹回 `name.len()`，保证 `name[..n]` 安全。
    end.min(name.len())
}

/// 排行体的**纯函数**（不绑会话/世界）：输入 `(ChrName, Abil.Level, ActorId)`，输出 240 字节。
///
/// 排序 = `(level desc, GBK name bytes asc)`；`sort_by` 稳定 ⇒ 完全相同的键保持输入序。
/// 名字的 GBK 字节数超过 15 时截断到**字符边界**（客户端契约：`name_len` = 实际写入字节数，
/// 且必须是一个完整字符序列），右侧补 `0x00` 到 15 字节。
#[must_use]
pub fn level_rank_body(players: &[(&str, i32, i32)]) -> Vec<u8> {
    let mut rows: Vec<(Vec<u8>, i32, i32)> = players
        .iter()
        .map(|&(chr_name, level, actor_id)| (gbk(chr_name), level, actor_id))
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut body = vec![0u8; LEVEL_RANK_BODY_LEN];
    for (i, (name, level, actor_id)) in rows.iter().take(LEVEL_RANK_ROWS).enumerate() {
        let row = &mut body[i * LEVEL_RANK_ROW_LEN..(i + 1) * LEVEL_RANK_ROW_LEN];
        let n = name_field_len(name);
        row[0] = u8::try_from(n).expect("name_len ≤ 15 恒落 u8");
        row[1..1 + n].copy_from_slice(&name[..n]);
        row[16..20].copy_from_slice(&level.to_le_bytes());
        row[20..24].copy_from_slice(&actor_id.to_le_bytes());
    }
    body
}

/// 帧 = 12B 命令头（`Recog=page` / `Ident=1108` / `Param=kind` / `Tag=Series=0`）
/// ++ `EDCode.Encode(240B 体)`（网关只编码头、尾原样追加，见 `smframe` 文件头）。
#[must_use]
pub fn level_rank_frame(page: i32, kind: u16, players: &[(&str, i32, i32)]) -> Vec<u8> {
    let body = level_rank_body(players);
    let header = game_svr::smframe::command_header(page, SM_LEVELRANK, kind, 0, 0);
    game_svr::smframe::gm_data_body(header, &mir2_protocol::edcode::encode(&body))
}

/// **英雄排行体**的纯函数（`kind 4..=7`）：输入 `(master_name, hero_name, level, index)`，
/// 输出 340 字节（10 行 × 34B）。
///
/// 布局（冻结 Delphi `THeroLevelRank`，Zig `parseHeroRanksDecoded` 逐字节读取）：
///
/// ```text
/// 每行：[1] master_len + [14] master（GBK，右补 0x00）
///      + [1] hero_len   + [14] hero（GBK，右补 0x00）
///      + [2] level（u16 LE）+ [2] index（u16 LE）
/// ```
///
/// 排序 = `(level desc, master GBK bytes asc, hero GBK bytes asc)`（与人物榜
/// `level desc, GBK name asc` 同形）；名字按 14 字节字符边界截断；不足 10 行补零行。
/// `master_len = 0` 是客户端判空行（`present()`）的唯一依据 ⇒ 空行必须全零。
#[must_use]
pub fn hero_rank_body(heroes: &[(&str, &str, u16, u16)]) -> Vec<u8> {
    let mut rows: Vec<(Vec<u8>, Vec<u8>, u16, u16)> = heroes
        .iter()
        .map(|&(master, hero, level, index)| (gbk(master), gbk(hero), level, index))
        .collect();
    rows.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| a.1.cmp(&b.1))
    });

    let mut body = vec![0u8; HERO_RANK_BODY_LEN];
    for (i, (master, hero, level, index)) in rows.iter().take(LEVEL_RANK_ROWS).enumerate() {
        let row = &mut body[i * HERO_RANK_ROW_LEN..(i + 1) * HERO_RANK_ROW_LEN];
        let mn = name_field_len_cap(master, HERO_RANK_NAME_LEN);
        row[0] = u8::try_from(mn).expect("master_len ≤ 14 恒落 u8");
        row[1..1 + mn].copy_from_slice(&master[..mn]);
        let hn = name_field_len_cap(hero, HERO_RANK_NAME_LEN);
        row[15] = u8::try_from(hn).expect("hero_len ≤ 14 恒落 u8");
        row[16..16 + hn].copy_from_slice(&hero[..hn]);
        row[30..32].copy_from_slice(&level.to_le_bytes());
        row[32..34].copy_from_slice(&index.to_le_bytes());
    }
    body
}

/// 英雄排行帧 = 12B 头（`Recog=page` / `Ident=1108` / `Param=kind` / Tag=Series=0）
/// ++ `EDCode.Encode(340B 体)`。
#[must_use]
pub fn hero_rank_frame(page: i32, kind: u16, heroes: &[(&str, &str, u16, u16)]) -> Vec<u8> {
    let body = hero_rank_body(heroes);
    let header = game_svr::smframe::command_header(page, SM_LEVELRANK, kind, 0, 0);
    game_svr::smframe::gm_data_body(header, &mir2_protocol::edcode::encode(&body))
}

/// **kind 分发**：`0..=3` → 240B 人物榜；`4..=7` → 340B 英雄榜；其它（`>7`）或
/// `page < 0` → `None`（零帧）。`lib.rs` 的 1060 处理器据此回帧/记 WRN。
#[must_use]
pub fn level_rank_reply(
    page: i32,
    kind: u16,
    players: &[(&str, i32, i32)],
    heroes: &[(&str, &str, u16, u16)],
) -> Option<Vec<u8>> {
    if page < 0 {
        return None;
    }
    match kind {
        0..=3 => Some(level_rank_frame(page, kind, players)),
        LEVEL_RANK_KIND_HERO..=LEVEL_RANK_KIND_MAX => Some(hero_rank_frame(page, kind, heroes)),
        _ => None,
    }
}

/// 登录批次装配点：`enabled` 为真时给**本会话**追加一帧 1108，否则**原样返回**（A1 零变化）。
///
/// 只由「本次进世界的会话」自己的登录点调用 ⇒ 其他在线会话的批次不会经过这里（A3）。
#[must_use]
pub fn append_level_rank(
    mut frames: Vec<Vec<u8>>,
    enabled: bool,
    page: i32,
    kind: u16,
    players: &[(&str, i32, i32)],
) -> Vec<Vec<u8>> {
    if enabled {
        frames.push(level_rank_frame(page, kind, players));
    }
    frames
}

/// `SendGoldInfo(true)`（`PlayObject.Base.cs:921-939`）的 `sMsg = GameGoldName + '\r' + GamePointName`。
#[must_use]
pub fn game_gold_msg(conf: &GameSvrConf) -> Vec<u8> {
    gbk(&format!(
        "{}\r{}",
        conf.game_gold_name, conf.game_point_name
    ))
}

/// 角色记录 `NakedAbility`（`record.rs`）→ 配置层 `NakedAbility`（同字段，仅类型不同）。
#[must_use]
pub fn conf_naked(n: &NakedAbility) -> ConfNakedAbility {
    ConfNakedAbility {
        dc: n.dc,
        mc: n.mc,
        sc: n.sc,
        ac: n.ac,
        mac: n.mac,
        hp: n.hp,
        mp: n.mp,
        hit: n.hit,
        speed: n.speed,
        reserved: n.reserved,
    }
}

/// 记录 `hum_items` 里的 `ItemLocation::Dress` / `ItemLocation::Weapon` 槽位下标
/// （`src/OpenMir2/Enums/ItemLocation.cs`：`Dress = 0`、`Weapon = 1`）。
pub const ITEM_LOCATION_DRESS: usize = 0;
pub const ITEM_LOCATION_WEAPON: usize = 1;

/// 13 个佩戴位的槽名（`src/OpenMir2/Enums/ItemLocation.cs` 同序：`Dress`=0 … `Charm`=12）。
/// 仅供 WRN 措辞；前两槽的既有 WRN 标签保持 `Dress`/`Weapon` 原文不变。
pub const USE_ITEM_SLOT_NAMES: [&str; 13] = [
    "Dress",
    "Weapon",
    "RighThand",
    "Necklace",
    "Helmet",
    "ArmRingl",
    "ArmRingr",
    "Ringl",
    "Ringr",
    "Bujuk",
    "Belt",
    "Boots",
    "Charm",
];

/// `UseItems[ItemLocation::Dress/Weapon]` 的 `StdItem.Shape`——`PlayObject.GetFeature()`
/// （`PlayObject.cs:3393-3423`）的两段输入。
///
/// 逐行对照 oracle 的分支：
/// - 槽为 `null` / `.Index <= 0` ⇒ 该段计 0（`None`）；
/// - `.Index > 0` 且 `GetStdItem(Index) != null` ⇒ 返回 `StdItem.Shape`（`Some(shape)`）；
/// - `.Index > 0` 但 `GetStdItem(Index) == null`（越界/空表/空名）⇒ 计 0（`None`）+ WRN。
///
/// `catalog` = 启动时从 `stditems` 读入的模板表构造的 [`ItemCatalog`]（`crate::items::catalog_from`）；
/// 空目录（加载失败/无配置）与 oracle「物品系统为空」同形 ⇒ 所有装备槽计 0
/// （`GetStdItem == null` 分支，**1:1**，非偏差）。
#[must_use]
pub fn feature_shapes(
    hum_items: Option<&[Option<ServerUserItem>]>,
    catalog: &dyn ItemCatalog,
) -> (Option<u8>, Option<u8>, Vec<String>) {
    let index_of = |slot: usize| -> u16 {
        hum_items
            .and_then(|items| items.get(slot))
            .and_then(|item| item.as_ref())
            .map_or(0, |item| item.index)
    };
    let mut warns = Vec::new();
    let mut resolve = |slot: usize, label: &str| -> Option<u8> {
        let index = index_of(slot);
        if index == 0 {
            return None;
        }
        match catalog.shape(index) {
            Some(shape) => Some(shape),
            None => {
                warns.push(format!(
                    "帧 50/41 的 {label} 槽有装备（Index={index}）但 stditems 无对应记录 ⇒ Shape 按 \
                      oracle `GetStdItem == null` 分支计 0（1:1；空表 = 未加载/无配置）"
                ));
                None
            }
        }
    };
    let dress = resolve(ITEM_LOCATION_DRESS, "Dress");
    let weapon = resolve(ITEM_LOCATION_WEAPON, "Weapon");
    // **A31②（可观测性，不改玩法）**：同一「有装备但 stditems 无记录」检查扩到其余 11 槽。
    // 返回值只消费 Dress/Weapon 的 `Shape`，其余槽仅产 WRN（可发现 DB 脏数据/模板缺失）；
    // 干净库（槽空或模板可查）不产任何新 WRN。
    for (slot, label) in USE_ITEM_SLOT_NAMES.iter().enumerate().skip(2) {
        let _ = resolve(slot, label);
    }
    (dress, weapon, warns)
}

/// `RecalcHitSpeed()`（`PlayObject.cs:3664-3686`）里各职业取的 `Config.BonusAbilofXxx` 除数。
///
/// `Job ∉ {0,1,2}` 时 oracle 的 `switch` 无 `default`（`bonusTick` 保持 null、分支不命中）⇒ 基线恒
/// `DEFHIT/DEFSPEED`；此处返回战士模板（非 0，仅用于避免除零——该分支不消费它们）。
#[must_use]
pub fn bonus_tick(conf: &GameSvrConf, job: u8) -> (u8, i32) {
    let n = match job {
        1 => &conf.bonus_abil_wizard,
        2 => &conf.bonus_abil_taos,
        _ => &conf.bonus_abil_warr,
    };
    (n.hit, n.speed)
}

/// 角色记录 `ServerUserItem` 序列 → `RecalcAbilitys` 的 `UseItems`（本片只消费 `Index`/`Dura`）。
#[must_use]
fn to_instances(items: Option<&[Option<ServerUserItem>]>) -> Vec<Option<ItemInstance>> {
    items
        .unwrap_or(&[])
        .iter()
        .map(|cell| {
            cell.as_ref().map(|it| ItemInstance {
                index: it.index,
                dura: it.dura,
            })
        })
        .collect()
}

/// 背包物品（`bag_items`）的 `Index` 列表（`RecalcBagWeight` 只算模板重量）。
#[must_use]
fn bag_indices(items: Option<&[Option<ServerUserItem>]>) -> Vec<u16> {
    items
        .unwrap_or(&[])
        .iter()
        .filter_map(|cell| cell.as_ref().map(|it| it.index))
        .collect()
}

/// `SendAdjustBonus()`（`PlayObject.Base.cs:1193-1210`）的三段 `(A, B, C)`。
///
/// - `A` = `Config.BonusAbilofXxx`；`B` = 角色 `BonusAbil`；`C` = `Config.NakedAbilofXxx`；
/// - `Job` 不在 `{0,1,2}` 或 `BonusAbil` 缺失 ⇒ `None`。oracle 此时 `sSendMsg` 保持空串，
///   `SendSocket(defMsg, "")` 在 `string.IsNullOrEmpty(sMsg)` 时**直接 return**（`PlayObject.Socket.cs:111-114`）
///   ⇒ **一帧都不发**，故 `None`（跳过）是 1:1，不是偏差。
/// - 线的**布局**由 [`adjust_bonus_parts_with_layout`] 决定：生产默认冻结客户端 `TNakedAbility`
///   10×Word（`NakedAbility::to_client_bytes`），`MIR2_CLIENT_ABILITY_LAYOUT=0|false` 回 oracle 的
///   MemoryPack 成员序（`NakedAbility::to_bytes`）——与 D-9 的 52/53 同一开关、同一口径。
#[must_use]
pub fn adjust_bonus_parts(
    conf: &GameSvrConf,
    job: u8,
    bonus_abil: Option<&NakedAbility>,
) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    adjust_bonus_parts_with_layout(
        conf,
        job,
        bonus_abil,
        game_svr::smframe::client_layout_enabled(),
    )
}

/// [`adjust_bonus_parts`] 的**纯函数内核**：布局作为实参注入，测试两臂不改进程级环境变量
/// （D-9 全局口径：并行用例不得靠 `set_var` 切布局，见 `lib.rs` MG-57 P2 的注记）。
#[must_use]
pub fn adjust_bonus_parts_with_layout(
    conf: &GameSvrConf,
    job: u8,
    bonus_abil: Option<&NakedAbility>,
    client_layout: bool,
) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let player = bonus_abil?;
    let (a, c) = match job {
        0 => (&conf.bonus_abil_warr, &conf.naked_abil_warr),
        1 => (&conf.bonus_abil_wizard, &conf.naked_abil_wizard),
        2 => (&conf.bonus_abil_taos, &conf.naked_abil_taos),
        _ => return None,
    };
    let encode = |n: &ConfNakedAbility| {
        if client_layout {
            n.to_client_bytes()
        } else {
            n.to_bytes()
        }
    };
    Some((encode(a), encode(&conf_naked(player)), encode(c)))
}

/// `PlayObject.SendUseItems()`（`PlayObject.Base.cs:1019-1050`）的尾：
/// 逐槽 `i + '/' + EncodeBuffer(ClientItem) + '/'`（`i` = 槽位十进制 ASCII）。
///
/// 顺序逐行照 oracle（`PlayObject.Base.cs:1024-1041`）：`GetUpgradeStdItem`（[`game_svr::bag::upgrade_std_item`]，
/// `Desc` 升级差量）→ `GetItemName` → `Dura/DuraMax/MakeIndex` → 服装槽
/// （`ItemLocation.Dress = 0`）`ChangeItemWithLevel` → **全部**物品 `ChangeItemByJob` →
/// `EncodeBuffer`（[`game_svr::itemwire::encode_client_item_prepared`]，模板已就绪）。
///
/// **差量必须先于展示层变换**：反过来（先变换再 `encode_client_item` 二次叠差量）会在已变换
/// 模板上再叠一次 `Desc` 差量，desc 非 0 时分叉（R 级；探针 `StdMode10/shape9/AC=w(3,250)/
/// Desc[0]=10/level=50`：oracle `AC=0x060C`，双叠 `0x0B0C`）。
///
/// `Ok(None)` = 没有可发项（oracle 的 `if (!string.IsNullOrEmpty(sSendMsg))` 门）。
fn send_use_items_tail(a: &AbilityInputs<'_>, job: u8) -> Result<Option<Vec<u8>>, String> {
    let Some(items) = a.use_items else {
        return Ok(None);
    };
    let mut tail: Vec<u8> = Vec::new();
    for (i, slot) in items
        .iter()
        .enumerate()
        .take(game_svr::downlink::USE_ITEM_SLOTS)
    {
        let Some(it) = slot else { continue };
        if it.index == 0 {
            continue;
        }
        let Some(tpl) = a.catalog.get(it.index) else {
            continue;
        };
        let mut desc = [0u8; game_svr::itemwire::ITEM_NAME_LEN];
        if let Some(d) = &it.desc {
            for (j, b) in d.iter().take(desc.len()).enumerate() {
                desc[j] = *b;
            }
        }
        // oracle 顺序第一步：`GetUpgradeStdItem`（模板 + `Desc` 差量）——必须先于
        // 下面的 `ChangeItemWithLevel/ByJob`（`Base.cs:1029-1041`）。
        let (mut owned, _) = game_svr::bag::upgrade_std_item(tpl, &desc);
        if i == ITEM_LOCATION_DRESS {
            game_svr::itemwire::change_item_with_level(&mut owned, a.abil.level);
        }
        game_svr::itemwire::change_item_by_job(&mut owned, job);
        let bag_item = game_svr::bag::BagItem {
            make_index: it.make_index,
            index: it.index,
            dura: it.dura,
            dura_max: it.dura_max,
            desc,
        };
        let name = game_svr::bag::item_display_name(a.catalog, &bag_item);
        let ci = game_svr::itemwire::ClientItem {
            tpl: &owned,
            name,
            make_index: it.make_index,
            dura: it.dura,
            dura_max: it.dura_max,
            desc,
        };
        tail.extend_from_slice(format!("{i}/").as_bytes());
        // `ci.tpl` 已是「升级差量 → 展示层变换」的成品 ⇒ prepared（不再二次叠差量）。
        tail.extend_from_slice(&mir2_protocol::edcode::encode(
            &game_svr::itemwire::encode_client_item_prepared(&ci),
        ));
        tail.push(b'/');
    }
    if tail.is_empty() {
        Ok(None)
    } else {
        Ok(Some(tail))
    }
}

/// `PlayObject.SendUseMagic()`（`PlayObject.Base.cs:1052-1073`）的 `MagicList`（count）与尾：
/// 逐条 `EncodeBuffer(ClientMagic) + '/'`；`count = MagicList.Count`。
///
/// **空槽口径（oracle）**：DBSvr 取档时确实把 `MagicRcd[20]` 全槽填成默认值
/// （`PlayDataStorage.Query.cs:343-357` 的 `Magic[i] = new MagicRcd()`，`MagIdx = 0`，
/// 与 `bins/db-srv/src/playdata.rs:206` 一致，属 1:1 照搬），但 `WorldServer.cs:1192-1211`
/// 把它们装进 `PlayObject.MagicList` 时会 `FindMagic(MagIdx)`：**查不到模板的槽直接丢弃**。
/// 因此 `MagicList` 只含可解析条目，`count`（`series`）与尾长都只算**有效**条目——
/// 空槽既不占 `series`，也不产出垃圾条目。查表口径 = `FindMagic`（首行胜，见 [`MagicTable`]）。
///
/// 全部槽都无效（或记录/魔表缺失）⇒ `sSendMsg` 为空 ⇒ oracle 的
/// `if (!string.IsNullOrEmpty(sSendMsg))` 门 ⇒ **一帧都不发**（`None`；真机 `s2c-621b` 无 211）。
fn send_my_magic(a: &AbilityInputs<'_>) -> Option<(u16, Vec<u8>)> {
    let (magics, table) = (a.magics?, a.magic_table?);
    let mut tail: Vec<u8> = Vec::new();
    let mut count: u16 = 0;
    for m in magics.iter().flatten() {
        // oracle 装表门：`FindMagic(MagIdx) == null` 的槽不进 `MagicList`
        // （空槽 `MagIdx = 0`、真魔表无 0 行，即此支）。
        let Some(def) = table.get(m.mag_idx) else {
            continue;
        };
        tail.extend_from_slice(&mir2_protocol::edcode::encode(
            &game_svr::itemwire::encode_client_magic(m.magic_key, m.level, m.tran_point, def),
        ));
        tail.push(b'/');
        count = count.saturating_add(1);
    }
    if tail.is_empty() {
        None
    } else {
        Some((count, tail))
    }
}

/// 把 [`WorldFrameInputs`] 装配进 `base`（`base` 里 `notice`/`map_file_name`/`actor_id`/坐标/方向
/// 由 `lib.rs` 从网关链路与角色记录填好）。**只填**本片有输入的那几条；其余保持 `None`。
///
/// 返回本步产生的 WRN 文案（调用方逐条 `glog!`，不静默）。
#[must_use]
/// **G5 禁登名单命中形态**（`PlayObject.Base.cs:3392-3404` 的 if/else-if 互斥三支）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyLogonHit {
    IpAddr,
    Account,
    ChrName,
}

/// **G5 三张禁登名单**（oracle `M2Share.g_DenyIPAddrList/g_DenyAccountList/g_DenyChrNameList`）。
#[derive(Debug, Default, Clone)]
pub struct DenyLogonLists {
    pub ip_addr: Vec<String>,
    pub account: Vec<String>,
    pub chr_name: Vec<String>,
}

/// **G5 禁登判定**（oracle `PlayObject.Base.cs:3389-3407` 的 `CheckDenyLogon` +
/// `M2Share.GetDeny*`；BUG-REPLICA **死结构 1:1**）。
///
/// oracle 现状：三个 `GetDeny*` 的**命中比较体全部被注释**（`M2Share.cs:1570-1577/
/// 1654-1661/1713-1719` —— 扫描名单但比较不存在 ⇒ `result` 恒 `false`）；三张名单的
/// **装载体**同样被注释（`LoadDenyIPAddrList/LoadDenyAccountList/LoadDenyChrNameList`
/// 不读文件 ⇒ 名单恒空）。⇒ oracle 生产里 `CheckDenyLogon()` **恒 false**，G5 命中支
/// 不可达。本函数 1:1 复刻：扫描发生（名单可以为非空——测试注入用）、比较被注释 ⇒
/// **恒 `None`**；装载函数 `load_deny_logon_lists` 同样**不读任何文件**。
///
/// 红检（实测）：把任一比较体接回（真实字符串相等）⇒ 反向牙必红（BUG-REPLICA）。
pub fn check_deny_logon(
    lists: &DenyLogonLists,
    ip_addr: &str,
    account: &str,
    chr_name: &str,
) -> Option<DenyLogonHit> {
    // oracle `M2Share.GetDenyIPAddrList`：`for` 扫描 + 比较体注释 ⇒ 恒 false。
    for entry in &lists.ip_addr {
        let _ = (entry, ip_addr);
    }
    // oracle `M2Share.GetDenyAccountList`：同上。
    for entry in &lists.account {
        let _ = (entry, account);
    }
    // oracle `M2Share.GetDenyChrNameList`：同上。
    for entry in &lists.chr_name {
        let _ = (entry, chr_name);
    }
    None
}

/// **G5 装载**（oracle `LoadDenyIPAddrList/LoadDenyAccountList/LoadDenyChrNameList`：
/// 文件读取体全部被注释 ⇒ 恒返回 false、名单恒空）。1:1：**不读任何文件**。
pub fn load_deny_logon_lists(_envir_dir: &str) -> DenyLogonLists {
    DenyLogonLists::default()
}

pub fn apply(base: &mut EnterWorldInputs, wx: &WorldFrameInputs<'_>) -> Vec<String> {
    let mut warns = Vec::new();

    if let Some(flag) = wx.flag {
        // 帧 51 的 `Series` = `DayBright()`（`Message.cs:1681`）。
        match day_bright(flag, wx.game_time) {
            Some(d) => {
                base.day_bright = d;
                // 帧 46 `SM_DAYCHANGING`（`PlayObject.Message.cs:1741`）：`Bright = M2Share.GameTime`、`DayBright()`。
                // 两者都要求世界时钟（`Bright`），故 `game_time` 缺失时跳过并登记（不猜）。
                if let Some(gt) = wx.game_time {
                    base.day_changing = Some((u16::from(gt), d));
                }
            }
            None => warns.push(format!(
                "当前地图的 DayBright 依赖 GameTime（game_time=None：仅测试/缺省路径，生产已接线）⇒ 帧 51 的 Series 沿用占位 {}（登记）",
                base.day_bright
            )),
        }
        // 帧 766 `SM_AREASTATE`。
        base.area_state = Some(area_state(flag));
        // 帧 54 `SM_MAPDESCRIPTION`（尾 = `MapDesc`，GBK 字节）。
        if let Some(desc) = wx.map_desc {
            base.map_description = Some((music_id(flag), gbk(desc)));
        }
    }

    // 帧 42 `SM_USERNAME`（`PlayObject.Message.cs:1663` → `ClientQueryUserName(ActorId, CurrX, CurrY)`，
    // `PlayObject.Operate.cs:18-34`）：目标就是自己 ⇒ `CretInNearXy` 命中，尾 = `EncodeString(GetShowName())`。
    if let (Some(strings), Some(sn)) = (wx.strings, wx.show_name.as_ref()) {
        base.username = Some((base.actor_id, PLAY_NAME_COLOR, gbk(&show_name(strings, sn))));
    }

    // 帧 50/41/213（`PlayObject.SendLogon`，`PlayObject.cs:1128-1147`）：oracle 在 `RM_LOGON`
    // 支里**同组连发三条**（`SM_LOGON` → `SM_FEATURECHANGED` → `SM_ATTACKMODE`）；`logon` 缺失时
    // 三条一起跳过（单发半组比不发更坏）。
    match wx.logon {
        Some(l) => {
            let feature = human_feature(
                l.feature.dress_shape,
                l.feature.weapon_shape,
                l.feature.gender,
                l.feature.hair,
            );
            // **T-277 / A4**：horse 位段冻结为 0（骑乘态走独立帧 SM_MOUNTRIDE；冻结 Delphi
            // 会把非 0 低字节当武器特效）。oracle 的 HorseType 本就没有赋值点 ⇒ 字节不变。
            // 两字段仍保留在 `FeatureInputs`（构造面/诊断），此处显式消费以免 dead_code。
            let _ = (l.feature.on_horse, l.feature.horse_type);
            let feature_ex = feature_ex(false, 0, l.feature.dress_eff_type);
            // `if (AllowGroup) messageBodyWl.Tag1 = MakeLong(MakeWord(1, 0), GetFeatureEx()); else Tag1 = 0;`
            let tag1 = if l.allow_group {
                make_long(make_word(1, 0), feature_ex)
            } else {
                0
            };
            base.logon_body_wl = Some((feature, l.char_status, tag1, 0));
            base.feature = Some((feature, feature_ex));
            base.attack_mode = Some(l.attack_mode);
            // `RM_LOGON` 里排队的 `SendMsg(RM_CHANGELIGHT, 0,0,0,0)`（`Message.cs:1682`）⇒
            // `SM_CHANGELIGHT(654)`：`Recog=ActorId`、`Param=Light`、`Tag=Config.nClientKey`
            // （`PlayObject.Message.cs:1840` 的 `SM_CHANGELIGHT`）。金标准实测 `param=0`（该角色无光源）、`tag=500`。
            base.changelight = Some((
                base.light,
                game_svr::sessionwire::N_CLIENT_KEY_DEFAULT,
            ));
        }
        None => warns.push(
            "帧 50/41/213 输入不足（未解析出角色记录全字段 GetFeatureToLong/CharStatus/AttatckMode）\
             ⇒ 同组跳过（登记）"
                .to_string(),
        ),
    }

    // 登录 `UserLogon` 的 3+1 条 `SysMsg`（`PlayObject.cs:1342-1383` 的攻击模式/CTRL-H/欢迎语 +
    // `:1417-1420` 的免费模式）。**入队门**由 `test_server`/`pay_ment_three` 决定（槽位在
    // `EnterWorldInputs::frames_split` 里按 oracle 无条件 `SysMsg(...)` 调用占堆）；正文取自
    // `String.conf [String]`（键名与 `MessageSettings` 静态字段同源，缺键回落源码默认）。
    base.test_server = wx.test_server;
    // `PlayObject.cs:1168-1170`：`if (TestServer || ServiceMode) PayMent = 3;`
    let pay_ment = if wx.test_server || wx.service_mode {
        3
    } else {
        wx.pay_ment
    };
    base.pay_ment_three = pay_ment == 3;
    // **G1（版本比对踢人，`PlayObject.cs:1322-1331`）**：客户端 `SoftVersionDate`
    // < Config.SoftVersionDate ⇒ 三条红（槽 6/7/8）+ `BoEmergencyClose` + **`return`
    // 截断**（`:1328`）——之后的登录序（攻击模式/CTRL-H/欢迎/G3/六条优先帧等）oracle
    // 根本不入队。置位无条件（F1 同口径：不依赖 String.conf 装载）；正文随槽 0-3 缺省约定。
    let version_truncated = match wx.conf {
        Some(conf) if wx.soft_version_date < conf.soft_version_date => {
            base.version_gate = VersionGateHit::SoftVersionKick;
            base.emergency_close = true;
            if let Some(strings) = wx.strings {
                base.login_sys_msgs.client_soft_version_error =
                    Some(gbk(strings.client_soft_version_error()));
                base.login_sys_msgs.download_new_client_soft =
                    Some(gbk(strings.download_new_client_soft()));
                base.login_sys_msgs.force_disconnect = Some(gbk(strings.force_disconnect()));
            }
            true
        }
        // **G2（老客户端分支，`PlayObject.cs:1332-1341`）**：`SoftVersionDateEx == 0` 且
        // OldClientShowHiLevel ⇒ 蓝 9 + 红 10；`CanOldClientLogon=false` ⇒ 追加踢人三条
        // 11/12/13 + `BoEmergencyClose` + **`return` 截断**（:1341）；true（缺省部署）⇒
        // 只两条、**不截断、不断连**。前置：G1 未命中（oracle 互斥，G1 命中即 return）。
        Some(conf) if wx.soft_version_date == 0 && conf.old_client_show_hi_level => {
            if let Some(strings) = wx.strings {
                base.login_sys_msgs.client_soft_version_too_old =
                    Some(gbk(strings.client_soft_version_too_old()));
                base.login_sys_msgs.download_and_use_new_client =
                    Some(gbk(strings.download_and_use_new_client()));
            }
            if conf.can_old_client_logon {
                base.version_gate = VersionGateHit::OldClientPass;
                false
            } else {
                // 置位无条件（F1 同口径）；踢支三条复用 G1 已备正文字段（槽 11/12/13）。
                if let Some(strings) = wx.strings {
                    base.login_sys_msgs.client_soft_version_error =
                        Some(gbk(strings.client_soft_version_error()));
                    base.login_sys_msgs.download_new_client_soft =
                        Some(gbk(strings.download_new_client_soft()));
                    base.login_sys_msgs.force_disconnect = Some(gbk(strings.force_disconnect()));
                }
                base.version_gate = VersionGateHit::OldClientKick;
                base.emergency_close = true;
                true
            }
        }
        _ => false,
    };
    // **G4（体验模式块，`PlayObject.cs:1402-1415`）**：PayMent==1（TestServer/ServiceMode
    // 强制 3 ⇒ **现部署死支**——配置面可达即 faithful，opc-66 指示照钉）。!TryPlayMode 恒真
    // （`Initialize()` 复位 :909）。`GoldMax = HumanTryModeMaxGold` 无条件入分支（会话侧
    // 消费 `try_mode_gold_cap`）；`Abil.Level > TryModeLevel` ⇒ 两条**硬编码**红（不走
    // MessageSettings）+ emergency（**无 return**，同 G3 走完机制）。
    match wx.conf {
        Some(conf) if !version_truncated && pay_ment == 1 => {
            base.try_mode_gold_cap = Some(conf.human_try_mode_max_gold);
            if let Some(strings) = wx.strings {
                base.login_sys_msgs.you_now_is_try_play_mode =
                    Some(gbk(strings.you_now_is_try_play_mode()));
            }
            if i32::from(wx.abil_level) > i32::from(conf.try_mode_level) {
                base.try_mode_kick = true;
                // 两条**硬编码**（oracle 源码内联，不依赖 String.conf）⇒ 无 if let 包装
                //（F1 同口径：置位/正文可用性与 String.conf 装载解耦）。
                base.login_sys_msgs.try_mode_level_notice = Some(gbk(&format!(
                    "测试状态可以使用到第 {}",
                    conf.try_mode_level
                )));
                base.login_sys_msgs.try_mode_disconnect = Some(gbk(
                    "链接中断，请到以下地址获得收费相关信息。(https://www.mir2.com)",
                ));
                base.emergency_close = true;
            }
        }
        _ => {}
    }
    // **G5 (deny lists): hit => one red (slot 17/18/19) + emergency + return-cut.
    // Production is always None (oracle compare bodies commented out).
    if !version_truncated {
        if let Some(hit) = wx.deny_logon_hit {
            base.deny_logon_hit = Some(hit);
            base.emergency_close = true;
            if let Some(strings) = wx.strings {
                match hit {
                    DenyLogonHit::IpAddr => {
                        base.login_sys_msgs.your_ip_addr_deny_logon =
                            Some(gbk(strings.your_ip_addr_deny_logon()));
                    }
                    DenyLogonHit::Account => {
                        base.login_sys_msgs.your_account_deny_logon =
                            Some(gbk(strings.your_account_deny_logon()));
                    }
                    DenyLogonHit::ChrName => {
                        base.login_sys_msgs.your_chr_name_deny_logon =
                            Some(gbk(strings.your_chr_name_deny_logon()));
                    }
                }
            }
        }
    }
    base.login_sys_msgs.green = wx.green_msg;
    // **G2**：蓝字色词（`MsgColor.Blue` ⇒ 槽 9 的 `SM_SYSMESSAGE.Param`）。
    base.login_sys_msgs.blue = wx.blue_msg;
    // **G3**：红字色词（`MsgColor.Red` ⇒ 槽 4/5 的 `SM_SYSMESSAGE.Param`）。
    base.login_sys_msgs.red = wx.red_msg;
    if !version_truncated {
        if let Some(strings) = wx.strings {
            base.login_sys_msgs.change_help = Some(gbk(strings.start_change_attack_mode_help()));
            if wx.test_server {
                base.login_sys_msgs.notice = Some(gbk(strings.start_notice_msg()));
            }
            if pay_ment == 3 {
                base.login_sys_msgs.free_play = Some(gbk(strings.now_is_free_play_mode()));
            }
            if let Some(l) = wx.logon {
                base.login_sys_msgs.attack_mode = strings.attack_mode_msg(l.attack_mode).map(gbk);
            }
        }
    }

    match wx.conf {
        Some(conf) => {
            // **G3（在线人数门，`PlayObject.cs:1374-1383` 的 `PlayObjectCount`，oracle `if (!TryPlayMode)` 块内）**：
            // Rust 登录时 `TryPlayMode` 恒 false（`Initialize()` 在 `UserLogon` 里已复位，
            // `PlayObject.cs:909` 的 `TryPlayMode = false`）⇒ 门无条件生效。谓词 = `PlayObjectCount > TestUserLimit`
            // **且** `Permission < 2` ⇒ 两条红 `SysMsg`（槽 4/5）+ `BoEmergencyClose`
            // （**无 `return`**，登录序照走完；oracle 泵尾 `MakeGhost`，宿主侧延迟断连）。
            if !version_truncated
                && wx.play_object_count > conf.test_user_limit
                && i32::from(wx.permission) < 2
            {
                // **F1（reviewer 2026-11-28）**：`BoEmergencyClose = true` **无条件置位**
                // （oracle PlayObject.cs:1381-1382 不依赖 String.conf 是否装载成功）；
                // 两条正文随既有槽 0-3 的文件缺省约定——strings 缺 ⇒ 正文 None ⇒ 不产帧，
                // 槽位照占堆（不回到 if let 里，否则「conf 在 / String.conf 缺」不踢人）。
                base.emergency_close = true;
                if let Some(strings) = wx.strings {
                    base.login_sys_msgs.online_user_full = Some(gbk(strings.online_user_full()));
                    base.login_sys_msgs.force_disconnect = Some(gbk(strings.force_disconnect()));
                }
            }
            // 门：`SoftVersionDateEx == 0 ⇒ SendServerConfig/SendGoldInfo 直接 return`。
            if wx.soft_version_date != 0 {
                base.client_conf = Some(conf.client_conf.to_bytes());
                base.game_gold_name = Some((wx.game_gold, wx.game_point, game_gold_msg(conf)));
            }
            // 帧 1106 无门（`RM_LOGON` 无条件发）。
            base.version_fail = Some((conf.client_file1_crc, conf.client_file2_crc));
            // 帧 811（`BonusPoint` 落在命令头 Recog，由 `sm_adjust_bonus` 取出）。
            match adjust_bonus_parts(conf, wx.job, wx.bonus_abil) {
                Some((a, b, c)) => base.adjust_bonus = Some((wx.bonus_point, a, b, c)),
                // oracle 的 `switch (Job)` 无 `default` ⇒ `sSendMsg` 保持空串；`SendAdjustBonus` 调的是
                // 2 参 `SendSocket(ClientMsg, sSendMsg)`，而该重载在 `string.IsNullOrEmpty(sMsg)` 时
                // **直接 return**（`PlayObject.Socket.cs:111-114`）⇒ **oracle 此时一帧都不发**。
                // 故这里的「跳过」就是 1:1（reviewer-1 的 O-1 口径「发 header-only 811」有误：那是
                // `SendDefMessage` 的空尾分支 `:37-40`，不是 `SendAdjustBonus` 用的 2 参 `SendSocket`）。
                // 真线上 `Job` 恒 ∈ {0,1,2}，实语料不可达（`openmir2-m2-enter-world-frames`）。
                None => warns.push(format!(
                    "帧 811 输入不足（Job={} 不在 {{0,1,2}} 或角色 BonusAbil 缺失）⇒ 跳过（oracle 同样不发，1:1）",
                    wx.job
                )),
            }
        }
        None => warns.push(
            "未加载 Server.conf（GameSvrConf）⇒ 帧 11029/1106/5008/811 跳过（登记）；G3 在线人数门同跳过".to_string(),
        ),
    }

    // 帧 52 `SM_ABILITY` / 752 SM_SUBABILITY（`PlayObject.cs:1385-1386` 的 `RM_ABILITY`/`RM_SUBABILITY`）：登录后
    // `SendPriorityMsg(RM_ABILITY/RM_SUBABILITY)`。输入由**已合入的** `game_svr::ability::recalc_abilitys`
    // （= oracle `PlayObject.RecalcAbilitys()` / `BaseObject.Abil.cs:23`）从角色记录 `Abil` + `stditems`
    // 目录 + `BonusAbil` 产出；本层只负责接线（禁止复制第二份实现）。
    match wx.ability {
        Some(a) => {
            let out = recalc_for_session(&a, wx.job);
            // 52：`MakeMessage(SM_ABILITY, Gold, MakeWord((byte)Job, 99), LoWord(GameGold), HiWord(GameGold))`
            // 尾 = `EncodeMessage(WAbil)`（`PlayObject.Message.cs:1732-1734`）。`MakeWord(low, high)` ⇒
            // `Job` 在**低字节**、99 在**高字节**（G-12：旧注释写反了，字节值以代码为准）。
            // `client_ability_layout`（`MIR2_CLIENT_ABILITY_LAYOUT`，**默认开** = 冻结客户端 58B）
            // 为 `false` 时用 oracle 的 40B `EncodeMessage(WAbil)`（逐字节对拍）。
            let wabil_tail = if a.client_ability_layout {
                crate::record::encode_ability_client(&out.wabil)
            } else {
                crate::record::encode_ability(&out.wabil)
            };
            base.ability = Some((a.gold, wx.job, wx.game_gold, wabil_tail));
            // 752：7 个字段全在头（`Message.cs:1935`）。
            base.sub_ability = Some(out.sub.to_frame_bytes());
            // 621 SM_SENDUSEITEMS / 211 SM_SENDMYMAGIC（`PlayObject.cs:1389-1390` 的 `RM_SENDUSEITEMS`/`RM_SENDMYMAGIC`）。
            // 两条都有「尾为空 ⇒ 不发」门（`Base.cs:1046/1065`）。
            match send_use_items_tail(&a, wx.job) {
                Ok(tail) => base.use_items_tail = tail,
                Err(w) => warns.push(w),
            }
            base.magic = send_my_magic(&a);
            // `BaseObject.Light` / `PlayObject.GetMyLight()`：装备（右手火把等，`Index>0 &&
            // Dura>0`）的 `StdItem.Light` 最大值；`Level >= EFFECTIVE_HIGHLEVEL` 时基线 1。
            // `SM_LOGON` 的 `MakeWord(Dir, Light)` 与 `SM_CHANGELIGHT` 的 `Param` 都用它。
            if let Some(items) = a.use_items {
                let pairs: Vec<(u16, u16)> = items
                    .iter()
                    .map(|s| s.as_ref().map_or((0, 0), |it| (it.index, it.dura)))
                    .collect();
                base.light = game_svr::downlink::my_light(a.abil.level, &pairs, a.catalog);
                if let Some((_, key)) = base.changelight {
                    base.changelight = Some((base.light, key));
                }
            }
        }
        None => warns.push(
            "帧 52/752 输入不足（角色 Abil/BonusAbil 或 stditems 目录缺失）⇒ 两条同组跳过（登记）"
                .to_string(),
        ),
    }
    warns
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_data::StdItem;
    use mir2_envir::parse_section_line;
    use mir2_protocol::edcode;
    use mir2_protocol::frame::CommandMessage;

    /// `[0 比奇省] DAY`（现网 `Envir/MapInfo.txt:281`）。
    fn flag_day() -> (MapInfoFlag, String) {
        let e = parse_section_line("[0 比奇省] DAY").expect("section");
        (e.flag, e.desc)
    }

    fn rec_naked() -> NakedAbility {
        NakedAbility {
            dc: 1,
            mc: 2,
            sc: 3,
            ac: 4,
            mac: 5,
            hp: 6,
            mp: 7,
            hit: 8,
            speed: 9,
            reserved: 10,
        }
    }

    fn idents(frames: &[Vec<u8>]) -> Vec<u16> {
        frames
            .iter()
            .map(|b| CommandMessage::from_bytes(b).expect("12B 头").ident)
            .collect()
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// 帧 766/54 的输入：`[0 比奇省] DAY` ⇒ `n8=0`、`nMusicid=-1`、尾 = `比奇省` 的 GBK 字节。
    #[test]
    fn area_state_and_map_description_follow_real_map0_flag() {
        let (flag, desc) = flag_day();
        assert_eq!(area_state(&flag), 0, "[0 比奇省] 无 FIGHT/SAFE ⇒ n8=0");
        assert_eq!(music_id(&flag), -1, "无 MUSIC ⇒ nMusicid=-1");

        let mut base = EnterWorldInputs {
            day_bright: 0,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: Some(&flag),
            map_desc: Some(&desc),
            conf: None,
            bonus_abil: None,
            soft_version_date: 0,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: None,
            ability: None,
            ..WorldFrameInputs::default()
        };
        let warns = apply(&mut base, &wx);
        assert_eq!(
            warns.len(),
            3,
            "只该有「未加载 conf」+「50/41/213 无输入」+「52/752 无输入」：{warns:?}"
        );
        assert!(warns.iter().any(|w| w.contains("Server.conf")), "{warns:?}");
        assert_eq!(base.area_state, Some(0));
        assert_eq!(
            base.map_description,
            Some((-1, gbk("比奇省"))),
            "帧 54 = (nMusicid=-1, MapDesc 的 GBK 字节)"
        );
        let frames = base.frames();
        assert_eq!(idents(&frames), vec![658, 766, 54], "只装配了 flag 层");
        let cm766 = CommandMessage::from_bytes(&frames[1]).unwrap();
        assert_eq!(cm766.recog, 0, "766 的 n8 落在 Recog");
        let cm54 = CommandMessage::from_bytes(&frames[2]).unwrap();
        assert_eq!(cm54.recog, -1);
        assert_eq!(
            edcode::decode(&frames[2][12..]),
            gbk("比奇省"),
            "54 尾必须与 `Encode(GBK(\"比奇省\"))` 一致"
        );
    }

    /// 红检：`area_state` 的位映射反了（`|1`↔`|2`）⇒ 本用例必红。
    #[test]
    fn area_state_bits_are_fight1_safe2() {
        let both = parse_section_line("[X 战场] FIGHT SAFE DAY").unwrap().flag;
        assert_eq!(area_state(&both), 1 | 2, "FightZone|1、SafeArea|2");
        let only_safe = parse_section_line("[Y 安全区] SAFE").unwrap().flag;
        assert_eq!(area_state(&only_safe), 2, "SafeArea 只置 bit1");
        let only_fight = parse_section_line("[Z 战斗] FIGHT").unwrap().flag;
        assert_eq!(area_state(&only_fight), 1, "FightZone 只置 bit0");
    }

    /// 红检：`music_id` 的 `!music ⇒ -1` 回落被拿掉（恒用 `music_id`）⇒ 本用例必红。
    #[test]
    fn music_id_falls_back_to_minus_one() {
        let (no_music, _) = flag_day();
        assert!(!no_music.music);
        assert_eq!(music_id(&no_music), -1);
        let with_music = parse_section_line("[M 音乐] MUSIC(7)").unwrap().flag;
        assert!(with_music.music);
        assert_eq!(music_id(&with_music), 7);
    }

    /// 帧 11029/5008 的 **`SoftVersionDateEx == 0`** 门（`Base.cs:930/943`）；1106 无门；811 由 `Job` 选模板。
    #[test]
    fn soft_version_gate_and_config_frames() {
        let conf = GameSvrConf {
            game_gold_name: "元宝".to_string(),
            game_point_name: "游戏点".to_string(),
            // **G1**：门槛 0 = 「无版本要求」部署（`wx < 0` 恒假 ⇒ 版本门静默）——本测的
            // 主角是 `SoftVersionDateEx == 0` 的 11029/5008 关门面；门槛缺省 20020522 时
            // version-0 客户端会先被 G1 踢出（截断），本测前提不可达。
            soft_version_date: 0,
            ..GameSvrConf::from_bytes(b"[Server]\nGatePort=5000\n")
        };
        let rec_bonus = rec_naked();
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: Some(&conf),
            bonus_abil: Some(&rec_bonus),
            soft_version_date: 0, // 门关
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: None,
            ability: None,
            ..WorldFrameInputs::default()
        };
        let mut base = EnterWorldInputs {
            actor_id: 7,
            ..EnterWorldInputs::default()
        };
        let warns = apply(&mut base, &wx);
        assert_eq!(
            warns.len(),
            2,
            "只该有「50/41/213 无输入」+「52/752 无输入」：{warns:?}"
        );
        assert!(warns[0].contains("50/41/213"), "{warns:?}");
        assert!(base.client_conf.is_none(), "门关 ⇒ 11029 不发");
        assert!(base.game_gold_name.is_none(), "门关 ⇒ 5008 不发");
        assert_eq!(base.version_fail, Some((0, 0)), "1106 无门，CRC 恒 0");
        assert_eq!(idents(&base.frames()), vec![658, 1106, 811], "门关序列");

        // 门开 ⇒ 11029/5008 出现，且序为金标准的相对序（11029 在 5008 前、5008 在 1106 前）。
        let wx_open = WorldFrameInputs {
            soft_version_date: 120_020_522,
            ..wx
        };
        let mut base2 = EnterWorldInputs {
            actor_id: 7,
            ..EnterWorldInputs::default()
        };
        let warns2 = apply(&mut base2, &wx_open);
        assert_eq!(
            warns2.len(),
            2,
            "只该有「50/41/213 无输入」+「52/752 无输入」两条：{warns2:?}"
        );
        let frames = base2.frames();
        assert_eq!(
            idents(&frames),
            vec![658, 11029, 5008, 1106, 811],
            "门开序列"
        );
        let f5008 = frames
            .iter()
            .find(|b| CommandMessage::from_bytes(b).unwrap().ident == 5008)
            .expect("5008");
        assert_eq!(
            edcode::decode(&f5008[12..]),
            gbk("元宝\r游戏点"),
            "5008 尾 = 金币名 + '\\r' + 游戏点名"
        );
    }

    /// 红检：把 `game_gold_msg` 的 `'\r'` 改成 `'\n'` ⇒ 本用例必红。
    #[test]
    fn gold_msg_uses_carriage_return() {
        let conf = GameSvrConf {
            game_gold_name: "元宝".to_string(),
            game_point_name: "成长".to_string(),
            ..GameSvrConf::from_bytes(b"[Server]\nGatePort=5000\n")
        };
        assert_eq!(game_gold_msg(&conf), gbk("元宝\r成长"));
        assert!(game_gold_msg(&conf).contains(&0x0D), "分隔符必须是 0x0D");
        assert!(!game_gold_msg(&conf).contains(&0x0A));
    }

    /// 帧 811 按 `Job` 取模板：0 战士 / 1 法师 / 2 道士；越界/缺输入 ⇒ `None`（不猜）。
    ///
    /// 本用例钉**模板选路**，显式走 oracle 布局臂（`false`）；两臂布局由
    /// [`adjust_bonus_layout_arms_split_hit_speed`] 覆盖。
    #[test]
    fn adjust_bonus_selects_template_by_job() {
        let conf = GameSvrConf::from_bytes(b"[Server]\nGatePort=5000\n");
        let rec = NakedAbility {
            dc: 111,
            ..rec_naked()
        };
        let warr = adjust_bonus_parts_with_layout(&conf, 0, Some(&rec), false).expect("战士");
        assert_eq!(
            warr.0,
            conf.bonus_abil_warr.to_bytes(),
            "A = BonusAbilofWarr（oracle 布局臂）"
        );
        assert_eq!(warr.1, conf_naked(&rec).to_bytes(), "B = 角色 BonusAbil");
        assert_eq!(
            warr.2,
            conf.naked_abil_warr.to_bytes(),
            "C = NakedAbilofWarr"
        );
        let wiz = adjust_bonus_parts_with_layout(&conf, 1, Some(&rec), false).expect("法师");
        assert_eq!(wiz.0, conf.bonus_abil_wizard.to_bytes());
        assert_ne!(warr.0, wiz.0, "不同职业的 A 段模板不同");
        let tao = adjust_bonus_parts_with_layout(&conf, 2, Some(&rec), false).expect("道士");
        assert_eq!(tao.0, conf.bonus_abil_taos.to_bytes());
        assert!(
            adjust_bonus_parts_with_layout(&conf, 9, Some(&rec), false).is_none(),
            "越界 Job ⇒ 不猜"
        );
        assert!(
            adjust_bonus_parts_with_layout(&conf, 0, None, false).is_none(),
            "缺 BonusAbil ⇒ 不猜"
        );
    }

    /// **811 两臂布局（D-9 家族第 5 帧）**：默认（客户端 10×Word）与 `MIR2_CLIENT_ABILITY_LAYOUT=0`
    /// （oracle MemoryPack）**逐字节**不同，且 B 段 Hit/Speed 非零时同样分叉。
    ///
    /// 牙：①把 `adjust_bonus_parts_with_layout` 改回永远 `to_bytes()` ⇒ 客户端臂红；
    /// ②把 `client_layout` 解释读反 ⇒ 两臂都红；③把 `to_client_bytes` 的 Speed 写成 u8 ⇒ 客户端臂红。
    #[test]
    fn adjust_bonus_layout_arms_split_hit_speed() {
        let conf = GameSvrConf::from_bytes(b"[Server]\nGatePort=5000\n");
        let rec = NakedAbility {
            dc: 111,
            hit: 20,
            speed: 35,
            ..rec_naked()
        };
        let client = adjust_bonus_parts_with_layout(&conf, 0, Some(&rec), true).expect("战士");
        let oracle = adjust_bonus_parts_with_layout(&conf, 0, Some(&rec), false).expect("战士");
        assert_eq!(client.0, conf.bonus_abil_warr.to_client_bytes());
        assert_eq!(client.1, conf_naked(&rec).to_client_bytes());
        assert_eq!(client.2, conf.naked_abil_warr.to_client_bytes());
        assert_eq!(oracle.0, conf.bonus_abil_warr.to_bytes());
        assert_eq!(oracle.1, conf_naked(&rec).to_bytes());
        assert_eq!(oracle.2, conf.naked_abil_warr.to_bytes());
        // A 段带出的 Hit/Speed 非零 ⇒ 14..19 必不同（前 14 字节同形）。
        assert_eq!(client.0[..14], oracle.0[..14]);
        assert_ne!(client.0[14..], oracle.0[14..], "A 段 Hit/Speed 分叉");
        // B 段（角色 BonusAbil）同样按各自布局分叉，不是只有模板段分叉。
        assert_ne!(client.1[14..], oracle.1[14..], "B 段 Hit/Speed 分叉");
        // 客户端臂的 Hit/Speed 就是 10×Word 读法。
        let words = |b: &[u8]| -> Vec<u16> {
            (0..b.len() / 2)
                .map(|i| u16::from_le_bytes([b[2 * i], b[2 * i + 1]]))
                .collect()
        };
        let cw = words(&client.0);
        assert_eq!((cw[7], cw[8]), (20, 35), "客户端读到 Hit=20 Speed=35");
        let ow = words(&oracle.0);
        assert_eq!(
            (ow[7], ow[8]),
            (0x2314, 0),
            "oracle 串按 Word 读即 8980/0（负例）"
        );
    }

    /// **生产路径端到端**：真全字段 oracle 记录（`player_data_full_oracle.txt` 的 `stage6`）+
    /// 真 `[0 比奇省] DAY` flag + 默认配置层 ⇒ `apply` + `frames()` 应产出金标准**相对序**的
    /// `658, 51, 11029, 766, 54, 5008, 1106`（缺 50/41/213/42/52/752/46/10 的输入；
    /// 该 oracle 记录的 `Job=3` 不在 `{0,1,2}` ⇒ 811 按登记跳过）。
    #[test]
    fn production_path_emits_world_and_config_frames_for_real_record() {
        let txt = include_str!("../tests/fixtures/player_data_full_oracle.txt");
        let hex = txt
            .lines()
            .find_map(|l| l.strip_prefix("stage6="))
            .expect("stage6 fixture");
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let rec = crate::record::parse_player_data(&bytes).expect("全字段 oracle 记录");
        assert_eq!(rec.data.job, 3, "fixture 的 Job=3（不在 {{0,1,2}}）");

        let (flag, desc) = flag_day();
        let conf = GameSvrConf::from_bytes(b"[Server]\nGatePort=5000\n");
        let mut base = EnterWorldInputs {
            actor_id: 0x7C30_3998,
            cur_x: u16::try_from(rec.data.cur_x).unwrap_or(0),
            cur_y: u16::try_from(rec.data.cur_y).unwrap_or(0),
            dir: rec.data.dir,
            notice: Vec::new(),
            map_file_name: Some(rec.data.cur_map.clone().unwrap_or_default().into_bytes()),
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: Some(&flag),
            map_desc: Some(&desc),
            conf: Some(&conf),
            bonus_abil: rec.data.bonus_abil.as_ref(),
            soft_version_date: 120_020_522,
            game_gold: rec.data.game_gold,
            game_point: rec.data.game_point,
            job: rec.data.job,
            bonus_point: rec.data.bonus_point,
            game_time: None,
            strings: None,
            show_name: None,
            logon: None,
            ability: None,
            ..WorldFrameInputs::default()
        };
        let warns = apply(&mut base, &wx);
        assert_eq!(
            warns.len(),
            3,
            "811 跳过 + 50/41/213 无输入 + 52/752 无输入：{warns:?}"
        );
        assert!(warns.iter().any(|w| w.contains("811")), "{warns:?}");
        let frames = base.frames();
        assert_eq!(
            idents(&frames),
            vec![658, 51, 11029, 766, 54, 5008, 1106],
            "金标准相对序（子序列）"
        );
        // 766 的 n8 来自真 flag；54 的尾 = 真 MapDesc。
        let f766 = &frames[3];
        assert_eq!(CommandMessage::from_bytes(f766).unwrap().recog, 0);
        let f54 = &frames[4];
        let cm54 = CommandMessage::from_bytes(f54).unwrap();
        assert_eq!(cm54.recog, -1);
        assert_eq!(edcode::decode(&f54[12..]), gbk("比奇省"));
        // 5008 的尾 = 金币名（真 `Server.conf` 默认值）。
        let f5008 = &frames[5];
        assert_eq!(edcode::decode(&f5008[12..]), gbk("元宝\r游戏点"));
        // 1106 无尾 + `<<<<<<`。
        let f1106 = &frames[6];
        assert_eq!(&f1106[12..], b"<<<<<<");
    }

    /// 红检：`apply` 的 `soft_version_date == 0` 门或 flag/conf 装配被改坏 ⇒ 上面两个用例必红。
    /// `DayBright()`：`DAY` ⇒ 0、darkness ⇒ 1、否则依赖 `GameTime`（`None` 仅测试/缺省路径 ⇒ WRN；生产已接线 `lib.rs:44332`/`lib.rs:30265`）。
    #[test]
    fn day_bright_matches_oracle() {
        let (day, _) = flag_day();
        assert_eq!(day_bright(&day, None), Some(0), "DAY ⇒ 0，与 GameTime 无关");
        let dark = parse_section_line("[D 暗] DARK").unwrap().flag;
        assert_eq!(day_bright(&dark, None), Some(1));
        let neutral = parse_section_line("[N 中立] NORANDOMMOVE").unwrap().flag;
        assert!(!neutral.day_light && !neutral.bo_darkness);
        assert_eq!(
            day_bright(&neutral, None),
            None,
            "无 DAY/darkness 且无 GameTime ⇒ 不猜"
        );
        assert_eq!(day_bright(&neutral, Some(1)), Some(0));
        assert_eq!(day_bright(&neutral, Some(3)), Some(1));
        assert_eq!(day_bright(&neutral, Some(2)), Some(2));

        // 有 flag 但 DayBright 依赖 GameTime ⇒ WRN（不静默），且沿用调用方占位值。
        let mut base = EnterWorldInputs {
            day_bright: 7,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: Some(&neutral),
            map_desc: None,
            conf: None,
            bonus_abil: None,
            soft_version_date: 0,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: None,
            ability: None,
            ..WorldFrameInputs::default()
        };
        let warns = apply(&mut base, &wx);
        assert_eq!(
            warns.len(),
            4,
            "DayBright + 未加载 conf + 50/41/213 无输入 + 52/752 无输入：{warns:?}"
        );
        assert_eq!(base.day_bright, 7, "不猜 ⇒ 沿用调用方给的占位值");
        assert_eq!(base.area_state, Some(0));
    }

    /// `SystemProcessor.GetGameTime()`（`SystemProcessor.cs:98-134`）的小时→`GameTime` 映射逐值钉死。
    ///
    /// 红检：把 `11 | 20 | 23 => 2` 改成 `=> 1` ⇒ 本用例必红。
    #[test]
    fn game_time_from_hour_matches_oracle_switch() {
        for h in [5u32, 6, 7, 8, 9, 10, 16, 17, 18, 19, 21] {
            assert_eq!(game_time_from_hour(h), 1, "白天: {h}");
        }
        for h in [11u32, 20, 23] {
            assert_eq!(game_time_from_hour(h), 2, "日落: {h}");
        }
        for h in [4u32, 15] {
            assert_eq!(game_time_from_hour(h), 0, "日出: {h}");
        }
        for h in [0u32, 1, 2, 3, 12, 13, 14, 22] {
            assert_eq!(game_time_from_hour(h), 3, "夜晚: {h}");
        }
        assert!(game_time_now() <= 3, "真实时钟必须落在 0..=3");
    }

    /// 现网 `String.conf`（`RankLevelName=%s\` / `HumanShowName=%chrname\%guildname\%dearname`）加上
    /// `Server.conf ShowRankLevelName=1`：`GetShowName()` 的 `%s` **不是 .NET 占位符**（照搬 oracle
    /// 的 `string.Format` 语义）⇒ 结果为字面量；与金标准 #7（seq 21）线缆逐字节相等。
    ///
    /// 红检：`PLAY_NAME_COLOR` 255→0、或 `show_name` 的替换串被改 ⇒ 本用例必红。
    #[test]
    fn show_name_matches_deployed_config_and_golden_42() {
        let strings = crate::strings::parse(
            b"[String]\nRankLevelName=%s\\\nHumanShowName=%chrname\\%guildname\\%dearname\n",
        );
        let sn = ShowNameInputs {
            chr_name: "bot",
            re_level: 0,
            job: 0,
            sex: 0,
            dear_name: "",
            master_name: "",
            is_master: false,
            show_rank_level_name: true,
        };
        let expected = r"%s\\\";
        assert_eq!(show_name(&strings, &sn), expected);
        assert_eq!(
            PLAY_NAME_COLOR, 255,
            "BaseObject.NameColor 默认值（BaseObject.cs:385）"
        );
        let body = game_svr::smframe::sm_username(
            0x7C30_3998,
            PLAY_NAME_COLOR,
            &gbk(&show_name(&strings, &sn)),
        );
        assert_eq!(
            game_svr::smframe::client_frame(&body),
            hex("2348615861705e685d5364685f6464686b5d736c7778783c21"),
            "金标准 #7 的 `42 SM_USERNAME`（seq 21）逐字节"
        );
    }

    /// 白名单 D-* 部署开关的取值映射（纯函数面，不碰进程环境）：未设 / 空串 / 其它值 = 现状；
    /// **恰等于** `delphi` 才启用（大小写敏感、不 trim）。
    #[test]
    fn name_template_format_switch_value_mapping() {
        use NameTemplateFormat::{Delphi, DotNet};
        assert_eq!(NameTemplateFormat::from_env_value(None), DotNet, "未设");
        assert_eq!(NameTemplateFormat::from_env_value(Some("")), DotNet, "空串");
        assert_eq!(
            NameTemplateFormat::from_env_value(Some("delphi")),
            Delphi,
            "恰等于 delphi ⇒ 启用"
        );
        for other in [
            "DELPHI",
            "Delphi",
            " delphi",
            "delphi ",
            "delphi\u{0}",
            "dotnet",
            "1",
            "true",
        ] {
            assert_eq!(
                NameTemplateFormat::from_env_value(Some(other)),
                DotNet,
                "其它值 {other:?} ⇒ 现状"
            );
        }
        // 默认即现状：`parse` / `defaults` 不带模式 ⇒ .NET 语义（默认行为逐字节不变的前提）。
        assert_eq!(NameTemplateFormat::default(), DotNet);
        assert_eq!(
            crate::strings::parse(b"[String]\nRankLevelName=%s\\\n").name_template_format(),
            DotNet,
            "parse 缺省 = 现状"
        );
        assert_eq!(
            crate::strings::StringConf::defaults().name_template_format(),
            DotNet,
            "defaults 缺省 = 现状"
        );
    }

    /// 现网五模板（`String.conf:228-233` 的原文）+ 给定 `HumanShowName`，按 `format` 选占位符语义。
    fn deployed_name_templates(format: NameTemplateFormat, human_show_name: &str) -> StringConf {
        name_templates(
            format,
            &[
                ("RankLevelName", r"%s\"),
                ("ManDearName", "[%s 的丈夫]"),
                ("WoManDearName", "[%s 的妻子]"),
                ("MasterName", "%s的师父"),
                ("NoMasterName", "%s的徒弟"),
            ],
            human_show_name,
        )
    }

    /// 用给定五模板（`HumanShowName=%chrname`，结果即被测模板的格式化输出）建配置。
    fn name_templates(
        format: NameTemplateFormat,
        templates: &[(&str, &str)],
        human_show_name: &str,
    ) -> StringConf {
        let mut text = String::from("[String]\n");
        for (key, value) in templates {
            text.push_str(key);
            text.push('=');
            text.push_str(value);
            text.push('\n');
        }
        text.push_str("HumanShowName=");
        text.push_str(human_show_name);
        text.push('\n');
        crate::strings::parse(&gbk(&text)).with_name_template_format(format)
    }

    /// 无亲爱的 / 无师徒的 `"bot"`（`ShowRankLevelName=1`）。
    fn bot_show_name_inputs() -> ShowNameInputs<'static> {
        ShowNameInputs {
            chr_name: "bot",
            re_level: 0,
            job: 0,
            sex: 0,
            dear_name: "",
            master_name: "",
            is_master: false,
            show_rank_level_name: true,
        }
    }

    /// **T2 + T3（白名单 D-*）**：现网五模板 + `ShowRankLevelName=1` 下，`delphi` 模式的
    /// `show_name` == 按 **Delphi 语义手写**的期望串（`format(模板, [名字])`：首个 `%s` 替换为
    /// 名字——`ObjBase.pas` 的 `GetShowName`）；**同一用例断言两种模式**——默认模式仍是字面量
    /// `%s`（开关就是被判定的维度）。期望串是字面量，**不取自被测函数的输出**。
    ///
    /// 红检：把 `show_name` 里的模式分派写死成 `dotnet_format_1` ⇒ `delphi` 各断言必红；
    /// 写死成 `delphi_format_1` ⇒ 默认模式各断言必红。
    #[test]
    fn show_name_delphi_mode_matches_original_server_semantics() {
        const DEPLOYED_HUMAN: &str = r"%chrname\%guildname\%dearname";
        const WITH_MASTER_HUMAN: &str = "%chrname|%dearname|%mastername";
        let delphi = deployed_name_templates(NameTemplateFormat::Delphi, DEPLOYED_HUMAN);
        let dotnet = deployed_name_templates(NameTemplateFormat::DotNet, DEPLOYED_HUMAN);
        let bot = bot_show_name_inputs();

        // ① `RankLevelName=%s\`：`format('%s\', ['bot'])` = `bot\`，拼 `HumanShowName` ⇒ `bot\` + `\`。
        assert_eq!(show_name(&delphi, &bot), r"bot\\\", "delphi：头顶显示真名");
        assert_eq!(
            show_name(&dotnet, &bot),
            r"%s\\\",
            "默认：字面量 %s（T1 同值）"
        );

        // ② `ManDearName=[%s 的丈夫]`（`sex=0`）：`format('[%s 的丈夫]', ['娘子'])` = `[娘子 的丈夫]`。
        let husband = ShowNameInputs {
            dear_name: "娘子",
            ..bot
        };
        assert_eq!(show_name(&delphi, &husband), r"bot\\\[娘子 的丈夫]");
        assert_eq!(show_name(&dotnet, &husband), r"%s\\\[%s 的丈夫]");

        // ③ `WoManDearName=[%s 的妻子]`（`sex=1`）：`format('[%s 的妻子]', ['夫君'])` = `[夫君 的妻子]`。
        let wife = ShowNameInputs {
            sex: 1,
            dear_name: "夫君",
            ..bot
        };
        assert_eq!(show_name(&delphi, &wife), r"bot\\\[夫君 的妻子]");
        assert_eq!(show_name(&dotnet, &wife), r"%s\\\[%s 的妻子]");

        // ④/⑤ 师徒两模板（`HumanShowName` 带 `%mastername` 才进结果）。
        let delphi_m = deployed_name_templates(NameTemplateFormat::Delphi, WITH_MASTER_HUMAN);
        let dotnet_m = deployed_name_templates(NameTemplateFormat::DotNet, WITH_MASTER_HUMAN);
        // `NoMasterName=%s的徒弟`（`is_master=false`）：`format('%s的徒弟', ['师父甲'])` = `师父甲的徒弟`；
        // `HumanShowName=%chrname|%dearname|%mastername` 三段两条竖线，亲爱的为空 ⇒ 中间是空段。
        let apprentice = ShowNameInputs {
            master_name: "师父甲",
            is_master: false,
            ..bot
        };
        assert_eq!(show_name(&delphi_m, &apprentice), r"bot\||师父甲的徒弟");
        assert_eq!(show_name(&dotnet_m, &apprentice), r"%s\||%s的徒弟");
        // `MasterName=%s的师父`（`is_master=true`）：`format('%s的师父', ['徒弟乙'])` = `徒弟乙的师父`。
        let master = ShowNameInputs {
            master_name: "徒弟乙",
            is_master: true,
            ..bot
        };
        assert_eq!(show_name(&delphi_m, &master), r"bot\||徒弟乙的师父");
        assert_eq!(show_name(&dotnet_m, &master), r"%s\||%s的师父");
    }

    /// **T2 帧面**：`delphi` 模式下帧 42 `SM_USERNAME` 的线缆体与玩家 `SM_TURN` 的名尾随真名变化。
    /// 期望帧由**独立写出的名字字面量**（`bot\`）直接喂给帧构造器得到，不经过 `show_name`；
    /// 同一用例对照默认模式（名尾是字面量 `%s\` 的编码）。
    #[test]
    fn delphi_mode_name_flows_into_sm_username_and_turn_name_tail() {
        const DEPLOYED_HUMAN: &str = r"%chrname\%guildname\%dearname";
        let sn = bot_show_name_inputs();
        let delphi_name = show_name(
            &deployed_name_templates(NameTemplateFormat::Delphi, DEPLOYED_HUMAN),
            &sn,
        );
        let dotnet_name = show_name(
            &deployed_name_templates(NameTemplateFormat::DotNet, DEPLOYED_HUMAN),
            &sn,
        );
        // 独立写出的期望名（Delphi 语义手推：`format('%s\', ['bot'])` 拼上 `HumanShowName` 的 `\`）。
        let want_delphi = gbk(r"bot\\\");
        let want_dotnet = gbk(r"%s\\\");
        assert_eq!(gbk(&delphi_name), want_delphi);
        assert_eq!(gbk(&dotnet_name), want_dotnet);

        // 帧 42：线缆体 = `sm_username(ActorId, PLAY_NAME_COLOR, GBK(展示名))`。
        assert_eq!(
            game_svr::smframe::sm_username(0x7C30_3998, PLAY_NAME_COLOR, &gbk(&delphi_name)),
            game_svr::smframe::sm_username(0x7C30_3998, PLAY_NAME_COLOR, &want_delphi),
            "帧 42 线缆体 = 真名的 GBK 字节"
        );

        // 玩家 `SM_TURN` 名尾：展示表的 `show_name` 与登录同源，`turn_pair` 拼 `ShowName/Color`。
        let display =
            |name: &[u8]| crate::downlink::ActorDisplay::new(4, 0, 230, 0, 0, 255, name.to_vec());
        let want_turn = |name: &[u8]| {
            let mut tail = name.to_vec();
            tail.push(b'/');
            tail.extend_from_slice(b"255");
            game_svr::smframe::sm_turn(
                1001,
                330,
                331,
                4,
                0,
                &crate::downlink::char_desc(230, 0),
                &tail,
            )
        };
        let delphi_turn =
            &crate::downlink::turn_pair(1001, 330, 331, &display(&gbk(&delphi_name)))[0];
        let dotnet_turn =
            &crate::downlink::turn_pair(1001, 330, 331, &display(&gbk(&dotnet_name)))[0];
        assert_eq!(delphi_turn, &want_turn(&want_delphi), "SM_TURN 名尾 = 真名");
        assert_eq!(
            dotnet_turn,
            &want_turn(&want_dotnet),
            "默认模式名尾 = 字面量 %s\\"
        );
        assert_ne!(delphi_turn, dotnet_turn, "两种模式的线缆字节必须不同");
    }

    /// **T4**：`delphi` 模式下的异常模板 ⇒ 显示名**空串**（原版 `GetShowName` 的 `except` 分支
    /// 同效）。**五模板同一规则**：每个异常模板逐个放到五个位置（转生等级名 / 丈夫 / 妻子 /
    /// 师父 / 徒弟），其余模板正常、对应分支激活，结果恒为空串。
    #[test]
    fn show_name_delphi_mode_abnormal_templates_yield_empty_name() {
        const ABNORMAL: [&str; 21] = [
            // 整数/浮点/指针转换符配字符串实参 ⇒ 类型错。
            "%d", "%u", "%x", "%X", "%e", "%f", "%g", "%n", "%m", "%p",
            // 转换符大小写敏感：大写不是合法转换符。
            "%S", "%D",
            // 宽度取自实参（Delphi 侧读变体整数槽=未定义行为 ⇒ 不复刻，按异常分支）。
            "%*s", // 实参索引越界（只有一个实参）。
            "%1:s", "%2:s", // 第二个需要实参的说明符 ⇒ 实参越界。
            "%s%s", "%s %s", "%s%d", // 说明符残缺 / 数字越界。
            "%", "%-", "%5",
        ];
        const NORMAL: [(&str, &str); 5] = [
            ("RankLevelName", r"%s\"),
            ("ManDearName", "[%s 的丈夫]"),
            ("WoManDearName", "[%s 的妻子]"),
            ("MasterName", "%s的师父"),
            ("NoMasterName", "%s的徒弟"),
        ];
        // 五个位置各自的激活输入：(模板下标, 输入)。
        let bot = bot_show_name_inputs();
        let activations: [(usize, ShowNameInputs<'_>); 5] = [
            (0, bot),
            (
                1,
                ShowNameInputs {
                    dear_name: "娘子",
                    ..bot
                },
            ),
            (
                2,
                ShowNameInputs {
                    sex: 1,
                    dear_name: "夫君",
                    ..bot
                },
            ),
            (
                3,
                ShowNameInputs {
                    master_name: "徒弟乙",
                    is_master: true,
                    ..bot
                },
            ),
            (
                4,
                ShowNameInputs {
                    master_name: "师父甲",
                    ..bot
                },
            ),
        ];
        for (slot, inputs) in activations {
            for bad in ABNORMAL {
                let mut templates = NORMAL;
                templates[slot].1 = bad;
                let cfg = name_templates(
                    NameTemplateFormat::Delphi,
                    &templates,
                    "%chrname|%dearname|%mastername",
                );
                assert_eq!(
                    show_name(&cfg, &inputs),
                    "",
                    "异常模板 {bad:?} 放在 {} ⇒ 显示名空串",
                    NORMAL[slot].0
                );
            }
        }
        // 数字 > 9999（`FormatBuf` 的 `ConversionError`）与「%.」后无转换符同理。
        for bad in ["%10000s", "%.10000s", "%.", "%10000:s"] {
            let cfg = name_templates(
                NameTemplateFormat::Delphi,
                &[("RankLevelName", bad)],
                "%chrname",
            );
            assert_eq!(show_name(&cfg, &bot), "", "异常模板 {bad:?} ⇒ 显示名空串");
        }
    }

    /// Delphi `Format` 对单个字符串实参的**合法**边界（白名单 D-* 的边界语义）：`%%` 是字面 `%`；
    /// `{` `}` 不是占位符；宽度/精度/左对齐/索引 0 生效；没有说明符的模板原样返回。同一批模板
    /// 对照默认模式（`.NET string.Format` 语义），钉住「两种语义的差」。
    #[test]
    fn delphi_mode_format_boundaries_and_dotnet_contrast() {
        let bot = bot_show_name_inputs();
        // (模板, delphi 期望, dotnet 期望)——期望按各自语义手写：
        // delphi = `Format(模板, ['bot'])`；dotnet = `string.Format(模板, "bot")`（`%` 无特殊含义）。
        let cases: [(&str, &str, &str); 11] = [
            // `%%` ⇒ 字面 `%`；.NET 语义下 `%` 无特殊含义 ⇒ 模板原样。
            ("%%%s", "%bot", "%%%s"),
            ("%%%s%%", "%bot%", "%%%s%%"),
            // 花括号：Delphi 原样；.NET `{0}` 替换、`{{` 转义成 `{`，其后 `%s` 仍是字面量。
            ("{0}%s", "{0}bot", "bot%s"),
            ("{%s", "{bot", ""),
            ("%s}", "bot}", ""),
            ("{{%s", "{{bot", "{%s"),
            // 宽度：默认右对齐（左侧补空格），`-` 左对齐。
            ("<%6s>", "<   bot>", "<%6s>"),
            ("[%-6s]", "[bot   ]", "[%-6s]"),
            // 精度：截到前 N 个字符；`%.0s` ⇒ 空串；`%.` 后无数字 ⇒ 精度 0。
            ("[%.2s]", "[bo]", "[%.2s]"),
            ("(%5.2s)", "(   bo)", "(%5.2s)"),
            ("x%.0s", "x", "x%.0s"),
        ];
        for (tpl, want_delphi, want_dotnet) in cases {
            let d = name_templates(
                NameTemplateFormat::Delphi,
                &[("RankLevelName", tpl)],
                "%chrname",
            );
            let n = name_templates(
                NameTemplateFormat::DotNet,
                &[("RankLevelName", tpl)],
                "%chrname",
            );
            assert_eq!(show_name(&d, &bot), want_delphi, "delphi 模板 {tpl:?}");
            assert_eq!(show_name(&n, &bot), want_dotnet, "默认模式模板 {tpl:?}");
        }
        // 索引 0 合法；索引 0 消费后不能再要实参。
        let zero = name_templates(
            NameTemplateFormat::Delphi,
            &[("RankLevelName", "%0:s!")],
            "%chrname",
        );
        assert_eq!(show_name(&zero, &bot), "bot!");
        // 没有说明符的模板原样返回（实参未被消费不报错）。
        let plain = name_templates(
            NameTemplateFormat::Delphi,
            &[("RankLevelName", "plain")],
            "%chrname",
        );
        assert_eq!(show_name(&plain, &bot), "plain");
        // `ShowRankLevelName=false` 的两条非 Format 支（转生名 `%chrname` 替换 / 直接用 `ChrName`）
        // 两种模式同值——本卡只改五模板的占位符语义。
        let d = deployed_name_templates(NameTemplateFormat::Delphi, "%chrname");
        let n = deployed_name_templates(NameTemplateFormat::DotNet, "%chrname");
        let no_rank = ShowNameInputs {
            show_rank_level_name: false,
            ..bot
        };
        assert_eq!(show_name(&d, &no_rank), "bot");
        assert_eq!(show_name(&d, &no_rank), show_name(&n, &no_rank));
        let reborn = ShowNameInputs {
            show_rank_level_name: false,
            re_level: 1,
            ..bot
        };
        assert_eq!(show_name(&d, &reborn), show_name(&n, &reborn));
        // 默认（源码缺省）模板 `{0}\平民` 在 delphi 模式下**不含 `%s`** ⇒ 不替换（Delphi 同）。
        let d_default = crate::strings::StringConf::defaults()
            .with_name_template_format(NameTemplateFormat::Delphi);
        assert_eq!(
            show_name(&d_default, &bot),
            r"{0}\平民\\\",
            "缺省模板无 %s ⇒ delphi 原样"
        );
    }

    /// `.NET string.Format(fmt, arg)` 的两个形态：`{0}` 替换（源码缺省模板）与无花括号原样（现网）。
    #[test]
    fn rank_level_name_follows_dotnet_string_format() {
        let c = crate::strings::parse(b"[String]\n");
        let sn = ShowNameInputs {
            chr_name: "英雄",
            re_level: 0,
            job: 0,
            sex: 0,
            dear_name: "",
            master_name: "",
            is_master: false,
            show_rank_level_name: true,
        };
        // 缺省 `RankLevelName={0}\平民`、`HumanShowName=%chrname\%guildname\%dearname\%mastername`。
        assert_eq!(show_name(&c, &sn), r"英雄\平民\\\");
        // `ShowRankLevelName=false` 且未转生 ⇒ 直接用 `ChrName`。
        let plain = ShowNameInputs {
            show_rank_level_name: false,
            ..sn
        };
        assert_eq!(show_name(&c, &plain), r"英雄\\\");
    }

    /// 帧 42/46 进生产路径：`game_time=Some(1)` + `[0 比奇省] DAY` ⇒ `day_changing=(1,0)`，
    /// `username=(ActorId, 255, GBK(name))`；`frames()` 里 42 在 766 前、46 在 54 后（金标准相对序）。
    #[test]
    fn username_and_daychanging_are_wired_in_order() {
        let (flag, desc) = flag_day();
        let strings = crate::strings::StringConf::defaults();
        let sn = ShowNameInputs {
            chr_name: "bot",
            re_level: 0,
            job: 0,
            sex: 0,
            dear_name: "",
            master_name: "",
            is_master: false,
            show_rank_level_name: false,
        };
        let mut base = EnterWorldInputs {
            actor_id: 7,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: Some(&flag),
            map_desc: Some(&desc),
            conf: None,
            bonus_abil: None,
            soft_version_date: 0,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: Some(1),
            strings: Some(&strings),
            show_name: Some(sn),
            logon: None,
            ability: None,
            ..WorldFrameInputs::default()
        };
        let warns = apply(&mut base, &wx);
        assert_eq!(
            warns.len(),
            3,
            "只该有「未加载 conf」+「50/41/213 无输入」+「52/752 无输入」三条：{warns:?}"
        );
        assert_eq!(
            base.day_changing,
            Some((1, 0)),
            "Bright=1；DAY ⇒ DayBright=0"
        );
        assert_eq!(base.username, Some((7, 255, gbk(r"bot\\\"))));
        assert_eq!(
            idents(&base.frames()),
            // 654 之后：`RefShowName` 的第二条 42（165）先于 `StartChangeAttackModeHelp`
            // 的 100（252）；本 fixture 无 logon ⇒ 攻击模式槽不占位、`TestServer/PayMent`
            // 缺省 false ⇒ 第 3/4 条 100 不入队。
            vec![658, 42, 766, 54, 46, 42, 100],
            "42 在 766 前、46 在 54 后；第二 42 在 100 前（金标准相对序）"
        );
    }

    /// **帧 50/41/213 同组接线**（`PlayObject.SendLogon()`，`PlayObject.cs:1128-1147`）：
    /// `logon: Some(..)` ⇒ 三条按金标准相对序产出，且字段序/位序逐字节钉死。
    ///
    /// 红检：把 `human_feature(dress, weapon, gender, hair)` 的 `dress`/`weapon` 两参对调 ⇒
    /// 本用例必红（`0x0705_0B00` → `0x030B_0500`）；把 `MakeWord(1, 0)` 改 `MakeWord(0, 1)`
    /// ⇒ `Tag1` 处必红。
    #[test]
    fn logon_group_is_wired_in_order_and_byte_exact() {
        let logon = LogonInputs {
            feature: FeatureInputs {
                dress_shape: Some(3),
                weapon_shape: Some(5),
                gender: 1,
                hair: 2,
                // **T-277 / A4 负例**：刻意构造**非零** horse 输入；独立帧契约下仍必须
                // 得到 feature_ex=0x0400。若实现退回读取 on_horse/horse_type，本用例必红。
                on_horse: true,
                horse_type: 9,
                dress_eff_type: 4,
            },
            char_status: 0x1122_3344,
            allow_group: true,
            attack_mode: 2,
        };
        // 逐值手算（oracle `GetFeature`/`GetFeatureEx`）：
        //   nDress  = (byte)(3*2) + 1 = 7
        //   nWeapon = 1 + (byte)(5*2) = 11
        //   nHair   = (byte)(2*2 + 1) = 5
        //   feature = MakeHumanFeature(0, 7, 11, 5) = MakeLong(MakeWord(0,11), MakeWord(5,7))
        //           = 0x0B00 | (0x0705 << 16) = 0x0705_0B00
        //   featureEx = MakeWord(0, 4) = 0x0400（T-277：即使 on_horse=true/horse_type=9，
        //                horse 低字节仍冻结 0；非零输入是本用例的回归牙）
        //   Tag1   = MakeLong(MakeWord(1,0), featureEx) = 0x0001 | (0x0400 << 16) = 0x0400_0001
        let mut base = EnterWorldInputs {
            actor_id: 7,
            cur_x: 10,
            cur_y: 20,
            dir: 2,
            // 金标准角色无光源（`Light=0`）⇒ 不触发 `RecalcAbilitys` 的额外 `RM_CHANGELIGHT`。
            light: 0,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: None,
            bonus_abil: None,
            soft_version_date: 0,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: Some(logon),
            ability: None,
            ..WorldFrameInputs::default()
        };
        let warns = apply(&mut base, &wx);
        assert_eq!(
            warns.len(),
            2,
            "只该有「未加载 conf」一条 +「52/752 无输入」：{warns:?}"
        );
        assert_eq!(
            base.logon_body_wl,
            Some((0x0705_0B00, 0x1122_3344, 0x0400_0001, 0))
        );
        assert_eq!(base.feature, Some((0x0705_0B00, 0x0400)));
        assert_eq!(base.attack_mode, Some(2));

        let frames = base.frames();
        assert_eq!(
            idents(&frames),
            vec![658, 50, 41, 213, 654],
            "同组三条 + 658 + RM_LOGON 排队的 654"
        );
        // 654：`Recog=ActorId(7)`、`Param=Light(0)`、`Tag=500`、`Series=0`、无尾。
        let mut expect_654 = Vec::new();
        expect_654.extend_from_slice(&7i32.to_le_bytes());
        expect_654.extend_from_slice(&654u16.to_le_bytes());
        expect_654.extend_from_slice(&0u16.to_le_bytes()); // param = Light
        expect_654.extend_from_slice(&500u16.to_le_bytes()); // tag = nClientKey
        expect_654.extend_from_slice(&0u16.to_le_bytes());
        assert_eq!(frames[4], expect_654, "654 逐字节");
        // 帧 50 尾 = `EncodePacket(MessageBodyWL 16B)`。
        let wl = edcode::decode(&frames[1][12..]);
        assert_eq!(wl.len(), 16);
        assert_eq!(&wl[0..4], &0x0705_0B00i32.to_le_bytes());
        assert_eq!(&wl[4..8], &0x1122_3344i32.to_le_bytes());
        assert_eq!(&wl[8..12], &0x0400_0001i32.to_le_bytes());
        assert_eq!(&wl[12..16], &[0, 0, 0, 0]);
        // 帧 41 的 Param/Tag = Lo/HiWord(feature)、Series = featureEx。
        let cm41 = CommandMessage::from_bytes(&frames[2]).unwrap();
        assert_eq!((cm41.ident, cm41.recog), (41, 7));
        assert_eq!(
            (cm41.param, cm41.tag, cm41.series),
            (0x0B00, 0x0705, 0x0400)
        );
        // 帧 213 的模式在 Recog（`SendDefMessage` 的第 2 参）。
        let cm213 = CommandMessage::from_bytes(&frames[3]).unwrap();
        assert_eq!((cm213.ident, cm213.recog), (213, 2));

        // `AllowGroup=false` ⇒ `Tag1 = 0`（oracle 的 `else` 支）。
        let mut base2 = EnterWorldInputs {
            actor_id: 7,
            ..EnterWorldInputs::default()
        };
        let wx2 = WorldFrameInputs {
            logon: Some(LogonInputs {
                allow_group: false,
                ..logon
            }),
            ..wx
        };
        let _ = apply(&mut base2, &wx2);
        assert_eq!(
            base2.logon_body_wl.map(|w| w.2),
            Some(0),
            "AllowGroup=false ⇒ Tag1=0"
        );
    }

    /// **F-3（reviewer-2 `8508d321`）**：生产形态直连金标准——裸男（无 `hum_items` / 空 `stditems`）
    /// 经 `feature_shapes` 得 `(None, None)`，`apply()` 出的 50 body `Param1` 必须 = 金标准 seq17 的
    /// `0x0002_0000`（`Hair=1`/gender=0 ⇒ `hair_byte=2`），41 的 `Param/Tag/Series = 0/2/0`、213 的 Recog=0。
    #[test]
    fn naked_man_logon_matches_golden_50_bytes() {
        // 生产形态：无装备记录 + 空形状表 ⇒ 两段都计 0（oracle `GetStdItem == null` 分支）。
        let (dress, weapon, warns) =
            feature_shapes(None, &game_svr::ability::StdItemCatalog::new());
        assert_eq!((dress, weapon), (None, None));
        assert!(warns.is_empty(), "无装备 ⇒ 无 WRN：{warns:?}");
        let logon = LogonInputs {
            feature: FeatureInputs {
                dress_shape: dress,
                weapon_shape: weapon,
                gender: 0,
                hair: 1,
                on_horse: false,
                horse_type: 0,
                dress_eff_type: 0,
            },
            char_status: 0,
            allow_group: false,
            attack_mode: 0,
        };
        let mut base = EnterWorldInputs {
            actor_id: 7,
            cur_x: 291,
            cur_y: 666,
            dir: 4,
            light: 0,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: None,
            bonus_abil: None,
            soft_version_date: 0,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: Some(logon),
            ability: None,
            ..WorldFrameInputs::default()
        };
        let _ = apply(&mut base, &wx);
        // 金标准 seq17：`Param1=0x0002_0000`（`MakeHumanFeature(0,0,0,2)`）、其余 0。
        assert_eq!(
            base.logon_body_wl,
            Some((0x0002_0000, 0, 0, 0)),
            "裸男 50 body 必须 = 金标准 seq17"
        );
        assert_eq!(base.feature, Some((0x0002_0000, 0)));
        let frames = base.frames();
        // 658 恒发（R1-1：空尾也发 header-only），随后同组 50/41/213，最后 RM_LOGON 的 654。
        assert_eq!(idents(&frames), vec![658, 50, 41, 213, 654]);
        // 金标准 seq18：41 的 `Param/Tag/Series = Lo/HiWord(feature)/featureEx = 0/2/0`。
        let cm41 = CommandMessage::from_bytes(&frames[2]).unwrap();
        assert_eq!((cm41.param, cm41.tag, cm41.series), (0, 2, 0));
        // 金标准 seq19：213 的 Recog=0。
        let cm213 = CommandMessage::from_bytes(&frames[3]).unwrap();
        assert_eq!(cm213.recog, 0);
    }

    /// `feature_shapes`：`Index == 0`（未穿）/ 无记录 ⇒ `None` 且无 WRN；`Index > 0`（带装备）⇒
    /// 从 `stditems` 表查 `Shape`（1-based）；查不到（越界/空表）⇒ 计 0 + WRN（oracle `GetStdItem == null`）。
    #[test]
    fn feature_shapes_resolves_shape_from_item_table() {
        let empty = ServerUserItem {
            make_index: 0,
            index: 0,
            dura: 0,
            dura_max: 0,
            desc: None,
            color_r: 0,
            color_g: 0,
            color_b: 0,
            prefix: None,
        };
        let worn = ServerUserItem {
            index: 2,
            ..empty.clone()
        };
        // `Index=1` ⇒ items[0]（木剑 shape=5）；`Index=2` ⇒ items[1]（布衣 shape=3）。
        let table = vec![
            StdItem {
                name: "木剑".into(),
                shape: 5,
                ..StdItem::default()
            },
            StdItem {
                name: "布衣".into(),
                shape: 3,
                ..StdItem::default()
            },
        ];
        // Dress 槽 Index=2（布衣 shape=3）、Weapon 槽空。
        let items = vec![Some(worn.clone()), Some(empty.clone())];
        let catalog = crate::items::catalog_from(&table);
        let (dress, weapon, warns) = feature_shapes(Some(&items), &catalog);
        assert_eq!(
            (dress, weapon),
            (Some(3), None),
            "Dress 从 stditems 查得 Shape=3"
        );
        assert!(warns.is_empty(), "命中不 WRN：{warns:?}");
        // 空目录 ⇒ 越界 ⇒ 计 0 + WRN（oracle 空物品系统分支）。
        let empty_catalog = game_svr::ability::StdItemCatalog::new();
        let (dress, weapon, warns) = feature_shapes(Some(&items), &empty_catalog);
        assert_eq!((dress, weapon), (None, None));
        assert_eq!(warns.len(), 1, "只有 Dress 槽带装备：{warns:?}");
        assert!(warns[0].contains("Index=2"), "{warns:?}");
        // 空槽不 WRN。
        let all_empty = vec![None, Some(empty)];
        let (_, _, warns) = feature_shapes(Some(&all_empty), &catalog);
        assert!(warns.is_empty(), "空槽不 WRN：{warns:?}");
        assert!(feature_shapes(None, &catalog).2.is_empty());
        // **A31②**：其余 11 槽同检查——空目录 + 手镯左槽（5）带装备 ⇒ 只该槽 1 条 WRN 且带槽名；
        // 干净库（13 槽全是可查模板）⇒ 零 WRN（新 WRN 不得污染干净库）。
        let mut dirty = vec![None; 13];
        dirty[5] = Some(worn.clone());
        let (_, _, warns) = feature_shapes(Some(&dirty), &empty_catalog);
        assert_eq!(warns.len(), 1, "{warns:?}");
        assert!(warns[0].contains("ArmRingl 槽"), "{warns:?}");
        assert!(warns[0].contains("Index=2"), "{warns:?}");
        let mut clean = vec![None; 13];
        for slot in clean.iter_mut() {
            *slot = Some(worn.clone());
        }
        let (_, _, warns) = feature_shapes(Some(&clean), &catalog);
        assert!(warns.is_empty(), "干净库 13 槽零 WRN：{warns:?}");
    }

    /// 帧 52/752 的生产路径接线（`brief-m2svr-next.md` §18）：`apply` 必须用**已合入的**
    /// `game_svr::ability::recalc_abilitys`（禁止第二份实现），且 52 的尾 = `record::encode_ability(WAbil)`、
    /// 752 的 7 字段 = `SubAbility::to_frame_bytes()`；两条的相对序（`52` → `752`）不变。
    #[test]
    fn ability_frames_follow_recalc_abilitys() {
        let table = vec![StdItem {
            name: "木剑".into(),
            shape: 5,
            weight: 4,
            ..StdItem::default()
        }];
        let catalog = crate::items::catalog_from(&table);
        // 金标准 #12 的裸男形态：level=1 战士，`Abil` 已含等级公式算出的值。
        let abil = Ability {
            level: 1,
            reserved1: 0,
            ac: 0,
            mac: 0,
            dc: 0x0101,
            mc: 0,
            sc: 0,
            hp: 15,
            mp: 15,
            max_hp: 19,
            max_mp: 15,
            reserved2: 0,
            exp_count: 0,
            exp_max_count: 0,
            exp: 0,
            max_exp: 10,
            weight: 0,
            max_weight: 50,
            wear_weight: 0,
            max_wear_weight: 15,
            hand_weight: 0,
            max_hand_weight: 12,
        };
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };
        let use_items = vec![None; 13];
        let bag = vec![Some(ServerUserItem {
            make_index: 0,
            index: 1,
            dura: 10,
            dura_max: 10,
            desc: None,
            color_r: 0,
            color_g: 0,
            color_b: 0,
            prefix: None,
        })];
        let inputs = AbilityInputs {
            catalog: &catalog,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            use_items: Some(&use_items),
            bag_items: Some(&bag),
            magics: None,
            magic_table: None,
            gold: 1234,
            client_ability_layout: false,
        };
        let mut base = EnterWorldInputs {
            actor_id: 7,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: None,
            bonus_abil: None,
            soft_version_date: 0,
            game_gold: 56,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: None,
            ability: Some(inputs),
            ..WorldFrameInputs::default()
        };
        let _ = apply(&mut base, &wx);
        let out = ability::recalc_abilitys(
            &catalog,
            &RecalcInputs {
                job: 0,
                abil: &abil,
                bonus_abil: &bonus,
                bonus_tick_hit: 20,
                bonus_tick_speed: 35,
                cur_hp: 15,
                cur_mp: 15,
                use_items: &to_instances(Some(&use_items)),
                bag: &[1],
            },
        );
        let (gold, job, game_gold, wabil) = base.ability.clone().expect("52 必须接线");
        assert_eq!((gold, job, game_gold), (1234, 0, 56), "52 头字段");
        assert_eq!(
            wabil,
            crate::record::encode_ability(&out.wabil),
            "52 尾 = EncodeMessage(WAbil)"
        );
        assert_eq!(out.wabil.hp, 15, "cur_hp 来自记录 Abil（被保留）");
        assert_eq!(out.wabil.weight, 4, "WAbil.Weight 来自背包模板重量");
        assert_eq!(
            base.sub_ability,
            Some(out.sub.to_frame_bytes()),
            "752 = SubAbility 的 7 个单字节通道"
        );
        // 约简输入：`658` 直发；本 fixture 只给六条里的 52/752/46（621/211/811 的帧输入缺席，
        // 但槽位仍占堆位），且 `attack_mode`/`TestServer`/`PayMent` 都是缺省 ⇒ 只有
        // `StartChangeAttackModeHelp` 这 **1 条** SysMsg 槽、没有第 4 条。
        // 自身 `RM_TURN` 不入队——`AddToMap` 被 `FixedHideMode` 挡住（`smframe::frames` 头注）。
        //
        // 在这个**非真实**的约简内容下，四叉堆给出 `752,52`；真实登录至少还有攻击模式文案
        // 一条 SysMsg 槽（2 条 252），全量内容下恒为 `52,752`（真机 13 次抓包一致）——
        // 全槽序判据在 `smframe::tests::login_scenario_*` 与
        // `login_capture_appearance_slots_keep_811_before_46`。
        assert_eq!(
            idents(&base.frames()),
            vec![658, 752, 52],
            "约简输入（仅 1 条 SysMsg 槽）的堆序；真实全量登录序见 smframe 判据"
        );

        // `MIR2_CLIENT_ABILITY_LAYOUT`：冻结客户端 58B 布局（`HIGHHP=True`）——同一 `WAbil`、
        // `HP` 落在客户端读取的 offset 22。生产默认即此布局（上一个断言显式传 `false` 时 = oracle）。
        let client_inputs = AbilityInputs {
            client_ability_layout: true,
            ..inputs
        };
        let mut base_client = EnterWorldInputs {
            actor_id: 7,
            ..EnterWorldInputs::default()
        };
        let wx_client = WorldFrameInputs {
            ability: Some(client_inputs),
            ..wx
        };
        let _ = apply(&mut base_client, &wx_client);
        let (_, _, _, wabil_client) = base_client.ability.clone().expect("52 必须接线");
        assert_eq!(
            wabil_client,
            crate::record::encode_ability_client(&out.wabil),
            "打开开关时 52 尾 = 客户端 58B 记录布局"
        );
        assert_eq!(
            wabil_client.len(),
            58,
            "客户端 TAbility（HIGHHP=True）= 58B"
        );
        assert_eq!(
            i32::from_le_bytes([
                wabil_client[22],
                wabil_client[23],
                wabil_client[24],
                wabil_client[25]
            ]),
            i32::from(out.wabil.hp),
            "客户端从 offset 22 读到的 HP 必须等于重算后的 HP"
        );
    }

    /// **G-3**：`SM_SENDUSEITEMS(621)` / `SM_SENDMYMAGIC(211)` 的装配（逐槽/逐条 + 顺序）。
    ///
    /// 逐字节判据（固定输入 → 期望尾）：
    /// - 621 尾 = `"0/" + EncodeBuffer(ClientItem[slot0]) + "/" + "5/" + EncodeBuffer(ClientItem[slot5]) + "/"`；
    /// - 211 = `(count=1, EncodeBuffer(ClientMagic) + "/")`；
    /// - `frames()` 序在 46 之后、654 之前：`658, 621, 211, 654`。
    #[test]
    fn send_use_items_and_magic_tails_follow_oracle_layout() {
        let mut catalog = game_svr::ability::StdItemCatalog::new();
        catalog.insert(
            3001,
            StdItem {
                name: "ring".into(),
                std_mode: 23,
                dura_max: 0,
                // 右手火把类光源：验证 654 的 `Param` 来自 `GetMyLight()`（不是恒 0）。
                light: 3,
                ..StdItem::default()
            },
        );
        catalog.insert(
            3002,
            StdItem {
                name: "dress".into(),
                std_mode: 10,
                shape: 0,
                dura_max: 30,
                ..StdItem::default()
            },
        );
        let abil = Ability {
            level: 45,
            ..Ability::default()
        };
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 35,
            reserved: 0,
        };
        let mut use_items = vec![None; 13];
        use_items[0] = Some(ServerUserItem {
            make_index: 11,
            index: 3002,
            dura: 20,
            dura_max: 30,
            desc: None,
            color_r: 0,
            color_g: 0,
            color_b: 0,
            prefix: None,
        });
        use_items[5] = Some(ServerUserItem {
            make_index: 7,
            index: 3001,
            dura: 1,
            dura_max: 2,
            desc: None,
            color_r: 0,
            color_g: 0,
            color_b: 0,
            prefix: None,
        });
        let magic = mir2_data::MagicInfo {
            magic_id: 17,
            magic_name: "heal".into(),
            ..mir2_data::MagicInfo::default()
        };
        let table = game_svr::magics::MagicTable::new(vec![magic.clone()]);
        let magics = vec![Some(MagicRcd {
            mag_idx: 17,
            level: 2,
            magic_key: 0x41,
            tran_point: 100,
        })];
        let a = AbilityInputs {
            catalog: &catalog,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            use_items: Some(&use_items),
            bag_items: None,
            magics: Some(&magics),
            magic_table: Some(&table),
            gold: 0,
            client_ability_layout: false,
        };
        let use_tail = send_use_items_tail(&a, 0).unwrap().expect("621 有尾");
        let item0 = game_svr::itemwire::ClientItem {
            tpl: catalog.get(3002).unwrap(),
            name: "dress".into(),
            make_index: 11,
            dura: 20,
            dura_max: 30,
            desc: [0; 14],
        };
        let item5 = game_svr::itemwire::ClientItem {
            tpl: catalog.get(3001).unwrap(),
            name: "ring".into(),
            make_index: 7,
            dura: 1,
            dura_max: 2,
            desc: [0; 14],
        };
        let mut expect = Vec::new();
        expect.extend_from_slice(b"0/");
        expect.extend_from_slice(&edcode::encode(&game_svr::itemwire::encode_client_item(
            &item0,
        )));
        expect.extend_from_slice(b"/5/");
        expect.extend_from_slice(&edcode::encode(&game_svr::itemwire::encode_client_item(
            &item5,
        )));
        expect.push(b'/');
        assert_eq!(
            use_tail, expect,
            "621 逐槽 i + '/' + EncodeBuffer(ClientItem) + '/'"
        );

        let (count, magic_tail) = send_my_magic(&a).expect("211 有尾");
        assert_eq!(count, 1, "series = MagicList.Count");
        let mut expect_magic = edcode::encode(&game_svr::itemwire::encode_client_magic(
            0x41, 2, 100, &magic,
        ));
        expect_magic.push(b'/');
        assert_eq!(magic_tail, expect_magic);

        let base = EnterWorldInputs {
            actor_id: 7,
            use_items_tail: Some(use_tail),
            magic: Some((count, magic_tail)),
            changelight: Some((0, game_svr::sessionwire::N_CLIENT_KEY_DEFAULT)),
            // 真实登录必有 `AttatckMode`（记录 byte）+ `TestServer=TRUE`（部署件）⇒ 4 条 SysMsg
            // 全部占堆；否则堆布局变化会把 621/211 的先后翻过来（与真机不符）。
            attack_mode: Some(0),
            test_server: true,
            pay_ment_three: true,
            ..EnterWorldInputs::default()
        };
        assert_eq!(
            idents(&base.frames()),
            // `attack_mode` 是真实登录必有的记录字段（同时产 213）；4 条 SysMsg 全占堆的
            // 布局下 621 仍先于 211，654 收尾。
            vec![658, 213, 621, 211, 654],
            "order: 621→211，654 收尾"
        );
    }

    /// **F1 牙（review 1 Important）**：`SendUseItems()` 的 oracle 顺序是
    /// `GetUpgradeStdItem` → `GetItemName` → `Dura/DuraMax/MakeIndex` →（服装槽）
    /// `ChangeItemWithLevel` → `ChangeItemByJob` → `EncodeBuffer`（`PlayObject.Base.cs:1029-1041`）。
    ///
    /// 只有 `Desc` 非 0 时「先升级再变换」与「先变换再升级（`encode_client_item` 二次叠差量）」
    /// 才分叉，故本用例用 desc 非 0 的翼装钉住顺序：
    /// 输入 `StdMode 10 / Shape 9 / AC = w(3,250) = 0xFA03 / Desc[0] = 10 / Abil.Level = 50`。
    ///
    /// 手算（期望全部为字面量，**不**由 `encode_client_item` 生成）：
    /// - `GetUpgradeStdItem`（StdMode 10）：`AC = MakeWord(Lo, _MIN(255, Hi+10)) = 0xFF03`；
    /// - `ChangeItemWithLevel`（Shape 9、Level ≥ 50）：
    ///   `AC = (ushort)(0xFF03 + MakeWord(9,7)) = (ushort)0x1060C = 0x060C`；
    ///   `DC = 0x0500 / MC = 0x0600 / SC = 0x0600 / MAC = 0x0402`。
    ///
    /// 牙：把 `send_use_items_tail` 的顺序改回旧的「先 `change_item_with_level/by_job`，
    /// 再用 `encode_client_item` 在已变换模板上叠差量」⇒ `AC = 0x0B0C`，本用例红。
    #[test]
    fn send_use_items_applies_upgrade_before_level_transform() {
        let mut catalog = game_svr::ability::StdItemCatalog::new();
        catalog.insert(
            3003,
            StdItem {
                name: "翼装".into(),
                std_mode: 10,
                shape: 9,
                ac: 0xFA03, // = w(3, 250)：Lo=3、Hi=250
                ..StdItem::default()
            },
        );
        let abil = Ability {
            level: 50,
            ..Ability::default()
        };
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };
        let mut use_items = vec![None; 13];
        use_items[ITEM_LOCATION_DRESS] = Some(ServerUserItem {
            make_index: 21,
            index: 3003,
            dura: 7,
            dura_max: 30,
            desc: Some(vec![10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            color_r: 0,
            color_g: 0,
            color_b: 0,
            prefix: None,
        });
        let a = AbilityInputs {
            catalog: &catalog,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            use_items: Some(&use_items),
            bag_items: None,
            magics: None,
            magic_table: None,
            gold: 0,
            client_ability_layout: false,
        };
        let tail = send_use_items_tail(&a, 0).unwrap().expect("621 有尾");

        // 手算的「升级差量 → ChangeItemWithLevel」成品模板（字段全是字面量）。
        let expect_tpl = StdItem {
            name: "翼装".into(),
            std_mode: 10,
            shape: 9,
            ac: 0x060C,
            dc: 0x0500,
            mc: 0x0600,
            sc: 0x0600,
            mac: 0x0402,
            ..StdItem::default()
        };
        let expect_ci = game_svr::itemwire::ClientItem {
            tpl: &expect_tpl,
            name: "翼装".into(),
            make_index: 21,
            dura: 7,
            dura_max: 30,
            desc: [10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        };
        let mut expect = Vec::new();
        expect.extend_from_slice(b"0/");
        expect.extend_from_slice(&edcode::encode(
            &game_svr::itemwire::encode_client_item_prepared(&expect_ci),
        ));
        expect.push(b'/');
        assert_eq!(
            tail, expect,
            "621 逐槽 i + '/' + EncodeBuffer(ClientItem) + '/'（升级先于等级变换）"
        );

        // 直接钉住线缆里的 AC 两字节（解 0/ 与尾 / 后的 124B 体，AC 在 offset 26）。
        let body = edcode::decode(&tail[2..tail.len() - 1]);
        assert_eq!(
            body.len(),
            124,
            "ClientItem 体长（name 15 + 7 + looks 2 + DuraMax 2 + AC 2 + …）"
        );
        assert_eq!(
            (body[26], body[27]),
            (0x0C, 0x06),
            "AC 低/高字节 = 0x060C（先升级后 ChangeItemWithLevel）"
        );
        assert_ne!(
            (body[26], body[27]),
            (0x0C, 0x0B),
            "不是双叠值 0x0B0C（旧顺序会得到这个）"
        );
    }

    /// 真机 `s2c-621c` 的 211 帧**整帧**（`capture.jsonl` seq=17 的 `raw_hex`）：
    /// 玩家有 1 个有效技能（`MagicId=3`「基本剑术」、`UseKey='1'`、Level 0、CurTrain 0）。
    const CAPTURE_621C_211_RAW: &str =
        "236464686b645b686b6464686b6465686b6164686b6464686b64646b6b6464534951414e43413f624f516468676464686b6464686b6464686b6464676b6768786354646863645c69686464545b6564686b506568676467686b6464686b6464686b6464686b6464686b6464686b6464686b6464686b6464686b6464686b6464686b2f21";

    /// `sql/mir2_data.sql:70` 的 `magics` 第 3 行（`基本剑术`），字段映射 1:1 照
    /// `mir2_data::loaders::DataLoaders::load_magic_db`（`NeedL3` 复制进 `TrainLevel[3]`、
    /// `L3Train` 复制进 `MaxTrain[3]`、`TrainLv` 恒 3、`Descr` 为空 ⇒ 空串）。
    fn magic_3_from_sql() -> mir2_data::MagicInfo {
        mir2_data::MagicInfo {
            magic_id: 3,
            magic_name: "基本剑术".into(),
            effect_type: 0,
            effect: 0,
            spell: 0,
            power: 0,
            max_power: 0,
            job: 0,
            train_level: [7, 11, 16, 16],
            max_train: [200, 300, 500, 500],
            train_lv: 3,
            delay_time: 0,
            def_spell: 0,
            def_power: 0,
            def_max_power: 0,
            desc: String::new(),
        }
    }

    /// `playdata.rs:206` 的口径：DBSvr 恒填 20 个非空 `MagicRcd::default()` 槽，空槽是 `MagicRcd` 的
    /// `MagIdx=0` 默认值。oracle 装 `MagicList` 时按 `FindMagic(MagIdx)` 过滤，故这些槽既不进
    /// `series`、也不产生载荷。
    fn empty_magic_slots() -> Vec<Option<MagicRcd>> {
        vec![
            Some(MagicRcd {
                mag_idx: 0,
                level: 0,
                magic_key: 0,
                tran_point: 0,
            });
            20
        ]
    }

    fn bonus_none() -> NakedAbility {
        NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        }
    }

    fn magic_inputs<'a>(
        slots: &'a [Option<MagicRcd>],
        table: &'a game_svr::magics::MagicTable,
        catalog: &'a game_svr::ability::StdItemCatalog,
        abil: &'a Ability,
        bonus: &'a NakedAbility,
    ) -> AbilityInputs<'a> {
        AbilityInputs {
            catalog,
            abil,
            bonus_abil: bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            use_items: None,
            bag_items: None,
            magics: Some(slots),
            magic_table: Some(table),
            gold: 0,
            client_ability_layout: false,
        }
    }

    /// 判据 1：有 1 个有效技能 ⇒ 211 出现，且**整帧**逐字节等于真机 621c。
    #[test]
    fn one_valid_magic_211_matches_capture_621c_byte_for_byte() {
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = bonus_none();
        let table = game_svr::magics::MagicTable::new(vec![magic_3_from_sql()]);
        let mut slots = empty_magic_slots();
        slots[0] = Some(MagicRcd {
            mag_idx: 3,
            level: 0,
            magic_key: u16::from(b'1'),
            tran_point: 0,
        });
        let a = magic_inputs(&slots, &table, &catalog, &abil, &bonus);
        let (count, tail) = send_my_magic(&a).expect("1 个有效技能 ⇒ 211 必须发");
        assert_eq!(count, 1, "series = MagicList.Count（空槽不计）");
        let frame =
            game_svr::smframe::client_frame(&game_svr::smframe::sm_sendmymagic(count, &tail));
        assert_eq!(
            frame,
            hex(CAPTURE_621C_211_RAW),
            "211 整帧（'#' + Encode(头) + Encode(ClientMagic) + '/' + '!'）必须与 621c 逐字节相同"
        );

        let base = EnterWorldInputs {
            magic: Some((count, tail)),
            ..EnterWorldInputs::default()
        };
        assert!(
            idents(&base.frames()).contains(&211),
            "帧序里必须出现 211（621c 登录序 52,752,621,211,811,46）"
        );
    }

    /// 判据 2：无技能（20 个空槽）⇒ 211 不出现（与真机 621b 一致）。
    #[test]
    fn no_valid_magic_emits_no_211_like_capture_621b() {
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = bonus_none();
        let table = game_svr::magics::MagicTable::new(vec![magic_3_from_sql()]);
        let slots = empty_magic_slots();
        let a = magic_inputs(&slots, &table, &catalog, &abil, &bonus);
        assert!(
            send_my_magic(&a).is_none(),
            "空槽全部被 FindMagic 门滤掉 ⇒ sSendMsg 空 ⇒ 一帧都不发"
        );

        let mut base = EnterWorldInputs::default();
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: None,
            bonus_abil: None,
            soft_version_date: 0,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: None,
            ability: Some(a),
            ..WorldFrameInputs::default()
        };
        let warns = apply(&mut base, &wx);
        assert!(base.magic.is_none(), "211 不得进入待发帧");
        assert!(
            !idents(&base.frames()).contains(&211),
            "621b 的 35 条 s2c 无 211 ⇒ 这里也不能有"
        );
        assert!(
            !warns.iter().any(|w| w.contains("211")),
            "空槽是 oracle 正常路径，不得登记成告警"
        );
    }

    /// 判据 3：2 条技能按槽序进载荷，`series=2`。
    #[test]
    fn two_magics_keep_slot_order() {
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = bonus_none();
        let fireball = mir2_data::MagicInfo {
            magic_id: 1,
            magic_name: "火球术".into(),
            effect_type: 1,
            effect: 1,
            spell: 4,
            power: 8,
            max_power: 8,
            job: 1,
            train_level: [7, 11, 16, 16],
            max_train: [200, 300, 500, 500],
            train_lv: 3,
            delay_time: 60,
            def_spell: 1,
            def_power: 2,
            def_max_power: 2,
            desc: String::new(),
        };
        let table = game_svr::magics::MagicTable::new(vec![magic_3_from_sql(), fireball.clone()]);
        let first = MagicRcd {
            mag_idx: 3,
            level: 0,
            magic_key: u16::from(b'1'),
            tran_point: 0,
        };
        let second = MagicRcd {
            mag_idx: 1,
            level: 2,
            magic_key: u16::from(b'2'),
            tran_point: 5,
        };
        let mut slots = empty_magic_slots();
        slots[0] = Some(first.clone());
        slots[1] = Some(second.clone());
        let a = magic_inputs(&slots, &table, &catalog, &abil, &bonus);
        let (count, tail) = send_my_magic(&a).expect("2 条技能 ⇒ 211");
        assert_eq!(count, 2);

        let mut expect = edcode::encode(&game_svr::itemwire::encode_client_magic(
            first.magic_key,
            first.level,
            first.tran_point,
            &magic_3_from_sql(),
        ));
        expect.push(b'/');
        expect.extend_from_slice(&edcode::encode(&game_svr::itemwire::encode_client_magic(
            second.magic_key,
            second.level,
            second.tran_point,
            &fireball,
        )));
        expect.push(b'/');
        assert_eq!(tail, expect, "槽序 = 载荷序（MagicList 按槽序装入）");
    }

    /// 判据 4：空槽混在**中间**不产生垃圾条目；查无模板的有效槽同样被装表门丢弃。
    #[test]
    fn empty_slots_in_the_middle_produce_no_garbage() {
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = bonus_none();
        let table = game_svr::magics::MagicTable::new(vec![magic_3_from_sql()]);
        let first = MagicRcd {
            mag_idx: 3,
            level: 0,
            magic_key: u16::from(b'1'),
            tran_point: 0,
        };
        let mut slots = empty_magic_slots();
        slots[7] = Some(first.clone());
        let a = magic_inputs(&slots, &table, &catalog, &abil, &bonus);
        let (count, tail) = send_my_magic(&a).expect("中间空槽不得把整帧吞掉");
        assert_eq!(count, 1, "series 只算有效条目");
        let mut expect = edcode::encode(&game_svr::itemwire::encode_client_magic(
            first.magic_key,
            first.level,
            first.tran_point,
            &magic_3_from_sql(),
        ));
        expect.push(b'/');
        assert_eq!(tail, expect, "载荷恰为 1 条有效技能（无 0 号空槽垃圾）");
        assert_eq!(tail.len(), 113, "1 条技能尾 = enc(84) + '/' = 113");

        // 有效技能 + 魔表查无此项的槽：后者按 oracle 装表门丢弃（不 Err、不占 series）。
        let mut slots2 = empty_magic_slots();
        slots2[0] = Some(first);
        slots2[1] = Some(MagicRcd {
            mag_idx: 999,
            level: 1,
            magic_key: u16::from(b'9'),
            tran_point: 0,
        });
        let a2 = magic_inputs(&slots2, &table, &catalog, &abil, &bonus);
        let (count2, tail2) = send_my_magic(&a2).expect("有效技能仍在 ⇒ 211");
        assert_eq!(count2, 1, "查无模板的槽同样不进 MagicList");
        assert_eq!(tail2, expect);
    }

    /// **G-7**：`apply` 用装备的 `StdItem.Light` 算 `BaseObject.Light`，同时喂
    /// `SM_LOGON` 的 `HiByte(series)` 与 `SM_CHANGELIGHT(654).Param`。
    #[test]
    fn apply_light_feeds_logon_series_and_654_param() {
        let mut catalog = game_svr::ability::StdItemCatalog::new();
        catalog.insert(
            3001,
            StdItem {
                name: "torch".into(),
                std_mode: 3,
                light: 3,
                ..StdItem::default()
            },
        );
        let abil = Ability {
            level: 10,
            ..Ability::default()
        };
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 35,
            reserved: 0,
        };
        let mut use_items = vec![None; 13];
        use_items[2] = Some(ServerUserItem {
            make_index: 7,
            index: 3001,
            dura: 1,
            dura_max: 2,
            desc: None,
            color_r: 0,
            color_g: 0,
            color_b: 0,
            prefix: None,
        });
        let a = AbilityInputs {
            catalog: &catalog,
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            use_items: Some(&use_items),
            bag_items: None,
            magics: None,
            magic_table: None,
            gold: 0,
            client_ability_layout: false,
        };
        let mut base = EnterWorldInputs {
            actor_id: 7,
            dir: 4,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: None,
            bonus_abil: None,
            soft_version_date: 0,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: Some(LogonInputs::default()),
            ability: Some(a),
            ..WorldFrameInputs::default()
        };
        let _ = apply(&mut base, &wx);
        assert_eq!(base.light, 3, "右手火把 Light=3");
        assert_eq!(
            base.changelight,
            Some((3, game_svr::sessionwire::N_CLIENT_KEY_DEFAULT))
        );
        let frames = base.frames();
        let cm50 = CommandMessage::from_bytes(&frames[1]).unwrap();
        assert_eq!(cm50.series >> 8, 3, "SM_LOGON 的 HiByte(series)=Light");
        let cm654 = CommandMessage::from_bytes(frames.last().unwrap()).unwrap();
        assert_eq!(cm654.ident, 654);
        assert_eq!(
            (cm654.param, cm654.tag),
            (3, 500),
            "654 Param=Light/Tag=500"
        );
    }

    /// **G-11**：地图文件名走 GBK 字节（`EDCode.EncodeString` 对 `HUtil32.GetBytes(gb2312)`）。
    #[test]
    fn map_file_name_uses_gbk_not_utf8() {
        assert_eq!(gbk("地图"), vec![0xB5, 0xD8, 0xCD, 0xBC]);
        assert_ne!(
            gbk("地图"),
            "地图".as_bytes().to_vec(),
            "UTF-8 字节不是 oracle 口径"
        );
        assert_eq!(gbk("0"), b"0".to_vec(), "现网 ASCII 地图名不变");
    }

    /// **Lane B / 211 空槽修复**：DB 回包的 20 槽里常含 `MagIdx=0` 空槽与模板缺失项；
    /// oracle `GetHumData` 装载时已丢弃它们 ⇒ 211 只发有效条目、`Count` 只数有效项。
    /// 牙：恢复旧行为（遇到空槽整条跳过 / 把空槽计入 Count）⇒ 本用例红。
    #[test]
    fn send_my_magic_skips_empty_and_missing_slots() {
        let magic = mir2_data::MagicInfo {
            magic_id: 17,
            magic_name: "heal".into(),
            ..mir2_data::MagicInfo::default()
        };
        let table = game_svr::magics::MagicTable::new(vec![magic.clone()]);
        let empty = Some(MagicRcd {
            mag_idx: 0,
            level: 3,
            magic_key: 9,
            tran_point: 77,
        });
        let valid = Some(MagicRcd {
            mag_idx: 17,
            level: 2,
            magic_key: 0x41,
            tran_point: 100,
        });
        let missing = Some(MagicRcd {
            mag_idx: 9999,
            level: 1,
            magic_key: 1,
            tran_point: 2,
        });
        let magics = vec![None, empty, valid, None, missing];
        let abil = Ability {
            level: 1,
            ..Ability::default()
        };
        let bonus = NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        };
        let a = AbilityInputs {
            catalog: &game_svr::ability::StdItemCatalog::new(),
            abil: &abil,
            bonus_abil: &bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            use_items: None,
            bag_items: None,
            magics: Some(&magics),
            magic_table: Some(&table),
            gold: 0,
            client_ability_layout: false,
        };
        let (count, tail) = send_my_magic(&a).expect("211 有尾");
        assert_eq!(count, 1, "Count = MagicList.Count（只数有效项）");
        let mut expect = edcode::encode(&game_svr::itemwire::encode_client_magic(
            0x41, 2, 100, &magic,
        ));
        expect.push(b'/');
        assert_eq!(tail, expect, "只发有效条目（空槽/缺模板都不进 211）");
    }

    // ---- T-275（`SM_LEVELRANK(1108)`，缺省关；tier=L）----

    /// A2：240B 布局（10 行 × 24B）+ 行序（level 降序、同级 GBK 名升序）+ index=ActorId。
    #[test]
    fn level_rank_body_layout_and_order_match_contract() {
        let players = [
            ("甲", 30, 0x11), // GBK 2 字节
            ("Beta", 20, 0x22),
            ("Alpha", 20, 0x33),
            ("", 5, 0x44),
        ];
        let body = level_rank_body(&players);
        assert_eq!(LEVEL_RANK_BODY_LEN, 240);
        assert_eq!(body.len(), 240, "体恰 240 字节");

        // 第 1 行 = 甲（30 级，最高）
        assert_eq!(body[0], 2, "name_len = GBK 字节数");
        assert_eq!(&body[1..3], gbk("甲").as_slice(), "name = GBK 字节");
        assert_eq!(&body[3..16], &[0u8; 13], "name 右补 0 到 15 字节");
        assert_eq!(i32::from_le_bytes(body[16..20].try_into().unwrap()), 30);
        assert_eq!(i32::from_le_bytes(body[20..24].try_into().unwrap()), 0x11);

        // 同 level 20 按 GBK 字节升序：Alpha 先于 Beta
        assert_eq!(body[24], 5);
        assert_eq!(&body[25..30], b"Alpha");
        assert_eq!(
            i32::from_le_bytes(body[24 + 16..24 + 20].try_into().unwrap()),
            20
        );
        assert_eq!(&body[48 + 1..48 + 5], b"Beta");
        assert_eq!(
            i32::from_le_bytes(body[48 + 20..48 + 24].try_into().unwrap()),
            0x22
        );

        // 第 4 行 = 空名（5 级，name_len=0）
        assert_eq!(body[72], 0);
        assert_eq!(
            i32::from_le_bytes(body[72 + 16..72 + 20].try_into().unwrap()),
            5
        );

        // 其余 6 行全 0
        assert!(body[96..].iter().all(|b| *b == 0), "不足 10 行补全 0 空行");
    }

    /// A2：只取前 10 行（11/12 名在线玩家时第 11 名起不进体）。
    #[test]
    fn level_rank_body_takes_top_ten_rows_only() {
        let names: Vec<String> = (0..12).map(|i| format!("P{i:02}")).collect();
        let players: Vec<(&str, i32, i32)> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                (
                    n.as_str(),
                    100 - i32::try_from(i).unwrap(),
                    i32::try_from(i).unwrap(),
                )
            })
            .collect();
        let body = level_rank_body(&players);
        assert_eq!(body.len(), 240);
        for i in 0..10 {
            let row = &body[i * LEVEL_RANK_ROW_LEN..(i + 1) * LEVEL_RANK_ROW_LEN];
            assert_eq!(row[0], 3, "Pxx 名 3 字节");
            assert_eq!(&row[1..4], format!("P{i:02}").as_bytes());
            assert_eq!(
                i32::from_le_bytes(row[16..20].try_into().unwrap()),
                100 - i32::try_from(i).unwrap()
            );
            assert_eq!(
                i32::from_le_bytes(row[20..24].try_into().unwrap()),
                i32::try_from(i).unwrap()
            );
        }
    }

    /// A1：名字按 GBK 字节截断到 15，但**不截在双字节字符中间**。
    /// 16 字节中文名（8 个汉字）⇒ 回退到 14 字节（7 个完整汉字），`name_len=14`。
    #[test]
    fn level_rank_body_truncates_name_on_char_boundary() {
        let long = "一二三四五六七八"; // 8 × 2 = 16 GBK 字节
        let body = level_rank_body(&[(long, 1, 7)]);
        assert_eq!(gbk(long).len(), 16);
        assert_eq!(body[0], 14, "第 15 字节是 lead byte ⇒ 回退 1 字节");
        assert_eq!(&body[1..15], &gbk(long)[..14], "只保留 7 个完整汉字");
        assert_eq!(body[15], 0, "name 字段右侧补 0（半个汉字绝不落盘）");
        assert_eq!(i32::from_le_bytes(body[16..20].try_into().unwrap()), 1);
        assert_eq!(i32::from_le_bytes(body[20..24].try_into().unwrap()), 7);
    }

    /// A1 边界：恰 15 字节的名字（7 汉字 + ASCII）整段保留，`name_len=15`。
    #[test]
    fn level_rank_body_keeps_fifteen_byte_name_whole() {
        let name = "一二三四五六七A"; // 7 × 2 + 1 = 15 GBK 字节
        let gbk_name = gbk(name);
        assert_eq!(gbk_name.len(), 15);
        let body = level_rank_body(&[(name, 2, 9)]);
        assert_eq!(body[0], 15, "恰 15 字节不触发回退");
        assert_eq!(&body[1..16], gbk_name.as_slice());
        assert_eq!(i32::from_le_bytes(body[16..20].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(body[20..24].try_into().unwrap()), 9);
    }

    /// A1 反例（避免「末字节 ≥0x81 就回退」的假实现）：截断点前的字符**以 trail byte
    /// ≥0x81 结束**时不是半个字符，15 字节必须整段保留。
    #[test]
    fn level_rank_body_trailing_trail_byte_is_not_a_lead_byte() {
        let name = "一二三四五六A一B"; // 12 + 1 + 2 + 1 = 16 GBK 字节
        let gbk_name = gbk(name);
        assert_eq!(gbk_name.len(), 16);
        assert!(gbk_name[14] >= 0x81, "第 15 字节是『一』的 trail byte");
        let body = level_rank_body(&[(name, 3, 11)]);
        assert_eq!(body[0], 15, "15 字节处是完整字符边界");
        assert_eq!(&body[1..16], &gbk_name[..15]);
    }

    /// A1（reviewer-20 minor 的回归牙）：`name_field_len` 对**任意原始字节**必须
    /// 返回 `≤ name.len()`——这是 `level_rank_body` 里 `&name[..n]` 不 panic 的唯一前提。
    ///
    /// 探针覆盖 0x80 / 0xFF / 孤立 lead（末尾 `0x81`）/ 孤立 trail（`0xBB`）/
    /// `0x41 0xFF` / `0x40 0x40 0xBB` 等 9 条。
    ///
    /// **为什么要同时钉期望值**：只断言 `n <= len` 时，`min(len)` 兜底会让
    /// 「把 0xFF 当 lead」与正确实现都满足上界（两者都被夹到 len），lead 判定失去牙。
    /// 第 9 条 `[A×14, 0xFF]`（15 字节）正好区分：末字节 0xFF 是单字节 ⇒ 期望 15；
    /// 旧的 `>= 0x81` 会把它当 lead、跨过 15 字节上限而停在 14。
    /// 两条变异因此都会让本用例红：
    /// * lead 判定退回 `>= 0x81` ⇒ 第 9 条返回 14 ≠ 15；
    /// * 去掉末尾 `min(name.len())` ⇒ `[0x81]` 返回 2 ≠ 1。
    #[test]
    fn name_field_len_never_exceeds_input_len_on_raw_gbk_bytes() {
        let mut ascii14_then_ff = [0x41u8; 15];
        ascii14_then_ff[14] = 0xFF;
        let probes: [(&[u8], usize); 9] = [
            (&[0x81], 1),             // 孤立 lead（末尾）⇒ 无 min 时 end=2 > len=1
            (&[0x41, 0xFF], 2),       // 非法 0xFF 不是 lead，是单字节
            (&[0x40, 0x40, 0xBB], 3), // 两个 ASCII + 孤立 trail
            (&[0x80], 1),             // CP936 里 0x80 是单字节
            (&[0xFF], 1),             // 非法 0xFF 单字节
            (&[0xFF, 0x41], 2),
            (&[0x41, 0x81], 2),     // 孤立 lead 在末尾
            (&[0x81, 0x41], 2),     // lead + ASCII：宽度推进越过输入尾
            (&ascii14_then_ff, 15), // 末字节 0xFF ⇒ lead 判定的牙（旧实现给 14）
        ];
        for (probe, want) in probes {
            let n = name_field_len(probe);
            assert!(
                n <= probe.len(),
                "probe {probe:02X?} ⇒ n={n} > len={}（&name[..n] 会 panic）",
                probe.len()
            );
            assert_eq!(
                n, want,
                "probe {probe:02X?} 的截断长度必须为 {want}（实测 {n}）"
            );
        }
    }

    /// 改动前实现（`name.len().min(15)` 硬切），仅作 A2 等价基准：
    /// ≤15 字节时硬切与整段保留等价。
    fn legacy_body(players: &[(&str, i32, i32)]) -> Vec<u8> {
        let mut rows: Vec<(Vec<u8>, i32, i32)> = players
            .iter()
            .map(|&(chr_name, level, actor_id)| (gbk(chr_name), level, actor_id))
            .collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut body = vec![0u8; LEVEL_RANK_BODY_LEN];
        for (i, (name, level, actor_id)) in rows.iter().take(LEVEL_RANK_ROWS).enumerate() {
            let row = &mut body[i * LEVEL_RANK_ROW_LEN..(i + 1) * LEVEL_RANK_ROW_LEN];
            let n = name.len().min(LEVEL_RANK_NAME_LEN);
            row[0] = u8::try_from(n).expect("name_len ≤ 15 恒落 u8");
            row[1..1 + n].copy_from_slice(&name[..n]);
            row[16..20].copy_from_slice(&level.to_le_bytes());
            row[20..24].copy_from_slice(&actor_id.to_le_bytes());
        }
        body
    }

    /// A2：≤15 GBK 字节的所有名字，输出与改动前实现（`name.len().min(15)` 硬切）
    /// **整条 240 字节体逐字节相同**（13 条向量，含空名/ASCII/中文/混合）。
    #[test]
    fn level_rank_body_short_names_are_byte_identical_to_legacy() {
        let vectors = [
            ("", 1, 0x01),
            ("A", 2, 0x02),
            ("Hero", 3, 0x03),
            ("ABCDEFGHIJKLMNO", 4, 0x04), // 15 ASCII
            ("甲", 5, 0x05),
            ("一二", 6, 0x06),
            ("一二三四五六七", 7, 0x07),   // 14
            ("一二三四五六七A", 8, 0x08),  // 15
            ("ABCDEFGHIJKLM甲", 9, 0x09),  // 13 + 2
            ("AB一二三四五六", 10, 0x0A),  // 2 + 12
            ("玩家123456789", 11, 0x0B),   // 4 + 9
            ("~!@#$%^&*()_+-=", 12, 0x0C), // 14 ASCII
            ("甲AB乙", 13, 0x0D),
        ];
        for &(name, level, actor_id) in &vectors {
            assert!(
                gbk(name).len() <= LEVEL_RANK_NAME_LEN,
                "向量 {name:?} 必须 ≤15 GBK 字节"
            );
            assert_eq!(
                level_rank_body(&[(name, level, actor_id)]),
                legacy_body(&[(name, level, actor_id)]),
                "≤15 字节名字 {name:?} 的 240B 体必须与改动前逐字节相同"
            );
        }
        // 整批一起排（13 条 ≤10 行会被截到 10 行，仍须逐字节相同）。
        assert_eq!(level_rank_body(&vectors), legacy_body(&vectors));
    }

    /// 本卡**之前**的 `name_field_len`（lead 判定 `>= 0x81`、无 `min(len)`），
    /// 仅作 A2 等价基准。合法 GBK（`encoding_rs` 只产良构序列）永远不会出现
    /// `0xFF` / 孤立 lead，因此它与修复后的实现对**所有合法输入**必须等长。
    fn name_field_len_before_card(name: &[u8]) -> usize {
        let mut end = 0;
        while end < name.len() {
            let width = if name[end] >= 0x81 { 2 } else { 1 };
            if end + width > LEVEL_RANK_NAME_LEN {
                break;
            }
            end += width;
        }
        end
    }

    fn body_before_card(players: &[(&str, i32, i32)]) -> Vec<u8> {
        let mut rows: Vec<(Vec<u8>, i32, i32)> = players
            .iter()
            .map(|&(chr_name, level, actor_id)| (gbk(chr_name), level, actor_id))
            .collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut body = vec![0u8; LEVEL_RANK_BODY_LEN];
        for (i, (name, level, actor_id)) in rows.iter().take(LEVEL_RANK_ROWS).enumerate() {
            let row = &mut body[i * LEVEL_RANK_ROW_LEN..(i + 1) * LEVEL_RANK_ROW_LEN];
            let n = name_field_len_before_card(name);
            row[0] = u8::try_from(n).expect("name_len ≤ 15 恒落 u8");
            row[1..1 + n].copy_from_slice(&name[..n]);
            row[16..20].copy_from_slice(&level.to_le_bytes());
            row[20..24].copy_from_slice(&actor_id.to_le_bytes());
        }
        body
    }

    /// A2 穷举（reviewer-20 要求）：`ASCII × 0..=15` × `CJK × 0..=8` 的**所有**组合，
    /// 240 字节体必须与本卡之前的实现逐字节相同。
    ///
    /// 穷举里既有 ≤15 字节（硬切 = 整段保留）也有 >15 字节（回退到字符边界）的形态，
    /// 用来证明收紧 lead 判定 / 加 `min(len)` 没有改变任何**合法**输入的输出。
    #[test]
    fn level_rank_body_ascii_cjk_exhaustive_matches_legacy() {
        for ascii in 0..=15usize {
            for cjk in 0..=8usize {
                let name = format!("{}{}", "A".repeat(ascii), "一".repeat(cjk));
                let bytes = gbk(&name);
                assert_eq!(bytes.len(), ascii + 2 * cjk, "夹具长度自证");
                // 夹具是良构 GBK：不得含非法单字节 `0xFF`（否则旧的 `>=0x81`
                // 判定会与新实现分叉，等价比较失去意义）。
                assert!(
                    !bytes.contains(&0xFF),
                    "ascii={ascii} cjk={cjk} 的 GBK 夹具意外含 0xFF"
                );
                for level in [0i32, 1, 40] {
                    let players = [(name.as_str(), level, 0x2A)];
                    assert_eq!(
                        level_rank_body(&players),
                        body_before_card(&players),
                        "ascii={ascii} cjk={cjk} gbk_len={} level={level} \
                         的 240B 体必须与本卡之前逐字节相同",
                        bytes.len()
                    );
                }
            }
        }
    }

    /// A2 退化形态：无在线玩家 ⇒ 全 0 的 240B 空排行（不是 0 字节）。
    #[test]
    fn level_rank_body_empty_input_is_zero_filled() {
        assert_eq!(level_rank_body(&[]), vec![0u8; LEVEL_RANK_BODY_LEN]);
    }

    /// A2：帧头 = `page/1108/kind/0/0`；尾 = `EDCode(240B)`，解码回同一体。
    #[test]
    fn level_rank_frame_header_and_edcode_tail() {
        let players = [("甲", 30, 0x11), ("Beta", 20, 0x22)];
        let frame = level_rank_frame(0, LEVEL_RANK_KIND_HUMAN, &players);
        let cmd = CommandMessage::from_bytes(&frame).expect("12B 头");
        assert_eq!(cmd.ident, SM_LEVELRANK);
        assert_eq!(cmd.ident, 1108);
        assert_eq!(cmd.recog, 0, "Recog = page");
        assert_eq!(cmd.param, 0, "Param = kind");
        assert_eq!((cmd.tag, cmd.series), (0, 0));
        assert_eq!(frame.len(), 12 + edcode::encoded_len(LEVEL_RANK_BODY_LEN));
        assert_eq!(edcode::decode(&frame[12..]), level_rank_body(&players));

        let frame7 = level_rank_frame(7, LEVEL_RANK_KIND_HUMAN, &players);
        assert_eq!(CommandMessage::from_bytes(&frame7).unwrap().recog, 7);
        assert_eq!(CommandMessage::from_bytes(&frame7).unwrap().param, 0);
    }

    /// A1（装配点）：`enabled=false` 时帧集合与输入**逐字节相同**（不插任何帧）。
    #[test]
    fn level_rank_disabled_returns_enter_batch_verbatim() {
        let baseline = vec![
            CommandMessage::make(658, 0, 0, 0, 0).to_bytes().to_vec(),
            CommandMessage::make(50, 0x11, 0, 0, 0).to_bytes().to_vec(),
        ];
        let players = [("甲", 30, 0x11)];
        assert_eq!(
            append_level_rank(baseline.clone(), false, 0, LEVEL_RANK_KIND_HUMAN, &players),
            baseline,
            "关闭 ⇒ bodies 原样（A1 零变化）"
        );
        assert!(
            append_level_rank(Vec::new(), false, 0, LEVEL_RANK_KIND_HUMAN, &players).is_empty(),
            "退化形态：空批次 + 关闭 ⇒ 一帧不发"
        );
    }

    /// A3：只有**触发者自己的**登录批次追加 1108；另一在线会话的批次逐字节不变。
    #[test]
    fn level_rank_frame_goes_only_to_triggering_session_batch() {
        let players = [("甲", 30, 0x11), ("Beta", 20, 0x22)];
        let baseline_a = vec![
            CommandMessage::make(658, 0, 0, 0, 0).to_bytes().to_vec(),
            CommandMessage::make(50, 0x11, 0, 0, 0).to_bytes().to_vec(),
        ];
        let baseline_b = vec![
            CommandMessage::make(658, 0, 0, 0, 0).to_bytes().to_vec(),
            CommandMessage::make(50, 0x22, 0, 0, 0).to_bytes().to_vec(),
        ];
        // 生产接线：每个会话只在自己的登录点调用装配点 ⇒ 触发者 A 的批次多一帧；
        // B 的批次来自它自己的登录点，不经过这里。
        let a = append_level_rank(baseline_a.clone(), true, 0, LEVEL_RANK_KIND_HUMAN, &players);
        let b = baseline_b.clone();

        assert_eq!(a.len(), baseline_a.len() + 1);
        assert_eq!(a[..baseline_a.len()], baseline_a[..], "既有帧逐字节不变");
        assert_eq!(
            CommandMessage::from_bytes(a.last().unwrap()).unwrap().ident,
            SM_LEVELRANK
        );
        assert_eq!(b, baseline_b, "另一会话的帧集合逐字节不变");
        assert!(
            !b.iter()
                .any(|f| CommandMessage::from_bytes(f).map(|c| c.ident) == Some(SM_LEVELRANK)),
            "另一会话不得收到 1108"
        );
    }

    // ---- T-278（英雄排行 kind 4..=7；tier=L）----

    /// A1/A2：340B 布局（10 行 × 34B）+ 行序（level 降序、同级 master GBK 升序、
    /// 再按 hero GBK 升序）+ 空行 `master_len=0` 的补零规则。
    #[test]
    fn hero_rank_body_layout_and_order_match_contract() {
        let heroes = [
            ("师傅", "英雄甲", 33, 512), // GBK 4 + 6 字节
            ("Alpha", "B", 20, 2),
            ("Alpha", "A", 20, 3), // 同 level/master ⇒ hero GBK 升序
            ("", "无主", 1, 4),    // master 空 ⇒ 末行（level 最低）
        ];
        let body = hero_rank_body(&heroes);
        assert_eq!(HERO_RANK_BODY_LEN, 340);
        assert_eq!(body.len(), 340, "体恰 340 字节");

        // 第 0 行 = 33 级
        let row0 = &body[0..34];
        assert_eq!(
            row0[0],
            u8::try_from(gbk("师傅").len()).unwrap(),
            "master_len = GBK 字节数"
        );
        assert_eq!(&row0[1..5], gbk("师傅").as_slice());
        assert_eq!(&row0[5..15], &[0u8; 10], "master 右补 0 到 14B");
        assert_eq!(
            row0[15],
            u8::try_from(gbk("英雄甲").len()).unwrap(),
            "hero_len = GBK 字节数"
        );
        assert_eq!(&row0[16..22], gbk("英雄甲").as_slice());
        assert_eq!(&row0[22..30], &[0u8; 8], "hero 右补 0 到 14B");
        assert_eq!(u16::from_le_bytes(row0[30..32].try_into().unwrap()), 33);
        assert_eq!(u16::from_le_bytes(row0[32..34].try_into().unwrap()), 512);

        // 第 1/2 行 = 同为 20 级且 master 相同 ⇒ hero GBK 升序（A 先于 B）
        let row1 = &body[34..68];
        let row2 = &body[68..102];
        assert_eq!(row1[15], 1);
        assert_eq!(&row1[16..17], b"A");
        assert_eq!(u16::from_le_bytes(row1[32..34].try_into().unwrap()), 3);
        assert_eq!(row2[15], 1);
        assert_eq!(&row2[16..17], b"B");
        assert_eq!(u16::from_le_bytes(row2[32..34].try_into().unwrap()), 2);

        // 第 3 行 = 空 master（level 最低）：master_len=0，hero 仍可读
        let row3 = &body[102..136];
        assert_eq!(row3[0], 0, "空行以 master_len=0 判空");
        assert_eq!(row3[15], u8::try_from(gbk("无主").len()).unwrap());
        assert_eq!(u16::from_le_bytes(row3[30..32].try_into().unwrap()), 1);

        // 其余 6 行全 0
        assert!(body[136..].iter().all(|b| *b == 0), "不足 10 行补全 0 空行");
    }

    /// A5：空输入 = 10 个零行（340B，不是 0 字节）；12 条只取前 10 行。
    #[test]
    fn hero_rank_body_empty_input_is_zero_filled_and_takes_top_ten() {
        assert_eq!(
            hero_rank_body(&[]),
            vec![0u8; HERO_RANK_BODY_LEN],
            "空榜 = 340B 零行"
        );
        let names: Vec<String> = (0..12).map(|i| format!("M{i:02}")).collect();
        let heroes: Vec<(&str, &str, u16, u16)> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                (
                    n.as_str(),
                    "H",
                    u16::try_from(100 - i).unwrap(),
                    u16::try_from(i).unwrap(),
                )
            })
            .collect();
        let body = hero_rank_body(&heroes);
        assert_eq!(body.len(), 340);
        for i in 0..10usize {
            let row = &body[i * HERO_RANK_ROW_LEN..(i + 1) * HERO_RANK_ROW_LEN];
            assert_eq!(row[0], 3, "Mxx 名 3 字节");
            assert_eq!(&row[1..4], format!("M{i:02}").as_bytes());
            assert_eq!(
                u16::from_le_bytes(row[30..32].try_into().unwrap()),
                u16::try_from(100 - i).unwrap()
            );
            assert_eq!(
                u16::from_le_bytes(row[32..34].try_into().unwrap()),
                u16::try_from(i).unwrap()
            );
        }
    }

    /// A6：master / hero 名都按 14 字节字符边界截断，不留半个汉字；恰 14 字节整段保留。
    #[test]
    fn hero_rank_body_truncates_names_on_char_boundary_at_fourteen() {
        let master = "一二三四五六七八"; // 16 GBK 字节
        let hero = "一二三四五六七A"; // 15 GBK 字节
        assert_eq!(gbk(master).len(), 16);
        assert_eq!(gbk(hero).len(), 15);
        let body = hero_rank_body(&[(master, hero, 1, 3)]);
        assert_eq!(body[0], 14, "master 第 15 字节是 lead ⇒ 回退到 14");
        assert_eq!(&body[1..15], &gbk(master)[..14], "只保留 7 个完整汉字");
        assert_eq!(body[15], 14, "hero 15 字节 > 14 ⇒ 回退到 14");
        assert_eq!(&body[16..30], &gbk(hero)[..14]);
        assert_eq!(&body[30..32], &1u16.to_le_bytes());
        assert_eq!(&body[32..34], &3u16.to_le_bytes());
        assert!(body[34..].iter().all(|b| *b == 0));

        // 关键分叉：ASCII + 7 汉字 = 15 字节，第 14 字节落在汉字中间。
        // 字符边界实现 ⇒ 13 字节（A + 6 汉字）；按字节硬切 ⇒ 14（半个汉字）。
        let mixed = "A一二三四五六七"; // 1 + 14 = 15 GBK 字节
        assert_eq!(gbk(mixed).len(), 15);
        let body = hero_rank_body(&[(mixed, mixed, 3, 5)]);
        assert_eq!(body[0], 13, "第 14 字节是 lead ⇒ 回退到 13，不留半个汉字");
        assert_eq!(&body[1..14], &gbk(mixed)[..13], "A + 6 个完整汉字");
        assert_eq!(body[14], 0, "master 右侧补 0");
        assert_eq!(body[15], 13, "hero 同口径");
        assert_eq!(&body[16..29], &gbk(mixed)[..13]);
        assert_eq!(body[29], 0, "hero 右侧补 0");

        // 恰好 14 字节（7 汉字）整段保留，不触发回退。
        let exact = "一二三四五六七";
        assert_eq!(gbk(exact).len(), 14);
        let body = hero_rank_body(&[(exact, exact, 2, 4)]);
        assert_eq!(body[0], 14);
        assert_eq!(&body[1..15], gbk(exact).as_slice());
        assert_eq!(body[15], 14);
        assert_eq!(&body[16..30], gbk(exact).as_slice());
    }

    /// A3：英雄帧头 = `page/1108/kind/0/0`；尾 = `EDCode(340B)`，解码回同一体。
    #[test]
    fn hero_rank_frame_header_and_edcode_tail() {
        let heroes = [("师傅", "英雄", 60, 7)];
        let frame = hero_rank_frame(5, 6, &heroes);
        let cmd = CommandMessage::from_bytes(&frame).expect("12B 头");
        assert_eq!(cmd.ident, SM_LEVELRANK);
        assert_eq!((cmd.recog, cmd.param), (5, 6), "Recog=page / Param=kind");
        assert_eq!((cmd.tag, cmd.series), (0, 0));
        assert_eq!(frame.len(), 12 + edcode::encoded_len(HERO_RANK_BODY_LEN));
        let decoded = edcode::decode(&frame[12..]);
        assert_eq!(decoded.len(), HERO_RANK_BODY_LEN);
        assert_eq!(decoded, hero_rank_body(&heroes));
    }

    /// A3/A4：kind 分发：`0..=3` 走 240B（逐字节等于旧 `level_rank_frame`），
    /// `4..=7` 走 340B，`8`/负 page ⇒ `None`（零帧）。
    #[test]
    fn level_rank_reply_dispatches_kind_and_keeps_240b_byte_identical() {
        let players = [("甲", 30, 0x11), ("Beta", 20, 0x22)];
        let heroes = [("师傅", "英雄", 33, 512)];
        for kind in 0u16..=3 {
            let got = level_rank_reply(7, kind, &players, &heroes).expect("人物 kind 合法");
            assert_eq!(
                got,
                level_rank_frame(7, kind, &players),
                "kind={kind} 240B 路径逐字节不变"
            );
            assert_eq!(edcode::decode(&got[12..]).len(), LEVEL_RANK_BODY_LEN);
        }
        for kind in 4u16..=7 {
            let got = level_rank_reply(7, kind, &players, &heroes).expect("英雄 kind 合法");
            assert_eq!(
                got,
                hero_rank_frame(7, kind, &heroes),
                "kind={kind} 走 340B"
            );
            assert_eq!(edcode::decode(&got[12..]).len(), HERO_RANK_BODY_LEN);
        }
        assert!(
            level_rank_reply(0, 8, &players, &heroes).is_none(),
            "kind=8 ⇒ 零帧"
        );
        assert!(
            level_rank_reply(-1, 0, &players, &heroes).is_none(),
            "page<0 ⇒ 零帧"
        );
    }

    // ===== G3 在线人数门（`PlayObject.cs:1376-1383` 的 `OnlineUserFull`；卡 `openmir2-userlogon-login-gates`）=====

    /// **G3 命中牙**：`PlayObjectCount > TestServerUserLimit && Permission < 2` ⇒ 两条红
    /// `SysMsg`（槽 4/5，`MsgColor.Red` 0xFF/0x38 ⇒ `Param = 0x38FF`）+ `emergency_close`；
    /// 两条 100 帧落在**尾段**（`frames_split().1`，sysmsg 优先级 `(byte)RM_SYSMESSAGE=188`），
    /// 且槽 4 紧邻槽 5 之前（oracle `:1376` → `:1379` 的入队序）。
    ///
    /// 红检（实测）：删 `base.emergency_close = true;` ⇒ flag 断言红；把 `>` 变异成 `>=` ⇒
    /// `g3_silent_at_exact_limit` 红；把 `< 2` 变异成 `<= 2` ⇒ `g3_silent_when_permission_ge_2` 红。
    #[test]
    fn g3_over_limit_low_permission_fires_two_red_sysmsgs() {
        let conf = GameSvrConf::from_bytes(b"[Server]\nTestServerUserLimit=2\n");
        let strings = crate::strings::StringConf::defaults();
        let mut base = EnterWorldInputs {
            actor_id: 7,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: Some(&conf),
            bonus_abil: None,
            soft_version_date: 120020522,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: Some(&strings),
            show_name: None,
            logon: None,
            ability: None,
            green_msg: (0xDB, 0xFF),
            test_server: false,
            service_mode: false,
            pay_ment: 0,
            play_object_count: 3,
            permission: 0,
            red_msg: (0xFF, 0x38),
            blue_msg: (0xFF, 0xFC),
            abil_level: 1,
            deny_logon_hit: None,
        };
        let _warns = apply(&mut base, &wx);
        assert!(base.emergency_close, "门命中 ⇒ BoEmergencyClose");
        let t4 = gbk("可允许的玩家数量已满");
        let t5 = gbk("连接被强行中断!!!");
        assert_eq!(base.login_sys_msgs.text(4), Some(t4.as_slice()));
        assert_eq!(base.login_sys_msgs.text(5), Some(t5.as_slice()));
        let (before, after) = base.frames_split();
        assert!(
            !before
                .iter()
                .any(|f| CommandMessage::from_bytes(f).unwrap().ident == 100),
            "登录 SysMsg 全在尾段（优先级 188，晚于 RM_TURN 的一切）"
        );
        let expected4 = crate::smframe::sm_sysmessage(7, 0xFF, 0x38, &t4);
        let expected5 = crate::smframe::sm_sysmessage(7, 0xFF, 0x38, &t5);
        let pos = |v: &[Vec<u8>], pat: &[u8]| v.iter().position(|f| f.as_slice() == pat);
        let (p4, p5) = (pos(&after, &expected4), pos(&after, &expected5));
        assert!(p4.is_some(), "尾段必须含 OnlineUserFull 原文帧（逐字节）");
        assert!(p5.is_some(), "尾段必须含 ForceDisConnect 原文帧（逐字节）");
        assert_eq!(
            p4.unwrap().abs_diff(p5.unwrap()),
            1,
            "两条紧邻（同优先级 188 的出队序由 .NET 四叉堆复刻决定，不复核 FIFO）"
        );
        assert_eq!(
            CommandMessage::from_bytes(&after[p4.unwrap()])
                .unwrap()
                .param,
            0x38FF_u16,
            "红字色词 Param = make_word(0xFF, 0x38)"
        );
    }

    /// **G3 边界负例**：`PlayObjectCount == TestServerUserLimit` ⇒ **不**触发
    /// （oracle `>` 严格大于；把 `>` 变异成 `>=` ⇒ 本牙必红）。
    #[test]
    fn g3_silent_at_exact_limit() {
        let conf = GameSvrConf::from_bytes(b"[Server]\nTestServerUserLimit=2\n");
        let strings = crate::strings::StringConf::defaults();
        let mut base = EnterWorldInputs::default();
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: Some(&conf),
            bonus_abil: None,
            soft_version_date: 120020522,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: Some(&strings),
            show_name: None,
            logon: None,
            ability: None,
            green_msg: (0xDB, 0xFF),
            test_server: false,
            service_mode: false,
            pay_ment: 0,
            play_object_count: 2,
            permission: 0,
            red_msg: (0xFF, 0x38),
            blue_msg: (0xFF, 0xFC),
            abil_level: 1,
            deny_logon_hit: None,
        };
        let _ = apply(&mut base, &wx);
        assert!(!base.emergency_close, "恰等界不触发");
        assert_eq!(base.login_sys_msgs.text(4), None);
        assert_eq!(base.login_sys_msgs.text(5), None);
        let (_, after) = base.frames_split();
        assert_eq!(
            after
                .iter()
                .filter(|f| CommandMessage::from_bytes(f).unwrap().ident == 100)
                .count(),
            1,
            "只有常发的 StartChangeAttackModeHelp 一条 100"
        );
    }

    /// **G3 权限负例**：`Permission == 2`（压测号提权口径）⇒ **不**触发
    /// （把 `< 2` 变异成 `<= 2` ⇒ 本牙必红）。
    #[test]
    fn g3_silent_when_permission_ge_2() {
        let conf = GameSvrConf::from_bytes(b"[Server]\nTestServerUserLimit=2\n");
        let strings = crate::strings::StringConf::defaults();
        let mut base = EnterWorldInputs::default();
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: Some(&conf),
            bonus_abil: None,
            soft_version_date: 120020522,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: Some(&strings),
            show_name: None,
            logon: None,
            ability: None,
            green_msg: (0xDB, 0xFF),
            test_server: false,
            service_mode: false,
            pay_ment: 0,
            play_object_count: 3,
            permission: 2,
            red_msg: (0xFF, 0x38),
            blue_msg: (0xFF, 0xFC),
            abil_level: 1,
            deny_logon_hit: None,
        };
        let _ = apply(&mut base, &wx);
        assert!(!base.emergency_close, "权限 ≥ 2 豁免");
        assert_eq!(base.login_sys_msgs.text(4), None);
        assert_eq!(base.login_sys_msgs.text(5), None);
    }

    /// **G3 退化形态**：`Server.conf` 缺失 ⇒ 门跳过（登记；复用既有 conf-None 警示一支，
    /// 文本含「G3 在线人数门同跳过」）。绝不猜 `TestServerUserLimit`。
    #[test]
    fn g3_conf_missing_skips_and_registers() {
        let strings = crate::strings::StringConf::defaults();
        let mut base = EnterWorldInputs::default();
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: None,
            bonus_abil: None,
            soft_version_date: 120020522,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: Some(&strings),
            show_name: None,
            logon: None,
            ability: None,
            green_msg: (0xDB, 0xFF),
            test_server: false,
            service_mode: false,
            pay_ment: 0,
            play_object_count: 999_999,
            permission: 0,
            red_msg: (0xFF, 0x38),
            blue_msg: (0xFF, 0xFC),
            abil_level: 1,
            deny_logon_hit: None,
        };
        let warns = apply(&mut base, &wx);
        assert!(!base.emergency_close, "conf 缺失 ⇒ 门不置位");
        assert_eq!(base.login_sys_msgs.text(4), None);
        assert!(
            warns.iter().any(|w| w.contains("G3 在线人数门同跳过")),
            "conf-None 登记必须提及 G3：{warns:?}"
        );
    }

    /// **F1 回归牙（reviewer 2026-11-28）**：谓词命中且 `String.conf` 缺（strings=None）⇒
    /// `emergency_close` **仍置位**（oracle PlayObject.cs:1381-1382 无条件）、两条正文 None
    /// （槽位照占堆、不产帧——既有槽 0-3 缺省约定）。conf=None 走既有 conf-None 登记支，与本牙无关。
    ///
    /// 红检（实测）：把 `base.emergency_close = true;` 挪回 `if let Some(strings)` 里 ⇒ 本牙必红
    /// （那正是被驳回的 F1 缺陷形态：「conf 在 / String.conf 缺」不踢人）。
    #[test]
    fn g3_flag_set_even_when_strings_missing() {
        let conf = GameSvrConf::from_bytes(b"[Server]\nTestServerUserLimit=2\n");
        let mut base = EnterWorldInputs {
            actor_id: 9,
            ..EnterWorldInputs::default()
        };
        let wx = WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: Some(&conf),
            bonus_abil: None,
            soft_version_date: 120020522,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: None,
            show_name: None,
            logon: None,
            ability: None,
            green_msg: (0xDB, 0xFF),
            test_server: false,
            service_mode: false,
            pay_ment: 0,
            play_object_count: 3,
            permission: 0,
            red_msg: (0xFF, 0x38),
            blue_msg: (0xFF, 0xFC),
            abil_level: 1,
            deny_logon_hit: None,
        };
        let _ = apply(&mut base, &wx);
        assert!(base.emergency_close, "谓词命中 ⇒ 踢人不依赖 String.conf");
        assert_eq!(base.login_sys_msgs.text(4), None);
        assert_eq!(base.login_sys_msgs.text(5), None);
    }

    // ===== G1 版本比对踢人（`PlayObject.cs:1322-1331` 的 `SoftVersionDate`；卡 `openmir2-userlogon-login-gates`）=====

    /// G1 夹具：`[Setup] SoftVersionDate=20020522`（部署件缺省）；`pay_ment=3`（free_play 作
    /// 「截断与否」的下游证人）、`ability Some`（52 = opc-66 指定证人）、`logon Some`
    /// （51/213 = **门前**证人——oracle 的 RM_LOGON 在版本门之前已发出，踢人不回撤）。
    #[allow(clippy::too_many_arguments)]
    fn g1_wx_inputs<'a>(
        conf: &'a GameSvrConf,
        strings: &'a crate::strings::StringConf,
        catalog: &'a game_svr::ability::StdItemCatalog,
        abil: &'a Ability,
        bonus: &'a NakedAbility,
        soft_version_date: i32,
        pay_ment: i32,
        abil_level: u8,
    ) -> WorldFrameInputs<'a> {
        let a = AbilityInputs {
            catalog,
            abil,
            bonus_abil: bonus,
            bonus_tick_hit: 20,
            bonus_tick_speed: 35,
            use_items: None,
            bag_items: None,
            magics: None,
            magic_table: None,
            gold: 0,
            client_ability_layout: false,
        };
        WorldFrameInputs {
            flag: None,
            map_desc: None,
            conf: Some(conf),
            bonus_abil: None,
            soft_version_date,
            game_gold: 0,
            game_point: 0,
            job: 0,
            bonus_point: 0,
            game_time: None,
            strings: Some(strings),
            show_name: None,
            logon: Some(LogonInputs {
                feature: FeatureInputs {
                    dress_shape: Some(1),
                    weapon_shape: Some(0),
                    gender: 0,
                    hair: 0,
                    on_horse: false,
                    horse_type: 0,
                    dress_eff_type: 0,
                },
                char_status: 0,
                allow_group: false,
                attack_mode: 0,
            }),
            ability: Some(a),
            green_msg: (0xDB, 0xFF),
            test_server: false,
            service_mode: false,
            pay_ment,
            play_object_count: 0,
            abil_level,
            deny_logon_hit: None,
            permission: 0,
            red_msg: (0xFF, 0x38),
            blue_msg: (0xFF, 0xFC),
        }
    }

    /// **G1 踢人截断牙**：`20020521 < 20020522` ⇒ 三条红（槽 6/7/8，字节精确）+
    /// `emergency_close` + **截断**——52 **不在产出里**（opc-66 指定面）、free_play/攻击模式
    /// 文本槽被守卫（text(3)/text(0) None）、而**门前**的 658/51/213 照发（RM_LOGON 先于门）。
    /// 红检（实测）：删 smframe 截断 `return` ⇒ 本牙必红（help/free_play 帧重现）。
    #[test]
    fn g1_kick_truncates_rest_of_logon() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs {
            actor_id: 9,
            ..EnterWorldInputs::default()
        };
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 20020521, 3, 1);
        let _ = apply(&mut base, &wx);
        assert_eq!(base.version_gate, VersionGateHit::SoftVersionKick);
        assert!(base.emergency_close, "G1 命中 ⇒ BoEmergencyClose");
        let t6 = gbk("游戏版本错误!!!");
        let t7 = gbk("请到网站上下载最新版本游戏客户端软件。");
        let t8 = gbk("连接被强行中断!!!");
        assert_eq!(base.login_sys_msgs.text(6), Some(t6.as_slice()));
        assert_eq!(base.login_sys_msgs.text(7), Some(t7.as_slice()));
        assert_eq!(base.login_sys_msgs.text(8), Some(t8.as_slice()));
        assert_eq!(
            base.login_sys_msgs.text(9),
            None,
            "G1 命中 ⇒ G2 不判定（互斥）"
        );
        assert_eq!(
            base.login_sys_msgs.text(3),
            None,
            "截断 ⇒ free_play 文本不填"
        );
        assert_eq!(
            base.login_sys_msgs.attack_mode, None,
            "截断 ⇒ 攻击模式文本不填"
        );
        let (before, after) = base.frames_split();
        let bi = idents(&before);
        assert!(bi.contains(&658), "门前：658 照发");
        assert!(bi.contains(&50), "门前：SM_LOGON(50) 照发");
        assert!(bi.contains(&213), "门前：SM_ATTACKMODE 照发");
        assert!(
            !idents(&base.frames()).contains(&52),
            "opc-66 指定面：截断 ⇒ 52 不在（全）产出里"
        );
        let e6 = crate::smframe::sm_sysmessage(9, 0xFF, 0x38, &t6);
        let e7 = crate::smframe::sm_sysmessage(9, 0xFF, 0x38, &t7);
        let e8 = crate::smframe::sm_sysmessage(9, 0xFF, 0x38, &t8);
        let pos = |v: &[Vec<u8>], pat: &[u8]| v.iter().position(|f| f.as_slice() == pat);
        let (p6, p7, p8) = (pos(&after, &e6), pos(&after, &e7), pos(&after, &e8));
        assert!(
            p6.is_some() && p7.is_some() && p8.is_some(),
            "三条红逐字节在尾段"
        );
        assert_eq!(p6.unwrap().abs_diff(p7.unwrap()), 1);
        assert_eq!(p7.unwrap().abs_diff(p8.unwrap()), 1, "三红紧邻（堆序）");
        let help = gbk(crate::strings::DEFAULT_START_CHANGE_ATTACK_MODE_HELP);
        let e_help = crate::smframe::sm_sysmessage(9, 0xDB, 0xFF, &help);
        assert!(
            pos(&after, &e_help).is_none(),
            "截断 ⇒ 无条件的 CTRL-H 槽不入队（help 帧不得重现）"
        );
        let fp = gbk(crate::strings::DEFAULT_NOW_IS_FREE_PLAY_MODE);
        let e_fp = crate::smframe::sm_sysmessage(9, 0xDB, 0xFF, &fp);
        assert!(pos(&after, &e_fp).is_none(), "截断 ⇒ free_play 帧不产");
    }

    /// **G1 负例（现网真客户端）**：`120020522 ≥ 20020522` ⇒ 门静默、不截断——52 在产出里
    /// （与踢人牙互为反例组）、free_play/help 槽照产。
    #[test]
    fn g1_negative_current_client_not_kicked() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs {
            actor_id: 9,
            ..EnterWorldInputs::default()
        };
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 120020522, 3, 1);
        let _ = apply(&mut base, &wx);
        assert_eq!(base.version_gate, VersionGateHit::None);
        assert!(!base.emergency_close);
        assert_eq!(base.login_sys_msgs.text(6), None);
        assert_eq!(
            base.login_sys_msgs.text(3),
            Some(gbk(crate::strings::DEFAULT_NOW_IS_FREE_PLAY_MODE).as_slice())
        );
        assert!(
            idents(&base.frames()).contains(&52),
            "不截断 ⇒ 52 在产出里（踢人牙的反例组）"
        );
        let help = gbk(crate::strings::DEFAULT_START_CHANGE_ATTACK_MODE_HELP);
        let e_help = crate::smframe::sm_sysmessage(9, 0xDB, 0xFF, &help);
        assert!(
            base.frames()
                .iter()
                .any(|f| f.as_slice() == e_help.as_slice()),
            "不截断 ⇒ 无条件 CTRL-H 槽照产"
        );
    }

    /// **G1 边界负例**：`SoftVersionDate == Config.SoftVersionDate` ⇒ 严格 `<` **不**触发
    /// （把 `<` 变异成 `<=` ⇒ 本牙必红）。
    #[test]
    fn g1_boundary_equal_version_not_kicked() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs::default();
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 20020522, 3, 1);
        let _ = apply(&mut base, &wx);
        assert_eq!(base.version_gate, VersionGateHit::None);
        assert!(!base.emergency_close);
        assert_eq!(base.login_sys_msgs.text(6), None);
    }

    // ===== G2 老客户端分支（`PlayObject.cs:1332-1341` 的 `SoftVersionDateEx`；卡 `openmir2-userlogon-login-gates`）=====

    /// **G2 通过支牙（缺省部署）**：门槛 0（「无版本要求」部署 ⇒ G1 静默、G2 可达——门槛
    /// 20020522 下 version-0 客户端先被 G1 踢出）+ 版本 0 + 两开关 true ⇒ 蓝 9 + 红 10（蓝字
    /// Param = make_word(0xFF, 0xFC)），**不截断、不断连**——52 在产出里、emergency=false。
    /// 红检（实测）：`can_old_client_logon` 取反/蓝色词改红 ⇒ 本牙必红。
    #[test]
    fn g2_pass_emits_blue_and_red_without_truncation() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=0\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs {
            actor_id: 11,
            ..EnterWorldInputs::default()
        };
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 0, 3, 1);
        let _ = apply(&mut base, &wx);
        assert_eq!(base.version_gate, VersionGateHit::OldClientPass);
        assert!(!base.emergency_close, "通过支不置 BoEmergencyClose");
        let t9 = gbk("您现在使用的客户端软件版本太老了，大量的游戏效果新将无法使用。");
        let t10 = gbk("为了更好的进行游戏，请下载最新的客户端软件!!!");
        assert_eq!(base.login_sys_msgs.text(9), Some(t9.as_slice()));
        assert_eq!(base.login_sys_msgs.text(10), Some(t10.as_slice()));
        for slot in [11u8, 12, 13] {
            assert_eq!(base.login_sys_msgs.text(slot), None, "通过支无踢人三条");
        }
        let after = base.frames();
        assert!(idents(&after).contains(&52), "通过支不截断 ⇒ 52 在产出里");
        let e9 = crate::smframe::sm_sysmessage(11, 0xFF, 0xFC, &t9);
        assert!(
            after.iter().any(|f| f.as_slice() == e9.as_slice()),
            "蓝字 Param = make_word(0xFF, 0xFC)（槽 9）"
        );
        let e10 = crate::smframe::sm_sysmessage(11, 0xFF, 0x38, &t10);
        let pos = |v: &[Vec<u8>], pat: &[u8]| v.iter().position(|f| f.as_slice() == pat);
        let (p9, p10) = (pos(&after, &e9), pos(&after, &e10));
        assert!(p9.is_some() && p10.is_some(), "两条逐字节在产出里");
        assert_eq!(
            p9.unwrap().abs_diff(p10.unwrap()),
            1,
            "蓝紧邻红（oracle :1334→:1335）"
        );
    }

    /// **G2 踢人支牙**：`CanOldClientLogon=FALSE` ⇒ 五条（9..=13）+ emergency + **截断**
    /// ——52 不在产出里、help/free_play 帧不重现、攻击模式文本不填。红检：`!can_old_client_logon`
    /// 取反 ⇒ 本牙必红（变通过支）。
    #[test]
    fn g2_kick_truncates_rest_of_logon() {
        let conf =
            GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=0\nCanOldClientLogon=FALSE\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs {
            actor_id: 11,
            ..EnterWorldInputs::default()
        };
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 0, 3, 1);
        let _ = apply(&mut base, &wx);
        assert_eq!(base.version_gate, VersionGateHit::OldClientKick);
        assert!(base.emergency_close, "踢人支 ⇒ BoEmergencyClose");
        for slot in [9u8, 10, 11, 12, 13] {
            assert!(base.login_sys_msgs.text(slot).is_some(), "槽 {slot} 有正文");
        }
        assert_eq!(base.login_sys_msgs.text(3), None, "截断 ⇒ free_play 不填");
        assert_eq!(
            base.login_sys_msgs.attack_mode, None,
            "截断 ⇒ 攻击模式文本不填"
        );
        assert!(
            !idents(&base.frames()).contains(&52),
            "截断 ⇒ 52 不在产出里"
        );
        let help = gbk(crate::strings::DEFAULT_START_CHANGE_ATTACK_MODE_HELP);
        let e_help = crate::smframe::sm_sysmessage(11, 0xDB, 0xFF, &help);
        assert!(
            !base
                .frames()
                .iter()
                .any(|f| f.as_slice() == e_help.as_slice()),
            "截断 ⇒ help 帧不重现"
        );
    }

    /// **G2 静默牙**：`OldClientShowHiLevel=FALSE` ⇒ 门整支跳过（无 9/10、不截断、不断连）。
    /// 红检：丢 `conf.old_client_show_hi_level` 守卫 ⇒ 本牙必红。
    #[test]
    fn g2_silent_when_show_hi_level_off() {
        let conf =
            GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=0\nOldClientShowHiLevel=FALSE\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs::default();
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 0, 3, 1);
        let _ = apply(&mut base, &wx);
        assert_eq!(base.version_gate, VersionGateHit::None);
        assert!(!base.emergency_close);
        assert_eq!(base.login_sys_msgs.text(9), None);
        assert_eq!(base.login_sys_msgs.text(10), None);
        assert!(idents(&base.frames()).contains(&52), "门静默 ⇒ 不截断");
    }

    /// **G2 非零版本负例**：`SoftVersionDate != 0`（现网真客户端 120020522）⇒ `== 0` 门不命中
    /// （把 `== 0` 变异成 `>= 0` ⇒ 本牙必红）。
    #[test]
    fn g2_negative_nonzero_version_not_old_client() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=0\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs::default();
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 120_020_522, 3, 1);
        let _ = apply(&mut base, &wx);
        assert_eq!(base.version_gate, VersionGateHit::None);
        assert!(!base.emergency_close);
        assert_eq!(base.login_sys_msgs.text(9), None);
        assert_eq!(base.login_sys_msgs.text(13), None);
    }

    // ===== G4 体验模式块（`PlayObject.cs:1402-1415` 的 `TryPlayMode`；卡 `openmir2-userlogon-login-gates`）=====

    /// **G4 通过/上限牙**：`pay_ment=1`（门槛：TestServer/ServiceMode 均关）⇒ 蓝…
    /// 更正：槽 14 = YouNowIsTryPlayMode **红字** + `GoldMax` 覆盖 Some(100000)；等级 1 ≤ 7
    /// ⇒ 无踢支、不截断（52 在产出里）。红检：删 `try_mode_gold_cap` 置位 ⇒ 本牙必红。
    #[test]
    fn g4_pay_ment_one_caps_gold_and_notices() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs::default();
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 120020522, 1, 1);
        let _ = apply(&mut base, &wx);
        assert_eq!(base.try_mode_gold_cap, Some(100000));
        let t14 = gbk(crate::strings::DEFAULT_YOU_NOW_IS_TRY_PLAY_MODE);
        assert_eq!(base.login_sys_msgs.text(14), Some(t14.as_slice()));
        let e14 = crate::smframe::sm_sysmessage(0, 0xFF, 0x38, &t14);
        assert!(
            base.frames().iter().any(|f| f.as_slice() == e14.as_slice()),
            "槽 14 帧在产出里（入队门证人）"
        );
        assert_eq!(base.login_sys_msgs.text(15), None);
        assert_eq!(base.login_sys_msgs.text(16), None);
        assert!(!base.emergency_close);
        assert!(
            idents(&base.frames()).contains(&52),
            "无 return ⇒ 52 在产出里"
        );
        assert_eq!(
            base.login_sys_msgs.text(3),
            None,
            "PayMent≠3 ⇒ free_play 不填"
        );
    }

    /// **G4 踢人支牙**：`Abil.Level 8 > TryModeLevel 7` ⇒ 两条**硬编码**红（字节精确）+
    /// emergency；**无 return** ⇒ 52 仍在产出里（与 G1/G2 的截断相反）。
    /// 红检：删 emergency 置位 / `>` 变异 `>=` ⇒ 本牙（或边界牙）必红。
    #[test]
    fn g4_kick_over_level_no_return() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs::default();
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 120020522, 1, 8);
        let _ = apply(&mut base, &wx);
        assert!(base.try_mode_kick);
        assert!(base.emergency_close);
        let t15 = gbk("测试状态可以使用到第 7");
        let t16 = gbk("链接中断，请到以下地址获得收费相关信息。(https://www.mir2.com)");
        assert_eq!(base.login_sys_msgs.text(15), Some(t15.as_slice()));
        assert_eq!(base.login_sys_msgs.text(16), Some(t16.as_slice()));
        assert!(
            idents(&base.frames()).contains(&52),
            "无 return ⇒ 52 仍在产出里"
        );
    }

    /// **G4 边界牙**：`Abil.Level == TryModeLevel(7)` ⇒ 严格 `>` **不**踢
    /// （把 `>` 变异成 `>=` ⇒ 本牙必红）。
    #[test]
    fn g4_boundary_level_equal_no_kick() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs::default();
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 120020522, 1, 7);
        let _ = apply(&mut base, &wx);
        assert!(!base.try_mode_kick);
        assert!(!base.emergency_close);
        assert_eq!(base.login_sys_msgs.text(15), None);
        assert_eq!(base.login_sys_msgs.text(16), None);
        assert_eq!(
            base.try_mode_gold_cap,
            Some(100000),
            "上限改写与踢支无关（分支内无条件）"
        );
    }

    /// **G4 死支牙（opc-66 ①）**：现部署 `TestServer=TRUE` ⇒ PayMent 强制 3 ⇒ 分支不进入
    /// （pay_ment 输入即便为 1 也被覆盖）。配置面可达即 faithful——本牙钉死部署死支形态。
    /// 红检：`pay_ment == 1` 变异 `>= 1` ⇒ 本牙必红。
    #[test]
    fn g4_dead_in_testserver_deployment() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");
        let strings = crate::strings::StringConf::defaults();
        let catalog = game_svr::ability::StdItemCatalog::new();
        let abil = Ability::default();
        let bonus = rec_naked();
        let mut base = EnterWorldInputs::default();
        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 120020522, 1, 8);
        // test_server=true ⇒ PayMent 覆盖 3（apply 内同源强制）。
        let wx = WorldFrameInputs {
            test_server: true,
            ..wx
        };
        let _ = apply(&mut base, &wx);
        assert_eq!(base.try_mode_gold_cap, None, "部署死支 ⇒ 分支不进入");
        assert_eq!(base.login_sys_msgs.text(14), None);
        assert!(!base.try_mode_kick);
        assert!(!base.emergency_close);
        assert_eq!(
            base.login_sys_msgs.text(3),
            Some(gbk(crate::strings::DEFAULT_NOW_IS_FREE_PLAY_MODE).as_slice()),
            "覆盖后 PayMent=3 ⇒ free_play 照发"
        );
    }

    // ===== G5 deny-logon lists (Base.cs:3387-3405) =====

    /// **G5 dead-structure tooth (BUG-REPLICA reverse)**: populated lists + exact
    /// matches => check_deny_logon still None (oracle compare bodies commented out).

    #[test]

    fn g5_deny_hit_never_fires_even_with_populated_lists() {
        let lists = DenyLogonLists {
            ip_addr: vec!["127.0.0.1".into(), "10.0.0.9".into()],

            account: vec!["hero".into()],

            chr_name: vec!["hero".into()],
        };

        assert_eq!(
            check_deny_logon(&lists, "127.0.0.1", "hero", "hero"),
            None,
            "compare bodies commented => always None (BUG-REPLICA)"
        );
    }

    /// **G5 load tooth**: loader reads NO files (oracle load bodies commented out).

    #[test]

    fn g5_load_reads_no_files() {
        let lists = load_deny_logon_lists("Envir");

        assert!(lists.ip_addr.is_empty());

        assert!(lists.account.is_empty());

        assert!(lists.chr_name.is_empty());
    }

    /// **G5 hit-wiring tooth**: wx.deny_logon_hit = Some(Account) (test-injected; production
    /// always None) => slot 18 one red + emergency + frames still complete (G5 at :1434,
    /// all login frames already enqueued => 52 present) + slots 17/19 None (else-if).

    #[test]

    fn g5_hit_account_wires_one_red_and_full_frames() {
        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");

        let strings = crate::strings::StringConf::defaults();

        let catalog = game_svr::ability::StdItemCatalog::new();

        let abil = Ability::default();

        let bonus = rec_naked();

        let mut base = EnterWorldInputs::default();

        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 120020522, 3, 1);

        let wx = WorldFrameInputs {
            deny_logon_hit: Some(DenyLogonHit::Account),
            ..wx
        };

        let _ = apply(&mut base, &wx);

        assert_eq!(base.deny_logon_hit, Some(DenyLogonHit::Account));

        assert!(base.emergency_close, "hit => BoEmergencyClose");

        let t18 = gbk(crate::strings::DEFAULT_YOUR_ACCOUNT_DENY_LOGON);

        assert_eq!(base.login_sys_msgs.text(18), Some(t18.as_slice()));

        assert_eq!(base.login_sys_msgs.text(17), None);

        assert_eq!(base.login_sys_msgs.text(19), None);

        let after = base.frames();

        let e18 = crate::smframe::sm_sysmessage(0, 0xFF, 0x38, &t18);

        assert!(after.iter().any(|f| f.as_slice() == e18.as_slice()));

        assert!(
            idents(&after).contains(&52),
            ":1434 => all login frames already enqueued"
        );
    }

    /// **G5 production-silent tooth**: lists always empty => check None => no 17/18/19,
    /// no emergency, no truncation; 52 present (counterpart of the hit tooth).

    #[test]

    fn g5_production_lists_keep_login_silent() {
        let lists = load_deny_logon_lists("Envir");

        assert_eq!(check_deny_logon(&lists, "1.2.3.4", "acc", "role"), None);

        let conf = GameSvrConf::from_bytes(b"[Setup]\nSoftVersionDate=20020522\n");

        let strings = crate::strings::StringConf::defaults();

        let catalog = game_svr::ability::StdItemCatalog::new();

        let abil = Ability::default();

        let bonus = rec_naked();

        let mut base = EnterWorldInputs::default();

        let wx = g1_wx_inputs(&conf, &strings, &catalog, &abil, &bonus, 120020522, 3, 1);

        let _ = apply(&mut base, &wx);

        assert_eq!(base.deny_logon_hit, None);

        assert!(!base.emergency_close);

        assert_eq!(base.login_sys_msgs.text(17), None);

        assert_eq!(base.login_sys_msgs.text(18), None);

        assert_eq!(base.login_sys_msgs.text(19), None);

        assert!(idents(&base.frames()).contains(&52));
    }
}
