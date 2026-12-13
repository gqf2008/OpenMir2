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

/// **卡 B6/K8-③**：`Command::Rush`（`World::rush_now_impl`，oracle
/// `PlayObject.DoMotaebo` 无正前目标支 `PlayObject.Base.cs:1443-1467`）。
///
/// 场景 `rush.json` 钉四件事：①多格冲刺逐格记 `Rush`；②被怪物挡住的格不记事件、
/// 也不产生 `RushKung`（`CanWalk(nX,nY,true)` 为真 ⇒ 照 oracle 继续循环）；
/// ③对角方向（`DownRight`）逐格 `(x+1,y+1)`；④地图下边界正前原地失败（同样不记事件）。
/// `RushKung` 需要「正前格 `Valid == false`」，合成图全格 `Walk` ⇒ 本夹具不可达；
/// 该分支由 `world.rs` 的单元/变异用例覆盖（`rush_now_impl` 换恒成功 ⇒ 撞墙断言红）。
#[test]
fn rush_steps_blocked_and_boundary_matches_csharp() {
    let mine = run_scenario("rush.json");
    let golden = std::fs::read_to_string(world_dir().join("golden/rush.txt")).unwrap();
    if mine != golden {
        for (i, (a, b)) in mine.lines().zip(golden.lines()).enumerate() {
            if a != b {
                panic!(
                    "rush 与 C# oracle 不一致，首个差异在第 {} 行:\n  rust  = {a}\n  csharp= {b}",
                    i + 1
                );
            }
        }
        panic!(
            "rush 行数不一致: rust={} csharp={}",
            mine.lines().count(),
            golden.lines().count()
        );
    }
    let rows: Vec<&str> = golden.lines().filter(|l| l.starts_with("rush ")).collect();
    assert_eq!(
        rows,
        vec![
            // t3：dir=2（Right）steps=6 —— 走 3 格后被 (9,5) 的「挡路」挡住并重试 3 次。
            "rush 1 Rush 6 5",
            "rush 1 Rush 7 5",
            "rush 1 Rush 8 5",
            // t5：dir=3（DownRight）steps=2。
            "rush 1 Rush 9 6",
            "rush 1 Rush 10 7",
            // t7：dir=4（Down）steps=8 —— (10,8) 一路到 (10,15)。
            "rush 1 Rush 10 8",
            "rush 1 Rush 10 9",
            "rush 1 Rush 10 10",
            "rush 1 Rush 10 11",
            "rush 1 Rush 10 12",
            "rush 1 Rush 10 13",
            "rush 1 Rush 10 14",
            "rush 1 Rush 10 15",
            // t9：dir=4 steps=3 —— 已在 y=height-1，正前原地失败 ⇒ 零事件、无 RushKung。
        ],
        "rush 事件序列（Oracle `RM_RUSH` 逐格、零抽数）"
    );
    let last_ent = golden
        .lines()
        .rfind(|l| l.starts_with("ent 1 "))
        .expect("hero 至少一 tick 在场");
    assert!(
        last_ent.starts_with("ent 1 0 10 15 "),
        "边界冲刺后 hero 停在 (10,15)：{last_ent}"
    );
    assert!(
        !golden.contains("RushKung"),
        "全 Walk 合成图 ⇒ CanWalk(...,true) 恒真，RushKung 不可达"
    );
}

/// ───────── 卡 openmir2-p7-push-butch-golden：Push（`Command::Push`）─────────
///
/// 场景 `push.json`：`BaseObject.CharPushed`（`BaseObject.cs:854-901`）的逐格事件
/// （`RM_PUSH` = `backDir/CurrX/CurrY`，`Rust PushEvent`）。覆盖：多格成功、被静态实体挡、
/// 地图边界夹边后 self 挡、`count=0` 零事件。语义断言：`dir == back_dir(推进方向)`、
/// 被挡即停、`count=0` 零事件。
#[test]
fn push_cells_blocked_and_boundary_match_csharp() {
    let mine = run_scenario("push.json");
    let golden = std::fs::read_to_string(world_dir().join("golden/push.txt")).unwrap();
    if mine != golden {
        for (i, (a, b)) in mine.lines().zip(golden.lines()).enumerate() {
            if a != b {
                panic!(
                    "Push 事件与 C# oracle 不一致，首个差异在第 {} 行:\n  rust  = {a}\n  csharp= {b}",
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
    // 语义：dir = back_dir（2→6、0→4、4→0、3→7、6→2、0→4、2→6）。
    assert!(
        mine.contains("push 1 6 6 5"),
        "右推 3 格的首事件 back_dir=6"
    );
    assert!(
        mine.contains("push 1 0 8 6"),
        "下推 2 格的末事件 back_dir=0"
    );
    assert!(mine.contains("push 1 7 9 7"), "右下推的 back_dir=7");
    // 被静态实体（id=9 @15,3）挡住：tick14 只有 (15,5)/(15,4) 两格。
    assert!(mine.contains("push 1 4 15 5") && mine.contains("push 1 4 15 4"));
    assert!(
        !mine.contains("push 1 4 15 3"),
        "被 9 号实体挡住后不得再推一格"
    );
    // count=0 与夹边 self 挡：整场景恰好 29 条 push 行。
    assert_eq!(
        mine.lines().filter(|l| l.starts_with("push ")).count(),
        29,
        "零事件 push（tick5/tick13）不得产行"
    );
}
