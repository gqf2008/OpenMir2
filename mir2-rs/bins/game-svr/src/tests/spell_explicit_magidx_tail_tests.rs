//! **卡 `openmir2-spell-explicit-magidx-tail-20261221` 宿主构造级验收**（T-234 + T-259 离线部分）。
//!
//! 只读差分结论：在 base `acf55bf77` 上，T-234 的 8 个护身符/失败门（6/13/14/15/16/18/19/36）、
//! T-259 的 8 个显式 MagIdx case MP/开关逻辑（12/25/26/27/34/38/43/56；56 因 oracle `MagicArr[56]`
//! 越界剔除）与共享尾 P2(14/15/31)/P3(B1..B5) 均已由既有卡落地（`lib.rs` 的 P2/B1..B5/P1 段与
//! `warrskill.rs`）。本文件把这些已落地条目钉成**一组可变异验证的构造级牙**：逐 MagIdx 断言
//! 失败门（恰 1 条 639、零抽、无尾）、成功门（638/642、护身符扣减）、显式 case 的 MP 扣减/不足
//! 与开关不扣 MP，以及共享尾 P2(14/15/31) 与 P3 代表臂。
//!
//! 走生产入口 `handle_spell_cmd` / `handle_spell_cmd_with_magic`（不是内部 helper 直调）。

use super::*;
use std::collections::HashMap;
use tokio::sync::mpsc;

const SM_17: u16 = mir2_protocol::messages::SM_SPELL;
const SM_53: u16 = mir2_protocol::messages::SM_HEALTHSPELLCHANGED;
const SM_100: u16 = mir2_protocol::messages::SM_SYSMESSAGE;
const SM_202: u16 = mir2_protocol::messages::SM_DELITEM;
const SM_638: u16 = mir2_protocol::messages::SM_MAGICFIRE;
const SM_639: u16 = mir2_protocol::messages::SM_MAGICFIRE_FAIL;
const SM_642: u16 = mir2_protocol::messages::SM_DURACHANGE;

fn gate_failure_assert(frames: &[SfFrame], magic_id: u16) {
    assert_eq!(
        sf_count(frames, 911, SM_639),
        1,
        "[{magic_id}] 失败门⇒施法者恰 1 条 639；实得 {:?}",
        b4_seq(frames, 911)
    );
    assert_eq!(
        sf_count(frames, 911, SM_638),
        0,
        "[{magic_id}] 失败门⇒无 638"
    );
    assert_eq!(
        sf_count(frames, 911, SM_642),
        0,
        "[{magic_id}] 失败门⇒不消耗护身符（无 642）"
    );
    assert_eq!(
        sf_count(frames, 911, SM_202),
        0,
        "[{magic_id}] 失败门⇒无 202"
    );
    assert_eq!(
        sf_count(frames, 912, SM_639),
        1,
        "[{magic_id}] 观察者恰 1 条 639"
    );
    assert_eq!(
        sf_count(frames, 912, SM_638),
        0,
        "[{magic_id}] 观察者无 638"
    );
    assert_eq!(
        sf_count(frames, 912, SM_17),
        1,
        "[{magic_id}] :159 的 SM_SPELL 仍已广播（失败门在 switch 内）"
    );
}

fn gate_success_assert(frames: &[SfFrame], magic_id: u16) {
    assert_eq!(
        sf_count(frames, 911, SM_639),
        0,
        "[{magic_id}] 过门⇒无 639；实得 {:?}",
        b4_seq(frames, 911)
    );
    assert_eq!(
        sf_count(frames, 911, SM_638),
        1,
        "[{magic_id}] 过门⇒恰 1 条 638（共享尾）"
    );
    assert_eq!(
        sf_count(frames, 911, SM_642),
        1,
        "[{magic_id}] 过门⇒UseAmulet 的 642 仅自己"
    );
    assert_eq!(
        sf_count(frames, 911, SM_202),
        0,
        "[{magic_id}] dura=600>100 ⇒ 不删除"
    );
    assert_eq!(
        sf_count(frames, 912, SM_638),
        1,
        "[{magic_id}] 观察者收 638（含自己的处理器无自守卫在施法者侧）"
    );
    assert_eq!(
        sf_count(frames, 912, SM_639),
        0,
        "[{magic_id}] 观察者无 639"
    );
    assert_eq!(
        sf_count(frames, 912, SM_17),
        1,
        "[{magic_id}] 观察者恰 1 条 SM_SPELL"
    );
}

