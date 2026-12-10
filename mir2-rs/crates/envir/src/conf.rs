//! GameSvr 配置层输入（`Server.conf`）—— 解锁入图帧 11029 `SM_SERVERCONFIG` / 1106
//! `SM_VERSION_FAIL` / 5008 `SM_GAMEGOLDNAME` / 811 `SM_ADJUST_BONUS` 的**输入**。
//!
//! 交付卡：`openmir2-m2-envir-inputs`。**只暴露 API/数据**；接线（把值放进
//! `bins/game-svr` 的 `EnterWorldInputs`）由 m2-svr 车道做。
//!
//! 逐字段来源（行号按 master `f5170a8e`）：
//! - ini 读取语义：`src/OpenMir2/Common/ConfigFile.cs:256-340`（`Load`；`StreamReader(..., GB2312)`
//!   **带 BOM 探测** ⇒ 现网 `Server.conf` 是 UTF-8+BOM，实际按 UTF-8 解码）；
//! - 金币名：`src/Modules/SystemModule/Conf/ServerConf.cs:108-109`（`[Names] GameGold`/`GamePoint`，
//!   默认值 `src/Modules/SystemModule/Conf/Model/GameSvrConf.cs:1320-1321`）；
//! - 客户端文件名：`ServerConf.cs:116-118`（`[Setup] ClientFile1..3`，默认 `GameSvrConf.cs:1298-1300`）；
//! - `BonusAbilof*`/`NakedAbilof*`：`ServerConf.cs:165-224`（`[Setup] BonusAbilof{Warr,Wizard,Taos}{DC,MC,SC,AC,MAC,HP,MP,Hit,Speed,X2}`
//!   与 `NakedAbilof*`，`*X2` → `Reserved`；默认值 `GameSvrConf.cs:1413-1418`）；
//! - **出生点 / 安全区（loaders 车道补的字段完整性）**：`ServerConf.cs:133-141` 的
//!   `[Setup] HomeMap/HomeX/HomeY`（`GameSvrConf.cs:1374-1376` 初值 `0/289/618`）、
//!   `RedHomeMap/RedHomeX/RedHomeY`（`:1377-1379`，`3/845/674`）、
//!   `RedDieHomeMap/RedDieHomeX/RedDieHomeY`（`:1380-1382`，`3/839/668`）、
//!   `SafeZoneSize`（`:1399`，`10`）、`StartPointSize`（`:1400`，`2`）—— 消费者分别是
//!   `WorldServer.cs:1542` 的 `Random(StartPointSize)`）、
//!   `WorldServer.cs:345-347`（红名死亡落点）、`BaseObject.cs:1786-1837`（`InSafeZone`）。
//!   **登记不读**：`JobHomePoint`（键 `JobHomePointSystem`）与 `Warrior/Wizard/TaoistHome*`
//!   九键 —— oracle 全树**零消费者**（只声明 + 赋值），补进来只会造第二真源。
//! - `ClientConf`：`GameSvrConf.cs:1104`（声明）+ `:1866-1878`（初值）；
//!   `ServerConf.LoadConfig` **没有**读它的任何键 ⇒ 现网恒为初值；
//! - 序列化：`src/OpenMir2/SerializerUtil.cs:10-13`（MemoryPack/Utf16）+ `EDcode.cs:211-226`
//!   （`EncodeMessage<T>` 丢成员数字节后 `Encode(..., pos: 1)`）⇒ [`ClientConf::to_bytes`] 是
//!   **17 字节**（每个 `bool` 1 字节，声明序）；`NakedAbility` 是 **20 字节**（见 [`NakedAbility::to_bytes`]）。
//!
//! **`ClientFile*_CRC`**：`GameSvrConf.cs:1148-1150` 只有声明、`PlayObject.Message.cs:1690` 只有读取，
//! **全仓无任何赋值点** ⇒ oracle 实测值恒为 `0`（金标准 #11 `Recog/Param/Tag` 全 0 印证）。
//! 本模块照实暴露 `0`，不臆造 CRC 计算。

use std::path::Path;

use mir2_data::exps::IniFile;

use crate::error::EnvirError;
use crate::text::decode_config_text;

