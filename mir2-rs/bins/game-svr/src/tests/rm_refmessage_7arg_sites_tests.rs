//! **卡 `openmir2-rm-refmessage-7arg-sites-20261221` 宿主构造级验收**（T-251，tier L 离线切片）。
//!
//! 只读差分结论：在 base `8e7a6528f` 上，T-251 登记的 9 个 7 参 `SendStruckDelayMsg` 调用点
//! （AttackDirect / Fireball / ExplosionSpider / DoubleCritical / MagCow / SpitSpider /
//! ElectronicScorpion / BoneKing / CowKing）均已由既有卡落地：
//! - 8 个 `RM_REFMESSAGE` 站点走 [`crate::slave::send_struck_delay_msg_7_impl`]（经
//!   `send_struck_delay_msg_refmessage_impl` / `send_struck_delay_msg_attacker_hp_impl`）；
//! - Fireball 走 7 参 `RM_DELAYMAGIC`（600ms，入怪自己的队列，6 参/7 参同形性由 oracle
//!   `FireballMonster.cs:41` 决定）。
//!
//! 本文件把这些已落地条目钉成**宿主生产路径**的构造级牙：经 `tick_world_with_specials`
//! （`World::tick_head` 的 `SimMonsterAi` / `Command` 段）驱动真实攻击，再由宿主
//! [`drain_combat_downlink`] / [`drain_b4_self_deliveries`] 出 `SM_STRUCK(31)`：
//! ① 攻击拍不得有受击者 `SM_STRUCK`（延时层未到点）；
//! ② 恰在 `ceil(delay / 200ms)` 拍后出帧，收件人 = 受击者 + 观察者，帧体逐字节按
//!    `smframe::sm_struck_frame` 口径（hitter = 攻方，mag = 仅 Fireball 为 true）；
//! ③ 再下一拍不重复出帧。
//!
//! 任何调用点的延时被删（改为即时/丢失/错误时长）都会让对应用例红。

use super::*;
use std::collections::HashMap;
use tokio::sync::mpsc;

use mir2_world_bevy::entity::{VisibleBaseObject, VisibleFlag};
use mir2_world_bevy::{AttackSkillInput, EntitySpawn, World, ACTOR_RACE_PLAY};

const SM_STRUCK_IDENT: u16 = mir2_protocol::messages::SM_STRUCK;
const BASE_CLOCK: i64 = 100_000;
const TICK_MS: i64 = 200;
const DISPLAY_FEATURE: i32 = 0x1234;
const DISPLAY_STATUS: i32 = 0x2;
const VICTIM_HP: u16 = 500;

fn ident(body: &[u8]) -> u16 {
    u16::from_le_bytes([body[4], body[5]])
}

fn recog(body: &[u8]) -> i32 {
    i32::from_le_bytes([body[0], body[1], body[2], body[3]])
}

struct Rig {
    world: World,
    displays: downlink::DisplayTable,
    online: OnlineRegistry,
    gates: HashMap<u8, mpsc::UnboundedSender<SimToGate>>,
    rx: mpsc::UnboundedReceiver<SimToGate>,
    sessions: HashMap<String, SessionGround>,
    table: game_svr::mongen::MonsterTable,
    pet_cfg: mir2_data::pet_slave::PetSlaveConfig,
}

impl Rig {
    fn new() -> Self {
        let mut world = World::with_maps(vec![(64, 64)]);
        world.enable_monster_ai();
        world.set_process_monster_interval(0);
        world.enable_refmessage_delay();
        world.clock_ms = BASE_CLOCK;
        world.rng = mir2_shared::rng::RandomNumber::with_seed(20261221);
        let (tx, rx) = mpsc::unbounded_channel::<SimToGate>();
        let mut gates = HashMap::new();
        gates.insert(0, tx);
        Self {
            world,
            displays: downlink::DisplayTable::new(),
            online: OnlineRegistry::new(),
            gates,
            rx,
            sessions: HashMap::new(),
            table: game_svr::mongen::MonsterTable::new(Vec::<mir2_data::models::MonsterInfo>::new()),
            pet_cfg: mir2_data::pet_slave::PetSlaveConfig::default(),
        }
    }

