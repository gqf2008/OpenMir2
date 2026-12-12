//! **卡 B6/K7-③**：攻击命中中毒门（`PlayObject.Attack.cs:221-224`）的离线夹具补充。
//!
//! 门形状（`combat.rs:1534-1581`，`attack_dir_grouped_poison_ws_mode`）：
//! `!target.UnParalysis && attacker.Paralysis && Random(target.AntiPoison + AttackPosionRate) == 0`
//! ⇒ `target.MakePosion(STONE, AttackPosionTime, 0)`——`&&` 短路：两项门都过才抽数。
//!
//! 本文件补 **`UnParalysis` 短路**这一支（确定性、不依赖随机结果）：守方免疫时即使攻方有麻痹态、
//! `AttackPosionRate = 1`（`Random(1)` 恒 0、本该必中）也**不上毒、不置 `CharStatus`**。
//! 其余三支（命中上毒端到端 / buff 关闭不接线 / 攻方无麻痹态不抽）由 `src/world.rs` 的生产单测
//! 覆盖：`attack_poison_end_to_end_yields_char_status_change`、
//! `attack_poison_caller_absent_when_buff_disabled`、`attack_poison_requires_paralysis_flag`。
//!
//! **不在本夹具**：次级攻击（`SkillAttackDamage`）——Rust 侧尚未实现（设计件
//! `docs/issues/openmir2-attack-batch-c-design.md`），无分支可钉，按产品缺口登记。
//!
//! 红检（变异牙）：删掉 `combat.rs` 的 `!p.un_paralysis &&`（或改成恒真）⇒ 本用例目标获得
//! `Paralysis` buff、`CharStatus != 0` ⇒ 红；反向把 `p.paralysis` 改恒假 ⇒
//! `attack_poison_end_to_end_yields_char_status_change` 红。

use mir2_world_bevy::combat::AttackPoisonState;
use mir2_world_bevy::{BuffType, EntitySpawn, World, ACTOR_RACE_PLAY};

fn ent(id: i32, name: &str, x: i32, y: i32) -> EntitySpawn {
    let mut e = EntitySpawn::new(id, name, x, y);
    e.race = ACTOR_RACE_PLAY;
    e.hit_point = 100;
    e
}

#[test]
fn un_paralysis_short_circuits_poison_gate() {
    let mut w = World::new(32, 32);
    w.clock_ms = 100_000;
    w.enable_buff_tick();
    // `Random(rate) == 0` 必中：rate = 1 ⇒ `random_below(1)` 恒 0。
    w.combat_config.attack_poison_rate = 1;
    w.combat_config.attack_poison_time = 5;
    w.add_entity(ent(1, "hero", 10, 10));
    w.add_entity(ent(2, "foe", 11, 10));
    // 攻方持麻痹态；守方免疫（`UnParalysis = true`）⇒ `&&` 第一项即假、整门不抽。
    w.set_attack_poison(
        1,
        AttackPoisonState {
            paralysis: true,
            un_paralysis: false,
            anti_poison: 0,
        },
    );
    w.set_attack_poison(
        2,
        AttackPoisonState {
            paralysis: false,
            un_paralysis: true,
            anti_poison: 0,
        },
    );
    w.attack_cmd(1, 2);
    w.tick();
    assert!(
        !w.buffs.has_buff(2, BuffType::Paralysis),
        "守方 UnParalysis ⇒ 中毒门短路、不得上石化毒"
    );
    assert_eq!(
        w.entities.get(2).unwrap().char_status,
        0,
        "`MakePosion` 未被调用 ⇒ `CharStatus` 保持 0"
    );
    // 推进 buff tick 也不应出现 657 下行（没有可过期的毒 buff）。
    for _ in 0..4 {
        w.tick();
        assert!(
            !w.last_tick
                .buff_status_changes
                .iter()
                .any(|(id, _)| *id == 2),
            "免疫守方不得出现 CharStatus 变更"
        );
    }
}
