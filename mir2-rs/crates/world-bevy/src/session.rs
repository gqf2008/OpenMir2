//! 会话进世界 —— 状态机与实体生命周期。
//!
//! 行为基准（C# 侧）：
//! - 阶段序列见设计文档 §4.4（未连接→已连接→登录中→已选服→选角中→进世界中→断线/小退）；
//!   本模块只覆盖**世界侧**能观测到的部分：进图 / 切图 / 掉线 / 小退（其余阶段归 M1 边界服务）。
//! - 进图：`Envirnoment.AddMapObject`（格子登记）+ `AddObject`（地图对象表）；
//! - 切图：`TransMap`/`MapRoute` 的落地动作 = 旧图 `DeleteFromMap` → 新图 `AddMapObject`，
//!   并把新坐标写回；**视野列表整体失效**（旧图对象一律不再可见，C# 侧 `Envir` 变化后
//!   `SearchViewRange` 会把它们全部清出）；
//! - 掉线：断线 = 离开世界（本骨架不做存档，落库语义归 M1/DBSrv）；
//! - 小退：`CM_SOFTCLOSE` 语义 = 离开世界并允许再次进入（同一角色名、新的 `ActorId`）。
//!
//! 与 C# 的差异（登记在报告里）：C# 的小退会**存档后再回选人界面**，本骨架只做世界侧
//! 的"离开 + 可再进"，存档/回选人的状态由 M1 持有。

use crate::entity::{EntitySpawn, ACTOR_RACE_PLAY};
use crate::map::{CellType, MapGrid};
use crate::world::World;
use std::collections::HashMap;

/// `[Setup] SendRefMsgRange`（oracle `GameSvrConf.cs:1503` 缺省 12；现网 `Server.conf` 同为 12；
/// 宿主 `bins/game-svr` 从配置读同名键并缺省 12）。
///
/// `SendRefMsg` 冷路径方格半径（`BaseObject.Message.cs:391-395` 的 `CurrX ± SendRefMsgRange`）。
pub const SEND_REF_MSG_RANGE: i32 = 12;

/// `BaseObject.Message.cs:385-444` **`SendRefMsg` 冷路径**的收件人集合（格扫口径）。
///
/// 以发送者 `(map_id, x, y)` 为中心逐格扫 ±`range`（`for nCx = nLx..=nHx { for nCy = nLy..=nHy }`
/// 的 **X 外层升序、Y 内层升序**，每格 `ObjList` 下标升序 —— 与 oracle 同序，故调用方按返回序
/// 入队即得 oracle 的发送次序）：
/// - `CellMatch` 越界 ⇒ 跳过（`Envirnoment.cs` 的 `CellMatch`）；
/// - `GetCellInfo` 的 `success`（= 格 `Valid`）且 `IsAvailable`（`ObjList.Count > 0`）；
/// - 格对象必须 `ActorObject`；反查实体存在、`!Ghost`、`Race == Play`。
///
/// **为什么 `sender_id` 要显式排除**：oracle 的离开者在 `DisappearA` 之前已被 `MakeGhost`
/// 置 `Ghost = true`（`BaseObject.Base.cs:484-497`），格扫的 `!targetObject.Ghost` 自然跳过它；
/// 本骨架 `disconnect`/`soft_close` 不建模 `MakeGhost` 的字段写入（实体随即移除），故在此按
/// `ActorId` 等价排除。
///
/// **恒冷路径**：oracle `SendRefMsg` 有 500ms `VisibleHumanList` 缓存（`Message.cs:392-394`）；
/// 本仓既有约定是不接该缓存、恒走冷路径（`bins/game-svr/src/chat.rs` 模块头已登记同一取舍），
/// 本函数沿用该约定。
///
/// **与 `bins/game-svr/src/chat.rs::hear_targets_at` 的关系**：同一 `SendRefMsg` 谓词
/// （±range、`Race == Play`、`!Ghost`），但**不能直接复用**——① 依赖方向是
/// `world ← bins/game-svr`，世界 crate 不能调宿主；② 那条是实体表迭代（含说话者自己，
/// 且 `ObMode || FixedHideMode` ⇒ 只发自己），本函数是 oracle 格扫（受 `ActorObject` 登记约束，
/// 未落格实体不发），并排除发送者。生产路径上实体都已落格，两者收件人集合相同。
///
/// 非玩家 `WantRefMsg` 支（`RM_STRUCK`/`RM_HEAR`/`RM_DEATH`）不在此建模——`RM_DISAPPEAR` 只走
/// `Race == Play` 支（`BaseObject.Message.cs:421-444`）。
#[must_use]
pub fn send_ref_msg_targets_at(
    world: &World,
    sender_id: i32,
    map_id: usize,
    x: i32,
    y: i32,
    range: i32,
) -> Vec<i32> {
    send_ref_msg_targets_at_impl(&world.entities, &world.maps, sender_id, map_id, x, y, range)
}

/// **P6a2**：[`send_ref_msg_targets_at`] 的 facade/段共用实现（`EntityAccess` + 地图表形态）。
///
/// 段系统（`SimSelfDeliver` 的 `RM_STRUCK → BreakHolySeizeMode → SendRefMsg` 支）无法构造
/// `&World` ⇒ 收件人格扫改为「访问器 + 地图表」参数；算法与 facade 入口**同一份**。
#[must_use]
pub fn send_ref_msg_targets_at_impl<A: crate::entity::EntityAccess>(
    access: &A,
    maps: &[MapGrid],
    sender_id: i32,
    map_id: usize,
    x: i32,
    y: i32,
    range: i32,
) -> Vec<i32> {
    let Some(map) = maps.get(map_id) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for cx in (x - range)..=(x + range) {
        for cy in (y - range)..=(y + range) {
            // oracle `if (!Envir.CellMatch(nCx, nCy)) continue;`
            if !map.cell_match(cx, cy) {
                continue;
            }
            let (cell, success) = map.get_cell_info(cx, cy);
            if !success || !cell.is_available() {
                continue;
            }
            for obj in &cell.obj_list {
                if !obj.actor_object {
                    continue;
                }
                let id = obj.cell_obj_id;
                // oracle 此时离开者已 `Ghost=true` ⇒ 被下面的 `!Ghost` 跳过；本骨架显式排除。
                if id == sender_id {
                    continue;
                }
                let Some(e) = access.get(id) else {
                    continue;
                };
                if e.race == ACTOR_RACE_PLAY && !e.ghost {
                    out.push(id);
                }
            }
        }
    }
    out
}

/// **DEV-HANDOFF-GROUP（路线②，总监裁定 2026-11-29）**：失败跨区迁移回滚时暂存的组关系。
///
/// `restore_session`（`bins/game-svr`）把搬迁包捕获的 `GroupState` 连同**暂存时刻的旧
/// actor id** 存到会话侧（七表外——会话对象从不删除，暂存跨重登存活）；源区重建实体
/// （再登录）时由宿主 `apply_pending_group_restore_for` **恰一次**取走（`take`）。
/// 旧 id 必须随包暂存：重建实体必然拿到**新** id（actor id 单调不复用是成文不变量），
/// 组长自引用（`group_owner == 旧自id`、名单含旧自id）要按它重映射，否则 owner 判定
/// （`party_group_owner_of(actor) != actor`）失败、重建后的组长无法管理本组。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingGroupRestore {
    /// 暂存时刻该角色的 actor id（回滚会话里 `actor_id` 指的那个，实体已不存在）。
    pub old_actor_id: i32,
    /// 捕获到的组关系（`GroupState::default()` = 无组）。
    pub group: crate::components::GroupState,
}

/// 世界侧会话阶段（世界能观测到的子集）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldStage {
    /// 尚未进图
    NotInWorld,
    /// 已在某张地图上
    InWorld,
    /// 已离开（掉线/小退）
    Left,
}