    /// 登记在线玩家（按切片顺序分配 socket 5、6、…）并写展示表。
    fn register_players(&mut self, players: &[(i32, &str)]) {
        let mut entries = Vec::new();
        for (i, (actor_id, name)) in players.iter().enumerate() {
            let socket = 5 + i as i32;
            entries.push(OnlineEntry {
                account: format!("acct{i}"),
                chr_name: (*name).to_string(),
                session_id: (i + 1) as i32,
                gate_idx: 0,
                socket,
                actor_id: *actor_id,
            });
            self.displays.set(
                *actor_id,
                downlink::ActorDisplay::new(
                    4,
                    0,
                    DISPLAY_FEATURE,
                    0,
                    DISPLAY_STATUS,
                    255,
                    name.as_bytes().to_vec(),
                ),
            );
        }
        self.online = OnlineRegistry::from(entries);
    }

    /// 生产宿主同序排水：受击帧（`RM_REFMESSAGE` → `pending_refmessage_frames`）与
    /// 延迟魔法受击（`RM_DELAYMAGIC` → `pending_mag_struck`）。
    fn deliver(&mut self, rec: &mir2_world_bevy::TickRecord) {
        drain_combat_downlink(
            rec,
            &mut self.world,
            &self.displays,
            &self.online,
            &mut self.sessions,
            &self.gates,
        );
        drain_b4_self_deliveries(
            rec,
            &mut self.world,
            &self.online,
            &mut self.displays,
            &mut self.sessions,
            &self.gates,
            7,
            7,
            &[],
        );
    }

    fn tick(&mut self) -> (mir2_world_bevy::TickRecord, Vec<(i32, Vec<u8>)>) {
        let rec = tick_world_with_specials(
            &mut self.world,
            None,
            &self.table,
            None,
            &mut self.displays,
            &self.online,
            &self.gates,
            &self.pet_cfg,
        );
        self.deliver(&rec);
        let mut frames = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            if let SimToGate::SendFrame { body, socket } = ev {
                frames.push((socket, body));
            }
        }
        (rec, frames)
    }
}

fn add_player(world: &mut World, name: &str, x: i32, y: i32) -> i32 {
    let mut e = EntitySpawn::new(0, name.to_string(), x, y);
    e.race = ACTOR_RACE_PLAY;
    e.hp = VICTIM_HP;
    e.max_hp = VICTIM_HP;
    e.speed_point = 10;
    e.ac = 0;
    e.mac = 0;
    world.add_entity(e)
}

fn add_monster(world: &mut World, race: u8, x: i32, y: i32, hp: u16, max_hp: u16, dc: i32) -> i32 {
    let mut e = EntitySpawn::new(0, format!("m{race}"), x, y);
    e.race = race;
    e.hp = hp;
    e.max_hp = max_hp;
    e.dc = dc;
    e.hit_point = 250;
    e.speed_point = 0;
    e.ai.walk_speed = 0;
    e.ai.walk_tick = 0;
    e.ai.attack_tick = 0;
    e.ai.next_hit_time = 2000;
    e.ai.search_enemy_tick = 1_000_000;
    mir2_world_bevy::mongen::apply_monster_class_constants(&mut e, i16::from(race), world.clock_ms);
    // ctor 常量之后仍钉死本测试需要的门：走步到点、攻击到点、不自动索敌/重定向。
    e.ai.walk_speed = 0;
    e.ai.walk_tick = 0;
    e.ai.attack_tick = 0;
    e.ai.next_hit_time = 2000;
    e.ai.search_enemy_tick = 1_000_000;
    world.add_entity(e)
}

