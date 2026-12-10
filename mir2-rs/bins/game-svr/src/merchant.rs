//! 商人**宿主装载层**（卡 `openmir2-m3-merchant-entity-tick`，M3⑤-实现 2 第①/②片）。
//!
//! 本层把 ⑤-1 的 `crates/envir` 商人记录接到世界实体，并落 owner 转交的必做项：
//!
//! - **O-1（FindMap 门）**：`WorldServer.Merchant.cs:8-25` 的 `SystemShare.MapMgr.FindMap(MapName)
//!   != null` —— 不满足则**丢弃该记录**（oracle `Error + RemoveAt`）。部署件读数（两 reviewer +
//!   真机向量）：**131 → 131（门不触发，`dropped=[]`）** —— `FindMap`（`MapManager.cs:146`）按
//!   **逻辑名**（`|` 前）查表，不看 `.map` 文件名，而 `MapInfo.txt:1/:10/:21` 三段俱在。宿主侧
//!   等价物 = `MapRegistry::id_of`（合成用例 `find_map_gate_drops_unknown_map` 才是门的牙齿）。
//! - **O-2（`rename_rand` 注入）**：`ScriptParsers.cs:857` 的重名 label 改名走
//!   `SystemShare.RandomNumber.GetRandomNumber(1, 200)` —— 由本层把**共享 `world.rng`** 的
//!   `get_random_number(1, 200)` 注入 `MapLoader::load_merchants`（不另开私有流；站点经
//!   `crates/world-bevy::merchant::merchant_rename_rand` 归 `merchant` 组）。
//!
//! ## 与 oracle 的建模差异（登记）
//! - `ProcessRefillIndex`（`ScriptParsers.cs:838`，全局 `CurrentMerchantIndex++`）⑤-1 未随记录暴露
//!   ⇒ 置 0（只影响 `Merchant.Run` 的补货延时门，见 `crates/world-bevy::merchant`）。
//! - 次序：oracle `LocalDB.LoadMerchant` 正序构造抽、`MerchantList` 正序（倒序 `Initialize`
//!   **不**重排它）、`MerchantInitialize` 只把 `AddToMap` 的 `obj_list` 追加序倒过来。⇒ 本层
//!   **正序** [`mir2_world_bevy::World::merchant_ctor_run_delay`] + **正序**
//!   [`mir2_world_bevy::World::insert_merchant`] 建实体（槽位序 = 文件序 = tick 序），仅
//!   **倒序** [`mir2_world_bevy::World::attach_merchant_to_map`] 落格（`obj_list` 反序）；
//!   见 [`spawn_merchants`]（reviewer-5 `0f220cac` F-1 返工）。
//! - `is_hide`：`Merchant.txt` 记录恒 `false`（`LocalDB.LoadMerchant` 的 `new Merchant` 不置位）；
//!   **隐藏 `QFunction` 走 `LocalDB.cs:220` 的 `IsHide = true`**，由 [`qfunction_spawn`] 注入
//!   （卡 `openmir2-qfunction-hidden-merchant-world-wiring`）。oracle `MerchantInitialize` 在
//!   `LoadMerchantScript` 之前读它，故 `Merchant.txt` 侧仍为默认 `false`，1:1 成立。

use mir2_envir::{MapLoader, MerchantRecord, QuestNpcRecord};
use mir2_script::ScriptInfo;
use mir2_shared::rng::RandomNumber;
use mir2_world_bevy::merchant::{MerchantFlags, MerchantGoods, MerchantSpawn, MerchantState};

use crate::downlink::{npc_display, DisplayTable};
use crate::npc::{MerchantNpc, MerchantScriptBook, NpcDef};

/// 装载结果读数（O-1 的真机判据：`records` vs `kept`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MerchantLoadReport {
    /// `LocalDB.LoadMerchant` 入库的记录数（部署件 = 131）。
    pub records: usize,
    /// 过 `FindMap` 门后留在世界里的记录数（部署件 = 131，门不触发）。
    pub kept: usize,
    /// 被 `FindMap` 门丢弃的 `(ChrName, MapName)`（部署件 = 空；合成用例才触发门）。
    pub dropped_unknown_map: Vec<(String, String)>,
    /// **L2-5 ④b-1**：被准入谓词在**脚本解析之前**丢弃的记录数（按区分装载时；单区恒 0）。
    ///
    /// 这些记录不进 `records`（`records` = 存活记录），也不消耗 `rename_rand` 抽数。
    pub zone_filtered: usize,
}

/// 与 [`MerchantSpawn`] 下标对齐的脚本种子（`Merchant.ScriptList` + 说词变量所需字段）。
///
/// 来自 [`mir2_envir::LoadedMerchant`] 的**同一次**解析（禁止宿主二次解析：重名 label 会
/// 二次抽 `rename_rand`，见 `crates/envir::LoadedMerchant` 的文档）。
#[derive(Debug)]
pub struct MerchantScriptSeed {
    pub chr_name: String,
    pub script_name: String,
    pub map_name: String,
    pub x: i16,
    pub y: i16,
    pub price_rate: i32,
    /// `Merchant.ScriptList`（`Merchant.LoadMerchantScript`，`Merchant.cs:1096-1102`）。
    pub scripts: Vec<ScriptInfo>,
}

/// `MerchantRecord` + `map_id` → [`MerchantSpawn`]（逐字段；不显式命名 `crates/script` 类型，
/// 避免给宿主引入脚本引擎的直接依赖）。
#[must_use]
pub fn to_spawn(record: mir2_envir::MerchantRecord, map_id: usize) -> MerchantSpawn {
    let refill_goods = record
        .refill_goods
        .into_iter()
        .map(|g| MerchantGoods {
            item_name: g.item_name,
            count: g.count,
            refill_time: g.refill_time,
            // `Goods.RefillTick` 由脚本解析置 0（`ScriptParsers.cs:965`）。
            refill_tick: 0,
        })
        .collect();
    let f = record.flags;
    let flags = MerchantFlags {
        is_buy: f.is_buy,
        is_sell: f.is_sell,
        is_make_drug: f.is_make_drug,
        is_prices: f.is_prices,
        is_storage: f.is_storage,
        is_getback: f.is_getback,
        is_upgradenow: f.is_upgradenow,
        is_get_backupgnow: f.is_get_backupgnow,
        is_repair: f.is_repair,
        is_sup_repair: f.is_sup_repair,
        is_send_msg: f.is_send_msg,
        is_use_item_name: f.is_use_item_name,
        is_offline_msg: f.is_offline_msg,
        is_yb_deal: f.is_yb_deal,
    };
    MerchantSpawn {
        name: record.chr_name,
        x: i32::from(record.x),
        y: i32::from(record.y),
        map_id,
        state: MerchantState::new(
            record.script_name,
            record.map_name,
            record.npc_flag,
            record.appr,
            record.price_rate,
            record.castle_merchant,
            record.can_move,
            record.move_time,
            flags,
            record.item_type_list,
            refill_goods,
            0,
        ),
    }
}

