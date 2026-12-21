//! **T-166 / T-167（卡 `openmir2-gm-teleport-recall-rest-20261221`）宿主级测试**：
//! `@ff/@f/@集体传送/@传送/@RecallHuman/@ReGotoHuman/@Tingwa/@SuperTingwa/@bb/@天地合一/@dsfsdt546`
//! 经 CM_SAY / admin / 脚本 GMEXECUTE 三条入口真实落地（移动/随机/800 先于移动/656/657/HomeMap/
//! 共享 `recall_target_to_caller`）。

use super::*;
use std::collections::HashMap;
use std::sync::Arc;

type Gates = HashMap<u8, mpsc::UnboundedSender<SimToGate>>;

fn map_registry_tagged(tag: &str, sizes: &[(i16, i16)]) -> mir2_envir::MapRegistry {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!("gs-gmrest-{tag}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(base.join("Map")).unwrap();
    let mut entries = Vec::new();
    for (i, &(w, h)) in sizes.iter().enumerate() {
        let mut bytes = vec![0u8; mir2_envir::HEADER_BYTES];
        bytes[0..2].copy_from_slice(&w.to_le_bytes());
        bytes[2..4].copy_from_slice(&h.to_le_bytes());
        bytes.resize(
            mir2_envir::HEADER_BYTES
                + usize::try_from(w).unwrap()
                    * usize::try_from(h).unwrap()
                    * mir2_envir::CELL_BYTES,
            0,
        );
        let file = i.to_string();
        std::fs::write(base.join("Map").join(format!("{file}.map")), &bytes).unwrap();
        let name = if i == 0 {
            "map".to_string()
        } else {
            format!("map{}", i + 1)
        };
        entries.push(mir2_envir::MapInfoEntry {
            map_name: name,
            map_file_name: file,
            desc: format!("测试地图{i}"),
            server_index: 0,
            flag: mir2_envir::MapInfoFlag::default(),
        });
    }
    let loader = mir2_envir::MapLoader::new(base, "Map", "Envir");
    mir2_envir::MapRegistry::from_entries(loader, entries)
}

fn mob_row(name: &str, race: u8, dc: u16, max_dc: u16, hp: u16) -> mir2_data::models::MonsterInfo {
    mir2_data::models::MonsterInfo {
        name: name.to_string(),
        race,
        level: 10,
        hp,
        dc,
        max_dc,
        ac: 1,
        hit_point: 5,
        speed: 6,
        exp: 10,
        ..mir2_data::models::MonsterInfo::default()
    }
}

fn test_colors() -> MsgColors {
    MsgColors {
        red_f: 255,
        red_b: 56,
        hear_f: 0,
        hear_b: 255,
        whisper_f: 0,
        whisper_b: 0,
        green_f: 219,
        green_b: 255,
        blue_f: 251,
        blue_b: 252,
    }
}

fn online_entry(chr: &str, sock: i32, actor: i32) -> OnlineEntry {
    OnlineEntry {
        account: format!("acct-{chr}"),
        chr_name: chr.to_string(),
        session_id: 1,
        gate_idx: 0,
        socket: sock,
        actor_id: actor,
    }
}

fn ident_of(body: &[u8]) -> u16 {
    u16::from_le_bytes([body[4], body[5]])
}

fn recog_of(body: &[u8]) -> i32 {
    i32::from_le_bytes([body[0], body[1], body[2], body[3]])
}

fn sys_text(body: &[u8]) -> String {
    gbk_decode(&mir2_protocol::edcode::decode(
        &body[mir2_protocol::frame::CommandMessage::SIZE..],
    ))
}

fn texts_for(frames: &[(i32, Vec<u8>)], socket: i32) -> Vec<String> {
    frames
        .iter()
        .filter(|(s, _)| *s == socket)
        .filter_map(|(_, body)| {
            let cm = mir2_protocol::frame::CommandMessage::from_bytes(body)?;
            (cm.ident == mir2_protocol::messages::SM_SYSMESSAGE).then(|| sys_text(body))
        })
        .collect()
}

fn ids_for(frames: &[(i32, Vec<u8>)], socket: i32) -> Vec<u16> {
    frames
        .iter()
        .filter(|(s, _)| *s == socket)
        .map(|(_, body)| ident_of(body))
        .collect()
}

fn hide_recogs(frames: &[(i32, Vec<u8>)], socket: i32) -> Vec<i32> {
    frames
        .iter()
        .filter(|(s, b)| *s == socket && ident_of(b) == mir2_protocol::messages::SM_SPACEMOVE_HIDE)
        .map(|(_, b)| recog_of(b))
        .collect()
}

fn assert_cluster(frames: &[(i32, Vec<u8>)], socket: i32, label: &str) {
    let ids = ids_for(frames, socket);
    let p633 = ids
        .iter()
        .position(|i| *i == mir2_protocol::messages::SM_CLEAROBJECTS)
        .unwrap_or_else(|| panic!("{label}: 缺 633: {ids:?}"));
    let p634 = ids
        .iter()
        .position(|i| *i == mir2_protocol::messages::SM_CHANGEMAP)
        .unwrap_or_else(|| panic!("{label}: 缺 634: {ids:?}"));
    // 观察者可能先收到前一目标移动的广播 801（Ref 路由）⇒ 只认 634 之后的本簇 801。
    let p801 = ids
        .iter()
        .enumerate()
        .skip(p634 + 1)
        .find(|(_, i)| **i == mir2_protocol::messages::SM_SPACEMOVE_SHOW)
        .map(|(p, _)| p)
        .unwrap_or_else(|| panic!("{label}: 缺 801: {ids:?}"));
    assert!(
        p633 < p634 && p634 < p801,
        "{label}: 帧序 633→634→801: {ids:?}"
    );
}

fn show_xy(frames: &[(i32, Vec<u8>)], socket: i32, recog: i32) -> Option<(u16, u16)> {
    frames.iter().find_map(|(s, body)| {
        if *s != socket || ident_of(body) != mir2_protocol::messages::SM_SPACEMOVE_SHOW {
            return None;
        }
        if recog_of(body) != recog {
            return None;
        }
        let cm = mir2_protocol::frame::CommandMessage::from_bytes(body)?;
        Some((cm.param, cm.tag))
    })
}

/// `MapRandomMove(map2, 0)` 在两抽上的独立口径（32×32 全可走 ⇒ 起点可走，无移位环取数）。
fn map_random_xy_32(rng: &mut mir2_shared::rng::RandomNumber) -> (i32, i32) {
    let (w, h) = (32_i32, 32_i32);
    let n_edge = 20_i32;
    let x = rng.random_below(w - n_edge - 1) + n_edge;
    let y = rng.random_below(h - n_edge - 1) + n_edge;
    (x, y)
}

const SEED: i32 = 2026_1221;

struct GmRig {
    gates: Gates,
    rx: mpsc::UnboundedReceiver<SimToGate>,
    world: mir2_world_bevy::World,
    displays: downlink::DisplayTable,
    online: OnlineRegistry,
    sessions: HashMap<String, SessionGround>,
    saves: HashMap<String, SavedHuman>,
    cfg: EnterConfig,
    colors: MsgColors,
    registry: mir2_envir::MapRegistry,
    mon_host: Option<game_svr::mongen::MonGenHost>,
    table: Arc<game_svr::mongen::MonsterTable>,
    guilds: mir2_world_bevy::GuildManager,
    guild_cfg: mir2_world_bevy::GuildConfig,
    item_number: std::sync::atomic::AtomicI32,
    filter_word: std::cell::Cell<bool>,
    mission: std::cell::RefCell<gmcmd::GmMissionState>,
    spirit_mutiny_tick: std::cell::Cell<i64>,
}

impl GmRig {
    fn new(sizes: &[(i16, i16)]) -> Self {
        let (tx, rx) = mpsc::unbounded_channel::<SimToGate>();
        let mut gates = HashMap::new();
        gates.insert(0, tx);
        let mut world = mir2_world_bevy::World::with_maps(
            sizes
                .iter()
                .map(|&(w, h)| (i32::from(w), i32::from(h)))
                .collect(),
        );
        world.rng = mir2_shared::rng::RandomNumber::with_seed(SEED);
        let table = Arc::new(game_svr::mongen::MonsterTable::new(vec![mob_row(
            "mob", 80, 5, 10, 100,
        )]));
        let mut rng = mir2_shared::rng::RandomNumber::with_seed(SEED);
        let mon_host = game_svr::mongen::MonGenHost::start(
            vec![mir2_world_bevy::mongen::MonGenEntry::new(
                "map", 5, 5, "mob", 1, 1, 0, 0,
            )],
            &table,
            false,
            mir2_world_bevy::mongen::MonGenConfig::default(),
            &mut rng,
        );
        let mut cfg = EnterConfig::for_test(crate::strings::parse(b"[String]\n"));
        cfg.mon_gen.table = table.clone();
        let registry = map_registry_tagged("rig", sizes);
        Self {
            gates,
            rx,
            world,
            displays: downlink::DisplayTable::new(),
            online: OnlineRegistry::new(),
            sessions: HashMap::new(),
            saves: HashMap::new(),
            cfg,
            colors: test_colors(),
            registry,
            mon_host: Some(mon_host),
            table,
            guilds: mir2_world_bevy::GuildManager::new(),
            guild_cfg: mir2_world_bevy::GuildConfig::default(),
            item_number: std::sync::atomic::AtomicI32::new(1),
            filter_word: std::cell::Cell::new(true),
            mission: std::cell::RefCell::new(gmcmd::GmMissionState::default()),
            spirit_mutiny_tick: std::cell::Cell::new(0),
        }
    }

    fn add_actor(
        &mut self,
        name: &str,
        map_id: usize,
        x: i32,
        y: i32,
        dir: u8,
        socket: i32,
    ) -> i32 {
        self.world.open_session(name);
        let mut spawn = mir2_world_bevy::EntitySpawn::new(0, name, x, y);
        spawn.race = mir2_world_bevy::ACTOR_RACE_PLAY;
        spawn.ai.dir = dir;
        let id = self.world.enter_map(name, spawn, map_id).expect("进图");
        online_set(&mut self.online, online_entry(name, socket, id));
        self.sessions
            .insert(name.to_string(), crate::tests::test_session_ground(id));
        self.saves.insert(
            name.to_string(),
            SavedHuman {
                account: format!("acct-{name}"),
                record: record::PlayerRecord::default(),
                enter_map: "0".to_string(),
                derived: None,
            },
        );
        self.displays.set(
            id,
            downlink::ActorDisplay::new(dir, 0, 111, 0, 0, 255, enter::gbk(name)),
        );
        id
    }

    fn set_gm(&mut self, name: &str) {
        self.sessions.get_mut(name).unwrap().gm.permission = 10;
    }

    fn drain_rx(&mut self) -> Vec<(i32, Vec<u8>)> {
        let mut out = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                SimToGate::SendFrame { socket, body } => out.push((socket, body)),
                other => panic!("unexpected {other:?}"),
            }
        }
        out
    }

    /// 生产 `CM_SAY` 入口（含 `apply_pending_gm_world_ops` / m 命令落地）。
    fn say(&mut self, chr: &str, line: &str) -> Vec<(i32, Vec<u8>)> {
        let Some(entry) = self.online.find_by_chr(chr).cloned() else {
            panic!("{chr} 不在在线表");
        };
        let party_cfg = mir2_world_bevy::PartyConfig::default();
        let castle_war_states = HashMap::new();
        let mut pending_castle = Vec::new();
        let mut pwd_sessions = HashMap::new();
        let mut reconnect_pending = Vec::new();
        let mut mh = self.mon_host.take();
        let npc_vars = game_svr::npc::NpcVars::default();
        handle_say_event(
            SayEnv {
                world: &mut self.world,
                displays: &mut self.displays,
                online: &self.online,
                ground_sessions: &mut self.sessions,
                saves: &mut self.saves,
                gates: &self.gates,
                enter_cfg: &self.cfg,
                colors: &self.colors,
                guilds: &mut self.guilds,
                guild_cfg: &self.guild_cfg,
                guild_store: None,
                castle_store: None,
                castle_war_states: &castle_war_states,
                pending_gm_castle_broadcasts: &mut pending_castle,
                pwd_sessions: &mut pwd_sessions,
                reconnect_pending: &mut reconnect_pending,
                mon_gen_host: &mut mh,
                item_number: &self.item_number,
                registry: Some(&self.registry),
                party_cfg: &party_cfg,
                gm_filter_word: &self.filter_word,
                gm_mission: &self.mission,
                gm_spirit_mutiny_tick: &self.spirit_mutiny_tick,
                npc_host: None,
                npc_vars: &npc_vars,
            },
            chr,
            entry.socket,
            Some(line),
        );
        self.mon_host = mh;
        self.drain_rx()
    }

    fn drain_map_changes(&mut self) -> Vec<(i32, Vec<u8>)> {
        drain_map_change_at_time(
            &mut self.world,
            &self.online,
            &self.gates,
            &self.displays,
            Some(&self.registry),
            1,
        );
        self.drain_rx()
    }

    fn script_run(&mut self, chr: &str, line: &str) -> gmcmd::GmResult {
        let Some(entry) = self.online.find_by_chr(chr).cloned() else {
            panic!("{chr} 不在在线表");
        };
        let cfg = gmcmd::GmConfig::default();
        let pwd: HashMap<String, game_svr::inbound::PwdSession> = HashMap::new();
        let host = ScriptGmHost::for_event(
            &self.filter_word,
            &self.mission,
            &self.spirit_mutiny_tick,
            &self.saves,
            &self.sessions,
            &self.world,
            chr,
        );
        let env = ScriptGmEnv {
            guilds: &self.guilds,
            maps: Some(&self.registry),
            cfg: &cfg,
            pwd_sessions: &pwd,
            host,
        };
        let old = self.sessions.get(chr).unwrap().gm.permission;
        let mut sess = std::mem::take(&mut self.sessions.get_mut(chr).unwrap().gm);
        sess.permission = 10;
        let r = {
            let bridge = env.bridge(&mut sess, &self.world, chr, entry.actor_id);
            gmcmd::execute(bridge.sess, bridge.cfg, &bridge.world, line)
        };
        sess.permission = old;
        self.sessions.get_mut(chr).unwrap().gm = sess;
        self.script_drain(chr);
        r
    }

    fn script_drain(&mut self, chr: &str) {
        let mut pwd_sessions = HashMap::new();
        let mut reconnect_pending = Vec::new();
        let mut castle_broadcasts = Vec::new();
        let castle_war_states = HashMap::new();
        let npc_vars = game_svr::npc::NpcVars::default();
        command_event_tail_gm_drain(
            &mut self.sessions,
            &mut pwd_sessions,
            &mut self.saves,
            &mut self.world,
            &mut self.displays,
            &self.online,
            &self.gates,
            self.mon_host.as_mut(),
            Some(&self.registry),
            &self.table,
            &castle_war_states,
            &mut self.guilds,
            &self.guild_cfg,
            None,
            None,
            &self.colors,
            &self.cfg,
            chr,
            &mut reconnect_pending,
            &mut castle_broadcasts,
            &self.item_number,
            None,
            &npc_vars,
        );
    }

    fn admin_exec(&mut self, chr: &str, cmd: &str) -> AdminGmReply {
        let mut pwd_sessions: HashMap<String, game_svr::inbound::PwdSession> = HashMap::new();
        let mut reconnect_pending: Vec<ReconnectPending> = Vec::new();
        let mut castle_broadcasts: Vec<String> = Vec::new();
        let npc_vars = game_svr::npc::NpcVars::default();
        execute_admin_gm_command(
            &mut self.sessions,
            &mut pwd_sessions,
            &mut self.saves,
            &mut self.world,
            &mut self.displays,
            &self.online,
            &self.gates,
            &self.filter_word,
            &self.mission,
            &self.spirit_mutiny_tick,
            self.mon_host.as_mut(),
            Some(&self.registry),
            &self.table,
            &HashMap::new(),
            &mut self.guilds,
            &self.guild_cfg,
            None,
            None,
            &self.colors,
            &self.cfg,
            chr,
            cmd,
            &mut reconnect_pending,
            &mut castle_broadcasts,
            &self.item_number,
            None,
            &npc_vars,
        )
    }
}

