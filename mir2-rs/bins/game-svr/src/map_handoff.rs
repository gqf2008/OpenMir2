//! **P2-5b：跨片/跨区换图 handoff 的三段提交运行时（协议骨架 + zone/shard 传输）**。
//!
//! 设计件：`docs/map-handoff-p2-5-design-20261208.md`（head `c6335fed2`）。与既有边界 handoff
//! （[`crate::handoff`]，两阶段、源从不放手）**不同**：换图簇（633/634/766/54/11029/801/807）
//! 是客户端**不可逆**的地图状态帧 ⇒ 目标区只能在源区已释放后（commit）出簇。
//!
//! 协议（成功路径；编号对应设计件 §2.2）：
//!
//! - **T0（源）**：world 产生 [`mir2_world_bevy::MapHandoffIntent`]（开关 `MIR2_MAP_HANDOFF=1`）；
//!   宿主在触发步后补记**走前格与触发步 ident**（`World::annotate_map_handoff_move`）；
//!   本模块在 `after_phase2` 把它变成 `offer{from, epoch, chr, spec, move_ident}` 投给目标节点。
//!   **源区不播这一拍的移动帧**（设计件 §2.4：帧由目标区 commit 后按 `move_ident` 同源补出）。
//! - **T+1（目标）**：`tick_top` 排 offer ⇒ 归属复核 ⇒ **registry 就绪门**（缺 registry ⇒
//!   **nack**，绝不出降级簇）⇒ `World::handoff_accept` **暂存**插入（`invisible=true`，
//!   **不进 AOI、不出任何帧**）⇒ 回 `prepared{ok}`。
//! - **T+2（源）**：`tick_top` 排 prepared：`ok` ⇒ 捕获组关系（A38）→ `World::release_entity`
//!   （离场帧走既有 departures）→ 把 [`ReleasedMapHandoff`] 交给宿主做 A35-b 七表 detach →
//!   发 `commit{epoch}`；`!ok`/超时/落点不可路由 ⇒ **走位按失败**：坐标回滚到走前格
//!   （`World::rollback_map_handoff_move`）、解冻、无帧（设计件 §2.5）。
//! - **T+2/T+3（目标）**：`tick_top` 排 commit ⇒ provisional 转正（恢复可见性）⇒
//!   **只有这里**补记一条 `MapChange`（宿主下行段用既有 `sessionwire::map_change_frames`
//!   出完整簇）⇒ 若有触发步再补一条移动帧（宿主的 FRAMES 段在簇之后出）⇒ 回 `commit_ack`。
//!   commit 到达时暂存实体已不存在（冻结期断线/踢人/软关，设计件 §2.7）⇒ 不出簇，回
//!   `abort(EntityGone)`（源区按「作废」计 `commit_abandoned`，**不是**双死态）。
//!
//! 失败/幂等（设计件 §2.5）：prepared 丢失 = 源区超时回滚；重复 offer = 按
//! `(源, id, epoch)` 去重后**重 ack**；commit 丢失 = 源区重发 ≤ [`MAP_HANDOFF_COMMIT_RETRY`]
//! 次；目标 provisional 租约 [`MAP_HANDOFF_PROVISIONAL_TTL`] 到期 ⇒ 自删并回 `abort`；源区
//! prepared-ok 后 detach 失败（会话随断线消失）⇒ 宿主调 [`MapHandoffRuntime::abort_after_release`]
//! 让目标区自删暂存；若源区**已释���**却收到 `LeaseExpired` abort / 重发耗尽 ⇒ `commit_lost`
//! （**双死态报警**，需人工介入）。
//!
//! **默认关闭**：宿主只在 `MIR2_MAP_HANDOFF=1` 时构造本运行时；未构造 ⇒ 所有合流点走原
//! fail-closed 路径，行为一字不变。zone 模式（`MIR2_ZONES`）与 shard 模式（`MIR2_SHARDS>1`）
//! 共用同一协议，只是 [`MapHandoffLayout`] 的归属谓词不同（设计件 §1.3）。
//!
//! **本阶段边界**：本文件只做传输/状态机/判据；区 k 的 `SPACEMOVE`/`MoveToHome` 外图落点
//! （需要在源区或目标区解析落格，设计件 O5）留给 P2-5c/e；`route_enter` 主路径已接通。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use mir2_world_bevy::{GroupState, MapChange, MirrorSpec, World};

use crate::glog;
use crate::zone::RegionLayout;

/// 环境开关（默认关；只认字面 `1`，其它值都按关处理）。
pub(crate) const ENV_MAP_HANDOFF: &str = "MIR2_MAP_HANDOFF";

/// **测试专用故障注入开关（默认关）**：只认字面 `route`。置位后目标区在 `accept_offer`
/// 的归属检查处强制 `nack RouteMismatch` ⇒ 源区在 **commit 前**回滚并回 `SM_MOVEFAIL(28)`，
/// 用于窗口观测 map-handoff 失败臂（卡 `openmir2-map-handoff-failure-arm-injection`：
/// 自然窗口冻结期内客户端无重发，失败臂不可达）。未设/其它值 ⇒ 关，默认路径零变化。
pub(crate) const ENV_MAP_HANDOFF_TEST_FAIL: &str = "MIR2_MAP_HANDOFF_TEST_FAIL";
/// 注入取值：`route` = offer 之后、prepared/commit 之前强制 RouteMismatch。
pub(crate) const TEST_FAIL_ROUTE: &str = "route";

/// offer 等待 prepared 的最大 tick 数（超过 ⇒ 源区解冻/回滚）。
pub(crate) const MAP_HANDOFF_TIMEOUT_TICKS: u64 = 3;
/// commit 重发上限（源区持「已释放 + 等 commit-ack」时）。
pub(crate) const MAP_HANDOFF_COMMIT_RETRY: u8 = 3;
/// 目标区 provisional 租约（收不到 commit ⇒ 到期自删并发 abort）。
pub(crate) const MAP_HANDOFF_PROVISIONAL_TTL: u64 = 6;
/// 去重/已提交表的回收窗口（表有界）。
pub(crate) const MAP_HANDOFF_DUP_TTL_TICKS: u64 = 2 * (MAP_HANDOFF_TIMEOUT_TICKS + 1);

/// `MIR2_MAP_HANDOFF=1` 才开；其它值（含未设）都关——**不猜**。
pub(crate) fn enabled_from_env() -> bool {
    match std::env::var(ENV_MAP_HANDOFF) {
        Ok(v) => v.trim() == "1",
        Err(_) => false,
    }
}

/// 注入取值解析（纯函数；**只认字面 `route`**，其余一律关——不猜）。
pub(crate) fn test_fail_route_from_value(v: &str) -> bool {
    v.trim() == TEST_FAIL_ROUTE
}

/// `MIR2_MAP_HANDOFF_TEST_FAIL=route` 才开；未设/其它值都关。
pub(crate) fn test_fail_route_from_env() -> bool {
    match std::env::var(ENV_MAP_HANDOFF_TEST_FAIL) {
        Ok(v) => test_fail_route_from_value(&v),
        Err(_) => false,
    }
}

/// 目标区拒收原因（进计数与日志；nack 不外发自由文本）。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MapHandoffNack {
    /// 目标区没有该图的 registry（map_file/flag/desc 任一缺失）⇒ 不得出降级簇冒充换图簇。
    MissingRegistry,
    /// 落点不归本节点（路由错/布局漂移）。
    RouteMismatch,
    /// 落格失败（越界/墙格/图不存在）。
    RefusedCell,
    /// 同 id 被真实体占用且不能按已持有处理。
    RefusedOccupied,
}

/// 源区 → 目标区的三段提交第一段。
#[derive(Debug)]
pub(crate) struct MapHandoffOffer {
    /// 源节点（区/片）号。
    pub from: u8,
    /// offer 身份：源端该 actor 这次 pending epoch 的起始 tick。
    pub epoch: u64,
    /// 本次**发送** tick（诊断；同 epoch 重发会变）。
    pub at_tick: u64,
    /// 角色名（宿主搬迁包按它索引）。
    pub chr_name: String,
    /// 目标状态（id/map/x/y/外观/可见性/主人/朝向…）。
    pub spec: MirrorSpec,
    /// `SpaceMove` 变体（route 为 `None`）。
    pub space_move_show: Option<bool>,
    /// 触发步 ident（`CM_WALK/CM_RUN/CM_HORSERUN`；0 = 无触发步）。目标区在 commit 后用
    /// 它出这一拍被源区抑制掉的移动帧（设计件 §2.4：源区不播、目标区按缓存同源构造）。
    pub move_ident: u16,
}

/// 目标区 → 源区的回执（第二段）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct MapHandoffPrepared {
    pub to: u8,
    pub from: u8,
    pub id: i32,
    pub epoch: u64,
    pub ok: bool,
    pub nack: Option<MapHandoffNack>,
}

/// 源区 → 目标区的提交（第三段）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct MapHandoffCommit {
    pub to: u8,
    pub from: u8,
    pub id: i32,
    pub epoch: u64,
}

/// 目标区 → 源区的提交回执。
#[derive(Debug, Clone, Copy)]
pub(crate) struct MapHandoffCommitAck {
    pub to: u8,
    pub from: u8,
    pub id: i32,
    pub epoch: u64,
}

/// 目标区 → 源区的失败通知（provisional 租约到期 / commit 无暂存）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct MapHandoffAbort {
    pub to: u8,
    pub from: u8,
    pub id: i32,
    pub epoch: u64,
    pub reason: MapHandoffAbortReason,
}

/// [`MapHandoffAbort`] 的原因。
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum MapHandoffAbortReason {
    /// provisional 租约到期（commit 丢失）。
    LeaseExpired,
    /// 目标区暂存实体已不存在（冻结期断线/踢人/软关 ⇒ 实体被 release）⇒ 放弃本轮，
    /// 源区按「玩家已下线」处理（**不是**双死态，不报 `commit_lost` ERR）。
    EntityGone,
}

