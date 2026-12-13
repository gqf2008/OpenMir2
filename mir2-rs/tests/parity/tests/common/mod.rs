//! 世界 golden 对拍的**共用驱动**：读 `world/scenarios/*.json`，按与 C# 侧（`csharp/WorldGolden`）
//! 逐字对齐的顺序契约跑一遍，产出可逐行比对的文本。
//!
//! 顺序契约（两侧写死，改动必须两侧同批改）：
//! 1. 每 tick：`clock += 200` → 应用本 tick 的**会话操作**（enter/switch/softclose/reenter，立即生效）
//!    → 入队本 tick 的**世界命令**（spawn/walk/kill/attack/leave，按场景顺序 FIFO）→ 处理队列
//!    → 死亡结算（掉落落地 + `KillFunc` 发经验）→ 按插入顺序 AOI → 输出；
//! 2. 怪物掉落在地图**生成时**预算（`WorldServer.MonGen.cs:440` 的时机，RNG 在这里消耗）；
//! 3. `attack`：`GetBaseAttackPoewr()`（攻击力 RNG）→ `_Attack`（命中 + 护甲 RNG）→
//!    若目标 `Race > ActorRace.Play` 则 `SetLastHiter(攻击方)`（折叠 C# 的 `RM_STRUCK` 消息，
//!    见 `crates/world-bevy/src/combat.rs` 与 `csharp/WorldGolden/StubsCombat.cs` 的说明）。
//!
//! 输出行（`extended` 场景才有 `atk`/`death`/`floor`）：
//! ```text
//! tick <t> clock <ms>
//! ent <id> <map> <x> <y> <hp> <level> <exp> vis <目标id>:<flag> ...
//! atk <攻击方> <目标> <攻击力> <结算后目标HP>
//! death <id> <落地件数> <金币> <经验归属者|-1> <获得经验>
//! floor <map> <x> <y> <obj_id>   （literal 臂：oracle `AddItemToMap` 门 ⇒ 死亡掉落恒不落地，
//!                                   落地面只得由显式注入产生；本目录 golden 全按 literal 臂跑）
//! ```

use std::path::{Path, PathBuf};

use mir2_data::models::MonsterDropItem;
use mir2_world_bevy::{EntitySpawn, World};

pub fn world_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("world")
}

#[derive(serde::Deserialize)]
struct Scenario {
    maps: Vec<MapSpec>,
    ticks: u64,
    #[serde(default)]
    extended: bool,
    #[serde(default = "default_add_value")]
    mon_random_add_value: i32,
    #[serde(default = "default_fix_exp")]
    high_level_kill_mon_fix_exp: bool,
    #[serde(default)]
    item_catalog: Vec<ItemSpec>,
    #[serde(default)]
    sessions: Vec<SessionSpec>,
    #[serde(default)]
    monsters: Vec<MonsterSpec>,
    /// **卡 openmir2-p7-push-butch-golden**：静态实体（`basic.json`/aoi 场景同形；butch 尸体
    /// 需要 race/body_leathery/meat_quality/animal 等生成期字段，`spawn` 命令带不了）。
    #[serde(default)]
    entities: Vec<EntitySpec>,
    #[serde(default)]
    commands: Vec<CommandSpec>,
}

fn default_add_value() -> i32 {
    40
}

fn default_fix_exp() -> bool {
    true
}

#[derive(serde::Deserialize)]
struct MapSpec {
    width: i32,
    height: i32,
}

#[derive(serde::Deserialize)]
struct ItemSpec {
    name: String,
    std_mode: u8,
    shape: u8,
    dura_max: u16,
}

#[derive(serde::Deserialize)]
struct SessionSpec {
    chr: String,
    id: i32,
    map: usize,
    x: i32,
    y: i32,
    level: u8,
    hp: u16,
    max_hp: u16,
    dc: i32,
    ac: i32,
    hit_point: u8,
    speed_point: u8,
    job: u8,
    exp: i32,
    max_exp: i32,
    view_range: i32,
    race: u8,
}

impl SessionSpec {
    fn entity(&self, id: i32, x: i32, y: i32) -> EntitySpawn {
        let mut e = mir2_world_bevy::EntitySpawn::new(id, self.chr.clone(), x, y);
        e.map_id = self.map;
        e.level = self.level;
        e.hp = self.hp;
        e.max_hp = self.max_hp;
        e.dc = self.dc;
        e.ac = self.ac;
        e.hit_point = self.hit_point;
        e.speed_point = self.speed_point;
        e.job = self.job;
        e.exp = self.exp;
        e.max_exp = self.max_exp;
        e.view_range = self.view_range;
        e.race = self.race;
        e
    }
}