/// 会话在世界侧的登记项：角色名 ↔ 当前实体 id ↔ 当前地图。
#[derive(Clone, Debug)]
pub struct Session {
    pub chr_name: String,
    pub actor_id: Option<i32>,
    pub map_id: usize,
    pub stage: WorldStage,
    /// 小退计数（用"小退再进"的场景断言：再进会得到新的 actor_id）
    pub soft_close_count: u32,
    /// oracle `PlayObject.SoftVersionDateEx`（`src/M2Server/Player/PlayObject.cs`）：
    /// 登录时由 `LoadUser.SoftVersionDate` 写入（`src/GameSrv/Word/WorldServer.cs` 的 `GetPlayObject`），
    /// init 清零。**缺省 0 且 0 恰对应「不发 `SM_SERVERCONFIG(11029)`」**
    /// （`PlayObject.Base.cs` 的 `SendServerConfig`：`SoftVersionDateEx == 0` ⇒ return）——
    /// 漏设某条建立/同步路径时，失败方向是「少一帧」而不是「发出错版本值」。
    pub soft_version_date: i32,
    /// **DEV-HANDOFF-GROUP（路线②，总监裁定 2026-11-29）**：失败跨区迁移回滚时暂存的组关系。
    ///
    /// 见 [`PendingGroupRestore`]：`restore_session` 写入、登录重建时恰一次消费；
    /// `None` = 无待恢复（常态）。`allow_group_re_call` 不在暂存/恢复之列：oracle 口径
    /// 来自存档记录（`apply_login_record_scalars` ≡ `WorldServer.cs:1229-1262` 的 `GetHumData`）。
    pub pending_group_restore: Option<PendingGroupRestore>,
}

impl Session {
    pub fn new(chr_name: impl Into<String>) -> Self {
        Session {
            chr_name: chr_name.into(),
            actor_id: None,
            map_id: 0,
            stage: WorldStage::NotInWorld,
            soft_close_count: 0,
            soft_version_date: 0,
            pending_group_restore: None,
        }
    }
}

/// **TransMap 簇出帧（接线批 A）**：一次成功的切图落地（oracle `BaseObject.SpaceMove`
/// `src/M2Server/Actor/BaseObject.cs:1130-1144` 与 `PlayObject.EnterAnotherMap`
/// `src/M2Server/Player/PlayObject.cs:3772-3778` 的共同落地动作）产生的事件。
///
/// `switch_map` 成功后记一条；宿主（`bins/game-svr`）在下一个下行段 drain 并连发
/// `SM_CLEAROBJECTS(633)` → `SM_CHANGEMAP(634)`（+ `SM_SPACEMOVE_SHOW(801)`/`SHOW2(807)`）。
///
/// - `space_move_show`：`None` = `EnterAnotherMap`（无 show 帧）；`Some(show2)` = `SpaceMove`
///   的随机落点支（`nInt == 1` ⇒ `RM_SPACEMOVE_SHOW2` → `show2 == true`，否则 `RM_SPACEMOVE_SHOW`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapChange {
    /// 落地者 `ActorId`（`SM_CHANGEMAP` 的 `Recog`、`SM_SPACEMOVE_SHOW` 的 `Recog`）。
    pub actor_id: i32,
    /// 落地后的图（宿主据此查地图文件名 + `DayBright`）。
    pub map_id: usize,
    /// 落地后的坐标（`SM_CHANGEMAP` 的 `Param`/`Tag`）。
    pub x: i32,
    pub y: i32,
    pub space_move_show: Option<bool>,
}

/// **P2-5a**：TransMap/换图的**意图**（目标图不归本 World ⇒ 跨片/跨区 map handoff）。
///
/// 世界侧只在 `MIR2_MAP_HANDOFF=1`（`World::set_map_handoff_enabled`）时产生；宿主把它变成
/// 三段提交协议（offer → prepared-ack → commit）的源端事务。**意图不改实体状态**：
/// 不换图、不记 `MapChange`、不回滚走位——失败路径才回滚（见设计件 §2.2/§2.5）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapHandoffIntent {
    /// 触发者（玩家）。
    pub actor_id: i32,
    /// 角色名（= `Session.chr_name`；宿主搬迁包按它索引）。
    pub chr_name: String,
    /// 源图（实体当前所在图）。
    pub from_map: usize,
    /// 目标图（route hop / `SpaceMove` 的 `HomeMap`）。
    pub to_map: usize,
    /// 目标格（route hop 的目标格；`SpaceMove`/`MoveToHome` 由目标区解析落点时先填 0）。
    pub x: i32,
    pub y: i32,
    /// `SpaceMove` 变体：`Some(show2)` 与 `MapChange.space_move_show` 同口径；route 为 `None`。
    pub space_move_show: Option<bool>,
    /// 触发来源（日志/计数用）。
    pub trigger: MapHandoffTrigger,
    /// **触发步移动帧的 ident**（`CM_WALK`/`CM_RUN`/`CM_HORSERUN`；0 = 无触发步，如 `CM_TURN`
    /// 原地转身 / `SpaceMove`）。宿主在 `step_with_route` 之后用
    /// [`SessionRegistry::annotate_map_handoff_move`] 补记——**源区不播这一拍的移动帧**，
    /// 由目标区在 commit 后按它出帧（设计件 §2.2 第 2 步 / §2.4）。
    pub move_ident: u16,
    /// **走前格**（回滚落点；设计件 §2.5「走位按失败」）。仅 `move_ident != 0` 时有意义：
    /// nack / 超时 / 无法路由 ⇒ 宿主把实体坐标回滚到这里并解冻（无帧）。
    pub from_x: i32,
    pub from_y: i32,
}

/// **P2-5a**：目标落点的归属判定（宿主注入；zone 模式按 `RegionLayout` 的 rect、shard 模式
/// 按 `ShardLayout`）。world-bevy 不依赖宿主的布局类型，只依赖这个谓词。
///
/// 缺省未注入 ⇒ 用 `World::is_map_owned`（map 级归属，shard 模式等价；N=1 恒本地）。
pub trait MapHandoffRouter: Send + Sync {
    /// 落点所属节点号（区号/片号）；`None` = 不属任何节点。
    fn node_of(&self, map_id: usize, x: i32, y: i32) -> Option<u32>;
}

/// [`MapHandoffIntent`] 的触发来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapHandoffTrigger {
    /// `route_enter`（踩传送点/地图链接，TransMap 主路径）。
    Route,
    /// `cast_space_move_spell`（`SKILL_SPACEMOVE`）。
    SpaceMove,
    /// `base_object_move_player`（`MoveToHome`）。
    MoveToHome,
}

/// 世界侧会话管理（`World` 的一部分）。
#[derive(Clone, Debug, Default)]
pub struct SessionRegistry {
    sessions: Vec<Session>,
    /// `chr_name -> sessions 下标` 的**查找索引**（卡 `openmir2-p1-hostinbound-index`）。
    ///
    /// `sessions` 仍是唯一真源与迭代序（`iter()` 保序）；本表只在 `open`（唯一插入点）时登记，
    /// 会话**从不删除**、`Session.chr_name` **从不改名** ⇒ 无失同步路径。`get`/`get_mut` 由
    /// O(sessions) 线性扫描降为 O(1)（500 档 884ns → ~O(1)；10k 档 17.8µs → ~O(1)）。
    by_chr: HashMap<String, usize>,
    /// **接线批 A**：本 tick 内成功的切图事件（`World::switch_map` 记，宿主 drain）。保序。
    map_changes: Vec<MapChange>,
    /// **orphan 接线第二批**：掉线/小退/顶号时「能看到离开者」的观察者事件
    /// `(观察者 id, 离开者 id)`（oracle `BaseObject.DisappearA` ⇒ `SendRefMsg(RM_DISAPPEAR)` 广播）。保序。
    departs: Vec<(i32, i32)>,
    /// **P2-5a**：本 tick 的跨区换图意图（`World::note_map_handoff_intent` 记，宿主 drain）。保序。
    map_handoff_intents: Vec<MapHandoffIntent>,
}

impl SessionRegistry {
    pub fn new() -> Self {
        SessionRegistry {
            sessions: Vec::new(),
            by_chr: HashMap::new(),
            map_changes: Vec::new(),
            departs: Vec::new(),
            map_handoff_intents: Vec::new(),
        }
    }

    /// 建会话并返回其下标；已存在则返回已有下标（不再重复 push）。
    ///
    /// 与旧 `World::open_session` 语义一致（`get().is_none()` 才 push，再取位置），
    /// 但位置来自 `by_chr`，省掉一次 O(n) 线性 `position`。
    pub(crate) fn open(&mut self, chr_name: &str) -> usize {
        if let Some(&idx) = self.by_chr.get(chr_name) {
            return idx;
        }
        let idx = self.sessions.len();
        self.sessions.push(Session::new(chr_name));
        self.by_chr.insert(chr_name.to_string(), idx);
        idx
    }