/// 一个节点（区或片）的邮箱（五条队列；节点线程互相 push、各自 tick 顶排水）。
#[derive(Default)]
pub(crate) struct MapHandoffMail {
    offers: Vec<MapHandoffOffer>,
    prepared: Vec<MapHandoffPrepared>,
    commits: Vec<MapHandoffCommit>,
    commit_acks: Vec<MapHandoffCommitAck>,
    aborts: Vec<MapHandoffAbort>,
}

pub(crate) type MapHandoffMailbox = Arc<Mutex<MapHandoffMail>>;

/// 新建一组邮箱（节点数 = 区数/片数）。
pub(crate) fn new_mailboxes(node_count: usize) -> Vec<MapHandoffMailbox> {
    (0..node_count)
        .map(|_| Arc::new(Mutex::new(MapHandoffMail::default())))
        .collect()
}

/// 生产用：进程内共享邮箱（zone 与 shard 互斥；节点数不一致 ⇒ fail-closed panic）。
///
/// zone 模式的 `ZoneHost` 与 shard 模式的 sim 线程在**不同构造路径**上；邮箱本身是
/// `Arc<Mutex<…>>` 的可共享容器，进程级惰性初始化不引入第二个可变真源。单测一律用
/// [`new_mailboxes`] 显式注入，不碰本函数。
pub(crate) fn shared_mailboxes(node_count: usize) -> Vec<MapHandoffMailbox> {
    static BOXES: OnceLock<Vec<MapHandoffMailbox>> = OnceLock::new();
    let v = BOXES.get_or_init(|| new_mailboxes(node_count));
    assert_eq!(
        v.len(),
        node_count,
        "map handoff 邮箱节点数不一致（首次 vs 本次 {node_count}）：zone/shard 模式必须互斥"
    );
    v.clone()
}

/// 归属谓词：一个谓词、两种实现（设计件 §1.3）。
#[derive(Clone)]
pub(crate) enum MapHandoffLayout {
    /// 区模式：`RegionLayout::zone_of`（**目标格**所在区）。
    Zone(Arc<RegionLayout>),
    /// 片模式：`ShardLayout::shard_of_map`（图级；片内坐标无分区语义）。
    // P2-5d（shard 传输）接生产构造；构造级牙已覆盖。
    #[allow(dead_code)]
    Shard(Arc<crate::shard::ShardLayout>),
}

impl MapHandoffLayout {
    /// 落点归属节点；`None` = 不属任何节点（越界坐标）⇒ 调用方按失败处理。
    pub(crate) fn owner_of(&self, map_id: usize, x: i32, y: i32) -> Option<u8> {
        match self {
            MapHandoffLayout::Zone(l) => l
                .zone_of(map_id, x, y)
                .and_then(|z| u8::try_from(z.index()).ok()),
            MapHandoffLayout::Shard(l) => l.shard_of_map(map_id).map(|s| s.get()),
        }
    }
}

/// 源区在 prepared-ok 之后交给宿主的「已释放」记录：宿主据此做 A35-b 七表 detach。
#[derive(Debug)]
pub(crate) struct ReleasedMapHandoff {
    pub id: i32,
    pub chr_name: String,
    /// 接受方节点（真正插入实体的区/片）。
    pub target: u8,
    /// 实体释放前的组关系（A38：组关系跟着人走）。
    pub group: GroupState,
    pub epoch: u64,
}

/// 本运行时的失败/诊断计数（每节点私有；perf TSV 列归 P2-5f）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MapHandoffCounters {
    pub intent: u64,
    pub offered: u64,
    pub prepared: u64,
    pub committed: u64,
    pub committed_source: u64,
    pub refused: u64,
    pub nack_missing_registry: u64,
    pub timeout: u64,
    pub commit_lost: u64,
    /// 已释放后因对端实体消失而放弃的轮次（断线/踢人/软关；非双死态）。
    pub commit_abandoned: u64,
    pub provisional_expired: u64,
    /// 目标区收到源区 abort 后自删的暂存轮次（detach 失败/双端对账）。
    pub provisional_aborted: u64,
    pub dup_dropped: u64,
    pub map_change_handoff_offered: u64,
    /// 终端回执因「本人尚未在目标区在线登记」被暂存的次数（每 tick 每条 +1；诊断用，
    /// 正常应在会话迁移 attach 后 1–2 tick 内清零——见 [`MapHandoffRuntime::requeue_term_acks`]）。
    pub term_ack_deferred: u64,
}

#[derive(Debug)]
struct SourcePending {
    epoch: u64,
    target: u8,
    first_tick: u64,
    prepared: bool,
    commit_sends: u8,
    last_commit_tick: u64,
    alarmed: bool,
    /// 走前格（`move_ident != 0` 时由宿主经 `annotate_map_handoff_move` 补记）
    /// ⇒ nack/超时/无法路由时回滚到这里（设计件 §2.5「走位按失败」）。
    from: Option<(i32, i32)>,
}

#[derive(Debug)]
struct Provisional {
    epoch: u64,
    accepted_tick: u64,
    was_invisible: bool,
    spec: MirrorSpec,
    space_move_show: Option<bool>,
    move_ident: u16,
}

/// 每节点一个的 map handoff 运行时（节点线程内持有，无锁竞争）。
pub(crate) struct MapHandoffRuntime {
    node: u8,
    layout: MapHandoffLayout,
    boxes: Vec<MapHandoffMailbox>,
    /// 目标区出完整换图簇所需的注册表（缺 ⇒ nack，见 [`Self::cluster_ready`]）。
    registry: Option<mir2_envir::MapRegistry>,
    /// **测试专用注入（默认关）**：`MIR2_MAP_HANDOFF_TEST_FAIL=route` 时目标区强制
    /// `nack RouteMismatch`（commit 前失败臂）；生产未设 env ⇒ 恒 `false`，分支不改变默认行为。
    test_fail_route: bool,
    /// **测试专用**：显式声明「这些图出簇就绪」，绕开真地图文件（见 `set_test_cluster_ready`）。
    #[cfg(test)]
    test_cluster_maps: Option<Vec<usize>>,
    pending: HashMap<i32, SourcePending>,
    provisional: HashMap<(u8, i32), Provisional>,
    /// `(源, id) → (最大已处理 epoch, 最近处理 tick)`（offer 去重；TTL 回收）。
    last_epoch: HashMap<(u8, i32), (u64, u64)>,
    /// `(源, id) → (已提交 epoch, 最近 tick)`（commit 幂等重 ack；TTL 回收）。
    last_commit: HashMap<(u8, i32), (u64, u64)>,
    /// **commit 后**要在目标区下行段补出的移动帧（源区在触发步那一拍已抑制）。
    post_moves: Vec<MapHandoffPostMove>,
    /// 终端客户端回执队列（见 [`MapHandoffTermAck`]）。
    term_acks: Vec<MapHandoffTermAck>,
    counters: MapHandoffCounters,
}

/// 目标区转正后要补的移动帧（宿主下行段按 `move_ident` 用既有 `move_frame` 同源构造）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct MapHandoffPostMove {
    pub actor_id: i32,
    pub move_ident: u16,
}

/// **终端客户端回执（卡 `openmir2-map-handoff-ack-order-align`，方案 1）**：换图触发的走位/转身
/// ack 与 oracle 同步序对齐——成功在 commit（簇 + 补移动帧）**之后**回 `+GD`；走位触发失败回
/// `SM_MOVEFAIL(28)`（转身触发恒回 `+GD`，oracle `ClientChangeDir` 恒 true）。
///
/// 由宿主 FRAMES 段在 `drain_map_change` + post_moves 发射**之后**消费；`ok` 与 fail 互斥，
/// 每轮恰一条（终态去重由 `pending` 移除 + `last_commit` 幂等支保证）。目标区 commit 时本人
/// 可能还没完成会话迁移 attach（本区在线表无登记）⇒ 宿主把 `ok` 回执经
/// [`MapHandoffRuntime::requeue_term_acks`] 暂存，下个 FRAMES 段重试。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MapHandoffTermAck {
    pub actor_id: i32,
    pub ok: bool,
}

impl MapHandoffRuntime {
    pub(crate) fn new(
        node: u8,
        layout: MapHandoffLayout,
        boxes: Vec<MapHandoffMailbox>,
        registry: Option<mir2_envir::MapRegistry>,
    ) -> Self {
        Self {
            node,
            layout,
            boxes,
            registry,
            test_fail_route: test_fail_route_from_env(),
            #[cfg(test)]
            test_cluster_maps: None,
            pending: HashMap::new(),
            provisional: HashMap::new(),
            last_epoch: HashMap::new(),
            last_commit: HashMap::new(),
            post_moves: Vec::new(),
            term_acks: Vec::new(),
            counters: MapHandoffCounters::default(),
        }
    }

    /// **合流点（目标区下行段）**：取走 commit 后待补的移动帧（保序；每 tick 清空）。
    pub(crate) fn take_post_moves(&mut self) -> Vec<MapHandoffPostMove> {
        std::mem::take(&mut self.post_moves)
    }

    /// 取本 tick 待发的终端客户端回执（宿主 FRAMES 段消费；见 [`MapHandoffTermAck`]）。
    pub(crate) fn take_term_acks(&mut self) -> Vec<MapHandoffTermAck> {
        std::mem::take(&mut self.term_acks)
    }

    /// **终端回执重排队**（见 [`MapHandoffTermAck`]）：目标区 FRAMES 段消费时本人还不在
    /// **本区**在线登记表（会话迁移 attach 尚未落到本区）⇒ `+GD` 发不出去，塞回队列下个
    /// FRAMES 段重试。宿主只回塞「实体仍在世」的条目（commit 后断线 ⇒ 不回塞，不永挂）。
    pub(crate) fn requeue_term_acks(&mut self, acks: Vec<MapHandoffTermAck>) {
        if acks.is_empty() {
            return;
        }
        self.counters.term_ack_deferred += acks.len() as u64;
        self.term_acks.extend(acks);
    }