// ---------------- 1. @ff ----------------

#[test]
fn ff_host_moves_exact_coords_cross_map_without_800_and_green_when_unwalkable() {
    let mut rig = GmRig::new(&[(32, 32), (32, 32)]);
    let gm = rig.add_actor("gm", 0, 5, 5, 2, 901);
    rig.set_gm("gm");
    let frames = rig.say("gm", "@ff map 7 3");
    assert!(frames.is_empty(), "@ff 无 FIRE/无 SysMsg: {frames:?}");
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (0, 7, 3));
    assert_cluster(&post, 901, "@ff 同图");
    assert!(!ids_for(&post, 901).contains(&mir2_protocol::messages::SM_SPACEMOVE_HIDE));
    // 跨图精确落点。
    let frames = rig.say("gm", "@ff map2 4 6");
    assert!(frames.is_empty(), "{frames:?}");
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (1, 4, 6));
    assert_cluster(&post, 901, "@ff 跨图");
    // 不可走 ⇒ 绿字（正文用原字符串 X/Y），不移动。
    let frames = rig.say("gm", "@ff map 40 40");
    assert_eq!(
        texts_for(&frames, 901),
        vec!["无法移动到地图: map X:40 Y:40".to_string()]
    );
    assert_eq!(
        (
            rig.world.entities.get(gm).unwrap().map_id,
            rig.world.entities.get(gm).unwrap().x
        ),
        (1, 4)
    );
    assert!(rig.drain_map_changes().is_empty());
}

