//! `Envir/Merchant.txt`（部署件盘上文件名 `MerChant.txt`）交易商人配置加载 ——
//! 1:1 复刻 `src/GameSrv/DB/LocalDB.cs:412`（`LoadMerchant`）+ `src/Modules/ScriptEngine/ScriptParsers.cs:683-970`
//! 的商人脚本头（`%PRICERATE` / `+StdMode` / `(...)` 命令位）与 `[goods]` 区。
//!
//! 交付卡：`openmir2-m3-merchant-load`（M3⑤-实现 1）。oracle 调用链见
//! `mir2-rs/tests/parity/m3/M3⑤NPC商店现状盘点报告-20261013.md` §1.A / §1.B。
//!
//! ## 逐字段来源（行号按本仓库 `src/` 实读）
//!
//! - 主文件路径 `M2Share.GetEnvirFilePath("Merchant.txt")`：`LocalDB.cs:424`；
//! - 逐行 `Trim()` + `;` 注释跳过：`LocalDB.cs:431-433`；
//! - 10 列解析 `ScriptName/MapName/X/Y/Name/Flag/Appr/IsCastle/CanMove/MoveTime`：
//!   `LocalDB.cs:434-447`（分隔符 `TextSplitConst = { ' ', '\t' }`，见 `:12`）；
//! - `Name` 以 `"` 开头时 `ArrestStringEx`：`LocalDB.cs:439-442`；
//! - 入库校验 `ScriptName` / `MapName` / `Appr` 非空：`LocalDB.cs:448`；
//! - `X/Y` = `StrToInt16(列, 0)`、`NpcFlag` = `StrToInt16(Flag, 0)`、
//!   `Appr` = `(ushort)StrToInt(Appr, 0)`、`MoveTime` = `StrToInt(MoveTime, 0)`：`:450-460`；
//! - `CastleMerchant = StrToInt(IsCastle, 0) != 0`：`:461-464`；
//! - `BoCanMove = StrToInt(CanMove, 0) != 0 && MoveTime > 0`：`:465-468`；
//! - 商人脚本路径 = `Market_Def/<ScriptName>-<MapName>.txt`
//!   （`Merchant.LoadMerchantScript()` → `ScriptParsers.LoadScriptFile(this, "Market_Def", ScriptName+"-"+MapName, true)`，
//!   `Merchant.LoadMerchantScript`（`src/GameSrv/Npc/Merchant.cs:1096-1102`）；第 4 参 `true` 才收头信息）；
//! - `%PRICERATE`（`>= 55` 才写入，否则保持构造默认 `100`）：`ScriptParsers.cs:683-692`；
//! - `+StdMode`（`>= 0` 入 `ItemTypeList`）：`ScriptParsers.cs:693-702`；
//! - `(...)` 命令位（`IsBuy`…`IsYbDeal`）：`ScriptParsers.cs:703-780`；
//! - `[goods]` 条目 `物品名 数量 补货分钟` → `RefillGoodsList`：`ScriptParsers.cs:946-970`；
//! - `Merchant()` 构造默认 `PriceRate = 100`：`src/GameSrv/Npc/Merchant.cs:86`。
//!
//! ## 建模说明（登记）
//!
//! - **脚本头 / `[goods]` 的解析复用 `crates/script` 的 [`ScriptParsers::load_script_file`]**
//!   （本模块只做「按商人记录逐条取脚本 → 把 [`LoadOutcome`] 的四个头字段搬到记录上」）。
//! - **`SystemShare.CanSellItem` 是常量 `true`**：`src/Modules/SystemModule/SystemShare.cs:841-857`
//!   的 `DisableSellOffList` 检查整段被注释 ⇒ `[goods]` 的 `RefillGoodsList` **不做过滤**，
//!   与解析器收集的 `refill_goods` 等价（本模块不额外过滤）。
//! - **`Initialize` / 挂图 / 幽灵化不在本卡**：oracle 在 `MerchantInitialize`
//!   （`src/GameSrv/Word/WorldServer.Merchant.cs:8-32`）里 `FindMap(MapName) == null` 时把商人从
//!   `MerchantList` 移除、地图书存在才 `LoadMerchantScript()`。本模块只产出**配置记录**并逐条
//!   尝试加载脚本；地图存在性与实体生命周期（`Ghost`/`AddtoMapSuccess`）留给 ⑤-2
//!   `openmir2-m3-merchant-entity-tick`。
//! - **`GoodsList`（在售货架）不在加载期填**：oracle 只在 `Merchant.Run()` 的 5 分钟补货门后
//!   由 `RefillGoods()` 从 `RefillGoodsList` 生成（`Merchant.cs:112/209`），属 ⑤-2。
//! - **`rename_rand`**：`ScriptParsers` 对重名 label 调 `SystemShare.RandomNumber.GetRandomNumber(1, 200)`
//!   （`ScriptParsers.cs:857`）。本模块不持有随机源，故由调用方注入（oracle 语义下的随机源在世界层）；
//!   该随机值只影响内部 label 名，不影响本记录暴露的四个头字段。