    /// **orphan 接线第二批**：取走本轮的「离世广播」事件（保序，取走即清）。
    pub fn drain_departs(&mut self) -> Vec<(i32, i32)> {
        std::mem::take(&mut self.departs)
    }

    /// **orphan 接线第二批**：只读查看待 drain 的离世广播（诊断/用例断言用；不消费）。
    pub fn departs(&self) -> &[(i32, i32)] {
        &self.departs
    }

    /// **卡 `openmir2-clearmapmon-impl`**：补记一条「观察者看到 `target` 消失」的帧面事件。
    ///
    /// `World::clear_map_monsters` 在 `MakeGhost`（⇒ `DisappearA` ⇒ `SendRefMsg(RM_DISAPPEAR)`）前
    /// 按清场时刻 ±12 格扫出观察者，逐条登记；与离世广播共用同一条保序队列
    /// （[`Self::drain_departs`]，宿主同点出 `SM_DISAPPEAR(30)`）。
    pub fn push_depart(&mut self, observer: i32, target: i32) {
        self.departs.push((observer, target));
    }

    pub fn get(&self, chr_name: &str) -> Option<&Session> {
        let idx = *self.by_chr.get(chr_name)?;
        self.sessions.get(idx)
    }

    pub fn get_mut(&mut self, chr_name: &str) -> Option<&mut Session> {
        let idx = *self.by_chr.get(chr_name)?;
        self.sessions.get_mut(idx)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Session> {
        self.sessions.iter()
    }

    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// **接线批 A**：取走本 tick 已记的切图事件（保序，取走即清）。
    pub fn drain_map_changes(&mut self) -> Vec<MapChange> {
        std::mem::take(&mut self.map_changes)
    }

    /// **接线批 A**：只读查看待 drain 的切图事件（诊断/用例断言用；不消费）。
    pub fn map_changes(&self) -> &[MapChange] {
        &self.map_changes
    }

    /// **L1 TransMap 回滚**：把本轮 `map_changes` 截回 `len`（撤掉本次未落地的切图记录）。
    ///
    /// 用在 `step_with_route` 的 `EnterAnotherMap` 失败回滚支（oracle `Walk()` 返回 false ⇒ 宿主
    /// 不发帧 ⇒ 已记的 `633/634` 也必须撤掉，否则宿主会多发一组换图簇）。
    pub fn truncate_map_changes(&mut self, len: usize) {
        self.map_changes.truncate(len);
    }

    /// **P2-5b**：目标区在 **commit**（三段提交的第三段）时补记一条换图事件——与
    /// `World::switch_map` 成功臂同一条通道，宿主下行段用同一个 `map_change_frames` 出簇。
    /// **map handoff 的成功路径只在 commit 时调用**（prepared 阶段不得出簇，设计件 §2.2 第 8 步）；
    /// 宿主合流点③（跨片过滤）也会把「本地归属」的事件回推本队列——同一队列、同一语义，
    /// 与本注释无冲突（回推不产生新事件）。
    pub fn note_map_change(&mut self, ev: MapChange) {
        self.map_changes.push(ev);
    }

    /// **P2-5a**：记录一条跨区换图意图（保序）。
    pub fn note_map_handoff_intent(&mut self, ev: MapHandoffIntent) {
        self.map_handoff_intents.push(ev);
    }

    /// **P2-5a**：取走本 tick 的换图意图（保序，取走即清）。
    pub fn drain_map_handoff_intents(&mut self) -> Vec<MapHandoffIntent> {
        std::mem::take(&mut self.map_handoff_intents)
    }

    /// **P2-5b/§2.5**：给本 tick 该 actor 最后一条意图补记「走前格 + 触发步 ident」。
    ///
    /// `route_enter` 产意图时只知道走出后的落点；走前格只有 `step_with_route` 的调用方
    /// （宿主）知道（oracle `WalkTo` 的 `oldX/oldY`）。找不到意图 ⇒ 忽略（`CM_TURN` 的
    /// 转身路径不补记，`move_ident` 保持 0 = 无移动帧、无回滚语义）。
    pub fn annotate_map_handoff_move(
        &mut self,
        actor_id: i32,
        from_x: i32,
        from_y: i32,
        move_ident: u16,
    ) {
        if let Some(ev) = self
            .map_handoff_intents
            .iter_mut()
            .rev()
            .find(|ev| ev.actor_id == actor_id)
        {
            ev.from_x = from_x;
            ev.from_y = from_y;
            ev.move_ident = move_ident;
        }
    }

    /// **P2-5a**：只读查看待 drain 的换图意图（诊断/用例断言用；不消费）。
    pub fn map_handoff_intents(&self) -> &[MapHandoffIntent] {
        &self.map_handoff_intents
    }
}

impl World {
    /// 建会话（对应 M1 侧"角色选定、准备进世界"）；此时还没进图。
    ///
    /// 卡 `openmir2-p1-hostinbound-index`：索引化后位置直接来自 `SessionRegistry::by_chr`，
    /// 不再每次 `position()` 线性扫描（原实现 O(n)）。
    pub fn open_session(&mut self, chr_name: &str) -> usize {
        self.sessions.open(chr_name)
    }

    pub fn session(&self, chr_name: &str) -> Option<&Session> {
        self.sessions.get(chr_name)
    }

    /// 进图（对应 `AddMapObject` + 会话绑定的组合）。
    ///
    /// 已进图时返回 `Err`（防重复进图把实体登记两次）。
    ///
    /// **构造基准**：本重载把「`PlayObject` 构造时刻」取为**进图时刻**（`clock_ms`），
    /// 只用于测试/没有独立构造阶段的调用方；生产登录路径必须用 [`World::enter_map_at`]
    /// 传入 DB 回包那一刻的构造基准（见下）。受此基准影响的三个计时器：
    /// `verify_tick`（30s，`BaseObject.cs:444`）、`ai.search_tick`（1000ms，`PlayObject.cs:901`）、
    /// `check_dup_obj_tick`（3s，`PlayObject.cs:913`）——三者都是 ctor 写一次、进图/切图不重置。
    pub fn enter_map(
        &mut self,
        chr_name: &str,
        entity: EntitySpawn,
        map_id: usize,
    ) -> Result<i32, SessionError> {
        let ctor_tick = self.clock_ms;
        self.enter_map_at(chr_name, entity, map_id, ctor_tick)
    }