// ---------------- 2. @f ----------------

#[test]
fn f_host_emits_800_before_random_move_and_matches_two_draws() {
    let mut rig = GmRig::new(&[(32, 32), (32, 32)]);
    let gm = rig.add_actor("gm", 0, 5, 5, 2, 901);
    let _watcher = rig.add_actor("watcher", 0, 2, 2, 0, 907);
    rig.set_gm("gm");
    let frames = rig.say("gm", "@f map");
    assert!(
        ids_for(&frames, 901)
            .iter()
            .all(|i| *i != mir2_protocol::messages::SM_CLEAROBJECTS),
        "633 只能在 drain_map_change（移动后）"
    );
    let hides_gm = hide_recogs(&frames, 901);
    let hides_w = hide_recogs(&frames, 907);
    assert!(hides_gm.contains(&gm), "自己收到 800: {hides_gm:?}");
    assert!(
        hides_w.contains(&gm),
        "旧位 ±12 观察者收到 800: {hides_w:?}"
    );
    let post = rig.drain_map_changes();
    let mut rng = mir2_shared::rng::RandomNumber::with_seed(SEED);
    let (ex, ey) = map_random_xy_32(&mut rng);
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (0, ex, ey), "两抽与 oracle 公式一致");
    assert_cluster(&post, 901, "@f 801");
    let all: Vec<_> = frames.into_iter().chain(post).collect();
    let ids = ids_for(&all, 901);
    let p800 = ids
        .iter()
        .position(|i| *i == mir2_protocol::messages::SM_SPACEMOVE_HIDE)
        .expect("800");
    let p633 = ids
        .iter()
        .position(|i| *i == mir2_protocol::messages::SM_CLEAROBJECTS)
        .expect("633");
    assert!(p800 < p633, "800 必须早于 633: {ids:?}");
    // 跨图随机：RNG 流继续。
    let frames = rig.say("gm", "@f map2");
    assert!(hide_recogs(&frames, 901).contains(&gm));
    let post = rig.drain_map_changes();
    let mut rng = mir2_shared::rng::RandomNumber::with_seed(SEED);
    let _ = map_random_xy_32(&mut rng);
    let (ex2, ey2) = map_random_xy_32(&mut rng);
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (1, ex2, ey2));
    assert_cluster(&post, 901, "@f 跨图");
}

// ---------------- 3. @集体传送 ----------------

#[test]
fn map_move_human_host_filters_map_range_death_ghost_and_excludes_caller() {
    // 2032×16：中心 (1016,8)，可测 ±1000 闭区间边界（dx=1000 含、dx=1001 不含）。
    let mut rig = GmRig::new(&[(2032, 16), (32, 32)]);
    // 调用者放在源图中心 ±1000 内（|100-1016|=916）⇒ M3「不过滤调用者」必红。
    let gm = rig.add_actor("gm", 0, 100, 8, 0, 901);
    let inside = rig.add_actor("inside", 0, 2016, 8, 0, 902);
    let outside = rig.add_actor("outside", 0, 2017, 8, 0, 903);
    let dead = rig.add_actor("dead", 0, 500, 8, 0, 904);
    let ghost = rig.add_actor("ghost", 0, 600, 8, 0, 905);
    let other = rig.add_actor("other", 1, 5, 5, 0, 906);
    {
        rig.world.entities.get_mut(dead).unwrap().life_cycle.death = true;
        rig.world.entities.get_mut(ghost).unwrap().life_cycle.ghost = true;
    }
    rig.set_gm("gm");
    let frames = rig.say("gm", "@集体传送 map map2");
    assert!(frames.is_empty(), "无 800、无 SysMsg（移动前）: {frames:?}");
    let post = rig.drain_map_changes();
    let mut rng = mir2_shared::rng::RandomNumber::with_seed(SEED);
    let (ex, ey) = map_random_xy_32(&mut rng);
    let e = rig.world.entities.get(inside).unwrap();
    assert_eq!(
        (e.map_id, e.x, e.y),
        (1, ex, ey),
        "inside(dx=1000) 随机落 den"
    );
    assert_eq!(
        {
            let e = rig.world.entities.get(gm).unwrap();
            (e.map_id, e.x, e.y)
        },
        (0, 100, 8),
        "调用者自己不动"
    );
    for (id, name, want) in [
        (outside, "outside", (0usize, 2017, 8)),
        (dead, "dead", (0, 500, 8)),
        (ghost, "ghost", (0, 600, 8)),
        (other, "other", (1, 5, 5)),
    ] {
        let e = rig.world.entities.get(id).unwrap();
        assert_eq!((e.map_id, e.x, e.y), want, "{name} 不得移动");
    }
    assert!(!ids_for(&post, 901).contains(&mir2_protocol::messages::SM_SPACEMOVE_HIDE));
    assert!(!ids_for(&post, 902).contains(&mir2_protocol::messages::SM_SPACEMOVE_HIDE));
    assert_cluster(&post, 902, "@集体传送 inside");
}

// ---------------- 4. @传送 ----------------