/// **T-234**：8 个护身符/失败门（6/13/14/15/16/18/19/36）逐条走生产入口——
/// 无护身符 ⇒ 恰 1 条 639、零世界 RNG 抽、无 638/642/202；有护身符 ⇒ 638+642、无 639、
/// 护身符 600→500。任何一条的护身符门被删都会让失败支红。
#[test]
fn t234_amulet_gate_fail_and_pass_for_eight_magics() {
    // 6：施毒术（CheckAmulet(1,2) ⇒ shape ≤ 2；B4Rig::cast 的 catalog shape=1）
    for (with_amulet, pass) in [(None, false), (Some(600u16), true)] {
        let mut rig = B4Rig::new(b4_magic_info(6, "6"), 2, with_amulet);
        let m = rig.add_monster("m", 11, 10, 80, 10, 0, 0, 0);
        rig.seed(0);
        let draws_before = rig.world.rng.draws();
        rig.cast(6, (11, 10), m);
        let frames = rig.drain();
        if pass {
            gate_success_assert(&frames, 6);
            assert_eq!(
                rig.ground_sessions["caster"].use_items[game_svr::ability::SLOT_ARMRING_L]
                    .as_ref()
                    .map(|it| it.dura),
                Some(500),
                "[6] 护身符 600→500"
            );
        } else {
            gate_failure_assert(&frames, 6);
            assert_eq!(rig.world.rng.draws(), draws_before, "[6] 门不过零抽");
        }
    }

    // 13：灵魂火符（CheckAmulet(1,1) ⇒ shape=5）
    for pass in [false, true] {
        let mut rig = b1_rig(13, 9);
        if !pass {
            rig.ground_sessions.get_mut("caster").unwrap().use_items
                [game_svr::ability::SLOT_ARMRING_L] = None;
        }
        let target = b1_monster(&mut rig, 11, 10, 1, 0);
        let draws_before = rig.world.rng.draws();
        rig.cast(13, (11, 10), target);
        let (frames, _raws) = rig.drain();
        if pass {
            gate_success_assert(&frames, 13);
            assert_eq!(
                rig.ground_sessions["caster"].use_items[game_svr::ability::SLOT_ARMRING_L]
                    .as_ref()
                    .map(|it| it.dura),
                Some(500),
                "[13] 护身符 600→500"
            );
        } else {
            gate_failure_assert(&frames, 13);
            assert_eq!(rig.world.rng.draws(), draws_before, "[13] 门不过零抽");
        }
    }

    // 14/15：幽灵盾/神圣战甲术（13..=19 共享组 CheckAmulet(1,1)）
    for magic_id in [14u16, 15] {
        for pass in [false, true] {
            let mut rig = P2Rig::new(
                magic_id,
                12,
                12,
                pass.then_some(600),
                [0; 4],
                [0, 1000, 1000, 1000],
                8200 + i32::from(magic_id),
            );
            let target = u16::try_from(rig.target).unwrap();
            let draws_before = rig.world.rng.draws();
            rig.cast(magic_id, (12, 12), target);
            let frames = rig.drain_frames();
            if pass {
                gate_success_assert(&frames, magic_id);
                assert_eq!(rig.amulet_dura(), Some(500), "[{magic_id}] 护身符 600→500");
            } else {
                gate_failure_assert(&frames, magic_id);
                assert_eq!(
                    rig.world.rng.draws(),
                    draws_before,
                    "[{magic_id}] 门不过零抽"
                );
            }
        }
    }

    // 16/18/19：捆魔咒/隐身术/集体隐身术（B3 共享组 CheckAmulet(1,1)）
    for magic_id in [16u16, 18, 19] {
        for pass in [false, true] {
            let mut rig = B3Rig::new(magic_id, 2, pass);
            let draws_before = rig.world.rng.draws();
            rig.cast(magic_id, (10, 10), 0);
            let frames = rig.drain();
            if pass {
                gate_success_assert(&frames, magic_id);
                assert_eq!(
                    rig.ground_sessions["caster"].use_items[game_svr::ability::SLOT_ARMRING_L]
                        .as_ref()
                        .map(|it| it.dura),
                    Some(500),
                    "[{magic_id}] 护身符 600→500"
                );
            } else {
                gate_failure_assert(&frames, magic_id);
                assert_eq!(
                    rig.world.rng.draws(),
                    draws_before,
                    "[{magic_id}] 门不过零抽"
                );
            }
        }
    }

    // 36：无极真气（B5；CheckAmulet(1,1) 在 IsProperFriend 之后）
    for (with_amulet, pass) in [(None, false), (Some(600u16), true)] {
        let mut rig = B5Rig::new(b5_magic_info(36), 2, with_amulet);
        rig.seed(0);
        let observer = rig.observer;
        let draws_before = rig.world.rng.draws();
        rig.cast(36, (11, 9), observer);
        let frames = rig.drain();
        if pass {
            gate_success_assert(&frames, 36);
            assert_eq!(rig.amulet_dura(), Some(500), "[36] 护身符 600→500");
        } else {
            gate_failure_assert(&frames, 36);
            assert_eq!(rig.world.rng.draws(), draws_before, "[36] 门不过零抽");
        }
    }
}