    /// 带 **`PlayObject` 构造基准** 的进图。
    ///
    /// oracle 的 `SearchTick` 只在 `PlayObject` ctor 写一次（`src/M2Server/Player/PlayObject.cs:901`：
    /// `SearchTime = 1000; SearchTick = GetTickCount();`）；`UserLogon`/`AddToMap`/切图**都不重置**
    /// （全仓 `SearchTick` 写点只有该 ctor 与 `WorldServer.cs:665` 的「命中后再置 now」）。
    /// 首扫门在 `WorldServer.cs:792-794`：`(now - SearchTick) > SearchTime` ⇒ 先 `SearchTick = now`
    /// 再 `SearchViewRange()`。⇒ 首个 `SearchViewRange` 的时刻基准 = **对象构造时刻**，
    /// 与何时落图/进世界无关。
    ///
    /// `ctor_tick` = 宿主在「角色记录到达、等价 `new PlayObject()`」那一刻取的 `world.clock_ms`
    /// （生产调用点：`bins/game-svr/src/lib.rs` 的 `DBR_LOADHUMANRCD` 回包分支）。把基准确立在这里
    /// （而非 `clock_ms`）使进图语义与搜索时钟解耦：将来若按 T-73 的完整
    /// `RunNotice`→`CM_LOGINNOTICEOK`→`UserLogon` 等待环把进图推迟，首扫基准仍停在构造时刻。
    ///
    /// 确定性：`ctor_tick` 是调用方传入的**单个**整数时钟值；本函数不额外读时钟、不抽 RNG、
    /// 不改变 tick 内顺序（同一调用点、同一状态迁移）。
    ///
    /// 同组两个计时器同基准（卡 `openmir2-verify-tick-base`）：`VerifyTick`（`BaseObject.cs:444`）
    /// 与 `CheckDupObjTick`（`PlayObject.cs:913`）也在各自 ctor 写一次，`UserLogon`/`AddToMap`
    /// 不重置；全仓写点另只有 `BaseObject.Base.cs:225` / `PlayObject.Message.cs:265` 的「命中后再置 now」。
    /// ⇒ 三者的首个门都从 **ctor 时刻**起算，本函数统一写 `ctor_tick`。
    ///
    /// 红检：把 `entity.verify_tick` / `dup_state_mut().check_dup_obj_tick` 改回 `self.clock_ms` ⇒
    /// `verify_and_dup_ticks_base_is_playobject_ctor_not_map_entry` 必红；把
    /// `entity.ai.search_tick = ctor_tick` 改回 `self.clock_ms` ⇒
    /// `first_scan_base_is_playobject_ctor_not_map_entry` 必红。
    pub fn enter_map_at(
        &mut self,
        chr_name: &str,
        mut entity: EntitySpawn,
        map_id: usize,
        ctor_tick: i64,
    ) -> Result<i32, SessionError> {
        let World { entities, sim, .. } = self;
        // **P2-3a（借用顺序）**：归属检查要读 `sim`（不可变），而下面的会话是 `get_mut`（可变）
        // ⇒ 所有「图」的校验必须在取会话可变借用**之前**做完。为保持与原实现**完全相同的错误优先级**
        // （NoSession → AlreadyInWorld → NoSuchMap → MapNotInShard），这里先用不可变借用做前两判。
        if sim.sessions.get(chr_name).is_none() {
            return Err(SessionError::NoSession);
        }
        // **DEV-HANDOFF-LIMBO（路线②，总监授权 2026-11-29）**：`AlreadyInWorld` 判据带
        // 实体在场——`InWorld` 但实体缺席（limbo，失败跨区迁移回滚的既成事实；oracle 无此态）
        // ⇒ 放行重建，下方 F1 移除门收走死 `actor_id` 引用。实体在场的真 InWorld 仍拒
        // （oracle 同形：防重复进图把实体登记两次）。与宿主 `finish_login` 预检同口径
        // （行为牙 `limbo_session_does_not_lock_out_relogin` ②段；隔离牙
        // `enter_map_allows_rebuild_over_limbo_session`）。
        let entities_ref = &*entities;
        if sim.sessions.get(chr_name).is_some_and(|s| {
            s.stage == WorldStage::InWorld
                && s.actor_id
                    .is_some_and(|aid| entities_ref.get(aid).is_some())
        }) {
            return Err(SessionError::AlreadyInWorld);
        }
        if map_id >= sim.maps.len() {
            return Err(SessionError::NoSuchMap);
        }
        // **P2-3a**：图在全局表里但属其它片 ⇒ 可区分错误（stub 上禁止实体）。
        if !sim.is_map_owned(map_id) {
            sim.note_unowned_refusal();
            return Err(SessionError::MapNotInShard);
        }
        let Some(sess) = sim.sessions.get_mut(chr_name) else {
            return Err(SessionError::NoSession);
        };
        // **F1（reviewer-21 `993d3e7a`，卡 `openmir2-makeghost-lifecycle-m3` 返工）**：
        // `soft_close` 之后 `stage=Left` 但 `actor_id=Some`（遗留 ghost，M-3 的 `MakeGhost` 语义）。
        // **重进之前必须收走它**——否则同名 ghost 会永久留在 `entities` 里：
        // ① 槽位/名字泄漏；② `online_play_objects`（`race == PLAY` 计数）**永久多算 1**，
        // 把 M-1 的 🟡（B9/B23「含 ghost 是 oracle **一个 Run 周期内**的口径」）变成永久偏差；
        // ③ 任何按名/按 id 的读者会命中旧实体。
        // 位置在**全部入参校验之后**：`NoSuchMap` 之类的失败不得顺手摘掉 ghost。
        if let Some(old) = sess.actor_id {
            // 离场标记：旧 ghost 被删时 ghost=true ⇒ 扫描侧不发（oracle 保留引用 + 守卫同判）。
            if let Some(e) = entities.get(old) {
                let (ghost, fixed_hide_mode) = (e.ghost, e.fixed_hide_mode);
                entities.record_departure(old, ghost, fixed_hide_mode, sim.clock_ms);
            }
            entities.remove(old);
            sess.actor_id = None;
        }
        if entity.id <= 0 {
            entity.id = entities.alloc_id();
        }
        entity.map_id = map_id;
        // `BaseObject.cs:444` ctor `VerifyTick = GetTickCount()`：30s 的 `VerifyMapTime` 门同样从
        // **对象构造时刻**起算（`ctor_tick`）——全仓写点只有该 ctor 与 `BaseObject.Base.cs:225`
        // 的「命中后再置 now」，`UserLogon`/`AddToMap` 都不重置。**不要**改成 `self.clock_ms`。
        entity.map_binding.verify_tick = ctor_tick;
        // `PlayObject.cs:901` ctor `SearchTick = GetTickCount()`：玩家 `SearchViewRange` 的
        // 1000ms 节拍从**对象构造时刻**起算（`ctor_tick`，由调用方给出；oracle 的 ctor 早于
        // `UserLogon`/`AddToMap`，且 `AddToMap` 不重置它）。**不要**改成 `self.clock_ms`。
        entity.ai.search_tick = ctor_tick;
        // `PlayObject.cs:913` ctor `CheckDupObjTick = GetTickCount()`：重叠推挤的 3s 门也从
        // **对象构造时刻**起算（`ctor_tick`）——全仓写点只有该 ctor 与 `PlayObject.Message.cs:265`
        // 的「命中后再置 now」，`UserLogon`/`AddToMap` 都不重置。**不要**改成 `self.clock_ms`。
        // S3a：字段已迁入 `DupState` 组件，插入后经受控 API 重盖（`EntityStore::insert` 先给 0）。
        let id = entities.insert(entity);
        entities
            .dup_state_mut(id)
            .expect("EntityStore::insert 必须给每个实体插 DupState")
            .check_dup_obj_tick = ctor_tick;
        let (x, y) = {
            let e = entities.get(id).expect("刚插入");
            (e.x, e.y)
        };
        let now = sim.clock_ms;
        // oracle `BaseObject.Base.cs:14-23` `Initialize()`：
        //   `AddtoMapSuccess = true; if (Envir.CanWalk(CurrX, CurrY, true) && AddToMap()) AddtoMapSuccess = false;`
        // 落格失败（目标格越界 / 非 `Valid`）时 **不摘除角色**：`AddtoMapSuccess` 保持 `true`
        //（该字段方向是反的——`true` = 未落图；`WorldServer.Merchant.cs:18` 正是拿它当失败日志）。
        // 角色只是**不进格表**（`Envirnoment.AddMapObject` 早退，`AddObject` 也不执行）。
        // 玩家侧调用点 `PlayObject.UserLogon`（`src/M2Server/Player/PlayObject.cs:1152`）在 `Initialize()`（`:1175`）
        // 之后**无条件**继续（`:1176` 发 `RM_LOGON`；另见 `WorldServer.cs:788` 调 `UserLogon`）⇒
        // 会话照常进世界，仅 `entity.add_to_mapped == false`。
        // 故这里**绝不** `entities.remove` / 提前 `Err(CellRejected)`。
        // 红检：改回 `entities.remove(id) + Err(CellRejected)` ⇒
        // `enter_map_wall_cell_keeps_actor_unmapped` / `enter_map_out_of_bounds_keeps_actor_unmapped` 必红。
        // **2026-10-17 后续片 `openmir2-enter-shift-loop`**：宿主进图路径（`bins/game-svr` 读档 →
        // 本函数）已先按 oracle `WorldServer.cs:371-395` 跑**地形移位环**（墙格逐轮
        // `-3+Random(6)`、至多 5 轮；仍不可走 ⇒ 回落 `[Setup] HomeMap/HomeX/HomeY`，`mapwire.rs`
        // 的 `shift_enter_position`）⇒ 经宿主登录**不存在「墙格出生」**，「进世界但不入格表」在该
        // 路径**不可达**（oracle 同因，`ProcessHumansMakeNewHuman` 先移位再落图）。本函数的 oracle
        // 同形语义仍保留给直接调用方（测试/非宿主路径），不是死代码。
        if sim.maps[map_id].add_map_object(x, y, CellType::Play, id, now) {
            if let Some(b) = entities.map_binding_mut(id) {
                b.add_to_mapped = true;
            }
        }
        let sess = sim.sessions.get_mut(chr_name).expect("上面已确认存在");
        sess.actor_id = Some(id);
        sess.map_id = map_id;
        sess.stage = WorldStage::InWorld;
        Ok(id)
    }