#[test]
fn user_move_xy_host_fires_800_then_moves_and_enforces_cooldown() {
    let mut rig = GmRig::new(&[(32, 32)]);
    let gm = rig.add_actor("gm", 0, 5, 5, 2, 901);
    let _watcher = rig.add_actor("watcher", 0, 2, 2, 0, 907);
    rig.set_gm("gm");
    {
        let g = rig.sessions.get_mut("gm").unwrap();
        g.gm.teleport = true;
        g.gm.teleport_tick = 0;
    }
    rig.world.clock_ms = 5_000;
    let frames = rig.say("gm", "@传送 6 7");
    assert!(!ids_for(&frames, 901).contains(&mir2_protocol::messages::SM_CLEAROBJECTS));
    assert!(hide_recogs(&frames, 901).contains(&gm));
    assert!(hide_recogs(&frames, 907).contains(&gm), "旧位观察者收 800");
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (0, 6, 7));
    assert_cluster(&post, 901, "@传送");
    assert_eq!(rig.sessions["gm"].gm.teleport_tick, 5_000);
    let all: Vec<_> = frames.into_iter().chain(post).collect();
    let ids = ids_for(&all, 901);
    let p800 = ids
        .iter()
        .position(|i| *i == mir2_protocol::messages::SM_SPACEMOVE_HIDE)
        .unwrap();
    let p633 = ids
        .iter()
        .position(|i| *i == mir2_protocol::messages::SM_CLEAROBJECTS)
        .unwrap();
    assert!(p800 < p633, "800 先于移动: {ids:?}");
    // 冷却拒：红字、不移动、不出 800。
    let frames = rig.say("gm", "@传送 6 7");
    // 首次成功把 tick 写成 now=5000 ⇒ 同毫秒再用：10 - (0)/1000 = 10 秒。
    assert_eq!(
        texts_for(&frames, 901),
        vec!["10秒之后才可以再使用此功能!!!"]
    );
    assert!(!ids_for(&frames, 901).contains(&mir2_protocol::messages::SM_SPACEMOVE_HIDE));
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.x, e.y), (6, 7));
    // diff == 10001 放行（tick=5000, now=15001）。
    rig.world.clock_ms = 15_001;
    let frames = rig.say("gm", "@传送 7 7");
    assert!(hide_recogs(&frames, 901).contains(&gm));
    let _ = rig.drain_map_changes();
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.x, e.y), (7, 7));
    assert_eq!(rig.sessions["gm"].gm.teleport_tick, 15_001);
}

// ---------------- 5. @RecallHuman ----------------

#[test]
fn recall_human_host_moves_with_old_pos_800_and_offline_ghost_silent() {
    let mut rig = GmRig::new(&[(32, 32)]);
    let gm = rig.add_actor("gm", 0, 10, 10, 2, 901); // front (11,10)
    let target = rig.add_actor("target", 0, 15, 10, 6, 904);
    let _old_watcher = rig.add_actor("old_watcher", 0, 25, 15, 0, 907);
    let ghost = rig.add_actor("ghost", 0, 20, 20, 0, 908);
    rig.world.entities.get_mut(ghost).unwrap().life_cycle.ghost = true;
    rig.set_gm("gm");
    let frames = rig.say("gm", "@RecallHuman target");
    assert!(
        !ids_for(&frames, 904).contains(&mir2_protocol::messages::SM_CLEAROBJECTS),
        "633 在 drain 之后"
    );
    assert!(
        hide_recogs(&frames, 907).contains(&target),
        "old_watcher 收目标旧位 800: {:?}",
        hide_recogs(&frames, 907)
    );
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(target).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (0, 11, 10), "落到调用者正面");
    assert_cluster(&post, 904, "@RecallHuman target");
    assert_eq!(show_xy(&post, 904, target), Some((11, 10)));
    assert_eq!(show_xy(&post, 901, 0), None);
    // 离线静默、ghost 静默：零帧、不动。
    let frames = rig.say("gm", "@RecallHuman nobody");
    assert!(frames.is_empty(), "离线静默: {frames:?}");
    let before = {
        let e = rig.world.entities.get(ghost).unwrap();
        (e.x, e.y)
    };
    let frames = rig.say("gm", "@RecallHuman ghost");
    assert!(frames.is_empty(), "ghost 静默: {frames:?}");
    assert_eq!(
        (
            rig.world.entities.get(ghost).unwrap().x,
            rig.world.entities.get(ghost).unwrap().y
        ),
        before
    );
    assert!(rig.drain_map_changes().is_empty());
    // self 可召：front (11,10) 被 target 占 ⇒ i=1 扫描取 (10,9)。
    let frames = rig.say("gm", "@RecallHuman gm");
    assert!(!frames.is_empty());
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.x, e.y), (10, 9), "self 重扫取 (10,9)");
    assert_cluster(&post, 901, "@RecallHuman self");
}

// ---------------- 6. @ReGotoHuman ----------------

#[test]
fn regoto_human_host_moves_caller_to_target_map_coords_without_800() {
    let mut rig = GmRig::new(&[(32, 32), (32, 32)]);
    let gm = rig.add_actor("gm", 0, 5, 5, 2, 901);
    let target = rig.add_actor("target", 1, 7, 8, 6, 904);
    let ghost = rig.add_actor("ghost", 1, 9, 9, 0, 908);
    rig.world.entities.get_mut(ghost).unwrap().life_cycle.ghost = true;
    rig.set_gm("gm");
    let frames = rig.say("gm", "@ReGotoHuman target");
    assert!(!ids_for(&frames, 901).contains(&mir2_protocol::messages::SM_SPACEMOVE_HIDE));
    assert!(!ids_for(&frames, 901).contains(&mir2_protocol::messages::SM_CLEAROBJECTS));
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (1, 7, 8), "调用者到目标图/坐标");
    assert_cluster(&post, 901, "@ReGotoHuman");
    assert!(!ids_for(&post, 901).contains(&mir2_protocol::messages::SM_SPACEMOVE_HIDE));
    let t = rig.world.entities.get(target).unwrap();
    assert_eq!((t.map_id, t.x, t.y), (1, 7, 8), "目标不动");
    // 离线 / ghost 红字，不移动。
    let frames = rig.say("gm", "@ReGotoHuman nobody");
    assert_eq!(
        texts_for(&frames, 901),
        vec!["nobody 现在不在线，或在其它服务器上!!!".to_string()]
    );
    let frames = rig.say("gm", "@ReGotoHuman ghost");
    assert_eq!(
        texts_for(&frames, 901),
        vec!["ghost 现在不在线，或在其它服务器上!!!".to_string()]
    );
    assert_eq!(rig.world.entities.get(gm).unwrap().x, 7);
}

// ---------------- 7. @Tingwa ----------------

#[test]
fn ting_host_moves_target_to_own_home_map_and_unregistered_home_is_noop() {
    let mut rig = GmRig::new(&[(32, 32), (32, 32)]);
    let gm = rig.add_actor("gm", 0, 10, 10, 2, 901);
    let target = rig.add_actor("target", 0, 5, 5, 0, 904);
    let nohome = rig.add_actor("nohome", 0, 6, 6, 0, 905);
    let badhome = rig.add_actor("badhome", 0, 7, 7, 0, 906);
    rig.sessions.get_mut("target").unwrap().home.home_map = "map2".to_string();
    rig.sessions.get_mut("badhome").unwrap().home.home_map = "nope".to_string();
    rig.set_gm("gm");
    let frames = rig.say("gm", "@Tingwa target");
    assert!(
        !frames
            .iter()
            .any(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_SPACEMOVE_HIDE),
        "无 FIRE: {frames:?}"
    );
    let post = rig.drain_map_changes();
    let mut rng = mir2_shared::rng::RandomNumber::with_seed(SEED);
    let (ex, ey) = map_random_xy_32(&mut rng);
    let e = rig.world.entities.get(target).unwrap();
    assert_eq!(
        (e.map_id, e.x, e.y),
        (1, ex, ey),
        "目标落自己的 HomeMap 随机点"
    );
    assert_cluster(&post, 904, "@Tingwa");
    // Home 空/未注册 ⇒ 0 抽不动、无帧（不消耗 RNG）。
    let rng_before = format!("{:?}", rig.world.rng);
    let frames = rig.say("gm", "@Tingwa nohome");
    assert!(frames.is_empty(), "{frames:?}");
    assert_eq!(rig.world.entities.get(nohome).unwrap().x, 6);
    let frames = rig.say("gm", "@Tingwa badhome");
    assert!(frames.is_empty(), "{frames:?}");
    assert_eq!(rig.world.entities.get(badhome).unwrap().x, 7);
    assert_eq!(
        format!("{:?}", rig.world.rng),
        rng_before,
        "未注册 HomeMap 0 抽"
    );
    assert!(rig.drain_map_changes().is_empty());
    // 目标==调用者：gm 自己 home=map2。
    rig.sessions.get_mut("gm").unwrap().home.home_map = "map2".to_string();
    let _ = rig.say("gm", "@Tingwa gm");
    let _ = rig.drain_map_changes();
    assert_eq!(rig.world.entities.get(gm).unwrap().map_id, 1);
}

