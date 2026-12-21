//! **卡 `openmir2-structure-events-wiring-20261221` 宿主构造级验收**（T-258，tier L 离线切片）。
//!
//! 1. `castle::apply_structure_events` 生产接线：宿主官方动作/城堡 tick/世界 tick 的
//!    `SetMapXyFlag` 掩码统一经 helper 落到 `MapGrid`；
//! 2. 掩码生效/清除后的格 `Valid` 与可走/可读行为：`GetCellInfo` 失败（返回 cell0）、
//!    `cell_valid=false`、宿主 `chat::hear_targets` / `queryuser::cetin_near_xy` 跳过；
//!    `walk=true` 的「清除」事件照 oracle B-15 对已 `LowWall` 格恒 no-op；
//! 3. 两个确有缺失的 `Valid` 消费点：
//!    - `chat::hear_targets_at`（`SendRefMsg` 格扫，oracle `BaseObject.Message.cs:411`）
//!      与候选集版 `hear_targets_from_walk_candidates`：目标格非 `Valid` 不收；
//!    - `World::mag_make_defence_area`（oracle `BaseObject.cs:2105`）：
//!      `GetCellInfo(nX,nY)` 成功且 `IsAvailable` 才枚举 `ObjList`。

use super::*;
use std::collections::HashMap;

use mir2_world_bevy::entity::CastleBinding;
use mir2_world_bevy::{CellAttribute, EntitySpawn, World};

fn player_spawn(name: &str, x: i32, y: i32) -> EntitySpawn {
    let mut e = EntitySpawn::new(0, name.to_string(), x, y);
    e.race = mir2_world_bevy::ACTOR_RACE_PLAY;
    e.hp = 100;
    e.max_hp = 100;
    e
}

/// oracle `CastleDoor.SetMapXyFlag` 的 9 个不重复格相对主门坐标的偏移。
const DOOR_NINE: [(i32, i32); 9] = [
    (0, 0),
    (0, -1),
    (0, -2),
    (1, -1),
    (1, -2),
    (-1, 0),
    (-2, 0),
    (-1, -1),
    (-1, 1),
];

