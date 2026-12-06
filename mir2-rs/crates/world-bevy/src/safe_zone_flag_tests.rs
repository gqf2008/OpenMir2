//! **卡 `openmir2-safe-zone-flag-writepoint`（C0）**：实体 `Flags.in_safe_zone` 的生产写点判据。
//!
//! 判据编号见卡面 §12.6：K12（落图六路）、K16（换图逐入口）、K15（运行时翻转）。
//! 牙的口径：删掉对应写点 ⇒ 本文件里的同名用例变红；**实现前**在基点上这些用例
//! 旗标恒假、应全红（K14 的「写点为零」证明）。

use crate::entity::{EntitySpawn, MonsterCtorDraws, ACTOR_RACE_MONSTER, ACTOR_RACE_PLAY};
use crate::merchant::{MerchantFlags, MerchantSpawn, MerchantState};
use crate::npc::{NpcSpawn, NpcState};
use crate::world::World;

fn two_maps() -> World {
    World::with_maps(vec![(32, 32), (32, 32)])
}

fn spawn_at(map_id: usize, name: &str) -> EntitySpawn {
    let mut e = EntitySpawn::new(0, name.to_string(), 5, 5);
    e.map_id = map_id;
    e
}

/// 直接 `entities.insert` 用例要给显式 id：`EntitySpawn::new` 的 id=0 连续插两次会按 id 覆盖
/// （`EcsStore::insert` 按 id 落座，id 0 不触发分配），同场对照必须两条不同 id。
fn with_id(mut e: EntitySpawn, id: i32) -> EntitySpawn {
    e.id = id;
    e
}

fn flag(w: &World, id: i32) -> bool {
    w.entities.flags(id).expect("实体必须存在").in_safe_zone
}

// ---------------- K12：落图入口 ----------------

#[test]
fn safe_zone_flag_set_on_insert_by_map_flag() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let safe = w.entities.insert(with_id(spawn_at(1, "safe"), 1));
    let open = w.entities.insert(with_id(spawn_at(0, "open"), 2));
    assert!(flag(&w, safe), "带 SAFE 旗标的地图 ⇒ 落图即真");
    assert!(!flag(&w, open), "不带 SAFE 旗标的地图 ⇒ 假");
}

#[test]
fn safe_zone_flag_set_on_add_entity() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let safe = w.add_entity(spawn_at(1, "safe"));
    let open = w.add_entity(spawn_at(0, "open"));
    assert!(flag(&w, safe), "`World::add_entity` 落图 ⇒ 旗标随图");
    assert!(!flag(&w, open));
}

#[test]
fn safe_zone_flag_set_on_insert_foreign() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let mut foreign = spawn_at(1, "foreign");
    foreign.id = 900;
    let id = w.entities.insert_foreign(foreign);
    assert_eq!(id, 900);
    assert!(
        flag(&w, id),
        "外来 id 插入（镜像/handoff 漏斗）同样派生旗标"
    );
}

#[test]
fn safe_zone_flag_set_on_merchant_insert() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let id = w
        .insert_merchant(MerchantSpawn {
            name: "m".to_string(),
            x: 5,
            y: 5,
            map_id: 1,
            state: MerchantState::new(
                String::new(),
                String::new(),
                0,
                0,
                100,
                false,
                false,
                0,
                MerchantFlags::default(),
                Vec::new(),
                Vec::new(),
                0,
            ),
        })
        .expect("商人入世界");
    assert!(flag(&w, id), "`insert_merchant` 直接 insert 也走同一漏斗");
}

#[test]
fn safe_zone_flag_set_on_npc_insert() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let id = w
        .insert_npc(NpcSpawn {
            name: "n".to_string(),
            x: 5,
            y: 5,
            map_id: 1,
            state: NpcState::default(),
        })
        .expect("NPC 入世界");
    assert!(flag(&w, id), "`insert_npc` 直接 insert 也走同一漏斗");
}

#[test]
fn safe_zone_flag_set_on_monster_precomputed() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let ctor = MonsterCtorDraws {
        run_tick_delta: 0,
        base_search_time: 3000,
        attack_tick_delta: 0,
        walk_tick_delta: 0,
        search_time: 3000,
        meat_quality: 0,
        bo_fear_fire: false,
        zil_kill_count: 0,
    };
    let id = w
        .spawn_monster_precomputed(
            "鸡",
            5,
            5,
            1,
            ACTOR_RACE_MONSTER,
            1,
            0,
            10,
            0,
            0,
            0,
            1,
            1,
            0,
            vec![],
            ctor,
            0,
            false,
        )
        .expect("生成成功");
    assert!(
        flag(&w, id),
        "`spawn_monster_precomputed` 直接 insert 也走同一漏斗"
    );
}

#[test]
fn safe_zone_flag_set_on_enter_map() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    w.open_session("hero");
    let id = w
        .enter_map("hero", spawn_at(1, "hero"), 1)
        .expect("进图应成功");
    assert!(
        flag(&w, id),
        "玩家进图落图（`enter_map_at` 直接 insert）写旗标"
    );
}

