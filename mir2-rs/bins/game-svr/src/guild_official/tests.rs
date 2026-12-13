//! T-138 判据：`@requestcastlewarnow<n>`（oracle `GuildOfficial.ReQuestCastleWar`，
//! `src/GameSrv/Npc/GuildOfficial.cs:206-239`）。
//!
//! 全部经**生产入口** [`super::handle_select`]（`CM_MERCHANTDLGSELECT` 命中固定 NPC 的
//! `GuildOfficial.UserSelect` 臂），不直接调 `request_castle_war`（`str_to_int` /
//! `castle_war_index` 另有直调单测钉 .NET `int.TryParse` 语义）。
//!
//! **T-333 反向（卡 `openmir2-castle-request-war`，2026-12-06）**：oracle 成功支原落在接口桩
//! `UserCastle.AddAttackerInfo(IGuild)` 的 `throw new NotImplementedException()`（`UserCastle.cs:670-673`）
//! 上被 `UserSelect` 的 catch 吞 ⇒ **零帧、零扣件、零战表、零落盘**（原 T-38/T-138 照搬）。
//! 本卡改为真实 `AddAttackerInfo(GuildInfo)` 链（战表登记 + `SaveAttackSabukWall` + SS_212 +
//! 扣件 + `~@request_ok`）；成功支的牙见 `t333_master_with_piece_registers_attacker_and_consumes_item`。

use std::collections::HashMap;

use game_svr::ability::StdItemCatalog;
use game_svr::bag::BagItem;
use game_svr::downlink::{self, DisplayTable};
use game_svr::npc::{SayMsg, SendMsg};
use mir2_data::guild::GuildFileSections;
use mir2_protocol::messages;
use mir2_world_bevy::castle::{CastleSiegeConfig, GuildId, UserCastle};
use tokio::sync::mpsc;

use crate::guild_runtime::GuildMsgCfg;
use crate::{OnlineRegistry, SessionGround, ShopSession, SimToGate};

use super::FixedNpcScript;

/// 本卡只判「标签派发 + 副作用」，脚本说词由 T-137 的判据覆盖 ⇒ 空脚本桩。
struct EmptyScript;

impl FixedNpcScript for EmptyScript {
    fn goto_label(
        &mut self,
        _sg: &mut SessionGround,
        _ss: &mut ShopSession,
        _npc_actor_id: i32,
        _label: &str,
        _bo_ext_jmp: bool,
        _world: &mir2_world_bevy::World,
        _guilds: &mir2_world_bevy::GuildManager,
    ) -> (Vec<SayMsg>, Vec<SendMsg>, Vec<usize>) {
        (Vec::new(), Vec::new(), Vec::new())
    }
}

struct Fixture {
    world: mir2_world_bevy::World,
    npc_id: i32,
    online: OnlineRegistry,
    sessions: HashMap<String, SessionGround>,
    shop_sessions: HashMap<String, ShopSession>,
    displays: DisplayTable,
    guilds: mir2_world_bevy::GuildManager,
    /// `SaveAttackSabukWall` 的落盘通道（`None` = 不落盘，仅登记）。
    castle_store: Option<crate::castle::CastleStore>,
    guild_cfg: mir2_world_bevy::GuildConfig,
    guild_msg_cfg: GuildMsgCfg,
    castle_cfg: mir2_data::guild_castle::GuildCastleConfig,
    sections: GuildFileSections,
    catalog: StdItemCatalog,
    gates: HashMap<u8, mpsc::UnboundedSender<SimToGate>>,
    rx: mpsc::UnboundedReceiver<SimToGate>,
}