/// 显式 MagIdx case 的最小宿主夹具：caster(10,10) + 存档 MagicList + 会话 MP + 空物品目录。
struct ExplicitCaseRig {
    world: mir2_world_bevy::World,
    caster: i32,
    online: OnlineRegistry,
    saves: HashMap<String, SavedHuman>,
    ground_sessions: HashMap<String, SessionGround>,
    magic_table: magics::MagicTable,
    displays: downlink::DisplayTable,
    gates: HashMap<u8, mpsc::UnboundedSender<SimToGate>>,
    rx: mpsc::UnboundedReceiver<SimToGate>,
    catalog: game_svr::ability::StdItemCatalog,
}

impl ExplicitCaseRig {
    fn new(magic_id: u16, mp: u16, magic_level: u8) -> Self {
        let mut world = mir2_world_bevy::World::new(64, 64);
        let caster = world.add_entity(new_player_entity("caster".to_string(), 10, 10));
        world.entities.vitals_mut(caster).unwrap().mp = mp;
        let mut displays = downlink::DisplayTable::new();
        displays.set(
            caster,
            downlink::ActorDisplay::new(4, 0, 111, 0, 0, 255, b"caster".to_vec()),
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
        world.tick();
        let (tx0, rx) = mpsc::unbounded_channel::<SimToGate>();
        let mut gates: HashMap<u8, mpsc::UnboundedSender<SimToGate>> = HashMap::new();
        gates.insert(0, tx0);
        let mut record = stage6_record();
        record.data.magic = Some(vec![Some(record::MagicRcd {
            mag_idx: magic_id,
            level: magic_level,
            magic_key: u16::from(b'm'),
            tran_point: 0,
        })]);
        let mut saves: HashMap<String, SavedHuman> = HashMap::new();
        saves.insert(
            "caster".into(),
            SavedHuman {
                account: "uc".into(),
                record,
                enter_map: "0".into(),
                derived: None,
            },
        );
        let mut sg = spell_session_ground(caster);
        sg.state.wabil.mp = mp;
        sg.state.wabil.max_mp = 1000;
        sg.state.wabil.hp = 100;
        sg.state.wabil.max_hp = 100;
        sg.show_hp = false;
        let mut ground_sessions: HashMap<String, SessionGround> = HashMap::new();
        ground_sessions.insert("caster".into(), sg);
        // spell=40 / level=1 ⇒ GetSpellPoint = Round(40/4 * (1+1)) + 0 = 20。
        let magic_table = magics::MagicTable::new(vec![mir2_data::MagicInfo {
            magic_id,
            effect: 3,
            effect_type: 4,
            spell: 40,
            def_spell: 0,
            train_lv: 3,
            train_level: [99; 4],
            max_train: [1000; 4],
            ..mir2_data::MagicInfo::default()
        }]);
        Self {
            world,
            caster,
            online,
            saves,
            ground_sessions,
            magic_table,
            displays,
            gates,
            rx,
            catalog: game_svr::ability::StdItemCatalog::new(),
        }
    }

    fn cast(&mut self, magic_id: u16, click: (u16, u16), target_actor_id: u16) {
        let pet_cfg = mir2_data::pet_slave::PetSlaveConfig::default();
        let table = game_svr::mongen::MonsterTable::new(Vec::new());
        let strings = game_svr::strings::StringConf::defaults();
        let colors = MsgColors::default();
        handle_spell_cmd_with_magic(
            game_svr::feature::make_long(click.0, click.1),
            magic_id,
            target_actor_id,
            0,
            "caster",
            911,
            &self.online,
            &mut self.world,
            &mut self.saves,
            &mut self.ground_sessions,
            &self.catalog,
            &self.magic_table,
            &pet_cfg,
            8,
            None,
            &table,
            &mut self.displays,
            &self.gates,
            1,
            1,
            2,
            None,
            None,
            &colors,
            &strings,
        );
    }

    fn drain(&mut self) -> (Vec<SfFrame>, Vec<Vec<u8>>) {
        let mut frames = Vec::new();
        let mut raws = Vec::new();
        while let Ok(m) = self.rx.try_recv() {
            match m {
                SimToGate::SendFrame { socket, body } => frames.push((socket, body)),
                SimToGate::SendRaw { payload, .. } => raws.push(payload),
                SimToGate::KickUser { .. } | SimToGate::MarkInWorld { .. } => {}
            }
        }
        (frames, raws)
    }

    fn mp(&self) -> u16 {
        self.ground_sessions["caster"].state.wabil.mp
    }

    fn entity_mp(&self) -> u16 {
        self.world.entities.vitals(self.caster).unwrap().mp
    }
}

/// **T-259 显式 MagIdx**：26/27/38 的 MP 逻辑（足量扣 20 + 53 + 短包；不足不扣/无 53/无短包）；
/// 12/25/34/43 开关不扣 MP；56 按 oracle `MagicArr[56]` 越界剔除（仅 +GD、零帧、MP 不变）。
#[test]
fn t259_explicit_magidx_cases_mp_and_toggles() {
    // 26 烈火剑法 / 38 狂风斩：足量 MP 扣减 + 53 + 短包；不足只出绿字、不扣/不发短包。
    for (magic_id, short) in [(26u16, b"+FIR".as_slice()), (38u16, b"+TWN".as_slice())] {
        let mut rig = ExplicitCaseRig::new(magic_id, 1000, 1);
        rig.cast(magic_id, (11, 10), 0);
        let (frames, raws) = rig.drain();
        assert_eq!(rig.mp(), 980, "[{magic_id}] GetSpellPoint=20 ⇒ 1000→980");
        assert_eq!(rig.entity_mp(), 980, "[{magic_id}] 实体 MP 镜像同步");
        assert_eq!(
            sf_count(&frames, 911, SM_53),
            1,
            "[{magic_id}] HealthSpellChanged 仅自己 1 条"
        );
        assert_eq!(sf_count(&frames, 911, SM_639), 0);
        assert!(
            raws.iter().any(|p| p.as_slice() == short),
            "[{magic_id}] 足量 MP 必须发短包 {short:?}；实得 {raws:?}"
        );

        let mut rig = ExplicitCaseRig::new(magic_id, 10, 1);
        rig.cast(magic_id, (11, 10), 0);
        let (frames, raws) = rig.drain();
        assert_eq!(rig.mp(), 10, "[{magic_id}] MP 10 < 20 ⇒ 不扣");
        assert_eq!(rig.entity_mp(), 10, "[{magic_id}] 实体 MP 不变");
        assert_eq!(sf_count(&frames, 911, SM_53), 0, "[{magic_id}] 不足⇒无 53");
        assert_eq!(
            sf_count(&frames, 911, SM_100),
            1,
            "[{magic_id}] Allow* 绿字仍发"
        );
        assert!(
            !raws.iter().any(|p| p.as_slice() == short),
            "[{magic_id}] 不足⇒无短包 {short:?}"
        );
    }

    // 27 野蛮冲撞：足量扣 MP + 53；不足不扣/无 53。
    {
        let mut rig = ExplicitCaseRig::new(27, 1000, 1);
        rig.cast(27, (101, 101), 0);
        let (frames, _raws) = rig.drain();
        assert_eq!(rig.mp(), 980, "[27] GetSpellPoint=20 ⇒ 1000→980");
        assert_eq!(rig.entity_mp(), 980, "[27] 实体 MP 镜像同步");
        assert_eq!(sf_count(&frames, 911, SM_53), 1, "[27] 足量⇒1 条 53");

        let mut rig = ExplicitCaseRig::new(27, 10, 1);
        rig.cast(27, (101, 101), 0);
        let (frames, _raws) = rig.drain();
        assert_eq!(rig.mp(), 10, "[27] MP 10 < 20 ⇒ 不扣");
        assert_eq!(rig.entity_mp(), 10, "[27] 实体 MP 不变");
        assert_eq!(sf_count(&frames, 911, SM_53), 0, "[27] 不足⇒无 53");
    }

    // 12/25/34/43：纯开关，MP 不变、无 53；首施开、再施关。
    for (magic_id, on, off) in [
        (12u16, b"+LNG".as_slice(), b"+ULNG".as_slice()),
        (25u16, b"+WID".as_slice(), b"+UWID".as_slice()),
        (34u16, b"+CRS".as_slice(), b"+UCRS".as_slice()),
        (43u16, b"+CID".as_slice(), b"+UCID".as_slice()),
    ] {
        let mut rig = ExplicitCaseRig::new(magic_id, 1000, 1);
        rig.cast(magic_id, (11, 10), 0);
        let (frames, raws) = rig.drain();
        assert_eq!(rig.mp(), 1000, "[{magic_id}] 开关臂不扣 MP");
        assert_eq!(sf_count(&frames, 911, SM_53), 0, "[{magic_id}] 开关臂无 53");
        assert!(
            raws.iter().any(|p| p.as_slice() == on),
            "[{magic_id}] 首次应发 {on:?}；实得 {raws:?}"
        );
        rig.cast(magic_id, (11, 10), 0);
        let (frames, raws) = rig.drain();
        assert_eq!(rig.mp(), 1000, "[{magic_id}] 再施仍不扣 MP");
        assert!(
            raws.iter().any(|p| p.as_slice() == off),
            "[{magic_id}] 再施应发 {off:?}；实得 {raws:?}"
        );
        assert_eq!(sf_count(&frames, 911, SM_53), 0);
    }

    // 56：oracle `MagicArr[56]` 越界不入对拍家族；Rust 不入 warrskill arm、也不是 default 支。
    {
        assert!(warrskill::arm(56).is_none());
        assert!(!magicwire::takes_default_dir(56));
        let mut rig = ExplicitCaseRig::new(56, 1000, 1);
        rig.cast(56, (11, 10), 0);
        let (frames, raws) = rig.drain();
        assert_eq!(rig.mp(), 1000, "[56] MP 不变");
        assert!(frames.is_empty(), "[56] 812 无帧；实得 {frames:?}");
        assert!(
            raws.iter().any(|p| p.starts_with(b"+GD/")),
            "[56] 调用方仍回 +GD：{raws:?}"
        );
    }
}

/// **T-259 共享尾**：P2(14/15/31) 与 P3 代表组（B1=13、B2=2、B3=16/18/19、B4=6、B5=36 已在本文件
/// 其它用例命中；此处补 31 的无护身符尾巴与 B2 治愈术尾巴）。
#[test]
fn t259_shared_tail_p2_31_and_p3_b2_fire_once() {
    let mut rig = P2Rig::new(31, 12, 12, None, [0; 4], [0, 1000, 1000, 1000], 9031);
    let target = u16::try_from(rig.target).unwrap();
    rig.cast(31, (12, 12), target);
    let frames = rig.drain_frames();
    assert_eq!(sf_count(&frames, 911, SM_638), 1, "[31] 无护身符仍发 638");
    assert_eq!(sf_count(&frames, 911, SM_639), 0, "[31] 不置 boSpellFail");
    assert_eq!(sf_count(&frames, 911, SM_642), 0, "[31] 不吃护身符");
    assert_eq!(sf_count(&frames, 912, SM_638), 1, "[31] 观察者收 638");
    assert_eq!(rig.amulet_dura(), None);

    let mut rig = b2_rig(2, 2, &[("obs", 12, 11, false, 912)]);
    rig.cast(2, (10, 10), 0);
    let (frames, _raws) = rig.drain();
    assert_eq!(sf_count(&frames, 911, SM_638), 1, "[2] B2 射手共享尾 638");
    assert_eq!(sf_count(&frames, 911, SM_639), 0);
}