// ---------------- 8. @SuperTingwa ----------------

#[test]
fn super_ting_host_clamps_range_uses_each_home_map_and_online_order() {
    let mut rig = GmRig::new(&[(32, 32), (32, 32)]);
    // 调用者也在 target 的 ±10 内（dx=6, dy=6）且有自己的 home ⇒「包含 caller」变异必红。
    let gm = rig.add_actor("gm", 0, 10, 10, 0, 901);
    let target = rig.add_actor("target", 0, 16, 16, 0, 902);
    let near_in = rig.add_actor("near_in", 0, 26, 16, 0, 903); // dx=10 含
    let near_out = rig.add_actor("near_out", 0, 27, 16, 0, 904); // dx=11 不含
    let dead = rig.add_actor("dead", 0, 17, 16, 0, 905);
    let ghost = rig.add_actor("ghost", 0, 18, 16, 0, 906);
    rig.world.entities.get_mut(dead).unwrap().life_cycle.death = true;
    rig.world.entities.get_mut(ghost).unwrap().life_cycle.ghost = true;
    rig.sessions.get_mut("target").unwrap().home.home_map = "map2".to_string();
    rig.sessions.get_mut("near_in").unwrap().home.home_map = "map".to_string();
    rig.sessions.get_mut("gm").unwrap().home.home_map = "map2".to_string();
    rig.set_gm("gm");
    // `range=5` ⇒ clamp 10；movers 按 online 序：target → near_in（各自 HomeMap）。
    let frames = rig.say("gm", "@SuperTingwa target 5");
    let _ = rig.drain_map_changes();
    let mut rng = mir2_shared::rng::RandomNumber::with_seed(SEED);
    let (tx, ty) = map_random_xy_32(&mut rng);
    let (nx, ny) = map_random_xy_32(&mut rng);
    assert_eq!(
        {
            let e = rig.world.entities.get(target).unwrap();
            (e.map_id, e.x, e.y)
        },
        (1, tx, ty),
        "target 落自己 HomeMap(map2)"
    );
    assert_eq!(
        {
            let e = rig.world.entities.get(near_in).unwrap();
            (e.map_id, e.x, e.y)
        },
        (0, nx, ny),
        "near_in(dx=10) 落自己 HomeMap(map)"
    );
    for (id, name, want) in [
        (gm, "gm", (0, 10, 10)),
        (near_out, "near_out", (0, 27, 16)),
        (dead, "dead", (0, 17, 16)),
        (ghost, "ghost", (0, 18, 16)),
    ] {
        let e = rig.world.entities.get(id).unwrap();
        assert_eq!((e.map_id, e.x, e.y), want, "{name} 不动");
    }
    assert!(!frames
        .iter()
        .any(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_SPACEMOVE_HIDE));
    // range=12：dx=12 边界含。
    let mut rig2 = GmRig::new(&[(32, 32), (32, 32)]);
    let gm2 = rig2.add_actor("gm", 0, 1, 1, 0, 901);
    let t2 = rig2.add_actor("target", 0, 16, 16, 0, 902);
    let b12 = rig2.add_actor("b12", 0, 28, 16, 0, 903); // dx=12
    let b13 = rig2.add_actor("b13", 0, 29, 16, 0, 904); // dx=13
    rig2.sessions.get_mut("target").unwrap().home.home_map = "map2".to_string();
    rig2.sessions.get_mut("b12").unwrap().home.home_map = "map".to_string();
    rig2.set_gm("gm");
    let _ = rig2.say("gm", "@SuperTingwa target 12");
    let _ = rig2.drain_map_changes();
    assert_eq!(rig2.world.entities.get(t2).unwrap().map_id, 1);
    assert_eq!(rig2.world.entities.get(b12).unwrap().map_id, 0);
    let mut r = mir2_shared::rng::RandomNumber::with_seed(SEED);
    let _ = map_random_xy_32(&mut r);
    let (ex, ey) = map_random_xy_32(&mut r);
    assert_eq!(
        (
            rig2.world.entities.get(b12).unwrap().x,
            rig2.world.entities.get(b12).unwrap().y
        ),
        (ex, ey)
    );
    assert_eq!(
        (
            rig2.world.entities.get(b13).unwrap().x,
            rig2.world.entities.get(b13).unwrap().y
        ),
        (29, 16)
    );
    let _ = (gm2, b13);
}

// ---------------- 9. @bb ----------------

#[test]
fn bb_host_spawns_slaves_at_front_sets_fields_emit_656_and_respects_cap() {
    let mut rig = GmRig::new(&[(32, 32)]);
    let gm = rig.add_actor("gm", 0, 10, 10, 2, 901); // front (11,10)
    rig.set_gm("gm");
    rig.world.clock_ms = 7_777;
    let frames = rig.say("gm", "@bb mob 3 2");
    assert!(texts_for(&frames, 901).is_empty(), "零 SysMsg: {frames:?}");
    let slave_ids = rig.world.entities.get(gm).unwrap().slave_list.clone();
    assert_eq!(slave_ids.len(), 3, "SlaveList 顺序 3 只");
    let colors: std::collections::HashMap<i32, u16> = frames
        .iter()
        .filter(|(s, b)| *s == 901 && ident_of(b) == mir2_protocol::messages::SM_CHANGENAMECOLOR)
        .map(|(_, b)| {
            let cm = mir2_protocol::frame::CommandMessage::from_bytes(b).unwrap();
            (cm.recog, cm.param)
        })
        .collect();
    let slave_color_2 = u16::from(rig.cfg.pet_cfg.slave_color[2]);
    assert_eq!(colors.len(), 3, "每只 656: {frames:?}");
    for id in &slave_ids {
        assert_eq!(
            colors.get(id),
            Some(&slave_color_2),
            "656 recog/color=SlaveColor[level]"
        );
        let e = rig.world.entities.get(*id).unwrap();
        assert_eq!(e.name, "mob");
        assert_eq!((e.x, e.y), (11, 10), "caller front");
        assert_eq!(e.master, Some(gm));
        assert_eq!(e.slave_exp_level, 2);
        assert!(!e.is_slave, "oracle 注释掉 IsSlave");
        assert_eq!(e.master_royalty_tick, 0, "oracle 注释掉 MasterRoyaltyTick");
        assert_eq!(e.hp, 100, "不补血（保持 spawn HP）");
        assert_eq!(
            e.max_hp, 130,
            "RecalcAbilitys：Abil.MaxHP + min(60*level, round(0.15*MaxHP)*level)"
        );
    }
    // AutoChangeColor=1；FixColor 被 auto 屏蔽。
    let _frames = rig.say("gm", "@bb mob 1 2 0 1 5");
    let auto_id = *rig
        .world
        .entities
        .get(gm)
        .unwrap()
        .slave_list
        .last()
        .unwrap();
    {
        let e = rig.world.entities.get(auto_id).unwrap();
        assert!(e.auto_change_color);
        assert_eq!(e.auto_change_color_tick, 7_777);
        assert!(!e.fix_color, "auto==1 ⇒ else if 分支不进");
    }
    // FixColor=3 ⇒ FixColorIdx=2、Auto=false。
    let _frames = rig.say("gm", "@bb mob 1 2 0 0 3");
    let fix_id = *rig
        .world
        .entities
        .get(gm)
        .unwrap()
        .slave_list
        .last()
        .unwrap();
    {
        let e = rig.world.entities.get(fix_id).unwrap();
        assert!(!e.auto_change_color);
        assert!(e.fix_color);
        assert_eq!(e.fix_color_idx, 2);
    }
    // count<=0→1；level>=10→0。
    let _frames = rig.say("gm", "@bb mob 0 10 0 0 0");
    let clamp_id = *rig
        .world
        .entities
        .get(gm)
        .unwrap()
        .slave_list
        .last()
        .unwrap();
    {
        let e = rig.world.entities.get(clamp_id).unwrap();
        assert_eq!(e.slave_exp_level, 0);
        assert_eq!(e.max_hp, 100, "level 0 recalc");
    }
    // 未知怪：RegenMonsterByName == null ⇒ 跳过、零帧零字。
    let before = rig.world.entities.len();
    let frames = rig.say("gm", "@bb unknown 2");
    assert!(frames.is_empty(), "{frames:?}");
    assert_eq!(rig.world.entities.len(), before);
    assert_eq!(rig.world.entities.get(gm).unwrap().slave_list.len(), 6);
    // SlaveList.Count >= 20 ⇒ break：从 6 只起再招 25 ⇒ 只到 20。
    let frames = rig.say("gm", "@bb mob 25 1");
    assert_eq!(
        rig.world.entities.get(gm).unwrap().slave_list.len(),
        20,
        "cap 20"
    );
    assert_eq!(
        frames
            .iter()
            .filter(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_CHANGENAMECOLOR)
            .count(),
        14,
        "6+14=20"
    );
}

