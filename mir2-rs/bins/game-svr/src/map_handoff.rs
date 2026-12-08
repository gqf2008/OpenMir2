//! **P2-5b：跨片/跨区换图 handoff 的三段提交运行时（协议骨架 + zone/shard 传输）**。
//!
//! 设计件：`docs/map-handoff-p2-5-design-20261208.md`（head `c6335fed2`）。与既有边界 handoff
//! （[`crate::handoff`]，两阶段、源从不放手）**不同**：换图簇（633/634/766/54/11029/801/807）
//! 是客户端**不可逆**的地图状态帧 ⇒ 目标区只能在源区已释放后（commit）出簇。
//!
//! 协议（成功路径；编号对应设计件 §2.2）：
//!
//! - **T0（源）**：world 产生 [`mir2_world_bevy::MapHandoffIntent`]（开关 `MIR2_MAP_HANDOFF=1`）；
//!   本模块在 `after_phase2` 把它变成 `offer{from, epoch, chr, spec, trigger}` 投给目标节点。
//! - **T+1（目标）**：`tick_top` 排 offer ⇒ 归属复核 ⇒ **registry 就绪门**（缺 registry ⇒
//!   **nack**，绝不出降级簇）⇒ `World::handoff_accept` **暂存**插入（`invisible=true`，
//!   **不进 AOI、不出任何帧**）⇒ 回 `prepared{ok}`。
//! - **T+2（源）**：`tick_top` 排 prepared：`ok` ⇒ 捕获组关系（A38）→ `World::release_entity`
//!   （离场帧走既有 departures）→ 把 [`ReleasedMapHandoff`] 交给宿主做 A35-b 七表 detach →
//!   发 `commit{epoch}`；`!ok`/超时 ⇒ 解冻、走位按失败处理（无帧）。
//! - **T+2/T+3（目标）**：`tick_top` 排 commit ⇒ provisional 转正（恢复可见性）⇒
//!   **只有这里**补记一条 `MapChange`（宿主下行段用既有 `sessionwire::map_change_frames`
//!   出完整簇）⇒ 回 `commit_ack`。
//!
//! 失败/幂等（设计件 §2.5）：prepared 丢失 = 源区超时回滚；重复 offer = 按
//! `(源, id, epoch)` 去重后**重 ack**；commit 丢失 = 源区重发 ≤ [`MAP_HANDOFF_COMMIT_RETRY`]
//! 次；目标 provisional 租约 [`MAP_HANDOFF_PROVISIONAL_TTL`] 到期 ⇒ 自删并回 `abort`；若源区
//! **已释放**却收到 abort / 重发耗尽 ⇒ `commit_lost`（**双死态报警**，需人工介入）。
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
    pub provisional_expired: u64,
    pub dup_dropped: u64,
    pub map_change_routed: u64,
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
}

#[derive(Debug)]
struct Provisional {
    epoch: u64,
    accepted_tick: u64,
    was_invisible: bool,
    spec: MirrorSpec,
    space_move_show: Option<bool>,
}

/// 每节点一个的 map handoff 运行时（节点线程内持有，无锁竞争）。
pub(crate) struct MapHandoffRuntime {
    node: u8,
    layout: MapHandoffLayout,
    boxes: Vec<MapHandoffMailbox>,
    /// 目标区出完整换图簇所需的注册表（缺 ⇒ nack，见 [`Self::cluster_ready`]）。
    registry: Option<mir2_envir::MapRegistry>,
    /// **测试专用**：显式声明「这些图出簇就绪」，绕开真地图文件（见 `set_test_cluster_ready`）。
    #[cfg(test)]
    test_cluster_maps: Option<Vec<usize>>,
    pending: HashMap<i32, SourcePending>,
    provisional: HashMap<(u8, i32), Provisional>,
    /// `(源, id) → (最大已处理 epoch, 最近处理 tick)`（offer 去重；TTL 回收）。
    last_epoch: HashMap<(u8, i32), (u64, u64)>,
    /// `(源, id) → (已提交 epoch, 最近 tick)`（commit 幂等重 ack；TTL 回收）。
    last_commit: HashMap<(u8, i32), (u64, u64)>,
    counters: MapHandoffCounters,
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
            #[cfg(test)]
            test_cluster_maps: None,
            pending: HashMap::new(),
            provisional: HashMap::new(),
            last_epoch: HashMap::new(),
            last_commit: HashMap::new(),
            counters: MapHandoffCounters::default(),
        }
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
        self.push(to, |m| {
            m.aborts.push(MapHandoffAbort {
                to,
                from: self.node,
                id,
                epoch,
                reason: MapHandoffAbortReason::LeaseExpired,
            });
        });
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
                self.pending.remove(&ack.id);
                self.release_flag(world, ack.id);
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
                continue;
            };
            if p.epoch != abort.epoch {
                continue;
            }
            let released_already = p.prepared;
            self.pending.remove(&abort.id);
            if released_already {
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
                self.release_flag(world, abort.id);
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
                self.provisional.remove(&key);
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
        let (ok, nack) = if self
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
        let expired: Vec<i32> = self
            .pending
            .iter()
            .filter(|(_, p)| {
                !p.prepared && tick.saturating_sub(p.first_tick) > MAP_HANDOFF_TIMEOUT_TICKS
            })
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            self.pending.remove(&id);
            self.release_flag(world, id);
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
        let Some(target) = self.layout.owner_of(intent.to_map, intent.x, intent.y) else {
            self.release_flag(world, intent.actor_id);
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
            self.release_flag(world, intent.actor_id);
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
            self.release_flag(world, intent.actor_id);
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
            });
        });
        self.counters.map_change_routed += 1;
        true
    }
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
        }
    }

    #[test]
    fn three_phase_commit_only_emits_map_change_on_commit() {
        let (mut src, mut dst, mut rt_src, mut rt_dst, _boxes) = rig();
        let intent = intent_for(&src);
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
        assert_eq!(rt_src.counters().map_change_routed, 1);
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
}