    /// **测试专用**：声明哪些图「目标区有 registry 可出完整簇」。生产走真 registry。
    #[cfg(test)]
    pub(crate) fn set_test_cluster_ready(&mut self, map_ids: &[usize]) {
        self.test_cluster_maps = Some(map_ids.to_vec());
    }

    /// 读数（测试/未来 perf TSV 列；P2-5f 接列前宿主不读）。
    #[allow(dead_code)]
    #[must_use]
    pub(crate) fn counters(&self) -> MapHandoffCounters {
        self.counters
    }

    /// **目标区出簇前置**：registry 必须有该图的 map_file + flag + desc；缺一项 ⇒ `false`
    /// （调用方必须 nack，**不得**用降级簇冒充换图簇）。
    #[must_use]
    pub(crate) fn cluster_ready(&self, map_id: usize) -> bool {
        #[cfg(test)]
        if let Some(ids) = self.test_cluster_maps.as_ref() {
            return ids.contains(&map_id);
        }
        let Some(reg) = self.registry.as_ref() else {
            return false;
        };
        reg.map_file_name_of(map_id).is_some()
            && reg.flag_of(map_id).is_some()
            && reg.map_desc_of(map_id).is_some()
    }

    fn take_mail(&self) -> MapHandoffMail {
        let Some(b) = self.boxes.get(usize::from(self.node)) else {
            return MapHandoffMail::default();
        };
        let mut m = b.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *m)
    }

    fn push<F: FnOnce(&mut MapHandoffMail)>(&self, to: u8, f: F) {
        if let Some(b) = self.boxes.get(usize::from(to)) {
            let mut m = b.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut m);
        }
    }

    fn send_commit(&self, to: u8, from: u8, id: i32, epoch: u64) {
        self.push(to, |m| {
            m.commits.push(MapHandoffCommit {
                to,
                from,
                id,
                epoch,
            });
        });
    }

    fn send_commit_ack(&self, to: u8, id: i32, epoch: u64) {
        self.push(to, |m| {
            m.commit_acks.push(MapHandoffCommitAck {
                to,
                from: self.node,
                id,
                epoch,
            });
        });
    }

    fn send_abort(&self, to: u8, id: i32, epoch: u64) {
        self.send_abort_reason(to, id, epoch, MapHandoffAbortReason::LeaseExpired);
    }

    fn send_abort_reason(&self, to: u8, id: i32, epoch: u64, reason: MapHandoffAbortReason) {
        self.push(to, |m| {
            m.aborts.push(MapHandoffAbort {
                to,
                from: self.node,
                id,
                epoch,
                reason,
            });
        });
    }

    /// **冻结期下线（§2.7）**：源区 prepared-ok 已释放实体，但七表 detach 失败（会话已随
    /// 断线消失）⇒ 通知目标区作废本轮（其暂存实体自删），不再发 commit / 不报双死 ERR。
    pub(crate) fn abort_after_release(&mut self, id: i32) {
        let Some(p) = self.pending.remove(&id) else {
            return;
        };
        self.send_abort_reason(p.target, id, p.epoch, MapHandoffAbortReason::EntityGone);
        self.counters.commit_abandoned += 1;
        glog!(
            "WRN",
            "map handoff 作废：节点 {} 实体 {} 已释放但会话搬迁失败（冻结期下线？）→ 目标 {} epoch {} ⇒ 回 abort（累计 {}）",
            self.node,
            id,
            p.target,
            p.epoch,
            self.counters.commit_abandoned
        );
    }

    fn send_prepared(&self, to: u8, id: i32, epoch: u64, ok: bool, nack: Option<MapHandoffNack>) {
        self.push(to, |m| {
            m.prepared.push(MapHandoffPrepared {
                to,
                from: self.node,
                id,
                epoch,
                ok,
                nack,
            });
        });
    }

    fn release_flag(&self, world: &mut World, id: i32) {
        if let Some(e) = world.entities.get_mut(id) {
            e.flags.map_handoff_pending = false;
        }
    }

    /// **失败路径统一收口（§2.5）**：有走前格 ⇒ 回滚坐标 + 解冻（走位按失败，无帧）；
    /// 无走前格（`CM_TURN` 转身触发等）⇒ 只解冻。
    fn rollback_source(&self, world: &mut World, id: i32, from: Option<(i32, i32)>) {
        match from {
            Some((fx, fy)) => world.rollback_map_handoff_move(id, fx, fy),
            None => self.release_flag(world, id),
        }
    }

    /// **tick 顶（phase1 之前）**：
    /// 1. 源区排水 prepared / commit-ack / abort；
    /// 2. 目标区排水 commit（转正 + **只在此处**记 `MapChange` + 回执）；
    /// 3. 目标区排水 offer（暂存接管 + prepared 回执）。
    ///
    /// 返回本 tick 源区**已释放**（可交 A35-b detach）的记录。
    pub(crate) fn tick_top(&mut self, world: &mut World, tick: u64) -> Vec<ReleasedMapHandoff> {
        let mail = self.take_mail();
        let mut released = Vec::new();

        // ---- 1) 源区侧 ----
        for ack in mail.prepared {
            if ack.to != self.node {
                continue;
            }
            let Some(p) = self.pending.get(&ack.id) else {
                continue; // 重复 ack / 已回滚
            };
            if p.epoch != ack.epoch || p.prepared || ack.from != p.target {
                continue;
            }
            if !ack.ok {
                let target = p.target;
                let epoch = p.epoch;
                let from = p.from;
                self.pending.remove(&ack.id);
                self.rollback_source(world, ack.id, from);
                // **方案 1 终端回执**：走位触发 ⇒ 28；转身触发 ⇒ +GD（oracle 跨服支
                // `ServerIndex != ...` ⇒ `SpaceMoved=true; ChangeSpaceMove(...)`，result 不动
                // ⇒ `ClientChangeDir==true`。同服 `EnterAnotherMap` 失败支不走本路径，由
                // cm-turn 的同步失败回 28）。
                self.term_acks.push(MapHandoffTermAck {
                    actor_id: ack.id,
                    ok: from.is_none(),
                });
                self.counters.refused += 1;
                if ack.nack == Some(MapHandoffNack::MissingRegistry) {
                    self.counters.nack_missing_registry += 1;
                }
                glog!(
                    "WRN",
                    "map handoff 被拒：节点 {} 实体 {} ← 目标 {}（epoch {}，原因 {:?}）⇒ 解冻/回滚",
                    self.node,
                    ack.id,
                    target,
                    epoch,
                    ack.nack
                );
                continue;
            }
            // **A38**：组关系必须在 release_entity **之前**捕获。
            let group = world.entities.group(ack.id).cloned().unwrap_or_default();
            let chr_name = world
                .sessions
                .iter()
                .find(|s| s.actor_id == Some(ack.id))
                .map_or_else(String::new, |s| s.chr_name.clone());
            let removed = world.release_entity(ack.id);
            let target = p.target;
            let epoch = p.epoch;
            if let Some(p) = self.pending.get_mut(&ack.id) {
                p.prepared = true;
                p.commit_sends = 1;
                p.last_commit_tick = tick;
            }
            self.send_commit(target, self.node, ack.id, epoch);
            self.counters.prepared += 1;
            glog!(
                "INF",
                "map handoff 源区释放：节点 {} 实体 {} (removed={removed}) → 目标 {} epoch {} tick {}",
                self.node,
                ack.id,
                target,
                epoch,
                tick
            );
            released.push(ReleasedMapHandoff {
                id: ack.id,
                chr_name,
                target,
                group,
                epoch,
            });
        }
        for ca in mail.commit_acks {
            if ca.to != self.node {
                continue;
            }
            let Some(p) = self.pending.get(&ca.id) else {
                continue;
            };
            if p.epoch != ca.epoch || !p.prepared {
                continue;
            }
            self.pending.remove(&ca.id);
            self.counters.committed_source += 1;
            glog!(
                "INF",
                "map handoff 提交完成：节点 {} 实体 {} 已在目标 {} 转正 epoch {} tick {}",
                self.node,
                ca.id,
                ca.from,
                ca.epoch,
                tick
            );
        }
        for abort in mail.aborts {
            if abort.to != self.node {
                continue;
            }
            let Some(p) = self.pending.get(&abort.id) else {
                // **目标区侧**：源区作废（detach 失败/租约对账）⇒ 自删暂存实体，不留幽灵。
                // 同时把该轮记进 `last_commit`：源区已发出的 commit（同一 tick 之前投递）
                // 随后到达时按幂等重 ack 静默吸收（源区该轮 pending 已删，ack 无副作用）。
                let key = (abort.from, abort.id);
                if let Some(prov) = self.provisional.get(&key) {
                    if prov.epoch == abort.epoch {
                        self.provisional.remove(&key);
                        let _ = world.release_entity(abort.id);
                        self.last_commit.insert(key, (abort.epoch, tick));
                        self.counters.provisional_aborted += 1;
                        glog!(
                            "WRN",
                            "map handoff 暂存作废：节点 {} 自删实体 {}（源 {} epoch {} 原因 {:?}）",
                            self.node,
                            abort.id,
                            abort.from,
                            abort.epoch,
                            abort.reason
                        );
                    }
                } else if abort.reason == MapHandoffAbortReason::EntityGone
                    && self
                        .last_commit
                        .get(&key)
                        .is_some_and(|&(epoch, _)| epoch == abort.epoch)
                {
                    // **竞态**：commit 已转正后才收到「源区作废」（冻结期下线：源已释放实体但
                    // detach 失败）⇒ 回收目标区实体（玩家已离线），不留无会话幽灵。
                    // 仅 `EntityGone` 生效——`LeaseExpired` 的迟到 abort 不能抹掉合法已提交轮次。
                    self.last_commit.remove(&key);
                    let _ = world.release_entity(abort.id);
                    self.counters.commit_abandoned += 1;
                    glog!(
                        "WRN",
                        "map handoff 转正后作废：节点 {} 回收实体 {}（源 {} epoch {} 已离线）",
                        self.node,
                        abort.id,
                        abort.from,
                        abort.epoch
                    );
                }
                continue;
            };
            if p.epoch != abort.epoch {
                continue;
            }
            let released_already = p.prepared;
            let from = p.from;
            self.pending.remove(&abort.id);
            if released_already && abort.reason == MapHandoffAbortReason::EntityGone {
                // 冻结期断线/踢人/软关：目标暂存实体已被 release ⇒ 本轮作废（玩家已下线，
                // **不是**双死态：不再有客户端会停在错图）。
                self.counters.commit_abandoned += 1;
                glog!(
                    "WRN",
                    "map handoff 作废：节点 {} 实体 {} 已在目标 {} 释放（epoch {}，冻结期下线）",
                    self.node,
                    abort.id,
                    abort.from,
                    abort.epoch
                );
            } else if released_already {
                // **双死态**：源区已释放、目标区租约到期 ⇒ 实体两边都不在了。必须报警。
                self.counters.commit_lost += 1;
                glog!(
                    "ERR",
                    "map handoff 双死态：节点 {} 实体 {} 已释放但目标 {} 未收到 commit（epoch {}，原因 {:?}）⇒ 需人工介入",
                    self.node,
                    abort.id,
                    abort.from,
                    abort.epoch,
                    abort.reason
                );
            } else {
                self.rollback_source(world, abort.id, from);
                self.term_acks.push(MapHandoffTermAck {
                    actor_id: abort.id,
                    ok: from.is_none(),
                });
                self.counters.refused += 1;
            }
        }

        // ---- 2) 目标区侧：commit（转正 + 出簇路径的唯一写入点） ----
        for c in mail.commits {
            if c.to != self.node {
                continue;
            }
            let key = (c.from, c.id);
            if let Some(prov) = self.provisional.get(&key) {
                if prov.epoch != c.epoch {
                    // 旧轮 commit：按 abort 告知源区（源区若已释放 ⇒ commit_lost 报警）。
                    self.send_abort(c.from, c.id, prov.epoch);
                    continue;
                }
                let spec = prov.spec.clone();
                let show = prov.space_move_show;
                let was_invisible = prov.was_invisible;
                let move_ident = prov.move_ident;
                self.provisional.remove(&key);
                // **冻结期下线（§2.7）**：暂存实体已被 release（断线/踢人/软关）⇒ 不出簇、
                // 不记 MapChange，回 abort(EntityGone) 让源区按「作废」处理（非双死态）。
                if world.entities.get(c.id).is_none() {
                    self.counters.commit_abandoned += 1;
                    // **F7（84 review c8a97344）**：记入 `last_commit` ⇒ 源区已发出的 commit
                    // **重发**（abort 尚未被源区读到前会按 `after_phase2` 重试）随后到达时，
                    // 命中「无暂存但已提交 ⇒ 幂等重 ack」支静默吸收，不误报 `commit_lost` ERR。
                    self.last_commit.insert(key, (c.epoch, tick));
                    self.send_abort_reason(
                        c.from,
                        c.id,
                        c.epoch,
                        MapHandoffAbortReason::EntityGone,
                    );
                    glog!(
                        "WRN",
                        "map handoff 作废：节点 {} 暂存实体 {} 已不存在（冻结期下线）⇒ 不出簇 epoch {}",
                        self.node,
                        c.id,
                        c.epoch
                    );
                    continue;
                }
                // 转正：恢复可见性（暂存期恒 invisible）、清冻结位。
                if let Some(e) = world.entities.get_mut(c.id) {
                    e.flags.invisible = was_invisible;
                    e.flags.map_handoff_pending = false;
                }
                // **只有这里**补记 `MapChange`：宿主下行段用既有构造出完整换图簇。
                world.note_map_handoff_map_change(MapChange {
                    actor_id: c.id,
                    map_id: spec.map_id,
                    x: spec.x,
                    y: spec.y,
                    space_move_show: show,
                });
                // 源区在触发步那一拍抑制了移动帧（§2.4）⇒ 转正后由本区下行段补出。
                if move_ident != 0 {
                    self.post_moves.push(MapHandoffPostMove {
                        actor_id: c.id,
                        move_ident,
                    });
                }
                // **方案 1 终端回执**：成功 +GD 在簇 + 移动帧**之后**由宿主发出（FRAMES 段消费）。
                self.term_acks.push(MapHandoffTermAck {
                    actor_id: c.id,
                    ok: true,
                });
                self.last_commit.insert(key, (c.epoch, tick));
                self.counters.committed += 1;
                self.send_commit_ack(c.from, c.id, c.epoch);
                glog!(
                    "INF",
                    "map handoff 目标区转正：节点 {} 实体 {} @map {} ({},{}) 来自 {} epoch {} tick {}",
                    self.node,
                    c.id,
                    spec.map_id,
                    spec.x,
                    spec.y,
                    c.from,
                    c.epoch,
                    tick
                );
                continue;
            }
            // 无暂存：可能是 commit 重发（已转正）⇒ 幂等重 ack；否则源区已释放而目标无暂存 ⇒ 双死。
            if self
                .last_commit
                .get(&key)
                .is_some_and(|&(epoch, _)| epoch == c.epoch)
            {
                self.send_commit_ack(c.from, c.id, c.epoch);
                continue;
            }
            self.counters.commit_lost += 1;
            glog!(
                "ERR",
                "map handoff 目标区无暂存：节点 {} 实体 {} 来自 {} epoch {}（租约已过期/从未 prepared）⇒ 回 abort + commit_lost",
                self.node,
                c.id,
                c.from,
                c.epoch
            );
            self.send_abort(c.from, c.id, c.epoch);
        }

        // ---- 3) 目标区侧：offer（暂存接管 + prepared 回执） ----
        self.last_epoch
            .retain(|_, (_, seen)| tick.saturating_sub(*seen) <= MAP_HANDOFF_DUP_TTL_TICKS);
        self.last_commit
            .retain(|_, (_, seen)| tick.saturating_sub(*seen) <= MAP_HANDOFF_DUP_TTL_TICKS);
        for offer in mail.offers {
            self.accept_offer(world, offer, tick);
        }
        released
    }

    fn accept_offer(&mut self, world: &mut World, offer: MapHandoffOffer, tick: u64) {
        let key = (offer.from, offer.spec.id);
        // 按 offer 身份去重：迟到重发 ⇒ 丢弃 + 重 ack（不重复插入）。
        if let Some(&(last_epoch, _)) = self.last_epoch.get(&key) {
            if offer.epoch <= last_epoch {
                self.counters.dup_dropped += 1;
                let ok = self
                    .provisional
                    .get(&key)
                    .is_some_and(|p| p.epoch == offer.epoch)
                    || self
                        .last_commit
                        .get(&key)
                        .is_some_and(|&(epoch, _)| epoch == offer.epoch);
                self.send_prepared(offer.from, offer.spec.id, offer.epoch, ok, None);
                return;
            }
        }
        let (ok, nack) = if self.test_fail_route {
            // **测试注入（默认关）**：在归属检查处强制 RouteMismatch ⇒ 走 prepared(!ok) 失败臂
            // （offer 之后、prepared/commit 之前失败；不插入暂存、不出帧）。未设 env ⇒ 不可达。
            glog!(
                "WRN",
                "map handoff 测试注入 MIR2_MAP_HANDOFF_TEST_FAIL=route：节点 {} 实体 {} 来自 {} epoch {} ⇒ 强制 RouteMismatch（offer 后、prepared 前）",
                self.node,
                offer.spec.id,
                offer.from,
                offer.epoch
            );
            (false, Some(MapHandoffNack::RouteMismatch))
        } else if self
            .layout
            .owner_of(offer.spec.map_id, offer.spec.x, offer.spec.y)
            != Some(self.node)
        {
            (false, Some(MapHandoffNack::RouteMismatch))
        } else if !self.cluster_ready(offer.spec.map_id) {
            // **禁降级簇**：缺 registry ⇒ nack，不插入、不出帧。
            (false, Some(MapHandoffNack::MissingRegistry))
        } else {
            match world.handoff_accept(&offer.spec) {
                mir2_world_bevy::HandoffAccept::Promoted
                | mir2_world_bevy::HandoffAccept::Inserted
                | mir2_world_bevy::HandoffAccept::AlreadyHeld => (true, None),
                mir2_world_bevy::HandoffAccept::RefusedOccupied => {
                    (false, Some(MapHandoffNack::RefusedOccupied))
                }
                mir2_world_bevy::HandoffAccept::RefusedCell => {
                    (false, Some(MapHandoffNack::RefusedCell))
                }
            }
        };
        if ok {
            let was_invisible = world
                .entities
                .get(offer.spec.id)
                .map_or(offer.spec.invisible, |e| e.invisible);
            if let Some(e) = world.entities.get_mut(offer.spec.id) {
                // 暂存态：AOI 不可见、冻结；**不出任何帧**（帧只在 commit 后由宿主下行段出）。
                e.flags.invisible = true;
                e.flags.map_handoff_pending = true;
            }
            self.provisional.insert(
                key,
                Provisional {
                    epoch: offer.epoch,
                    accepted_tick: tick,
                    was_invisible,
                    spec: offer.spec.clone(),
                    space_move_show: offer.space_move_show,
                    move_ident: offer.move_ident,
                },
            );
            glog!(
                "INF",
                "map handoff 暂存接管：节点 {} 实体 {} {} @map {} ({},{}) 来自 {} epoch {} at {}（未出帧）",
                self.node,
                offer.spec.id,
                offer.chr_name,
                offer.spec.map_id,
                offer.spec.x,
                offer.spec.y,
                offer.from,
                offer.epoch,
                offer.at_tick
            );
        } else {
            self.counters.refused += 1;
            if nack == Some(MapHandoffNack::MissingRegistry) {
                self.counters.nack_missing_registry += 1;
            }
            glog!(
                "WRN",
                "map handoff nack：节点 {} 实体 {} 来自 {} epoch {} 原因 {:?}",
                self.node,
                offer.spec.id,
                offer.from,
                offer.epoch,
                nack
            );
        }
        self.last_epoch.insert(key, (offer.epoch, tick));
        self.send_prepared(offer.from, offer.spec.id, offer.epoch, ok, nack);
    }

    /// **barrier2 之后**：源区发 offer/超时回滚/commit 重发；目标区 provisional 租约到期自删。
    pub(crate) fn after_phase2(&mut self, world: &mut World, tick: u64) {
        // 源区超时（未 prepared）。
        let expired: Vec<(i32, Option<(i32, i32)>)> = self
            .pending
            .iter()
            .filter(|(_, p)| {
                !p.prepared && tick.saturating_sub(p.first_tick) > MAP_HANDOFF_TIMEOUT_TICKS
            })
            .map(|(id, p)| (*id, p.from))
            .collect();
        for (id, from) in expired {
            self.pending.remove(&id);
            self.rollback_source(world, id, from);
            self.term_acks.push(MapHandoffTermAck {
                actor_id: id,
                ok: from.is_none(),
            });
            self.counters.timeout += 1;
            glog!(
                "WRN",
                "map handoff 超时：节点 {} 实体 {} 在 {} tick 内未 prepared ⇒ 解冻/回滚（累计 {}）",
                self.node,
                id,
                MAP_HANDOFF_TIMEOUT_TICKS,
                self.counters.timeout
            );
        }
        // 源区 commit 重发（prepared 后等 commit-ack）。
        let retries: Vec<(i32, u8, u64, u8)> = self
            .pending
            .iter()
            .filter(|(_, p)| p.prepared && !p.alarmed)
            .filter(|(_, p)| tick.saturating_sub(p.last_commit_tick) >= 1)
            .map(|(id, p)| (*id, p.target, p.epoch, p.commit_sends))
            .collect();
        for (id, target, epoch, sends) in retries {
            if sends >= MAP_HANDOFF_COMMIT_RETRY {
                if let Some(p) = self.pending.get_mut(&id) {
                    p.alarmed = true;
                    p.last_commit_tick = tick;
                }
                self.counters.commit_lost += 1;
                glog!(
                    "ERR",
                    "map handoff commit 丢失：节点 {} 实体 {} → 目标 {} 重发 {} 次无回执（epoch {}）⇒ 双死态风险，需人工介入",
                    self.node,
                    id,
                    target,
                    sends,
                    epoch
                );
                continue;
            }
            if let Some(p) = self.pending.get_mut(&id) {
                p.commit_sends += 1;
                p.last_commit_tick = tick;
            }
            self.send_commit(target, self.node, id, epoch);
        }
        // 目标区 provisional 租约。
        let stale: Vec<((u8, i32), u64)> = self
            .provisional
            .iter()
            .filter(|(_, p)| tick.saturating_sub(p.accepted_tick) > MAP_HANDOFF_PROVISIONAL_TTL)
            .map(|(k, p)| (*k, p.epoch))
            .collect();
        for ((source, id), epoch) in stale {
            self.provisional.remove(&(source, id));
            // 暂存实体自删（会话若已 attach，由宿主断线路径另行清理；此处只保证不留下
            // AOI 之外的“影子实体”）。
            let _ = world.release_entity(id);
            self.counters.provisional_expired += 1;
            self.send_abort(source, id, epoch);
            glog!(
                "WRN",
                "map handoff provisional 租约到期：节点 {} 自删暂存实体 {}（源 {} epoch {}）⇒ 回 abort",
                self.node,
                id,
                source,
                epoch
            );
        }
        // 源区：world 意图 → offer。
        for intent in world.take_map_handoff_intents() {
            self.counters.intent += 1;
            self.offer_intent(world, &intent, tick);
        }
    }

    fn offer_intent(
        &mut self,
        world: &mut World,
        intent: &mir2_world_bevy::MapHandoffIntent,
        tick: u64,
    ) {
        if self.pending.contains_key(&intent.actor_id) {
            return;
        }
        let from = if intent.move_ident != 0 {
            Some((intent.from_x, intent.from_y))
        } else {
            None
        };
        let Some(target) = self.layout.owner_of(intent.to_map, intent.x, intent.y) else {
            self.rollback_source(world, intent.actor_id, from);
            self.term_acks.push(MapHandoffTermAck {
                actor_id: intent.actor_id,
                ok: from.is_none(),
            });
            self.counters.refused += 1;
            glog!(
                "WRN",
                "map handoff 意图落点不属任何节点：节点 {} 实体 {} → map {} ({},{}) ⇒ 回滚",
                self.node,
                intent.actor_id,
                intent.to_map,
                intent.x,
                intent.y
            );
            return;
        };
        if target == self.node {
            self.rollback_source(world, intent.actor_id, from);
            self.term_acks.push(MapHandoffTermAck {
                actor_id: intent.actor_id,
                ok: from.is_none(),
            });
            self.counters.refused += 1;
            glog!(
                "WRN",
                "map handoff 意图落点归本节点：节点 {} 实体 {} ⇒ 不走协议（布局/入口矛盾）",
                self.node,
                intent.actor_id
            );
            return;
        }
        let Some(mut spec) = crate::region_loop::mirror_spec_for(world, intent.actor_id) else {
            self.rollback_source(world, intent.actor_id, from);
            self.term_acks.push(MapHandoffTermAck {
                actor_id: intent.actor_id,
                ok: from.is_none(),
            });
            self.counters.refused += 1;
            return;
        };
        spec.map_id = intent.to_map;
        spec.x = intent.x;
        spec.y = intent.y;
        let epoch = self
            .pending
            .entry(intent.actor_id)
            .or_insert(SourcePending {
                epoch: tick,
                target,
                first_tick: tick,
                prepared: false,
                commit_sends: 0,
                last_commit_tick: tick,
                alarmed: false,
                from,
            })
            .epoch;
        let chr_name = intent.chr_name.clone();
        self.push(target, |m| {
            m.offers.push(MapHandoffOffer {
                from: self.node,
                epoch,
                at_tick: tick,
                chr_name,
                spec: spec.clone(),
                space_move_show: intent.space_move_show,
                move_ident: intent.move_ident,
            });
        });
        self.counters.offered += 1;
        glog!(
            "INF",
            "map handoff offer：节点 {} 实体 {} {} → 节点 {} epoch {} tick {}",
            self.node,
            intent.actor_id,
            intent.chr_name,
            target,
            epoch,
            tick
        );
    }

    /// **合流点 ③**：宿主 `tick_phase_rest` 看到「目标图不归本片」的 `MapChange` 时改走这里
    /// （正常不可达：world 在开关开启时已改产 intent；本函数是防御性第二道）。
    ///
    /// 返回 `true` = 已按 offer 路由；`false` = 无法路由（调用方计防御计数）。
    pub(crate) fn route_foreign_map_change(
        &mut self,
        world: &mut World,
        ev: MapChange,
        tick: u64,
    ) -> bool {
        let Some(target) = self.layout.owner_of(ev.map_id, ev.x, ev.y) else {
            return false;
        };
        if target == self.node || self.pending.contains_key(&ev.actor_id) {
            return false;
        }
        let Some(mut spec) = crate::region_loop::mirror_spec_for(world, ev.actor_id) else {
            return false;
        };
        spec.map_id = ev.map_id;
        spec.x = ev.x;
        spec.y = ev.y;
        let chr_name = world
            .sessions
            .iter()
            .find(|s| s.actor_id == Some(ev.actor_id))
            .map_or_else(String::new, |s| s.chr_name.clone());
        let epoch = self
            .pending
            .entry(ev.actor_id)
            .or_insert(SourcePending {
                epoch: tick,
                target,
                first_tick: tick,
                prepared: false,
                commit_sends: 0,
                last_commit_tick: tick,
                alarmed: false,
                from: None,
            })
            .epoch;
        self.push(target, |m| {
            m.offers.push(MapHandoffOffer {
                from: self.node,
                epoch,
                at_tick: tick,
                chr_name,
                spec,
                space_move_show: ev.space_move_show,
                move_ident: 0,
            });
        });
        self.counters.map_change_handoff_offered += 1;
        true
    }
}

