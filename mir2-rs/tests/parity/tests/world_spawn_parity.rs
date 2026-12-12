//! 判据（K9-1）：world `spawn/mongen` 落格 + 掉落预算 golden 对齐（离线-金标）。
//!
//! 场景 `spawn_mongen.json` 在固定 tick 上依次 `spawn` 五个带掉落表的怪：怪物实体必须在
//! 声明坐标**落格**（`ent` 行），掉落表在**生成时**预算（`WorldServer.MonGen.cs:440` 时机，
//! RNG 在此消耗）。随后 hero 连续攻击直到击杀，`death` 行的金币/经验是这份预算的下游读数；
//! 由于预算消耗共享 RNG 流，任何「生成期少抽/多抽一次」都会把后续攻击的命中/伤害/闪避
//! 打出差异 ⇒ golden 逐行对比是行为牙（不是自证）。
//!
//! 金标准由 C# oracle 桩产出（与 common/mod.rs 同一顺序契约）：
//! ```bash
//! dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- spawn_mongen
//! ```

mod common;

use common::{run_scenario, world_dir};

#[test]
fn spawn_mongen_budget_and_placement_match_csharp() {
    let mine = run_scenario("spawn_mongen.json");
    let golden = std::fs::read_to_string(world_dir().join("golden/spawn_mongen.txt"))
        .expect("缺 world/golden/spawn_mongen.txt（先 dotnet run … WorldGolden -- spawn_mongen）");
    if mine != golden {
        for (i, (a, b)) in mine.lines().zip(golden.lines()).enumerate() {
            if a != b {
                panic!(
                    "spawn/mongen golden 不一致，首个差异在第 {} 行:\n  rust  = {a}\n  csharp= {b}",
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
    // 落格（显式声明，不只是"有几行 ent"）
    for (id, x, y) in [
        (2, 12, 10),
        (3, 14, 11),
        (4, 13, 12),
        (5, 11, 13),
        (6, 16, 13),
    ] {
        assert!(
            mine.contains(&format!("ent {id} 0 {x} {y} ")),
            "怪 {id} 未在声明坐标 ({x},{y}) 落格"
        );
    }
    // 掉落预算的下游读数：两个被击杀的怪都有 death 行；第 3 列（金币）来自生成期预算
    assert!(mine.contains("death 2 "), "怪 2 击杀未产生 death 行");
    assert!(mine.contains("death 3 "), "怪 3 击杀未产生 death 行");
    assert!(mine.contains("death 6 "), "怪 6 击杀未产生 death 行");
}