use std::path::PathBuf;

use mir2_script::{LocalFs, ScriptInfo, ScriptParsers};
use mir2_shared::hutil32::{
    arrest_string_ex_ref, get_valid_str3, str_to_int, str_to_int16, ArrestWrite,
};

use crate::error::EnvirError;
use crate::paths::envir_file_path;
use crate::text::decode_text;

/// C# `LocalDB.TextSplitConst = { ' ', '\t' }`（`LocalDB.cs:12`）。
pub const MERCHANT_TEXT_SPLIT: [char; 2] = [' ', '\t'];

/// 商人脚本子目录（`Merchant.LoadMerchantScript` 的 `SystemShare.ScriptParsers.LoadScriptFile` 第一实参）。
pub const MERCHANT_SCRIPT_DIR: &str = "Market_Def";

/// `Merchant.PriceRate`（`Merchant.cs:86`）的构造默认值；`%PRICERATE` 低于
/// [`MERCHANT_PRICE_RATE_MIN`] 时不覆盖。
pub const MERCHANT_DEFAULT_PRICE_RATE: i32 = 100;

/// `%PRICERATE` 写入所需的阈值（`ScriptParsers.cs:687`：`nPriceRate >= 55`）。
pub const MERCHANT_PRICE_RATE_MIN: i32 = 55;

/// `Envir/Merchant.txt` 一行对应的商人配置记录（`IMerchant` 的可对拍列）。
///
/// 前 10 个字段来自 `LocalDB.LoadMerchant`（`:435-466`）；`flags` / `price_rate` /
/// `item_type_list` / `refill_goods` 来自该商人的 `Market_Def` 脚本头与 `[goods]` 区
/// （`ScriptParsers.cs:683-970`），脚本缺失时保持默认。
#[derive(Clone, Debug)]
pub struct MerchantRecord {
    /// 脚本名（`IMerchant.ScriptName`，可含 `/` 子目录，如 `封魔谷/恶魔修理师`）。
    pub script_name: String,
    /// 地图名（`IMerchant.MapName`）。
    pub map_name: String,
    /// `CurrX`（`StrToInt16(X, 0)`）。
    pub x: i16,
    /// `CurrY`（`StrToInt16(Y, 0)`）。
    pub y: i16,
    /// 显示名（`IMerchant.ChrName`；原字段带 `"` 时按 `ArrestStringEx` 取引号内）。
    pub chr_name: String,
    /// `IMerchant.NpcFlag`（`StrToInt16(Flag, 0)`）。
    pub npc_flag: i16,
    /// `IMerchant.Appr`（`(ushort)StrToInt(Appr, 0)`）。
    pub appr: u16,
    /// 沙巴克城堡商人（`StrToInt(IsCastle, 0) != 0`）。
    pub castle_merchant: bool,
    /// 可移动（`BoCanMove = StrToInt(CanMove, 0) != 0 && MoveTime > 0`）。
    pub can_move: bool,
    /// 移动间隔（`StrToInt(MoveTime, 0)`）。
    pub move_time: i32,
    /// 脚本头 `(...)` 命令位（`IsBuy`…`IsYbDeal`）。
    pub flags: mir2_script::MerchantFlags,
    /// 脚本 `%PRICERATE`（`>= 55` 生效）的**有效值**：无脚本/无该行/低于阈值时 = 100。
    pub price_rate: i32,
    /// 脚本 `+StdMode` 交易物品类型表（`ItemTypeList`）。
    pub item_type_list: Vec<i32>,
    /// 脚本 `[goods]` 补货表（`RefillGoodsList`）。
    pub refill_goods: Vec<mir2_script::Goods>,
}