/// **ZK-2（设计卡 `zonek-cross-zone-maptransfer` 决策 D-1）：切片即注入落点谓词**。
///
/// 判定与执行解耦：只要 zone 切片开启（有布局）就把 `ZoneRouterMap` 注入 world，**不受**
/// `MIR2_MAP_HANDOFF` 开关控制；开关只置 `map_handoff_enabled`——决定「外目标 ⇒ 三段提交
/// intent」还是「外目标 ⇒ 拒绝（回滚零帧 + `unowned_refusal_count` + WRN）」。
///
/// 为什么必须这样：`World::route_target_is_local` 在未注入 router 时退回 map 级
/// `is_map_owned`（zone 模式恒 true）⇒ 开关关时源区会**本地换图到别区 rect**（静默错区，
/// 旧行为面）。ZK-2 后该形态消灭：要么移交，要么拒绝。
///
/// 红检（变异牙）：把本函数的 `set_map_handoff_router` 挪到 `if handoff_enabled` 内 ⇒
/// `zonek_zk2_tests::switch_off_refuses_foreign_route_zero_frames` 必红（退回本地换图）。
pub(crate) fn install_zone_router(
    world: &mut World,
    node: u8,
    layout: &Arc<RegionLayout>,
    handoff_enabled: bool,
) {
    world.set_map_handoff_router(u32::from(node), Arc::new(ZoneRouterMap(Arc::clone(layout))));
    world.set_map_handoff_enabled(handoff_enabled);
}

