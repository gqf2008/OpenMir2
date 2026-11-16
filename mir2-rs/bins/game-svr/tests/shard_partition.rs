//! **P2-2 构造级判据**（卡 `openmir2-shard-map-partition`）：地图组划分之后，
//! 宿主 World **物理上只有片 0 的注册表前缀**，跨片 `map_id` 由既有 `NoSuchMap` 门拒绝。
//!
//! 这组用例钉的是「拒绝来自结构，不是运行期逐点守卫」：
//! - 布局给出两个不相交组；
//! - 宿主 World 的 `maps.len()` 只到片 0 的前缀；
//! - 片 1 的 `map_id` 进 `enter_map` ⇒ `NoSuchMap`；
//! - 片 0 的 `map_id` 可正常进入（对照组，证明拒绝不是「所有图都进不去」）。

use game_svr::shard::{ShardId, ShardLayout, ShardRuntime};
use mir2_world_bevy::{EntitySpawn, SessionError, World};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_string()).collect()
}

fn spawn(name: &str) -> EntitySpawn {
    EntitySpawn::new(0, name.to_string(), 4, 4)
}

#[test]
fn n2_host_world_holds_only_the_host_map_prefix() {
    let maps = names(&["A", "B", "C", "D"]);
    let layout = ShardLayout::partition(2, &maps, Some("0:A,B;1:*")).expect("合法 N=2 划分");
    assert_eq!(layout.maps_of(ShardId::new(0)), &[0, 1]);
    assert_eq!(layout.maps_of(ShardId::new(1)), &[2, 3], "片 1 = 其余地图");

    // 宿主 World 只拿片 0 的尺寸表（前缀裁切；与 `sim_loop` 的接线同一条路径）。
    let all_sizes = vec![(16, 16), (17, 17), (18, 18), (19, 19)];
    let host_sizes = layout.host_map_sizes(&all_sizes);
    assert_eq!(host_sizes, vec![(16, 16), (17, 17)]);
    let mut world = World::with_maps(host_sizes);
    assert_eq!(world.maps.len(), 2, "宿主 World 只装片 0 的两张图");

    // 片 1 的 map_id 在布局里存在，但宿主 World 没有 ⇒ 既有 `NoSuchMap` 门拒绝。
    // （`enter_map` 要求先 `open_session`；失败路径在 map 校验处返回，不改地图表。）
    for foreign in [2usize, 3] {
        let name = format!("p{foreign}");
        world.open_session(&name);
        let err = world
            .enter_map(&name, spawn(&name), foreign)
            .expect_err("跨片 map_id 必须进不了宿主 World");
        assert!(
            matches!(err, SessionError::NoSuchMap),
            "期望 NoSuchMap（map_id={foreign}），实得 {err:?}"
        );
    }

    // 对照组：片 0 的地图可正常进入。
    world.open_session("hero");
    let ok = world.enter_map("hero", spawn("hero"), 0);
    assert!(ok.is_ok(), "片 0 地图必须可进入：{ok:?}");

    // 前缀地图表上跑一个 tick 不 panic（tick 不依赖全注册表）。
    world.tick();
}

#[test]
fn n2_runtime_guards_reject_cross_shard_routes() {
    let maps = names(&["A", "B", "C"]);
    let layout = ShardLayout::partition(2, &maps, Some("0:A;1:*")).expect("合法 N=2 划分");
    let runtime = ShardRuntime::new(layout);
    assert!(runtime.host_owns(0));
    assert!(!runtime.host_owns(1));
    assert!(runtime.route_allowed(0, 0), "片内连接点放行");
    assert!(!runtime.route_allowed(0, 1), "片 0 → 片 1 的连接点被拒");
    assert!(!runtime.route_allowed(1, 2), "源不在宿主片也不注册");
}

#[test]
fn single_shard_keeps_the_full_map_table() {
    let sizes = vec![(16, 16), (17, 17), (18, 18)];
    let layout = ShardLayout::single(sizes.len());
    assert_eq!(
        layout.host_map_sizes(&sizes),
        sizes,
        "MIR2_SHARDS=1：宿主尺寸表与注册表逐元素相同（零行为变化）"
    );
    let mut world = World::with_maps(layout.host_map_sizes(&sizes));
    assert_eq!(world.maps.len(), 3, "单片不裁切");
    for map_id in 0..3 {
        let name = format!("p{map_id}");
        world.open_session(&name);
        assert!(
            world.enter_map(&name, spawn(&name), map_id).is_ok(),
            "单片下每张图都可进入（map_id={map_id}）"
        );
    }
}