fn set_target(world: &mut World, monster: i32, target: i32) {
    let now = world.clock_ms;
    let e = world.entities.get_mut(monster).unwrap();
    e.ai.target_creature = Some(target);
    e.ai.target_focus_tick = now;
}

fn victim_struck_frames(frames: &[(i32, Vec<u8>)], victim: i32) -> Vec<(i32, Vec<u8>)> {
    frames
        .iter()
        .filter(|(_, body)| ident(body) == SM_STRUCK_IDENT && recog(body) == victim)
        .cloned()
        .collect()
}

/// 攻击拍之后逐拍验证：due 前无受击者 `SM_STRUCK`；首拍 `clock >= due` 恰出 victim+observer
/// 各一条且逐字节相符；再下一拍不重复。
fn assert_delayed_struck(
    rig: &mut Rig,
    attack_clock: i64,
    victim: i32,
    attacker: i32,
    mag: bool,
    delay_ms: i64,
    what: &str,
) {
    let due = attack_clock + delay_ms;
    let ticks_after = delay_ms.unsigned_abs().div_ceil(TICK_MS.unsigned_abs());
    let mut prev_clock = attack_clock;
    for step in 1..=ticks_after {
        let (rec, frames) = rig.tick();
        let got = victim_struck_frames(&frames, victim);
        if step < ticks_after {
            assert!(
                rec.clock_ms < due,
                "{what}: 构造前提：第 {step} 拍 clock={} 应 < due={due}",
                rec.clock_ms
            );
            assert!(
                got.is_empty(),
                "{what}: due 前（clock={}）不得出 victim SM_STRUCK",
                rec.clock_ms
            );
        } else {
            assert!(
                prev_clock < due && rec.clock_ms >= due,
                "{what}: due 拍窗口错（prev={prev_clock}, now={}, due={due}）",
                rec.clock_ms
            );
            let mut socks: Vec<i32> = got.iter().map(|(s, _)| *s).collect();
            socks.sort_unstable();
            assert_eq!(
                socks,
                vec![5, 6],
                "{what}: SM_STRUCK 收件人 = 受击者(5) + 观察者(6)"
            );
            let live_hp = rig.world.entities.get(victim).unwrap().hp;
            let damage = u16::try_from(VICTIM_HP - live_hp).unwrap();
            assert!(damage > 0, "{what}: 受击后 HP 必须下降");
            let expect = game_svr::smframe::sm_struck_frame(
                victim,
                live_hp,
                VICTIM_HP,
                damage,
                DISPLAY_FEATURE,
                DISPLAY_STATUS,
                attacker,
                mag,
            );
            for (_, body) in &got {
                assert_eq!(body, &expect, "{what}: SM_STRUCK 逐字节");
            }
        }
        prev_clock = rec.clock_ms;
    }
    // 再下一拍：不得重复出受击者 SM_STRUCK。
    let (rec, frames) = rig.tick();
    assert!(
        victim_struck_frames(&frames, victim).is_empty(),
        "{what}: 到点后再下一拍（clock={}）不得重复出 victim SM_STRUCK",
        rec.clock_ms
    );
}

