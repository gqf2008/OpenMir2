//! **构造段 fold 的宿主装配**（`openmir2-ctor-draws-fold`）——把 `Envir` 语料算成
//! [`mir2_world_bevy::CtorFoldPlan`]，并按 oracle 次序落进 sim 线程的账本。
//!
//! ## 分工
//!
//! - **主线程**（本模块的 [`build_plan`]）：只读文件、算站点数（**不抽数**）；
//! - **sim 线程**（`lib.rs` 的 `sim_loop`）：按 oracle 次序在**四个位置**各调一次
//!   `World::fold_ctor_draws_{game_app_ctor,load_map_info,load_map_quest}` 与
//!   `World::fold_ctor_draw_item_number_barrier_a`（要 `world.rng` 同一条流）；
//!   位置之间是 oracle 的**屏障**：屏障 A（`ServerConf.cs:114` 的 1 抽，**已补**）在
//!   段①之后、段②之前；屏障 B（`InitializeMonster` `:155` = 宿主 `MonGenHost::start`）在
//!   段②之后；屏障 C（`LoadMerchant` `:227`/`LoadNpcs` `:229`）在段③之后。
//!   屏障 A 抽出的值**不是丢弃**的：[`item_number_counter_init`] 把它**加到**
//!   `[Setup] ItemNumber` 初值上（oracle `+=`）⇒ `M2Share.GetItemNumber()` 计数器初值，
//!   也就是新角色新手物品 `MakeIndex` 的起点（消费点**已建模**）。
//!
//! | 站点 | 计数来源 | oracle 锚 |
//! | --- | --- | --- |
//! | `RobotObject` | `Envir/Robot.txt` 有效行数（`mir2_envir::robot`） | `GameApp.cs:58` → `RobotManage.cs:48` |
//! | `Orphan*Npc` | 恒 3 | `GameApp.cs:85/86/87` |
//! | `MapCheckQuest` | `MapInfo` 的 `CHECKQUEST` 出现次数（`MapLoader::count_map_info_check_quests`） | `GameApp.cs:124` → `Maps.cs:454` |
//! | `MapQuestRow` | `MapQuest.txt` 有效行数（`MapQuestLoad::quests.len()`） | `GameApp.cs:184` → `MapQuestManager.cs:40` |
//! | `Hidden*` | 隐藏脚本 NPC 中件/目录存在者（`MapQuestLoad::hidden_npcs`） | `GameApp.cs:184` 尾 → `LoadMapQuest`（LocalDB.cs:268/210/312） |
//!
//! ## 已核的「不抽数」邻居（本片登记，实读 oracle 源码）
//!
//! `GameApp.cs:88-93` 的其余启动期构造者**不抽 RNG**（⇒ 不构成构造段阻塞）：`ItemSystem`
//! （`GameItemSystem.cs:15-18` 只 `new List<StdItem>()`）、`GuildManager`（`GuildManager.cs:14-17`）、
//! `CastleManager`（`CastleManager.cs:16-19`）、`EventManager`（`EventManager.cs:12-16`）各自 ctor 只建表、
//! `MapMgr` **无显式 ctor**（`MapManager.cs:8-18` 只有字段初始化器）、WorldServer
//! （`WorldServer.cs:63-95` 只建表 + 读 `GetTickCount`）。`GameApp.cs:55/56/57` 的
//! `GameCommandSystem`（`CommandSystem.cs:19-22` 只 `new GameCmdConf` → `ConfigFile.Load`，
//! 该文件 0 处 `RandomNumber`）、`AuthenticationService`（`AuthenticationService.cs:15-20`）、
//! `ScriptEngine`（`ScriptEngine.cs:30-36` 只装两张字典）同样不抽（与设计件 §4.4.2 一致）。
//! ✅**屏障 A 已补**（卡 `openmir2-ctor-barrier-a-draw`）：`AppService.cs:87` `GameShare.LoadConfig()` →
//! `GameShare.cs:90` `SystemShare.ServerConf.LoadConfig()` → `ServerConf.cs:114`
//! `SystemShare.Config.ItemNumber += SystemShare.RandomNumber.Random(10000)` ——**恰 1 抽**，
//! 位于 `GameApp` ctor **之后**（`new GameApp(...)` 由 DI 在 `AppService` 构造时发生）、
//! `GameApp.Initialize`（`:124` M2）**之前**（`StartingAsync` 才 `LoadConfig()`）。
//! `lib.rs` 的 `sim_loop` 在段①之后、段②之前**恰调一次**
//! `mir2_world_bevy::World::fold_ctor_draw_item_number_barrier_a`（走同一条 `world.rng`），再把该抽交给
//! [`item_number_counter_init`] **加到** `config.rs` 读到的 `[Setup] ItemNumber` 初值上。⇒ 段①（部署件
//! **17 抽** = `Robot.txt` 1 有效行 × 5〔PlayObject 继承链含 `RandomNo`〕 + 孤儿 × 4）→ 屏障 A（**第 18 条**）→ 段②/段③ 与 oracle
//! **整段等距**。
//! ❗**仍未做的只有消费点/实体层**（与原登记一致，且**不改变抽数位置**）：`RobotObject` 世界实体 +
//! `AutoRun` 驱动器、任务 NPC 进 `QuestNpcList`、L2/L3 的 `ActorId` 按序分配 —— 见
//! `crates/world-bevy/src/ctor_fold.rs` 模块头的「实体缺口」。
//! ✅**L1 `QFunction` 进 `MerchantList` 已接**（2026-10-24，卡
//! `openmir2-qfunction-hidden-merchant-world-wiring`）：本模块的 [`hidden_qfunction_run_tick`]
//! 把账本第 1 抽交给 `game_svr::merchant::insert_hidden_qfunction` 当 `RunTick`（不重抽）。
//! 反向核对：`GameApp.cs`/`AppService.cs`/`AppServer.cs`/`TimedService.cs`/`ServerHost.cs`/
//! `FrnEngn.cs`/`GeneratorProcessor.cs` 全文 **0 处** `RandomNumber` ⇒ 启动段除上述屏障 A 外
//! 无其它 RNG 消费者（`GameShare.cs:81-83` 的 `GetRandpmRoute` 是运行期选网关，不在启动段）。