    /// 切图（对应地图链接/传送的落地动作）：旧图摘除 → 新图登记 → 视野列表整体失效。
    ///
    /// = `PlayObject.EnterAnotherMap` 的落地（无 `SM_SPACEMOVE_SHOW` 尾帧）。成功记一条
    /// [`MapChange`]（`space_move_show = None`）。
    ///
    /// **失败语义**（oracle `PlayObject.cs:3787-3790`）：目标格落格失败 ⇒
    /// **回滚旧图旧坐标并重新落旧格**，返回 [`SessionError::CellRejected`]（oracle 返回
    /// `false`）；角色不会出现「两张图都不在格表」的中间态。
    pub fn switch_map(
        &mut self,
        chr_name: &str,
        map_id: usize,
        x: i32,
        y: i32,
    ) -> Result<(), SessionError> {
        self.switch_map_inner(chr_name, map_id, x, y, None)
    }

    /// **接线批 A**：`BaseObject.SpaceMove`（随机落点切图）的落地。与 [`World::switch_map`]
    /// 同一落地动作，但成功后在 `SM_CHANGEMAP` 之后追加 `SM_SPACEMOVE_SHOW2`(`show2==true`)/
    /// `SM_SPACEMOVE_SHOW`(`false`)（oracle `BaseObject.cs:1137/1141` 的 `nInt` 分叉）。
    pub fn switch_map_space(
        &mut self,
        chr_name: &str,
        map_id: usize,
        x: i32,
        y: i32,
        show2: bool,
    ) -> Result<(), SessionError> {
        self.switch_map_inner(chr_name, map_id, x, y, Some(show2))
    }

    fn switch_map_inner(
        &mut self,
        chr_name: &str,
        map_id: usize,
        x: i32,
        y: i32,
        space_move_show: Option<bool>,
    ) -> Result<(), SessionError> {
        let Some(sess) = self.sessions.get(chr_name) else {
            return Err(SessionError::NoSession);
        };
        if sess.stage != WorldStage::InWorld {
            return Err(SessionError::NotInWorld);
        }
        if map_id >= self.maps.len() {
            return Err(SessionError::NoSuchMap);
        }
        // **P2-3a**：图在全局表里但属其它片 ⇒ 可区分错误（stub 上禁止实体）。
        if !self.is_map_owned(map_id) {
            self.note_unowned_refusal();
            return Err(SessionError::MapNotInShard);
        }
        let actor_id = sess.actor_id.ok_or(SessionError::NotInWorld)?;
        let old_map = sess.map_id;
        // oracle `EnterAnotherMap` 先保存 `oldEnvir/nOldX/nOldY`（`PlayObject.cs:3756-3758`），
        // 失败回滚支（`:3787-3790`）要用；坐标必须在旧图摘除前取。
        let (old_x, old_y) = {
            let e = self
                .entities
                .get(actor_id)
                .ok_or(SessionError::NotInWorld)?;
            (e.x, e.y)
        };
        // 旧图摘除（oracle `DisappearA` → `Envir.DeleteFromMap`，`BaseObject.cs:1519-1522`；
        // `DeleteFromMap` 同时把 `AddToMaped` 置 false，`Envirnoment.cs:635-661`）。
        self.remove_from_map(actor_id, old_map);
        // 新图登记（先改坐标再登记，否则格子登记到旧坐标）
        // **卡 `openmir2-safe-zone-flag-writepoint`（C0）**：切图写 SAFE 旗标（成功支）。
        let safe = self.maps.get(map_id).is_some_and(|m| m.safe_area());
        if self.entities.retarget_map(actor_id, map_id, safe) {
            if let Some(t) = self.entities.transform_mut(actor_id) {
                t.x = x;
                t.y = y;
            }
        }
        if let Some(b) = self.entities.map_binding_mut(actor_id) {
            b.visible_actors.clear(); // 视野列表整体失效
            b.is_visible_active = false;
            b.add_to_mapped = false;
        }
        let now = self.clock_ms;
        if !self.maps[map_id].add_map_object(x, y, CellType::Play, actor_id, now) {
            // oracle `EnterAnotherMap` 失败支（`PlayObject.cs:3787-3791`）：
            //   `Envir = oldEnvir; CurrX = nOldX; CurrY = nOldY;
            //    Envir.AddMapObject(CurrX, CurrY, CellType, this.ActorId, this);`
            // ⇒ **回滚旧图旧坐标并重新落旧格**（`AddMapObject` 在旧格可用时置
            // `AddToMaped=true` 并 `AddObject`，`Envirnoment.cs:279-283`；该位已被
            // `DeleteFromMap` 于旧图摘除时清零）。不回滚的话角色既不在旧图也不在新图
            // （两张图的格表都没有它），对应 oracle 绝不出现的中间态。
            // 视野列表保持清空——oracle 同样只清不回填（`PlayObject.cs:3760-3771`）。
            // **卡 `openmir2-safe-zone-flag-writepoint`（C0）**：回滚支同样同步 SAFE 旗标。
            let safe = self.maps.get(old_map).is_some_and(|m| m.safe_area());
            if self.entities.retarget_map(actor_id, old_map, safe) {
                if let Some(t) = self.entities.transform_mut(actor_id) {
                    t.x = old_x;
                    t.y = old_y;
                }
            }
            if let Some(b) = self.entities.map_binding_mut(actor_id) {
                b.add_to_mapped = false;
            }
            let relanded = self
                .maps
                .get_mut(old_map)
                .is_some_and(|m| m.add_map_object(old_x, old_y, CellType::Play, actor_id, now));
            if let Some(b) = self.entities.map_binding_mut(actor_id) {
                b.add_to_mapped = relanded;
            }
            return Err(SessionError::CellRejected);
        }
        if let Some(b) = self.entities.map_binding_mut(actor_id) {
            b.add_to_mapped = true;
        }
        let sess = self.sessions.get_mut(chr_name).expect("上面已确认存在");
        sess.map_id = map_id;
        // **接线批 A**：成功落地 ⇒ 记一条切图事件（宿主按 oracle 序连发 CLEAROBJECTS/CHANGEMAP/[SHOW]）。
        self.sessions.map_changes.push(MapChange {
            actor_id,
            map_id,
            x,
            y,
            space_move_show,
        });
        Ok(())
    }

    /// 掉线：离开世界（实体从格子与仓库移除，会话留在 `Left`）。
    pub fn disconnect(&mut self, chr_name: &str) -> Result<(), SessionError> {
        self.leave_world_inner(chr_name, false)
    }

    /// 小退（`CM_SOFTCLOSE`）：离开世界并计数，允许再进。
    pub fn soft_close(&mut self, chr_name: &str) -> Result<(), SessionError> {
        self.leave_world_inner(chr_name, true)
    }