/// **AttackDirect（`BaseObject.Attack.cs:78`，500ms）**：玩家技能模式 5 的次级命中走 7 参
/// `RM_REFMESSAGE` 500ms；受击者是玩家 ⇒ 由宿主 `drain_combat_downlink` 出 `SM_STRUCK`。
#[test]
fn attack_direct_secondary_struck_is_delayed_500ms_on_host_path() {
    let mut rig = Rig::new();
    let hero = add_player(&mut rig.world, "hero", 5, 5);
    rig.world.entities.get_mut(hero).unwrap().vitals.dc = 0x0A14; // 攻力 20（与 world J12 同）
    rig.world.entities.get_mut(hero).unwrap().ai.dir = 0; // Up
    rig.world.entities.get_mut(hero).unwrap().vitals.hit_point = 10;
    let main = add_monster(&mut rig.world, 80, 5, 6, 500, 500, 0);
    let victim = add_player(&mut rig.world, "victim", 6, 5);
    let observer = add_player(&mut rig.world, "observer", 8, 5);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);
    rig.world.set_attack_skill_train(
        hero,
        AttackSkillInput {
            abil_level: 10,
            skills: vec![mir2_world_bevy::magic::SkillTrainState {
                magic_id: 25,
                level: 0,
                tran_point: 0,
                train_lv: 0,
                train_level: [1, 1, 1, 1],
                max_train: [1_000; 4],
            }],
            ..Default::default()
        },
    );
    rig.world.push_hit_mode(hero, 5);
    rig.world.attack_cmd(hero, main);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "AttackDirect 500ms：攻击拍不得出 SM_STRUCK"
    );
    assert!(
        rig.world.entities.get(victim).unwrap().hp < VICTIM_HP,
        "AttackDirect 必须已命中并即时扣血"
    );
    assert_delayed_struck(
        &mut rig,
        rec1.clock_ms,
        victim,
        hero,
        false,
        500,
        "AttackDirect",
    );
    assert_eq!(
        rig.world.entities.get(observer).unwrap().hp,
        VICTIM_HP,
        "观察者不得被卷入次级命中"
    );
}

/// **DoubleCritical（`DoubleCriticalMonster.cs:67`，300ms）**：`DoubleAttack` 命中玩家目标
/// 走攻方 HP 快照的 7 参 `RM_REFMESSAGE` 300ms。
#[test]
fn double_critical_struck_is_delayed_300ms_on_host_path() {
    let mut rig = Rig::new();
    let m = add_monster(&mut rig.world, 130, 10, 10, 1000, 1000, 5 | (9 << 8));
    let victim = add_player(&mut rig.world, "victim", 10, 9);
    let observer = add_player(&mut rig.world, "observer", 12, 9);
    set_target(&mut rig.world, m, victim);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "DoubleCritical 300ms：攻击拍不得出 SM_STRUCK"
    );
    assert!(
        rig.world.entities.get(victim).unwrap().hp < VICTIM_HP,
        "DoubleCritical 必须命中"
    );
    assert_delayed_struck(
        &mut rig,
        rec1.clock_ms,
        victim,
        m,
        false,
        300,
        "DoubleCritical",
    );
}

/// **SpitSpider（`SpitSpider.cs:43`，300ms）**：`SpitAttack` 命中走攻方 HP 快照的 7 参
/// `RM_REFMESSAGE` 300ms。
#[test]
fn spit_spider_struck_is_delayed_300ms_on_host_path() {
    let mut rig = Rig::new();
    let m = add_monster(&mut rig.world, 82, 10, 10, 1000, 1000, 5 | (9 << 8));
    let victim = add_player(&mut rig.world, "victim", 10, 8);
    let observer = add_player(&mut rig.world, "observer", 14, 8);
    set_target(&mut rig.world, m, victim);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "SpitSpider 300ms：攻击拍不得出 SM_STRUCK"
    );
    assert!(
        rig.world.entities.get(victim).unwrap().hp < VICTIM_HP,
        "SpitSpider 必须命中"
    );
    assert_delayed_struck(&mut rig, rec1.clock_ms, victim, m, false, 300, "SpitSpider");
}