impl Fixture {
    fn new() -> Self {
        let world = mir2_world_bevy::World::new(32, 32);
        let (tx, rx) = mpsc::unbounded_channel::<SimToGate>();
        let mut gates: HashMap<u8, mpsc::UnboundedSender<SimToGate>> = HashMap::new();
        gates.insert(0, tx);
        let mut f = Self {
            world,
            npc_id: 0,
            online: crate::OnlineRegistry::new(),
            sessions: HashMap::new(),
            shop_sessions: HashMap::new(),
            displays: DisplayTable::new(),
            guilds: mir2_world_bevy::GuildManager::new(),
            castle_store: None,
            guild_cfg: mir2_world_bevy::GuildConfig::default(),
            guild_msg_cfg: GuildMsgCfg {
                show_pre_fix_msg: false,
                prefix: String::new(),
                f_color: 0xDB,
                b_color: 0xFF,
            },
            castle_cfg: mir2_data::guild_castle::GuildCastleConfig::default(),
            sections: GuildFileSections::oracle_defaults(),
            catalog: StdItemCatalog::new(),
            gates,
            rx,
        };
        let zuma = f.castle_cfg.zuma_piece.clone();
        f.catalog.insert(
            42,
            mir2_data::StdItem {
                name: zuma,
                ..mir2_data::StdItem::default()
            },
        );
        f.add_player("hero", 1, 10, 10, 901);
        f.npc_id = f
            .world
            .spawn_npc(mir2_world_bevy::npc::NpcSpawn {
                name: "比奇国王".to_string(),
                x: 11,
                y: 10,
                map_id: 0,
                state: mir2_world_bevy::npc::NpcState {
                    npc_type: mir2_world_bevy::npc::NPC_TYPE_GUILD_OFFICIAL,
                    ..Default::default()
                },
            })
            .expect("固定 NPC 入世界");
        // 两座城：下标 0 / 1（判「下标解析」用）。
        for name in ["沙巴克", "沙巴克二"] {
            f.world
                .castles
                .push(UserCastle::new(name, CastleSiegeConfig::default()));
        }
        // `LableIsCanJmp`（`PlayObject.Base.cs:2814-2828`）第二支：说词里的
        // `<城名/@requestcastlewarnow{i}>` 会进 `CanJmpScriptLableMap`（`GetVariableText`，
        // `GuildOfficial.cs:24-37`）。夹具直接放行本卡用到的标签（含大小写变体）。
        f.shop_sessions
            .entry("hero".to_string())
            .or_default()
            .can_jmp_labels = [
            "@requestcastlewarnow",
            "@requestcastlewarnow0",
            "@requestcastlewarnow1",
            "@requestcastlewarnowabc",
            "@requestcastlewarnow-1",
            "@requestcastlewarnow 1",
            "@requestcastlewarnow+1",
            "@requestcastlewarnow9",
            "@REQUESTCASTLEWARNOW1",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        f
    }

    fn add_player(&mut self, name: &str, actor_id: i32, x: i32, y: i32, socket: i32) {
        let mut e = mir2_world_bevy::EntitySpawn::new(actor_id, name, x, y);
        e.race = mir2_world_bevy::ACTOR_RACE_PLAY;
        self.world.add_entity(e);
        let sg = crate::tests::test_session_ground(actor_id);
        self.sessions.insert(name.to_string(), sg);
        self.displays.set(
            actor_id,
            downlink::ActorDisplay::new(0, 0, 0, 0, 0, 255, name.as_bytes().to_vec()),
        );
        self.online.push(crate::OnlineEntry {
            account: format!("u-{name}"),
            chr_name: name.to_string(),
            session_id: actor_id,
            gate_idx: 0,
            socket,
            actor_id,
        });
    }

    /// `PlayObject.MyGuild` / `GuildRankNo`（`IsGuildMaster` 的两项，`PlayObject.cs:4402-4405`）。
    fn set_guild(&mut self, name: Option<&str>, rank_no: i16) {
        let sg = self.sessions.get_mut("hero").unwrap();
        sg.guild.guild_name = name.map(str::to_string);
        sg.guild.rank_no = rank_no;
        sg.guild.rank_name = if rank_no == 1 {
            "掌门人".to_string()
        } else {
            "行会成员".to_string()
        };
    }

    /// 把第 `idx` 座城挂成 `guild` 的城（`MasterGuild` + `OwnGuild`；`IsMember` 的数据面）。
    fn set_member_castle(&mut self, idx: usize, guild: &str) {
        let c = &mut self.world.castles[idx];
        c.master_guild = Some(GuildId(1));
        c.own_guild = Some(guild.to_string());
    }

    fn give_zuma_piece(&mut self) {
        self.sessions
            .get_mut("hero")
            .unwrap()
            .state
            .item_list
            .push(BagItem {
                make_index: 77,
                index: 42,
                dura: 10,
                dura_max: 10,
                desc: [0; 14],
            });
    }

    fn bag_len(&self) -> usize {
        self.sessions["hero"].state.item_list.len()
    }

    fn call(&mut self, tail: &str) {
        let mut script = EmptyScript;
        self.call_with_script(tail, &mut script);
    }

    fn call_with_script(&mut self, tail: &str, script: &mut dyn FixedNpcScript) {
        super::handle_select(
            self.npc_id,
            Some(tail),
            "hero",
            901,
            &self.online,
            &mut self.sessions,
            &mut self.shop_sessions,
            &self.displays,
            &mut self.world,
            &mut self.guilds,
            None,
            self.castle_store.as_ref(),
            &self.sections,
            &self.guild_cfg,
            &self.guild_msg_cfg,
            &self.castle_cfg,
            0,
            12,
            (255, 56),
            &self.gates,
            &self.catalog,
            1_000,
            script,
        );
    }

    fn drain(&mut self) -> Vec<(i32, Vec<u8>)> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            if let SimToGate::SendFrame { socket, body } = ev {
                out.push((socket, body));
            }
        }
        out
    }
}

