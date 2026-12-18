//! **离线微基准（不是判据）**：`HostInbound` 热路径上各类线性查找的单价。
//!
//! 卡 `openmir2-p1-hostinbound-index`（Phase A 测量证据）。只在 `cfg(test)` 下编译，
//! 默认 `#[ignore]`，并需 `MIR2_HOSTINBOUND_BENCH=1` 二道门。跑法（release）：
//!
//! ```text
//! CARGO_TARGET_DIR=E:/UserTemp/w93-rel cargo test --release -p game-svr --lib \
//!     -- --ignored --nocapture hostinbound_bench
//! ```
//!
//! P1-2 起第 5 节内建**同轮旧基线**（`chat::hear_targets_at_legacy` vs `hear_targets_at`），
//! 单次运行即得 old_ns/new_ns/ratio，不需要回旧树。
//!
//! 用真实类型（`OnlineRegistry`/`DisplayTable`/`World::session`/`chat::hear_targets_at`），
//! 不改生产代码；每个 primitive 在典型规模（online=500/1000/5000、display=500/1000/5000、
//! 实体=1000/5000/8874）下测单次耗时。dense 场景按 500 档的密度 17.7（500 玩家 / 8874 实体）
//! 铺格，`hear_targets` 的收件人数量与真栈同量级。
use super::*;
use std::alloc::{GlobalAlloc, Layout};
use std::collections::HashMap;
use std::hint::black_box;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// 测试构建全局分配器包装：默认 ON=false（一次 Relaxed 读），基准测量时开启计数。
pub struct CountingAlloc;
static ALLOC_COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);