// ---------------- 10. @天地合一 ----------------

#[test]
fn group_recall_host_moves_members_in_order_and_rescans_from_moving_caller() {
    let mut rig = GmRig::new(&[(32, 32)]);
    let gm = rig.add_actor("gm", 0, 10, 10, 2, 901); // front (11,10)
    let bob = rig.add_actor("bob", 0, 15, 15, 0, 902);
    let carol = rig.add_actor("carol", 0, 16, 16, 0, 903);
    {
        let e = rig.world.entities.get_mut(gm).unwrap();
        e.group.group_owner = gm;
        e.group.group_members = vec![gm, bob, carol];
    }
    for id in [gm, bob, carol] {
        rig.world
            .entities
            .get_mut(id)
            .unwrap()
            .group
            .allow_group_re_call = true;
    }
    rig.set_gm("gm");
    let frames = rig.say("gm", "@天地合一");
    assert!(
        texts_for(&frames, 901).is_empty(),
        "允许支无红字: {frames:?}"
    );
    let post = rig.drain_map_changes();
    // gm 先被召到自己正面 (11,10)；bob 随后落新正面 (12,10)；carol 重扫取 (11,9)。
    assert_eq!(
        {
            let e = rig.world.entities.get(gm).unwrap();
            (e.x, e.y)
        },
        (11, 10),
        "GroupMembers 含团长自己 ⇒ self RecallHuman 合法"
    );
    assert_eq!(
        {
            let e = rig.world.entities.get(bob).unwrap();
            (e.x, e.y)
        },
        (12, 10),
        "bob 落 gm 新正面"
    );
    assert_eq!(
        {
            let e = rig.world.entities.get(carol).unwrap();
            (e.x, e.y)
        },
        (11, 9),
        "carol 重扫：front 被 bob 占 ⇒ (11,9)"
    );
    for (socket, id, xy) in [
        (901, gm, (11, 10)),
        (902, bob, (12, 10)),
        (903, carol, (11, 9)),
    ] {
        assert_cluster(&post, socket, "@天地合一");
        assert_eq!(show_xy(&post, socket, id), Some(xy));
    }
    let h = hide_recogs(&frames, 901);
    assert!(
        h.contains(&gm) && h.contains(&bob) && h.contains(&carol),
        "800 三个目标: {h:?}"
    );
    // 拒绝支：bob 不允许 ⇒ 红字、bob 不动；调用者自身仍移动。
    let mut rig2 = GmRig::new(&[(32, 32)]);
    let g2 = rig2.add_actor("gm", 0, 10, 10, 2, 901);
    let b2 = rig2.add_actor("bob", 0, 15, 15, 0, 902);
    {
        let e = rig2.world.entities.get_mut(g2).unwrap();
        e.group.group_owner = g2;
        e.group.group_members = vec![g2, b2];
        e.group.allow_group_re_call = true;
    }
    rig2.world
        .entities
        .get_mut(b2)
        .unwrap()
        .group
        .allow_group_re_call = false;
    rig2.set_gm("gm");
    let frames = rig2.say("gm", "@天地合一");
    assert_eq!(
        texts_for(&frames, 901),
        vec!["bob 不允许天地合一!!!".to_string()]
    );
    let _ = rig2.drain_map_changes();
    assert_eq!(
        (
            rig2.world.entities.get(b2).unwrap().x,
            rig2.world.entities.get(b2).unwrap().y
        ),
        (15, 15)
    );
    assert_eq!(
        (
            rig2.world.entities.get(g2).unwrap().x,
            rig2.world.entities.get(g2).unwrap().y
        ),
        (11, 10)
    );
}

// ---------------- 11. @dsfsdt546 ----------------

#[test]
fn dear_recall_host_snapshot_true_false_missing_and_cooldown() {
    let mut rig = GmRig::new(&[(32, 32)]);
    let gm = rig.add_actor("gm", 0, 10, 10, 2, 901); // front (11,10)
    let spouse = rig.add_actor("spouse", 0, 15, 15, 0, 902);
    rig.world.entities.pvp_state_mut(gm).unwrap().dear_human = Some(spouse);
    {
        let g = rig.sessions.get_mut("gm").unwrap();
        g.gm.dear_name = "spouse".to_string();
        g.gm.dear_recall_tick = 0;
    }
    rig.set_gm("gm");
    rig.world.clock_ms = 50_000;
    // spouse CanDearRecall=false ⇒ 红字，spouse 不动，tick 写。
    rig.sessions.get_mut("spouse").unwrap().gm.can_dear_recall = false;
    let frames = rig.say("gm", "@dsfsdt546");
    assert_eq!(
        texts_for(&frames, 901),
        vec!["spouse 不允许传送!!!".to_string()]
    );
    assert_eq!(rig.sessions["gm"].gm.dear_recall_tick, 50_000);
    assert_eq!(rig.world.entities.get(spouse).unwrap().x, 15);
    // 冷却拒。
    rig.sessions.get_mut("spouse").unwrap().gm.can_dear_recall = true;
    let frames = rig.say("gm", "@dsfsdt546");
    assert_eq!(
        texts_for(&frames, 901),
        vec!["稍等会才能再次使用此功能!!!".to_string()]
    );
    assert_eq!(rig.world.entities.get(spouse).unwrap().x, 15);
    // diff == 10000 ⇒ 放行，走共享 RecallHuman（800 旧位 → 633/634/801）。
    rig.world.clock_ms = 60_000;
    let frames = rig.say("gm", "@dsfsdt546");
    assert!(texts_for(&frames, 901).is_empty(), "{frames:?}");
    assert!(
        hide_recogs(&frames, 902).contains(&spouse),
        "目标旧位 800（含自己）"
    );
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(spouse).unwrap();
    assert_eq!((e.x, e.y), (11, 10), "配偶到调用者正面");
    assert_cluster(&post, 902, "@dsfsdt546");
    assert_eq!(rig.sessions["gm"].gm.dear_recall_tick, 60_000);
    // stale DearHuman（会话缺失）⇒ 静默，tick 仍写。
    rig.sessions.remove("spouse");
    rig.world.clock_ms = 70_000;
    let frames = rig.say("gm", "@dsfsdt546");
    assert!(frames.is_empty(), "缺会话静默: {frames:?}");
    assert_eq!(rig.sessions["gm"].gm.dear_recall_tick, 70_000);
    assert_eq!(rig.world.entities.get(spouse).unwrap().x, 11);
}

// ---------------- 12. 脚本 / admin / @Login 收口 ----------------