    /// **卡 `openmir2-player-makeghost-missing-paths-20261220`**：玩家死亡超时
    /// `PlayObject.MakeGhost()` 的**世界侧半**（`BaseObject.MakeGhost`/`DisappearA`）。
    ///
    /// 仅对 `race==PLAY && death && !ghost` 的 `InWorld` 玩家生效（幂等；不满足返回 `false`）：
    /// - 采集离场格扫 observers 并推入 `sessions.departs`（`SM_DISAPPEAR` 交宿主排水；
    ///   与 `leave_world_inner` 的 `soft` 支同序，必须在置 ghost/摘格前采样）；
    /// - `remove_from_map`（oracle `Envir.DeleteFromMap`）；
    /// - `ghost=true`（若 `can_re_alive` 则 `invisible=true`；玩家恒走 `ghost=true`）、
    ///   `ghost_tick=clock_ms`；
    /// - 清 `add_to_mapped/visible_actors/is_visible_active`；world session `stage=Left`
    ///   但**保留 `actor_id`**（宿主随后做关系通知/存档/清理并 `disconnect`）。
    ///
    /// 不负责：配偶/师徒通知（`notify_relations_on_leave`）、`DealCancelA`/存档/CloseUser
    /// 等会话/DB/网关清理（宿主 `drain_player_death_ghosts`）。不增加 `soft_close_count`
    /// （死亡超时不是 `CM_SOFTCLOSE`）。
    pub fn make_ghost_player(&mut self, chr_name: &str) -> bool {
        let Some(sess) = self.sessions.get(chr_name) else {
            return false;
        };
        if sess.stage != WorldStage::InWorld {
            return false;
        }
        let Some(actor_id) = sess.actor_id else {
            return false;
        };
        let map_id = sess.map_id;
        let Some(live) = self.entities.get(actor_id) else {
            return false;
        };
        if live.race != ACTOR_RACE_PLAY || !live.death || live.ghost {
            return false;
        }
        let (actor_x, actor_y) = (live.x, live.y);
        let self_only = live.ob_mode || live.fixed_hide_mode;
        if !self_only {
            let observers = send_ref_msg_targets_at(
                self,
                actor_id,
                map_id,
                actor_x,
                actor_y,
                SEND_REF_MSG_RANGE,
            );
            for o in observers {
                self.sessions.departs.push((o, actor_id));
            }
        }
        self.remove_from_map(actor_id, map_id);
        let can_re_alive = self.entities.get(actor_id).is_some_and(|e| e.can_re_alive);
        let now = self.clock_ms;
        if let Some(e) = self.entities.get_mut(actor_id) {
            e.life_cycle.ghost_tick = now;
            if can_re_alive {
                e.flags.invisible = true;
            } else {
                e.life_cycle.ghost = true;
            }
        }
        if let Some(b) = self.entities.map_binding_mut(actor_id) {
            b.add_to_mapped = false;
            b.visible_actors.clear();
            b.is_visible_active = false;
        }
        let sess = self.sessions.get_mut(chr_name).expect("上面已确认存在");
        sess.stage = WorldStage::Left;
        debug_assert_eq!(sess.actor_id, Some(actor_id));
        true
    }

    /// **orphan 接线第二批**：取走本轮的「离世广播」事件（`(观察者, 离开者)`，保序，取走即清）。
    ///
    /// 供宿主把 `SM_DISAPPEAR(30)` 按 `[GateIdx, Socket]` 路由回**观察者自己**
    /// （oracle `BaseObject.DisappearA` ⇒ `SendRefMsg(RM_DISAPPEAR)` 广播，`BaseObject.cs:1519-1524`）。
    pub fn drain_departs(&mut self) -> Vec<(i32, i32)> {
        self.sessions.drain_departs()
    }

    fn leave_world_inner(&mut self, chr_name: &str, soft: bool) -> Result<(), SessionError> {
        let Some(sess) = self.sessions.get(chr_name) else {
            return Err(SessionError::NoSession);
        };
        // **A2 不变量（卡 `openmir2-makeghost-lifecycle-m3`）**：`stage=Left` 与 `actor_id=Some`
        // **并存是合法的**——`soft_close` 按 oracle `MakeGhost`（`BaseObject.Base.cs:484-495`）
        // 保留实体与 `actor_id`，只置 `ghost=true` 并摘格；`stage` 只表示「这个会话还接不接收/
        // 产不产生帧」，`actor_id` 只表示「世界里的实体还在不在」。
        // ⇒ `disconnect` 在 Left 上仍是**移除门**（oracle `WorldServer.cs:707-716` 的
        // `PlayObjectList.Remove` + `CloseUser`）：摘掉遗留 ghost 实体并清 `actor_id`。
        // 重复 `soft_close` 仍报 `NotInWorld`（帧面已在第一次发过，不得重发）。
        //
        // **这条移除门是谁调用的（F4 订正措辞）**：`drain_soft_close` 消费的
        // `soft_close_pending` 唯一生产者是 `handle_kick_account`（**账号级顶号**），
        // **不是** `CM_SOFTCLOSE`；玩家自己小退时，ghost 只能由网关的 `GateEvent::Closed`
        // 臂（客户端断开 GameGate 连接的副产品）收走。**世界侧没有兜底扫描** ⇒ 这是
        // 「客户端/协议行为」假设，不是代码结构保证；Closed 事件一旦丢失就是泄漏
        //（重进路径由 `enter_map_at` 收走，见那里的 F1 修复；既不重进也收不到 Closed 时才会滞留）。
        if sess.stage != WorldStage::InWorld {
            if soft {
                return Err(SessionError::NotInWorld);
            }
            let Some(actor_id) = sess.actor_id else {
                return Err(SessionError::NotInWorld);
            };
            // 离场标记（ghost 被删 ⇒ 扫描侧不发；与 oracle 守卫 `!Ghost` 同形）。
            self.record_departure_of(actor_id);
            self.entities.remove(actor_id);
            let sess = self.sessions.get_mut(chr_name).expect("上面已确认存在");
            sess.actor_id = None;
            return Ok(());
        }
        let actor_id = sess.actor_id.ok_or(SessionError::NotInWorld)?;
        let map_id = sess.map_id;
        // **DEV-HANDOFF-LIMBO（路线①，总监授权 2026-11-29）**：limbo 支——会话声称在世界
        // 但实体缺席（失败跨区迁移回滚的既成事实；oracle 无此态、纯自研机制无 parity 约束）。
        // 硬断线（`disconnect`）按移除门收口：无离世广播（无实体可格扫）、无格摘除，
        // `stage=Left` + `actor_id=None`；`soft_close` 不走此支（ghost 语义需要实体，
        // 维持 `NotInWorld`）。修前行为：下方取坐标 `Err(NotInWorld)` ⇒ stage 永不复位 ⇒
        // 重登被拒循环（行为牙 `limbo_session_does_not_lock_out_relogin` ①段红）。
        let Some(live) = self.entities.get(actor_id) else {
            if soft {
                return Err(SessionError::NotInWorld);
            }
            let sess = self.sessions.get_mut(chr_name).expect("上面已确认存在");
            sess.actor_id = None;
            sess.stage = WorldStage::Left;
            return Ok(());
        };
        let (actor_x, actor_y) = (live.x, live.y);
        let self_only = live.ob_mode || live.fixed_hide_mode;
        // **orphan 接线第二批**（oracle `BaseObject.DisappearA`，`BaseObject.cs:1519-1524`）：
        // 掉线/小退/顶号 ⇒ `PlayObject.MakeGhost`（`BaseObject.Base.cs:484-497`，玩家 `CanReAlive=false`
        // ⇒ `Ghost=true`）⇒ `DisappearA()` ⇒ `SendRefMsg(RM_DISAPPEAR, 0,0,0,0,"")`（`:1519-1524`）
        // ⇒ `SendRefMsg`（`BaseObject.Message.cs:385-444`）把 `RM_DISAPPEAR` **广播**给同图
        // ±`SendRefMsgRange`(=12) 格内 `Race==Play` 且 `!Ghost` 的玩家。
        //
        // **收件人 = 离开时刻的格扫结果**（`send_ref_msg_targets_at`，与 oracle 的
        // `CellMatch`/`GetCellInfo`/`ActorObject` 逐格扫同口径），**不再依据观察者的
        // `visible_actors`**：`SearchViewRange` 按 `SearchTime=1000` 节流（world tick 200ms ⇒
        // 约 1200ms 一次），用视野近似会把「观察者上次扫描之后才进入 ±12」的玩家漏掉，
        // 使其收不到消失帧（客户端留残影）。格扫在离开时刻实时计算，无此误差窗口。
        // 恒走冷路径（本仓不接 `SendRefMsgTick` 的 500ms `VisibleHumanList` 缓存；同
        // `bins/game-svr/src/chat.rs` 模块头约定）。
        //
        // `ObMode || FixedHideMode` 的离开者 oracle 只发自己（`:389-392`）⇒ 无广播。
        // **必须在 `entities.remove` / `remove_from_map` 之前采集**：格扫要读离开者所在格
        // （含同格其它对象）与其实体坐标。（DEV-HANDOFF-LIMBO：坐标与 self_only 改从上面
        // 的 `live` 取——limbo 支在实体缺席时已提前收口，走到这里实体必在。）
        if !self_only {
            let observers = send_ref_msg_targets_at(
                self,
                actor_id,
                map_id,
                actor_x,
                actor_y,
                SEND_REF_MSG_RANGE,
            );
            for o in observers {
                self.sessions.departs.push((o, actor_id));
            }
        }
        self.remove_from_map(actor_id, map_id);
        if soft {
            // oracle `MakeGhost`（`BaseObject.Base.cs:484-495`）：`Ghost = true; GhostTick = now;
            // DisappearA()` —— **不销毁对象**（它仍留在 `PlayObjectList`，由 `WorldServer.cs:707-716`
            // 的移除门收走）。本仓对应：实体留在 `entities` 里且 `ghost=true`，`actor_id` 保留；
            // 移除由 `disconnect`（上面的 Left 分支）承担。
            if let Some(e) = self.entities.get_mut(actor_id) {
                e.life_cycle.ghost = true;
            }
            if let Some(b) = self.entities.map_binding_mut(actor_id) {
                // `DeleteFromMap`（`Envirnoment.cs:635-661`）把 `AddToMaped` 置 false；
                // 视野列表整体失效（ghost 不再 `SearchViewRange`）。
                b.add_to_mapped = false;
                b.visible_actors.clear();
                b.is_visible_active = false;
            }
            let sess = self.sessions.get_mut(chr_name).expect("上面已确认存在");
            sess.stage = WorldStage::Left;
            sess.soft_close_count += 1;
            // **A2（显式断言）**：`stage=Left` 与 `actor_id=Some` 并存，且实体仍在世界表里。
            debug_assert_eq!(sess.stage, WorldStage::Left);
            debug_assert_eq!(sess.actor_id, Some(actor_id));
            debug_assert!(self.entities.get(actor_id).is_some_and(|e| e.ghost));
        } else {
            // 离场标记（硬移除时按删除瞬间的 ghost/fixed_hide；非 ghost 被删 ⇒ 扫描侧照发）。
            self.record_departure_of(actor_id);
            self.entities.remove(actor_id);
            let sess = self.sessions.get_mut(chr_name).expect("上面已确认存在");
            sess.actor_id = None;
            sess.stage = WorldStage::Left;
        }
        Ok(())
    }

