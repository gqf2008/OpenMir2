//! **B3（卡 `openmir2-masterlist-full-unmaster-b3-20261220`）宿主级测试**：
//! `UnForceMaster` 强行脱离支、`@jkt76` 真实 `RecallHuman`（扫描/移动/800→633/634/801）、
//! `@fdht7ed` 双端 `SysMsg` 落帧、`@fdgh56j` 消费与登录构造 tick。

use super::*;
use std::collections::HashMap;

fn deployed_conf(extra: &str) -> crate::strings::StringConf {
    let mut text = String::from("[String]\n");
    text.push_str(extra);
    crate::strings::parse(text.as_bytes())
}

type Gates = HashMap<u8, mpsc::UnboundedSender<SimToGate>>;

fn gate0() -> (Gates, mpsc::UnboundedReceiver<SimToGate>) {
    let (tx, rx) = mpsc::unbounded_channel::<SimToGate>();
    let mut gates: Gates = HashMap::new();
    gates.insert(0, tx);
    (gates, rx)
}

fn msg_text(body: &[u8]) -> Vec<u8> {
    mir2_protocol::edcode::decode(&body[mir2_protocol::frame::CommandMessage::SIZE..])
}

fn sys_text(body: &[u8]) -> String {
    gbk_decode(&msg_text(body))
}

fn color_param(f: u8, b: u8) -> u16 {
    u16::from(f) | (u16::from(b) << 8)
}

fn ident_of(body: &[u8]) -> u16 {
    u16::from_le_bytes([body[4], body[5]])
}

