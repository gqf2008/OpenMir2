//! **卡 `openmir2-rungap-event-rm-hit-20261221`（T-244 离线切片）宿主级验收**。
//!
//! 1. **CellType.Event 落格**：通用 `MapEvent`（`add_map_event_at`：ET_DIGOUTZOMBI /
//!    ET_SCULPEICE）与火墙事件在构造时按 oracle `Envir.AddMapEvent` 落 `CellType.Event /
//!    CellObjId=0` 格子对象；到期 `Close()` 走 `DeleteFromMap` 删除该格零号对象。
//! 2. **EventProcessor 20ms 节拍**：200ms world tick 内按 10 个 20ms 子拍执行
//!    `ExecuteInternal` 条件（`now - RunStart > RunTick(500)` 严格 `>`），事件在 20ms 网格
//!    的 520ms 触发（不是 200ms 单拍的 600ms）；`executed_passes` 每 tick +10。
//! 3. **不重入**：`executing` 期间再次进入 `SimMapEvents` 被拒（`skipped_reentrant += 1`，
//!    零事件推进/零拍数推进）；退出后下一 tick 恢复。
//!
//! 通用怪 `RM_HIT` 帧在 base 已由 `monai::attack_target_impl` → `pending_monster_ref_msgs`
//! → 宿主 `drain_monster_ref_msgs` 接线，既有宿主机牙
//! `monster_attack_produces_sm_hit_then_struck_on_production_path` 固定（本卡不重复实现）。

/// **T-244 ①**：`add_map_event_at`/`add_fire_burn_event` 落 `CellType.Event` 格；到期关闭时
/// `DeleteFromMap(id=0)` 摘格（`Envir.GetEvent` 的格门随之关闭）。
#[test]
fn t244_event_cells_land_and_close_via_20ms_event_processor() {
    let mut world = mir2_world_bevy::World::new(64, 64);
    world.clock_ms = 0;
    // 通用 MapEvent（DigOut/Sculture 同入口）：OpenStart=0、Continue=350、RunStart=0、RunTick=500。
    world.add_map_event_at(0, 5, 5, 1, 350);
    assert!(
        world.maps[0].has_event_cell(5, 5),
        "MapEvent ctor Visible ⇒ Envir.AddMapEvent 必须落 CellType.Event 格对象"
    );
    {
        let (cell, ok) = world.maps[0].get_cell_info(5, 5);
        assert!(ok);
        let ev = cell
            .obj_list
            .iter()
            .find(|o| o.cell_type == mir2_world_bevy::map::CellType::Event)
            .expect("格内必须有 Event 对象");
        assert_eq!(ev.cell_obj_id, 0, "MapEvent.Id 恒 0（BUG-REPLICA）");
    }
    // 火墙事件同走 MapEvent ctor（P3-B5 已有落格；本卡补 Close 摘格）。
    world.add_fire_burn_event(999, 0, 8, 8, 5, 350);
    assert!(world.maps[0].has_event_cell(8, 8), "FireBurnEvent 落格");

    // tick1=200ms：20ms 子拍 20..200；RunTick(500) 门未开 ⇒ 两事件均未 Run/未 Close。
    world.tick();
    assert_eq!(world.clock_ms, 200);
    assert_eq!(world.event_processor.executed_passes, 10);
    assert!(world.maps[0].has_event_cell(5, 5));
    assert!(world.maps[0].has_event_cell(8, 8));
    assert!(!world.fire_burn_events[0].closed);

    // tick2=400ms：子拍 220..400；仍 ≤500 ⇒ 未 Run。
    world.tick();
    assert_eq!(world.clock_ms, 400);
    assert_eq!(world.event_processor.executed_passes, 20);
    assert!(world.maps[0].has_event_cell(5, 5));
    assert!(world.maps[0].has_event_cell(8, 8));

    // tick3=600ms：子拍 420..600；首个 >500 的子拍 = 520 ⇒ RunStart=520、Continue(350) 超时
    // ⇒ Closed=true + DeleteFromMap 摘格。
    world.tick();
    assert_eq!(world.clock_ms, 600);
    assert_eq!(world.event_processor.executed_passes, 30);
    assert!(
        !world.maps[0].has_event_cell(5, 5),
        "到期 Close ⇒ DeleteFromMap 删除该格零号 Event 对象"
    );
    assert!(
        !world.maps[0].has_event_cell(8, 8),
        "火墙到期 Close 同样摘格"
    );
    assert!(
        !world.dig_out_event_at(0, 5, 5),
        "关闭的通用事件移出 Events"
    );
    assert_eq!(world.dig_out_events.len(), 0);
    assert!(world.fire_burn_events[0].closed);
    assert!(!world.fire_burn_events[0].visible);
    assert_eq!(
        world.event_processor.closed_event_ticks,
        vec![520, 520],
        "两事件都在 20ms 网格的 520ms 拍关闭（火墙先于通用事件由实现序记录）"
    );
    assert!(!world.event_processor.executing, "批次结束必须释放非重入闸");
}

/// **T-244 ②③**：20ms 节拍触发（`RunStart=520` 而非 200ms 单拍的 600）与 `executing` 期间
/// 不重入（本轮零推进、`skipped_reentrant+1`），退出后恢复。
#[test]
fn t244_event_processor_20ms_cadence_and_non_reentrant_guard() {
    let mut world = mir2_world_bevy::World::new(64, 64);
    world.add_fire_burn_event(999, 0, 10, 10, 5, 60_000);
    world.tick();
    world.tick();
    world.tick();
    assert_eq!(world.clock_ms, 600);
    assert_eq!(
        world.fire_burn_events[0].run_start_ms, 520,
        "20ms 子拍：500 不满足严格 >、520 首次触发（200ms 单拍会得到 600）"
    );
    assert_eq!(world.event_processor.executed_passes, 30);
    assert_eq!(world.event_processor.skipped_reentrant, 0);
    assert!(!world.event_processor.executing);

    // 模拟上一次 ExecuteInternal 尚未结束（executing 仍为 true）时又有 tick 进来：
    // oracle TimerScheduledService 是 `await ExecuteInternal` 串行，不重入。
    world.event_processor.executing = true;
    let passes_before = world.event_processor.executed_passes;
    let run_before = world.fire_burn_events[0].run_start_ms;
    world.tick(); // clock=800
    assert_eq!(
        world.event_processor.executed_passes, passes_before,
        "重入被拒：本轮不得执行任何子拍"
    );
    assert_eq!(world.event_processor.skipped_reentrant, 1);
    assert_eq!(
        world.fire_burn_events[0].run_start_ms, run_before,
        "重入被拒：事件状态不得推进"
    );
    assert!(world.event_processor.executing, "闸仍由未结束的执行持有");

    // 释放闸后下一 tick 恢复：executed_passes +10，闸最终归 false。
    world.event_processor.executing = false;
    world.tick(); // clock=1000
    assert_eq!(world.event_processor.executed_passes, passes_before + 10);
    assert_eq!(world.event_processor.skipped_reentrant, 1);
    assert!(!world.event_processor.executing);
}
