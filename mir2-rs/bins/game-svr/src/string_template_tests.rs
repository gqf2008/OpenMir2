//! **卡 `openmir2-string-template-config-20261221` 宿主级测试**：T-302..T-315 配置接入的
//! 下游闭环（Spell 14/31 buff 文案、`NpcVars`→`NpcPlayer` 模板传递、party `world_config`、
//! T-305 `TheMapNotFound` 死键不读配置）。

use super::*;

fn stage6_record_for_tests() -> record::PlayerRecord {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/player_data_full_oracle.txt"
    );
    let text = std::fs::read_to_string(path).expect("player_data_full_oracle.txt");
    let hexs = text
        .split_whitespace()
        .find_map(|t| t.strip_prefix("stage6="))
        .expect("fixture 里必须有 stage6 向量");
    let bytes: Vec<u8> = (0..hexs.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hexs[i..i + 2], 16).unwrap())
        .collect();
    record::parse_player_data(&bytes).expect("stage6 必须可解为全字段记录")
}

fn amulet_catalog_for_tests() -> game_svr::ability::StdItemCatalog {
    let mut catalog = game_svr::ability::StdItemCatalog::new();
    catalog.insert(
        1,
        mir2_data::StdItem {
            name: "护身符".into(),
            std_mode: 25,
            shape: 5,
            ..mir2_data::StdItem::default()
        },
    );
    catalog
}

fn run_defence_spell_with_strings(magic_id: u16, strings: &strings::StringConf) -> String {
    let mut world = mir2_world_bevy::World::new(64, 64);
    world.enable_buff_tick();
    let caster = world.add_entity(new_player_entity("caster".to_string(), 10, 10));
    let target = world.add_entity(new_player_entity("target".to_string(), 12, 12));
    world.tick();
    let mut displays = downlink::DisplayTable::new();
    displays.set(
        caster,
        downlink::ActorDisplay::new(4, 0, 111, 0, 0, 255, b"caster".to_vec()),
    );
    displays.set(
        target,
        downlink::ActorDisplay::new(4, 0, 112, 0, 0, 255, b"target".to_vec()),
    );
    let mut online = OnlineRegistry::new();
    online_set(
        &mut online,
        OnlineEntry {
            account: "uc".into(),
            chr_name: "caster".into(),
            session_id: 1,
            gate_idx: 0,
            socket: 911,
            actor_id: caster,
        },
    );
    online_set(
        &mut online,
        OnlineEntry {
            account: "ut".into(),
            chr_name: "target".into(),
            session_id: 2,
            gate_idx: 0,
            socket: 912,
            actor_id: target,
        },
    );
    let (tx0, mut rx0) = mpsc::unbounded_channel::<SimToGate>();
    let mut gates: std::collections::HashMap<u8, mpsc::UnboundedSender<SimToGate>> =
        std::collections::HashMap::new();
    gates.insert(0, tx0);
    let mut saves: std::collections::HashMap<String, SavedHuman> = std::collections::HashMap::new();
    let mut record = stage6_record_for_tests();
    record.data.magic = Some(vec![Some(record::MagicRcd {
        mag_idx: magic_id,
        level: 1,
        magic_key: u16::from(b'm'),
        tran_point: 0,
    })]);
    saves.insert(
        "caster".into(),
        SavedHuman {
            account: "uc".into(),
            record,
            enter_map: "0".into(),
            derived: None,
        },
    );
    let mut ground_sessions: std::collections::HashMap<String, SessionGround> =
        std::collections::HashMap::new();
    let mut sg = crate::tests::test_session_ground(caster);
    sg.soft_version_date = 120_020_522;
    sg.use_items[game_svr::ability::SLOT_ARMRING_L] = Some(game_svr::bag::BagItem {
        make_index: 1,
        index: 1,
        dura: 600,
        dura_max: 1000,
        desc: [0; 14],
    });
    ground_sessions.insert("caster".into(), sg);
    let catalog = amulet_catalog_for_tests();
    let pet_cfg = mir2_data::pet_slave::PetSlaveConfig::default();
    let table = game_svr::mongen::MonsterTable::new(Vec::new());
    let magic_table = crate::magics::MagicTable::new(vec![mir2_data::MagicInfo {
        magic_id,
        effect: 3,
        effect_type: 4,
        train_lv: 3,
        ..mir2_data::MagicInfo::default()
    }]);
    handle_spell_cmd_with_magic(
        game_svr::feature::make_long(12, 12),
        magic_id,
        0,
        0,
        "caster",
        911,
        &online,
        &mut world,
        &mut saves,
        &mut ground_sessions,
        &catalog,
        &magic_table,
        &pet_cfg,
        8,
        None,
        &table,
        &mut displays,
        &gates,
        1,
        1,
        2,
        None,
        None,
        &MsgColors::default(),
        strings,
    );
    let mut texts = Vec::new();
    while let Ok(m) = rx0.try_recv() {
        if let SimToGate::SendFrame { body, .. } = m {
            let ident = u16::from_le_bytes([body[4], body[5]]);
            if ident == mir2_protocol::messages::SM_SYSMESSAGE {
                texts.push(gbk_decode(&mir2_protocol::edcode::decode(&body[12..])));
            }
        }
    }
    assert!(
        !texts.is_empty(),
        "magic_id={magic_id} buff 施加必须有 100 提示：{texts:?}"
    );
    let first = texts.remove(0);
    assert!(
        texts.iter().all(|t| t == &first),
        "magic_id={magic_id} 同次施法的 SysMsg 文案必须同模板渲染：{texts:?} / {first:?}"
    );
    first
}