/// **ExplosionSpider（`ExplosionSpider.cs:40`，700ms）**：自爆 `VisibleActors` 命中玩家走
/// 7 参 `RM_REFMESSAGE` 700ms。
#[test]
fn explosion_spider_struck_is_delayed_700ms_on_host_path() {
    let mut rig = Rig::new();
    let m = add_monster(&mut rig.world, 117, 10, 10, 1000, 1000, 2 | (7 << 8));
    rig.world
        .entities
        .get_mut(m)
        .unwrap()
        .ai
        .explosion_make_time = BASE_CLOCK;
    let victim = add_player(&mut rig.world, "victim", 11, 10);
    let observer = add_player(&mut rig.world, "observer", 13, 10);
    rig.world
        .entities
        .map_binding_mut(m)
        .unwrap()
        .visible_actors = vec![VisibleBaseObject {
        target: victim,
        flag: VisibleFlag::Show,
    }];
    set_target(&mut rig.world, m, victim);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "ExplosionSpider 700ms：自爆拍不得出 SM_STRUCK"
    );
    // `DoSelfExplosion` 置 HP=0；随后同 tick 的 `BaseObject.Run` 恢复段按 `MaxHP/75+1`
    // 把 0 抬到 14（宿主 tick 的既有恢复口径）⇒ 构造级只断言自毁后 HP 贴近 0。
    assert!(
        rig.world.entities.get(m).unwrap().hp < 100,
        "DoSelfExplosion 必自毁（HP 贴近 0；实得 {}）",
        rig.world.entities.get(m).unwrap().hp
    );
    assert!(
        rig.world.entities.get(victim).unwrap().hp < VICTIM_HP,
        "ExplosionSpider 必须命中 VisibleActors"
    );
    assert_delayed_struck(
        &mut rig,
        rec1.clock_ms,
        victim,
        m,
        false,
        700,
        "ExplosionSpider",
    );
}

/// **MagCow（`MagCowMonster.cs:27`，300ms）**：`MagicAttack` 命中前格玩家走收件人 HP 快照的
/// 7 参 `RM_REFMESSAGE` 300ms。
#[test]
fn mag_cow_struck_is_delayed_300ms_on_host_path() {
    let mut rig = Rig::new();
    let m = add_monster(&mut rig.world, 91, 10, 10, 1000, 1000, 5 | (9 << 8));
    let victim = add_player(&mut rig.world, "victim", 11, 10);
    let observer = add_player(&mut rig.world, "observer", 13, 10);
    set_target(&mut rig.world, m, victim);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "MagCow 300ms：攻击拍不得出 SM_STRUCK"
    );
    assert!(
        rig.world.entities.get(victim).unwrap().hp < VICTIM_HP,
        "MagCow 必须命中"
    );
    assert_delayed_struck(&mut rig, rec1.clock_ms, victim, m, false, 300, "MagCow");
}

/// **ElectronicScorpion（`ElectronicScolpionMon.cs:28`，200ms）**：`LightingAttack` 命中走
/// 7 参 `RM_REFMESSAGE` 200ms；攻击拍无 `SM_STRUCK`，下一拍（+200ms）出且不重复。
#[test]
fn electronic_scorpion_struck_is_delayed_200ms_on_host_path() {
    let mut rig = Rig::new();
    // HP == MaxHP/2 ⇒ UseMagic=false；目标 nx==2 满足 `nX == 2` 门。
    let m = add_monster(&mut rig.world, 200, 10, 10, 100, 200, 5 | (9 << 8));
    rig.world.entities.get_mut(m).unwrap().vitals.mp = 2;
    let victim = add_player(&mut rig.world, "victim", 12, 10);
    let observer = add_player(&mut rig.world, "observer", 14, 10);
    set_target(&mut rig.world, m, victim);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "ElectronicScorpion 200ms：攻击拍不得出 SM_STRUCK"
    );
    assert!(
        rig.world.entities.get(victim).unwrap().hp < VICTIM_HP,
        "LightingAttack 必须命中"
    );
    assert_delayed_struck(
        &mut rig,
        rec1.clock_ms,
        victim,
        m,
        false,
        200,
        "ElectronicScorpion",
    );
}