/// **宿主的 zone 模式适配**：把 `RegionLayout::zone_of` 暴露给 world 的落点谓词。
pub(crate) struct ZoneRouterMap(pub(crate) Arc<RegionLayout>);

impl mir2_world_bevy::MapHandoffRouter for ZoneRouterMap {
    fn node_of(&self, map_id: usize, x: i32, y: i32) -> Option<u32> {
        self.0
            .zone_of(map_id, x, y)
            .and_then(|z| u32::try_from(z.index()).ok())
    }
}

/// **宿主的 shard 模式适配**：图级归属（P2-5d 接生产构造；构造级牙已覆盖）。
#[allow(dead_code)]
pub(crate) struct ShardRouterMap(pub(crate) Arc<crate::shard::ShardLayout>);

impl mir2_world_bevy::MapHandoffRouter for ShardRouterMap {
    fn node_of(&self, map_id: usize, _x: i32, _y: i32) -> Option<u32> {
        self.0.shard_of_map(map_id).map(|s| u32::from(s.get()))
    }
}

// —— 构造级牙（合成两 World + 显式邮箱；不碰全局/不写盘）。 ——
#[cfg(test)]
mod tests {
    use super::*;
    use mir2_world_bevy::entity::ACTOR_RACE_PLAY;
    use mir2_world_bevy::{EntitySpawn, MapHandoffIntent, MapHandoffTrigger};