use mir2_envir::{MapLoader, QuestNpcRecord};
use mir2_world_bevy::{
    BaseAnimalCtorDraws, CtorFoldLedger, CtorFoldPlan, CtorFoldSite, BASE_ANIMAL_CTOR_DRAW_MODS,
    CTOR_FOLD_BARRIER_A_MOD,
};

/// 从 `Envir` 语料算出构造段 fold 计划（主线程；**不抽数**）。
///
/// `map_exists` = oracle `SystemShare.MapMgr.FindMap(sMap) != null` 门（生产传
/// `|n| reg.id_of(n).is_some()`）；它只影响 `MapQuest.txt` 的**有效行**计数（oracle 找不到地图
/// 的行走 `else { result = -i }`，**不建对象、不抽数**，`LocalDB.cs:379-401`）。
///
/// # Errors
/// 文件读失败，或 `MapQuestLoad.hidden_npcs` 出现未知 `ChrName`（表漂移 ⇒ **fail-closed**，
/// 不静默少抽）。
pub fn build_plan(
    loader: &MapLoader,
    map_exists: impl Fn(&str) -> bool,
) -> Result<CtorFoldPlan, String> {
    // 段①：`GameApp.cs:58` `new RobotManage()` → `LoadRobot`（`Robot.txt` 每有效行）。
    let robot = loader
        .load_robot()
        .map_err(|e| format!("读 Envir/Robot.txt 失败：{e}"))?;
    // 段②：`GameApp.cs:124` `Map.LoadMapInfo()` 里的 `CHECKQUEST` 行。
    let check_quests = loader
        .count_map_info_check_quests()
        .map_err(|e| format!("读 Envir/MapInfo.txt 失败：{e}"))?;
    // 段③：`GameApp.cs:184` `LocalDB.LoadMapQuest()`（M1 循环 + 尾三只隐藏 NPC）。
    let map_quest = loader
        .load_map_quest(&map_exists)
        .map_err(|e| format!("读 Envir/MapQuest.txt 失败：{e}"))?;

    let mut plan = CtorFoldPlan::new();
    plan.push_robot_objects(robot.as_ref().map_or(0, Vec::len));
    plan.push_orphan_merchants();
    // 屏障 A：`AppService.cs:87` → `ServerConf.cs:114` 的 `Random(10000)`（**恒 1 抽**，与语料无关）。
    plan.push_barrier_a();
    plan.push_map_check_quests(check_quests);
    plan.push_map_quest_rows(map_quest.quests.len());
    for rec in &map_quest.hidden_npcs {
        plan.push_hidden_npc(hidden_site_of(rec).ok_or_else(|| {
            format!(
                "MapQuest 隐藏 NPC 的 ChrName={} 不在已知三只（QManage/QFunction/RobotManage）\
                 ⇒ 构造段 fold 无法定位站点（fail-closed）",
                rec.chr_name
            )
        })?);
    }
    Ok(plan)
}