/// **隐藏商人 `QFunction` 的 `MerchantSpawn`**（`LocalDB.QFunctionNpc()`，`LocalDB.cs:192-232`）。
///
/// 逐字段照 oracle 的 `new Merchant { … }`（`:210-222`）：
///
/// | oracle 字段 | 本函数 |
/// | --- | --- |
/// | `MapName = "0"` / `CurrX = 0` / `CurrY = 0` | `record.map_name` / `curr_x` / `curr_y`（`crates/envir` 恒这两个值） |
/// | `ChrName = "QFunction"` | `record.chr_name` |
/// | `NpcFlag = 0` / `Appr = 0` | `record.npc_flag` / `record.appr` |
/// | `FilePath = Market_Def` | 不落世界态（脚本装载在 `NpcHost`，按 `record.file_path` 拼路径） |
/// | `ScriptName = "QFunction"` | `MerchantState::script_name`（= `record.script_name`） |
/// | `IsHide = true` | `MerchantState::is_hide`（`MerchantInitialize` 的挂图失败移除例外，`WorldServer.Merchant.cs:16`） |
/// | `IsQuest = false` | 不落世界态（`Merchant` 侧无消费点；`NpcDef::is_quest` 在脚本宿主） |
/// | ctor 缺省 `PriceRate=100` / `CastleMerchant=false` / `BoCanMove=false` / `MoveTime=0` / 全 `Is*` false | `MerchantState::new` 的实参 |
///
/// **`run_tick` 必须由调用方用构造段账本预置**（`CtorFoldSite::HiddenQFunction` 的第 1 抽 =
/// `BaseObject.cs:439` 的 `Random(1500)`）——`insert_merchant` 见
/// [`mir2_world_bevy::merchant::MERCHANT_RUN_TICK_UNSET`] 才会补抽 4 次，重抽会让共享 RNG 流错位。
#[must_use]
pub fn qfunction_spawn(record: &QuestNpcRecord, map_id: usize) -> MerchantSpawn {
    let script_name = record
        .script_name
        .clone()
        .unwrap_or_else(|| record.chr_name.clone());
    let mut state = MerchantState::new(
        script_name,
        record.map_name.clone(),
        record.npc_flag,
        record.appr,
        100,
        false,
        false,
        0,
        MerchantFlags::default(),
        Vec::new(),
        Vec::new(),
        0,
    );
    state.is_hide = record.is_hide;
    MerchantSpawn {
        name: record.chr_name.clone(),
        x: i32::from(record.curr_x),
        y: i32::from(record.curr_y),
        map_id,
        state,
    }
}

/// **`QFunction` 进世界 `MerchantList`**（`LogClass.QFunctionNpc()` 的 `AddMerchant`，
/// `LocalDB.cs:223`）。
///
/// 调用时机 = `LoadMapQuest`（`GameApp.cs:184`，构造段 fold 段③）之后、`LoadMerchant`
/// （`:227`，`spawn_merchants_with_scripts` 的 ctor 抽）**之前** ⇒ 实体槽位序 = `MerchantList`
/// 序 = `[QFunction, …Merchant.txt]`，`ProcessMerchants`（`WorldServer.Merchant.cs:68`）正序
/// tick 时 QFunction **最先** Run。**挂图不在这里做**：`MerchantInitialize`（`:8`）倒序遍历
/// `MerchantList` ⇒ QFunction 排在**最后**挂图（`obj_list` 追加序），由调用方在商人挂完之后调
/// [`mir2_world_bevy::World::attach_merchant_to_map`]。
///
/// `run_tick` = 构造段账本值（见 [`qfunction_spawn`]）；返回 `Some(id)` = 已入世界。
pub fn insert_hidden_qfunction(
    world: &mut mir2_world_bevy::World,
    record: &QuestNpcRecord,
    map_id: usize,
    run_tick: i64,
) -> Option<i32> {
    let mut spawn = qfunction_spawn(record, map_id);
    spawn.state.run_tick = run_tick;
    world.insert_merchant(spawn)
}

/// `[Setup] ClearExpireUpgradeWeaponDays` → 每个商人的 [`MerchantState::clear_expire_upgrade_days`]。
///
/// oracle 的 `ClearExpreUpgradeListData`（`Merchant.cs:1076-1088`）在 `Merchant.Run` 的 10min
/// 门里按该配置删过期在途升级（部署 3 天；`GameSvrConf.cs:1423` 缺省 8）。
pub fn set_upgrade_clear_days(world: &mut mir2_world_bevy::World, days: u8) {
    for id in world.merchant_ids_sorted() {
        if let Some(st) = world.entities.merchant_mut(id) {
            st.clear_expire_upgrade_days = days;
        }
    }
}

/// `LocalDB.LoadMerchant`（含 ⑤-1 的脚本头装配）+ **O-1 FindMap 门** + **O-2 `rename_rand`**。
///
/// `resolve_map` = `SystemShare.MapMgr.FindMap(MapName)` 的宿主等价物
/// （生产传入 `|n| registry.id_of(n)`；单测传入合成闭包）。
///
/// 返回 `Ok(None)` 对应 oracle `File.Exists(sFileName) == false`（无 `Merchant.txt` ⇒ 无记录）。
///
/// # Errors
/// 主文件读失败 / 脚本解析抛 `LoadPanic`（见 `crates/envir` 的 `load_merchants`）。
pub fn load_merchant_spawns(
    loader: &MapLoader,
    resolve_map: impl Fn(&str) -> Option<usize>,
    rng: &mut RandomNumber,
) -> Result<
    (
        Vec<MerchantSpawn>,
        MerchantLoadReport,
        Vec<MerchantScriptSeed>,
    ),
    String,
> {
    load_merchant_spawns_filtered(loader, resolve_map, None, rng)
}