#[inline]
fn count_alloc() {
    if ALLOC_COUNTING.load(Ordering::Relaxed) {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

#[allow(unsafe_code)] // 仅转发到既有 mimalloc 全局分配器（与 lib.rs 现有全局分配器同权限；见模块注释）
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_alloc();
        // SAFETY: 纯转发到进程既有 mimalloc 全局分配器，layout 由调用方保证有效。
        unsafe { mimalloc::MiMalloc.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_alloc();
        // SAFETY: 同上，转发到 mimalloc。
        unsafe { mimalloc::MiMalloc.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: 指针来自同一 mimalloc 分配器，layout 与分配时一致。
        unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_alloc();
        // SAFETY: 指针来自同一分配器；new_size 由调用方保证合法。
        unsafe { mimalloc::MiMalloc.realloc(ptr, layout, new_size) }
    }
}

fn alloc_count_start() {
    ALLOC_COUNT.store(0, Ordering::Relaxed);
    ALLOC_COUNTING.store(true, Ordering::Relaxed);
}

fn alloc_count_stop() -> u64 {
    ALLOC_COUNTING.store(false, Ordering::Relaxed);
    ALLOC_COUNT.load(Ordering::Relaxed)
}

const MAP: i32 = 200;
const SEND_RANGE: i32 = 12;

fn make_online(n: usize) -> Vec<OnlineEntry> {
    (0..n)
        .map(|i| OnlineEntry {
            account: format!("acct{i:06}"),
            chr_name: format!("Char{i:06}"),
            session_id: i as i32,
            gate_idx: (i % 4) as i32,
            socket: 9_000 + i as i32,
            actor_id: 1_000_000 + i as i32,
        })
        .collect()
}

/// ns/op，先预热再计时；`f` 用旋转目标避免常量折叠/分支预测偏置。
fn time_ns<F: FnMut() -> usize>(iters: usize, mut f: F) -> f64 {
    let mut acc = 0usize;
    for _ in 0..(iters / 8).max(1) {
        acc ^= f();
    }
    let t = Instant::now();
    for _ in 0..iters {
        acc ^= f();
    }
    let ns = t.elapsed().as_nanos() as f64 / iters as f64;
    black_box(acc);
    ns
}

fn line(label: &str, ns: f64) {
    println!("{label:<58} {:>10.3} ns/op", ns);
}

/// 网格铺法（与 `host_aoi_bench` 同形）：x 隔一格，y 逐行。
fn grid_xy(i: usize) -> (i32, i32) {
    (1 + 2 * (i as i32 % 99), 1 + (i as i32 / 99))
}

fn actor_find(online: &[OnlineEntry], id: i32) -> usize {
    online
        .iter()
        .find(|e| e.actor_id == id)
        .map_or(0usize, |e| e.actor_id as usize)
}

fn chr_find(online: &[OnlineEntry], name: &str) -> usize {
    online
        .iter()
        .find(|e| e.chr_name == name)
        .map_or(0usize, |e| e.actor_id as usize)
}

#[test]
#[ignore = "测量 harness：需 MIR2_HOSTINBOUND_BENCH=1 + --ignored --nocapture；见卡 `openmir2-p1-hostinbound-index` 的 patch body"]
fn hostinbound_bench_primitives() {
    if std::env::var("MIR2_HOSTINBOUND_BENCH").ok().as_deref() != Some("1") {
        eprintln!("MIR2_HOSTINBOUND_BENCH != 1 不跑测量（这是 harness，不是判据）");
        return;
    }

    println!("== 1) OnlineRegistry: Vec<OnlineEntry> 线性查找（n = 在线数） ==");
    for n in [500usize, 1_000, 5_000] {
        let online = make_online(n);
        // 目标位置轮转 0%,25%,50%,100%，取平均（命中位置越靠后越贵；取「平均/最坏」两列）。
        let mut avg_chr = 0.0;
        let mut avg_act = 0.0;
        let mut worst_chr = 0.0;
        let mut worst_act = 0.0;
        for frac in [0usize, 1, 2, 4] {
            let pos = (n * frac / 4).min(n - 1);
            let name = online[pos].chr_name.clone();
            let id = online[pos].actor_id;
            let c = time_ns(20_000, || chr_find(&online, &name));
            let a = time_ns(20_000, || actor_find(&online, id));
            avg_chr += c / 4.0;
            avg_act += a / 4.0;
            if frac == 4 {
                worst_chr = c;
                worst_act = a;
            }
        }
        line(&format!("n={n:<5} online find by chr_name (avg)"), avg_chr);
        line(
            &format!("n={n:<5} online find by chr_name (worst/miss)"),
            worst_chr,
        );
        line(&format!("n={n:<5} online find by actor_id (avg)"), avg_act);
        line(
            &format!("n={n:<5} online find by actor_id (worst/miss)"),
            worst_act,
        );
        // online_take = position + remove
        let take = time_ns(5_000, || {
            let mut v = crate::OnlineRegistry::from(online.clone());
            let pos = n / 2;
            let nm = v[pos].chr_name.clone();
            online_take(&mut v, &nm).map_or(0, |e| e.actor_id as usize)
        });
        line(
            &format!("n={n:<5} online_take (position+remove, incl. clone)"),
            take,
        );
        // HashMap baseline
        let by_chr: HashMap<String, usize> = online
            .iter()
            .enumerate()
            .map(|(i, e)| (e.chr_name.clone(), i))
            .collect();
        let by_act: HashMap<i32, usize> = online
            .iter()
            .enumerate()
            .map(|(i, e)| (e.actor_id, i))
            .collect();
        let pos = n - 1;
        let name = online[pos].chr_name.clone();
        let id = online[pos].actor_id;
        let hc = time_ns(200_000, || by_chr.get(&name).copied().unwrap_or(0));
        let ha = time_ns(200_000, || by_act.get(&id).copied().unwrap_or(0));
        line(&format!("n={n:<5} HashMap<String,_> get"), hc);
        line(&format!("n={n:<5} HashMap<i32,_> get"), ha);
        println!();
    }

    println!("== 2) 扇出：每个接收者一次 online find（k=收件人数，n=在线数） ==");
    {
        let n = 500usize;
        let online = make_online(n);
        let by_act: HashMap<i32, usize> = online
            .iter()
            .enumerate()
            .map(|(i, e)| (e.actor_id, i))
            .collect();
        for k in [1usize, 5, 17, 50] {
            let targets: Vec<i32> = (0..k).map(|i| online[(i * 719) % n].actor_id).collect();
            let vec_fan = time_ns(20_000, || {
                let mut acc = 0usize;
                for &t in &targets {
                    acc ^= actor_find(&online, t);
                }
                acc
            });
            let map_fan = time_ns(20_000, || {
                let mut acc = 0usize;
                for &t in &targets {
                    acc ^= by_act.get(&t).copied().unwrap_or(0);
                }
                acc
            });
            line(&format!("n={n} k={k:<3} fanout via Vec find"), vec_fan);
            line(&format!("n={n} k={k:<3} fanout via HashMap"), map_fan);
        }
        println!();
    }

    println!("== 3) DisplayTable (actor_id -> display)，m = 展示表规模 ==");
    for m in [500usize, 1_000, 5_000, 8_874] {
        let mut dt = downlink::DisplayTable::new();
        for i in 0..m {
            dt.set(
                1_000_000 + i as i32,
                downlink::ActorDisplay::new(0, 0, 0, 0, 0, 0, format!("d{i}").into_bytes()),
            );
        }
        let last = 1_000_000 + (m - 1) as i32;
        let g = time_ns(20_000, || dt.get(last).map_or(0, |d| d.dir as usize));
        let s = time_ns(20_000, || {
            dt.set(
                last,
                downlink::ActorDisplay::new(1, 2, 3, 4, 5, 6, b"x".to_vec()),
            );
            1
        });
        line(&format!("m={m:<5} DisplayTable::get"), g);
        line(&format!("m={m:<5} DisplayTable::set(覆盖)"), s);
        let rm = time_ns(200, || {
            let mut c = dt.clone();
            c.remove(last);
            c.len()
        });
        line(&format!("m={m:<5} DisplayTable::remove (incl. clone)"), rm);
        println!();
    }

    println!("== 4) SessionRegistry::get (chr_name)，s = 会话数 ==");
    for s in [500usize, 1_000, 5_000] {
        let mut world = mir2_world_bevy::World::new(MAP, MAP);
        let mut names = Vec::with_capacity(s);
        for i in 0..s {
            let name = format!("Sess{i:06}");
            world.open_session(&name);
            names.push(name);
        }
        let last = names.last().unwrap().clone();
        let g = time_ns(20_000, || {
            world.session(&last).map_or(0, |x| x.chr_name.len())
        });
        line(&format!("s={s:<5} World::session (Vec find)"), g);
        println!();
    }

    println!("== 5) hear_targets_at（O(全实体) 扫描），E=实体数，players=玩家数 ==");
    for (e_count, players) in [(1_000usize, 500usize), (5_000, 500), (8_874, 500)] {
        let mut world = mir2_world_bevy::World::new(MAP, MAP);
        let mut ids = Vec::with_capacity(e_count);
        for i in 0..e_count {
            let (x, y) = grid_xy(i);
            let mut e = mir2_world_bevy::EntitySpawn::new((i + 1) as i32, format!("e{i}"), x, y);
            e.race = if i < players { 0 } else { 80 };
            e.view_range = 5;
            ids.push(world.add_entity(e));
        }
        let speaker = ids[0];
        let (sx, sy) = grid_xy(0);
        // **P1-2 同轮基线**：旧路径（`iter_ref`，24 组件 + 完整 EntityRef）与新路径
        // （4 组件轻量视图）在**同一次运行、同一个世界**上测；先断言输出逐元素相等，
        // 再报 old_ns / new_ns / ratio。不要像 P1-1 那样把 before 留在另一次运行里。
        let old_targets =
            game_svr::chat::hear_targets_at_legacy(&world, speaker, 0, sx, sy, SEND_RANGE);
        let new_targets = game_svr::chat::hear_targets_at(&world, speaker, 0, sx, sy, SEND_RANGE);
        assert_eq!(
            new_targets, old_targets,
            "E={e_count}: 新旧收件人必须逐元素相等（集合与顺序）"
        );
        // 覆盖牙：轻量扫描必须逐实体覆盖全部 E —— 否则「new 很快」可能只是静默少扫了一部分。
        assert_eq!(
            world.entities.iter_send_ref_targets().count(),
            e_count,
            "E={e_count}: 轻量收件人扫描必须覆盖全部实体"
        );
        let old_ns = time_ns(300, || {
            game_svr::chat::hear_targets_at_legacy(&world, speaker, 0, sx, sy, SEND_RANGE).len()
        });
        let new_ns = time_ns(300, || {
            game_svr::chat::hear_targets_at(&world, speaker, 0, sx, sy, SEND_RANGE).len()
        });
        let hits = new_targets.len();
        line(
            &format!(
                "E={e_count:<5} players={players:<4} hear_targets_at old/iter_ref ({} 收件人)",
                hits
            ),
            old_ns,
        );
        line(
            &format!("E={e_count:<5} players={players:<4} hear_targets_at new/4-comp"),
            new_ns,
        );
        println!(
            "[hear_targets_at] E={e_count:<5} old_ns={old_ns:>10.3} new_ns={new_ns:>10.3} ratio={:.3}",
            new_ns / old_ns
        );
        // 端到端扇出：hear_targets + k 次 online find（online 有 players 条）
        let online = make_online(players);
        let by_act: HashMap<i32, usize> = online
            .iter()
            .enumerate()
            .map(|(i, e)| (e.actor_id, i))
            .collect();
        // 注意：world 实体 id 与 online actor_id 不是同一套（本 harness 的 online 是合成表），
        // 这里只测「k 次查找」的增量，不追求 id 对应。
        let k = hits;
        let fan_vec = time_ns(300, || {
            let targets = game_svr::chat::hear_targets_at(&world, speaker, 0, sx, sy, SEND_RANGE);
            let mut acc = 0usize;
            for &t in &targets {
                acc ^= actor_find(&online, t);
            }
            acc
        });
        let fan_map = time_ns(300, || {
            let targets = game_svr::chat::hear_targets_at(&world, speaker, 0, sx, sy, SEND_RANGE);
            let mut acc = 0usize;
            for &t in &targets {
                acc ^= by_act.get(&t).copied().unwrap_or(0);
            }
            acc
        });
        line(
            &format!("E={e_count:<5} 端到端 fanout: hear_targets + Vec find ×k"),
            fan_vec,
        );
        line(
            &format!("E={e_count:<5} 端到端 fanout: hear_targets + HashMap ×k"),
            fan_map,
        );
        if k > 0 {
            line(
                &format!("E={e_count:<5} 仅 Vec 查找增量 ((fan_vec-fan_map)/k)"),
                (fan_vec - fan_map) / k as f64,
            );
        }
        println!();
    }
}

/// **A.1（卡 `openmir2-cm-turn-fanout-batch`）**：`CM_TURN`（3010）离线基准，K=0/100/500/1000。
/// 真实 `World`/`OnlineRegistry`/`DisplayTable`/`handle_move_cmd`；每次迭代推进 world 时钟
/// 使 500ms ref-msg 缓存 miss（贴近 1s 探针的实测形态）。打印 K、ns/次、每动作帧数、分配次数、
/// 以及 3010 四子探针（move_handler/targets_scan/fanout/encode）分项 ns/次。
#[test]
#[ignore = "测量 harness：需 MIR2_HOSTINBOUND_BENCH=1 + --ignored --nocapture"]
fn hostinbound_bench_cm_turn() {
    if std::env::var("MIR2_HOSTINBOUND_BENCH").ok().as_deref() != Some("1") {
        eprintln!("MIR2_HOSTINBOUND_BENCH != 1 不跑测量（这是 harness，不是判据）");
        return;
    }
    println!("== A.1) CM_TURN(3010): K=0/100/500/1000（handle_move_cmd 端到端；含 2K 帧入队） ==");
    for k in [0usize, 100, 500, 1000] {
        let mut world = mir2_world_bevy::World::new(MAP, MAP);
        let mut speaker = mir2_world_bevy::EntitySpawn::new(0, "Speaker", 50, 50);
        speaker.race = mir2_world_bevy::ACTOR_RACE_PLAY;
        let speaker_id = world.add_entity(speaker);
        let mut entries: Vec<OnlineEntry> = Vec::with_capacity(k + 1);
        entries.push(OnlineEntry {
            account: "acct_speaker".to_string(),
            chr_name: "Speaker".to_string(),
            session_id: 1,
            gate_idx: 0,
            socket: 9_000,
            actor_id: speaker_id,
        });
        for i in 0..k {
            let dx = (i % 5) as i32 - 2;
            let dy = ((i / 5) % 5) as i32 - 2;
            let mut sp = mir2_world_bevy::EntitySpawn::new(0, format!("Obs{i}"), 50 + dx, 50 + dy);
            sp.race = mir2_world_bevy::ACTOR_RACE_PLAY;
            let id = world.add_entity(sp);
            entries.push(OnlineEntry {
                account: format!("acct{i:06}"),
                chr_name: format!("Obs{i}"),
                session_id: (i + 2) as i32,
                gate_idx: (i % 4) as i32,
                socket: 9_001 + i as i32,
                actor_id: id,
            });
        }
        let online = OnlineRegistry::from(entries);
        let mut displays = downlink::DisplayTable::new();
        displays.set(
            speaker_id,
            downlink::ActorDisplay::new(1, 0, 0x0102_0304, 7, 0, 0, b"Speaker".to_vec()),
        );
        let mut sessions: HashMap<String, SessionGround> = HashMap::new();
        let mut gates: HashMap<u8, mpsc::UnboundedSender<SimToGate>> = HashMap::new();
        let mut rxs = Vec::new();
        for g in 0..4u8 {
            let (tx, rx) = mpsc::unbounded_channel::<SimToGate>();
            gates.insert(g, tx);
            rxs.push(rx);
        }
        let recog = (50i32 & 0xffff) | ((50i32 & 0xffff) << 16);
        let mut run_once = |world: &mut mir2_world_bevy::World, i: usize| -> usize {
            world.clock_ms = world.clock_ms.saturating_add(600);
            let dir = (i % 8) as u8;
            handle_move_cmd(
                mir2_protocol::messages::CM_TURN,
                recog,
                u16::from(dir),
                "Speaker",
                9_000,
                &online,
                &mut sessions,
                world,
                &mut displays,
                &gates,
                None,
            );
            let mut frames = 0usize;
            for rx in &mut rxs {
                while let Ok(m) = rx.try_recv() {
                    match m {
                        SimToGate::SendFrame { .. } => frames += 1,
                        SimToGate::SendFrameBatch { frames: f, targets } => {
                            frames += f.len() * targets.len();
                        }
                        _ => {}
                    }
                }
            }
            frames
        };
        // warmup
        for i in 0..8 {
            black_box(run_once(&mut world, i));
        }
        let iters = if k <= 100 {
            200
        } else if k <= 500 {
            100
        } else {
            60
        };
        crate::tick_profile::set_turn3010_probe_for_test(false);
        let _ = crate::tick_profile::take_turn3010_tick_for_test();
        alloc_count_start();
        crate::set_fanout_batch_test(true); // 测产品批次路径（A.2）
        let ref_calls0 = crate::perf_counters::REFMSG_CALLS.load(Ordering::Relaxed);
        let ref_targets0 = crate::perf_counters::REFMSG_TARGETS.load(Ordering::Relaxed);
        let t = Instant::now();
        let mut frames = 0usize;
        for i in 0..iters {
            frames = frames.wrapping_add(run_once(&mut world, i));
        }
        let elapsed = t.elapsed();
        let allocs = alloc_count_stop();
        black_box(frames);
        let ns_per = elapsed.as_nanos() as f64 / iters as f64;
        let us_per = ns_per / 1000.0;
        let frames_per = frames as f64 / iters as f64;
        let allocs_per = allocs as f64 / iters as f64;
        let ref_calls1 = crate::perf_counters::REFMSG_CALLS.load(Ordering::Relaxed);
        let ref_targets1 = crate::perf_counters::REFMSG_TARGETS.load(Ordering::Relaxed);
        println!(
            "[CM_TURN] K={k:<4} total={us_per:>8.2} µs/次  frames/次={frames_per:>7.1}  allocs/次={allocs_per:>7.1}  REFMSG_CALLS/次={:.1} REFMSG_TARGETS/次={:.1}",
            (ref_calls1 - ref_calls0) as f64 / iters as f64,
            (ref_targets1 - ref_targets0) as f64 / iters as f64
        );
        // 子探针分项（另跑 32 次，开启 3010 子探针；只观测）
        crate::tick_profile::set_turn3010_probe_for_test(true);
        let _ = crate::tick_profile::take_turn3010_tick_for_test();
        let sub_iters = 32usize;
        for i in 0..sub_iters {
            black_box(run_once(&mut world, i));
        }
        let acc = crate::tick_profile::take_turn3010_tick_for_test().unwrap_or([[0, 0]; 4]);
        crate::tick_profile::set_turn3010_probe_for_test(false);
        let mut parts = String::new();
        for (idx, name) in crate::tick_profile::TURN3010_PROBE_NAMES.iter().enumerate() {
            let calls = acc[idx][1].max(1) as f64;
            let us = acc[idx][0] as f64 / 1e3 / calls;
            parts.push_str(&format!(
                " {name}={us:.2}µs/次(n={})",
                acc[idx][1] / sub_iters as u64
            ));
        }
        println!("[CM_TURN] K={k:<4} 子探针:{parts}");
        crate::set_fanout_batch_test(false);
    }
    // A.1 关闭态探针开销：直接量 `turn3010_scope`（关闭 = 一次线程局部 Option 判别）单价。
    crate::tick_profile::set_turn3010_probe_for_test(false);
    let off_ns = time_ns(2_000_000, || {
        let _g = crate::tick_profile::turn3010_scope(crate::tick_profile::TURN3010_MOVE_HANDLER);
        1
    });
    println!(
        "[CM_TURN] probe-off turn3010_scope={off_ns:.2} ns/op（5 处/次 ⇒ 占比相对 K=500 见上）"
    );
}