impl MerchantRecord {
    /// 该记录对应的脚本文件名（不含 `.txt`）：`<ScriptName>-<MapName>`。
    #[must_use]
    pub fn script_file_stem(&self) -> String {
        format!("{}-{}", self.script_name, self.map_name)
    }
}

/// 一条商人记录 + **同一次**解析产出的完整脚本表（`Merchant.ScriptList`）。
///
/// `Merchant.LoadMerchantScript`（`Merchant.cs:1096-1102`）把
/// `ScriptParsers.LoadScriptFile(this, "Market_Def", ScriptName+"-"+MapName, true)` 的
/// `LoadOutcome.scripts` 直接存进 `Merchant.ScriptList`；本结构保留同一份解析结果，
/// **不允许宿主对同一文件二次解析**（重名 label 会二次抽 `rename_rand`，RNG 流水与 oracle 不等）。
#[derive(Debug)]
pub struct LoadedMerchant {
    /// `LocalDB.LoadMerchant` 的记录（含脚本头字段）。
    pub record: MerchantRecord,
    /// `Merchant.ScriptList`（文件内脚本顺序 = 解析顺序）。
    pub scripts: Vec<ScriptInfo>,
}

/// 解析 `Envir/Merchant.txt` 的**一行**（未加载脚本，脚本头字段为默认值）。
///
/// 返回 `None` 对应 oracle `LoadMerchant` 不入库的行（空行 / `;` 注释 /
/// `ScriptName`/`MapName`/`Appr` 有空的校验不过行，`LocalDB.cs:431-447`）。
#[must_use]
pub fn parse_merchant_line(line: &str) -> Option<MerchantRecord> {
    let trimmed = line.trim();
    // `LocalDB.cs:431-434`：`Trim()` 后空行或首字符 `;` 跳过。
    if trimmed.is_empty() || trimmed.starts_with(';') {
        return None;
    }

    // `:435-440` ScriptName / MapName / X / Y / Name。
    let (script_name, rest) = get_valid_str3(trimmed, &MERCHANT_TEXT_SPLIT);
    let (map_name, rest) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);
    let (s_x, rest) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);
    let (s_y, rest) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);
    let (mut chr_name, rest) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);
    // `:441-444`：名字首字符为 `"` 时 `ArrestStringEx(sName, "\"", "\"", ref sName)`。
    if !chr_name.is_empty() && chr_name.starts_with('"') {
        if let (ArrestWrite::Value(v), _) = arrest_string_ex_ref(&chr_name, '"', '"') {
            chr_name = v;
        }
    }
    // `:445-446` Flag / Appr / IsCastle / CanMove / MoveTime。
    let (s_flag, rest) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);
    let (s_appr, rest) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);
    let (s_is_castle, rest) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);
    let (s_can_move, rest) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);
    let (s_move_time, _) = get_valid_str3(&rest, &MERCHANT_TEXT_SPLIT);

    // `:447`：`if (!string.IsNullOrEmpty(sScript) && !string.IsNullOrEmpty(sMapName) && !string.IsNullOrEmpty(sAppr))`。
    if script_name.is_empty() || map_name.is_empty() || s_appr.is_empty() {
        return None;
    }

    // `:450-466`：类型截断/转换口径逐条照搬。
    let x = str_to_int16(&s_x, 0);
    let y = str_to_int16(&s_y, 0);
    let npc_flag = str_to_int16(&s_flag, 0);
    let appr = str_to_int(&s_appr, 0) as u16;
    let move_time = str_to_int(&s_move_time, 0);
    let castle_merchant = str_to_int(&s_is_castle, 0) != 0;
    let can_move = str_to_int(&s_can_move, 0) != 0 && move_time > 0;

    Some(MerchantRecord {
        script_name,
        map_name,
        x,
        y,
        chr_name,
        npc_flag,
        appr,
        castle_merchant,
        can_move,
        move_time,
        flags: mir2_script::MerchantFlags::default(),
        price_rate: MERCHANT_DEFAULT_PRICE_RATE,
        item_type_list: Vec::new(),
        refill_goods: Vec::new(),
    })
}