/// [`load_merchant_spawns`] + **逐条准入谓词**（**L2-5 ④b-1** 的按区装载入口）。
///
/// `keep = None` ⇒ 与 [`load_merchant_spawns`] **逐字节相同**（同一 envir 入口、同一抽数序列；
/// `slicing=0` / N=1 走这条）。
///
/// `keep = Some(p)` ⇒ 谓词在 `crates/envir` 的**脚本解析之前**判定（`load_merchants_loaded_filtered`）：
/// 被拒记录不解析 `Market_Def` 脚本 ⇒ **不抽 `rename_rand`**。谓词只看已解析记录
/// （`map_name`/`x`/`y`）；调用方负责把逻辑图名解析成 `map_id` 并决定"未在册名字"归谁
/// （区 0 放行、区 k 拒绝——见 `zone::RegionLayout::static_owned_name`）。
///
/// 被拒条目不进 `records`/`dropped_unknown_map`，计入 `report.zone_filtered`。
///
/// # Errors
/// 同 [`load_merchant_spawns`]。
pub fn load_merchant_spawns_filtered(
    loader: &MapLoader,
    resolve_map: impl Fn(&str) -> Option<usize>,
    keep: Option<&dyn Fn(&MerchantRecord) -> bool>,
    rng: &mut RandomNumber,
) -> Result<
    (
        Vec<MerchantSpawn>,
        MerchantLoadReport,
        Vec<MerchantScriptSeed>,
    ),
    String,
> {
    // O-2：`SystemShare.RandomNumber.GetRandomNumber(1, 200)`（`ScriptParsers.cs:857`）。
    // 经 `crates/world-bevy::merchant::merchant_rename_rand` 转发 ⇒ `#[track_caller]` 记到的站点是
    // `crates/world-bevy/src/merchant.rs`（`merchant` 组），**不**在宿主产生未归类站点。
    let mut rename_rand =
        |min: i32, max: i32| mir2_world_bevy::merchant::merchant_rename_rand(rng, min, max);
    let mut zone_filtered = 0usize;
    let records = match keep {
        None => loader.load_merchants_loaded(&mut rename_rand),
        Some(keep) => {
            let dropped = std::cell::Cell::new(0usize);
            let out = loader.load_merchants_loaded_filtered(
                |record| {
                    let ok = keep(record);
                    if !ok {
                        dropped.set(dropped.get() + 1);
                    }
                    ok
                },
                &mut rename_rand,
            );
            zone_filtered = dropped.get();
            out
        }
    }
    .map_err(|e| e.to_string())?
    .unwrap_or_default();
    let total = records.len();
    let mut spawns = Vec::with_capacity(total);
    let mut seeds = Vec::with_capacity(total);
    let mut dropped_unknown_map = Vec::new();
    for loaded in records {
        let record = loaded.record;
        // O-1：`FindMap(MapName) == null ⇒ Error + RemoveAt`（`WorldServer.Merchant.cs:24-31`）。
        match resolve_map(&record.map_name) {
            Some(map_id) => {
                seeds.push(MerchantScriptSeed {
                    chr_name: record.chr_name.clone(),
                    script_name: record.script_name.clone(),
                    map_name: record.map_name.clone(),
                    x: record.x,
                    y: record.y,
                    price_rate: record.price_rate,
                    scripts: loaded.scripts,
                });
                spawns.push(to_spawn(record, map_id));
            }
            None => dropped_unknown_map.push((record.chr_name, record.map_name)),
        }
    }
    let report = MerchantLoadReport {
        records: total,
        kept: spawns.len(),
        dropped_unknown_map,
        zone_filtered,
    };
    Ok((spawns, report, seeds))
}

/// 把装载好的商人逐条挂图，**按 oracle 的两个独立次序**（owner `b311a876b1` 裁决 +
/// reviewer-5 `0f220cac` F-1 返工）：
///
/// 1. `LocalDB.LoadMerchant` 是**正序**逐条 `new Merchant()`（ctor 抽 `RunTick`，
///    `BaseObject.cs:439`）⇒ 先正序 [`mir2_world_bevy::World::merchant_ctor_run_delay`] 把每条构造抽
///    落定（取数次序 = 文件行序）；
/// 2. `MerchantList` 由 `AddMerchant` **正序**追加，`MerchantInitialize`
///    （`WorldServer.Merchant.cs:8-10`）的 `for (i = Count-1; i >= 0; i--)` **不重排它**，
///    `ProcessMerchants`（`:68`）又从 `MerchantPosition` 起**正序**遍历 ⇒ **实体槽位序
///    （[`mir2_world_bevy::World::merchant_ids_sorted`] / `merchant_tick` 的 pass 内次序）必须是文件正序**；
/// 3. 倒序只作用于 `Initialize()` 里 `AddToMap` 对 map cell `obj_list` 的**追加次序**
///    ⇒ **只有挂图这一步倒序**。
///
/// ⇒ 先**正序** [`mir2_world_bevy::World::insert_merchant`] 建实体（槽位序 = 文件序）、再**倒序**
/// [`mir2_world_bevy::World::attach_merchant_to_map`] 落格（`obj_list` 追加 = 反序）。两个次序解耦，
/// **不可**把整个 spawn 循环一起 `rev()`（那会把 tick 次序也反过来；reviewer-5 F-1 自复现过）。
///
/// 返回 `(挂图成功数, 挂图失败被移除的 ChrName)`。
///
/// **T-154 Minor-3 返工**：`displays` 由**调用方**传入并**透传**给
/// [`spawn_merchants_with_scripts`]。旧实现自建 `DisplayTable::new()` 后丢弃 ⇒ 走本包装的
/// 调用方既拿不到登记结果、也拿不到 `Dir = 4` 的初值补齐，展示表登记被静默吞掉。
#[must_use]
#[cfg(test)]
pub fn spawn_merchants(
    world: &mut mir2_world_bevy::World,
    spawns: Vec<MerchantSpawn>,
    displays: &mut DisplayTable,
) -> (usize, Vec<String>) {
    let (kept, failed, _book) = spawn_merchants_with_scripts(world, spawns, Vec::new(), displays);
    (kept, failed)
}

