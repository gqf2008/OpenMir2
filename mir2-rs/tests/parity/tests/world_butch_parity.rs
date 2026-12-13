//! **卡 openmir2-p7-push-butch-golden**：Butch / ButchEffect 双栈 golden 对拍。
//!
//! 场景 `butch_effect.json` 覆盖 `PlayObject.ClientGetButchItem`
//! （`src/M2Server/Player/PlayObject.Operate.cs:702-750`）的世界侧两段：
//! `Command::Butch`（`RM_BUTCH` 事件，零抽数）与 `Command::ButchEffect`
//! （效果体：门前置 → 恰 2 抽 `Random(16)+5` / `Random(201)+100` → byte/ushort 回绕减法 →
//! 骨架支 race ∈ [50,80)）。
//!
//! 门负例四条（`Animal=false`、已是 `Skeleton`、距离>2、坐标格不含目标）必须**零抽数**：
//! 任何一条误抽都会平移后续 A 臂/骨架臂的取值，`animal` 行随之红。
//!
//! 驱动与输出格式见 `common/mod.rs`；金标准由 `csharp/WorldGolden` 产出：
//! ```bash
//! dotnet run --project mir2-rs/tests/parity/csharp/WorldGolden -c Release -- butch_effect
//! ```

mod common;

use common::{run_scenario, world_dir};

#[test]
fn butch_and_butch_effect_match_csharp() {
    let mine = run_scenario("butch_effect.json");
    let golden = std::fs::read_to_string(world_dir().join("golden/butch_effect.txt")).unwrap();
    if mine != golden {
        for (i, (a, b)) in mine.lines().zip(golden.lines()).enumerate() {
            if a != b {
                panic!(
                    "Butch/ButchEffect 与 C# oracle 不一致，首个差异在第 {} 行:\n  rust  = {a}\n  csharp= {b}",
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
    // `RM_BUTCH` 两处（dir 由命令给出，位置 = 屠宰者当前坐标）。
    assert!(mine.contains("butch 1 2 5 5"), "首个 butch 事件");
    assert!(mine.contains("butch 1 6 5 5"), "第二个 butch 事件");
    // 骨架臂：12 号尸体 BodyLeathery 归零 ⇒ Skeleton=true、BodyLeathery 回 50。
    assert!(
        mine.contains("skeleton 12 0 4 5"),
        "骨架事件以尸体为发送者（dir/坐标取尸体）"
    );
    let row12 = mine
        .lines()
        .rfind(|l| l.starts_with("animal 12 "))
        .expect("12 号必须有 animal 行");
    let c12: Vec<&str> = row12.split_whitespace().collect();
    assert_eq!(c12[2], "50", "12 号：BodyLeathery 归零后回 50：{row12}");
    assert_eq!(c12[4], "1", "12 号：Skeleton=1：{row12}");
    // 门负例尸体状态不变（Animal=false / 已骨架）。
    assert!(
        mine.lines().any(|l| l == "animal 11 150 0 0"),
        "11 号（Animal=false）不得被屠宰"
    );
    assert!(
        mine.lines().any(|l| l == "animal 13 50 0 1"),
        "13 号已是骨架，状态不变"
    );
    // A 臂：BodyLeathery 150 减去 n10（5..20）后仍在 130..145；MeatQuality 0 回绕（非 0）。
    let a_row = mine
        .lines()
        .rfind(|l| l.starts_with("animal 10 "))
        .expect("A 臂必须有 animal 行");
    let a_cols: Vec<&str> = a_row.split_whitespace().collect();
    let a_body: i32 = a_cols[2].parse().unwrap();
    assert!(
        (130..=145).contains(&a_body),
        "A 臂 BodyLeathery = 150 - n10(5..20)：{a_row}"
    );
    assert_ne!(a_cols[3], "0", "A 臂 MeatQuality 0 回绕后不得为 0：{a_row}");
    // 肉夹 0 臂：14 号 meat_quality 校准为 draw2 ⇒ 恰减到 0。
    let row14 = mine
        .lines()
        .rfind(|l| l.starts_with("animal 14 "))
        .expect("14 号必须有 animal 行");
    let c14: Vec<&str> = row14.split_whitespace().collect();
    assert_eq!(c14[3], "0", "14 号 MeatQuality 校准后必须夹到 0：{row14}");
    assert!(
        (130..=145).contains(&c14[2].parse::<i32>().unwrap()),
        "{row14}"
    );
}