/// **官方动作生产路径**（`castle_official_action_exec` → `CastleDoor.Open/Close` →
/// `apply_structure_events`）：开门 3 格掩码生效；关门 9 格掩码生效；再开门（`walk=true` 清除事件）
/// 对已 `LowWall` 格照 oracle B-15 不恢复。掩码格对 `get_cell_info`/`cell_valid` 不可读/不可走，
/// 宿主 `chat::hear_targets` 与 `queryuser::cetin_near_xy` 均跳过落在掩码格上的玩家。
#[test]
fn host_official_door_action_applies_mask_and_b15_clear_is_noop() {
    let mut world = World::with_maps(vec![(16, 16)]);
    let mut door = EntitySpawn::new(0, "沙巴克城门".to_string(), 5, 5);
    door.race = 110;
    let door_id = world.add_entity(door);
    let speaker = world.add_entity(player_spawn("speaker", 10, 10));
    let target = world.add_entity(player_spawn("target", 6, 3));
    world.tick(); // Command::Enter 把门与玩家落进 `MapGrid::ObjList`

    let mut castle = mir2_world_bevy::castle::UserCastle::new(
        "沙巴克",
        mir2_world_bevy::castle::CastleSiegeConfig::default(),
    );
    castle.castle_map_id = Some(0);
    castle.main_door = Some(mir2_world_bevy::castle::CastleUnit {
        entity_id: Some(door_id),
        x: 5,
        y: 5,
        hp: 9_999,
        max_hp: 9_999,
        ..mir2_world_bevy::castle::CastleUnit::default()
    });
    world.castles.push(castle);
    let displays = downlink::DisplayTable::new();

    // 前置：门板格 (6,3) 可走可读、两个宿主消费点都命中目标。
    assert_eq!(
        world.maps[0].cell_attribute(6, 3),
        Some(CellAttribute::Walk)
    );
    assert!(world.maps[0].get_cell_info(6, 3).1);
    assert!(world.maps[0].cell_valid(6, 3));
    assert!(
        crate::queryuser::cetin_near_xy(&world, 0, 6, 3, target),
        "前置：未掩码时 cetin_near_xy 命中"
    );
    assert!(
        crate::chat::hear_targets(&world, speaker, 12).contains(&target),
        "前置：未掩码时 SendRefMsg 格扫含目标"
    );

    let open = crate::castle::castle_official_action_exec(
        &mut world,
        &displays,
        0,
        0,
        "@openmaindoor",
        (2_000_000, 500_000),
        (0xDB, 0xFF),
        (0xFF, 0x38),
    )
    .expect("识别 @openmaindoor");
    assert!(!open.frames.is_empty(), "开门帧仍发（SM_DIGUP）");
    // 开门 = SetMapXyFlag(0)：最后 3 项把 (5,3)/(6,4)/(6,3) 置 LowWall。
    for (dx, dy) in [(0, -2), (1, -1), (1, -2)] {
        let (x, y) = (5 + dx, 5 + dy);
        assert_eq!(
            world.maps[0].cell_attribute(x, y),
            Some(CellAttribute::LowWall),
            "开门掩码格 ({x},{y})"
        );
        assert!(
            !world.maps[0].get_cell_info(x, y).1,
            "`GetCellInfo` 对 LowWall 格 success=false"
        );
    }
    // 可走/可读行为：直接属性口仍可读 LowWall；`GetCellInfo` 返回 cell0（cell0=Walk）且
    // success=false；`cell_valid` false。
    assert_eq!(
        world.maps[0].cell_attribute(6, 3),
        Some(CellAttribute::LowWall)
    );
    assert_eq!(
        world.maps[0].get_cell_info(6, 3).0.attribute,
        CellAttribute::Walk,
        "GetCellInfo 失败回落 cells[0]（不是墙格本体）"
    );
    assert!(!world.maps[0].cell_valid(6, 3));
    assert!(
        !crate::queryuser::cetin_near_xy(&world, 0, 6, 3, target),
        "掩码格上的目标必须被 cetin_near_xy 跳过"
    );
    assert!(
        !crate::chat::hear_targets(&world, speaker, 12).contains(&target),
        "掩码格上的目标必须被 SendRefMsg 格扫跳过"
    );

    // 关门：9 个不重复格全 LowWall（第 4 项 door_open 未开的门）。先重新开一次让门为 opened，
    // 再 close 才真正生效（MainDoorControl 幂等）。
    let close = crate::castle::castle_official_action_exec(
        &mut world,
        &displays,
        0,
        0,
        "@closemaindoor",
        (2_000_000, 500_000),
        (0xDB, 0xFF),
        (0xFF, 0x38),
    )
    .expect("识别 @closemaindoor");
    assert!(
        !close.frames.is_empty(),
        "关门帧仍发（SM_DIGDOWN；掩码格目标已被跳过）"
    );
    for (dx, dy) in DOOR_NINE {
        let (x, y) = (5 + dx, 5 + dy);
        assert_eq!(
            world.maps[0].cell_attribute(x, y),
            Some(CellAttribute::LowWall),
            "关门掩码格 ({x},{y})"
        );
        assert!(!world.maps[0].cell_valid(x, y), "({x},{y}) 不可走");
    }

    // 再开门（`walk=true` 清除事件）：B-15 照搬 —— 已 LowWall 格 `GetCellInfo` 失败，
    // `SetMapXyFlag(true)` 无法恢复；9 格仍 LowWall/invalid。
    let reopen = crate::castle::castle_official_action_exec(
        &mut world,
        &displays,
        0,
        0,
        "@openmaindoor",
        (2_000_000, 500_000),
        (0xDB, 0xFF),
        (0xFF, 0x38),
    )
    .expect("识别 @openmaindoor（再开）");
    assert!(!reopen.frames.is_empty());
    for (dx, dy) in DOOR_NINE {
        let (x, y) = (5 + dx, 5 + dy);
        assert_eq!(
            world.maps[0].cell_attribute(x, y),
            Some(CellAttribute::LowWall),
            "B-15：({x},{y}) 的 walk=true 清除事件不生效"
        );
        assert!(!world.maps[0].cell_valid(x, y));
    }
    // 直接 helper 同口径：walk=true 重放已掩码格返回 0 changed。
    let changed = mir2_world_bevy::castle::apply_structure_events(
        &mut world.maps[0],
        &[mir2_world_bevy::castle::StructureEvent::SetMapXyFlag {
            x: 6,
            y: 3,
            walk: true,
        }],
    );
    assert_eq!(changed, 0, "B-15：已 LowWall 格 walk=true 不得算变更");
}