/// **最小计划**（无地图注册表 / 计划算不出时用）：**只含屏障 A**。
///
/// 屏障 A（`AppService.cs:87` → `ServerConf.cs:114` 的 `Random(10000)`）与 Envir 语料**无关**——
/// oracle 在任何 `GameApp` ctor 之后、`LoadConfig()` 里无条件抽它 ⇒ 即使段①②③ 的站点算不出来
/// （`lib.rs` 已登记的「构造段账本不对齐」状态），这一抽**照样要落账**，`ItemNumber += r` 也照样成立。
/// 反之，若此时不 push 站点 ⇒ 账本 0 条 ⇒ `item_number_counter_init` 判 `Err`（宿主 panic）。
#[must_use]
pub fn minimal_plan() -> CtorFoldPlan {
    let mut plan = CtorFoldPlan::new();
    plan.push_barrier_a();
    plan
}

/// **屏障 A 的语义**（oracle `ServerConf.cs:114` 的 `+=`）：把账本里那 1 抽**加到**
/// `[Setup] ItemNumber` 初值上 ⇒ `M2Share.GetItemNumber()`（`M2Share.cs:547`）的计数器初值，
/// 也就是**新角色四件新手物品 `MakeIndex` 的起点**（`PlayObject.cs:1205-1245`；
/// `lib.rs::add_newbie_items`）。
///
/// - **是 `+=` 不是 `=`**：`=` 会丢掉 `Server.conf` 里配的值 ⇒ 该进程**所有** `MakeIndex` 偏移；
/// - **不是「抽了不用」**：抽出的值必须真的进计数器（`lib.rs` 的 `let item_number = …`）；
/// - **fail-closed**：账本必须**恰 1 条** [`CtorFoldSite::BarrierAItemNumber`]、且 `arg` 必须是
///   [`CTOR_FOLD_BARRIER_A_MOD`]——否则 `Err`（漏抽/多抽/站点错时**绝不静默按 0 加**）。
///
/// C# 的 `+=` 是 unchecked `int` 加法 ⇒ 这里同样回绕（`wrapping_add`）。本函数只负责**初值**：
/// `M2Share.GetItemNumber()`（`M2Share.cs:547-556`）自身的 `++` 与
/// `> int.MaxValue / 2 - 1 ⇒ 1` 复位**已统一**到 `mir2_formula::drop::next_item_number`
/// （M1c-2a：宿主 `lib.rs` 的分配点与 `ItemNumberCounter::next_value` 同一实现、同一原子）；
/// `MakeIndex` 本身的可对拍性（C# 含 `GetTickCount`，本仓**有意不带** ⇒ T-72）已由
/// `whitelist.md` T-72 登记。
///
/// # Errors
/// 账本条数不为 1、站点不是屏障 A、或 `arg` 不是 10000。
pub fn item_number_counter_init(
    setup_item_number: i32,
    ledger: &CtorFoldLedger,
) -> Result<i32, String> {
    match ledger.entries.as_slice() {
        [e] if e.site == CtorFoldSite::BarrierAItemNumber && e.arg == CTOR_FOLD_BARRIER_A_MOD => {
            let draw = i32::try_from(e.result)
                .map_err(|_| format!("屏障 A 的抽数越界（result={}）", e.result))?;
            Ok(setup_item_number.wrapping_add(draw))
        }
        other => Err(format!(
            "屏障 A 账本必须恰 1 条 BarrierAItemNumber(arg=10000)（ServerConf.cs:114 的 \
             Random(10000)），实为 {} 条（站点：{:?}）",
            other.len(),
            other.iter().map(|e| e.site).collect::<Vec<_>>()
        )),
    }
}