impl crate::registry::MapLoader {
    /// `M2Share.GetEnvirFilePath("Merchant.txt")`（`LocalDB.cs:427`）。
    ///
    /// 注意 oracle 字符串是 `"Merchant.txt"`（小写 `erchant`），部署件盘上文件名是
    /// `MerChant.txt`（Windows 大小写不敏感）——这里照抄 oracle 字面量，别改成盘上大小写。
    #[must_use]
    pub fn merchant_path(&self) -> PathBuf {
        envir_file_path(&self.base_path, &self.envir_dir, "", "Merchant.txt")
    }

    /// `LocalDB.LoadMerchant`（`:412-473`）+ 逐商人 `LoadMerchantScript`（`Merchant.cs:1096`）的
    /// 1:1 移植。
    ///
    /// 返回 `Ok(None)` 对应 oracle `File.Exists(sFileName) == false`（不进循环、无记录）；
    /// `Ok(Some(records))` 对应逐行入库并逐条加载 `Market_Def/<ScriptName>-<MapName>.txt`
    /// 的商人脚本头 / `[goods]`。脚本文件缺失时保持头字段默认（oracle `LogService.Error`
    /// 后不写字段，见 `ScriptParsers.cs:978`）。
    ///
    /// `rename_rand` 透传给 `crates/script` 的重名 label 改名（oracle
    /// `SystemShare.RandomNumber.GetRandomNumber(1, 200)`）。
    ///
    /// # Errors
    /// - 主文件存在但读取失败；
    /// - 某商人的脚本解析抛 `LoadPanic`（C# 侧异常穿透）。
    pub fn load_merchants_loaded(
        &self,
        rename_rand: &mut dyn FnMut(i32, i32) -> i32,
    ) -> Result<Option<Vec<LoadedMerchant>>, EnvirError> {
        self.load_merchants_loaded_filtered(|_| true, rename_rand)
    }

    /// **L2-5 ④b-1**：[`Self::load_merchants_loaded`] + **逐条准入谓词**（装配期按区归属过滤）。
    ///
    /// `keep` 在 `parse_merchant_line` 得到记录之后、`ScriptParsers::load_script_file` **之前**
    /// 判定：被拒记录**不解析脚本** ⇒ 不抽 `rename_rand`（重名 label 改名的
    /// `GetRandomNumber(1, 200)`，`ScriptParsers.cs:857`）。这是"先过滤后抽"的唯一落点——
    /// 在 [`crate::merchant::MapLoader::load_merchants_loaded`] 返回后再过滤**已经太晚**
    /// （抽数已发生，2 区的 RNG 流会被不属于本区的条目污染）。
    ///
    /// `keep` 只看已解析的 [`MerchantRecord`]（`map_name`/`x`/`y`），不消费记录；返回 `false`
    /// 的记录**完全不出现在结果里**（调用方的 `records` 计数只含存活记录，被拒条目由调用方
    /// 自己计数/记日志）。
    ///
    /// `keep` 恒真 ⇒ 与 [`Self::load_merchants_loaded`] 逐字节等价（同一循环、同一抽数序列）。
    ///
    /// # Errors
    /// 同 [`Self::load_merchants_loaded`]。
    pub fn load_merchants_loaded_filtered(
        &self,
        keep: impl Fn(&MerchantRecord) -> bool,
        rename_rand: &mut dyn FnMut(i32, i32) -> i32,
    ) -> Result<Option<Vec<LoadedMerchant>>, EnvirError> {
        let path = self.merchant_path();
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(EnvirError::Io { path, source }),
        };
        let text = decode_text(&bytes);
        let lines: Vec<String> = text.lines().map(str::to_string).collect();