fn recog_of(body: &[u8]) -> i32 {
    i32::from_le_bytes([body[0], body[1], body[2], body[3]])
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

/// 32×32 单图/双图 `MapRegistry`（临时 Envir/Map 文件，与 `gmcmd::tests::map_fixture` 同构）。
fn map_registry(tag: &str, maps: usize) -> mir2_envir::MapRegistry {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base =
        std::env::temp_dir().join(format!("gs-b3-master-{tag}-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(base.join("Map")).unwrap();
    let (w, h) = (32_i16, 32_i16);
    let mut bytes = vec![0u8; mir2_envir::HEADER_BYTES];
    bytes[0..2].copy_from_slice(&w.to_le_bytes());
    bytes[2..4].copy_from_slice(&h.to_le_bytes());
    bytes.resize(
        mir2_envir::HEADER_BYTES
            + usize::try_from(w).unwrap() * usize::try_from(h).unwrap() * mir2_envir::CELL_BYTES,
        0,
    );
    let names = ["map", "map2"];
    let descs = ["测试地图", "第二地图"];
    let mut entries = Vec::new();
    for i in 0..maps {
        let file = i.to_string();
        std::fs::write(base.join("Map").join(format!("{file}.map")), &bytes).unwrap();
        entries.push(mir2_envir::MapInfoEntry {
            map_name: names[i].to_string(),
            map_file_name: file,
            desc: descs[i].to_string(),
            server_index: 0,
            flag: mir2_envir::MapInfoFlag::default(),
        });
    }
    let loader = mir2_envir::MapLoader::new(base, "Map", "Envir");
    let registry = mir2_envir::MapRegistry::from_entries(loader, entries);
    assert_eq!(registry.id_of("map"), Some(0));
    if maps > 1 {
        assert_eq!(registry.id_of("map2"), Some(1));
    }
    registry
}

struct B3Rig {
    gates: HashMap<u8, mpsc::UnboundedSender<SimToGate>>,
    rx: mpsc::UnboundedReceiver<SimToGate>,
    world: mir2_world_bevy::World,
    displays: downlink::DisplayTable,
    online: OnlineRegistry,
    sessions: HashMap<String, SessionGround>,
    saves: HashMap<String, SavedHuman>,
    cfg: EnterConfig,
    colors: MsgColors,
    registry: mir2_envir::MapRegistry,
}

impl B3Rig {
    fn new(maps: usize, cfg: EnterConfig) -> Self {
        let (tx, rx) = mpsc::unbounded_channel::<SimToGate>();
        let mut gates = HashMap::new();
        gates.insert(0, tx);
        Self {
            gates,
            rx,
            world: mir2_world_bevy::World::with_maps(vec![(32, 32); maps]),
            displays: downlink::DisplayTable::new(),
            online: OnlineRegistry::new(),
            sessions: HashMap::new(),
            saves: HashMap::new(),
            cfg,
            colors: MsgColors::default(),
            registry: map_registry("rig", maps),
        }
    }

    /// 进图 + 在线登记 + 会话态 + 展示表（`world.enter_map` 建实体/格表/WorldStage::InWorld）。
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
        self.displays.set(
            id,
            downlink::ActorDisplay::new(dir, 0, 111, 0, 0, 255, enter::gbk(name)),
        );
        id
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

    /// 走生产 `CM_SAY` 入口 `handle_say_event`（含 `apply_pending_master_recall`）。
    fn say(&mut self, chr: &str, line: &str) -> Vec<(i32, Vec<u8>)> {
        let Some(entry) = self.online.find_by_chr(chr).cloned() else {
            panic!("{chr} 不在在线表");
        };
        let mut guilds = mir2_world_bevy::GuildManager::new();
        let guild_cfg = mir2_world_bevy::GuildConfig::default();
        let party_cfg = mir2_world_bevy::PartyConfig::default();
        let castle_war_states = HashMap::new();
        let mut pending_castle = Vec::new();
        let mut pwd_sessions = HashMap::new();
        let mut reconnect_pending = Vec::new();
        let mut mon_gen_host: Option<game_svr::mongen::MonGenHost> = None;
        let item_number = std::sync::atomic::AtomicI32::new(1);
        let gm_filter_word = std::cell::Cell::new(false);
        let gm_mission = std::cell::RefCell::new(gmcmd::GmMissionState::default());
        let gm_spirit_mutiny_tick = std::cell::Cell::new(0i64);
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
                guilds: &mut guilds,
                guild_cfg: &guild_cfg,
                guild_store: None,
                castle_store: None,
                castle_war_states: &castle_war_states,
                pending_gm_castle_broadcasts: &mut pending_castle,
                pwd_sessions: &mut pwd_sessions,
                reconnect_pending: &mut reconnect_pending,
                mon_gen_host: &mut mon_gen_host,
                item_number: &item_number,
                registry: Some(&self.registry),
                party_cfg: &party_cfg,
                gm_filter_word: &gm_filter_word,
                gm_mission: &gm_mission,
                gm_spirit_mutiny_tick: &gm_spirit_mutiny_tick,
                npc_host: None,
                npc_vars: &npc_vars,
            },
            chr,
            entry.socket,
            Some(line),
        );
        self.drain_rx()
    }

    /// 生产同款换图排水（固定 game_time=1）：发 633/634/(766/54)/801。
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

    /// 测试复位落点：走 `switch_map_space`（同步格表/实体/会话），再排水清掉本次换图帧。
    fn place(&mut self, chr: &str, x: i32, y: i32) {
        self.world
            .switch_map_space(chr, 0, x, y, false)
            .expect("place 落格");
        let _ = self.drain_map_changes();
    }
}

fn texts_for(frames: &[(i32, Vec<u8>)], socket: i32) -> Vec<(u16, String)> {
    frames
        .iter()
        .filter(|(s, _)| *s == socket)
        .filter_map(|(_, body)| {
            let cm = mir2_protocol::frame::CommandMessage::from_bytes(body)?;
            (cm.ident == mir2_protocol::messages::SM_SYSMESSAGE).then(|| (cm.param, sys_text(body)))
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

// ---------------- CheckMaster 强行脱离支 ----------------

#[test]
fn b3_login_force_student_removes_first_case_insensitive_clears_name_refreshes_42_and_keeps_tables()
{
    let mut world = mir2_world_bevy::World::new(32, 32);
    let master = {
        let mut e = mir2_world_bevy::EntitySpawn::new(401, "master", 12, 10);
        e.race = mir2_world_bevy::ACTOR_RACE_PLAY;
        world.add_entity(e)
    };
    let student = {
        let mut e = mir2_world_bevy::EntitySpawn::new(402, "Student", 10, 10);
        e.race = mir2_world_bevy::ACTOR_RACE_PLAY;
        e.ai.dir = 2;
        world.add_entity(e)
    };
    world.master_upsert_login(master, true, "Student");
    world.master_add_student(master, student);
    world.master_set_human(master, Some(student));
    world.master_seed_unforce_list(&["student".to_string(), "STUDENT".to_string()]);

    let mut cfg = EnterConfig::for_test(deployed_conf(
        "FUNMASTERLOGINMSG=FM:{0}\nUNMASTERLISTLOGINMSG=UM:{0}\nUNMASTERLOGINMSG=UL\n",
    ));
    cfg.master_ok_level = 30;
    let colors = game_svr::npc::SysMsgCfg::default();
    let mut online = OnlineRegistry::new();
    online_set(&mut online, online_entry("Student", 904, student));
    online_set(&mut online, online_entry("master", 903, master));
    let (gates, mut rx) = gate0();
    let tx = gates.get(&0).unwrap().clone();
    let mut sessions = HashMap::new();
    let mut ss = crate::tests::test_session_ground(student);
    ss.gm.master_name = "master".to_string();
    ss.gm.is_master = false;
    ss.equip.abil.level = 1;
    sessions.insert("Student".to_string(), ss);
    let mut displays = downlink::DisplayTable::new();
    displays.set(
        student,
        downlink::ActorDisplay::new(2, 0, 0, 0, 0, 255, b"OLD".to_vec()),
    );
    displays.set(
        master,
        downlink::ActorDisplay::new(6, 0, 0, 0, 0, 255, b"m".to_vec()),
    );

    let n = login_check_master(
        "Student",
        student,
        904,
        Some(&tx),
        &mut sessions,
        &mut world,
        &mut displays,
        &online,
        &gates,
        &cfg,
        None,
        &colors,
    );
    assert_eq!(n, 1, "强行脱离 !IsMaster：只有自方红字一条");
    assert_eq!(sessions["Student"].gm.master_name, "");
    assert!(
        !sessions["Student"].gm.is_master,
        "IsMaster 不因强行脱离翻转"
    );
    assert_eq!(
        world.unforce_master_list(),
        &["STUDENT".to_string()],
        "OrdinalIgnoreCase 只删第一个命中，重复项保留"
    );
    let st = world.master_state(student).unwrap();
    assert_eq!(st.master_name, "");
    assert!(!st.is_master);
    assert!(st.master_list.is_empty());
    assert_eq!(st.master_human, None);
    // 不碰师父的名单（M3 牙：误删师父 MasterList/MasterHuman ⇒ 红）。
    let mt = world.master_state(master).unwrap();
    assert_eq!(mt.master_name, "Student");
    assert!(mt.is_master);
    assert_eq!(mt.master_list, vec![student], "师父 MasterList 不动");
    assert_eq!(mt.master_human, Some(student), "师父 MasterHuman 不动");

    let mut frames = Vec::new();
    while let Ok(SimToGate::SendFrame { socket, body }) = rx.try_recv() {
        frames.push((socket, body));
    }
    let sys: Vec<_> = frames
        .iter()
        .filter(|(s, _)| *s == 904)
        .filter_map(|(_, b)| {
            let cm = mir2_protocol::frame::CommandMessage::from_bytes(b)?;
            (cm.ident == mir2_protocol::messages::SM_SYSMESSAGE)
                .then(|| (cm.param, recog_of(b), sys_text(b)))
        })
        .collect();
    assert_eq!(
        sys,
        vec![(
            color_param(colors.red.0, colors.red.1),
            student,
            "UM:master".to_string()
        )],
        "!IsMaster ⇒ fUnMasterListLoginMsg 红字，占位符=MasterName（清空前取值）"
    );
    // 42：show_name 按清空后的 MasterName 重算，逐字节发到收件人（含自己与师父）。
    let expected_show = enter::gbk(&enter::show_name(
        &cfg.string_conf,
        &enter::ShowNameInputs {
            chr_name: "Student",
            re_level: sessions["Student"].equip.re_level,
            job: sessions["Student"].equip.job,
            sex: sessions["Student"].gm.gender,
            dear_name: &sessions["Student"].gm.dear_name,
            master_name: "",
            is_master: false,
            show_rank_level_name: cfg.show_rank_level_name,
        },
    ));
    assert_eq!(displays.get(student).unwrap().show_name, expected_show);
    assert_ne!(expected_show, b"OLD".to_vec());
    let mut got_42 = 0usize;
    for (_, body) in &frames {
        if ident_of(body) == mir2_protocol::messages::SM_USERNAME && recog_of(body) == student {
            assert_eq!(msg_text(body), expected_show, "42 尾 = GBK show_name");
            got_42 += 1;
        }
    }
    assert!(
        got_42 >= 1,
        "强行脱离 RefShowName ⇒ 至少一帧 SM_USERNAME(42)"
    );
    assert_eq!(world.unmaster_list(), &[] as &[String]);
}

#[test]
fn b3_login_force_master_uses_master_template_then_runs_unmaster_record_segment() {
    let mut world = mir2_world_bevy::World::new(32, 32);
    let master = {
        let mut e = mir2_world_bevy::EntitySpawn::new(411, "master", 12, 10);
        e.race = mir2_world_bevy::ACTOR_RACE_PLAY;
        world.add_entity(e)
    };
    world.master_seed_unforce_list(&["MASTER".to_string()]);
    world.unmaster_list_push("master");
    let mut cfg = EnterConfig::for_test(deployed_conf(
        "FUNMASTERLOGINMSG=FM:{0}\nUNMASTERLISTLOGINMSG=UM:{0}\nUNMASTERLOGINMSG=UL\n",
    ));
    cfg.master_ok_level = 30;
    cfg.master_ok_credit_point = 10;
    cfg.master_ok_bonus_point = 5;
    cfg.game_conf = Some(mir2_envir::GameSvrConf::from_bytes(b"[Setup]\n"));
    let colors = game_svr::npc::SysMsgCfg::default();
    let mut online = OnlineRegistry::new();
    online_set(&mut online, online_entry("master", 903, master));
    let (gates, mut rx) = gate0();
    let tx = gates.get(&0).unwrap().clone();
    let mut sessions = HashMap::new();
    let mut sm = crate::tests::test_session_ground(master);
    sm.gm.master_name = "apprentice".to_string();
    sm.gm.is_master = true;
    sm.equip.credit_point = 240;
    sm.bonus_point = 10;
    sm.equip.job = 0;
    sessions.insert("master".to_string(), sm);
    let mut displays = downlink::DisplayTable::new();
    displays.set(
        master,
        downlink::ActorDisplay::new(6, 0, 0, 0, 0, 255, b"OLD".to_vec()),
    );

    let n = login_check_master(
        "master",
        master,
        903,
        Some(&tx),
        &mut sessions,
        &mut world,
        &mut displays,
        &online,
        &gates,
        &cfg,
        None,
        &colors,
    );
    assert_eq!(n, 2, "强行脱离红字 + 出师记录红字（段 3 仍执行）");
    let mut frames = Vec::new();
    while let Ok(SimToGate::SendFrame { socket, body }) = rx.try_recv() {
        frames.push((socket, body));
    }
    let sys: Vec<_> = frames
        .iter()
        .filter_map(|(_, b)| {
            let cm = mir2_protocol::frame::CommandMessage::from_bytes(b)?;
            (cm.ident == mir2_protocol::messages::SM_SYSMESSAGE).then(|| (cm.param, sys_text(b)))
        })
        .collect();
    assert_eq!(
        sys,
        vec![
            (
                color_param(colors.red.0, colors.red.1),
                "FM:apprentice".to_string()
            ),
            (color_param(colors.red.0, colors.red.1), "UL".to_string()),
        ],
        "强行脱离 IsMaster 模板在前；UnMasterList 命中红字在后"
    );
    assert_eq!(sessions["master"].gm.master_name, "");
    assert!(sessions["master"].gm.is_master, "IsMaster 保留");
    assert_eq!(sessions["master"].equip.credit_point, 250);
    assert_eq!(sessions["master"].bonus_point, 15);
    assert!(world.unforce_master_list().is_empty());
    assert!(world.unmaster_list().is_empty());
    let st = world.master_state(master).unwrap();
    assert_eq!(st.master_name, "");
    assert!(st.is_master);
    assert!(frames.iter().any(|(_, b)| {
        ident_of(b) == mir2_protocol::messages::SM_ADJUST_BONUS && recog_of(b) == 15
    }));
    assert!(frames
        .iter()
        .any(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_USERNAME));

    // 未命中：不动表、不发帧、不清名。
    let mut world2 = mir2_world_bevy::World::new(32, 32);
    let other = {
        let mut e = mir2_world_bevy::EntitySpawn::new(421, "other", 10, 10);
        e.race = mir2_world_bevy::ACTOR_RACE_PLAY;
        world2.add_entity(e)
    };
    world2.master_seed_unforce_list(&["someone".to_string()]);
    online_set(&mut online, online_entry("other", 905, other));
    let mut sessions2 = HashMap::new();
    let mut so = crate::tests::test_session_ground(other);
    so.gm.master_name = String::new();
    so.gm.is_master = false;
    sessions2.insert("other".to_string(), so);
    displays.set(
        other,
        downlink::ActorDisplay::new(0, 0, 0, 0, 0, 255, b"o".to_vec()),
    );
    let n2 = login_check_master(
        "other",
        other,
        905,
        Some(&tx),
        &mut sessions2,
        &mut world2,
        &mut displays,
        &online,
        &gates,
        &cfg,
        None,
        &colors,
    );
    assert_eq!(n2, 0);
    assert_eq!(
        world2.unforce_master_list(),
        &["someone".to_string()],
        "未命中不删"
    );
    assert!(rx.try_recv().is_err(), "未命中且无师徒关系 ⇒ 零帧");
}

// ---------------- @jkt76 MasterRecall + RecallHuman + @fdgh56j ----------------

fn recall_rig(cfg: EnterConfig) -> (B3Rig, i32, i32, i32) {
    let mut rig = B3Rig::new(1, cfg);
    let master = rig.add_actor("master", 0, 10, 10, 2, 903); // dir Right ⇒ front (11,10)
    let alice = rig.add_actor("alice", 0, 15, 10, 6, 904);
    let bob = rig.add_actor("bob", 0, 16, 10, 6, 905);
    // (10,9) 占格：区分 GetRecallXy 的 j(y) 外/k(x) 内扫描序（正确下一格 (11,9)；交换会取 (10,11)）。
    let _ = rig.add_actor("blocker", 0, 10, 9, 0, 906);
    online_take(&mut rig.online, "blocker");
    rig.world.clock_ms = 50_000;
    rig.world.master_upsert_login(master, true, "");
    rig.world.master_add_student(master, alice);
    rig.world.master_add_student(master, bob);
    rig.sessions.get_mut("master").unwrap().gm.permission = 10;
    rig.sessions
        .get_mut("master")
        .unwrap()
        .gm
        .master_recall_tick = 40_000;
    rig.sessions.get_mut("alice").unwrap().gm.can_master_recall = true;
    rig.sessions.get_mut("bob").unwrap().gm.can_master_recall = true;
    (rig, master, alice, bob)
}

#[test]
fn b3_master_recall_moves_allowed_targets_recomputes_scan_and_orders_800_before_map_frames() {
    let cfg = EnterConfig::for_test(deployed_conf(""));
    let (mut rig, master, alice, bob) = recall_rig(cfg);
    // 观察者：old_watcher 只在 alice 旧位 (15,10) ±12 内、不在落点 (11,10) ±12 内；
    // new_watcher 反之（只在落点 ±12 内）。用来钉住 800 是**移动前**按旧位广播。
    let old_watcher = rig.add_actor("old_watcher", 0, 24, 15, 0, 907);
    let new_watcher = rig.add_actor("new_watcher", 0, 1, 10, 0, 908);
    let frames = rig.say("master", "@jkt76");
    assert!(texts_for(&frames, 903).is_empty(), "{:?}", frames);
    let old_800: Vec<_> = frames
        .iter()
        .filter(|(s, b)| *s == 907 && ident_of(b) == mir2_protocol::messages::SM_SPACEMOVE_HIDE)
        .map(|(_, b)| recog_of(b))
        .collect();
    assert!(
        old_800.contains(&alice),
        "old_watcher 必须收到 alice 旧位 800（证明 800 在移动前发出）：{old_800:?}"
    );
    assert!(
        !frames.iter().any(|(s, b)| {
            *s == 908 && ident_of(b) == mir2_protocol::messages::SM_SPACEMOVE_HIDE
        }),
        "new_watcher 不应收到移动后的 800（落点在 ±12 内但旧位不在）"
    );
    let _ = (old_watcher, new_watcher);
    let a = rig.world.entities.get(alice).unwrap();
    assert_eq!((a.map_id, a.x, a.y), (0, 11, 10), "alice 落正前方");
    let b = rig.world.entities.get(bob).unwrap();
    assert_eq!(
        (b.map_id, b.x, b.y),
        (0, 11, 9),
        "bob 重扫：j(y) 外/k(x) 内 ⇒ (10,9) 占后取 (11,9)（不是 (10,11)）"
    );
    let m = rig.world.entities.get(master).unwrap();
    assert_eq!((m.x, m.y), (10, 10), "调用者不移动");
    assert_eq!(
        rig.sessions["master"].gm.master_recall_tick, 40_000,
        "MasterRecallTick 只读不写"
    );
    // 800 在目标换图簇（633/634/766/54/801）之前。
    let alice_pre = ids_for(&frames, 904);
    assert_eq!(
        alice_pre
            .iter()
            .filter(|i| **i == mir2_protocol::messages::SM_SPACEMOVE_HIDE)
            .count(),
        2,
        "alice 收自己 800 + bob 旧位 800（同在 ±12）"
    );
    let post = rig.drain_map_changes();
    let all: Vec<_> = frames.into_iter().chain(post).collect();
    let alice_ids = ids_for(&all, 904);
    let pos800 = alice_ids
        .iter()
        .rposition(|i| *i == mir2_protocol::messages::SM_SPACEMOVE_HIDE)
        .unwrap();
    let pos633 = alice_ids
        .iter()
        .position(|i| *i == mir2_protocol::messages::SM_CLEAROBJECTS)
        .expect("633");
    assert!(pos800 < pos633, "800 在 633 前：{alice_ids:?}");
    assert!(alice_ids.contains(&mir2_protocol::messages::SM_CHANGEMAP));
    assert!(alice_ids.contains(&mir2_protocol::messages::SM_SPACEMOVE_SHOW));
    let a801 = all
        .iter()
        .find(|(s, b)| {
            *s == 904
                && ident_of(b) == mir2_protocol::messages::SM_SPACEMOVE_SHOW
                && recog_of(b) == alice
        })
        .map(|(_, b)| b.clone())
        .expect("alice 801");
    let cm = mir2_protocol::frame::CommandMessage::from_bytes(&a801).unwrap();
    assert_eq!((cm.param, cm.tag), (11, 10), "alice 801 x/y");
    let b801 = all
        .iter()
        .find(|(s, b)| {
            *s == 905
                && ident_of(b) == mir2_protocol::messages::SM_SPACEMOVE_SHOW
                && recog_of(b) == bob
        })
        .map(|(_, b)| b.clone())
        .expect("bob 801");
    let cmb = mir2_protocol::frame::CommandMessage::from_bytes(&b801).unwrap();
    assert_eq!((cmb.param, cmb.tag), (11, 9), "bob 801 x/y");
    assert!(!all
        .iter()
        .any(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_USERNAME));
}

#[test]
fn b3_master_recall_tick_window_readonly_and_allow_toggle_consumption() {
    let cfg = EnterConfig::for_test(deployed_conf(""));
    let (mut rig, _master, alice, _bob) = recall_rig(cfg);
    // 首窗：now(50000)-tick(45000)=5000 < 10000 ⇒ 拒；不移动、tick 不写。
    rig.sessions
        .get_mut("master")
        .unwrap()
        .gm
        .master_recall_tick = 45_000;
    let frames = rig.say("master", "@jkt76");
    assert_eq!(
        texts_for(&frames, 903),
        vec![(
            color_param(rig.colors.red_f, rig.colors.red_b),
            "稍等一会才能再次使用此功能!!!".to_string()
        )]
    );
    let a = rig.world.entities.get(alice).unwrap();
    assert_eq!((a.x, a.y), (15, 10), "冷却窗口内不移动");
    assert_eq!(rig.sessions["master"].gm.master_recall_tick, 45_000);

    // 边界 ==10000 放行；tick 仍不写。
    rig.sessions
        .get_mut("master")
        .unwrap()
        .gm
        .master_recall_tick = 40_000;
    let frames = rig.say("master", "@jkt76");
    assert!(texts_for(&frames, 903).is_empty());
    let a = rig.world.entities.get(alice).unwrap();
    assert_eq!((a.x, a.y), (11, 10));
    assert_eq!(rig.sessions["master"].gm.master_recall_tick, 40_000);
    let _ = rig.drain_map_changes();

    // 复位 alice 位置/状态；bob 关允许（验证 mixed：alice 允许、bob 红字拒绝）。
    rig.place("alice", 15, 10);
    rig.place("bob", 18, 18);
    rig.sessions.get_mut("bob").unwrap().gm.can_master_recall = false;
    rig.sessions.get_mut("alice").unwrap().gm.permission = 10;
    rig.sessions.get_mut("alice").unwrap().gm.can_master_recall = false;
    rig.sessions
        .get_mut("master")
        .unwrap()
        .gm
        .master_recall_tick = 0;

    // @fdgh56j：alice 开允许（Blue 文案），随后 @jkt76 允许 alice、拒 bob；tick 不写。
    let frames = rig.say("alice", "@fdgh56j");
    assert_eq!(
        texts_for(&frames, 904),
        vec![(
            color_param(rig.colors.blue_f, rig.colors.blue_b),
            gmcmd::ENABLE_MASTER_RECALL.to_string()
        )]
    );
    assert!(rig.sessions["alice"].gm.can_master_recall);
    let frames = rig.say("master", "@jkt76");
    assert_eq!(
        texts_for(&frames, 903),
        vec![(
            color_param(rig.colors.red_f, rig.colors.red_b),
            "bob 不允许传送!!!".to_string()
        )]
    );
    let a = rig.world.entities.get(alice).unwrap();
    assert_eq!((a.x, a.y), (11, 10), "允许 ⇒ 被召回");
    assert_eq!(rig.sessions["master"].gm.master_recall_tick, 0);
    let _ = rig.drain_map_changes();

    // 再翻 false（Blue 禁止文案）；复位 alice 后 @jkt76 红字拒绝、不移动。
    rig.place("alice", 15, 10);
    let frames = rig.say("alice", "@fdgh56j");
    assert_eq!(
        texts_for(&frames, 904),
        vec![(
            color_param(rig.colors.blue_f, rig.colors.blue_b),
            gmcmd::DISABLE_MASTER_RECALL.to_string()
        )]
    );
    assert!(!rig.sessions["alice"].gm.can_master_recall);
    let frames = rig.say("master", "@jkt76");
    let reds = texts_for(&frames, 903);
    assert_eq!(
        reds,
        vec![
            (
                color_param(rig.colors.red_f, rig.colors.red_b),
                "alice 不允许传送!!!".to_string()
            ),
            (
                color_param(rig.colors.red_f, rig.colors.red_b),
                "bob 不允许传送!!!".to_string()
            ),
        ],
        "按 MasterList 顺序"
    );
    let a = rig.world.entities.get(alice).unwrap();
    assert_eq!((a.x, a.y), (15, 10), "拒绝支不移动");
    // 新登录/构造缺省 false。
    assert!(
        !gmcmd::GmSession::from_character("", 0, false, false, false, 0, 0, 0).can_master_recall
    );
}

#[test]
fn b3_master_recall_all_cells_occupied_is_silent_and_offline_or_ghost_target_is_silent() {
    let cfg = EnterConfig::for_test(deployed_conf(""));
    // 1) 3×3 扫描区（front ±2 覆盖 i=0..3 的偏移）全占 ⇒ 无移动、无 800/换图帧。
    let mut rig = B3Rig::new(1, cfg.clone());
    let master = rig.add_actor("master", 0, 10, 10, 2, 903); // front (11,10)
    let alice = rig.add_actor("alice", 0, 17, 17, 6, 904);
    let mut next_name = 0usize;
    let mut sock = 950;
    for dy in -2..=2 {
        for dx in -2..=2 {
            if dx == -1 && dy == 0 {
                continue; // 调用者自己 (10,10) = front + (-1, 0)
            }
            let name = format!("wall{next_name}");
            next_name += 1;
            let _ = rig.add_actor(&name, 0, 11 + dx, 10 + dy, 0, sock);
            sock += 1;
        }
    }
    rig.world.clock_ms = 50_000;
    rig.world.master_upsert_login(master, true, "");
    rig.world.master_add_student(master, alice);
    rig.sessions.get_mut("master").unwrap().gm.permission = 10;
    rig.sessions
        .get_mut("master")
        .unwrap()
        .gm
        .master_recall_tick = 0;
    rig.sessions.get_mut("alice").unwrap().gm.can_master_recall = true;
    let frames = rig.say("master", "@jkt76");
    assert!(texts_for(&frames, 903).is_empty(), "全占 ⇒ 无红字");
    assert!(texts_for(&frames, 904).is_empty(), "全占 ⇒ 目标零帧");
    let a = rig.world.entities.get(alice).unwrap();
    assert_eq!((a.x, a.y), (17, 17), "全占不移动");
    assert!(rig.world.sessions.drain_map_changes().is_empty());

    // 2) 允许但目标离线（会话在/在线表无）⇒ 静默。
    let mut rig = B3Rig::new(1, cfg);
    let master = rig.add_actor("master", 0, 10, 10, 2, 903);
    let off = rig.add_actor("offline", 0, 15, 10, 6, 904);
    rig.world.clock_ms = 50_000;
    rig.world.master_upsert_login(master, true, "");
    rig.world.master_add_student(master, off);
    rig.sessions.get_mut("master").unwrap().gm.permission = 10;
    rig.sessions
        .get_mut("master")
        .unwrap()
        .gm
        .master_recall_tick = 0;
    rig.sessions
        .get_mut("offline")
        .unwrap()
        .gm
        .can_master_recall = true;
    online_take(&mut rig.online, "offline");
    let frames = rig.say("master", "@jkt76");
    assert!(texts_for(&frames, 903).is_empty());
    let e = rig.world.entities.get(off).unwrap();
    assert_eq!((e.x, e.y), (15, 10), "离线静默不移动");
    assert!(rig.world.sessions.drain_map_changes().is_empty());

    // 3) ghost 目标 ⇒ GetPlayObject 排 Ghost ⇒ 静默。
    let mut rig = B3Rig::new(1, EnterConfig::for_test(deployed_conf("")));
    let master = rig.add_actor("master", 0, 10, 10, 2, 903);
    let g = rig.add_actor("ghostp", 0, 15, 10, 6, 904);
    rig.world.clock_ms = 50_000;
    rig.world.master_upsert_login(master, true, "");
    rig.world.master_add_student(master, g);
    rig.sessions.get_mut("master").unwrap().gm.permission = 10;
    rig.sessions
        .get_mut("master")
        .unwrap()
        .gm
        .master_recall_tick = 0;
    rig.sessions.get_mut("ghostp").unwrap().gm.can_master_recall = true;
    rig.world.entities.get_mut(g).unwrap().life_cycle.ghost = true;
    let frames = rig.say("master", "@jkt76");
    assert!(texts_for(&frames, 903).is_empty());
    let e = rig.world.entities.get(g).unwrap();
    assert_eq!((e.x, e.y), (15, 10), "ghost 静默不移动");
}

// ---------------- @fdht7ed SearchMaster 双端落帧 ----------------

#[test]
fn b3_search_master_delivers_target_messages_to_each_socket_with_colors_and_cross_map_desc() {
    let mut rig = B3Rig::new(2, EnterConfig::for_test(deployed_conf("")));
    let master = rig.add_actor("master", 0, 10, 10, 2, 903);
    let s1 = rig.add_actor("s1", 0, 11, 10, 6, 904);
    let s2 = rig.add_actor("s2", 1, 5, 6, 6, 905); // 跨图
    let app = rig.add_actor("app", 0, 8, 8, 0, 906);
    rig.world.clock_ms = 50_000;
    rig.world.master_upsert_login(master, true, "s1");
    rig.world.master_add_student(master, s1);
    rig.world.master_add_student(master, s2);
    rig.world.master_upsert_login(app, false, "master");
    rig.world.master_set_human(app, Some(master));
    for name in ["master", "s1", "s2", "app"] {
        rig.sessions.get_mut(name).unwrap().gm.permission = 10;
    }

    // 师父查：调用者绿头+2 行（跨图 MapDesc）；每徒弟各自收两条绿字。
    let frames = rig.say("master", "@fdht7ed");
    assert_eq!(
        texts_for(&frames, 903),
        vec![
            (
                color_param(rig.colors.green_f, rig.colors.green_b),
                gmcmd::MSG_MASTERLIST_NOW_LOCATE.to_string()
            ),
            (
                color_param(rig.colors.green_f, rig.colors.green_b),
                "s1 测试地图(11:10)".to_string()
            ),
            (
                color_param(rig.colors.green_f, rig.colors.green_b),
                "s2 第二地图(5:6)".to_string()
            ),
        ]
    );
    for (sock, actor) in [(904, s1), (905, s2)] {
        let msgs = texts_for(&frames, sock);
        assert_eq!(
            msgs,
            vec![
                (
                    color_param(rig.colors.green_f, rig.colors.green_b),
                    gmcmd::MSG_MASTER_SEARCH_LOCATE.to_string()
                ),
                (
                    color_param(rig.colors.green_f, rig.colors.green_b),
                    "master 测试地图(10:10)".to_string()
                ),
            ],
            "徒弟 socket={sock}"
        );
        for (_, b) in frames.iter().filter(|(s, _)| *s == sock) {
            assert_eq!(recog_of(b), actor, "Recog=目标 actor id");
            assert_eq!(ident_of(b), mir2_protocol::messages::SM_SYSMESSAGE);
        }
    }
    assert!(!frames
        .iter()
        .any(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_USERNAME));

    // 为徒查：调用者 Red 头 + 绿行；师父收两条绿字。
    let frames = rig.say("app", "@fdht7ed");
    assert_eq!(
        texts_for(&frames, 906),
        vec![
            (
                color_param(rig.colors.red_f, rig.colors.red_b),
                gmcmd::MSG_MASTER_NOW_LOCATE.to_string()
            ),
            (
                color_param(rig.colors.green_f, rig.colors.green_b),
                "master 测试地图(10:10)".to_string()
            ),
        ]
    );
    assert_eq!(
        texts_for(&frames, 903),
        vec![
            (
                color_param(rig.colors.green_f, rig.colors.green_b),
                gmcmd::MSG_MASTERLIST_SEARCH_LOCATE.to_string()
            ),
            (
                color_param(rig.colors.green_f, rig.colors.green_b),
                "app 测试地图(8:8)".to_string()
            ),
        ]
    );
    for (_, b) in frames.iter() {
        assert_eq!(ident_of(b), mir2_protocol::messages::SM_SYSMESSAGE);
    }

    // 为徒 + MasterHuman=None ⇒ 红「你的师父还没有上线!!!」，无目标消息。
    let app2 = rig.add_actor("app2", 0, 7, 7, 0, 907);
    rig.world.master_upsert_login(app2, false, "master");
    rig.world.master_set_human(app2, None);
    rig.sessions.get_mut("app2").unwrap().gm.permission = 10;
    let frames = rig.say("app2", "@fdht7ed");
    assert_eq!(
        texts_for(&frames, 907),
        vec![(
            color_param(rig.colors.red_f, rig.colors.red_b),
            gmcmd::MSG_MASTER_NOT_ONLINE.to_string()
        )]
    );
    assert_eq!(frames.len(), 1, "只有调用者一条，不向师父发");

    // 无师徒关系：未拜师红字（世界表 master_name 空）。
    let lone = rig.add_actor("lone", 0, 6, 6, 0, 908);
    rig.world.master_upsert_login(lone, false, "");
    rig.sessions.get_mut("lone").unwrap().gm.permission = 10;
    let frames = rig.say("lone", "@fdht7ed");
    assert_eq!(
        texts_for(&frames, 908),
        vec![(
            color_param(rig.colors.red_f, rig.colors.red_b),
            gmcmd::MSG_NOT_MASTER.to_string()
        )]
    );
    assert!(!frames
        .iter()
        .any(|(_, b)| ident_of(b) == mir2_protocol::messages::SM_USERNAME));
}

/// **B3 P3**：`UnForceMasterList` 启动 seed helper 行为 + 区 0/区 k 共用接线（源码点名两处调用）。
#[test]
fn b3_unforce_seed_helper_covers_sim_loop_and_zone_k() {
    let mut cfg = EnterConfig::for_test(deployed_conf(""));
    cfg.unforce_master_list = vec!["师父甲".to_string(), "师父乙".to_string()];
    let mut world = mir2_world_bevy::World::new(32, 32);
    seed_master_tables(&mut world, &cfg);
    assert_eq!(
        world.unforce_master_list(),
        &["师父甲".to_string(), "师父乙".to_string()],
        "seed helper 把 EnterConfig.unforce_master_list 灌入 World"
    );
    let src = include_str!("lib.rs");
    assert!(
        src.contains("seed_master_tables(&mut world, &enter_cfg);"),
        "区 0 sim_loop 必须经 seed_master_tables 装载"
    );
    assert!(
        src.contains("seed_master_tables(&mut state.host.world, &sim_enter_cfg);"),
        "区 k 必须经同一 seed_master_tables 装载"
    );
    for needle in [
        "fn gm_sync_master_view(",
        "fn gm_master_can_recall_snapshot(",
        "fn apply_pending_gm_master_outputs(",
        "master_can_recall: Some(&master_can_recall),\n                                                    dear_can_recall: Some(&dear_can_recall),\n                                                };",
        "apply_pending_gm_master_outputs(\n                                                    ground_sessions,\n                                                    world,\n                                                    displays,\n                                                    online,\n                                                    gates,\n                                                    &login_msg_colors,\n                                                    &head.chr_name,",
    ] {
        assert!(src.contains(needle), "@Login/admin/脚本共享收口缺接线：{needle}");
    }
}