/// **P3-1 牙（follow-up）**：`sim_loop` 的登录进图路径必须在 `world.enter_map_at` **之前**
/// 调用跨片 guard。删掉新增的 guard 臂 ⇒ 生产段里 `guard_cross_shard_enter(` 消失，本用例红。
///
/// 为什么需要这条：`NoSuchMap` 与 `route_allowed` 的断言只钉「World 没有这张图」，
/// 删掉 guard 后世界仍会返回 `NoSuchMap` ⇒ 假绿；这里钉的是「guard 真的接在进图之前」。
#[test]
fn sim_loop_enter_path_calls_cross_shard_guard_before_world_enter() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"))
        .expect("读 lib.rs");
    let prod_end = src.find("mod tests {").expect("`mod tests {` 行");
    let prod = &src[..prod_end];
    let enter = prod
        .find("world.enter_map_at(")
        .expect("登录进图 call（world.enter_map_at）必须存在");

    // **结构判定（不锚偏移量）**：以「跨片条件臂」为锚点，要求它之后最近的 guard 调用与它
    // 相隔 ≤1200B，且整体在 `world.enter_map_at` 之前。
    //   · 锚在条件上 ⇒ 条件被删/被改成 `if false` ⇒ `find` 落空，本用例红；
    //   · 1200B 只作「两者同属一个 match 臂」的宽松上界（注释/缩进多写几行不误红），
    //     不是用固定窗口去猜条件的位置（旧写法 400B 在 2026-11-16 实测 410+B 误红）。
    let cond_anchor = "if !shard_runtime.host_owns(map_id) =>";
    let cond = prod.find(cond_anchor).expect(
        "跨片条件臂 `if !shard_runtime.host_owns(map_id) =>` 必须存在（删掉/改成 if false ⇒ 本条红）",
    );
    let guard_rel = prod[cond..]
        .find("guard_cross_shard_enter(")
        .expect("跨片条件臂内必须调用 `guard_cross_shard_enter`（删掉 guard ⇒ 本条红）");
    let guard = cond + guard_rel;
    assert!(
        guard_rel <= 1200,
        "guard 必须与跨片条件同属一个 match 臂（相隔 {guard_rel}B > 1200B）"
    );
    assert!(
        guard < enter,
        "guard 必须在 world.enter_map_at 之前（guard={guard} enter={enter}）"
    );
    let line_start = prod[..guard].rfind('\n').map_or(0, |i| i + 1);
    assert!(
        !prod[line_start..].trim_start().starts_with("//"),
        "guard 调用不得出现在注释里"
    );
    let post_end = (guard + 400).min(prod.len());
    assert!(
        prod[guard..post_end].contains("glog!"),
        "guard 调用后 ~400B 内必须打印日志（拒绝不可见 ⇒ 红）：{}",
        &prod[guard..post_end]
    );
}

/// **P1 接线牙（follow-up 返工）**：宿主逐条丢弃日志必须走 `shard::log_dropped_map_items`
/// （Merchant 与 Npcs 各一处），调用点不得是注释；直接渲染 `dropped_map_log_line` 视为绕过。
///
/// 红检：把任一调用点换回手写日志/注释掉 ⇒ 命中数不为 2 或注释断言红。
#[test]
fn host_uses_the_dropped_map_sink_helper() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"))
        .expect("读 lib.rs");
    let prod = &src[..src.find("mod tests {").expect("`mod tests {` 行")];
    let hits: Vec<usize> = prod
        .match_indices("shard::log_dropped_map_items(")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(hits.len(), 2, "Merchant 与 Npcs 各一处（实际 {hits:?}）");
    for i in hits {
        let line_start = prod[..i].rfind('\n').map_or(0, |j| j + 1);
        assert!(
            !prod[line_start..].trim_start().starts_with("//"),
            "调用点不得是注释"
        );
    }
    assert!(
        !prod.contains("shard::dropped_map_log_line("),
        "宿主不得绕过 sink helper 直接渲染日志行"
    );
}