#[test]
fn script_bridge_runs_world_ops_recall_and_bb_spawn() {
    let mut rig = GmRig::new(&[(32, 32), (32, 32)]);
    let hero = rig.add_actor("hero", 0, 5, 5, 2, 901); // front (6,5)
    let pupil = rig.add_actor("pupil", 0, 8, 8, 0, 902);
    // 脚本 @ff：命令体装 pending，script_drain → apply_pending_gm_world_ops 真落地。
    let r = rig.script_run("hero", "@ff map 7 3");
    assert!(r.msgs.is_empty(), "{r:?}");
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(hero).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (0, 7, 3), "脚本 @ff 落地");
    assert_cluster(&post, 901, "脚本 @ff");
    // 脚本 @RecallHuman：共享 helper 把 pupil 召到 hero 新正面 (8,3)。
    let r = rig.script_run("hero", "@RecallHuman pupil");
    assert!(r.msgs.is_empty(), "{r:?}");
    let post = rig.drain_map_changes();
    let p = rig.world.entities.get(pupil).unwrap();
    assert_eq!((p.map_id, p.x, p.y), (0, 8, 3), "脚本 @RecallHuman 落地");
    assert_cluster(&post, 902, "脚本 @RecallHuman");
    // 脚本 @bb：m_host=true ⇒ pending_spawn，drain 真刷宝宝 + 656。
    let r = rig.script_run("hero", "@bb mob 1 2");
    assert!(r.msgs.is_empty(), "{r:?}");
    let frames = rig.drain_rx();
    let slaves = rig.world.entities.get(hero).unwrap().slave_list.clone();
    assert_eq!(slaves.len(), 1, "脚本 @bb 真刷 1 只");
    let mob = rig.world.entities.get(slaves[0]).unwrap();
    assert_eq!((mob.x, mob.y), (8, 3), "脚本 @bb 落 hero front");
    assert_eq!(mob.master, Some(hero));
    assert!(frames
        .iter()
        .any(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_CHANGENAMECOLOR));
}

#[test]
fn admin_path_runs_recall_bb_and_move_through_shared_wiring() {
    let mut rig = GmRig::new(&[(32, 32), (32, 32)]);
    let hero = rig.add_actor("hero", 0, 5, 5, 2, 901); // front (6,5)
    let pupil = rig.add_actor("pupil", 0, 8, 8, 0, 902);
    // admin 抬权只对该次调用；结束后会话权限还原 0。
    rig.sessions.get_mut("hero").unwrap().gm.permission = 0;
    let reply = rig.admin_exec("hero", "@RecallHuman pupil");
    assert!(reply.ok, "{reply:?}");
    let _ = rig.drain_map_changes();
    let p = rig.world.entities.get(pupil).unwrap();
    assert_eq!((p.x, p.y), (6, 5), "admin @RecallHuman 落地");
    assert_eq!(rig.sessions["hero"].gm.permission, 0, "admin 不写回权限");
    // admin @bb。
    rig.world.clock_ms = 12_345;
    let reply = rig.admin_exec("hero", "@bb mob 1 3");
    assert!(reply.ok, "{reply:?}");
    let frames = rig.drain_rx();
    let slaves = rig.world.entities.get(hero).unwrap().slave_list.clone();
    assert_eq!(slaves.len(), 1, "admin @bb 真刷 1 只");
    let mob = rig.world.entities.get(slaves[0]).unwrap();
    assert_eq!((mob.x, mob.y), (6, 5));
    assert_eq!(mob.master, Some(hero));
    assert_eq!(mob.slave_exp_level, 3);
    assert!(frames
        .iter()
        .any(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_CHANGENAMECOLOR));
    assert_eq!(rig.sessions["hero"].gm.permission, 0);
    // admin @ff 跨图。
    let reply = rig.admin_exec("hero", "@ff map2 9 9");
    assert!(reply.ok, "{reply:?}");
    let _ = rig.drain_map_changes();
    let e = rig.world.entities.get(hero).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (1, 9, 9), "admin @ff 落地");
    assert_eq!(rig.sessions["hero"].gm.permission, 0);
}

#[test]
fn script_bridge_live_dear_can_recall_view_updates_on_toggle() {
    use mir2_script::engine::ScriptPlayer;
    let mut rig = GmRig::new(&[(32, 32)]);
    let _hero = rig.add_actor("hero", 0, 5, 5, 2, 901);
    let spouse = rig.add_actor("spouse", 0, 6, 6, 0, 902);
    // `for_event` 快照：spouse 默认 false。
    let host = ScriptGmHost::for_event(
        &rig.filter_word,
        &rig.mission,
        &rig.spirit_mutiny_tick,
        &rig.saves,
        &rig.sessions,
        &rig.world,
        "spouse",
    );
    assert_eq!(
        host.dear_can_recall
            .as_ref()
            .unwrap()
            .borrow()
            .get("spouse"),
        Some(&false)
    );
    // 生产跳线 `NpcPlayer::process_user_line_msg`：执行 `@dfsgf567` 后把活值写回共享视图。
    let can = std::cell::RefCell::new(std::collections::HashMap::from([(
        "spouse".to_string(),
        false,
    )]));
    let guilds = mir2_world_bevy::GuildManager::new();
    let world = gmcmd::GmWorld::new(&guilds)
        .with_speaker("spouse")
        .with_dear_can_recall(&can);
    let cfg = gmcmd::GmConfig::default();
    let mut sess = gmcmd::GmSession {
        permission: 10,
        ..gmcmd::GmSession::default()
    };
    let mut rng = |_: i32| 0;
    {
        let mut player = game_svr::npc::NpcPlayer::empty(&mut rng);
        player.chr_name = "spouse".to_string();
        player.gm = Some(game_svr::npc::NpcGm {
            sess: &mut sess,
            cfg: &cfg,
            world,
            pwd_busy: false,
        });
        player.process_user_line_msg("@dfsgf567");
    }
    assert!(sess.can_dear_recall, "@dfsgf567 翻转会话位");
    assert_eq!(
        can.borrow().get("spouse"),
        Some(&true),
        "process_user_line_msg 执行后写回共享视图（同脚本后续 @dsfsdt546 读活值）"
    );
    let _ = spouse;
}

#[test]
fn login_and_npc_wiring_structural_assertions() {
    let src = include_str!("lib.rs");
    assert!(src.contains("fn gm_dear_can_recall_snapshot("));
    assert!(src.contains("fn apply_pending_gm_world_ops("));
    assert!(src.contains("fn recall_target_to_caller("));
    assert!(src.contains("dear_can_recall: Some(&dear_can_recall)"));
    assert!(src.contains(
        "apply_pending_gm_world_ops(\n                                                    ground_sessions,\n                                                    world,\n                                                    displays,\n                                                    online,\n                                                    gates,\n                                                    registry.as_ref(),\n                                                    &head.chr_name,\n                                                );"
    ));
    assert!(src.contains("gm.group_rcall_tick = i.world_clock_ms;"));
    assert!(src.contains("gm.dear_recall_tick = i.world_clock_ms;"));
    let npc_src = include_str!("npc.rs");
    assert!(npc_src.contains("bridge.world.dear_can_recall"));
    assert!(npc_src.contains("bridge.sess.can_dear_recall"));
}

// ---------------- T-169 传送戒指 Teleport 派生 ----------------

fn teleport_ring_catalog() -> game_svr::ability::StdItemCatalog {
    let ring = mir2_data::StdItem {
        name: "TeleportRing".to_string(),
        std_mode: 22,
        shape: 112,
        weight: 1,
        dura_max: 20,
        ..Default::default()
    };
    game_svr::ability::StdItemCatalog::from_items([(9001u16, ring)])
}

fn teleport_ring_item(dura: u16) -> game_svr::bag::BagItem {
    game_svr::bag::BagItem {
        make_index: 9001,
        index: 9001,
        dura,
        dura_max: 20,
        desc: [0; 14],
    }
}