/// 隐藏脚本 NPC 的 `ChrName` → fold 站点（次序由 `MapQuestLoad::hidden_npcs` 保证 =
/// `LocalDB.cs:403/404/405` 的 `QMangeNpc`/`QFunctionNpc`/`RobotNpc`）。
#[must_use]
pub fn hidden_site_of(rec: &QuestNpcRecord) -> Option<CtorFoldSite> {
    match rec.chr_name.as_str() {
        "QManage" => Some(CtorFoldSite::HiddenQManage),
        "QFunction" => Some(CtorFoldSite::HiddenQFunction),
        "RobotManage" => Some(CtorFoldSite::HiddenRobotManage),
        _ => None,
    }
}

/// **`QFunction` 的 `RunTick`**（`LocalDB.cs:210` 的 `new Merchant` 里 `BaseObject.cs:439`
/// `RunTick = GetTickCount() + Random(1500)`）。
///
/// 构造段账本（[`CtorFoldLedger`]）已按 oracle 次序抽过这 4 个数；建世界实体时**只能取用、
/// 不能重抽**（重抽 ⇒ 共享 RNG 流位置错 4、其后所有商人/怪物抽数错位）。
///
/// **fail-closed**：账本里必须恰有一组 **4 条连续的** [`CtorFoldSite::HiddenQFunction`]，
/// 且第 1 条的 `arg == 1500`（`BASE_ANIMAL_CTOR_DRAW_MODS[0]`）。站点缺失/条数不对/arg 漂移
/// ⇒ `None`（宿主据此**不建实体**并记 ERR，绝不静默补抽）。
#[must_use]
pub fn hidden_qfunction_run_tick(ledger: &CtorFoldLedger, now_ms: i64) -> Option<i64> {
    hidden_npc_ctor_draws(ledger, "QFunction").map(|d| now_ms + i64::from(d.run_tick_delta))
}