/// [`spawn_merchants`] + **商人脚本表**（`Merchant.ScriptList`，按世界实体 id 建索引）。
///
/// `seeds` 与 `spawns` **下标对齐**（来自 [`load_merchant_spawns`]）；空 `seeds` = 不建表
/// （旧调用方/单测）。只有**挂图成功**的商人进入脚本表——oracle `MerchantInitialize` 在
/// `AddtoMap`/`FindMap` 失败时 `RemoveAt`，不会执行 `LoadMerchantScript`（`WorldServer.Merchant.cs:8-31`）。
///
/// 次序约束（reviewer-5 `0f220cac` F-1 + owner `b311a876b1`）不变：正序建实体、倒序挂图。
#[must_use]
pub fn spawn_merchants_with_scripts(
    world: &mut mir2_world_bevy::World,
    mut spawns: Vec<MerchantSpawn>,
    seeds: Vec<MerchantScriptSeed>,
    displays: &mut DisplayTable,
) -> (usize, Vec<String>, MerchantScriptBook) {
    debug_assert!(
        seeds.is_empty() || seeds.len() == spawns.len(),
        "seeds 必须与 spawns 下标对齐"
    );
    // ① `LocalDB.LoadMerchant` 正序构造抽（每条 1 次；站点归 `merchant` 组）。
    for spawn in spawns.iter_mut() {
        spawn.state.run_tick = world.merchant_ctor_run_delay();
    }
    // ② `MerchantList` 正序建实体：实体槽位序 = 文件序 ⇒ `merchant_ids_sorted`/`merchant_tick` 正序。
    let mut seeds = seeds.into_iter();
    let pending: Vec<(Option<i32>, String, Option<MerchantScriptSeed>)> = spawns
        .into_iter()
        .map(|spawn| {
            let name = spawn.name.clone();
            (world.insert_merchant(spawn), name, seeds.next())
        })
        .collect();
    // ③ `MerchantInitialize` 倒序挂图：只有 `AddToMap` 的 `obj_list` 追加序是反序。
    let mut kept = 0;
    let mut failed = Vec::new();
    let mut book = MerchantScriptBook::new(0);
    for (id, name, seed) in pending.into_iter().rev() {
        match id {
            Some(id) if world.attach_merchant_to_map(id) => {
                kept += 1;
                // **卡 `openmir2-npc-display-table`**：挂图成功的商人登记展示表，否则
                // `drain_aoi_downlink` 的 `displays.get` 守卫会跳过 ⇒ 客户端看不见商人。
                // 字段口径同固定 NPC（`Merchant : NormNpc`：Light=2、RaceImg=50）——
                // `Appr` 在商人侧存于 `MerchantState.appr`（`BaseObject.Appr` 的镜像），
                // 不在 `Entity.appr`。
                if let Some(e) = world.entities.get_mut(id) {
                    // **T-154 Minor-2**：oracle `BaseObject()` ctor `Dir = 4`（`BaseObject.cs:378`），
                    // `Merchant()` ctor 不覆写 ⇒ 首个 `TurnTo` 之前 `Dir` 恒 4。
                    // `EntitySpawn::new` 的 `ai.dir` 缺省 0 ⇒ 宿主补齐后再投影进展示表。
                    e.ai.dir = crate::downlink::NPC_INITIAL_DIR;
                    let appr = e.merchant_state.merchant.as_ref().map_or(0, |m| m.appr);
                    displays.set(
                        id,
                        npc_display(e.ai.dir, e.appearance.race_img, appr, &name),
                    );
                }
                // **卡 `openmir2-castle-potion-buy-response`**：等价 oracle `Merchant.LoadNpcData`
                // 末尾的一次性 `RefillGoods()`（`Merchant.cs:1070`）——挂图成功即把脚本 `[goods]`
                // 装进在售货架；否则要等 `Run` 的 30s 计时支，进图几秒内 `645` 是空货架。
                world.merchant_refill_goods_now(id);
                if let Some(seed) = seed {
                    book.insert(MerchantNpc {
                        def: std::rc::Rc::new(NpcDef {
                            chr_name: seed.chr_name,
                            // `Merchant.LoadMerchantScript`（`Merchant.cs:1096-1102`）：先把 Path 设为 Market_Def，
                            // CHECKNAMELIST 一类条件按它拼相对路径。
                            file_path: "Market_Def".to_string(),
                            script_name: Some(seed.script_name),
                            is_hide: false,
                            is_quest: false,
                            loaded: !seed.scripts.is_empty(),
                            scripts: seed.scripts,
                            actor_id: id,
                        }),
                        price_rate: seed.price_rate,
                        // `NormNpc.Initialize` 的 `CastleMgr.InCastleWarArea(this)`：城堡家族（⑧）
                        // 未落地 ⇒ `None`（oracle 的 `Castle == null` 支，`"????"`）。
                        castle: None,
                        map_name: seed.map_name,
                        curr_x: i32::from(seed.x),
                        curr_y: i32::from(seed.y),
                        envir_root: None,
                    });
                }
            }
            _ => failed.push(name),
        }
    }
    (kept, failed, book)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// 临时 Envir 根（`Merchant.txt` 的宿主装载输入；脚本文件缺失 ⇒ oracle `LogService.Error`
    /// 后保持头字段默认，与 ⑤-1 的分支一致）。用 `pid + 原子计数` 避免并行用例撞目录。
    fn temp_envir(name: &str, merchant_text: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("gs-merchant-{name}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Envir")).expect("建临时 Envir");
        fs::write(dir.join("Envir").join("Merchant.txt"), merchant_text).expect("写 Merchant.txt");
        dir
    }

    fn loader_for(dir: &std::path::Path) -> MapLoader {
        MapLoader::new(dir, "Map", "Envir")
    }

    // 夹具用 ASCII 名（decode_text 对无 BOM 文件按 GBK 解码，与部署件同口径；
    // 这里不断言中文名，避免把源码的 UTF-8 当成线上字节）。
    const MERCHANT_TXT: &str = "\
smith/repair 0 9 12 repairman 0 9 0\n\
fengmo/smith 0139 16 20 smith 0 27 0\n\
DB/script jiaren 1 1 dummy 0 3 0\n";

    /// 卡 `openmir2-castle-potion-buy-response`：**调用点牙**——`spawn_merchants_with_scripts`
    /// 必须在挂图成功后**逐商人**初始装货（等价 oracle `LoadNpcData` 末的 `RefillGoods()`）。
    /// 牙：删掉挂图后的 `world.merchant_refill_goods_now(id)` 那一行 ⇒ 两个商人货架都空 ⇒ 红。
    #[test]
    fn spawn_with_scripts_fills_every_merchant_goods_list() {
        use mir2_data::models::StdItem;
        let dir = temp_envir("goods-init", MERCHANT_TXT);
        let loader = loader_for(&dir);
        let mut rng = RandomNumber::with_seed(42);
        let (mut spawns, _, _seeds) = load_merchant_spawns(
            &loader,
            |name| match name {
                "0" | "0139" => Some(0),
                _ => None,
            },
            &mut rng,
        )
        .expect("装载不应失败");
        for sp in spawns.iter_mut() {
            sp.state.refill_goods = vec![MerchantGoods {
                item_name: "potion".to_string(),
                count: 2,
                refill_time: 0,
                refill_tick: 0,
            }];
        }
        let mut world = mir2_world_bevy::World::new(64, 64);
        // DuraMax 必须 >0：`AddItemToGoodsList` 对 `Dura == 0` 直接丢。
        world.set_item_catalog(vec![StdItem {
            name: "potion".to_string(),
            price: 10,
            dura_max: 10,
            ..StdItem::default()
        }]);
        let mut displays = DisplayTable::new();
        let (kept, failed, _book) =
            spawn_merchants_with_scripts(&mut world, spawns, Vec::new(), &mut displays);
        assert_eq!(kept, 2);
        assert!(failed.is_empty());
        for id in world.merchant_ids_sorted() {
            let groups = world.merchant_goods_groups(id).expect("商人状态存在");
            assert_eq!(groups.len(), 1, "每条 [goods] ⇒ 1 组（挂图后即装货）");
            assert_eq!(groups[0].len(), 2, "组内条数 = 声明 count");
        }
    }

    /// O-1 正例：`FindMap` 命中 2 条、未命中 1 条（`jiaren` 被丢）⇒ `records=3, kept=2`。
    #[test]
    fn find_map_gate_drops_unknown_map() {
        let dir = temp_envir("gate", MERCHANT_TXT);
        let loader = loader_for(&dir);
        let mut rng = RandomNumber::with_seed(42);
        let (spawns, report, _seeds) = load_merchant_spawns(
            &loader,
            |name| match name {
                "0" => Some(0),
                "0139" => Some(1),
                _ => None,
            },
            &mut rng,
        )
        .expect("装载不应失败");
        assert_eq!(report.records, 3, "LocalDB 入库 3 条");
        assert_eq!(report.kept, 2, "过 FindMap 门留 2 条");
        assert_eq!(
            report.dropped_unknown_map,
            vec![("dummy".to_string(), "jiaren".to_string())]
        );
        assert_eq!(spawns.len(), 2);
        assert_eq!(spawns[0].map_id, 0);
        assert_eq!(spawns[1].map_id, 1);
        assert_eq!(spawns[1].name, "smith");
    }

    /// 挂图：命中地图的商人落到 world（`spawn_merchant` 成功）。
    #[test]
    fn gated_spawns_attach_to_world() {
        let dir = temp_envir("attach", MERCHANT_TXT);
        let loader = loader_for(&dir);
        let mut rng = RandomNumber::with_seed(42);
        let (spawns, _, _seeds) = load_merchant_spawns(
            &loader,
            |name| match name {
                "0" | "0139" => Some(0),
                _ => None,
            },
            &mut rng,
        )
        .expect("装载不应失败");
        let mut world = mir2_world_bevy::World::new(64, 64);
        let mut displays = DisplayTable::new();
        let (kept, failed) = spawn_merchants(&mut world, spawns, &mut displays);
        assert_eq!(kept, 2);
        assert!(failed.is_empty());
        assert_eq!(world.merchant_ids_sorted().len(), 2);
        // **T-154 Minor-3 牙**：包装路径也必须登记展示表（旧实现自建后丢弃 ⇒ 此处 len==0 必红）。
        assert_eq!(
            displays.len(),
            world.merchant_ids_sorted().len(),
            "spawn_merchants 包装必须把登记透传到调用方的展示表"
        );
        for id in world.merchant_ids_sorted() {
            let e = world.entities.get(id).expect("实体在");
            assert_eq!(
                displays.get(id).map(|d| d.dir),
                Some(crate::downlink::NPC_INITIAL_DIR),
                "T-154 Minor-2：包装路径也补 ctor Dir = 4"
            );
            assert_eq!(e.ai.dir, crate::downlink::NPC_INITIAL_DIR);
        }
    }

    /// **C3 `merchant_script_book_actor_ids`**：脚本表按**世界实体 id**（= `ActorId`）索引，
    /// 与 `MerchantList` 一一对应（`ScriptEngine.cs:131-133` 的 `ActorMgr.Get(actorId)` 口径）。
    ///
    /// 牙：用装载序/0 当键（不是实体 id）/ 挂图失败也入表 ⇒ 红。
    #[test]
    fn merchant_script_book_maps_world_actor_ids() {
        let dir = temp_envir("book", MERCHANT_TXT);
        let market = dir.join("Envir").join("Market_Def");
        fs::create_dir_all(market.join("smith")).unwrap();
        fs::create_dir_all(market.join("fengmo")).unwrap();
        fs::write(
            market.join("smith/repair-0.txt"),
            "[@main]
smith main
",
        )
        .unwrap();
        fs::write(
            market.join("fengmo/smith-0139.txt"),
            "[@main]
风魔 main
[~@repair]
修好了。
",
        )
        .unwrap();
        let loader = loader_for(&dir);
        let mut rng = RandomNumber::with_seed(42);
        let (spawns, report, seeds) = load_merchant_spawns(
            &loader,
            |name| match name {
                "0" | "0139" => Some(0),
                _ => None,
            },
            &mut rng,
        )
        .expect("装载不应失败");
        assert_eq!(report.kept, spawns.len());
        assert_eq!(seeds.len(), spawns.len(), "seeds 与 spawns 下标对齐");
        let mut world = mir2_world_bevy::World::new(64, 64);
        let mut displays = DisplayTable::new();
        let (kept, failed, book) =
            spawn_merchants_with_scripts(&mut world, spawns, seeds, &mut displays);
        assert_eq!(
            displays.len(),
            world.merchant_ids_sorted().len(),
            "商人数 = 展示表项数（数量闭合：卡 openmir2-npc-display-table）"
        );
        assert_eq!(displays.len(), kept);
        assert_eq!(kept, 2);
        assert!(failed.is_empty());
        assert_eq!(book.len(), kept, "只有挂图成功的商人进脚本表");
        let ids: Vec<i32> = world.merchant_ids_sorted();
        assert_eq!(ids.len(), 2);
        for id in ids {
            let name = world.entities.get(id).expect("实体在").name.clone();
            let entry = book
                .get(id)
                .unwrap_or_else(|| panic!("实体 {id}（{name}）缺少脚本表项"));
            assert_eq!(entry.def.actor_id, id);
            assert_eq!(entry.def.chr_name, name);
            assert_eq!(entry.def.file_path, "Market_Def");
            assert!(entry.def.script_name.is_some());
            assert!(entry.def.scripts[0].contains_label("@main"));
        }
    }

    /// **C2b `market_def_no_second_parse`**：重名 label 的 `rename_rand` 抽数发生在
    /// `load_merchant_spawns` 的**那一次**解析里；`spawn_merchants_with_scripts` 不接受
    /// RNG（结构上不可能二次解析/二次抽）。
    ///
    /// 牙：宿主若改为在 spawn 阶段重新 `load_script_file`，`rename_rand` 计数会再 +1 ⇒ 红；
    /// 装载器若丢掉 scripts，标签表为空 ⇒ 红。
    #[test]
    fn market_def_rename_rand_is_drawn_once_at_load() {
        let dir = temp_envir(
            "rng",
            "smith/dup 0 1 1 dup 0 3 0
",
        );
        let market = dir.join("Envir").join("Market_Def");
        fs::create_dir_all(market.join("smith")).unwrap();
        fs::write(
            market.join("smith/dup-0.txt"),
            "[@main]
A
[@dup]
B
[@dup]
C
",
        )
        .unwrap();
        let loader = loader_for(&dir);
        let mut calls = 0;
        let mut rng = RandomNumber::with_seed(42);
        let mut rename_rand = |min: i32, max: i32| {
            calls += 1;
            mir2_world_bevy::merchant::merchant_rename_rand(&mut rng, min, max)
        };
        let list = loader
            .load_merchants_loaded(&mut rename_rand)
            .expect("装载不应失败")
            .expect("应有商人");
        assert_eq!(calls, 1, "一个重名 label ⇒ 恰好一次 GetRandomNumber(1,200)");
        let labels: Vec<&str> = list[0].scripts[0]
            .record_list
            .iter()
            .map(|r| r.s_label.as_str())
            .collect();
        assert_eq!(labels.len(), 3, "重名 label 改名后仍保留三条记录");
        assert_eq!(labels[0], "@main");
        assert!(labels[1].starts_with("@dup"));
        assert!(labels[2].starts_with("@dup"));
        assert_ne!(labels[1], labels[2]);
        assert_eq!(
            list[0].scripts[0].find_record("@dup").unwrap().s_label,
            "@dup"
        );
    }

    /// 无 `Merchant.txt` ⇒ oracle `File.Exists == false` ⇒ 无记录、无差异。
    #[test]
    fn missing_merchant_txt_is_empty() {
        let dir = temp_envir("none", "\n");
        let _ = fs::remove_file(dir.join("Envir").join("Merchant.txt"));
        let loader = loader_for(&dir);
        let mut rng = RandomNumber::with_seed(42);
        let (spawns, report, _seeds) =
            load_merchant_spawns(&loader, |_| Some(0), &mut rng).unwrap();
        assert!(spawns.is_empty());
        assert_eq!(report.records, 0);
    }

    /// **真机部署件向量**：`E:/MirServer/M2GameSvr` 的 `Envir/Merchant.txt`（131 条）+
    /// `Envir/MapInfo.txt`+`Map/*.map` 注册表。
    ///
    /// ⚠ **owner `26efc51d` 的 O-1 前提经本片实测不成立**（按 `FindMap` 真口径复核）：owner 说
    /// 4 条记录的 map 名（`DB`×1 / `ZM6`×1 / `jiaren`×2）在 MapInfo.txt 与 Map/*.map 里都没有
    /// ⇒ 应丢到 127。实际三段都在 MapInfo.txt 里（`:10 [DB|DM011 新手地图]`、
    /// `:21 [ZM6|D5071 ...]`、`:1 [jiaren|0150 ...]`，逻辑名 = `|` 前），且
    /// `Map/DM011.map`/`Map/D5071.map`/`Map/0150.map` 都存在 ⇒ `AddMapInfo`
    /// （`MapManager.cs:63-99`）落 `_mapList[逻辑名]`；`FindMap`（`MapManager.cs:146`）按
    /// **逻辑名**查表（不是 `.map` 文件名）⇒ 4 条都命中。
    ///
    /// ⇒ 正确读数是 **131 → 131（0 条被门丢弃）**。owner 疑似把**逻辑名**当成 `Map/*.map` 的
    /// **文件名**去找（`DB.map`/`ZM6.map`/`jiaren.map` 确实不存在，但 oracle 不按文件名找）。
    /// 门仍按 oracle 实现（`resolve_map` 未命中即丢），本部署只是恰好没触发；合成用例
    /// [`find_map_gate_drops_unknown_map`] 才是门的可用判据。
    ///
    /// 需真实部署件与 `MIR2_BASE_DIR`（缺省 `E:/MirServer/M2GameSvr`）；用
    /// `cargo test -p game-svr --lib real_deployment -- --ignored --nocapture` 跑。
    #[test]
    #[ignore = "真机部署件向量：需 E:/MirServer/M2GameSvr（证据/owner 跑）"]
    fn real_deployment_find_map_gate() {
        let base =
            std::env::var("MIR2_BASE_DIR").unwrap_or_else(|_| "E:/MirServer/M2GameSvr".into());
        let loader = MapLoader::new(&base, "Map", "Envir");
        let registry = loader.load_registry().expect("载入真地图注册表");
        let mut rng = RandomNumber::with_seed(42);
        let (spawns, report, _seeds) =
            load_merchant_spawns(&loader, |n| registry.id_of(n), &mut rng)
                .expect("载入真 Merchant.txt");
        println!(
            "MERCHANT_VECTOR records={} kept={} dropped={:?}",
            report.records, report.kept, report.dropped_unknown_map
        );
        assert_eq!(report.kept, spawns.len());
        assert_eq!(report.records, 131, "部署件 Merchant.txt 入库 131 条");
        assert_eq!(
            report.kept, 131,
            "FindMap 门在本部署无命中：131 全保留（见函数头实测）"
        );
        assert!(report.dropped_unknown_map.is_empty());
    }

    /// reviewer-5 `0f220cac` F-1 返工 + owner `b311a876b1` 倒序裁决：**两个次序必须解耦**。
    ///
    /// oracle `WorldServer.Merchant.cs:8-10` 的 `for (i = Count-1; i >= 0; i--)` 只让 `AddToMap`
    /// 对 map cell `obj_list` 的**追加次序是反序**；`MerchantList` 本身仍是 `LocalDB.LoadMerchant`
    /// 的**正序**（`ProcessMerchants` 从 `MerchantPosition` 起正序 `Run`）⇒ 实体槽位序
    /// （`merchant_ids_sorted`）必须是文件正序。
    ///
    /// 牙齿：把整个 spawn 循环一起 `rev()`（正序抽 + 倒序建实体/挂图）⇒ `merchant_ids_sorted`
    /// 断言必红；改成全正序 ⇒ `obj_list[0]` 断言必红。
    #[test]
    fn spawn_merchants_decouples_tick_order_from_obj_list_order() {
        fn spawn_named(name: &str) -> MerchantSpawn {
            MerchantSpawn {
                name: name.to_string(),
                x: 5,
                y: 5,
                map_id: 0,
                state: MerchantState::new(
                    "m/script".to_string(),
                    "0".to_string(),
                    0,
                    9,
                    100,
                    false,
                    false,
                    0,
                    MerchantFlags::default(),
                    vec![],
                    vec![],
                    0,
                ),
            }
        }
        let mut world = mir2_world_bevy::World::new(32, 32);
        let mut displays = DisplayTable::new();
        let (kept, failed) = spawn_merchants(
            &mut world,
            vec![spawn_named("A"), spawn_named("B")],
            &mut displays,
        );
        assert_eq!(kept, 2);
        assert!(failed.is_empty());

        // ① tick 序（实体槽位序 = `MerchantList` 序）必须是文件正序。
        let tick_names: Vec<String> = world
            .merchant_ids_sorted()
            .into_iter()
            .map(|id| world.entities.get(id).expect("实体在").name.clone())
            .collect();
        assert_eq!(
            tick_names,
            vec!["A".to_string(), "B".to_string()],
            "MerchantList/tick 序 = LocalDB 文件正序（入实体正序）；把 spawn 循环整体 rev() ⇒ 必红"
        );

        // ② `obj_list` 追加序仍是 `MerchantInitialize` 倒序。
        let (cell, ok) = world.map(0).get_cell_info(5, 5);
        assert!(ok);
        let first = cell.obj_list[0].cell_obj_id;
        let first_name = world.entities.get(first).expect("实体在").name.clone();
        assert_eq!(
            first_name, "B",
            "倒序 MerchantInitialize ⇒ 后加载的 B 先 AddToMap（obj_list[0] 是 B）；改回正序 ⇒ 必红"
        );
    }
    /// **① 核实（改前基线，卡 `openmir2-qfunction-hidden-merchant-world-wiring`）**：
    /// `LocalDB.QFunctionNpc()`（`LocalDB.cs:192-232`）的 `AddMerchant`（由 `LoadMapQuest` 调用，`:341`），
    /// 但本宿主只把 `MapQuestLoad::merchants` 交给 `NpcHost::load`（脚本宿主），**不建世界实体**。
    ///
    /// 本用例在**生产装载路径**（`load_merchant_spawns` → `spawn_merchants_with_scripts` +
    /// `MapLoader::load_map_quest`）上断言：`Market_Def/QFunction-0.txt` 存在、`merchants` 记录
    /// 有 `QFunction`，但 `World::merchant_ids_sorted()` 里**没有** `QFunction`。
    /// ⇒ 这就是「隐藏商人未进 `MerchantList` / tick」的构造级证据（改动后本用例仍成立：
    /// `Merchant.txt` 单路装载本来就不该建 QFunction，建实体走 `insert_hidden_qfunction`）。
    #[test]
    fn merchant_txt_load_alone_does_not_insert_qfunction() {
        let dir = temp_envir("qf-absent", MERCHANT_TXT);
        let market = dir.join("Envir").join("Market_Def");
        fs::create_dir_all(&market).unwrap();
        fs::write(market.join("QFunction-0.txt"), "[@PlayLevelUp]\r\n").unwrap();
        let loader = loader_for(&dir);
        let mut rng = RandomNumber::with_seed(42);
        let (spawns, _report, seeds) =
            load_merchant_spawns(&loader, |_| Some(0), &mut rng).expect("装载不应失败");
        let mut world = mir2_world_bevy::World::new(64, 64);
        let mut displays = DisplayTable::new();
        let (_kept, _failed, _book) =
            spawn_merchants_with_scripts(&mut world, spawns, seeds, &mut displays);

        let load = loader.load_map_quest(|_| true).expect("MapQuest 装载");
        assert_eq!(
            load.merchants.len(),
            1,
            "QFunction-0.txt 存在 ⇒ AddMerchant 记录 1 条"
        );
        assert_eq!(load.merchants[0].chr_name, "QFunction");
        let names: Vec<String> = world
            .merchant_ids_sorted()
            .into_iter()
            .map(|id| world.entities.get(id).expect("实体在").name.clone())
            .collect();
        assert!(
            !names.iter().any(|n| n == "QFunction"),
            "① 核实：Merchant.txt 装载 + QFunction 记录已解析，世界 MerchantList 仍无 QFunction（names={names:?}）"
        );
    }

    /// **②-A 逐字段**：`LocalDB.QFunctionNpc()`（`LocalDB.cs:210-222`）的 `new Merchant { … }`。
    ///
    /// 牙：`is_hide` 置反 / `script_name` 写成 `chr_name` / `npc_flag=1` / `price_rate=0` ⇒ 必红。
    #[test]
    fn qfunction_hidden_merchant_fields_match_oracle() {
        let dir = temp_envir("qf-fields", MERCHANT_TXT);
        let market = dir.join("Envir").join("Market_Def");
        fs::create_dir_all(&market).unwrap();
        fs::write(market.join("QFunction-0.txt"), "[@PlayLevelUp]\r\n").unwrap();
        let loader = loader_for(&dir);
        let load = loader.load_map_quest(|_| true).expect("MapQuest 装载");
        let record = load
            .merchants
            .iter()
            .find(|r| r.chr_name == "QFunction")
            .expect("QFunction 记录");
        let spawn = qfunction_spawn(record, 7);
        assert_eq!(spawn.name, "QFunction", "ChrName");
        assert_eq!((spawn.x, spawn.y), (0, 0), "CurrX=0 / CurrY=0");
        assert_eq!(spawn.map_id, 7, "FindMap(MapName) 命中的 map_id");
        assert_eq!(spawn.state.map_name, "0", "MapName=\"0\"");
        assert_eq!(spawn.state.npc_flag, 0, "NpcFlag=0");
        assert_eq!(spawn.state.appr, 0, "Appr=0");
        assert_eq!(
            spawn.state.script_name, "QFunction",
            "ScriptName=\"QFunction\""
        );
        assert!(
            spawn.state.is_hide,
            "IsHide=true（挂图失败不移除的唯一判据）"
        );
        assert_eq!(spawn.state.price_rate, 100, "ctor PriceRate=100");
        assert!(!spawn.state.castle_merchant, "ctor CastleMerchant=false");
        assert!(!spawn.state.can_move, "ctor BoCanMove=false");
        assert_eq!(spawn.state.move_time, 0, "ctor MoveTime=0");
        assert_eq!(
            spawn.state.flags,
            MerchantFlags::default(),
            "ctor 全 Is* false"
        );
        assert!(spawn.state.item_type_list.is_empty());
        assert!(spawn.state.refill_goods.is_empty());
        assert_eq!(spawn.state.process_refill_index, 0);
        assert_eq!(
            spawn.state.run_tick,
            mir2_world_bevy::merchant::MERCHANT_RUN_TICK_UNSET,
            "run_tick 必须由调用方按构造段账本预置（[`insert_hidden_qfunction`] 做这件事）"
        );
    }

    /// **构造抽不重抽**（共享 RNG 流位）：`insert_hidden_qfunction` 只消费账本给的 `run_tick`。
    ///
    /// 牙：把 `insert_hidden_qfunction` 改成不预置 `run_tick`（让 `insert_merchant` 兜底抽 4 次）
    /// ⇒ 本条的「流水位置不变」断言必红。
    #[test]
    fn qfunction_insert_does_not_redraw_ctor_rng() {
        let dir = temp_envir("qf-rng", MERCHANT_TXT);
        let market = dir.join("Envir").join("Market_Def");
        fs::create_dir_all(&market).unwrap();
        fs::write(market.join("QFunction-0.txt"), "[@PlayLevelUp]\r\n").unwrap();
        let loader = loader_for(&dir);
        let load = loader.load_map_quest(|_| true).expect("MapQuest 装载");
        let record = load
            .merchants
            .iter()
            .find(|r| r.chr_name == "QFunction")
            .expect("QFunction 记录");

        let mut world = mir2_world_bevy::World::new(16, 16);
        world.rng = RandomNumber::with_seed(20240229);
        let mut expected = world.rng.clone();
        let id = insert_hidden_qfunction(&mut world, record, 0, 1234).expect("QFunction 入世界");
        assert_eq!(
            world.rng.random_below(10_000),
            expected.random_below(10_000),
            "建实体不得重抽构造链的 4 个数（否则共享 RNG 流错位 4）"
        );
        let st = world.entities.merchant(id).expect("实体有商人态");
        assert_eq!(st.run_tick, 1234, "run_tick = 调用方给的账本值");
    }

    /// **`IsHide = true` 的寿命口径**：`MerchantInitialize` 的
    /// `if (AddtoMapSuccess && !IsHide) RemoveAt(i)`（`WorldServer.Merchant.cs:16-22`）⇒
    /// 挂图失败（越界/墙格）也**留在** `MerchantList`。
    ///
    /// 牙：把 [`qfunction_spawn`] 的 `state.is_hide` 改成 `false` ⇒ 本条的 `attach` 返回值与
    /// 「实体仍在」断言必红。
    #[test]
    fn qfunction_is_hide_keeps_entity_when_attach_fails() {
        let dir = temp_envir("qf-hide", MERCHANT_TXT);
        let market = dir.join("Envir").join("Market_Def");
        fs::create_dir_all(&market).unwrap();
        fs::write(market.join("QFunction-0.txt"), "[@PlayLevelUp]\r\n").unwrap();
        let loader = loader_for(&dir);
        let load = loader.load_map_quest(|_| true).expect("MapQuest 装载");
        let record = load
            .merchants
            .iter()
            .find(|r| r.chr_name == "QFunction")
            .expect("QFunction 记录");
        let mut world = mir2_world_bevy::World::new(8, 8);
        let mut spawn = qfunction_spawn(record, 0);
        spawn.x = -1; // 越界 ⇒ `CanWalk`/`AddToMap` 失败
        spawn.state.run_tick = 0;
        let id = world.insert_merchant(spawn).expect("入世界");
        assert!(
            world.attach_merchant_to_map(id),
            "IsHide=true ⇒ 挂图失败不得 RemoveAt"
        );
        let e = world.entities.get(id).expect("实体仍在 MerchantList");
        assert!(!e.add_to_mapped, "越界格 ⇒ 未落格（AddtoMapSuccess=true）");
    }

    /// **tick 序**：`LocalDB.cs:223` 的 `AddMerchant` 发生在 `LoadMerchant` 之前 ⇒
    /// `MerchantList` 首位 = QFunction ⇒ `merchant_ids_sorted()[0]` 是它，
    /// `Merchant.txt` 记录按文件正序排在其后（`ProcessMerchants` 正序）。
    ///
    /// 牙：把 `insert_hidden_qfunction` 挪到商人装载之后 ⇒ 首元素断言必红。
    #[test]
    fn qfunction_precedes_merchant_txt_in_tick_order() {
        let dir = temp_envir("qf-order", MERCHANT_TXT);
        let market = dir.join("Envir").join("Market_Def");
        fs::create_dir_all(&market).unwrap();
        fs::write(market.join("QFunction-0.txt"), "[@PlayLevelUp]\r\n").unwrap();
        let loader = loader_for(&dir);
        let mut rng = RandomNumber::with_seed(42);
        let (spawns, _report, seeds) =
            load_merchant_spawns(&loader, |_| Some(0), &mut rng).expect("装载不应失败");
        let load = loader.load_map_quest(|_| true).expect("MapQuest 装载");
        let record = load
            .merchants
            .iter()
            .find(|r| r.chr_name == "QFunction")
            .expect("QFunction 记录");
        let mut world = mir2_world_bevy::World::new(64, 64);
        let mut displays = DisplayTable::new();
        let qid = insert_hidden_qfunction(&mut world, record, 0, 0).expect("QFunction 入世界");
        let (_kept, failed, _book) =
            spawn_merchants_with_scripts(&mut world, spawns, seeds, &mut displays);
        assert!(failed.is_empty(), "合成图全 Walk ⇒ 无挂图失败");
        let names: Vec<String> = world
            .merchant_ids_sorted()
            .into_iter()
            .map(|id| world.entities.get(id).expect("实体在").name.clone())
            .collect();
        assert_eq!(
            names[0], "QFunction",
            "MerchantList 首位 = QFunction（{names:?}）"
        );
        assert_eq!(
            names,
            vec![
                "QFunction".to_string(),
                "repairman".to_string(),
                "smith".to_string(),
                "dummy".to_string()
            ],
            "其后 = Merchant.txt 文件正序"
        );
        assert_eq!(world.merchant_ids_sorted()[0], qid);
    }
}