/// **T-169**：`RecalcAbilitys` 的 Ringl/Ringr `Shape==112`（Dura>0）派生 `Teleport=true`；
/// 无戒指/`Dura==0` 不派生（`@传送` 仍红）；戴上后 `@传送` 真移动；**oracle 粘滞**
/// （全仓无 `Teleport=false`；脱下并重算仍 true，同一会话继续可传；披露牙）。
#[test]
fn teleport_ring_recalc_derives_sticky_teleport_and_user_move_xy_moves() {
    let mut rig = GmRig::new(&[(32, 32)]);
    let gm = rig.add_actor("gm", 0, 5, 5, 2, 901);
    rig.set_gm("gm");
    let catalog = teleport_ring_catalog();

    // 无戒指：recalc ⇒ Teleport=false；@传送 红字、不移动。
    {
        let (sessions, world) = (&mut rig.sessions, &mut rig.world);
        let sg = sessions.get_mut("gm").unwrap();
        let _ = recalc_session_ability(sg, &catalog, None, None, Some(&mut world.rng));
        assert!(!sg.gm.teleport, "无戒指不得派生 Teleport");
    }
    let frames = rig.say("gm", "@传送 6 7");
    assert_eq!(
        texts_for(&frames, 901),
        vec!["您现在还无法使用此功能!!!"],
        "无戒指 `@传送` 仍红"
    );
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.x, e.y), (5, 5), "无戒指不得移动");

    // 戴传送戒指（Ringl，Dura=10>0）：recalc ⇒ Teleport=true；@传送 真移动。
    rig.sessions.get_mut("gm").unwrap().use_items[game_svr::ability::SLOT_RING_L] =
        Some(teleport_ring_item(10));
    {
        let (sessions, world) = (&mut rig.sessions, &mut rig.world);
        let sg = sessions.get_mut("gm").unwrap();
        let _ = recalc_session_ability(sg, &catalog, None, None, Some(&mut world.rng));
        assert!(sg.gm.teleport, "Ringl Shape112 Dura>0 ⇒ Teleport=true");
    }
    rig.world.clock_ms = 5_000;
    let frames = rig.say("gm", "@传送 6 7");
    assert!(
        hide_recogs(&frames, 901).contains(&gm),
        "@传送 成功发旧位 800"
    );
    let post = rig.drain_map_changes();
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.map_id, e.x, e.y), (0, 6, 7), "戴传送戒指 @传送 真移动");
    assert_cluster(&post, 901, "@传送 ring");
    assert_eq!(rig.sessions["gm"].gm.teleport_tick, 5_000);

    // 脱下戒指并重算：oracle 全仓无 Teleport=false ⇒ 粘滞仍 true（披露牙），冷却后仍可传。
    rig.sessions.get_mut("gm").unwrap().use_items[game_svr::ability::SLOT_RING_L] = None;
    {
        let (sessions, world) = (&mut rig.sessions, &mut rig.world);
        let sg = sessions.get_mut("gm").unwrap();
        let _ = recalc_session_ability(sg, &catalog, None, None, Some(&mut world.rng));
        assert!(
            sg.gm.teleport,
            "oracle 粘滞锁存：戴上后脱下仍 Teleport=true（勿每轮覆盖 false）"
        );
    }
    rig.world.clock_ms = 15_001;
    let frames = rig.say("gm", "@传送 7 7");
    assert!(hide_recogs(&frames, 901).contains(&gm));
    let _ = rig.drain_map_changes();
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.x, e.y), (7, 7), "粘滞：脱戒指后仍可 @传送");
}

/// **T-169**：`Dura==0` 戒指不派生；登录构造器 `session_ground_from_login` 读取
/// `RecalcOutput.teleport`（戴戒指登录 true；无戒指新登录 false），且不得每次 recalc 清粘滞。
#[test]
fn teleport_ring_zero_durability_and_login_ctor_follow_recalc() {
    let catalog = teleport_ring_catalog();
    let mut rig = GmRig::new(&[(32, 32)]);
    let gm = rig.add_actor("gm", 0, 5, 5, 2, 901);
    rig.set_gm("gm");
    rig.sessions.get_mut("gm").unwrap().use_items[game_svr::ability::SLOT_RING_R] =
        Some(teleport_ring_item(0));
    {
        let (sessions, world) = (&mut rig.sessions, &mut rig.world);
        let sg = sessions.get_mut("gm").unwrap();
        let _ = recalc_session_ability(sg, &catalog, None, None, Some(&mut world.rng));
        assert!(!sg.gm.teleport, "Dura==0 的传送戒指不派生 Teleport");
    }
    let frames = rig.say("gm", "@传送 6 7");
    assert_eq!(
        texts_for(&frames, 901),
        vec!["您现在还无法使用此功能!!!"],
        "Dura==0 戒指 @传送 仍红"
    );
    let e = rig.world.entities.get(gm).unwrap();
    assert_eq!((e.x, e.y), (5, 5));

    // 登录构造器路径：戴戒指 → RecalcOutput.teleport=true → sg.gm.teleport=true。
    let mut data = record::CharacterData {
        job: 0,
        abil: Some(Default::default()),
        bonus_abil: Some(game_svr::ability::NakedAbility {
            dc: 0,
            mc: 0,
            sc: 0,
            ac: 0,
            mac: 0,
            hp: 0,
            mp: 0,
            hit: 0,
            speed: 0,
            reserved: 0,
        }),
        ..Default::default()
    };
    let mut hum_items = vec![None; game_svr::ability::USE_ITEMS_LEN];
    hum_items[game_svr::ability::SLOT_RING_L] = Some(record::ServerUserItem {
        make_index: 1,
        index: 9001,
        dura: 10,
        dura_max: 20,
        desc: None,
        color_r: 0,
        color_g: 0,
        color_b: 0,
        prefix: None,
    });
    data.hum_items = Some(hum_items);
    let ability_inputs = enter::AbilityInputs {
        catalog: &catalog,
        abil: data.abil.as_ref().unwrap(),
        bonus_abil: data.bonus_abil.as_ref().unwrap(),
        bonus_tick_hit: 25,
        bonus_tick_speed: 35,
        use_items: data.hum_items.as_deref(),
        bag_items: data.bag_items.as_deref(),
        magics: data.magic.as_deref(),
        magic_table: None,
        gold: data.gold,
        client_ability_layout: false,
    };
    let recalc =
        enter::recalc_for_session_with_skills(&ability_inputs, data.job, Default::default());
    assert!(recalc.teleport, "登录 RecalcOutput.teleport 必须带戒指命中");
    let guild_session = guild_cmd::GuildSession::default();
    let sg = session_ground_from_login(SessionGroundInputs {
        login_account: "acct",
        record: &data,
        recalc: &recalc,
        ability: &ability_inputs,
        use_items: use_items_from(data.hum_items.as_deref()),
        guild_session: &guild_session,
        soft_version_date: 0,
        actor_id: 1,
        server_index: 0,
        magic: readbook::MagicState::default(),
        red_home: ("3", 845, 674),
        canot_pick_up_item: "",
        now: 1_000,
        world_clock_ms: 1_000,
        gold_max: 10_000_000,
        permission: 0,
    });
    assert!(sg.gm.teleport, "登录构造器必须消费 RecalcOutput.teleport");

    // 新登录无戒指（新 PlayObject）：false。
    data.hum_items = Some(vec![None; game_svr::ability::USE_ITEMS_LEN]);
    let ability_inputs = enter::AbilityInputs {
        catalog: &catalog,
        abil: data.abil.as_ref().unwrap(),
        bonus_abil: data.bonus_abil.as_ref().unwrap(),
        bonus_tick_hit: 25,
        bonus_tick_speed: 35,
        use_items: data.hum_items.as_deref(),
        bag_items: data.bag_items.as_deref(),
        magics: data.magic.as_deref(),
        magic_table: None,
        gold: data.gold,
        client_ability_layout: false,
    };
    let recalc =
        enter::recalc_for_session_with_skills(&ability_inputs, data.job, Default::default());
    assert!(!recalc.teleport);
    let sg = session_ground_from_login(SessionGroundInputs {
        login_account: "acct",
        record: &data,
        recalc: &recalc,
        ability: &ability_inputs,
        use_items: use_items_from(data.hum_items.as_deref()),
        guild_session: &guild_session,
        soft_version_date: 0,
        actor_id: 1,
        server_index: 0,
        magic: readbook::MagicState::default(),
        red_home: ("3", 845, 674),
        canot_pick_up_item: "",
        now: 1_000,
        world_clock_ms: 1_000,
        gold_max: 10_000_000,
        permission: 0,
    });
    assert!(!sg.gm.teleport, "新登录无戒指 ⇒ Teleport=false");
}