    fn player(name: &str, x: i32, y: i32) -> EntitySpawn {
        let mut e = EntitySpawn::new(0, name, x, y);
        e.race = ACTOR_RACE_PLAY;
        e.level = 10;
        e.hp = 200;
        e.max_hp = 200;
        e
    }

    fn two_shard_layout() -> Arc<crate::shard::ShardLayout> {
        Arc::new(
            crate::shard::ShardLayout::from_table(
                2,
                vec![
                    crate::shard::ShardId::new(0),
                    crate::shard::ShardId::new(0),
                    crate::shard::ShardId::new(1),
                    crate::shard::ShardId::new(1),
                ],
            )
            .expect("两片布局"),
        )
    }

    /// 源 World 拥有图 0/1，目标 World 拥有图 2/3（其它图按 1×1 stub 语义即可，不参与路径）。
    fn rig() -> (
        World,
        World,
        MapHandoffRuntime,
        MapHandoffRuntime,
        Vec<MapHandoffMailbox>,
    ) {
        let layout = two_shard_layout();
        let boxes = new_mailboxes(2);
        let mut src = World::with_maps(vec![(16, 16), (16, 16), (1, 1), (1, 1)]);
        src.set_map_ownership(&[true, true, false, false]);
        let mut dst = World::with_maps(vec![(1, 1), (1, 1), (16, 16), (16, 16)]);
        dst.set_map_ownership(&[false, false, true, true]);
        src.open_session("hero");
        src.enter_map("hero", player("hero", 3, 3), 0)
            .expect("源进图");
        dst.open_session("hero");
        let mut rt_src = MapHandoffRuntime::new(
            0,
            MapHandoffLayout::Shard(layout.clone()),
            boxes.clone(),
            None,
        );
        let mut rt_dst =
            MapHandoffRuntime::new(1, MapHandoffLayout::Shard(layout), boxes.clone(), None);
        rt_src.set_test_cluster_ready(&[]);
        rt_dst.set_test_cluster_ready(&[2, 3]);
        (src, dst, rt_src, rt_dst, boxes)
    }

    fn intent_for(src: &World) -> MapHandoffIntent {
        let id = src.session("hero").unwrap().actor_id.unwrap();
        MapHandoffIntent {
            actor_id: id,
            chr_name: "hero".into(),
            from_map: 0,
            to_map: 2,
            x: 5,
            y: 6,
            space_move_show: None,
            trigger: MapHandoffTrigger::Route,
            move_ident: 0,
            from_x: 0,
            from_y: 0,
        }
    }

    /// 触发步 variant：`move_ident` 非 0 + 走前格 `from=(2,3)`（回滚/目标区出帧用）。
    fn move_intent_for(src: &World) -> MapHandoffIntent {
        let mut intent = intent_for(src);
        intent.move_ident = mir2_protocol::messages::CM_RUN;
        intent.from_x = 2;
        intent.from_y = 3;
        intent
    }

    #[test]
    fn three_phase_commit_only_emits_map_change_on_commit() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        assert_eq!(rt_src.counters().offered, 1, "源区发 1 条 offer");
        assert!(src.entities.get(id).is_some(), "offer 阶段源实体仍在");

        // 目标 tick_top：暂存 + prepared。
        rt_dst.tick_top(&mut dst, 11);
        assert!(dst.entities.get(id).is_some(), "目标暂存插入");
        assert!(dst.entities.get(id).unwrap().invisible, "暂存态必须不可见");
        assert!(
            dst.sessions.map_changes().is_empty(),
            "暂存阶段绝不出换图簇（三段提交的第二段）"
        );
        assert!(
            rt_dst.take_post_moves().is_empty(),
            "暂存阶段绝不出触发步移动帧（源区已抑制、目标区只 commit 后补）"
        );

        // 源 tick_top：收 prepared ⇒ 释放 + commit。
        let released = rt_src.tick_top(&mut src, 12);
        assert_eq!(released.len(), 1, "prepared-ok 才释放源实体");
        assert_eq!(released[0].id, id);
        assert!(src.entities.get(id).is_none(), "源实体已释放");

        // 目标 tick_top：收 commit ⇒ 转正 + MapChange。
        rt_dst.tick_top(&mut dst, 13);
        let events = dst.sessions.map_changes();
        assert_eq!(events.len(), 1, "commit 后才恰有 1 条换图事件");
        assert_eq!((events[0].map_id, events[0].x, events[0].y), (2, 5, 6));
        assert!(
            !dst.entities.get(id).unwrap().invisible,
            "commit 后恢复可见性"
        );
        let moves = rt_dst.take_post_moves();
        assert_eq!(moves.len(), 1, "commit 后恰补一条触发步移动帧");
        assert_eq!(moves[0].actor_id, id);
        assert_eq!(
            moves[0].move_ident,
            mir2_protocol::messages::CM_RUN,
            "补出的移动帧 ident = 源区缓存的触发步 ident"
        );