/// `GameSvrConf` 里本卡用到的字段（读侧；键名照 `ServerConf.cs`，**不发明**）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameSvrConf {
    /// `[Names] GameGold`（帧 5008 的元宝名）。
    pub game_gold_name: String,
    /// `[Names] GamePoint`（帧 5008 的金币名）。
    pub game_point_name: String,
    /// `[Names] FireBallSkill`（`ServerConf.cs:80-81`；缺省 `GameSvrConf.cs:1407` 的 `火球术`）——
    /// `DelItemSkill(1)` 的 `DeleteNameSkill`（区分大小写）与 `AddItemSkill(1)` 的
    /// `FindMagic(name)`（忽略大小写）共用该配置名。
    pub fire_ball_skill: String,
    /// `[Names] HealSkill`（`ServerConf.cs:80-81`；缺省 `GameSvrConf.cs:1408` 的 `治愈术`）。
    pub heal_skill: String,
    /// **MB-3（R34）**：`[Names] Zuma1..4`（`ServerConf.cs:96-99` 的 `Zuma`；`GameSvrConf.cs:159/1315`
    /// 缺省 `祖玛卫士/祖玛雕像/祖玛弓箭手/楔蛾`）——`ScultureKingMonster.CallSlave` 的
    /// `Config.Zuma[Random(4)]` 怪名表。
    pub zuma: [String; 4],
    /// `[Setup] ClientFile1`（帧 1106 的 `ClientFile1_CRC` 来源文件；见模块头）。
    pub client_file1: String,
    /// `[Setup] ClientFile2`。
    pub client_file2: String,
    /// `[Setup] ClientFile3`。
    pub client_file3: String,
    /// `ClientFile1_CRC`（oracle 无赋值点 ⇒ 恒 0）。
    pub client_file1_crc: i32,
    /// `ClientFile2_CRC`（恒 0）。
    pub client_file2_crc: i32,
    /// `ClientFile3_CRC`（恒 0）。
    pub client_file3_crc: i32,
    /// 帧 11029 的序列化输入。
    pub client_conf: ClientConf,
    /// 帧 811 的职业 A 段模板（`[Setup] BonusAbilofWarr*`）。
    pub bonus_abil_warr: NakedAbility,
    /// 帧 811 的职业 A 段模板（`[Setup] BonusAbilofWizard*`）。
    pub bonus_abil_wizard: NakedAbility,
    /// 帧 811 的职业 A 段模板（`[Setup] BonusAbilofTaos*`）。
    pub bonus_abil_taos: NakedAbility,
    /// 帧 811 的职业 C 段模板（`[Setup] NakedAbilofWarr*`）。
    pub naked_abil_warr: NakedAbility,
    /// 帧 811 的职业 C 段模板（`[Setup] NakedAbilofWizard*`）。
    pub naked_abil_wizard: NakedAbility,
    /// 帧 811 的职业 C 段模板（`[Setup] NakedAbilofTaos*`）。
    pub naked_abil_taos: NakedAbility,
    /// `[Setup] FireBoomRage`（`GameSvrConf.cs:903/1770`，缺省 1）——
    /// 23（爆裂火焰）/47（地狱烈焰）的 `MagBigExplosion` 半径。
    pub fire_boom_rage: u8,
    /// `[Setup] SnowWindRange`（`GameSvrConf.cs:904/1771`，缺省 1）—— 33（冰咆哮）的半径。
    pub snow_wind_range: u8,
    /// `[Setup] ElecBlizzardRange`（`GameSvrConf.cs:908/1772`，缺省 2）—— 24（地狱雷光）的半径。
    pub elec_blizzard_range: u8,
    /// **PL-1 / P32**：`[Setup] RevivalTime`（`GameSvrConf.cs:804/1725`，缺省 `60*1000`ms）——
    /// 复活戒指的二次复活间隔（`PlayObject.Message.cs:753`）。读取点 `ServerConf.cs:503`。
    pub revival_time: i32,
    /// **PL-3 / P26**：`[Setup] HungerSystem`（`GameSvrConf.cs:501/1505`，缺省 `false`；
    /// `ServerConf.cs:282` 的 `ReadWriteBool`）——饥饿系统总开关（`PlayObject.Message.cs:596`）。
    pub hunger_system: bool,
    /// **PL-3 / P26**：`[Setup] HungerDecHP`（`GameSvrConf.cs:502/1506`，缺省 `false`；
    /// `ServerConf.cs:283` 的 `HungerDecHP`）——`HungerStatus <= 0` 的扣血支（`:612`）。
    pub hunger_dec_hp: bool,
    /// **PL-3 / P26**：`[Setup] HungerDecPower`（`GameSvrConf.cs:503/1507`，缺省 `false`；
    /// `ServerConf.cs:284`）——**死键**：oracle 全树无消费者，本项只为配置面完整。
    pub hunger_dec_power: bool,
    /// 出生点地图（`ServerConf.cs:133` `ReadWriteString("Setup", "HomeMap", …)`；
    /// `GameSvrConf.cs:1374` 初值 `"0"`）。`StartPointList` 为空时 `GetHomeInfo` 的回落
    /// （`WorldServer.cs:1424-1426`）。
    pub home_map: String,
    /// `ServerConf.cs:134` `ReadWriteInt16`；初值 `289`（`WorldServer.cs:393/1425`）。
    pub home_x: i16,
    /// `ServerConf.cs:135` `ReadWriteInt16`；初值 `618`（`WorldServer.cs:394/1426`）。
    pub home_y: i16,
    /// 红名回城图（`ServerConf.cs:136`；初值 `"3"`）。`InSafeZone` 的红名安全区判定
    /// （`BaseObject.cs:1786/1821`）。
    pub red_home_map: String,
    /// `ServerConf.cs:137` `ReadWriteInt16`；初值 `845`（`BaseObject.cs:1787`）。
    pub red_home_x: i16,
    /// `ServerConf.cs:138` `ReadWriteInt16`；初值 `674`。
    pub red_home_y: i16,
    /// 红名死亡落点图（`ServerConf.cs:139`；初值 `"3"`，`WorldServer.cs:345`）。
    pub red_die_home_map: String,
    /// `ServerConf.cs:140` `ReadWriteInt16`；初值 `839`（`Random(13)` 的基值，`WorldServer.cs:346`）。
    pub red_die_home_x: i16,
    /// `ServerConf.cs:141` `ReadWriteInt16`；初值 `668`（`WorldServer.cs:347`）。
    pub red_die_home_y: i16,
    /// 安全区半径（`ServerConf.cs:160` `ReadWriteByte("Setup", "SafeZoneSize", …)`；
    /// `GameSvrConf.cs:1399` 初值 `10`）——`InSafeZone` 的 `abs` 判定（`BaseObject.cs:1794/1837`）。
    pub safe_zone_size: u8,
    /// 出生点抽样条数（`ServerConf.cs:161` `ReadWriteByte`；`GameSvrConf.cs:1400` 初值 `2`）——
    /// `GetHomeInfo` 的 `Random(StartPointSize)`（`WorldServer.cs:1411-1413`）。
    pub start_point_size: u8,
    /// `[Server] TestServerUserLimit`（`ServerConf.cs:26` 的 `TestServerUserLimit`；`GameSvrConf.cs:55/1258` 缺省 1000）
    /// —— **G3 在线人数门**（`PlayObject.cs:1376-1383`）：`WorldEngine.PlayObjectCount`
    /// 超过它且 `Permission < 2` ⇒ OnlineUserFull + ForceDisConnect 两条红字 +
    /// `BoEmergencyClose`（无 `return`，登录序照走）。
    pub test_user_limit: i32,
    /// `[Setup] SoftVersionDate`（`ServerConf.cs:584` 的 `SoftVersionDate`；`GameSvrConf.cs:337/1437` 缺省
    /// 20020522）—— **G1 版本比对踢人**（`PlayObject.cs:1322-1331`）：客户端上报的
    /// `SoftVersionDate`（会话层，Rust `wx.soft_version_date`）**小于**它 ⇒ 三条红字 +
    /// `BoEmergencyClose` + **`return` 截断**（PlayObject.cs:1328）。
    pub soft_version_date: i32,
    /// `[Setup] OldClientShowHiLevel`（`ServerConf.cs:524` 的 `OldClientShowHiLevel`；`GameSvrConf.cs:864/1746`
    /// 缺省 true）—— **G2 老客户端分支**（`PlayObject.cs:1332-1341`）的入队门：
    /// 客户端 `SoftVersionDateEx == 0` 时蓝字+红字两条；`CanOldClientLogon=false`
    /// 再追加踢人三条 + `return` 截断。
    pub old_client_show_hi_level: bool,
    /// `[Setup] CanOldClientLogon`（`ServerConf.cs:585` 的 `CanOldClientLogon`；`GameSvrConf.cs:338/1438`
    /// 缺省 true）—— G2 的踢人支开关：false ⇒ 追加三条红 + **`return` 截断**（:1341）；
    /// true（缺省部署）⇒ 只发两条、**不截断、不断连**。
    pub can_old_client_logon: bool,
    /// `[Setup] HumanTryModeMaxGold`（`ServerConf.cs:265` 的 `HumanTryModeMaxGold`；`GameSvrConf.cs:364/1452`
    /// 缺省 100000）—— **G4**（`PlayObject.cs:1402-1415`）：PayMent==1 时
    /// `GoldMax = HumanTryModeMaxGold`（会话金币上限改写）。
    pub human_try_mode_max_gold: i32,
    /// `[Setup] TryModeLevel`（`ServerConf.cs:266` 的 `TryModeLevel`；`GameSvrConf.cs:365/1453` 缺省 7）——
    /// **G4** 踢人支：`Abil.Level > TryModeLevel` ⇒ 两条硬编码红 + emergency（无 return）。
    pub try_mode_level: u8,
}

