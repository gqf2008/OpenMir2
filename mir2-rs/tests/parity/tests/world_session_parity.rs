//! 判据②③（M2 下半程·会话切片）：会话进世界 + 掉落**生成**的 golden 对拍。
//!
//! 场景 `session.json` 覆盖：进图 → 移动（含被怪物挡住的一步）→ 怪物生成（掉落预算在此消耗 RNG）
//! → 脚本化击杀（掉落**生成** + 金币；oracle `Envir.AddItemToMap` 首行 `MapItem.ItemId == 0`
//! 门 ⇒ 掉落**恒不落地**，同 T-19/T-25）→ 切图 → 小退 → 再进（新 `ActorId`）。
//! 战斗结算走 `combat.json`（见 `world_combat_parity.rs`）——本切片刻意不含 `attack`，
//! 因此随机流只由掉落预算消耗，把"逐行一致"先钉在一个系统上。
//!
//! 驱动与输出格式见 `common/mod.rs`；金标准由 `csharp/WorldGolden` 产出：
//! ```bash
//! dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- session
//! ```

mod common;

use common::{run_scenario, world_dir};

#[test]
fn session_and_drops_match_csharp() {
    let mine = run_scenario("session.json");
    let golden = std::fs::read_to_string(world_dir().join("golden/session.txt")).unwrap();
    if mine != golden {
        for (i, (a, b)) in mine.lines().zip(golden.lines()).enumerate() {
            if a != b {
                panic!(
                    "会话+掉落与 C# oracle 不一致，首个差异在第 {} 行:\n  rust  = {a}\n  csharp= {b}",
                    i + 1
                );
            }
        }
        panic!(
            "行数不一致: rust={} csharp={}",
            mine.lines().count(),
            golden.lines().count()
        );
    }
    assert!(
        !mine.contains("floor "),
        "oracle `Envir.AddItemToMap` 首行 `MapItem.ItemId == 0` 门 ⇒ 掉落恒不落地（同 T-19/T-25）"
    );
    assert!(mine.contains("death 2 "), "扩展场景必须产出死亡结算行");
}

/// 红检（自动）：把掉落的必掉率改掉 ⇒ 掉落**生成**（死亡结算行的金币字段）必须变化。
///
/// 掉落已按 oracle 恒不落地，故「有牙」的判据落在仍可见的掉落生成产物——`death` 行的
/// 金币字段（`mon_get_random_items` 在怪物生成期预算、死亡结算时打印）。若哪天这条不再变化，
/// 说明 golden 对拍对掉落生成失去了灵敏度（红检失效）。
#[test]
fn redcheck_drop_change_must_alter_death_gold() {
    let golden = std::fs::read_to_string(world_dir().join("golden/session.txt")).unwrap();
    let baseline_deaths: Vec<&str> = golden.lines().filter(|l| l.starts_with("death ")).collect();
    // 用"必不掉"的掉落表重跑：掉落预算应为空（金币归零）
    let text = std::fs::read_to_string(world_dir().join("scenarios/session.json")).unwrap();
    let mut sc: serde_json::Value = serde_json::from_str(&text).unwrap();
    for m in sc["monsters"].as_array_mut().unwrap() {
        for d in m["drop"].as_array_mut().unwrap() {
            d["sel_point"] = serde_json::json!(-1); // 永远不满足 ≤ sel_point
        }
    }
    let path = world_dir().join("scenarios/.session_redcheck.json");
    std::fs::write(&path, serde_json::to_string_pretty(&sc).unwrap()).unwrap();
    let mine = run_scenario(".session_redcheck.json");
    let _ = std::fs::remove_file(&path);
    let deaths: Vec<&str> = mine.lines().filter(|l| l.starts_with("death ")).collect();
    assert!(
        !baseline_deaths.is_empty(),
        "金标准里应至少有 1 条死亡结算行（否则这条红检无意义）"
    );
    assert_ne!(
        deaths, baseline_deaths,
        "红检失效：改掉必掉率后死亡结算行没变（掉落生成未被比对）"
    );
}

/// ───────── 卡 B6 离线批（openmir2-48）：K8-① 进离图细目 ─────────
///
/// 场景 `enter_leave.json`：hero 进图(0) → mate 进图 → hero 切图(1) → mate 离图 → mate 再进
/// → hero 切回(0) → hero 离图。断言「谁在哪一 tick 的哪张图」与金标准一致，且
/// 离图后实体不再出现在 `ent` 行、再进后重新出现（进/离/切/再进四支全覆盖）。
#[test]
fn enter_leave_detail_matches_csharp() {
    let mine = run_scenario("enter_leave.json");
    let golden = std::fs::read_to_string(world_dir().join("golden/enter_leave.txt")).unwrap();
    if mine != golden {
        for (i, (a, b)) in mine.lines().zip(golden.lines()).enumerate() {
            if a != b {
                panic!(
                    "enter_leave 与 C# oracle 不一致，首个差异在第 {} 行:\n  rust  = {a}\n  csharp= {b}",
                    i + 1
                );
            }
        }
        panic!(
            "enter_leave 行数不一致: rust={} csharp={}",
            mine.lines().count(),
            golden.lines().count()
        );
    }
    // 解析「tick → {id: map}」，断言四支的进/离/切/再进事实。
    let mut per_tick: Vec<std::collections::HashMap<i32, i32>> = Vec::new();
    for line in golden.lines() {
        if line.starts_with("tick ") {
            per_tick.push(std::collections::HashMap::new());
            continue;
        }
        if let Some(rest) = line.strip_prefix("ent ") {
            let f: Vec<i32> = rest
                .split_whitespace()
                .take(3)
                .map(|t| t.parse().unwrap())
                .collect();
            per_tick.last_mut().unwrap().insert(f[0], f[1]);
        }
    }
    assert_eq!(per_tick.len(), 14, "场景 ticks=14");
    let at = |t: usize, id: i32| per_tick[t - 1].get(&id).copied();
    assert_eq!(at(1, 2), None, "tick1 只有 hero 进图，mate 尚不在世界");
    assert_eq!(at(1, 1), Some(0), "tick1 enter ⇒ hero 在图 0");
    assert_eq!(at(2, 2), Some(0), "tick2 enter ⇒ mate 在图 0");
    assert_eq!(at(4, 1), Some(1), "tick4 switch ⇒ hero 已到图 1");
    assert_eq!(at(5, 2), Some(0), "mate 仍在图 0（切图只影响 hero）");
    assert_eq!(at(6, 2), None, "tick6 leave ⇒ mate 从世界移除");
    assert_eq!(at(7, 2), None, "离图后下一 tick 仍不在");
    assert_eq!(at(8, 2), Some(0), "tick8 reenter ⇒ mate 回到图 0");
    assert_eq!(at(9, 1), Some(1), "hero 仍图 1");
    assert_eq!(at(10, 1), Some(0), "tick10 switch 回图 0");
    assert_eq!(at(12, 1), None, "tick12 leave ⇒ hero 从世界移除");
    assert_eq!(at(13, 1), None, "离图后保持不在");
}