fn ident(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[4], b[5]])
}

fn recog(b: &[u8]) -> i32 {
    i32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// `EDCode.EncodeString(GBK)` 的逆：6-bit 解码 → GBK 文本。
fn tail_text(b: &[u8]) -> String {
    let raw = mir2_protocol::edcode::decode(&b[12..]);
    let (text, _, _) = encoding_rs::GBK.decode(&raw);
    text.into_owned()
}

/// 英雄自己收到的 `SM_SYSMESSAGE` 说词（按出帧序，含 `Recog`）。
fn sys_msgs(frames: &[(i32, Vec<u8>)]) -> Vec<(i32, String)> {
    frames
        .iter()
        .filter(|(s, b)| *s == 901 && ident(b) == messages::SM_SYSMESSAGE)
        .map(|(_, b)| (recog(b), tail_text(b)))
        .collect()
}

/// 判据 1：**非会长**（无行会 / 有会但 rank != 1）⇒ 单条「你的请求被取消!!!」，零写入。
///
/// 牙：删掉 `request_castle_war` 的 `!is_guild_master` 早退（把非掌门当掌门）⇒ 两支都变成
/// 「你没有祖玛头像!!!」或成功支零帧 ⇒ 说词断言红。
#[test]
fn t138_non_master_is_cancelled() {
    // ① 无行会。
    let mut f = Fixture::new();
    f.set_guild(None, 0);
    f.call("@requestcastlewarnow0");
    let msgs = sys_msgs(&f.drain());
    assert_eq!(msgs, vec![(1, "你的请求被取消!!!".to_string())]);
    assert_eq!(f.bag_len(), 0, "非会长不扣件");
    assert!(f.world.castles.iter().all(|c| c.attack_war_list.is_empty()));

    // ② 有行会但 rank != 1（`IsGuildMaster` 的第二项）。
    let mut f = Fixture::new();
    f.set_guild(Some("A"), 99);
    f.call("@requestcastlewarnow0");
    let msgs = sys_msgs(&f.drain());
    assert_eq!(msgs, vec![(1, "你的请求被取消!!!".to_string())]);
    assert_eq!(f.bag_len(), 0);
    assert!(f.world.castles.iter().all(|c| c.attack_war_list.is_empty()));
}

/// 判据 2：**已是成员**（`Castle.IsMember(PlayObject)` 真）⇒ 同样「你的请求被取消!!!」+ 零写入。
///
/// 牙：去掉 `castle.is_member_name(...)` 门 ⇒ 变成「你没有祖玛头像!!!」⇒ 红。
#[test]
fn t138_member_is_cancelled() {
    let mut f = Fixture::new();
    f.set_guild(Some("A"), 1);
    f.set_member_castle(0, "A");
    f.give_zuma_piece();
    f.call("@requestcastlewarnow0");
    let msgs = sys_msgs(&f.drain());
    assert_eq!(msgs, vec![(1, "你的请求被取消!!!".to_string())]);
    assert_eq!(f.bag_len(), 1, "成员申请不扣件");
    assert!(f.world.castles[0].attack_war_list.is_empty());
}

/// 判据 3：**掌门 + 非成员 + 无申请令** ⇒ 「你没有祖玛头像!!!」（`CheckItems(ZumaPiece)` 空），
/// 零写入。
///
/// 牙：把 `CheckItems` 判空写反 / 改成恒 Some ⇒ 说词变成功支（零帧）⇒ 红。
#[test]
fn t138_without_zuma_piece_reports_missing() {
    let mut f = Fixture::new();
    f.set_guild(Some("A"), 1);
    let zuma = f.castle_cfg.zuma_piece.clone();
    f.call("@requestcastlewarnow1");
    let msgs = sys_msgs(&f.drain());
    assert_eq!(msgs, vec![(1, format!("你没有{zuma}!!!"))]);
    assert_eq!(f.bag_len(), 0);
    assert!(f.world.castles.iter().all(|c| c.attack_war_list.is_empty()));
}

/// 判据 4（**T-333 反向**）：掌门 + 非成员 + **有申请令** ⇒ 真实 `AddAttackerInfo(GuildInfo)`
/// （`UserCastle.cs:998-1014`）：战表登记（`GuildId` = FNV 稳定映射、`AttackDate` = 今日，
/// 照搬 `AddDateTimeOfDay` 忽略天数的怪行为）+ `SaveAttackSabukWall`（本夹具无 store ⇒ WRN
/// 跳过，生产路径由 `lib.rs` 的 `castle_store` 落盘）+ SS_212 日志；随后扣件
/// （`SendDelItems` 直发 202 + `DelBagItem` 命中 ⇒ 622）与 `GotoLable("~@request_ok")`
/// （空脚本桩零说词）。
///
/// 牙：① 把 `add_attacker_info` 换回 no-op（原 N1 照搬）⇒ 战表为空 ⇒ 红；
/// ② `GuildId` 换成运行期下标 ⇒ 战表 id 断言红；③ 把扣件挪到登记**之前** ⇒
/// 重复申请用例（判据 5）里第二件被误扣 ⇒ 红。
#[test]
fn t333_master_with_piece_registers_attacker_and_consumes_item() {
    let mut f = Fixture::new();
    f.set_guild(Some("A"), 1);
    f.give_zuma_piece();
    let local = chrono::Local::now();
    let today = mir2_world_bevy::castle::CastleDate::new(
        chrono::Datelike::year(&local),
        chrono::Datelike::month(&local),
        chrono::Datelike::day(&local),
    );
    f.call("@requestcastlewarnow1");
    let frames = f.drain();
    let list = &f.world.castles[1].attack_war_list;
    assert_eq!(list.len(), 1, "AttackWarList 登记一条");
    assert_eq!(list[0].guild_name, "A");
    assert_eq!(
        list[0].guild,
        crate::castle::guild_id_of_name("A"),
        "FNV 稳定映射（不是运行期下标）"
    );
    assert_eq!(
        list[0].attack_date, today,
        "申请日 = 今日（`AddDateTimeOfDay` 忽略天数，照搬）"
    );
    assert_eq!(f.bag_len(), 0, "申请令已扣");
    assert!(sys_msgs(&frames).is_empty(), "成功支无 100 红字");
    let idents: Vec<u16> = frames.iter().map(|(_, b)| ident(b)).collect();
    assert!(
        idents.contains(&messages::SM_DELITEM),
        "SendDelItems 直发 202：{idents:?}"
    );
    assert!(
        idents.contains(&messages::SM_WEIGHTCHANGED),
        "DelBagItem 命中 ⇒ 622：{idents:?}"
    );
}

/// 判据 5（**T-333 原子性**）：同会**重复申请** ⇒ `InAttackerList` 命中 ⇒ `add_attacker_info`
/// 返回 false ⇒ 红「你现在无法请求攻城!!!」，**第二件申请令不扣**、战表不重复登记。
///
/// 牙：把扣件挪到登记之前 ⇒ 第二件被误扣 ⇒ `bag_len` 断言红；把 false 支改成静默 ⇒ 红字红。
#[test]
fn t333_duplicate_request_rejected_without_consuming_item() {
    let mut f = Fixture::new();
    f.set_guild(Some("A"), 1);
    f.give_zuma_piece();
    f.call("@requestcastlewarnow1");
    assert_eq!(f.world.castles[1].attack_war_list.len(), 1);
    let _ = f.drain();
    // 再给一件申请令，同会再次申请（已在 AttackWarList）。
    f.give_zuma_piece();
    f.call("@requestcastlewarnow1");
    let msgs = sys_msgs(&f.drain());
    assert_eq!(msgs, vec![(1, "你现在无法请求攻城!!!".to_string())]);
    assert_eq!(f.bag_len(), 1, "登记失败不扣件（原子性）");
    assert_eq!(f.world.castles[1].attack_war_list.len(), 1, "不重复登记");
    assert!(
        f.world.castles[0].attack_war_list.is_empty(),
        "他城不受影响"
    );
}

/// 判据 6（**T-333 落盘**）：`SaveAttackSabukWall()` 当场写 `AttackSabukWall.txt`——宿主
/// `CastleStore` 传入时由 `castle::CastleStore::save_attack` 落盘（oracle `StringList.SaveToFile`
/// 只写**已存在**的文件 ⇒ 与部署件同形预置空文件），行格式 = `<会名>       "<yyyy-MM-dd>"`。
///
/// 牙：把 `SaveAttackSabukWall` 事件排水删掉 ⇒ 文件仍为空 ⇒ 红。
#[test]
fn t333_save_attack_sabuk_wall_writes_store_file() {
    let root = std::env::temp_dir().join(format!("t333-attack-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Castle")).expect("建夹具目录");
    std::fs::write(root.join("Castle/AttackSabukWall.txt"), b"").expect("预置申请表");
    let loader = mir2_envir::MapLoader::new(&root, "Map", "Envir");
    let store_cfg = mir2_data::guild_castle::GuildCastleConfig {
        castle_dir: "Castle".to_string(),
        ..mir2_data::guild_castle::GuildCastleConfig::default()
    };
    let store = crate::castle::CastleStore::from_loader(&loader, &store_cfg, 0);
    let mut f = Fixture::new();
    f.set_guild(Some("A"), 1);
    f.give_zuma_piece();
    f.castle_store = Some(store);
    f.call("@requestcastlewarnow1");
    let saved = std::fs::read(root.join("Castle/AttackSabukWall.txt")).expect("申请表已写");
    let text = mir2_envir::text::decode_text(&saved);
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    assert!(
        text.contains(&format!("A       \"{today}")),
        "申请表行 = `<会>       \"<日期>…\"`，实得 {text:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 记录 `GotoLable` 的脚本桩：只对 `~@request_ok` 产一条说词（部署件 `[~@request_ok]` 首页
/// 说词的替换品；真实说词/变量展开由 T-137 的脚本引擎判据覆盖）。
struct RequestOkScript {
    seen: Vec<String>,
}

impl FixedNpcScript for RequestOkScript {
    fn goto_label(
        &mut self,
        _sg: &mut SessionGround,
        _ss: &mut ShopSession,
        npc_actor_id: i32,
        label: &str,
        _bo_ext_jmp: bool,
        _world: &mir2_world_bevy::World,
        _guilds: &mir2_world_bevy::GuildManager,
    ) -> (Vec<SayMsg>, Vec<SendMsg>, Vec<usize>) {
        self.seen.push(label.to_string());
        if label == "~@request_ok" {
            (
                vec![SayMsg {
                    npc_name: "比奇国王".to_string(),
                    raw_msg: "你的请求被许可".to_string(),
                    text: "比奇国王/你的请求被许可".to_string(),
                    priority: false,
                    npc_actor_id,
                }],
                Vec::new(),
                Vec::new(),
            )
        } else {
            (Vec::new(), Vec::new(), Vec::new())
        }
    }
}

/// 判据 4b（**T-333 goto**）：成功支末尾 `GotoLable(PlayObject, this.ActorId, "~@request_ok")`
/// （`GuildOfficial.cs:224`）——说词经 `queue_script_output` 入队 ⇒ `SM_MERCHANTSAY(643)`。
///
/// 牙：删掉 `request_castle_war` 末尾的 goto 调用 ⇒ 说词帧消失 + `seen` 不含标签 ⇒ 红。
#[test]
fn t333_request_ok_goto_emits_say() {
    let mut f = Fixture::new();
    f.set_guild(Some("A"), 1);
    f.give_zuma_piece();
    let mut script = RequestOkScript { seen: Vec::new() };
    f.call_with_script("@requestcastlewarnow1", &mut script);
    assert!(
        script.seen.iter().any(|l| l == "~@request_ok"),
        "成功支必须 goto `~@request_ok`，实得 {:?}",
        script.seen
    );
    let frames = f.drain();
    assert!(
        frames
            .iter()
            .any(|(_, b)| ident(b) == messages::SM_MERCHANTSAY),
        "说词入队 ⇒ SM_MERCHANTSAY(643)"
    );
}

/// 判据 5：**下标解析**（`StrToInt(sIndex,-1)` + `<0` 归 0 + `GetCastle` 越界）。
///
/// 城 0 = 玩家行会 A 的城（成员 ⇒ 「取消」），城 1 = 无主（掌门 ⇒ 「没有祖玛头像!!!」）⇒
/// 说词本身就是下标解析的可观测读数。
///
/// 牙：`castle_war_index` 恒返 0 ⇒ `…1`/`… 1`/`…+1` 三条红；去掉 `<0` 归 0 ⇒ `…-1` 红
/// （越界 ⇒ NRE ⇒ 零帧）；`str_to_int` 去掉 `trim()` ⇒ `… 1` 红（Rust `parse` 不认首尾空白）。
#[test]
fn t138_index_parsing_through_production_path() {
    fn one(tail: &str) -> Vec<String> {
        let mut f = Fixture::new();
        f.set_guild(Some("A"), 1);
        f.set_member_castle(0, "A");
        f.call(tail);
        sys_msgs(&f.drain()).into_iter().map(|(_, t)| t).collect()
    }
    let cancel = vec!["你的请求被取消!!!".to_string()];
    let missing = vec!["你没有祖玛头像!!!".to_string()];

    assert_eq!(
        one("@requestcastlewarnow"),
        cancel,
        "空后缀 = StrToInt 失败 ⇒ -1 ⇒ 0"
    );
    assert_eq!(one("@requestcastlewarnow0"), cancel, "显式 0");
    assert_eq!(one("@requestcastlewarnow1"), missing, "显式 1 命中第二座城");
    assert_eq!(one("@requestcastlewarnowabc"), cancel, "非数字 ⇒ -1 ⇒ 0");
    assert_eq!(one("@requestcastlewarnow-1"), cancel, "负数 ⇒ 归 0");
    assert_eq!(
        one("@requestcastlewarnow 1"),
        missing,
        "首尾空白（int.TryParse AllowLeadingWhite）"
    );
    assert_eq!(
        one("@requestcastlewarnow+1"),
        missing,
        "前导 +（AllowLeadingSign）"
    );
    assert_eq!(
        one("@REQUESTCASTLEWARNOW1"),
        missing,
        "CompareLStr 前缀匹配大小写不敏感"
    );
    // 越界 + 掌门 ⇒ `Castle == null` ⇒ `IsMember` NRE 被吞 ⇒ 零帧。
    assert!(one("@requestcastlewarnow9").is_empty(), "越界 ⇒ NRE ⇒ 零帧");
}

/// 判据 5b：越界 + **非掌门** ⇒ 走短路（`IsGuildMaster() && …` 第一项为假）⇒ 仍是「取消」
/// 而不是 NRE 零帧。
#[test]
fn t138_out_of_range_non_master_still_cancelled() {
    let mut f = Fixture::new();
    f.set_guild(None, 0);
    f.call("@requestcastlewarnow9");
    let msgs = sys_msgs(&f.drain());
    assert_eq!(msgs, vec![(1, "你的请求被取消!!!".to_string())]);
}

/// 判据 5c：`StrToInt` / `castle_war_index` 的直调单测（.NET `int.TryParse` 口径）。
#[test]
fn t138_str_to_int_and_index_semantics() {
    assert_eq!(super::str_to_int("3", -1), 3);
    assert_eq!(
        super::str_to_int(" 3 ", -1),
        3,
        "AllowLeadingWhite/TrailingWhite"
    );
    assert_eq!(super::str_to_int("+3", -1), 3, "AllowLeadingSign");
    assert_eq!(super::str_to_int("-3", -1), -3);
    assert_eq!(super::str_to_int("", -1), -1);
    assert_eq!(super::str_to_int("abc", -1), -1);
    assert_eq!(super::str_to_int("3.0", -1), -1, "不接受小数点");
    assert_eq!(
        super::str_to_int("2147483648", -1),
        -1,
        "溢出 ⇒ TryParse false"
    );

    assert_eq!(super::castle_war_index("", 2), Some(0));
    assert_eq!(super::castle_war_index("abc", 2), Some(0));
    assert_eq!(super::castle_war_index("-5", 2), Some(0));
    assert_eq!(super::castle_war_index("1", 2), Some(1));
    assert_eq!(
        super::castle_war_index("2", 2),
        None,
        "越界 ⇒ GetCastle null"
    );
    assert_eq!(super::castle_war_index("0", 0), None, "无城 ⇒ null");
}

/// **I-1（reviewer-5）/ T-207：出队序按「每个 `PlayObject` 一条 `MsgQueue`」分组建堆**。
///
/// oracle `MsgQueue` = `PriorityQueue<SendMessage, byte>` 的**实例**字段（`ActorEntity.cs:16`）
/// ⇒ 每个收件人一条四叉堆，同优先级出队不是入队序；**不同收件人的帧绝不进同一个堆**。
/// 本用例：4 条等优先级（141）帧、两个收件人交替入队 `[A0, B1, A2, B3]` ⇒
/// hero(901) 收 `[0,2]`、boss(902) 收 `[1,3]`；若把所有人的帧混进一个堆，boss 会收到 `[3,1]`。
///
/// 红检：把 `flush` 的 `queue.iter().filter(|f| f.actor_id == actor_id)` 改回 `queue.iter()`
/// （单堆）⇒ boss 断言红。
#[test]
fn flush_drains_per_recipient_heap() {
    let mut f = Fixture::new(); // hero = (1, socket 901)
    f.add_player("boss", 3, 10, 11, 902);
    let mut queue: Vec<super::QueuedFrame> = Vec::new();
    for (i, (priority, actor_id)) in [(141u8, 1i32), (141, 3), (141, 1), (141, 3)]
        .into_iter()
        .enumerate()
    {
        // 12B 命令头（`ident=642`、`Param=i`）—— 本用例只判出队序，不解析载荷。
        let mut body = vec![0u8; 12];
        body[4..6].copy_from_slice(&642u16.to_le_bytes());
        body[6..8].copy_from_slice(&(i as u16).to_le_bytes());
        super::push_frame(&mut queue, priority, actor_id, body);
    }
    let sent = super::flush(&mut queue, &f.online, &f.gates);
    assert_eq!(sent, 4, "四条帧都必须路由出去");
    let frames = f.drain();
    let params = |socket: i32| -> Vec<u16> {
        frames
            .iter()
            .filter(|(s, _)| *s == socket)
            .map(|(_, b)| u16::from_le_bytes([b[6], b[7]]))
            .collect()
    };
    assert_eq!(params(901), vec![0, 2], "hero 队列独立成堆 ⇒ 入队序保持");
    assert_eq!(
        params(902),
        vec![1, 3],
        "boss 队列独立成堆 ⇒ 混堆会给 [3,1]（别的会话的元素改变本会话 sift）"
    );
}

// ---- 批 5 #17：建会支 `RefShowName` 的 42 缓存 ----

/// 批 5 #17：放行 `@@buildguildnow` 标签（`LableIsCanJmp` 第二支的白名单）。
fn allow_build_guild_label(f: &mut Fixture) {
    f.shop_sessions
        .entry("hero".to_string())
        .or_default()
        .can_jmp_labels = ["@@buildguildnow"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
}

/// 批 5 #17：给 hero 足够金币 + 一个祖玛头像（`make_index` 区分多次）。
fn fund_and_piece(f: &mut Fixture, make_index: i32) {
    // `BuildGuildRequest` 用 `castle_cfg.woma_horn` 做 `CheckItems`；`Fixture::new` 往 catalog[42]
    // 塞的是 `zuma_piece`（另一个物品名）⇒ 必须改成沃玛号角名，否则建会 `result=-3`（无 42）。
    let horn = f.castle_cfg.woma_horn.clone();
    f.catalog.insert(
        42,
        mir2_data::StdItem {
            name: horn,
            ..mir2_data::StdItem::default()
        },
    );
    let sg = f.sessions.get_mut("hero").unwrap();
    sg.state.gold = 1_000_000;
    sg.state.item_list.push(BagItem {
        make_index,
        index: 42,
        dura: 10,
        dura_max: 10,
        desc: [0; 14],
    });
}

/// 统计各 socket 上的 42 帧数。
fn username_frames(frames: &[(i32, Vec<u8>)]) -> HashMap<i32, usize> {
    let mut per: HashMap<i32, usize> = HashMap::new();
    for (socket, body) in frames {
        if ident(body) == messages::SM_USERNAME {
            *per.entry(*socket).or_default() += 1;
        }
    }
    per
}

/// **T-287 残余 #17**（`handle_select` 建会支的 42）：同窗两次建会（不同会名）⇒ 第二次
/// 命中 500ms 缓存。几何：hero(10,10)；观察者 `(15,10)Δ5` / `(21,10)Δ11` / `(22,10)Δ12` /
/// `(23,10)Δ13`。
///
/// 牙：站点回退 `game_svr::chat::hear_targets` ⇒ 次建 Δ11/Δ12 也收 ⇒ 红。
#[test]
fn build_guild_ref_show_name_cache_window_second_build_hits_cache() {
    let mut f = Fixture::new();
    allow_build_guild_label(&mut f);
    f.add_player("o0", 10, 15, 10, 902);
    f.add_player("o1", 11, 21, 10, 903);
    f.add_player("o2", 12, 22, 10, 904);
    f.add_player("o3", 13, 23, 10, 905);
    fund_and_piece(&mut f, 101);
    f.call("@@buildguildnow\r测试会A");
    let first = username_frames(&f.drain());

    assert_eq!(first.get(&901), Some(&1), "首建：自己收");
    assert_eq!(first.get(&902), Some(&1), "首建：+5 收");
    assert_eq!(first.get(&903), Some(&1), "首建：|Δ|=11 在 ±12 内");
    assert_eq!(first.get(&904), Some(&1), "首建：|Δ|=12 闭区间");
    assert_eq!(first.get(&905), None, "首建：+13 零帧");
    // 第二次建会（新会名；先清会话行会使 `has_guild=false`）——同 sim 时钟。
    f.set_guild(None, 0);
    fund_and_piece(&mut f, 102);
    f.call("@@buildguildnow\r测试会B");
    let second = username_frames(&f.drain());
    assert_eq!(second.get(&901), Some(&1), "次建：自己仍收（Δ0）");
    assert_eq!(second.get(&902), Some(&1), "次建：+5 仍收");
    assert_eq!(second.get(&903), None, "次建：|Δ|=11 被严格 <11 挡");
    assert_eq!(second.get(&904), None, "次建：|Δ|=12 被挡");
    assert_eq!(second.get(&905), None, "次建：+13 仍零帧");
}

/// **#17 隐藏被展示者反向**：oracle 退化只发自己 ⇒ 只 hero 自己收 42，观察者零帧。
/// 依赖前置 `4174de804`。
#[test]
fn build_guild_ref_show_name_hidden_hero_only_self() {
    let mut f = Fixture::new();
    allow_build_guild_label(&mut f);
    f.add_player("o0", 10, 15, 10, 902);
    fund_and_piece(&mut f, 101);
    let hero = f
        .online
        .iter()
        .find(|e| e.chr_name == "hero")
        .unwrap()
        .actor_id;
    f.world.entities.flags_mut(hero).unwrap().ob_mode = true;
    f.call("@@buildguildnow\r测试会A");
    let per = username_frames(&f.drain());
    assert_eq!(per.get(&901), Some(&1), "隐藏：只自己收");
    assert_eq!(per.get(&902), None, "隐藏：+5 零帧");
}

// ---- 批 5 #18：行会战 `RefShowName` 事件的 42 缓存 ----

/// **T-287 残余 #18**（`war_events_to_frames` 的 42）：**一次 `events` 里两条同 member 的
/// `RefShowName`（多副本专项）** ⇒ 第二条命中 500ms 缓存。几何：member=hero(10,10)；
/// 观察者 `(15,10)Δ5` / `(21,10)Δ11` / `(22,10)Δ12` / `(23,10)Δ13`。
///
/// 牙：站点回退 `game_svr::chat::hear_targets` ⇒ Δ11/Δ12 各收 2 ⇒ 红。
#[test]
fn war_events_two_ref_show_name_same_member_share_cache_window() {
    use mir2_world_bevy::guild::GuildWarEvent;
    let mut f = Fixture::new();
    f.add_player("o0", 10, 15, 10, 902);
    f.add_player("o1", 11, 21, 10, 903);
    f.add_player("o2", 12, 22, 10, 904);
    f.add_player("o3", 13, 23, 10, 905);
    let hero = f
        .online
        .iter()
        .find(|e| e.chr_name == "hero")
        .unwrap()
        .actor_id;
    let events = vec![
        GuildWarEvent::RefShowName {
            guild: "测试会".into(),
            member: "hero".into(),
        },
        GuildWarEvent::RefShowName {
            guild: "测试会".into(),
            member: "hero".into(),
        },
    ];
    let ban: HashMap<String, bool> = HashMap::new();
    let mut queue = Vec::new();
    super::war_events_to_frames(
        hero,
        "hero",
        &events,
        &f.online,
        &f.world,
        &f.displays,
        &f.guilds,
        &f.guild_msg_cfg,
        12,
        (255, 56),
        &ban,
        &mut queue,
    );
    let sent = super::flush(&mut queue, &f.online, &f.gates);
    assert!(sent > 0, "42 必须路由出去");
    let per = username_frames(&f.drain());
    assert_eq!(per.get(&901), Some(&2), "自己两份（Δ0 两拍都在 <11）");
    assert_eq!(per.get(&902), Some(&2), "+5 两份");
    assert_eq!(per.get(&903), Some(&1), "|Δ|=11 只收首份");
    assert_eq!(per.get(&904), Some(&1), "|Δ|=12 只收首份");
    assert_eq!(per.get(&905), None, "+13 零帧");
}

/// 负 TickCount 族（卡 `openmir2-negativetick-family-fix`）：目标会战文件落盘门必须把负
/// `war_tick` 当「已战」，只把 0 当 unset；`> 0` 残留在负域会漏写（≤30s 不对称）。
#[test]
fn war_target_save_due_treats_negative_now_as_at_war() {
    const NEG: i32 = -1_143_801_328;
    assert!(
        super::target_guild_save_due(true, NEG),
        "负 tick 已战 ⇒ 当刻落盘"
    );
    assert!(super::target_guild_save_due(true, 500));
    assert!(
        !super::target_guild_save_due(true, 0),
        "now=0 = unset ⇒ 不落盘"
    );
    assert!(!super::target_guild_save_due(false, NEG), "未战 ⇒ 不落盘");
}