/// `src/OpenMir2/Packets/ClientPackets/ClientConf.cs:6-24`（17 个 `bool`，声明序即序列化序）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientConf {
    pub bo_game_assist: bool,
    pub bo_whisper_record: bool,
    pub bo_maket_system: bool,
    pub bo_no_fog: bool,
    pub bo_stall_system: bool,
    pub bo_show_hp_bar: bool,
    pub bo_show_hp_number: bool,
    pub bo_no_struck: bool,
    pub bo_fast_move: bool,
    pub bo_no_weight: bool,
    pub bo_show_friend: bool,
    pub bo_show_relationship: bool,
    pub bo_show_mail: bool,
    pub bo_show_recharging: bool,
    pub bo_show_help: bool,
    pub bo_show_game_shop: bool,
    pub bo_gamepath: bool,
}

impl ClientConf {
    /// `GameSvrConf.cs:1866-1878` 的初值（`ServerConf.LoadConfig` 不读任何 `ClientConf` 键 ⇒
    /// 现网恒为这一组）。
    #[must_use]
    pub fn game_svr_default() -> Self {
        ClientConf {
            bo_game_assist: true,
            bo_whisper_record: true,
            bo_maket_system: true,
            bo_no_fog: false,
            bo_stall_system: true,
            bo_show_hp_bar: true,
            bo_show_hp_number: true,
            bo_no_struck: false,
            bo_fast_move: false,
            bo_no_weight: false,
            bo_show_friend: false,
            bo_show_relationship: false,
            bo_show_mail: false,
            bo_show_recharging: false,
            bo_show_help: false,
            bo_show_game_shop: true,
            bo_gamepath: false,
        }
    }

    /// MemoryPack 序列化原文（`EDCode.EncodeMessage<T>` 实际编码的那 17 字节，见模块头）。
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        [
            self.bo_game_assist,
            self.bo_whisper_record,
            self.bo_maket_system,
            self.bo_no_fog,
            self.bo_stall_system,
            self.bo_show_hp_bar,
            self.bo_show_hp_number,
            self.bo_no_struck,
            self.bo_fast_move,
            self.bo_no_weight,
            self.bo_show_friend,
            self.bo_show_relationship,
            self.bo_show_mail,
            self.bo_show_recharging,
            self.bo_show_help,
            self.bo_show_game_shop,
            self.bo_gamepath,
        ]
        .iter()
        .map(|b| u8::from(*b))
        .collect()
    }
}