        // 源收 commit_ack ⇒ 事务完成。
        rt_src.tick_top(&mut src, 14);
        assert_eq!(rt_src.counters().committed_source, 1);
        assert_eq!(rt_src.counters().committed, 0, "源区不记目标侧提交");
        assert_eq!(rt_dst.counters().committed, 1);
    }

    #[test]
    fn missing_registry_nacks_and_never_inserts_or_emits() {
        let (mut src, mut dst, mut rt_src, rt_dst, _boxes) = rig();
        // 目标区改为「无任何图就绪」⇒ 必须 nack。
        let mut rt_dst = rt_dst;
        rt_dst.set_test_cluster_ready(&[]);
        let intent = intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11);
        assert!(
            dst.entities.get(id).is_none(),
            "缺 registry 必须 nack：不得插入暂存实体"
        );
        assert!(
            dst.sessions.map_changes().is_empty(),
            "缺 registry 不得出帧"
        );
        assert_eq!(rt_dst.counters().nack_missing_registry, 1, "nack 计数");

        // 源区收到 nack ⇒ 解冻、回滚（实体仍在、冻结位清）。
        rt_src.tick_top(&mut src, 12);
        assert!(src.entities.get(id).is_some(), "nack 后源实体保留");
        assert!(!src.entities.get(id).unwrap().map_handoff_pending);
        assert_eq!(rt_src.counters().refused, 1);
    }

    /// **ack 次序对齐（卡 `openmir2-map-handoff-ack-order-align`，方案 1）· 运行时回执牙**：
    /// ① 成功 commit ⇒ 目标区恰一条 `Ok`（宿主 FRAMES 段在簇 + 移动帧之后发 `+GD`）；
    /// ② nack / 超时 ⇒ 源区恰一条 `Fail`（宿主发 `SM_MOVEFAIL(28)`）；
    /// ③ 去重：commit 重发幂等、迟到 abort 均不再补发；④ 转身触发（move_ident=0）失败支也推 `Ok`。
    ///
    /// 红检：删任一处 `term_acks.push` ⇒ 对应断言红；把 `ok` 取反 ⇒ ①/② 互变红。
    #[test]
    fn term_acks_ok_once_after_commit_fail_on_nack_timeout_and_turn_is_ok() {
        let ok = |id: i32| MapHandoffTermAck {
            actor_id: id,
            ok: true,
        };
        let fail = |id: i32| MapHandoffTermAck {
            actor_id: id,
            ok: false,
        };
        // ① 成功轮（走位触发）：commit ⇒ 恰一条 Ok；源区无回执；重发/迟到 abort 不补。
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11);
        rt_src.tick_top(&mut src, 12);
        rt_dst.tick_top(&mut dst, 13);
        assert_eq!(rt_dst.take_term_acks(), vec![ok(id)], "commit 后恰一条 Ok");
        assert!(rt_src.take_term_acks().is_empty(), "源区成功轮无回执");
        rt_src.after_phase2(&mut src, 14); // 未读 commit_ack ⇒ 重发 commit
        rt_dst.tick_top(&mut dst, 15);
        assert!(
            rt_dst.take_term_acks().is_empty(),
            "commit 重发幂等、不双发"
        );
        rt_src.abort_after_release(id); // 迟到 abort（EntityGone）
        rt_dst.tick_top(&mut dst, 16);
        assert!(rt_dst.take_term_acks().is_empty(), "迟到 abort 不补发");
        assert!(
            rt_src.take_term_acks().is_empty(),
            "abort_after_release 无客户端回执"
        );
        // ⑤ 重排队：宿主发现本人还没在本区在线表（迁移 attach 未落）⇒ requeue 后原样取回。
        rt_dst.requeue_term_acks(vec![ok(id)]);
        assert_eq!(
            rt_dst.take_term_acks(),
            vec![ok(id)],
            "requeue 后下轮原样取回"
        );
        assert_eq!(rt_dst.counters().term_ack_deferred, 1, "暂存计数 +1");
        rt_dst.requeue_term_acks(Vec::new());
        assert_eq!(rt_dst.counters().term_ack_deferred, 1, "空回塞不计数");

        // ② nack（缺 registry）：源区恰一条 Fail，且进簇失败不动客户端图。
        let (mut src, mut dst, mut rt_src, rt_dst, _boxes) = rig();
        let mut rt_dst = rt_dst;
        rt_dst.set_test_cluster_ready(&[]);
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11);
        rt_src.tick_top(&mut src, 12);
        assert_eq!(
            rt_src.take_term_acks(),
            vec![fail(id)],
            "nack ⇒ 恰一条 Fail"
        );
        assert!(rt_dst.take_term_acks().is_empty());
        assert!(
            dst.sessions.map_changes().is_empty(),
            "进簇失败不动客户端图（无簇事件）"
        );

        // ②′ 超时：源区恰一条 Fail。
        let (mut src, _dst, mut rt_src, _rt_dst, _boxes) = rig();
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_src.after_phase2(&mut src, 10 + MAP_HANDOFF_TIMEOUT_TICKS + 2);
        assert_eq!(
            rt_src.take_term_acks(),
            vec![fail(id)],
            "超时 ⇒ 恰一条 Fail"
        );

        // ④ 转身触发（move_ident=0、from=None）：失败支也推 Ok（oracle ClientChangeDir 恒 true）。
        let (mut src, mut dst, mut rt_src, rt_dst, _boxes) = rig();
        let mut rt_dst = rt_dst;
        rt_dst.set_test_cluster_ready(&[]);
        let intent = intent_for(&src); // move_ident=0
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11);
        rt_src.tick_top(&mut src, 12);
        assert_eq!(rt_src.take_term_acks(), vec![ok(id)], "转身失败支仍回 +GD");
    }

    #[test]
    fn duplicate_offer_is_deduped_and_reacked() {
        // 同一份 offer 投两次（同 epoch）⇒ 目标只插入一次、第二次丢弃但重 ack。
        let (src, mut dst, _rt_src, _rt_dst, _rig_boxes) = rig();
        let intent = intent_for(&src);
        let _id = intent.actor_id;
        let mut spec = crate::region_loop::mirror_spec_for(&src, _id).unwrap();
        spec.map_id = 2;
        spec.x = 5;
        spec.y = 6;
        // 目标邮箱直投两条同 epoch offer（模拟每 tick 重发/ack 延迟）。
        let boxes = crate::map_handoff::new_mailboxes(2);
        // 用 rig 的邮箱不便拿到；改为重新造一个目标运行时 + 独立邮箱。
        let layout = two_shard_layout();
        let mut rt =
            MapHandoffRuntime::new(1, MapHandoffLayout::Shard(layout), boxes.clone(), None);
        rt.set_test_cluster_ready(&[2, 3]);
        for _ in 0..2 {
            boxes[1].lock().unwrap().offers.push(MapHandoffOffer {
                from: 0,
                epoch: 10,
                at_tick: 11,
                chr_name: "hero".into(),
                spec: spec.clone(),
                space_move_show: None,
                move_ident: 0,
            });
        }
        rt.tick_top(&mut dst, 11);
        assert_eq!(rt.counters().prepared, 0, "accept_offer 不记 prepared 计数");
        assert_eq!(rt.counters().dup_dropped, 1, "同 epoch 迟到重发被丢弃");
        // 两份 prepared（第二份是重 ack）。
        let prepared = boxes[0].lock().unwrap().prepared.len();
        assert_eq!(prepared, 2, "重复 offer 必须重 ack");
        let _ = (_rt_dst, _id);
    }

    #[test]
    fn provisional_ttl_expiry_aborts_and_releases_target_entity() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, boxes) = rig();
        let intent = intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11); // prepared；源未读 ack ⇒ 不释放、不 commit
        assert!(dst.entities.get(id).is_some());
        // 目标租约到期（> TTL）⇒ 自删 + abort。
        let late = 11 + MAP_HANDOFF_PROVISIONAL_TTL + 1;
        rt_dst.after_phase2(&mut dst, late);
        assert!(dst.entities.get(id).is_none(), "租约到期自删暂存实体");
        assert_eq!(rt_dst.counters().provisional_expired, 1);
        assert!(dst.sessions.map_changes().is_empty());
        // 源收到 abort（未释放）⇒ 解冻回滚。先丢掉「源还没读的 prepared」（模拟 ack 丢失），
        // 否则源会在同一 tick 先按 prepared 释放——那是另一条路径（commit_lost 用例）。
        boxes[0].lock().unwrap().prepared.clear();
        rt_src.tick_top(&mut src, late + 1);
        assert!(src.entities.get(id).is_some());
        assert!(!src.entities.get(id).unwrap().map_handoff_pending);
        assert_eq!(rt_src.counters().refused, 1);
        assert_eq!(rt_src.counters().commit_lost, 0, "未释放 ⇒ 不是双死态");
    }

    #[test]
    fn commit_lost_after_release_is_alarmed() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, boxes) = rig();
        let intent = intent_for(&src);
        let _id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11);
        let released = rt_src.tick_top(&mut src, 12);
        assert_eq!(released.len(), 1);
        // 模拟 commit 丢失：把源刚发出的 commit 从目标邮箱里丢掉（目标收不到）。
        boxes[1].lock().unwrap().commits.clear();
        let late = 11 + MAP_HANDOFF_PROVISIONAL_TTL + 1;
        rt_dst.after_phase2(&mut dst, late);
        rt_src.tick_top(&mut src, late + 1);
        assert_eq!(
            rt_src.counters().commit_lost,
            1,
            "源已释放 + abort ⇒ 双死态报警"
        );
        assert_eq!(rt_src.counters().refused, 0, "不能当普通回滚吞掉");
    }

    #[test]
    fn foreign_map_change_routes_to_offer() {
        let (mut src, _dst, mut rt_src, _rt_dst, _boxes) = rig();
        let id = src.session("hero").unwrap().actor_id.unwrap();
        let ev = MapChange {
            actor_id: id,
            map_id: 2,
            x: 5,
            y: 6,
            space_move_show: None,
        };
        assert!(
            rt_src.route_foreign_map_change(&mut src, ev, 20),
            "外图改用 offer"
        );
        assert_eq!(rt_src.counters().map_change_handoff_offered, 1);
        let local = MapChange {
            actor_id: id,
            map_id: 1,
            x: 5,
            y: 6,
            space_move_show: None,
        };
        assert!(
            !rt_src.route_foreign_map_change(&mut src, local, 21),
            "本图 MapChange 不路由"
        );
    }

    /// **§2.5 nack 回滚**：目标区拒收（缺 registry）⇒ 源区「走位按失败处理」——坐标回滚到
    /// 走前格、清冻结位、无帧。
    ///
    /// 红检：删掉 `rollback_source` 的 `rollback_map_handoff_move` 调用（只解冻）⇒ 坐标断言红。
    #[test]
    fn nack_rolls_back_trigger_step_to_origin_and_unfreezes() {
        let (mut src, mut dst, mut rt_src, rt_dst, _boxes) = rig();
        let mut rt_dst = rt_dst;
        rt_dst.set_test_cluster_ready(&[]); // 缺 registry ⇒ nack
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        // 模拟「已走出一格」：实体当前 (3,3)；意图的走前格 = (2,3)。
        assert_eq!(
            (
                src.entities.get(id).unwrap().x,
                src.entities.get(id).unwrap().y
            ),
            (3, 3)
        );
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11); // nack prepared 回源
        rt_src.tick_top(&mut src, 12);
        assert!(src.entities.get(id).is_some(), "nack 后源实体保留");
        let e = src.entities.get(id).unwrap();
        assert_eq!((e.x, e.y), (2, 3), "走位按失败：回滚到走前格");
        assert!(!e.map_handoff_pending, "解冻");
        assert!(
            src.sessions.map_changes().is_empty(),
            "失败路径不得出换图事件"
        );
        assert_eq!(rt_src.counters().refused, 1);
        assert_eq!(rt_src.counters().commit_lost, 0);
    }

    /// **§5 注入②：源超时**（目标区从未 prepared）⇒ 回滚到走前格 + 解冻 + `timeout` 计数。
    ///
    /// 红检：删掉 `after_phase2` 超时支的 `rollback_source` ⇒ 坐标/计数断言红。
    #[test]
    fn source_timeout_rolls_back_and_unfreezes() {
        let (mut src, _dst, mut rt_src, _rt_dst, _boxes) = rig();
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10); // offer 发出，目标区无人处理
        rt_src.after_phase2(&mut src, 10 + MAP_HANDOFF_TIMEOUT_TICKS + 1);
        let e = src.entities.get(id).unwrap();
        assert_eq!((e.x, e.y), (2, 3), "超时同样按走位失败回滚");
        assert!(!e.map_handoff_pending, "超时解冻");
        assert_eq!(rt_src.counters().timeout, 1);
        assert_eq!(rt_src.counters().refused, 0, "超时单独计数，不混入 refused");
    }

    /// **§2.7 冻结期下线（目标侧）**：暂存实体被 release（断线）后 commit 到达 ⇒ 不出簇、
    /// 不记 MapChange，回 `abort(EntityGone)`；源区按「作废」处理（`commit_abandoned`），
    /// **不得**报双死态 `commit_lost`。
    ///
    /// 红检：删掉 commit 支的「实体不存在 ⇒ EntityGone abort」守卫 ⇒ MapChange 断言红。
    #[test]
    fn commit_after_target_entity_gone_aborts_without_frames() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11); // 暂存
        rt_src.tick_top(&mut src, 12); // 源释放 + commit
                                       // 目标区冻结期断线：暂存实体被 release（会话未 attach / 已下线）。
        assert!(dst.release_entity(id));
        rt_dst.tick_top(&mut dst, 13); // commit 到达：实体已不在
        assert!(
            dst.sessions.map_changes().is_empty(),
            "实体已下线 ⇒ 绝不出换图簇"
        );
        assert!(rt_dst.take_post_moves().is_empty(), "不下发移动帧");
        assert_eq!(rt_dst.counters().commit_abandoned, 1);
        rt_src.tick_top(&mut src, 14); // 源收 abort(EntityGone)
        assert_eq!(rt_src.counters().commit_abandoned, 1, "按作废处理");
        assert_eq!(rt_src.counters().commit_lost, 0, "不是双死态");
    }

    /// **§2.7 冻结期下线（源侧）**：源 prepared-ok 已释放实体但七表 detach 失败（会话随断线
    /// 消失）⇒ 宿主调 `abort_after_release` ⇒ 目标区收到 abort 自删暂存，不留幽灵实体。
    ///
    /// 红检：删掉 `abort_after_release` 的 `send_abort_reason(..., EntityGone)` ⇒ abort 邮箱空、断言红。
    #[test]
    fn detach_failure_after_release_aborts_target_and_clears_pending() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, boxes) = rig();
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11);
        rt_src.tick_top(&mut src, 12); // 释放 + commit
                                       // 模拟 detach 失败（宿主路径）⇒ 立即 abort。
        rt_src.abort_after_release(id);
        assert_eq!(rt_src.counters().commit_abandoned, 1);
        let aborts = boxes[1].lock().unwrap().aborts.len();
        assert_eq!(aborts, 1, "目标区收到 abort");
        // 目标读 abort ⇒ 自删暂存实体；后续 commit（若在途）按「无暂存」幂等重 abort。
        rt_dst.tick_top(&mut dst, 13);
        assert!(dst.entities.get(id).is_none(), "暂存实体自删（无幽灵）");
        assert!(dst.sessions.map_changes().is_empty());
        assert_eq!(rt_dst.counters().provisional_aborted, 1);
    }

    /// **§2.7 竞态**：commit 已转正后「源区作废」（源已释放 + detach 失败）才到达 ⇒ 目标区
    /// 必须回收实体（玩家已离线），不留无会话幽灵；只对 `EntityGone` 生效（租约类迟到 abort
    /// 不得抹掉合法已提交轮次）。
    #[test]
    fn late_entity_gone_abort_after_commit_reclaims_target_entity() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11);
        rt_src.tick_top(&mut src, 12); // 源释放 + commit
        rt_dst.tick_top(&mut dst, 13); // 目标先转正（commit 已处理）
        assert!(dst.entities.get(id).is_some(), "前提：已转正");
        // 源区随后发现 detach 失败（源还持 pending + prepared）⇒ abort(EntityGone)。
        rt_src.abort_after_release(id);
        rt_dst.tick_top(&mut dst, 15);
        assert!(
            dst.entities.get(id).is_none(),
            "转正后作废必须回收实体（无幽灵）"
        );
        assert_eq!(rt_dst.counters().commit_abandoned, 1);
    }

    /// **F7（84 review c8a97344）**：commit 的 EntityGone 支必须把该轮记入 `last_commit`——
    /// 源区在读到 abort **之前**会按 `after_phase2` 重发 commit（commit_sends < RETRY）；
    /// 重发到达目标区时应按「已提交 ⇒ 幂等重 ack」静默吸收，**不得**误报 `commit_lost`。
    ///
    /// 红检：删掉 EntityGone 支的 `last_commit.insert` ⇒ 重发落「无暂存且未提交」支 ⇒
    /// `commit_lost` 计数 +1 ⇒ 本用例红。
    #[test]
    fn commit_retransmit_after_entity_gone_is_absorbed_not_commit_lost() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11); // 暂存
        rt_src.tick_top(&mut src, 12); // 源释放 + 首次 commit
                                       // 冻结期下线：目标实体被 release ⇒ 首条 commit 走 EntityGone 支。
        assert!(dst.release_entity(id));
        rt_dst.tick_top(&mut dst, 13);
        assert_eq!(rt_dst.counters().commit_abandoned, 1);
        // 源区**尚未读到 abort**（不调 rt_src.tick_top）⇒ 同一 pending 按重试重发 commit。
        rt_src.after_phase2(&mut src, 14);
        let lost_before = rt_dst.counters().commit_lost;
        rt_dst.tick_top(&mut dst, 15); // 重发 commit 到达
        assert_eq!(
            rt_dst.counters().commit_lost,
            lost_before,
            "迟到 commit 重发必须被 last_commit 幂等吸收，不得误报 commit_lost"
        );
        assert_eq!(rt_dst.counters().commit_abandoned, 1, "作废计数不重复累加");
    }

    /// **§7 O2 的 AOI 面牙**：暂存态实体 `invisible=true` ⇒ **不得进入**观察者 AOI 可见集；
    /// commit 转正后才出现（否则客户端在 commit 前就看到「新图里的自己/别人」）。
    ///
    /// 红检：删掉 `accept_offer` 的 `e.flags.invisible = true` ⇒ 可见集断言红（与三段的
    /// `invisible` 旗标断言互为两面：旗标面 + AOI 消费面）。
    #[test]
    fn provisional_entity_is_hidden_from_aoi_until_commit() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        dst.open_session("viewer");
        let viewer = dst
            .enter_map("viewer", player("viewer", 6, 6), 2)
            .expect("viewer 进图 2");
        let intent = intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11); // 暂存
        let _ = dst.search_view_range_now(viewer);
        let visible: Vec<i32> = mir2_world_bevy::aoi::visible_snapshot(&dst.entities, viewer)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert!(
            !visible.contains(&id),
            "暂存态不得进入 AOI 可见集（invisible 的消费面）"
        );
        rt_src.tick_top(&mut src, 12);
        rt_dst.tick_top(&mut dst, 13); // commit 转正
        let _ = dst.search_view_range_now(viewer);
        let visible: Vec<i32> = mir2_world_bevy::aoi::visible_snapshot(&dst.entities, viewer)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert!(visible.contains(&id), "commit 后进入 AOI 可见集");
    }

    // ---- 卡 `openmir2-map-handoff-failure-arm-injection`：测试注入（默认关）----

    /// 注入取值只认字面 `route`（除首尾白空格外的任何差异都按关处理——不猜）。
    #[test]
    fn test_fail_route_value_accepts_literal_route_only() {
        assert!(test_fail_route_from_value("route"));
        assert!(test_fail_route_from_value(" route "));
        assert!(!test_fail_route_from_value(""));
        assert!(!test_fail_route_from_value("1"));
        assert!(!test_fail_route_from_value("ROUTE"));
        assert!(!test_fail_route_from_value("route,commit"));
    }

    /// 注入 `route` ⇒ 目标区在 offer 之后、prepared 之前强制 RouteMismatch：
    /// 不插入暂存、不出换图事件；源区 commit 前回滚到走前格、解冻，产生失败终端回执（28）。
    #[test]
    fn injection_route_fails_before_prepared_and_rolls_source_back() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        rt_dst.test_fail_route = true;
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        let (fx, fy) = (intent.from_x, intent.from_y);
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        assert_eq!(rt_src.counters().offered, 1);
        // 目标区：注入 ⇒ nack（RouteMismatch），不暂存、不出帧、不发 MapChange。
        rt_dst.tick_top(&mut dst, 11);
        assert!(dst.entities.get(id).is_none(), "注入失败臂不得暂存插入");
        assert!(dst.sessions.map_changes().is_empty(), "失败臂不得出换图簇");
        assert_eq!(rt_dst.counters().refused, 1, "目标区记 nack 1 次");
        assert_eq!(rt_dst.counters().prepared, 0, "prepared(暂存接管) 必须为 0");
        // 源区：收 prepared(!ok) ⇒ commit 前回滚 + 解冻 + 失败回执（28 由宿主发）。
        let released = rt_src.tick_top(&mut src, 12);
        assert!(released.is_empty(), "失败臂不得释放/提交");
        let (ex, ey) = {
            let e = src.entities.get(id).expect("源实体仍在");
            (e.x, e.y)
        };
        assert_eq!((ex, ey), (fx, fy), "回滚到走前格");
        assert!(
            !src.entities.get_mut(id).unwrap().flags.map_handoff_pending,
            "解冻"
        );
        assert_eq!(rt_src.counters().refused, 1);
        assert_eq!(rt_src.counters().committed_source, 0);
        let acks = rt_src.take_term_acks();
        assert_eq!(acks.len(), 1);
        assert_eq!(acks[0].actor_id, id);
        assert!(!acks[0].ok, "走位触发失败 ⇒ 宿主回 28（不是 +GD）");
    }

    /// 默认关（`test_fail_route=false`）⇒ 成功三段提交照旧（注入分支不可达）。
    #[test]
    fn injection_off_keeps_success_path() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        assert!(!rt_dst.test_fail_route, "默认关");
        let intent = move_intent_for(&src);
        let id = intent.actor_id;
        src.sessions.note_map_handoff_intent(intent);
        src.entities.get_mut(id).unwrap().flags.map_handoff_pending = true;
        rt_src.after_phase2(&mut src, 10);
        rt_dst.tick_top(&mut dst, 11);
        assert!(dst.entities.get(id).is_some(), "默认关仍暂存接管");
        let released = rt_src.tick_top(&mut src, 12);
        assert_eq!(released.len(), 1, "默认关仍释放并提交");
    }
}