/// **BoneKing（`BoneKingMonster.cs` → `AnimalObject.HitMagAttackTarget`，200ms）**：攻击走
/// `HitMagAttackTarget` 的 7 参 `RM_REFMESSAGE` 200ms；攻击拍无 `SM_STRUCK`，下一拍出。
#[test]
fn bone_king_struck_is_delayed_200ms_on_host_path() {
    let mut rig = Rig::new();
    let m = add_monster(&mut rig.world, 134, 10, 10, 1000, 1000, 5 | (9 << 8));
    let victim = add_player(&mut rig.world, "victim", 11, 10);
    let observer = add_player(&mut rig.world, "observer", 13, 10);
    set_target(&mut rig.world, m, victim);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "BoneKing 200ms：攻击拍不得出 SM_STRUCK"
    );
    assert!(
        rig.world.entities.get(victim).unwrap().hp < VICTIM_HP,
        "BoneKing 必须命中"
    );
    assert_delayed_struck(&mut rig, rec1.clock_ms, victim, m, false, 200, "BoneKing");
}

/// **CowKing（`CowKingMonster.cs` → `HitMagAttackTarget`，200ms）**：`GetAttackPower` 后
/// 半物理半魔法 `HitMagAttackTarget` 的 7 参 `RM_REFMESSAGE` 200ms；攻击拍无，下一拍出。
#[test]
fn cow_king_struck_is_delayed_200ms_on_host_path() {
    let mut rig = Rig::new();
    // Lo=13、Hi=5（Abs 差 8）；半物理/半魔法各整除。
    let m = add_monster(&mut rig.world, 92, 10, 10, 700, 700, (5 << 8) | 13);
    let victim = add_player(&mut rig.world, "victim", 11, 10);
    let observer = add_player(&mut rig.world, "observer", 13, 10);
    set_target(&mut rig.world, m, victim);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "CowKing 200ms：攻击拍不得出 SM_STRUCK"
    );
    assert!(
        rig.world.entities.get(victim).unwrap().hp < VICTIM_HP,
        "CowKing 必须命中"
    );
    assert_delayed_struck(&mut rig, rec1.clock_ms, victim, m, false, 200, "CowKing");
}

/// **Fireball（`FireballMonster.cs:41`，600ms，7 参 `RM_DELAYMAGIC`）**：施法拍对前格 pose
/// 即时扣血、无 `SM_STRUCK`；600ms 到点后宿主 b4 排水出魔攻受击帧（`mag = true`）。
#[test]
fn fireball_struck_is_delayed_600ms_on_host_path() {
    let mut rig = Rig::new();
    let m = add_monster(&mut rig.world, 215, 10, 10, 1000, 1000, 10 | (10 << 8));
    {
        let e = rig.world.entities.get_mut(m).unwrap();
        e.vitals.anti_magic = 1;
        e.ai.target_x = 12;
        e.ai.target_y = 10;
        e.ai.dir = mir2_world_bevy::magic::DIR_RIGHT;
    }
    // `FireballMonster` ctor 把 SpellTick 置为落图时刻；照 oracle 装置置 0 以过施法门。
    rig.world.entities.recovery_mut(m).unwrap().spell_tick = 0;
    let pose = add_player(&mut rig.world, "pose", 11, 10);
    rig.world.entities.get_mut(pose).unwrap().vitals.mac = 5 | (5 << 8);
    let victim = add_player(&mut rig.world, "victim", 12, 10);
    let observer = add_player(&mut rig.world, "observer", 14, 10);
    set_target(&mut rig.world, m, victim);
    rig.register_players(&[(victim, "victim"), (observer, "observer")]);

    let (rec1, frames1) = rig.tick();
    assert_eq!(rec1.clock_ms, BASE_CLOCK + TICK_MS);
    assert!(
        victim_struck_frames(&frames1, victim).is_empty(),
        "Fireball 600ms：施法拍不得出 SM_STRUCK"
    );
    assert_eq!(
        rig.world.entities.get(pose).unwrap().hp,
        VICTIM_HP - 5,
        "Fireball 施法拍必须即时对 pose 造成 10-5=5 伤害"
    );
    assert_eq!(
        rig.world.entities.get(victim).unwrap().hp,
        VICTIM_HP,
        "MagicStruck 到点前目标不得掉血"
    );
    assert_delayed_struck(&mut rig, rec1.clock_ms, victim, m, true, 600, "Fireball");
}