/// `src/OpenMir2/Packets/ClientPackets/NakedAbility.cs:6-18` 的 1:1 移植。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NakedAbility {
    pub dc: u16,
    pub mc: u16,
    pub sc: u16,
    pub ac: u16,
    pub mac: u16,
    pub hp: u16,
    pub mp: u16,
    pub hit: u8,
    pub speed: i32,
    pub reserved: u8,
}

impl NakedAbility {
    /// MemoryPack 序列化原文（`usize`=字段序，`u16` LE；`Speed` 是 `int` LE）—— 20 字节。
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(20);
        v.extend_from_slice(&self.dc.to_le_bytes());
        v.extend_from_slice(&self.mc.to_le_bytes());
        v.extend_from_slice(&self.sc.to_le_bytes());
        v.extend_from_slice(&self.ac.to_le_bytes());
        v.extend_from_slice(&self.mac.to_le_bytes());
        v.extend_from_slice(&self.hp.to_le_bytes());
        v.extend_from_slice(&self.mp.to_le_bytes());
        v.push(self.hit);
        v.extend_from_slice(&self.speed.to_le_bytes());
        v.push(self.reserved);
        v
    }

    /// **冻结客户端布局**（811 帧 A/B/C 段的线上形态）：`TNakedAbility` = `10×Word LE`
    /// （`MirClient/Source/Common/Grobal2.pas:2467`；原版 Delphi 服务端 `Common/Grobal2.pas:1063`
    /// 的 `packed record //Size 20` 同形）。与 [`NakedAbility::to_bytes`] 的区别**只在偏移 14..19**：
    /// `Hit` 是 Word（低字节同 oracle）、`Speed` 是 Word（oracle 是 i32）、`X2` 是 Word（oracle 是 `Reserved` u8）。
    ///
    /// `Speed` 按 `i32 as u16` 截断——与原版 Delphi 服务端把 `Word` 值写进记录、以及冻结客户端按
    /// `Word` 读回的语义一致（现网值域 ≤ 35；截断只在越界输入上可观测）。
    ///
    /// 选路由 `bins/game-svr/src/enter.rs::adjust_bonus_parts`（`MIR2_CLIENT_ABILITY_LAYOUT`，
    /// 默认客户端布局、`=0` 回 oracle）；oracle 逐字节对拍必须显式 pin `=0`（D-9 全局口径）。
    #[must_use]
    pub fn to_client_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(20);
        for word in [
            self.dc,
            self.mc,
            self.sc,
            self.ac,
            self.mac,
            self.hp,
            self.mp,
            u16::from(self.hit),
            self.speed as u16,
            u16::from(self.reserved),
        ] {
            v.extend_from_slice(&word.to_le_bytes());
        }
        v
    }
}