#[derive(serde::Deserialize)]
struct MonsterSpec {
    id: i32,
    name: String,
    map: usize,
    x: i32,
    y: i32,
    level: u8,
    exp: i32,
    hp: u16,
    dc: u16,
    ac: u16,
    undead: u8,
    /// 命中判定两侧；缺省 = `BaseObject` 构造的 5 / 15（`BaseObject.cs:386-387`）
    #[serde(default = "default_mon_hit_point")]
    hit_point: u8,
    #[serde(default = "default_mon_speed_point")]
    speed_point: u8,
    drop: Vec<DropSpec>,
}

fn default_mon_hit_point() -> u8 {
    5
}

fn default_mon_speed_point() -> u8 {
    15
}

#[derive(serde::Deserialize)]
struct DropSpec {
    sel_point: i32,
    max_point: i32,
    item_name: String,
    count: i32,
}

/// 静态实体 spec（与 `WorldGolden/Program.cs` 的 `EntitySpec` 同名字段；缺省值对齐
/// C# 夹具的构造缺省：`WAbil.HP/MaxHP = 100`、`BodyLeathery = 50`、`MeatQuality = 0`）。
#[derive(serde::Deserialize)]
struct EntitySpec {
    id: i32,
    x: i32,
    y: i32,
    #[serde(default)]
    map: usize,
    #[serde(default = "default_view_range")]
    view_range: i32,
    #[serde(default)]
    race: u8,
    #[serde(default)]
    ghost: bool,
    #[serde(default)]
    death: bool,
    #[serde(default)]
    invisible: bool,
    #[serde(default)]
    fixed_hide_mode: bool,
    #[serde(default)]
    ob_mode: bool,
    #[serde(default = "default_master")]
    master: i32,
    #[serde(default)]
    nasty_mode: bool,
    #[serde(default)]
    want_ref_msg: bool,
    #[serde(default = "default_ctor_hp")]
    hp: u16,
    #[serde(default = "default_ctor_hp")]
    max_hp: u16,
    /// `BaseObject.BodyLeathery`（`BaseObject.cs:186`，byte；ctor 缺省 50）。
    #[serde(default = "default_body_leathery")]
    body_leathery: u8,
    /// `AnimalObject.MeatQuality`（ushort；ctor 缺省 0）。
    #[serde(default)]
    meat_quality: u16,
    /// `BaseObject.Animal`（`BaseObject.cs:161`；鸡/鹿/狼等 `CreateMonster` 初始化式置 true）。
    #[serde(default)]
    animal: bool,
    #[serde(default)]
    skeleton: bool,
    /// 是否在 `extended` 段输出 `animal <id> <body> <meat> <skel>` 行（显式开关，
    /// 保证既有 golden 逐字节不变）。
    #[serde(default)]
    animal_row: bool,
}

fn default_view_range() -> i32 {
    5
}

fn default_master() -> i32 {
    -1
}

fn default_ctor_hp() -> u16 {
    100
}

fn default_body_leathery() -> u8 {
    50
}

#[derive(serde::Deserialize)]
struct CommandSpec {
    tick: u64,
    kind: String,
    #[serde(default)]
    id: i32,
    #[serde(default)]
    target: i32,
    #[serde(default)]
    dx: i32,
    #[serde(default)]
    dy: i32,
    #[serde(default)]
    chr: String,
    #[serde(default)]
    map: usize,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
}