/// **隐藏脚本 NPC 的 ctor 4 抽**（`ChrName` → `CtorFoldSite` → 账本取用）。
///
/// 卡 `openmir2-hidden-npc-world-entities`：`QManage`/`RobotManage`（进 `QuestNpcList`）与
/// `QFunction`（进 `MerchantList`）都是 oracle 的 `new Merchant`（`LocalDB.cs:210/268/312`），
/// 其 ctor 公共链 4 抽已在构造段 fold 段③（`GameApp.cs:184` 尾）按序落账。建世界实体时
/// **只能取用、不能重抽**（重抽 ⇒ 共享 RNG 流位置错 4、其后所有商人/怪物抽数错位）。
///
/// **fail-closed**：账本里必须**恰有一组 4 条连续**的该站点条目、`arg` 列 = 模数表
/// `[1500, 2000, 3000, 3000]`，且其后不再出现同站点（一组唯一）。任何漂移 ⇒ `None`
/// （宿主据此**不建实体**并记 ERR，绝不静默补抽）。
#[must_use]
pub fn hidden_npc_ctor_draws(
    ledger: &CtorFoldLedger,
    chr_name: &str,
) -> Option<BaseAnimalCtorDraws> {
    let site = match chr_name {
        "QManage" => CtorFoldSite::HiddenQManage,
        "QFunction" => CtorFoldSite::HiddenQFunction,
        "RobotManage" => CtorFoldSite::HiddenRobotManage,
        _ => return None,
    };
    let start = ledger.entries.iter().position(|e| e.site == site)?;
    let group = ledger
        .entries
        .get(start..start + mir2_world_bevy::CTOR_FOLD_DRAWS_PER_SITE)?;
    let args_ok = group
        .iter()
        .zip(BASE_ANIMAL_CTOR_DRAW_MODS)
        .all(|(e, m)| e.arg == i64::from(m));
    // 账本里只允许一组（`HIDDEN_NPCS` 里每个 ChrName 唯一）。
    let unique = !ledger.entries[start + mir2_world_bevy::CTOR_FOLD_DRAWS_PER_SITE..]
        .iter()
        .any(|e| e.site == site);
    if !(args_ok && unique && group.iter().all(|e| e.site == site)) {
        return None;
    }
    let to_i32 = |v: i64| i32::try_from(v).ok();
    Some(BaseAnimalCtorDraws {
        run_tick_delta: to_i32(group[0].result)?,
        // 账本第 2 项存的是 `Random(2000)` 的**原值**（`fold_sites` 已减回偏移）。
        base_search_time: to_i32(group[1].result)?.checked_add(BASE_ANIMAL_CTOR_DRAW_MODS[1])?,
        attack_tick_delta: to_i32(group[2].result)?,
        walk_tick_delta: to_i32(group[3].result)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_world_bevy::{CtorFoldEntry, CTOR_FOLD_DRAW_KIND};
    use std::path::PathBuf;

    /// 用例级唯一临时目录（照 `guardlist.rs` 的 pid+原子计数口径）。
    static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("gs-ctorfold-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Envir")).unwrap();
        dir
    }

    fn write_gbk(path: &std::path::Path, text: &str) {
        let (bytes, _, _) = encoding_rs::GBK.encode(text);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, &bytes[..]).unwrap();
    }

    /// 最小 `Envir` 语料：`Robot.txt`（1 有效行）+ `MapInfo.txt`（2 个 `CHECKQUEST`）+
    /// `MapQuest.txt`（2 有效行）+ 三个隐藏 NPC 件 ⇒ 计划 = 1+3+2 站点（阶段①）+ 2+3 站点（阶段②）。
    fn minimal_corpus(tag: &str) -> (PathBuf, MapLoader) {
        let base = temp_dir(tag);
        let envir = base.join("Envir");
        // 部署件形态（43 字节）：第 1 行注释、第 2 行有效。
        write_gbk(
            &envir.join("Robot.txt"),
            ";机器人名称 脚本名称\r\n系统控制 AutoRunRobot\r\n",
        );
        write_gbk(
            &envir.join("MapInfo.txt"),
            "[0137 边境村] CHECKQUEST(Q0001)\r\n[0 比奇省] CHECKQUEST(Q0002)\r\n",
        );
        write_gbk(
            &envir.join("MapQuest.txt"),
            "0137 [58] 0 鸡 鸡血 Q0001\r\n0 [1] 1 鹿 鹿角 Q0002\r\n;注释行\r\n",
        );
        // 三只隐藏 NPC：目录/文件都在 ⇒ `present`（QManage/QFunction 有件、RobotManage 只有目录）。
        write_gbk(&envir.join("MapQuest_def/QManage.txt"), "[@Login]\r\n");
        write_gbk(
            &envir.join("Market_Def/QFunction-0.txt"),
            "[@PlayLevelUp]\r\n",
        );
        std::fs::create_dir_all(envir.join("Robot_def")).unwrap();
        let loader = MapLoader::new(&base, "Map", "Envir");
        (base, loader)
    }

    /// 语料 → 计划：站点数逐条等于语料事实（**行数 × 1**，不是常量）。
    #[test]
    fn plan_counts_match_minimal_corpus() {
        let (_base, loader) = minimal_corpus("plan");
        let plan = build_plan(&loader, |n| n == "0137" || n == "0").expect("计划成功");
        // 段①（`GameApp` ctor：`:58`/`:85-87`）
        assert_eq!(
            plan.game_app_ctor,
            vec![
                CtorFoldSite::RobotObject,       // Robot.txt 1 有效行（GameApp.cs:58）
                CtorFoldSite::OrphanManageNpc,   // GameApp.cs:85
                CtorFoldSite::OrphanRobotNpc,    // :86
                CtorFoldSite::OrphanFunctionNpc, // :87
            ]
        );
        // 段②（`GameApp.cs:124` ⇒ `Maps.cs:454`）
        assert_eq!(
            plan.load_map_info,
            vec![
                CtorFoldSite::MapCheckQuest, // MapInfo CHECKQUEST × 2
                CtorFoldSite::MapCheckQuest,
            ]
        );
        // 段③（`GameApp.cs:184`：M1 + L2/L1/L3）
        assert_eq!(
            plan.load_map_quest,
            vec![
                CtorFoldSite::MapQuestRow, // MapQuest.txt 2 有效行（M1）
                CtorFoldSite::MapQuestRow,
                CtorFoldSite::HiddenQManage,     // LocalDB.cs:268
                CtorFoldSite::HiddenQFunction,   // :210
                CtorFoldSite::HiddenRobotManage, // :312
            ]
        );
        // 屏障 A（`ServerConf.cs:114`，恒 1 站点、**1 抽**，与语料无关）。
        assert_eq!(plan.barrier_a, vec![CtorFoldSite::BarrierAItemNumber]);
        assert_eq!(
            plan.ctor_chain_draws(),
            45,
            "(4 + 2 + 5) 站点 × 4 抽 + RobotObject 1 抽"
        );
        assert_eq!(plan.total_draws(), 46, "45 + 屏障 A 1 抽");
    }

    /// **屏障 A 的 `+=` 语义**（卡 `openmir2-ctor-barrier-a-draw` 判据 ③）：抽数**加到** `[Setup]
    /// ItemNumber` 初值上——**不是赋值**（`=` 会丢掉 conf 里配的值）、**不是「抽了不用」**；
    /// 账本不恰 1 条 / 站点不是屏障 A / `arg` 不是 10000 ⇒ **fail-closed**。
    /// 红检：把 `wrapping_add` 改成 `e.result`（赋值）或改回 `setup_item_number`（丢弃）⇒ 必红。
    #[test]
    fn barrier_a_counter_init_adds_not_assigns() {
        let one = CtorFoldEntry {
            site: CtorFoldSite::BarrierAItemNumber,
            kind: CTOR_FOLD_DRAW_KIND,
            arg: CTOR_FOLD_BARRIER_A_MOD,
            result: 4242,
        };
        let ledger = CtorFoldLedger {
            entries: vec![one],
            ..Default::default()
        };
        assert_eq!(
            item_number_counter_init(100, &ledger),
            Ok(4_342),
            "oracle `SystemShare.Config.ItemNumber += Random(10000)` ⇒ 初值 + 抽数"
        );
        assert_ne!(
            item_number_counter_init(100, &ledger),
            Ok(4_242),
            "不是赋值（`=`）——conf 里配的值不许被丢掉"
        );
        assert_ne!(
            item_number_counter_init(100, &ledger),
            Ok(100),
            "不是「抽了不用」——抽数必须真的进计数器"
        );

        // fail-closed：条数/站点/arg 任一不对 ⇒ Err（绝不静默按 0 加）。
        assert!(
            item_number_counter_init(100, &CtorFoldLedger::default()).is_err(),
            "空账本（漏抽屏障 A）⇒ Err"
        );
        let two = CtorFoldLedger {
            entries: vec![one, one],
            ..Default::default()
        };
        assert!(item_number_counter_init(100, &two).is_err(), "2 条 ⇒ Err");
        let wrong_site = CtorFoldLedger {
            entries: vec![CtorFoldEntry {
                site: CtorFoldSite::MapQuestRow,
                ..one
            }],
            ..Default::default()
        };
        assert!(
            item_number_counter_init(100, &wrong_site).is_err(),
            "站点不是屏障 A ⇒ Err"
        );
        let wrong_arg = CtorFoldLedger {
            entries: vec![CtorFoldEntry { arg: 1500, ..one }],
            ..Default::default()
        };
        assert!(
            item_number_counter_init(100, &wrong_arg).is_err(),
            "arg 不是 10000 ⇒ Err"
        );
    }

    /// **真抽 + `+=`（与生产同路）**：用真 `World::rng` 在 oracle 位置抽屏障 A ⇒ 计数器初值 =
    /// `[Setup] ItemNumber` + 该抽（两个不同初值都成立 ⇒ 证明是**加法**不是赋值）。
    #[test]
    fn barrier_a_real_draw_adds_to_conf_value() {
        let mut plan = CtorFoldPlan::new();
        plan.push_robot_objects(1);
        plan.push_orphan_merchants();
        plan.push_barrier_a();

        let mut world = mir2_world_bevy::World::with_maps(vec![(8, 8)]);
        world.rng = mir2_shared::rng::RandomNumber::with_seed(20240229);
        assert_eq!(world.fold_ctor_draws_game_app_ctor(&plan).len(), 17);
        let ledger = world.fold_ctor_draw_item_number_barrier_a(&plan);
        assert_eq!(ledger.len(), 1);
        let r = i32::try_from(ledger.entries[0].result).unwrap();
        assert!(r != 0, "本固定种子下抽数非 0（⇒「丢弃」变异必红，r={r}）");
        assert_eq!(item_number_counter_init(0, &ledger), Ok(r), "初值 0 + 抽数");
        assert_eq!(
            item_number_counter_init(100, &ledger),
            Ok(100 + r),
            "初值 100 + 抽数"
        );
    }

    /// **`Robot.txt` 行数 × 5**：加一行有效行 ⇒ 头部多 5 抽（改坏必红：把计数写成常量就红）。
    #[test]
    fn robot_lines_multiply_head_draws() {
        let (base, loader) = minimal_corpus("robot2");
        let one = build_plan(&loader, |_| true).expect("计划成功");
        write_gbk(
            &base.join("Envir/Robot.txt"),
            ";机器人名称 脚本名称\r\n系统控制 AutoRunRobot\r\n机器人2 AutoRunRobot2\r\n",
        );
        let two = build_plan(&loader, |_| true).expect("计划成功");
        assert_eq!(one.game_app_ctor.len(), 4, "1 Robot + 3 孤儿");
        assert_eq!(two.game_app_ctor.len(), 5, "多 1 有效行 ⇒ 多 1 站点");
        assert_eq!(
            two.total_draws() - one.total_draws(),
            5,
            "每行 5 抽（4 抽公共链 + RandomNo）"
        );
    }

    /// **`Robot.txt` 缺失 ⇒ 0 站点**（oracle `File.Exists` 门 `RobotManage.cs:24-27`）。
    #[test]
    fn missing_robot_file_yields_no_robot_sites() {
        let (base, loader) = minimal_corpus("norobot");
        std::fs::remove_file(base.join("Envir/Robot.txt")).unwrap();
        let plan = build_plan(&loader, |_| true).expect("计划成功");
        assert!(!plan.game_app_ctor.contains(&CtorFoldSite::RobotObject));
        assert_eq!(plan.game_app_ctor.len(), 3, "只剩 3 孤儿");
        assert_eq!(plan.load_map_info.len(), 2, "CHECKQUEST 与 Robot.txt 无关");
    }

    /// **`MapQuest.txt` 的有效行门**：地图找不到的行**不建对象、不抽数**
    /// （`LocalDB.cs:379-401` 的 `else { result = -i }`）⇒ 站点数随 `map_exists` 变。
    #[test]
    fn map_quest_rows_follow_findmap_gate() {
        let (_base, loader) = minimal_corpus("mqgate");
        let both = build_plan(&loader, |_| true).expect("计划成功");
        let none = build_plan(&loader, |_| false).expect("计划成功");
        assert_eq!(both.load_map_quest.len(), 5, "2 行 + 3 隐藏");
        assert_eq!(none.load_map_quest.len(), 3, "FindMap 全丢 ⇒ 只剩 3 隐藏");
    }

    /// 隐藏 NPC 未知 `ChrName` ⇒ **fail-closed**（不静默少抽）——直接测映射函数。
    #[test]
    fn unknown_hidden_npc_name_fails_closed() {
        let rec = QuestNpcRecord {
            map_name: "0".to_string(),
            curr_x: 0,
            curr_y: 0,
            chr_name: "QUnknown".to_string(),
            npc_flag: 0,
            appr: 0,
            file_path: "MapQuest_def".to_string(),
            script_name: None,
            is_hide: true,
            is_quest: false,
        };
        assert_eq!(hidden_site_of(&rec), None);
    }
    /// **`hidden_qfunction_run_tick`**：只从账本取用（不重抽），且 fail-closed。
    ///
    /// 牙：把 `first.result` 改成 `0`（忽略账本）⇒ 值断言红；删掉 4 条连续/`arg == 1500` 的守卫
    /// ⇒ 两条 fail-closed 断言红。
    #[test]
    fn hidden_qfunction_run_tick_reads_ledger_and_fails_closed() {
        use mir2_world_bevy::{CtorFoldEntry, CtorFoldSite};
        let (base, loader) = minimal_corpus("qftick");
        std::fs::write(
            base.join("Envir/Market_Def/QFunction-0.txt"),
            b"[@PlayLevelUp]\r\n",
        )
        .unwrap();
        let plan = build_plan(&loader, |_| true).expect("计划成功");
        let mut world = mir2_world_bevy::World::with_maps(vec![(8, 8)]);
        world.rng = mir2_shared::rng::RandomNumber::with_seed(20240229);
        let ledger = world.fold_ctor_draws_load_map_quest(&plan);

        let start = ledger
            .entries
            .iter()
            .position(|e| e.site == CtorFoldSite::HiddenQFunction)
            .expect("段③账本含 HiddenQFunction");
        let expect = 1000 + ledger.entries[start].result;
        assert_eq!(
            hidden_qfunction_run_tick(&ledger, 1000),
            Some(expect),
            "run_tick = now + 账本第 1 抽（`BaseObject.cs:439` 的 Random(1500)）"
        );
        assert_ne!(
            hidden_qfunction_run_tick(&ledger, 0),
            Some(0),
            "不得忽略账本（`result` 有用，不是丢弃）"
        );

        // fail-closed：空账本 / 条数不足 / 第 1 条 arg 漂移 ⇒ None（不静默补抽）。
        assert_eq!(
            hidden_qfunction_run_tick(&CtorFoldLedger::default(), 0),
            None,
            "缺站点 ⇒ None"
        );
        let short = CtorFoldLedger {
            entries: ledger.entries[start..start + 3].to_vec(),
            ..Default::default()
        };
        assert_eq!(
            hidden_qfunction_run_tick(&short, 0),
            None,
            "不足 4 抽 ⇒ None"
        );
        let mut wrong_arg = ledger.entries[start..start + 4].to_vec();
        wrong_arg[0].arg = 2000;
        assert_eq!(
            hidden_qfunction_run_tick(
                &CtorFoldLedger {
                    entries: wrong_arg,
                    ..Default::default()
                },
                0
            ),
            None,
            "第 1 抽 arg 不是 1500 ⇒ None"
        );
        // 多一组 QFunction 站点 ⇒ None（`HIDDEN_NPCS` 里 QFunction 唯一）。
        let mut two = ledger.entries.clone();
        two.extend_from_within(start..start + 4);
        let e = CtorFoldEntry {
            site: CtorFoldSite::HiddenQFunction,
            kind: mir2_world_bevy::CTOR_FOLD_DRAW_KIND,
            arg: 1500,
            result: 0,
        };
        two.push(e);
        assert_eq!(
            hidden_qfunction_run_tick(
                &CtorFoldLedger {
                    entries: two,
                    ..Default::default()
                },
                0
            ),
            None,
            "第二组 HiddenQFunction ⇒ None"
        );
    }
    /// **redlist 消费点复核（卡 `openmir2-envir-redlist-batch`）**：`Robot.txt` 有两份解析器——
    /// 生产消费点 `mir2_envir::robot::parse_robot_lines`（本文件的 RNG 账本，`ctor_fold` 段①）
    /// 与 `mir2_data::lists::parse_robot_list`（T3 片交付的六件名单之一，`lists.rs:389`）。
    /// 两者必须逐行等价；本测试是「已接线 = 等价」的合同依据（行过滤/两列分词/入库门一致）。
    ///
    /// 红检（改坏必红）：把任一侧的分隔符改掉（如去掉 `'/'`）或放宽入库门 ⇒ 断言必红。
    #[test]
    fn robot_txt_parsers_agree_on_deployed_and_edge_fixtures() {
        let fixtures = [
            ";机器人名称 脚本名称\r\n系统控制 AutoRunRobot", // 部署件（1 有效行）
            "\n; c\n系统 脚本\n只一列\n甲/乙\n丙\t丁\n   \n", // 注释/空行/单列/三种分隔符
            "名1 脚本1\r\n名2/脚本2\n名3\t脚本3",
        ];
        for text in fixtures {
            let envir: Vec<(String, String)> = mir2_envir::robot::parse_robot_lines(text)
                .into_iter()
                .map(|r| (r.name, r.script_file_name))
                .collect();
            let data: Vec<(String, String)> = mir2_data::lists::parse_robot_list(text)
                .into_iter()
                .map(|r| (r.chr_name, r.script_file_name))
                .collect();
            assert_eq!(envir, data, "两份 Robot.txt 解析器必须逐行等价：{text:?}");
        }
    }
}