impl GameSvrConf {
    /// 从 `Server.conf` 字节加载（用现网语料；只读）。
    ///
    /// 编码口径照 `ConfigFile.Load` 的 `StreamReader(..., GB2312)`：**带 BOM 探测**
    /// （`StreamReader` 口径，不是 `StringList` 的 `GetEncoding` 口径 ⇒ `FF FE 00 00`
    /// 是 UTF-32LE）⇒ 现网 UTF-8+BOM 的 `Server.conf` 按 UTF-8 解出 `元宝`/`成长`。
    ///
    /// 解码后的 `String` **直接**交给 [`IniFile::from_text`]，不再重编码成 GBK 二次解码
    /// —— 后者会把 cp936 独有的 `A8 BF = U+E7C8` 按 WHATWG 解成 `U+01F9`，与 oracle 不符。
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let text = decode_config_text(bytes);
        let ini = IniFile::from_text(&text);
        Self::from_ini(&ini)
    }

    /// 按 `ServerConf.cs:108-118/165-224` 的读取点取值（缺键 ⇒ oracle 初值，不写回）。
    #[must_use]
    pub fn from_ini(ini: &IniFile) -> Self {
        let (bw, bwz, bt) = bonus_defaults();
        let (nw, nwz, nt) = naked_defaults();
        GameSvrConf {
            game_gold_name: ini.read_string("Names", "GameGold", "元宝").to_string(),
            game_point_name: ini.read_string("Names", "GamePoint", "游戏点").to_string(),
            fire_ball_skill: ini
                .read_string("Names", "FireBallSkill", "火球术")
                .to_string(),
            heal_skill: ini.read_string("Names", "HealSkill", "治愈术").to_string(),
            zuma: [
                ini.read_string("Names", "Zuma1", "祖玛卫士").to_string(),
                ini.read_string("Names", "Zuma2", "祖玛雕像").to_string(),
                ini.read_string("Names", "Zuma3", "祖玛弓箭手").to_string(),
                ini.read_string("Names", "Zuma4", "楔蛾").to_string(),
            ],
            client_file1: ini.read_string("Setup", "ClientFile1", "mir.1").to_string(),
            client_file2: ini
                .read_string("Setup", "ClientFile2", "mir.Dat")
                .to_string(),
            client_file3: ini.read_string("Setup", "ClientFile3", "mir.3").to_string(),
            // 恒 0：oracle 无赋值点（见模块头）。
            client_file1_crc: 0,
            client_file2_crc: 0,
            client_file3_crc: 0,
            client_conf: ClientConf::game_svr_default(),
            bonus_abil_warr: read_ability(ini, "BonusAbilofWarr", &bw),
            bonus_abil_wizard: read_ability(ini, "BonusAbilofWizard", &bwz),
            bonus_abil_taos: read_ability(ini, "BonusAbilofTaos", &bt),
            naked_abil_warr: read_ability(ini, "NakedAbilofWarr", &nw),
            naked_abil_wizard: read_ability(ini, "NakedAbilofWizard", &nwz),
            naked_abil_taos: read_ability(ini, "NakedAbilofTaos", &nt),
            // `ServerConf.cs:548-550`：`ReadWriteByte("Setup", <key>, <default>)`。
            fire_boom_rage: ini.read_integer("Setup", "FireBoomRage", 1) as u8,
            snow_wind_range: ini.read_integer("Setup", "SnowWindRange", 1) as u8,
            elec_blizzard_range: ini.read_integer("Setup", "ElecBlizzardRange", 2) as u8,
            revival_time: ini.read_integer("Setup", "RevivalTime", 60 * 1000),
            // P26 饥饿系统三键：`ReadWriteBool` 口径（`是/YES/1/TRUE`；其余 false）。
            hunger_system: ini.read_bool("Setup", "HungerSystem", false),
            hunger_dec_hp: ini.read_bool("Setup", "HungerDecHP", false),
            hunger_dec_power: ini.read_bool("Setup", "HungerDecPower", false),
            // `ServerConf.cs:133-141`：`ReadWriteString` / `ReadWriteInt16` 读侧。
            home_map: ini.read_string("Setup", "HomeMap", "0").to_string(),
            home_x: read_i16(ini, "Setup", "HomeX", 289),
            home_y: read_i16(ini, "Setup", "HomeY", 618),
            red_home_map: ini.read_string("Setup", "RedHomeMap", "3").to_string(),
            red_home_x: read_i16(ini, "Setup", "RedHomeX", 845),
            red_home_y: read_i16(ini, "Setup", "RedHomeY", 674),
            red_die_home_map: ini.read_string("Setup", "RedDieHomeMap", "3").to_string(),
            red_die_home_x: read_i16(ini, "Setup", "RedDieHomeX", 839),
            red_die_home_y: read_i16(ini, "Setup", "RedDieHomeY", 668),
            // `ServerConf.cs:160-161`：`ReadWriteByte`（截断口径与 `read_u8` 同）。
            safe_zone_size: read_u8(ini, "Setup", "SafeZoneSize", 10),
            start_point_size: read_u8(ini, "Setup", "StartPointSize", 2),
            // `ServerConf.cs:26`：`ReadWriteInteger("Server", "TestServerUserLimit", …)`；
            // 缺省 1000（`GameSvrConf.cs:1258`）；缺键不算错。
            test_user_limit: ini.read_integer("Server", "TestServerUserLimit", 1000),
            // `ServerConf.cs:584`：`ReadWriteInteger("Setup", "SoftVersionDate", …)`；
            // 缺省 20020522（`GameSvrConf.cs:1437`）；缺键不算错。
            soft_version_date: ini.read_integer("Setup", "SoftVersionDate", 20020522),
            // `ServerConf.cs:524/585`：`ReadWriteBool`；缺省都 true（`GameSvrConf.cs:1746/1438`）。
            old_client_show_hi_level: ini.read_bool("Setup", "OldClientShowHiLevel", true),
            can_old_client_logon: ini.read_bool("Setup", "CanOldClientLogon", true),
            // `ServerConf.cs:265/266`：`ReadWriteInteger/ReadWriteByte`；缺省 100000/7
            // （`GameSvrConf.cs:1452/1453`）。缺键不算错。
            human_try_mode_max_gold: ini.read_integer("Setup", "HumanTryModeMaxGold", 100000),
            try_mode_level: read_u8(ini, "Setup", "TryModeLevel", 7),
        }
    }

    /// 从文件路径加载。
    ///
    /// # Errors
    /// 读文件失败 ⇒ [`EnvirError::Io`]。
    pub fn load(path: &Path) -> Result<Self, EnvirError> {
        let bytes = std::fs::read(path).map_err(|source| EnvirError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(Self::from_bytes(&bytes))
    }
}

fn read_ability(ini: &IniFile, stem: &str, def: &NakedAbility) -> NakedAbility {
    NakedAbility {
        dc: read_u16(ini, "Setup", &format!("{stem}DC"), def.dc),
        mc: read_u16(ini, "Setup", &format!("{stem}MC"), def.mc),
        sc: read_u16(ini, "Setup", &format!("{stem}SC"), def.sc),
        ac: read_u16(ini, "Setup", &format!("{stem}AC"), def.ac),
        mac: read_u16(ini, "Setup", &format!("{stem}MAC"), def.mac),
        hp: read_u16(ini, "Setup", &format!("{stem}HP"), def.hp),
        mp: read_u16(ini, "Setup", &format!("{stem}MP"), def.mp),
        hit: read_u8(ini, "Setup", &format!("{stem}Hit"), def.hit),
        speed: ini.read_integer("Setup", &format!("{stem}Speed"), def.speed),
        reserved: read_u8(ini, "Setup", &format!("{stem}X2"), def.reserved),
    }
}