#[test]
fn defence_up_and_mag_defence_up_templates_follow_string_conf() {
    // 先取 `seconds`（由世界 RNG 决定；同一种子/同夹具与模板无关）。
    let defaults = strings::StringConf::defaults();
    let def_default = run_defence_spell_with_strings(15, &defaults);
    let mag_default = run_defence_spell_with_strings(14, &defaults);
    let sec_def: i32 = def_default
        .strip_prefix("防御力增加")
        .and_then(|s| s.strip_suffix("秒"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("缺省 DefenceUpTime 应渲染为 防御力增加<N>秒：{def_default:?}"));
    let sec_mag: i32 = mag_default
        .strip_prefix("魔法防御力增加")
        .and_then(|s| s.strip_suffix("秒"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            panic!("缺省 MagDefenceUpTime 应渲染为 魔法防御力增加<N>秒：{mag_default:?}")
        });
    assert_eq!(run_defence_spell_with_strings(15, &defaults), def_default);
    assert_eq!(
        run_defence_spell_with_strings(14, &defaults),
        format!("魔法防御力增加{sec_mag}秒")
    );

    // 覆盖值：`{0}` 按 oracle Format 取真秒数（两键互不串用）。
    let custom = strings::parse(
        b"[String]\nDefenceUpTime=DEF_CUSTOM:{0}\nMagDefenceUpTime=MAG_CUSTOM:{0}\n",
    );
    assert_eq!(
        run_defence_spell_with_strings(15, &custom),
        format!("DEF_CUSTOM:{sec_def}")
    );
    assert_eq!(
        run_defence_spell_with_strings(14, &custom),
        format!("MAG_CUSTOM:{sec_mag}")
    );
    // 部署形态 `%d`：C# string.Format 不认 `%d` ⇒ 原样露出（oracle 配现网）。
    let deployed = strings::parse(
        b"[String]\nDefenceUpTime=\xb7\xc0\xd3\xf9\xc1\xa6\xd4\xf6\xbc\xd3%d\xc3\xeb\n\
MagDefenceUpTime=\xc4\xa7\xb7\xa8\xb7\xc0\xd3\xf9\xc1\xa6\xd4\xf6\xbc\xd3%d\xc3\xeb\n",
    );
    assert_eq!(
        run_defence_spell_with_strings(15, &deployed),
        "防御力增加%d秒"
    );
    assert_eq!(
        run_defence_spell_with_strings(14, &deployed),
        "魔法防御力增加%d秒"
    );
}

#[test]
fn npc_vars_from_and_npc_player_forward_string_conf_templates() {
    use mir2_script::engine::{ScriptPlayer as _, ScriptTemplateKey as K};
    let conf = strings::parse(
        b"[String]\nStartMarryManMsg=CFG_START:{0}|{1}|{2}\nScriptChangeHumanHPMsg=CFG_HP:{0}\n",
    );
    let vars = npc_vars_from(None, "SKY引擎", 10_000, 10_000_000, &conf);
    assert_eq!(
        vars.script_templates.get(K::StartMarryManMsg),
        "CFG_START:{0}|{1}|{2}"
    );
    assert_eq!(
        vars.script_templates.get(K::StartMarryWoManMsg),
        "[{0}]: {1} 与 {2} 的婚礼现在开始...",
        "未覆盖键保持 C# 源码缺省"
    );
    assert_eq!(
        vars.script_templates.get(K::ScriptChangeHumanHpMsg),
        "CFG_HP:{0}"
    );
    let mut sg = crate::tests::test_session_ground(7);
    sg.account = "ua".into();
    let catalog = game_svr::ability::StdItemCatalog::new();
    let mut rng = |_: i32| 0;
    let p = npc_player_from_session(&mut rng, "hero", &sg, "0", &catalog, &vars);
    assert_eq!(
        p.script_template(K::StartMarryManMsg),
        "CFG_START:{0}|{1}|{2}"
    );
    assert_eq!(p.script_template(K::ScriptChangeHumanHpMsg), "CFG_HP:{0}");
    assert_eq!(
        p.script_template(K::MarryWoManDenyMsg),
        mir2_script::engine::DEFAULT_MARRY_WO_MAN_DENY_MSG
    );
    // `NpcVars::default()`（缺配置）回落 C# 源码缺省。
    let defaults = game_svr::npc::NpcVars::default();
    assert_eq!(
        defaults.script_templates.get(K::StartMarryManMsg),
        mir2_script::engine::DEFAULT_START_MARRY_MAN_MSG
    );
}

#[test]
fn party_world_config_receives_join_group_msg_from_string_conf() {
    let defaults = strings::StringConf::defaults();
    let cfg = crate::party::world_config(10, 1, 2, 3, 4, defaults.join_group_msg());
    assert_eq!(cfg.join_group_msg, "{0} 已加入小组.");
    assert_eq!(cfg.join_msg("阿明"), "阿明 已加入小组.");

    let custom = strings::parse(b"[String]\nJoinGroupMsg=JOIN:{0}!\n");
    let cfg = crate::party::world_config(10, 1, 2, 3, 4, custom.join_group_msg());
    assert_eq!(cfg.join_group_msg, "JOIN:{0}!");
    assert_eq!(cfg.join_msg("阿明"), "JOIN:阿明!");
    // 部署 `%s` 模板 ⇒ oracle Format 原样露出。
    let deployed =
        strings::parse(b"[String]\nJoinGroupMsg=%s \xd2\xd1\xbc\xd3\xc8\xeb\xd0\xa1\xd7\xe9.\n");
    let cfg = crate::party::world_config(10, 1, 2, 3, 4, deployed.join_group_msg());
    assert_eq!(cfg.join_msg("阿明"), "%s 已加入小组.");
}

fn tiny_map_registry_for_tests() -> mir2_envir::MapRegistry {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!("gs-str-tpl-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(base.join("Map")).unwrap();
    let (w, h) = (16_i16, 16_i16);
    let mut bytes = vec![0u8; mir2_envir::HEADER_BYTES];
    bytes[0..2].copy_from_slice(&w.to_le_bytes());
    bytes[2..4].copy_from_slice(&h.to_le_bytes());
    bytes.resize(
        mir2_envir::HEADER_BYTES
            + usize::try_from(w).unwrap() * usize::try_from(h).unwrap() * mir2_envir::CELL_BYTES,
        0,
    );
    std::fs::write(base.join("Map").join("0.map"), &bytes).unwrap();
    let loader = mir2_envir::MapLoader::new(base, "Map", "Envir");
    mir2_envir::MapRegistry::from_entries(
        loader,
        vec![mir2_envir::MapInfoEntry {
            map_name: "map".to_string(),
            map_file_name: "0".to_string(),
            desc: "测试地图".to_string(),
            server_index: 0,
            flag: mir2_envir::MapInfoFlag::default(),
        }],
    )
}

#[test]
fn the_map_not_found_is_dead_config_and_rust_matches_oracle_default() {
    // 即使 String.conf 覆盖 `TheMapNotFound`，oracle `StringConf.cs:265-288` 整块注释掉读取 ⇒
    // 仍用 `CommandHelp.cs:130` 源码缺省 `{0} 此地图号不存在!!!`；Rust `@f` 输出真图号。
    let conf =
        strings::parse(b"[String]\nTheMapNotFound=CUSTOM_THE_MAP {0}\nJoinGroupMsg=JOIN:{0}\n");
    assert_eq!(conf.join_group_msg(), "JOIN:{0}", "其余键正常读入");
    let registry = tiny_map_registry_for_tests();
    let guilds = mir2_world_bevy::GuildManager::new();
    let view = gmcmd::GmWorld::new(&guilds)
        .with_maps(&registry)
        .with_speaker("gm");
    let mut sess = gmcmd::GmSession {
        permission: 10,
        ..gmcmd::GmSession::default()
    };
    let r = gmcmd::execute(&mut sess, &gmcmd::GmConfig::default(), &view, "@f nope");
    assert_eq!(r.msgs.len(), 1);
    assert_eq!(r.msgs[0].text, "nope 此地图号不存在!!!");
}