    /// 从某张图的格子里摘除实体（按 `ActorId` 匹配）。
    ///
    /// `pub(crate)`：`world.rs` 的 `rollback_move`（走前格回滚）也要复用。
    pub(crate) fn remove_from_map(&mut self, actor_id: i32, map_id: usize) {
        let Some(e) = self.entities.get(actor_id) else {
            return;
        };
        let (x, y) = (e.x, e.y);
        let Some(map): Option<&mut MapGrid> = self.maps.get_mut(map_id) else {
            return;
        };
        let (cell, success) = map.get_cell_info_mut(x, y);
        if !success {
            return;
        }
        cell.obj_list
            .retain(|o| !(o.actor_object && o.cell_obj_id == actor_id));
        if cell.count() == 0 {
            cell.clear();
        }
    }
}

/// 会话操作失败原因（显式枚举：世界侧不允许静默失败）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionError {
    NoSession,
    AlreadyInWorld,
    NotInWorld,
    NoSuchMap,
    /// **P2-3a**：目标图在全局 `maps` 表里存在，但**不归本 World 拥有**（其它分片）。
    ///
    /// 与 [`SessionError::NoSuchMap`] 区分：前者是「注册表里没有这张图」，本变体是
    /// 「图存在、但本 World 是 stub」⇒ 跨片换图/落格必须 fail-closed（handoff 归 P2-5）。
    MapNotInShard,
    /// 目标格不可用（越界或不可走）——对应 C# `EnterAnotherMap` 返回 `false`
    ///（`AddToMap` → `AddMapObject` 返回 false，`PlayObject.cs:3779-3791`）。
    ///
    /// **返回前已完成 oracle 的回滚**：旧图旧坐标已恢复、旧格已重新登记
    ///（`PlayObject.cs:3787-3790`）；调用方看到的只是「这次切图没成功」，世界状态仍是
    /// 切图前的样子。
    ///
    /// 仅由 `switch_map_inner`（切图）产生；`enter_map`（进图）**不再**产生它——
    /// oracle `Initialize`（`BaseObject.Base.cs:14-23`）落格失败只「不进格表」，不移除角色。
    CellRejected,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::EntitySpawn;

    fn player(name: &str, x: i32, y: i32) -> EntitySpawn {
        let mut e = crate::EntitySpawn::new(0, name.to_string(), x, y);
        e.race = ACTOR_RACE_PLAY;
        e.view_range = 12;
        e.want_ref_msg = true;
        e
    }

    fn enter(world: &mut World, name: &str, map: usize, x: i32, y: i32) -> i32 {
        world.open_session(name);
        world
            .enter_map(name, player(name, x, y), map)
            .expect("进图应成功")
    }

    fn departs_sorted(world: &mut World) -> Vec<(i32, i32)> {
        let mut d = world.drain_departs();
        d.sort_unstable();
        d
    }

    /// 判据 a（牙①的反面）：**观察者 last-scan 之后**才进入 ±12 的玩家仍收到 depart。
    ///
    /// `late` 进图后不再 tick ⇒ 它的 `visible_actors` 为空（从未扫到离开者），旧实现
    /// （「`visible_actors` 含离开者」）会漏发；oracle 的离开时刻格扫必须仍把它算作收件人。
    #[test]
    fn depart_reaches_player_entered_after_last_scan() {
        let mut w = World::new(64, 64);
        let obs = enter(&mut w, "obs", 0, 10, 10);
        let leaver = enter(&mut w, "leaver", 0, 20, 10);
        // 第一次（也是最后一次）玩家 AOI 扫描：`SearchTime=1000` ⇒ 第 6 tick（1200ms）。
        for _ in 0..6 {
            w.tick();
        }
        assert!(
            w.entities
                .get(obs)
                .unwrap()
                .visible_actors
                .iter()
                .any(|v| v.target == leaver),
            "前提：obs 在最后一次扫描里看见 leaver"
        );
        // 扫描之后进入 ±12（距离开者 4 格），且之后不再扫描 ⇒ visible 恒空。
        let late = enter(&mut w, "late", 0, 16, 10);
        assert!(
            w.entities.get(late).unwrap().visible_actors.is_empty(),
            "前提：late 进入后没有扫过任何视野"
        );
        w.disconnect("leaver").expect("离开世界");
        assert_eq!(
            departs_sorted(&mut w),
            vec![(obs, leaver), (late, leaver)],
            "离开时刻格扫：last-scan 后进入 ±12 的 late 也必须收到"
        );
    }

    /// 判据 b（牙②的反面）：半径**恰为 12**（切比雪夫），12 收、13 不收。
    #[test]
    fn depart_range_is_exactly_twelve_cells() {
        let mut w = World::new(80, 80);
        let in_dx = enter(&mut w, "in_dx", 0, 22, 10); // dx=12
        let in_dy = enter(&mut w, "in_dy", 0, 10, 22); // dy=12
        let in_diag = enter(&mut w, "in_diag", 0, 22, 22); // dx=dy=12
        let _out_dx = enter(&mut w, "out_dx", 0, 23, 10); // dx=13
        let _out_dy = enter(&mut w, "out_dy", 0, 10, 23); // dy=13
        let _out_diag = enter(&mut w, "out_diag", 0, 23, 22); // dx=13
        let _leaver = enter(&mut w, "leaver", 0, 10, 10);
        w.disconnect("leaver").expect("离开世界");
        let got: Vec<i32> = departs_sorted(&mut w).into_iter().map(|(o, _)| o).collect();
        let mut want = vec![in_dx, in_dy, in_diag];
        want.sort_unstable();
        assert_eq!(got, want, "±12 边界内收；13 格（含对角）不收");
    }

    /// 判据 c（牙③的反面）：Ghost 玩家**不收到**；Ghost 离开者（oracle `MakeGhost` 后状态）
    /// **仍向非 Ghost 观察者广播**，且不收自己的帧。
    #[test]
    fn depart_skips_ghost_recipients_but_ghost_sender_still_broadcasts() {
        let mut w = World::new(64, 64);
        let live = enter(&mut w, "live", 0, 10, 10);
        let ghost = enter(&mut w, "ghost", 0, 12, 10);
        // 接收者 Ghost：`!targetObject.Ghost` 跳过。
        w.entities.get_mut(ghost).unwrap().life_cycle.ghost = true;
        let leaver = enter(&mut w, "leaver", 0, 14, 10);
        // 发送者 Ghost（`MakeGhost` 在 `DisappearA` 之前置位）：广播照发。
        w.entities.get_mut(leaver).unwrap().life_cycle.ghost = true;
        w.disconnect("leaver").expect("离开世界");
        assert_eq!(
            departs_sorted(&mut w),
            vec![(live, leaver)],
            "Ghost 接收者不收；离开者自身（Ghost）不收自己"
        );
    }