/// **世界 tick 运行时掩码**（race 111 `WallStructure.Run` → `record_castle_structure_impl`
/// → `apply_castle_map_event_impl` → `apply_structure_events`）：首 tick 置本格 LowWall；
/// 死亡恢复事件（`walk=true`）照 B-15 不恢复，格子仍 invalid。
#[test]
fn host_world_tick_wall_structure_mask_uses_apply_structure_events() {
    let mut world = World::with_maps(vec![(20, 20)]);
    world.enable_monster_ai();
    world.set_process_monster_interval(0);
    let mut wall = EntitySpawn::new(0, "城墙".to_string(), 5, 5);
    wall.race = 111;
    wall.hp = 4_999;
    wall.max_hp = 5_000;
    let wall_id = world.add_entity(wall);
    {
        let e = world.entities.get_mut(wall_id).unwrap();
        e.spawn.castle_binding = Some(CastleBinding {
            castle_index: 0,
            role: mir2_world_bevy::castle::DefenseRole::LeftWall,
        });
    }
    let mut castle = mir2_world_bevy::castle::UserCastle::new(
        "沙巴克",
        mir2_world_bevy::castle::CastleSiegeConfig::default(),
    );
    castle.castle_map_id = Some(0);
    castle.left_wall = Some(mir2_world_bevy::castle::CastleUnit {
        entity_id: Some(wall_id),
        x: 5,
        y: 5,
        hp: 4_999,
        max_hp: 5_000,
        ..mir2_world_bevy::castle::CastleUnit::default()
    });
    world.castles.push(castle);

    let rec1 = world.tick();
    assert_eq!(rec1.castle_structures.len(), 1, "墙 Run 产 1 条掩码事件");
    assert_eq!(
        rec1.castle_structures[0].event,
        mir2_world_bevy::castle::StructureEvent::SetMapXyFlag {
            x: 5,
            y: 5,
            walk: false
        }
    );
    assert_eq!(
        world.maps[0].cell_attribute(5, 5),
        Some(CellAttribute::LowWall),
        "world tick 的 SetMapXyFlag 必须落到 MapGrid（apply_structure_events 生产接线）"
    );
    assert!(!world.maps[0].cell_valid(5, 5));
    assert!(!world.maps[0].get_cell_info(5, 5).1);

    // hp=0 ⇒ 下一 tick 死亡支：发 walk=true 恢复事件，但 B-15 下仍 LowWall。
    world.entities.get_mut(wall_id).unwrap().vitals.hp = 0;
    let rec2 = world.tick();
    assert!(
        rec2.castle_structures.iter().any(|c| c.event
            == mir2_world_bevy::castle::StructureEvent::SetMapXyFlag {
                x: 5,
                y: 5,
                walk: true
            }),
        "死亡支必须发恢复事件"
    );
    assert_eq!(
        world.maps[0].cell_attribute(5, 5),
        Some(CellAttribute::LowWall),
        "B-15：恢复事件不把 LowWall 格改回 Walk"
    );
    assert!(!world.maps[0].cell_valid(5, 5));
}