fn read_u16(ini: &IniFile, section: &str, key: &str, def: u16) -> u16 {
    // `ConfigFile.Read<ushort>`（`Convert.ChangeType`）；非数字时 oracle 抛异常，这里给 def。
    ini.read_integer(section, key, i32::from(def)) as u16
}

fn read_u8(ini: &IniFile, section: &str, key: &str, def: u8) -> u8 {
    ini.read_integer(section, key, i32::from(def)) as u8
}

/// `ConfigFile.ReadWriteInt16` 的读侧（`Read<short>` + `Convert.ChangeType`）。
///
/// 口径与 [`read_u8`] / `crates::data::party` 一致：**越界按 `as i16` 截断**
/// （oracle `Convert.ChangeType` 对 `|v| > 32767` 抛 `OverflowException`；部署件
/// `HomeX/RedHomeX/RedDieHomeX` 均在范围内 ⇒ 该分支不可达，登记）。
fn read_i16(ini: &IniFile, section: &str, key: &str, def: i16) -> i16 {
    ini.read_integer(section, key, i32::from(def)) as i16
}

fn bonus_defaults() -> (NakedAbility, NakedAbility, NakedAbility) {
    (
        NakedAbility {
            dc: 17,
            mc: 20,
            sc: 20,
            ac: 20,
            mac: 20,
            hp: 1,
            mp: 3,
            hit: 20,
            speed: 35,
            reserved: 0,
        },
        NakedAbility {
            dc: 17,
            mc: 25,
            sc: 30,
            ac: 20,
            mac: 15,
            hp: 2,
            mp: 1,
            hit: 25,
            speed: 35,
            reserved: 0,
        },
        NakedAbility {
            dc: 20,
            mc: 30,
            sc: 17,
            ac: 20,
            mac: 15,
            hp: 2,
            mp: 1,
            hit: 30,
            speed: 30,
            reserved: 0,
        },
    )
}