    /// 判据 d：**跨图不收到**（格扫只在离开者所在图的格表里进行），同图收。
    #[test]
    fn depart_is_same_map_only() {
        let mut w = World::with_maps(vec![(64, 64), (64, 64)]);
        let same = enter(&mut w, "same", 0, 12, 10);
        let _other = enter(&mut w, "other", 1, 12, 10); // 坐标在 ±12 内，但换了一张图
        let leaver = enter(&mut w, "leaver", 0, 10, 10);
        w.disconnect("leaver").expect("离开世界");
        assert_eq!(
            departs_sorted(&mut w),
            vec![(same, leaver)],
            "同图 ±12 收；异图（即使坐标相同）不收"
        );
    }

    /// 判据 e：场景回放 —— **先扫一次 → 再移动 → 再离开**，收件集合必须与离开时刻的
    /// 格扫结果逐项一致（不随后任何 `visible_actors` 变化漂移）。
    #[test]
    fn depart_recipients_match_grid_scan_after_scan_then_move() {
        let mut w = World::with_maps(vec![(80, 80)]);
        let a = enter(&mut w, "a", 0, 10, 10);
        let b = enter(&mut w, "b", 0, 40, 40); // 初始在远处，扫不到离开者
        let leaver = enter(&mut w, "leaver", 0, 12, 10);
        for _ in 0..6 {
            w.tick(); // 扫描一次：a 看见 leaver；b 太远
        }
        // `b` 在最后一次扫描之后移到离开者附近（同图切图落点；视野列表整体失效）。
        w.switch_map("b", 0, 20, 10).expect("同图落点");
        assert!(
            w.entities.get(b).unwrap().visible_actors.is_empty(),
            "前提：移动后 b 的视野列表已失效（没有新的扫描）"
        );
        let expected = send_ref_msg_targets_at(&w, leaver, 0, 12, 10, SEND_REF_MSG_RANGE);
        assert_eq!(expected, vec![a, b], "格扫口径（X 外层升序）：a 先于 b");
        w.disconnect("leaver").expect("离开世界");
        let got: Vec<i32> = departs_sorted(&mut w).into_iter().map(|(o, _)| o).collect();
        let mut want = expected;
        want.sort_unstable();
        assert_eq!(got, want, "depart 收件集合 == 离开时刻格扫结果");
    }

    fn dead_player_at(world: &mut World, name: &str, x: i32, y: i32, death_tick: i64) -> i32 {
        let id = enter(world, name, 0, x, y);
        if let Some(e) = world.entities.get_mut(id) {
            e.life_cycle.death = true;
            e.life_cycle.death_tick = death_tick;
            e.vitals.hp = 0;
        }
        id
    }

    /// W1：玩家死亡超时 strict `>` + 配置值（部署 90000 / 缺省 180000）。
    #[test]
    fn player_death_ghost_due_strict_gt_and_config() {
        let mut w = World::with_maps(vec![(64, 64)]);
        w.set_corpse_config(90_000, 5000, 300);
        let dead = dead_player_at(&mut w, "dead", 10, 10, 1_000);
        w.clock_ms = 1_000 + 90_000;
        assert!(
            !w.player_death_make_ghost_due(dead),
            "恰等 90000：strict > 不得 due"
        );
        w.clock_ms = 1_000 + 90_001;
        assert!(w.player_death_make_ghost_due(dead), "90001 必须 due");
        w.set_corpse_config(180_000, 5000, 300);
        w.clock_ms = 1_000 + 90_001;
        assert!(
            !w.player_death_make_ghost_due(dead),
            "配置 180000 时 90001 不得 due"
        );
        w.clock_ms = 1_000 + 180_001;
        assert!(w.player_death_make_ghost_due(dead));
    }

    /// W2：`make_ghost_player` 置 ghost/ghost_tick、摘格、记录 depart、session Left（保留 actor_id）、
    /// 幂等且不误伤活人/非世界会话；随后 disconnect 移除实体。
    #[test]
    fn make_ghost_player_flags_grid_depart_and_is_idempotent() {
        let mut w = World::with_maps(vec![(64, 64)]);
        let obs = enter(&mut w, "obs", 0, 12, 10);
        let dead = dead_player_at(&mut w, "dead", 10, 10, 1_000);
        w.clock_ms = 1_500;
        assert!(!w.make_ghost_player("obs"), "活人不得被死亡 ghost 路径处理");
        assert!(w.make_ghost_player("dead"));
        let e = w.entities.get(dead).unwrap();
        assert!(e.ghost, "玩家 CanReAlive=false ⇒ Ghost=true");
        assert!(!e.invisible, "玩家不置 Invisible");
        assert_eq!(e.ghost_tick, 1_500, "GhostTick = 当前世界钟");
        assert!(
            w.moving_object_at(0, 10, 10, true).is_none(),
            "DisappearA 必须从格表摘除"
        );
        let sess = w.session("dead").unwrap();
        assert_eq!(sess.stage, WorldStage::Left);
        assert_eq!(sess.actor_id, Some(dead), "Left 保留 actor_id 供宿主清理");
        assert_eq!(
            departs_sorted(&mut w),
            vec![(obs, dead)],
            "离场格扫记录 observer→dead（单帧 depart，D-A/T-353）"
        );
        assert!(!w.make_ghost_player("dead"), "已 ghost ⇒ 幂等 false");
        assert!(!w.make_ghost_player("missing"));
        w.disconnect("dead").expect("Left 上 disconnect 移除实体");
        assert!(w.entities.get(dead).is_none());
        assert_eq!(w.session("dead").unwrap().actor_id, None);
    }

    /// W2b：`ObMode || FixedHideMode`（self_only）离开者不推 observer departs；实体仍照常
    /// ghost/摘格/Left。oracle `SendRefMsg` 在 self_only 下只向自己 `SendMsg(RM_DISAPPEAR)`；
    /// Rust 沿用既有 leave/soft 偏差（不推 departs，self 帧差异记 T-353 补注）。
    #[test]
    fn make_ghost_player_self_only_skips_departs() {
        for (ob_mode, fixed_hide) in [(true, false), (false, true)] {
            let mut w = World::with_maps(vec![(64, 64)]);
            let obs = enter(&mut w, "obs", 0, 12, 10);
            let dead = dead_player_at(&mut w, "dead", 10, 10, 1_000);
            {
                let e = w.entities.get_mut(dead).unwrap();
                e.flags.ob_mode = ob_mode;
                e.flags.fixed_hide_mode = fixed_hide;
            }
            w.clock_ms = 1_500;
            assert!(w.make_ghost_player("dead"));
            assert!(
                departs_sorted(&mut w).is_empty(),
                "self_only 不得广播 observer（含 obs={obs}）"
            );
            let e = w.entities.get(dead).unwrap();
            assert!(e.ghost, "ghost 标记不受 self_only 影响");
            assert!(
                w.moving_object_at(0, 10, 10, true).is_none(),
                "仍必须从格表摘除"
            );
            assert_eq!(w.session("dead").unwrap().stage, WorldStage::Left);
            assert_eq!(w.session("dead").unwrap().actor_id, Some(dead));
        }
    }

    /// W4：非玩家/活人/已复活的死亡位不 due；`make_ghost_player` 仅玩家死亡超时可用。
    #[test]
    fn player_death_due_ignores_monsters_alive_and_revived() {
        let mut w = World::with_maps(vec![(64, 64)]);
        w.set_corpse_config(90_000, 5000, 300);
        let dead = dead_player_at(&mut w, "dead", 10, 10, 1_000);
        let live = enter(&mut w, "live", 0, 20, 20);
        let mon = w.add_entity({
            let mut e = EntitySpawn::new(0, "mon", 15, 15);
            e.race = 80;
            e.death = true;
            e.death_tick = 1_000;
            e
        });
        w.clock_ms = 1_000 + 90_001;
        assert!(w.player_death_make_ghost_due(dead));
        assert!(
            !w.player_death_make_ghost_due(mon),
            "怪物不归玩家死亡超时门（走 monai monster_ai_tick）"
        );
        assert!(!w.player_death_make_ghost_due(live), "活人不得 due");
        w.entities.get_mut(dead).unwrap().life_cycle.death = false;
        assert!(
            !w.player_death_make_ghost_due(dead),
            "复活清 Death 后不 due"
        );
    }
}