        let envir_root = self.base_path.join(&self.envir_dir);
        let parsers = ScriptParsers::new();
        let fs = LocalFs;

        let mut out = Vec::with_capacity(lines.len());
        for line in &lines {
            let Some(mut record) = parse_merchant_line(line) else {
                continue;
            };
            // **L2-5 ④b-1**：准入判定必须在脚本解析（⇒ `rename_rand` 抽数）之前。
            if !keep(&record) {
                continue;
            }
            let stem = record.script_file_stem();
            let mut scripts = Vec::new();
            match parsers.load_script_file(
                &fs,
                &envir_root,
                MERCHANT_SCRIPT_DIR,
                &stem,
                true,
                rename_rand,
            ) {
                Ok(Some(outcome)) => {
                    record.flags = outcome.merchant_flags;
                    record.price_rate = outcome.price_rate.unwrap_or(MERCHANT_DEFAULT_PRICE_RATE);
                    record.item_type_list = outcome.item_type_list;
                    record.refill_goods = outcome.refill_goods;
                    scripts = outcome.scripts;
                }
                // oracle：`LogService.Error("Script file not found: ...")`，四个头字段保持默认。
                Ok(None) => {}
                Err(reason) => {
                    return Err(EnvirError::MerchantScriptLoad {
                        script: stem,
                        reason: reason.to_string(),
                    });
                }
            }
            out.push(LoadedMerchant { record, scripts });
        }
        Ok(Some(out))
    }

    /// `LocalDB.LoadMerchant`（`:412-473`）+ 逐商人 `LoadMerchantScript`（`Merchant.cs:1096`）
    /// 的 1:1 移植（**只取记录与四个头字段**）。
    ///
    /// 等价于 [`Self::load_merchants_loaded`] 但丢弃 `LoadOutcome.scripts`；保留给不消费
    /// 商人脚本表的调用方/旧用例。需要 `GotoLable` 的宿主必须用 `load_merchants_loaded`
    /// （否则就是对同一文件二次解析，见 [`LoadedMerchant`]）。
    ///
    /// # Errors
    /// 同 [`Self::load_merchants_loaded`]。
    pub fn load_merchants(
        &self,
        rename_rand: &mut dyn FnMut(i32, i32) -> i32,
    ) -> Result<Option<Vec<MerchantRecord>>, EnvirError> {
        Ok(self
            .load_merchants_loaded(rename_rand)?
            .map(|list| list.into_iter().map(|m| m.record).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 部署件 `Merchant.txt:55` 形态（`盟重土城/仓库 0145 9 12 仓库保管员 0 9 0`）。
    #[test]
    fn parses_deployed_space_shape() {
        let r = parse_merchant_line("盟重土城/仓库 0145 9 12 仓库保管员 0 9 0").expect("应入库");
        assert_eq!(r.script_name, "盟重土城/仓库");
        assert_eq!(r.map_name, "0145");
        assert_eq!((r.x, r.y), (9, 12));
        assert_eq!(r.chr_name, "仓库保管员");
        assert_eq!(r.npc_flag, 0);
        assert_eq!(r.appr, 9);
        assert!(!r.castle_merchant);
        // CanMove / MoveTime 缺列 ⇒ 0 / 0 ⇒ 不可移动。
        assert!(!r.can_move);
        assert_eq!(r.move_time, 0);
        // 未加载脚本 ⇒ 默认 PriceRate 100、空表、默认 flags。
        assert_eq!(r.price_rate, MERCHANT_DEFAULT_PRICE_RATE);
        assert!(r.item_type_list.is_empty());
        assert!(r.refill_goods.is_empty());
        assert!(!r.flags.is_buy && !r.flags.is_storage);
    }

    /// 部署件 `Merchant.txt:1` 形态：脚本名含 `/`、名字无引号、行尾多余 0 列被丢弃。
    #[test]
    fn parses_extra_trailing_columns() {
        let r = parse_merchant_line(
            "LEGM2.CC假人NPC/假人上线NPC\tjiaren\t16\t8\t假人上线点我\t0\t27\t0\t0\t0\t0\t0",
        )
        .expect("应入库");
        assert_eq!(r.script_name, "LEGM2.CC假人NPC/假人上线NPC");
        assert_eq!(r.map_name, "jiaren");
        assert_eq!((r.x, r.y), (16, 8));
        assert_eq!(r.appr, 27);
        assert_eq!(r.move_time, 0);
    }

    /// 名字是**单个**带 `"` 的 token 时，按 `ArrestStringEx` 取引号内（`LocalDB.cs:441-444`）。
    #[test]
    fn unquotes_single_token_name() {
        let r = parse_merchant_line("A/店 0 1 2 \"卫家店\" 0 3 0").expect("应入库");
        assert_eq!(r.chr_name, "卫家店");
    }

    /// **牙齿**：`GetValidStr3` 不感知引号（`HUtil32.cs:390-392`：纯 `Split(div, 2)`）⇒
    /// 名字里带空格时 oracle 会把它切断（`"某某 老板"` ⇒ `ChrName="某某`，后续列错位）。
    /// 若有人把分词"修"成引号感知，本用例必红。
    #[test]
    fn quoted_name_with_space_is_split_like_oracle() {
        let r = parse_merchant_line("A/店 0 1 2 \"某某 老板\" 0 3 0").expect("应入库");
        assert_eq!(r.chr_name, "\"某某");
        // 错位后：Flag=`老板"`（→0）、Appr=`0`、IsCastle=`3`（→true）、CanMove=`0`。
        assert_eq!(r.npc_flag, 0);
        assert_eq!(r.appr, 0);
        assert!(r.castle_merchant);
    }

    /// `CastleMerchant` / `BoCanMove` 的 oracle 判定（`LocalDB.cs:459-466`）。
    #[test]
    fn castle_and_move_flags() {
        let castle = parse_merchant_line("A/店 0 1 2 甲 0 3 1 0 0").unwrap();
        assert!(castle.castle_merchant);
        assert!(!castle.can_move);
        // CanMove=1 但 MoveTime=0 ⇒ 仍不可移动（`&& MoveTime > 0`）。
        let no_time = parse_merchant_line("A/店 0 1 2 甲 0 3 0 1 0").unwrap();
        assert!(!no_time.can_move);
        let movable = parse_merchant_line("A/店 0 1 2 甲 0 3 0 1 30").unwrap();
        assert!(movable.can_move);
        assert_eq!(movable.move_time, 30);
    }

    // ---- **L2-5 ④b-1**：准入谓词在 `rename_rand` 抽数**之前** → 被拒记录零抽数 ----

    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::MapLoader;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mir2-envir-merchant-test-{}-{tag}-{n}",
            std::process::id()
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("清旧临时目录");
        }
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    /// 无 BOM 文本按 cp936 解码（[`crate::decode_text`]）⇒ 夹具必须写 **GBK**，
    /// 否则 UTF-8 的汉字尾字节会吞掉空格分隔符，行被解析成错误列数。
    fn write_file(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("有父目录")).unwrap();
        let (bytes, _, _) = encoding_rs::GBK.encode(text);
        std::fs::write(path, &bytes[..]).unwrap();
    }

    /// 两条商人记录、两条脚本，**每条脚本各含一组重名 `[@main]`**（⇒ 各 1 次
    /// `rename_rand(1, 200)`）。没有重名 label 的夹具会让"零抽数"断言失去判决力。
    fn fixture_base(tag: &str) -> PathBuf {
        let base = temp_dir(tag);
        write_file(
            &base.join("Envir").join("Merchant.txt"),
            "A/店 m0 1 2 甲 0 3 0
B/店 m0 5 6 乙 0 4 0
",
        );
        for stem in ["A/店-m0", "B/店-m0"] {
            write_file(
                &base
                    .join("Envir")
                    .join("Market_Def")
                    .join(format!("{stem}.txt")),
                "[@main]
#ACT
break

[@main]
#SAY
hi
",
            );
        }
        base
    }

    /// **正面判据（总监 2026-11-22 点名）**：谓词恒假 ⇒ **零抽数**；谓词恒真 ⇒ 与无过滤入口
    /// **同抽数、同序列、同记录**（`slicing=0` / N=1 逐字节不变的 envir 侧证据）。
    /// 变异：把 `keep` 移到 `load_script_file` 之后 ⇒ 恒假仍抽 2 次 ⇒ 本用例红。
    #[test]
    fn filtered_loader_judges_before_rename_rand_draws() {
        let base = fixture_base("draws");
        let loader = MapLoader::new(&base, "Map", "Envir");

        // 基线：无过滤入口（N=1 现网路径）。
        let mut seq_all = Vec::new();
        let mut rr = |min: i32, max: i32| {
            seq_all.push(format!("{min}..{max}"));
            min
        };
        let plain = loader
            .load_merchants_loaded(&mut rr)
            .expect("基线装载")
            .expect("Merchant.txt 存在");
        assert_eq!(plain.len(), 2, "两条记录入库");
        assert_eq!(seq_all.len(), 2, "每条脚本一组重名 label ⇒ 恰 2 抽");

        // keep 恒真：与基线同抽数、同参数序列、同记录集合。
        let mut seq_true = Vec::new();
        let mut rr_true = |min: i32, max: i32| {
            seq_true.push(format!("{min}..{max}"));
            min
        };
        let kept_all = loader
            .load_merchants_loaded_filtered(|_| true, &mut rr_true)
            .expect("keep 恒真装载")
            .expect("Merchant.txt 存在");
        assert_eq!(seq_true, seq_all, "谓词恒真 ⇒ 抽数序列与 N=1 相同");
        assert_eq!(kept_all.len(), plain.len());
        for (a, b) in kept_all.iter().zip(plain.iter()) {
            assert_eq!(a.record.chr_name, b.record.chr_name);
            assert_eq!(a.record.map_name, b.record.map_name);
            assert_eq!((a.record.x, a.record.y), (b.record.x, b.record.y));
        }

        // keep 恒假：零抽数（判定发生在 `load_script_file` 之前）。
        let mut seq_none = Vec::new();
        let mut rr_none = |min: i32, max: i32| {
            seq_none.push(format!("{min}..{max}"));
            min
        };
        let kept_none = loader
            .load_merchants_loaded_filtered(|_| false, &mut rr_none)
            .expect("keep 恒假装载")
            .expect("Merchant.txt 存在");
        assert!(kept_none.is_empty(), "恒假 ⇒ 无记录");
        assert!(
            seq_none.is_empty(),
            "恒假 ⇒ 零抽数（若抽了，2 区 RNG 流已被污染）"
        );

        // 只留一条：只解析存活的那一条（抽数 = 1）。
        let mut seq_one = Vec::new();
        let mut rr_one = |min: i32, max: i32| {
            seq_one.push(format!("{min}..{max}"));
            min
        };
        let kept_one = loader
            .load_merchants_loaded_filtered(|r| r.chr_name == "甲", &mut rr_one)
            .expect("keep 一条装载")
            .expect("Merchant.txt 存在");
        assert_eq!(kept_one.len(), 1);
        assert_eq!(kept_one[0].record.chr_name, "甲");
        assert_eq!(seq_one.len(), 1, "只有存活记录进入脚本解析（恰 1 抽）");
    }

    /// 空行 / `;` 注释 / `Appr` 缺列 ⇒ 不入库（`LocalDB.cs:431-447`）。
    #[test]
    fn skips_blank_comment_and_incomplete_rows() {
        assert!(parse_merchant_line("").is_none());
        assert!(parse_merchant_line("   ").is_none());
        assert!(parse_merchant_line(";比奇城").is_none());
        // 缺 Appr（第 7 列）：到 `0` 之后 Appr 为空 ⇒ 校验不过。
        assert!(parse_merchant_line("A/店 0 1 2 甲 0").is_none());
        // 没有第二个 token（MapName 空）⇒ 校验不过。
        assert!(parse_merchant_line("A/店").is_none());
    }
}