fn naked_defaults() -> (NakedAbility, NakedAbility, NakedAbility) {
    (
        NakedAbility {
            dc: 512,
            mc: 2560,
            sc: 20,
            ac: 768,
            mac: 1280,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        },
        NakedAbility {
            dc: 512,
            mc: 512,
            sc: 2560,
            ac: 1280,
            mac: 768,
            hp: 0,
            mp: 0,
            hit: 5,
            speed: 0,
            reserved: 0,
        },
        NakedAbility {
            dc: 20,
            mc: 30,
            sc: 17,
            ac: 20,
            mac: 15,
            hp: 2,
            mp: 1,
            hit: 30,
            speed: 30,
            reserved: 0,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 把文本按 GBK 编码（现网 Envir/Server.conf 的历史编码）——夹具用。
    fn gbk(text: &str) -> Vec<u8> {
        let (b, _, _) = encoding_rs::GBK.encode(text);
        b.into_owned()
    }

    /// 缺键一律回落到 oracle 初值（`GameSvrConf.cs:1320-1321/1298-1300/1413-1418`），
    /// 不静默乱给默认。
    #[test]
    fn missing_keys_fall_back_to_game_svr_conf_defaults() {
        let c = GameSvrConf::from_bytes(b"[Server]\nGatePort=5000\n");
        assert_eq!(c.game_gold_name, "元宝");
        assert_eq!(c.game_point_name, "游戏点");
        assert_eq!(c.client_file1, "mir.1");
        assert_eq!(c.client_file2, "mir.Dat");
        assert_eq!(c.client_file3, "mir.3");
        assert_eq!(c.client_file1_crc, 0);
        assert_eq!(c.client_file2_crc, 0);
        assert_eq!(c.client_file3_crc, 0);
        assert_eq!(
            c.bonus_abil_warr.mp, 3,
            "初值 MP=3（现网 Server.conf 覆盖为 1）"
        );
        assert_eq!(c.naked_abil_wizard.hit, 5);
        assert_eq!(c.naked_abil_taos.dc, 20);
    }

    /// 现网 `Server.conf` 的读取形态（键存在 ⇒ 取文件值，`*X2` → `Reserved`）。
    #[test]
    fn reads_deployed_shaped_keys() {
        let bytes = gbk(concat!(
            "[Names]\nGameGold=元宝\nGamePoint=成长\n",
            "[Setup]\nClientFile1=mir.dat\nClientFile2=mir.2\nClientFile3=mir.3\n",
            "BonusAbilofWarrDC=17\nBonusAbilofWarrMC=20\nBonusAbilofWarrSC=20\n",
            "BonusAbilofWarrAC=20\nBonusAbilofWarrMAC=20\nBonusAbilofWarrHP=1\n",
            "BonusAbilofWarrMP=1\nBonusAbilofWarrHit=20\nBonusAbilofWarrSpeed=35\n",
            "BonusAbilofWarrX2=0\n",
            "NakedAbilofTaosDC=513\nNakedAbilofTaosMC=2560\nNakedAbilofTaosSC=512\n",
            "NakedAbilofTaosAC=512\nNakedAbilofTaosMAC=512\nNakedAbilofTaosHP=0\n",
            "NakedAbilofTaosMP=0\nNakedAbilofTaosHit=0\nNakedAbilofTaosSpeed=0\n",
            "NakedAbilofTaosX2=0\n",
        ));
        let c = GameSvrConf::from_bytes(&bytes);
        assert_eq!(c.game_gold_name, "元宝");
        assert_eq!(c.game_point_name, "成长");
        assert_eq!(c.client_file1, "mir.dat");
        assert_eq!(c.client_file2, "mir.2");
        assert_eq!(c.client_file3, "mir.3");
        assert_eq!(c.bonus_abil_warr.mp, 1, "文件值覆盖初值 MP=3");
        assert_eq!(c.bonus_abil_warr.speed, 35);
        assert_eq!(c.naked_abil_taos.dc, 513);
    }

    /// **BOM 口径**：现网 `Server.conf` 是 UTF-8+BOM，oracle `StreamReader(..., GB2312)` 会
    /// **探测 BOM 改用 UTF-8**（`ConfigFile.cs:263`）⇒ 取到的汉字是 `元宝`，不是 GBK 乱码。
    #[test]
    fn utf8_bom_server_conf_is_decoded_as_utf8() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]); // UTF-8 BOM
        bytes.extend_from_slice("[Names]\nGameGold=元宝\n".as_bytes());
        let c = GameSvrConf::from_bytes(&bytes);
        assert_eq!(c.game_gold_name, "元宝");
    }

    /// `ClientConf` 序列化原文 = 17 字节（声明序，每个 bool 1 字节）——
    /// 与 C# 探针 `clientconf` 输出、金标准 #6 的单解结果逐字节相等。
    #[test]
    fn client_conf_serializes_to_17_declaration_order_bytes() {
        let bytes = ClientConf::game_svr_default().to_bytes();
        assert_eq!(bytes.len(), 17);
        assert_eq!(
            bytes,
            vec![1, 1, 1, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]
        );
    }

    /// `[Names] FireBallSkill` / `[Names] HealSkill`（`ServerConf.cs:80-81`）：
    /// 缺省 = `GameSvrConf.cs:1407-1408` 的 `火球术` / `治愈术`；文件值覆盖。
    #[test]
    fn skill_name_config_defaults_and_override() {
        let c = GameSvrConf::from_bytes(
            b"[Server]
GatePort=5000
",
        );
        assert_eq!(c.fire_ball_skill, "火球术");
        assert_eq!(c.heal_skill, "治愈术");
        let c2 = GameSvrConf::from_bytes(
            "[Names]
FireBallSkill=FireBall
HealSkill=Heal
"
            .as_bytes(),
        );
        assert_eq!(c2.fire_ball_skill, "FireBall");
        assert_eq!(c2.heal_skill, "Heal");
    }

    /// **811 的冻结客户端布局**：`TNakedAbility` = 10×Word LE（`Grobal2.pas:2467`）。
    ///
    /// 用现网 `Server.conf` 的 A 段值（DC=17 MC=20 SC=20 AC=20 MAC=20 HP=1 MP=1 Hit=20 Speed=35）
    /// 钉死 20 字节 golden；前 14 字节与 oracle（MemoryPack）相同，**14..19 分叉**是牙。
    #[test]
    fn naked_ability_client_bytes_is_ten_words() {
        let a = NakedAbility {
            dc: 17,
            mc: 20,
            sc: 20,
            ac: 20,
            mac: 20,
            hp: 1,
            mp: 1,
            hit: 20,
            speed: 35,
            reserved: 0,
        };
        let client = a.to_client_bytes();
        assert_eq!(client.len(), 20);
        assert_eq!(
            client,
            vec![
                0x11, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x01, 0x00, 0x01, 0x00,
                0x14, 0x00, 0x23, 0x00, 0x00, 0x00
            ],
            "客户端 10×Word：Hit@14=20、Speed@16=35"
        );
        assert_eq!(a.to_bytes()[..14], client[..14], "前 14 字节两布局同形");
        assert_ne!(
            a.to_bytes()[14..],
            client[14..],
            "Hit/Speed 非零时两种布局必然分叉（牙：改回 MemoryPack ⇒ 本断言两侧相等而红）"
        );
        // 客户端读法（10×Word）与 oracle 读法（MemoryPack）对同一串的解释：
        let read_words: Vec<u16> = (0..client.len() / 2)
            .map(|i| u16::from_le_bytes([client[2 * i], client[2 * i + 1]]))
            .collect();
        assert_eq!(read_words[7], 20, "客户端 Hit=20");
        assert_eq!(read_words[8], 35, "客户端 Speed=35");
    }

    #[test]
    fn naked_ability_serializes_to_20_bytes() {
        let a = NakedAbility {
            dc: 17,
            mc: 20,
            sc: 20,
            ac: 20,
            mac: 20,
            hp: 1,
            mp: 1,
            hit: 20,
            speed: 35,
            reserved: 0,
        };
        assert_eq!(a.to_bytes().len(), 20);
        assert_eq!(
            a.to_bytes(),
            vec![
                0x11, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x14, 0x00, 0x01, 0x00, 0x01, 0x00,
                0x14, 0x23, 0x00, 0x00, 0x00, 0x00
            ]
        );
    }
    /// **PL-3 / P26**：`[Setup] HungerSystem/HungerDecHP/HungerDecPower`
    /// （`GameSvrConf.cs:501-503/1505-1507`，缺省 false；`ReadWriteBool` 口径）。
    ///
    /// 牙：删掉 `from_ini` 的三行 ⇒ 键值用例读成 false ⇒ 必红。
    #[test]
    fn hunger_keys_read_with_bool_semantics_and_default_false() {
        let c = GameSvrConf::from_bytes(
            b"[Setup]
HungerSystem=1
HungerDecHP=YES
HungerDecPower=TRUE
",
        );
        assert!(c.hunger_system);
        assert!(c.hunger_dec_hp);
        assert!(c.hunger_dec_power);
        let d = GameSvrConf::from_bytes(
            b"[Setup]
HungerSystem=0
",
        );
        assert!(!d.hunger_system);
        assert!(!d.hunger_dec_hp);
        assert!(!d.hunger_dec_power);
        let e = GameSvrConf::from_bytes(b"");
        assert!(!e.hunger_system);
        assert!(!e.hunger_dec_hp);
        assert!(!e.hunger_dec_power);
    }

    /// **判据 CF-1（出生点/安全区 11 键，缺键 => GameSvrConf 初值）**：
    /// `ServerConf.cs:133-141/160-161`；初值 `GameSvrConf.cs:1374-1400`。
    ///
    /// 牙：删掉 `from_ini` 里任一对应行（字段恒 `Default`）⇒ 本测必红（默认值不是 0/空）。
    #[test]
    fn home_and_safe_zone_keys_default_to_game_svr_conf() {
        let c = GameSvrConf::from_bytes(
            b"[Server]
GatePort=5000
",
        );
        assert_eq!(c.home_map, "0");
        assert_eq!(c.home_x, 289);
        assert_eq!(c.home_y, 618);
        assert_eq!(c.red_home_map, "3");
        assert_eq!(c.red_home_x, 845);
        assert_eq!(c.red_home_y, 674);
        assert_eq!(c.red_die_home_map, "3");
        assert_eq!(c.red_die_home_x, 839);
        assert_eq!(c.red_die_home_y, 668);
        assert_eq!(c.safe_zone_size, 10);
        assert_eq!(c.start_point_size, 2);
        // **G3**：`[Server] TestServerUserLimit` 缺键 ⇒ 1000（`GameSvrConf.cs:1258`）。
        assert_eq!(c.test_user_limit, 1000);
        // **G1**：`[Setup] SoftVersionDate` 缺键 ⇒ 20020522（`GameSvrConf.cs:1437`）。
        assert_eq!(c.soft_version_date, 20020522);
        // **G2**：两开关缺键 ⇒ 都 true（缺省部署 = 老客户端只提示不踢）。
        assert!(c.old_client_show_hi_level);
        assert!(c.can_old_client_logon);
        // **G4**：缺键 ⇒ 100000 / 7（`GameSvrConf.cs:1452/1453`）。
        assert_eq!(c.human_try_mode_max_gold, 100000);
        assert_eq!(c.try_mode_level, 7);
    }

    /// **判据 CF-2（出生点/安全区 11 键，文件值覆盖初值）**。
    ///
    /// 牙：把 `read_i16` 改成恒返回 `def`（或漏掉某一行）⇒ 对应用例必红。
    #[test]
    fn home_and_safe_zone_keys_read_from_file() {
        let c = GameSvrConf::from_bytes(
            b"[Setup]
HomeMap=3
HomeX=839
HomeY=668
RedHomeMap=D701
RedHomeX=5
RedHomeY=6
RedDieHomeMap=0150
RedDieHomeX=7
RedDieHomeY=8
SafeZoneSize=3
SoftVersionDate=20030704
OldClientShowHiLevel=FALSE
CanOldClientLogon=FALSE
HumanTryModeMaxGold=500000
TryModeLevel=9
HumanTryModeMaxGold=500000
TryModeLevel=9
StartPointSize=5
[Server]
TestServerUserLimit=6000
",
        );
        assert_eq!(c.home_map, "3");
        assert_eq!(c.home_x, 839);
        assert_eq!(c.home_y, 668);
        assert_eq!(c.red_home_map, "D701");
        assert_eq!(c.red_home_x, 5);
        assert_eq!(c.red_home_y, 6);
        assert_eq!(c.red_die_home_map, "0150");
        assert_eq!(c.red_die_home_x, 7);
        assert_eq!(c.red_die_home_y, 8);
        assert_eq!(c.safe_zone_size, 3);
        assert_eq!(c.start_point_size, 5);
        // **G3**：`[Server] TestServerUserLimit=6000`（压测部署口径：必须 ≥ 目标在线数）。
        assert_eq!(c.test_user_limit, 6000);
        // **G1**：部署口径可调高门槛（20030704 ⇒ 真 120020522 客户端仍不触发）。
        assert_eq!(c.soft_version_date, 20030704);
        // **G2**：`FALSE` ⇒ false（部署可用两开关关闭提示/放行老客户端登录）。
        assert!(!c.old_client_show_hi_level);
        assert!(!c.can_old_client_logon);
        // **G4**：部署可调（500000/9）。
        assert_eq!(c.human_try_mode_max_gold, 500000);
        assert_eq!(c.try_mode_level, 9);
        // **G4**：部署可调（500000/9）。
        assert_eq!(c.human_try_mode_max_gold, 500000);
        assert_eq!(c.try_mode_level, 9);
        // 空值 ⇒ 初值（`ReadWrite*` 的 `string.IsNullOrEmpty` 分支）。
        let d = GameSvrConf::from_bytes(
            b"[Setup]
HomeX=
SafeZoneSize=
",
        );
        assert_eq!(d.home_x, 289);
        assert_eq!(d.safe_zone_size, 10);
    }
}