/// 跑一遍场景，返回与 C# 侧同格式的文本。
pub fn run_scenario(name: &str) -> String {
    let text = std::fs::read_to_string(world_dir().join("scenarios").join(name)).unwrap();
    let sc: Scenario = serde_json::from_str(&text).unwrap();

    let sizes: Vec<(i32, i32)> = sc.maps.iter().map(|m| (m.width, m.height)).collect();
    let mut world = World::with_maps(sizes);
    // 卡 `openmir2-oracle-defect-drop`：本目录的 golden 全部由 **literal oracle** 产出
    // （`MapItem.ItemId == 0` ⇒ 死亡掉落恒不落地，`death` 行第 3 列恒 0、无 `floor` 行）。
    // 对拍臂必须显式跑 literal；默认臂（修好）的新用例在 `crates/world-bevy`/`bins/game-svr`
    // 的单测里，**不用本 golden 充当两臂**。
    world.set_oracle_defects_literal(true);
    world.mon_random_add_value = sc.mon_random_add_value;
    world.combat_config.high_level_kill_mon_fix_exp = sc.high_level_kill_mon_fix_exp;
    world.item_catalog = sc
        .item_catalog
        .iter()
        .map(|i| mir2_data::models::StdItem {
            name: i.name.clone(),
            std_mode: i.std_mode,
            shape: i.shape,
            dura_max: i.dura_max,
            ..Default::default()
        })
        .collect::<Vec<_>>()
        .into();

    // **卡 openmir2-p7-push-butch-golden**：静态实体（同 `WorldGolden/Program.cs` 的
    // `scenario.entities` 支；`add_entity` 入队 `Enter`，tick 1 的 FIFO 里落图）。
    for spec in &sc.entities {
        let mut e =
            mir2_world_bevy::EntitySpawn::new(spec.id, format!("e{}", spec.id), spec.x, spec.y);
        e.map_id = spec.map;
        e.view_range = spec.view_range;
        e.race = spec.race;
        e.ghost = spec.ghost;
        e.death = spec.death;
        e.invisible = spec.invisible;
        e.fixed_hide_mode = spec.fixed_hide_mode;
        e.ob_mode = spec.ob_mode;
        e.nasty_mode = spec.nasty_mode;
        e.want_ref_msg = spec.want_ref_msg;
        e.hp = spec.hp;
        e.max_hp = spec.max_hp;
        e.ai.body_leathery = spec.body_leathery;
        e.ai.meat_quality = spec.meat_quality;
        e.ai.animal = spec.animal;
        e.ai.skeleton = spec.skeleton;
        e.master = if spec.master < 0 {
            None
        } else {
            Some(spec.master)
        };
        world.add_entity(e);
    }

    for s in &sc.sessions {
        world.open_session(&s.chr);
    }

    // 会话当前地图（切图会改；再进必须用**当前**地图 —— C# 侧同样把当前地图记在会话上）
    let mut cur_map: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for s in &sc.sessions {
        cur_map.insert(s.chr.clone(), s.map);
    }

    let mut out = String::new();
    for tick in 1..=sc.ticks {
        // 1) 会话操作（立即生效）+ 2) 世界命令（按场景顺序入队）
        for c in sc.commands.iter().filter(|c| c.tick == tick) {
            match c.kind.as_str() {
                "enter" => {
                    let s = sc.sessions.iter().find(|s| s.chr == c.chr).unwrap();
                    world
                        .enter_map(&s.chr, s.entity(s.id, s.x, s.y), s.map)
                        .expect("进图应成功");
                }
                "switch" => {
                    world
                        .switch_map(&c.chr, c.map, c.x, c.y)
                        .expect("切图应成功");
                    cur_map.insert(c.chr.clone(), c.map);
                }
                "softclose" => {
                    world.soft_close(&c.chr).expect("小退应成功");
                }
                "reenter" => {
                    let s = sc.sessions.iter().find(|s| s.chr == c.chr).unwrap();
                    let map = *cur_map.get(&c.chr).unwrap_or(&s.map);
                    world
                        .enter_map(&s.chr, s.entity(c.id, c.x, c.y), map)
                        .expect("再进应成功");
                }
                // 把 actor 置为 Ghost（夹具级状态注入；对应 C# 夹具的 `ApplyGhost`，与 oracle 的
                // `Ghost = true` 同义）。会话操作阶段立即生效，与 C# 侧同序。
                "ghost" => {
                    if let Some(lc) = world.entities.life_cycle_mut(c.id) {
                        lc.ghost = true;
                    }
                }
                "spawn" => {
                    let m = sc.monsters.iter().find(|m| m.id == c.id).unwrap();
                    let drop_list: Vec<MonsterDropItem> = m
                        .drop
                        .iter()
                        .map(|d| MonsterDropItem {
                            sel_point: d.sel_point,
                            max_point: d.max_point,
                            item_name: d.item_name.clone(),
                            count: d.count,
                        })
                        .collect();
                    world.enqueue(mir2_world_bevy::Command::SpawnMonster {
                        id: m.id,
                        name: m.name.clone(),
                        x: m.x,
                        y: m.y,
                        map_id: m.map,
                        level: m.level,
                        exp: m.exp,
                        hp: m.hp,
                        dc: m.dc,
                        ac: m.ac,
                        undead: m.undead,
                        hit_point: m.hit_point,
                        speed_point: m.speed_point,
                        drop_list,
                    });
                }
                "walk" => world.walk(c.id, c.dx, c.dy),
                "kill" => world.kill(c.id),
                "attack" => world.attack_cmd(c.id, c.target),
                // **卡 B6/K8-③**：`Command::Rush`（`World::rush_now_impl` 的命令入口）——
                // `dx`=朝向（0..7，oracle `Direction` 枚举）、`dy`=步数；零抽数。
                "rush" => world.enqueue(mir2_world_bevy::Command::Rush {
                    actor_id: c.id,
                    dir: c.dx as u8,
                    steps: c.dy,
                }),
                // **卡 openmir2-p7-push-butch-golden**：Command 覆盖收尾（Push + Butch/ButchEffect）。
                // `dx`/`dy` = `nDir`/`nPushCount`（push）或 `btDir`（butch）；
                // `target`/`x`/`y` = `charId`/`nX`/`nY`（butcheffect）。
                "push" => world.enqueue(mir2_world_bevy::Command::Push {
                    actor_id: c.id,
                    dir: c.dx as u8,
                    count: c.dy as u8,
                }),
                "butch" => world.enqueue(mir2_world_bevy::Command::Butch {
                    actor_id: c.id,
                    dir: c.dx as u8,
                }),
                "butcheffect" => world.enqueue(mir2_world_bevy::Command::ButchEffect {
                    actor_id: c.id,
                    target_id: c.target,
                    n_x: c.x,
                    n_y: c.y,
                }),
                "leave" => world.leave(c.id),
                other => panic!("未知命令 {other}"),
            }
        }
        let rec = world.tick();

        out.push_str(&format!(
            "tick {} clock {}\n",
            world.tick_seq, world.clock_ms
        ));
        for (id, map, x, y, hp, level, exp, vis) in world.snapshot_sorted() {
            out.push_str(&format!("ent {id} {map} {x} {y} {hp} {level} {exp} vis"));
            for (target, flag) in vis {
                out.push_str(&format!(" {target}:{flag}"));
            }
            out.push('\n');
        }
        if sc.extended {
            for (attacker, target, outcome) in &rec.attacks {
                out.push_str(&format!(
                    "atk {attacker} {target} {} {}\n",
                    outcome.power, outcome.target_hp_after
                ));
            }
            for (id, placed, gold, hitter, exp) in &rec.deaths {
                let k = hitter
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-1".to_string());
                out.push_str(&format!("death {id} {placed} {gold} {k} {exp}\n"));
            }
            // **卡 B6/K8-③**：冲刺事件（`RushFrame::Rush`/`RushKung` 的稳定拼写；无 rush 命令的
            // 场景不产此类行 ⇒ 既有 golden 逐字节不变）。
            for ev in &rec.rushes {
                let frame = match ev.frame {
                    mir2_world_bevy::action::RushFrame::Rush => "Rush",
                    mir2_world_bevy::action::RushFrame::RushKung => "RushKung",
                };
                out.push_str(&format!("rush {} {frame} {} {}\n", ev.actor_id, ev.x, ev.y));
            }
            // **卡 openmir2-p7-push-butch-golden**：Push/Butch/ButchEffect 事件与尸体状态。
            // Push 行必须**按场景是否含 push 命令**开闸：`rec.pushes` 还含 dup 推挤段
            // （`tick_head` 的 `record.pushes.extend(check_dup_obj())`）⇒ 无 push 命令的场景
            // （如 `same_cell_push.json`）不得新增行，既有 golden 逐字节不变。
            if sc.commands.iter().any(|c| c.kind == "push") {
                for ev in &rec.pushes {
                    out.push_str(&format!(
                        "push {} {} {} {}\n",
                        ev.actor_id, ev.dir, ev.x, ev.y
                    ));
                }
            }
            for ev in &rec.butches {
                out.push_str(&format!(
                    "butch {} {} {} {}\n",
                    ev.actor_id, ev.dir, ev.x, ev.y
                ));
            }
            for ev in &rec.skeletons {
                out.push_str(&format!(
                    "skeleton {} {} {} {}\n",
                    ev.actor_id, ev.dir, ev.x, ev.y
                ));
            }
            for spec in &sc.entities {
                if !spec.animal_row {
                    continue;
                }
                if let Some(e) = world.entities.get(spec.id) {
                    out.push_str(&format!(
                        "animal {} {} {} {}\n",
                        spec.id,
                        e.ai.body_leathery,
                        e.ai.meat_quality,
                        u8::from(e.ai.skeleton)
                    ));
                }
            }
            for (map, x, y, obj) in world.floor_items_sorted() {
                out.push_str(&format!("floor {map} {x} {y} {obj}\n"));
            }
        }
    }
    out
}