/// **Valid 消费点 ①（宿主 `SendRefMsg` 格扫）**：`chat::hear_targets_at` 与候选集版
/// `hear_targets_from_walk_candidates` 对掩码格上的玩家同口径排除（oracle
/// `BaseObject.Message.cs:411` 的 `GetCellInfo(cellSuccess && IsAvailable)`）。
#[test]
fn valid_consumers_hear_targets_skip_masked_cell() {
    let mut world = World::with_maps(vec![(16, 16)]);
    let speaker = world.add_entity(player_spawn("speaker", 10, 10));
    let target = world.add_entity(player_spawn("target", 6, 3));
    let other = world.add_entity(player_spawn("other", 8, 8));
    // `cells[0]`=(0,0) 也放玩家并一起掩码：`map.cell()` 在失败格回落 cells[0]，若格扫漏掉
    // `cellSuccess` 门，会把 cells[0] 的玩家当成掩码格的对象收进来（本卡 Valid 牙的咬点）。
    let cell0_player = world.add_entity(player_spawn("cell0", 0, 0));
    world.tick(); // Enter：全部落格

    let range = crate::chat::send_ref_msg_range();
    assert_eq!(
        crate::chat::hear_targets(&world, speaker, range)
            .iter()
            .copied()
            .filter(|id| [speaker, target, other, cell0_player].contains(id))
            .collect::<Vec<_>>(),
        {
            let mut v = vec![speaker, target, other, cell0_player];
            v.sort_unstable();
            v
        },
        "前置：未掩码时四人都收"
    );

    // 运行期掩码：目标格与 cells[0] → LowWall。
    let changed = mir2_world_bevy::castle::apply_structure_events(
        &mut world.maps[0],
        &[
            mir2_world_bevy::castle::StructureEvent::SetMapXyFlag {
                x: 6,
                y: 3,
                walk: false,
            },
            mir2_world_bevy::castle::StructureEvent::SetMapXyFlag {
                x: 0,
                y: 0,
                walk: false,
            },
        ],
    );
    assert_eq!(changed, 2);
    assert!(!world.maps[0].cell_valid(6, 3));
    assert!(!world.maps[0].cell_valid(0, 0));

    let got = crate::chat::hear_targets(&world, speaker, range);
    assert!(
        !got.contains(&target),
        "掩码格上的目标必须被 hear_targets_at 跳过"
    );
    assert!(
        !got.contains(&cell0_player),
        "GetCellInfo 失败回落 cells[0] 不得误收 cells[0] 的玩家"
    );
    assert!(
        got.contains(&speaker) && got.contains(&other),
        "可走格玩家仍收"
    );

    // 候选集版（走位扇出索引）与全格扫版逐元素一致。
    let displays = downlink::DisplayTable::new();
    let online = OnlineRegistry::new();
    let mut seen = HashMap::new();
    let (candidates, walkers) = collect_monster_walk_batch(
        &mir2_world_bevy::TickRecord::default(),
        &world,
        &displays,
        &online,
        &mut seen,
    );
    assert!(walkers.is_empty(), "静态夹具无走位者");
    assert_eq!(
        hear_targets_from_walk_candidates(&world, &candidates, speaker, range),
        got,
        "候选集版必须与 hear_targets_at 同口径排除掩码格目标"
    );
}

/// **Valid 消费点 ②（`World::mag_make_defence_area`）**：中心格 `GetCellInfo` 成功且
/// `IsAvailable` 才枚举 `ObjList`；同一构造在掩码前命中 1 次并加 `DefensePower`，掩码后
/// 0 命中、不加 `MagicDefensePower`（oracle `BaseObject.cs:2105-2130`）。
#[test]
fn valid_consumer_mag_make_defence_area_skips_masked_center_cell() {
    let mut world = World::with_maps(vec![(16, 16)]);
    let caster = world.add_entity(player_spawn("caster", 10, 10));
    let friend = world.add_entity(player_spawn("friend", 12, 12));
    // `cells[0]`=(0,0) 也放一个友军：掩码后 `GetCellInfo` 失败回落 cells[0]；若漏掉
    // `cellSuccess` 门会误给 cells[0] 的友军追加 `MagicDefensePower`（Valid 牙的咬点）。
    let cell0_friend = world.add_entity(player_spawn("cell0", 0, 0));
    world.tick(); // Enter：把友军落进 ObjList

    assert_eq!(
        world.mag_make_defence_area(caster, 12, 12, 0, 5, 0),
        1,
        "前置：未掩码时中心格 ObjList 的友军命中 1 次"
    );
    assert!(world
        .buffs
        .has_buff(friend, mir2_world_bevy::BuffType::DefensePower));

    let changed = mir2_world_bevy::castle::apply_structure_events(
        &mut world.maps[0],
        &[mir2_world_bevy::castle::StructureEvent::SetMapXyFlag {
            x: 12,
            y: 12,
            walk: false,
        }],
    );
    assert_eq!(changed, 1);
    assert_eq!(
        world.mag_make_defence_area(caster, 12, 12, 0, 5, 1),
        0,
        "中心格被掩码 ⇒ GetCellInfo success=false ⇒ 0 命中"
    );
    assert!(
        !world
            .buffs
            .has_buff(friend, mir2_world_bevy::BuffType::MagicDefensePower),
        "掩码后不得再加 MagicDefensePower"
    );
    assert!(
        !world
            .buffs
            .has_buff(cell0_friend, mir2_world_bevy::BuffType::MagicDefensePower),
        "`GetCellInfo` 失败回落 cells[0] 不得被误当中心格"
    );
}