#[test]
fn safe_zone_flag_set_on_spawn_clone() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let caster = {
        let mut e = EntitySpawn::new(0, "主人".to_string(), 7, 9);
        e.race = ACTOR_RACE_PLAY;
        e.map_id = 1;
        w.add_entity(e)
    };
    w.tick(); // 让 `Enter` 生效（主人落图）。
    let out = crate::slave::spawn_clone(&mut w, caster, 2).expect("克隆应生成");
    let clone = w.entities.get(out.clone_id).expect("克隆实体存在");
    assert_eq!(clone.map_id, 1);
    assert!(
        clone.in_safe_zone,
        "克隆绕开 `add_entity` 直接 insert ⇒ 仍走同一漏斗"
    );
}

// ---------------- K16：换图入口 ----------------

#[test]
fn safe_zone_flag_follows_map_change_switch_map() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    w.open_session("hero");
    let id = w
        .enter_map("hero", EntitySpawn::new(0, "hero", 5, 4), 0)
        .expect("进图应成功");
    assert!(!flag(&w, id), "前置：非安全图");
    w.switch_map("hero", 1, 5, 5).expect("切到安全图");
    assert!(flag(&w, id), "切图成功支写旗标");
    w.switch_map("hero", 0, 5, 5).expect("切回");
    assert!(!flag(&w, id), "切回非安全图 ⇒ 假");
}

#[test]
fn safe_zone_flag_follows_map_change_switch_map_rollback() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    // 目标图 (7,9) → LowWall（oracle CellValid 失败 ⇒ AddToMap 失败 ⇒ 回滚支）。
    assert!(w.maps[1].set_map_xy_flag(7, 9, false));
    w.open_session("hero");
    let id = w
        .enter_map("hero", EntitySpawn::new(0, "hero", 5, 4), 0)
        .expect("进图应成功");
    assert!(!flag(&w, id));
    let err = w.switch_map("hero", 1, 7, 9).unwrap_err();
    assert_eq!(err, crate::session::SessionError::CellRejected);
    assert_eq!(w.entities.get(id).unwrap().map_id, 0, "回滚旧图");
    assert!(
        !flag(&w, id),
        "回滚支按旧图重同步（删回滚支写点 ⇒ 本断言红）"
    );
}

#[test]
fn safe_zone_flag_follows_map_change_monster_space_move() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let mut m = EntitySpawn::new(0, "m".to_string(), 5, 5);
    m.race = ACTOR_RACE_MONSTER;
    let id = w.add_entity(m);
    assert!(w.enter_world(id), "怪物先落在图 0");
    assert!(!flag(&w, id));
    let moved = crate::space_move::monster_space_move(&mut w, id, 1, 5, 5);
    assert!(moved, "目标格可走 ⇒ 移动成功");
    assert_eq!(w.entities.get(id).unwrap().map_id, 1);
    assert!(
        flag(&w, id),
        "怪物换图同一实现写旗标（facade/段共用 `monster_space_move_impl`）"
    );
}

#[test]
fn safe_zone_flag_follows_map_change_recall_slave() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let caster = {
        let mut e = EntitySpawn::new(0, "主人".to_string(), 10, 10);
        e.ai.dir = crate::magic::DIR_RIGHT;
        e.map_id = 1;
        w.add_entity(e)
    };
    let slave = {
        let mut e = EntitySpawn::new(0, "骷髅".to_string(), 12, 10);
        e.race = ACTOR_RACE_MONSTER;
        e.map_id = 1;
        w.add_entity(e)
    };
    assert!(w.make_slave_adopt(caster, slave, 1, 1, 1));
    let moved = w.recall_slave(caster, crate::magic::DIR_RIGHT, "骷髅", "神兽", "神兽1");
    assert_eq!(moved, Some(slave));
    assert!(flag(&w, slave), "回召支重同步不丢旗标（同图回召）");
}

#[test]
fn safe_zone_flag_follows_map_change_upsert_mirror() {
    let mut w = two_maps();
    w.set_map_safe_area(1, true);
    let spec = |id: i32, map_id: usize| crate::MirrorSpec {
        id,
        name: "m".to_string(),
        map_id,
        x: 5,
        y: 5,
        view_range: 12,
        race: 0,
        race_img: 0,
        appr: 1,
        light: 0,
        name_color: 255,
        cell_type: crate::CellType::Monster,
        dir: 0,
        death: false,
        invisible: false,
        ghost: false,
        fixed_hide_mode: false,
        ob_mode: false,
        master: None,
    };
    assert_eq!(w.upsert_mirror(spec(900, 1)), crate::MirrorUpsert::Inserted);
    assert!(flag(&w, 900), "镜像插入（`insert_foreign` 漏斗）派生旗标");
    assert!(
        w.upsert_mirror(spec(900, 0)).is_ok(),
        "镜像换图到空图应成功"
    );
    assert!(!flag(&w, 900), "镜像换图支同口径同步");
}

// ---------------- K15：运行时翻转 ----------------

#[test]
fn safe_zone_flag_resyncs_live_entities_on_runtime_flip() {
    let mut w = two_maps();
    let on1 = w.entities.insert(with_id(spawn_at(1, "on1"), 1));
    let on0 = w.entities.insert(with_id(spawn_at(0, "on0"), 2));
    assert!(!flag(&w, on1) && !flag(&w, on0), "前置：都还没设 SAFE");
    w.set_map_safe_area(1, true);
    assert!(
        flag(&w, on1),
        "翻转对**已在图**的实体立即生效（删重同步 ⇒ 本断言红）"
    );
    assert!(!flag(&w, on0), "别的图不受影响");
    w.set_map_safe_area(1, false);
    assert!(!flag(&w, on1), "再翻回 ⇒ 立即跟随");
}
