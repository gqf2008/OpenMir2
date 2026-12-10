//! **MG-12 阶段 2**：oracle `MsgQueue` 全模型骨架（统一队列：即时 + 延迟同队）。
//!
//! 模型（refmsg-queue-model 设计稿 §6.0 / E3 裁定 2026-11-29）：每收件人一条队列装
//! **全部 RM**——即时项 `prio = (byte)wIdent`（`BaseObject.Message.cs:80`）、延迟项
//! `prio = Lowest(255)`（`:204/:222/:243`）同队；堆即 .NET 四叉（复用
//! [`crate::msgqueue::NetPriorityQueue`]）；泵 = `GetMessage` 语义（B17 已复刻的
//! 轮换形态，[`RecipientMsgQueue::pump_due`]）。
//!
//! **判别意义**：即时项**占队列位**（堆历史）——MG-48 的"堆历史差一段"假设的判别条件；
//! 154 个同批真反转（bigcloak 卡 §6 普查 v2）的根源就是 ident 优先级序。
//!
//! **判别与模型演进**：S3 判死点实验（2026-11-29）证死"平铺同批混排优先级序"面
//! （fireboom target `[17,53,638,31,656]` ≠ golden `[17,638,53,31,656]`），裁定
//! **分段泵排**（opc-66：金标不动）——入队带段标签（[`REFMSG_SEG_CAST`]/
//! [`REFMSG_SEG_STRUCK`]），泵按**段间生产序 × 段内优先级**出队：oracle 的跨周期
//! Run 排水（生产段结构）也是行为的一部分，"分段×段内优先级"是比原假设更强的
//! oracle 对齐（假设升级，非证死收场）。
//!
//! **S2 接通（2026-11-29）**：首组站点 = game-svr `finish_spell_tail_with`（共享法术尾
//! 638 广播 + 即时 640 回退）——队列路经 [`RefMsgQueues`] 入队、同位泵排出帧；
//! env `MIR2_REFMSG_DIRECT=1` 走旧直发（恒等牙面）。延迟 RM（延迟 640 等）仍在
//! `slave::SelfDelayQueue`（真机泵 `deliver_self_delay_msgs_impl` 原样保留），S4 并队。
//!
//! **队列项双形态**（oracle `SendMessage` 的两种消费面）：[`RefMsgItem::ReadyFrame`]
//! = 已构建下行帧（宿主 `smframe::*` 出的字节，交付=原样下发——oracle 即时面在
//! `GetMessage` 后走 RM 处理器出帧，宿主在入队前已把 RM→SM 落成字节，帧面恒等）；
//! [`RefMsgItem::Params`] = RM 参数面（oracle `SendSelfDelayMsg`：到点后走 RM 处理器）。

use crate::msgqueue::NetPriorityQueue;
use crate::slave::{SelfDelayMsg, MESSAGE_PRIORITY_LOWEST};

/// 统一队列项（oracle `SendMessage` 的两种消费面，堆语义同形）。
#[derive(Debug, Clone)]
pub enum RefMsgItem {
    /// **RM 参数面**（`SendSelfDelayMsg` / S1 即时参数面）：到点后由 RM 处理器出帧。
    Params(SelfDelayMsg),
    /// **已构建下行帧**（S2 即时广播面）：`body` = SM 字节（宿主 `smframe::*` 产物），
    /// `rm_ident` = 产生该帧的 RM 消息号（诊断/牙面），`priority` = **实际入队堆键**
    /// （即时面 = `(byte)rm_ident`；即时 640 回退面 = `Lowest(255)`——显式优先级必须
    /// 随项存储，出队发射时不得回退成 `(byte)rm_ident` 派生值，否则 buf 堆序被改），
    /// `deliver_at_ms` = 入队时刻（即时面恒到期），`segment` = **生产段标签**
    /// （S3 裁定 2026-11-29：泵按段间生产序 × 段内优先级序出队——oracle 的跨周期
    /// Run 排水结构是行为的一部分，见模块头）。
    ReadyFrame {
        rm_ident: u16,
        priority: u8,
        body: Vec<u8>,
        deliver_at_ms: i64,
        segment: u8,
    },
    /// **占位项**（S4/MG-48）：oracle 自守卫消息的队列实体——`RM_SPELL` 的
    /// `SendMessage` **入队**施法者自己（`SendRefMsg` 无出队侧守卫；golden caster Rm
    /// 首条 = 10008@24），但其处理器 `ActorId != ActorId` ⇒ 自己**零帧**。占堆位、
    /// 出队即弃——MG-48 交付序判别的堆历史组成（缺它 ⇒ 等键 DM 轮换序与 golden
    /// 相反，实测 31 hp 序 95→80 vs golden 85→80）。
    Occupant {
        rm_ident: u16,
        deliver_at_ms: i64,
        segment: u8,
    },
}

/// **生产段标签**（S3 裁定 2026-11-29，"队列模型修正为分段泵排"）：泵按段间生产序
/// 排空、段内按 `(byte)rm_ident` 优先级出队。段 = oracle 的处理相位（生产段结构
/// 也是 oracle 行为的一部分——比原"平铺同批混排"假设更强的对齐）。
///
/// - [`REFMSG_SEG_CAST`]：施法主段（效果体 + 共享尾 638 + gauge 1103）；
/// - [`REFMSG_SEG_STRUCK`]：`RM_MAGSTRUCK` 交付段（53/31/怪 656——oracle 的 `Operate`
///   在**后续趟**处理，晚于尾段）。
///
/// S4（MG-48 判别）并延迟 RM 时按交付相位继续扩段号。
pub const REFMSG_SEG_CAST: u8 = 0;
pub const REFMSG_SEG_STRUCK: u8 = 1;
/// **交付相位段**（S6 段二 2a）：b3 状态族（657/1100/640/656）等延迟 RM 交付相的
/// 就绪帧——与 struck 段同为交付相，但产生源不同（受击结算 vs 延迟状态到期）。
/// 段间序只在**同一泵调用混段**时承重（首组面/臂尾面），本段目前独泵调用、值面
/// 预留（S6 后续段混泵时按生产序续排）。
pub const REFMSG_SEG_DELIVERY: u8 = 2;

impl RefMsgItem {
    /// 到点时刻（泵的到期判据，oracle `DeliveryTime`）。
    #[must_use]
    pub fn deliver_at_ms(&self) -> i64 {
        match self {
            RefMsgItem::Params(m) => m.deliver_at_ms,
            RefMsgItem::ReadyFrame { deliver_at_ms, .. } => *deliver_at_ms,
            RefMsgItem::Occupant { deliver_at_ms, .. } => *deliver_at_ms,
        }
    }

    /// 优先级（oracle 队键：`Params` = 项内记录；`ReadyFrame`/`Occupant` =
    /// `(byte)rm_ident` 实际入队堆键）。
    #[must_use]
    pub fn priority(&self) -> u8 {
        match self {
            RefMsgItem::Params(m) => m.priority,
            RefMsgItem::ReadyFrame { priority, .. } => *priority,
            RefMsgItem::Occupant { rm_ident, .. } => (*rm_ident & 0xFF) as u8,
        }
    }

    /// 消息号（诊断/牙面：`Params` = `wIdent`；`ReadyFrame`/`Occupant` = `rm_ident`）。
    #[must_use]
    pub fn ident(&self) -> u16 {
        match self {
            RefMsgItem::Params(m) => m.ident,
            RefMsgItem::ReadyFrame { rm_ident, .. } => *rm_ident,
            RefMsgItem::Occupant { rm_ident, .. } => *rm_ident,
        }
    }

    /// 生产段标签（S3 分段泵排：段间生产序 = 主序；`Params` 延迟面 S4 并队时定）。
    #[must_use]
    pub fn segment(&self) -> u8 {
        match self {
            RefMsgItem::Params(_) => REFMSG_SEG_CAST,
            RefMsgItem::ReadyFrame { segment, .. } => *segment,
            RefMsgItem::Occupant { segment, .. } => *segment,
        }
    }
}

/// 每收件人的统一 `MsgQueue`（oracle `ActorEntity.MsgQueue` 的全模型形态）。
///
/// **S4（MG-48 判别面）**：延迟项（`Params`）与就绪帧同队堆叠——即时项占队列位
/// （堆历史），泵的 `GetMessage` 轮换在混合堆上改变等键延迟项的出队序/交付拍
/// （oracle 的"堆历史差一段"假设判别条件）。`delayed_count`/`ready_count` 随项维护
/// （堆无遍历 API；旋转的出队+重入队对计数净零）。
pub struct RecipientMsgQueue {
    actor_id: i32,
    q: NetPriorityQueue<RefMsgItem>,
    delayed_count: usize,
    ready_count: usize,
}

impl RecipientMsgQueue {
    #[must_use]
    pub fn new(actor_id: i32) -> Self {
        Self {
            actor_id,
            q: NetPriorityQueue::new(),
            delayed_count: 0,
            ready_count: 0,
        }
    }

    /// 收件人 id（诊断/牙面）。
    #[must_use]
    #[allow(dead_code)] // 诊断面：S4 并队（延迟 RM 判别）时消费
    pub fn actor_id(&self) -> i32 {
        self.actor_id
    }

    /// **即时 RM 入队**（oracle `SendMsg` 尾部统一入队，`BaseObject.Message.cs:80/:181`）：
    /// `prio = (byte)wIdent`、`deliver_at_ms = now`（立即可泵）。即时项**占队列位**
    /// （堆历史）——这是与旧自延迟队列（只装延迟项）的本质差。
    pub fn enqueue_immediate(&mut self, mut msg: SelfDelayMsg, now: i64) {
        msg.deliver_at_ms = now;
        let prio = (msg.ident & 0xFF) as u8;
        msg.priority = prio;
        self.delayed_count += 1;
        self.q.enqueue(RefMsgItem::Params(msg), prio);
    }

    /// **延迟 RM 入队**（oracle `SendSelfDelayMsg`，`BaseObject.Message.cs:188`）：
    /// `prio = Lowest(255)`、`deliver_at_ms = now + delay_ms`。
    pub fn enqueue_delayed(&mut self, mut msg: SelfDelayMsg, now: i64, delay_ms: i64) {
        msg.deliver_at_ms = now + delay_ms;
        let prio = MESSAGE_PRIORITY_LOWEST;
        msg.priority = prio;
        self.delayed_count += 1;
        self.q.enqueue(RefMsgItem::Params(msg), prio);
    }

    /// 队内延迟项（`Params`）计数（S4：`delayed_actor_ids` 过滤 + MG-48 面诊断）。
    #[must_use]
    pub fn delayed_count(&self) -> usize {
        self.delayed_count
    }

    /// 队内就绪帧（`ReadyFrame`）计数（S4：`ready_residue` 的施法段排空断言口径）。
    #[must_use]
    pub fn ready_count(&self) -> usize {
        self.ready_count
    }

    /// 队内延迟项只读快照（诊断/单测面；遍历序无堆语义承诺）。
    #[must_use]
    pub fn delayed_msgs(&self) -> Vec<&SelfDelayMsg> {
        self.q
            .iter()
            .filter_map(|item| match item {
                RefMsgItem::Params(m) => Some(m),
                RefMsgItem::ReadyFrame { .. } | RefMsgItem::Occupant { .. } => None,
            })
            .collect()
    }

    /// **UpdateDelayMsg 等价**（oracle `BaseObject.Message.cs:257-278`）：删队首连续
    /// 同键（`ident + n_param1`）的延迟项后返回删除数——升级支 640 的先删再投。
    /// 堆根为 `ReadyFrame` 或不匹配 ⇒ 停（oracle TryPeek 首项不匹配即出循环同形）。
    pub fn remove_head_matching_delayed(&mut self, ident: u16, n_param1: i32) -> usize {
        let mut removed = 0usize;
        loop {
            let matches = matches!(
                self.q.peek(),
                Some(RefMsgItem::Params(m)) if m.ident == ident && m.n_param1 == n_param1,
            );
            if !matches {
                break;
            }
            self.q.dequeue().expect("peek 成功 ⇒ 队非空");
            self.delayed_count -= 1;
            removed += 1;
        }
        removed
    }

    /// **即时下行帧入队**（S2 首组面）：`body` = 已构建 SM 字节，优先级 =
    /// `(byte)rm_ident`（oracle `SendMsg` 尾的 `(byte)wIdent`），`deliver_at_ms = now`
    /// （即时面恒到期）。帧面与直发逐字节同（同一 `smframe::*` 产物），只改**承载**
    /// （直发 → 队列）。
    pub fn enqueue_ready_frame(&mut self, rm_ident: u16, body: Vec<u8>, now: i64) {
        let prio = (rm_ident & 0xFF) as u8;
        self.enqueue_ready_frame_as(rm_ident, prio, body, now);
    }

    /// [`Self::enqueue_ready_frame`] 的**显式优先级**版：即时 640 回退面用——
    /// oracle 该消息走 `SendSelfDelayMsg`（`Lowest = 255`，见 game-svr
    /// `finish_spell_tail_with` 的既有 buf 注释），不是 `(byte)RM_MAGIC_LVEXP = 139`。
    /// 段 = [`REFMSG_SEG_CAST`]（施法主段；S2 首组面全部在此段）。
    pub fn enqueue_ready_frame_as(&mut self, rm_ident: u16, priority: u8, body: Vec<u8>, now: i64) {
        self.enqueue_ready_frame_seg(rm_ident, priority, body, now, REFMSG_SEG_CAST);
    }

    /// [`Self::enqueue_ready_frame_as`] 的**显式段**版（S3 分段泵排）：AoE 臂的
    /// struck 面（53/31/怪 656）用 [`REFMSG_SEG_STRUCK`]——oracle 的 `Operate`
    /// 在后续趟处理，晚于尾段（金标两段时序的队列模型表达）。
    pub fn enqueue_ready_frame_seg(
        &mut self,
        rm_ident: u16,
        priority: u8,
        body: Vec<u8>,
        now: i64,
        segment: u8,
    ) {
        self.ready_count += 1;
        self.q.enqueue(
            RefMsgItem::ReadyFrame {
                rm_ident,
                priority,
                body,
                deliver_at_ms: now,
                segment,
            },
            priority,
        );
    }

    /// **占位项入队**（S4/MG-48）：自守卫消息（RM_SPELL 对施法者自己）的队列实体——
    /// 占堆位、出队零发射（见 [`RefMsgItem::Occupant`]）。
    pub fn enqueue_occupant_seg(&mut self, rm_ident: u16, now: i64, segment: u8) {
        self.ready_count += 1;
        let prio = (rm_ident & 0xFF) as u8;
        self.q.enqueue(
            RefMsgItem::Occupant {
                rm_ident,
                deliver_at_ms: now,
                segment,
            },
            prio,
        );
    }

    /// 队根（未弹出）。诊断/断言用。
    #[must_use]
    #[allow(dead_code)] // 诊断面：S4 并队判别时消费
    pub fn peek(&self) -> Option<&RefMsgItem> {
        self.q.peek()
    }

    #[must_use]
    #[allow(dead_code)] // 诊断面：S4 并队判别时消费
    pub fn len(&self) -> usize {
        self.q.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.q.is_empty()
    }

    /// **GetMessage 语义泵**（oracle `PlayObject.Message.cs:334-378`，B17 已复刻）：
    /// 逐条出队到期项（`deliver_at_ms <= now`）按堆序返回；**队根未到期时**：
    /// - `rotate_on_not_due = true`（真机泵，B17）：出队 + `Lowest` 重入队 + **停**
    ///   （oracle `return false`；堆布局因此改变——下次泵先投其它已到点项）；
    /// - `false`（装置泵，对齐 C# 装置 `DrainRaw` 全量出队口径）：**peek-and-stop**，
    ///   队根原地保持（无轮换——金标无轮换 artifact）。
    ///
    /// 停止条件 = 队根未到期（oracle `return false` 同形）；**已到期项连续出队**
    /// （min-堆序 ⇒ 同批优先级非递减，同优先级按四叉堆序）。
    ///
    /// 轮换的 `Lowest` 重键只对 `Params` 生效（oracle `:344/:369` 的重键对象是延迟消息）；
    /// `ReadyFrame` 即时面恒到期（`deliver_at_ms = 入队 now`），轮换支对它不可达，
    /// 防御性地按原优先级重入队（不重键——重键会破坏帧的出队序语义）。
    pub fn pump_due(&mut self, now: i64, rotate_on_not_due: bool) -> Vec<RefMsgItem> {
        let mut out = Vec::new();
        while let Some(head) = self.q.peek() {
            if head.deliver_at_ms() > now {
                if rotate_on_not_due {
                    // oracle：出队 + `Lowest` 重入队（堆布局改变）+ 停。
                    let mut item = self.q.dequeue().expect("peek 成功 ⇒ 队非空");
                    let prio = match &mut item {
                        RefMsgItem::Params(m) => {
                            m.priority = MESSAGE_PRIORITY_LOWEST;
                            MESSAGE_PRIORITY_LOWEST
                        }
                        // ReadyFrame 恒到期：不可达防御支，按原优先级重入队。
                        rf => rf.priority(),
                    };
                    self.q.enqueue(item, prio);
                }
                break;
            }
            if let Some(item) = self.q.dequeue() {
                match &item {
                    RefMsgItem::Params(_) => self.delayed_count -= 1,
                    RefMsgItem::ReadyFrame { .. } | RefMsgItem::Occupant { .. } => {
                        self.ready_count -= 1
                    }
                }
                out.push(item);
            }
        }
        out
    }
}

/// **每收件人统一队列的注册表**（`SimState` 持有；key = 收件人 actor id）。
///
/// 泵排按**调用方给定的收件人序**逐队出队——S2 首组传直发路的 `targets` 升序
/// （含施法者），跨收件人发射序与旧直发逐字节同（oracle 每人一条队列，
/// 跨收件人序本就只在同批发射序上有观测面，直发路的序即 targets 升序）。
#[derive(Default)]
pub struct RefMsgQueues {
    queues: std::collections::HashMap<i32, RecipientMsgQueue>,
    /// 首次入队序（任一形态；延迟泵排按 oracle `actor_ids()` 同口径 = 首次入队序）。
    /// `retain` 清理时同步收缩（活延迟项的 actor 必在）。
    order: Vec<i32>,
}

impl RefMsgQueues {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 即时下行帧入队（`prio = (byte)rm_ident`、`deliver_at = now`）。
    pub fn enqueue_ready_frame(&mut self, actor_id: i32, rm_ident: u16, body: Vec<u8>, now: i64) {
        let prio = (rm_ident & 0xFF) as u8;
        self.enqueue_ready_frame_as(actor_id, rm_ident, prio, body, now);
    }

    /// [`Self::enqueue_ready_frame`] 的显式优先级版（即时 640 回退面 = `Lowest(255)`）。
    pub fn enqueue_ready_frame_as(
        &mut self,
        actor_id: i32,
        rm_ident: u16,
        priority: u8,
        body: Vec<u8>,
        now: i64,
    ) {
        self.enqueue_ready_frame_seg(actor_id, rm_ident, priority, body, now, REFMSG_SEG_CAST);
    }

    /// [`Self::enqueue_ready_frame_as`] 的显式段版（S3 分段泵排；struck 面 = [`REFMSG_SEG_STRUCK`]）。
    pub fn enqueue_ready_frame_seg(
        &mut self,
        actor_id: i32,
        rm_ident: u16,
        priority: u8,
        body: Vec<u8>,
        now: i64,
        segment: u8,
    ) {
        self.touch(actor_id);
        self.queues
            .entry(actor_id)
            .or_insert_with(|| RecipientMsgQueue::new(actor_id))
            .enqueue_ready_frame_seg(rm_ident, priority, body, now, segment);
    }

    /// **占位项入队**（S4/MG-48；自守卫消息对发送者自己）。
    pub fn enqueue_occupant_seg(&mut self, actor_id: i32, rm_ident: u16, now: i64, segment: u8) {
        self.touch(actor_id);
        self.queues
            .entry(actor_id)
            .or_insert_with(|| RecipientMsgQueue::new(actor_id))
            .enqueue_occupant_seg(rm_ident, now, segment);
    }

    /// **延迟 RM 入队**（S4/MG-48 判别面）：`Params` 项 = `Lowest(255)`、
    /// `deliver_at = now + delay`——与 `send_self_delay_msg_full_impl` 同形
    /// （`enqueue_seq`/`msg_order` 由调用方（World helper）分配，ghost 门同源）。
    pub fn enqueue_delayed(&mut self, actor_id: i32, msg: SelfDelayMsg, now: i64, delay_ms: i64) {
        self.touch(actor_id);
        self.queues
            .entry(actor_id)
            .or_insert_with(|| RecipientMsgQueue::new(actor_id))
            .enqueue_delayed(msg, now, delay_ms);
    }

    /// **UpdateDelayMsg 等价**（升级支 640 先删再投）：删该收件人队首连续同键延迟项。
    pub fn remove_head_matching_delayed(
        &mut self,
        actor_id: i32,
        ident: u16,
        n_param1: i32,
    ) -> usize {
        self.queues
            .get_mut(&actor_id)
            .map_or(0, |q| q.remove_head_matching_delayed(ident, n_param1))
    }

    /// 统一队列延迟项只读快照（诊断/单测面；按首次入队序聚合各收件人）。
    #[must_use]
    pub fn delayed_msgs_snapshot(&self, ident: u16) -> Vec<&SelfDelayMsg> {
        let mut out = Vec::new();
        for actor in &self.order {
            if let Some(q) = self.queues.get(actor) {
                out.extend(q.delayed_msgs().into_iter().filter(|m| m.ident == ident));
            }
        }
        out
    }

    fn touch(&mut self, actor_id: i32) {
        if !self.order.contains(&actor_id) {
            self.order.push(actor_id);
        }
    }

    /// 持有延迟项的 actor id（**首次入队序** = oracle `MsgQueue.actor_ids()` 同口径；
    /// 延迟泵排的跨 actor 次序来源——RNG 抽序敏感性同 S3 教训）。
    #[must_use]
    pub fn delayed_actor_ids(&self) -> Vec<i32> {
        self.order
            .iter()
            .copied()
            .filter(|a| self.queues.get(a).is_some_and(|q| q.delayed_count() > 0))
            .collect()
    }

    /// **延迟泵排**（S4/MG-48：生产调用点 = 驱动/宿主的每步交付段）：单收件人
    /// `pump_due(now, rotate)`——真机泵 `rotate=true`（GetMessage 语义，等键轮换）/
    /// 装置泵 `false`（peek-and-stop，bigcloak 口径）。返回到期的 `Params` 载荷
    /// （`SelfDelayMsg`）——交付效果由 World 层按 ident 分派
    /// （`deliver_delay_magic_impl`/`deliver_poison_impl`/640 直通）。
    ///
    /// 出现到期 `ReadyFrame` = 施法段泵漏排（排空不变式破坏）——debug 断言咬住。
    pub fn pump_delayed_params(
        &mut self,
        actor_id: i32,
        now: i64,
        rotate_on_not_due: bool,
    ) -> Vec<SelfDelayMsg> {
        let Some(q) = self.queues.get_mut(&actor_id) else {
            return Vec::new();
        };
        let items = q.pump_due(now, rotate_on_not_due);
        let mut out = Vec::new();
        for item in items {
            match item {
                RefMsgItem::Params(m) => out.push(m),
                RefMsgItem::ReadyFrame { .. } | RefMsgItem::Occupant { .. } => {
                    debug_assert!(
                        false,
                        "延迟泵出到期 ReadyFrame/Occupant——施法段就绪帧未排空（refmsg_queue.rs 不变式）"
                    );
                }
            }
        }
        self.queues.retain(|_, q| !q.is_empty());
        self.order.retain(|a| self.queues.contains_key(a));
        out
    }

    /// **槽位机专用泵**（S4 三面 Sent 时序，2026-11-29 配方）：单收件人
    /// `pump_due(now, rotate)` 的**双形态**版——出队项**原样**返回
    /// （`ReadyFrame`→宿主发射、`Params`→宿主按 ident 分派、`Occupant`→弃），
    /// 不筛形态、不排序（堆序即交付序）。
    ///
    /// 为什么不用 [`Self::pump_delayed_params`]：交付段队列里**合法驻留**就绪帧——
    /// 受击广播（8103/656）入各收件人队列等**自己的下一槽位泵**（caster 先于 target
    /// 泵 ⇒ caster 的 31 天然晚一拍）——"到期 ReadyFrame = 施法段漏排" 的断言在
    /// 交付段不成立。生产调用点 = game-svr 交付循环的 byWho 槽位泵。
    pub fn pump_slot_items(
        &mut self,
        actor_id: i32,
        now: i64,
        rotate_on_not_due: bool,
    ) -> Vec<RefMsgItem> {
        let Some(q) = self.queues.get_mut(&actor_id) else {
            return Vec::new();
        };
        let items = q.pump_due(now, rotate_on_not_due);
        self.queues.retain(|_, q| !q.is_empty());
        self.order.retain(|a| self.queues.contains_key(a));
        items
    }

    /// **施法段就绪帧排空不变式**（S2/S3 面断言口径——延迟项允许驻留等交付，
    /// `is_empty` 在 S4 并队后不再是合法不变式）。
    #[must_use]
    pub fn ready_residue(&self) -> bool {
        self.queues.values().any(|q| q.ready_count() > 0)
    }

    /// **同位泵排**（S2 生产调用点 = game-svr `finish_spell_tail_with` 函数尾）：
    /// 按 `recipients` 给定序逐队 `pump_due`（真机泵语义 `rotate = true`；S2 全即时项
    /// 恒到期，轮换支不可达），收集就绪帧为 `(actor_id, priority, body)` 序列。
    ///
    /// **S3 分段泵排（裁定 2026-11-29）**：每收件人的出队序列按
    /// **段间生产序 × 段内优先级** 重排——全量出队（堆序）后按 `segment` **稳定**排序
    /// （稳定 ⇒ 同段同优先级的 tie 保堆序，.NET 四叉 tie 序不受扰动）。平铺混排面
    /// （无段）已被判死点实验证死（fireboom target `[17,53,638,31,656]` ≠ golden
    /// `[17,638,53,31,656]`）；分段模型 = 「先尾段后 struck 段」两段时序的队列表达
    /// （归因变异实证复现 golden）。
    ///
    /// 排空后回收空队（不变式：首组面每次 finish 尾排空，队列不跨调用驻留——
    /// S4 并队后驻留语义由专用泵接管，本方法届时退役或改形）。
    ///
    /// **`Params` 项不产帧**：S2 统一队列无延迟生产者（延迟 640 等仍在
    /// `slave::SelfDelayQueue`），出现即 S4 接线漏改——debug 断言咬住，release 跳过
    /// （该项已出队，重塞会扰动堆历史；宁可显式少帧被驱动红，不可静默错序）。
    pub fn pump_ready_frames(&mut self, recipients: &[i32], now: i64) -> Vec<(i32, u8, Vec<u8>)> {
        let mut out = Vec::new();
        for &actor in recipients {
            let Some(q) = self.queues.get_mut(&actor) else {
                continue;
            };
            let mut items = q.pump_due(now, true);
            // **段间生产序 × 段内堆序**：稳定排序保同 (segment, priority) 的四叉 tie 序。
            items.sort_by_key(RefMsgItem::segment);
            for item in items {
                match item {
                    RefMsgItem::ReadyFrame { priority, body, .. } => {
                        out.push((actor, priority, body));
                    }
                    // 占位项：占堆位、出队零发射（oracle 自守卫面，见 Occupant 文档）。
                    RefMsgItem::Occupant { .. } => {}
                    RefMsgItem::Params(_) => {
                        debug_assert!(
                            false,
                            "统一队列出现 Params 项——S4 并队前的生产者漏改（refmsg_queue.rs）"
                        );
                    }
                }
            }
        }
        self.queues.retain(|_, q| !q.is_empty());
        out
    }

    /// **b4/b5 struck 面的专用泵**（S6 段一）：逐收件人只出**到期就绪帧**（ReadyFrame/
    /// Occupant）；队根为 `Params`（统一队列延迟 RM 的合法驻留——mabmabe caster 的 DM2
    /// 与受击广播同队共存）**或未到期项即停，不轮换**——rotate 会把延迟项移堆尾、扰动
    /// oracle 等键堆历史（mabmabe caster 的轮换相位被 F50 单测钉死），延迟项的交付归
    /// [`Self::pump_delayed_params`] 的轮换语义所有。
    ///
    /// 与 [`Self::pump_ready_frames`] 的差别：后者假定队列不含延迟项（首组面/臂尾面，
    /// 排空不变式），遇到（到期）Params 即断言；本泵是**共存面**（b4 struck 与延迟项
    /// 同队），停在 Params 上、零扰动返回。
    pub fn pump_ready_frames_stop_at_params(
        &mut self,
        recipients: &[i32],
        now: i64,
    ) -> Vec<(i32, u8, Vec<u8>)> {
        let mut out = Vec::new();
        for &actor in recipients {
            let Some(q) = self.queues.get_mut(&actor) else {
                continue;
            };
            while let Some(head) = q.peek() {
                if head.deliver_at_ms() > now {
                    break;
                }
                match head {
                    // 到期 Params：**不消费**（延迟泵的所有物；即便到期也停——泵的边界
                    // 是"就绪帧发射"，不越界抢单）。
                    RefMsgItem::Params(_) => break,
                    RefMsgItem::ReadyFrame { .. } => {
                        let item = q.q.dequeue().expect("peek 成功 ⇒ 队非空");
                        q.ready_count -= 1;
                        let RefMsgItem::ReadyFrame { body, priority, .. } = item else {
                            unreachable!("peek 判定 ReadyFrame ⇒ 出队同形");
                        };
                        out.push((actor, priority, body));
                    }
                    RefMsgItem::Occupant { .. } => {
                        let _ = q.q.dequeue().expect("peek 成功 ⇒ 队非空");
                        q.ready_count -= 1;
                    }
                }
            }
        }
        self.queues.retain(|_, q| !q.is_empty());
        self.order.retain(|a| self.queues.contains_key(a));
        out
    }

    /// 全注册表空（诊断面；S4 延迟并队后**不再是排空断言口径**——延迟项合法驻留，
    /// 断言改用 [`Self::ready_residue`]）。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queues.values().all(|q| q.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(ident: u16) -> SelfDelayMsg {
        SelfDelayMsg {
            actor_id: 1001,
            ident,
            w_param: 0,
            n_param1: 0,
            n_param2: 0,
            n_param3: 0,
            msg: String::new(),
            actor_ref: 0,
            deliver_at_ms: 0,
            enqueue_seq: 0,
            priority: 0,
        }
    }

    const RM_MAGICFIRE: u16 = 10120; // (byte)136
    const RM_TRANSPARENT: u16 = 8045; // (byte)253? —— 无所谓，入队走 Lowest(255)

    /// **统一序牙（MG-12 阶段 2 的存在意义）**：延迟项（255）**先入队**、即时项（136）
    /// **后入队** ⇒ 泵仍先出即时项（优先级 136 < 255）——即时项占队列位但**不抢先**。
    /// 旧自延迟队列（只装延迟项）+ 直发（调用序）的混用模型复现不了这一序。
    #[test]
    fn immediate_before_delayed_despite_late_enqueue() {
        let mut q = RecipientMsgQueue::new(1001);
        q.enqueue_delayed(msg(RM_TRANSPARENT), 0, 800); // deliver_at=800, prio 255
        q.enqueue_immediate(msg(RM_MAGICFIRE), 0); // deliver_at=0, prio 136
        let got = q.pump_due(0, true);
        let idents: Vec<u16> = got.iter().map(RefMsgItem::ident).collect();
        assert_eq!(
            idents,
            vec![RM_MAGICFIRE],
            "now=0：只应出即时项（136 < 255）；延迟项未到点保留队中"
        );
        assert_eq!(q.len(), 1, "延迟项仍在队");
        let got2 = q.pump_due(800, true);
        let idents2: Vec<u16> = got2.iter().map(RefMsgItem::ident).collect();
        assert_eq!(idents2, vec![RM_TRANSPARENT], "now=800：延迟项到点出队");
    }

    /// **GetMessage 轮换语义牙（B17 同源）**：队根未到期 ⇒ 出队 + `Lowest` 重入队 + 停
    /// （堆布局改变）。两条同 prio 255 的延迟项：第一次泵轮换后，第二次泵的出队序反转
    /// ——这是 MG-48"等键轮换"的机制本体。
    #[test]
    fn not_due_root_rotates_and_stops() {
        let mut q = RecipientMsgQueue::new(1001);
        q.enqueue_delayed(msg(1), 0, 800); // deliver_at=800
        q.enqueue_delayed(msg(2), 0, 800); // deliver_at=800
                                           // now=0：队根（1）未到期 ⇒ 轮换（1 → Lowest 重入队）+ 停；零交付。
        let got = q.pump_due(0, true);
        assert!(got.is_empty(), "未到点零交付");
        // now=800：两项目都到点；轮换后的堆出队序 = [2, 1]（四叉堆序，与 msgqueue 牙同形）。
        let got2 = q.pump_due(800, true);
        let idents: Vec<u16> = got2.iter().map(RefMsgItem::ident).collect();
        assert_eq!(idents, vec![2, 1], "轮换后等键出队序 = 四叉堆序");
    }

    /// **装置泵语义牙（rotate=false）**：队根未到期 ⇒ peek-and-stop **零轮换**——
    /// 再泵时出队序保持原插入序（无堆布局扰动）＝ C# 装置 `DrainRaw` 全量出队口径。
    #[test]
    fn apparatus_pump_does_not_rotate() {
        let mut q = RecipientMsgQueue::new(1001);
        q.enqueue_delayed(msg(1), 0, 800);
        q.enqueue_delayed(msg(2), 0, 800);
        let got = q.pump_due(0, false);
        assert!(got.is_empty());
        let got2 = q.pump_due(800, false);
        let idents: Vec<u16> = got2.iter().map(RefMsgItem::ident).collect();
        assert_eq!(idents, vec![1, 2], "装置泵无轮换 ⇒ 保持入队序");
    }

    /// **S2 就绪帧优先级序牙**：638（`(byte)RM_MAGICFIRE = 136`）后入队、即时 640
    /// （显式 `Lowest = 255`）先入队 ⇒ 泵仍先出 638——与直发调用序同形，但承载改为
    /// 队列（优先级语义，非调用序）。
    #[test]
    fn ready_frames_emit_in_priority_order() {
        let mut q = RecipientMsgQueue::new(1001);
        // 先入 640（255），后入 638（136）：若按调用序出队则是 [640, 638]——牙咬调用序回归。
        q.enqueue_ready_frame_as(RM_MAGIC_LVEXP_TEST, 255, vec![0xAA], 0);
        q.enqueue_ready_frame(RM_MAGICFIRE, vec![0x88], 0);
        let got = q.pump_due(0, true);
        let seq: Vec<(u16, u8)> = got
            .iter()
            .map(|item| (item.ident(), item.priority()))
            .collect();
        assert_eq!(
            seq,
            vec![(RM_MAGICFIRE, 136), (RM_MAGIC_LVEXP_TEST, 255)],
            "队泵按优先级出 638 再 640（非调用序）"
        );
    }

    /// **注册表泵排序牙**：跨收件人序 = 调用方给定序（直发路的 targets 升序），
    /// 队内序 = 优先级序；排空后注册表空（finish 尾排空不变式）。
    #[test]
    fn registry_pumps_in_recipient_order_and_drains() {
        let mut qs = RefMsgQueues::new();
        // 收件人升序 11 < 22（直发路 targets 契约）；施法者 11 先入 638 再入即时 640。
        qs.enqueue_ready_frame(22, RM_MAGICFIRE, vec![0x1], 0);
        qs.enqueue_ready_frame(11, RM_MAGICFIRE, vec![0x2], 0);
        qs.enqueue_ready_frame_as(11, RM_MAGIC_LVEXP_TEST, 255, vec![0x3], 0);
        assert!(!qs.is_empty());
        let got = qs.pump_ready_frames(&[11, 22], 0);
        let seq: Vec<(i32, u8)> = got.iter().map(|(a, _, b)| (*a, b[0])).collect();
        assert_eq!(
            seq,
            vec![(11, 0x2), (11, 0x3), (22, 0x1)],
            "收件人序 = 调用方给定序；施法者队内 638(136) 先于 640(255)"
        );
        assert!(qs.is_empty(), "排空后注册表必须空（finish 尾排空不变式）");
    }

    /// **注册表跳过非收件队**：`recipients` 未列出的队列不受扰动（S2 无此生产者，
    /// 防御面——泵排只动给定收件人）。
    #[test]
    fn registry_pump_only_touches_listed_recipients() {
        let mut qs = RefMsgQueues::new();
        qs.enqueue_ready_frame(22, RM_MAGICFIRE, vec![0x1], 0);
        let got = qs.pump_ready_frames(&[11], 0);
        assert!(got.is_empty(), "未列收件人零交付");
        assert!(!qs.is_empty(), "22 的队保持原样");
        let got2 = qs.pump_ready_frames(&[22], 0);
        assert_eq!(got2.len(), 1, "补列后照常出队");
    }

    /// **S3 分段泵排牙（判死面 → 分段模型）**：入队序 = AoE 臂代码序（struck 先于尾），
    /// 平铺混排会出 53(68) 先 638(136)（已被判死：fireboom target
    /// `[17,53,638,31,656]` ≠ golden）；分段模型按**段间生产序**（尾段→struck 段）
    /// × 段内优先级（53(68)<656(154)<31(167)）出队 ⇒ 尾段 638 先、struck 段保优先级
    /// ——金标两段时序的队列表达（归因变异实证复现 golden）。
    #[test]
    fn segmented_pump_emits_cast_before_struck() {
        let mut qs = RefMsgQueues::new();
        const RM_HEALTH: u16 = 10052; // (byte)68
        const RM_NAMECOLOR: u16 = 8090; // (byte)154
        const RM_STRUCKMAG: u16 = 8103; // (byte)167
                                        // 入队序 = AoE 臂代码序（struck 面先于尾 638）。
        qs.enqueue_ready_frame_seg(1001, RM_STRUCKMAG, 167, vec![3], 0, REFMSG_SEG_STRUCK);
        qs.enqueue_ready_frame_seg(1001, RM_HEALTH, 68, vec![1], 0, REFMSG_SEG_STRUCK);
        qs.enqueue_ready_frame_seg(1001, RM_NAMECOLOR, 154, vec![2], 0, REFMSG_SEG_STRUCK);
        qs.enqueue_ready_frame_seg(1001, RM_MAGICFIRE, 136, vec![9], 0, REFMSG_SEG_CAST);
        let got = qs.pump_ready_frames(&[1001], 0);
        let bodies: Vec<u8> = got.iter().map(|(_, _, b)| b[0]).collect();
        assert_eq!(
            bodies,
            vec![9, 1, 2, 3],
            "段间生产序：尾段(638)先于 struck 段；段内 53(68)<656(154)<31(167)"
        );
    }

    /// **段内 tie 保堆序牙**：同段同优先级的稳定排序不扰四叉 tie 序——3 条同键出队
    /// `[1,3,2]`（四叉堆序，与 `msgqueue::ties_dequeue_in_four_ary_heap_order` 的
    /// `[0,2,1]` 同族；**不是**插入序 [1,2,3]——首跑期望写错被本牙咬出）。
    #[test]
    fn segmented_stable_sort_preserves_heap_ties() {
        let mut qs = RefMsgQueues::new();
        qs.enqueue_ready_frame_seg(1001, RM_MAGICFIRE, 136, vec![1], 0, REFMSG_SEG_STRUCK);
        qs.enqueue_ready_frame_seg(1001, RM_MAGICFIRE, 136, vec![2], 0, REFMSG_SEG_STRUCK);
        qs.enqueue_ready_frame_seg(1001, RM_MAGICFIRE, 136, vec![3], 0, REFMSG_SEG_STRUCK);
        let got = qs.pump_ready_frames(&[1001], 0);
        let bodies: Vec<u8> = got.iter().map(|(_, _, b)| b[0]).collect();
        assert_eq!(
            bodies,
            vec![1, 3, 2],
            "同段同优先级 tie = 四叉堆序 [1,3,2]（稳定排序不扰堆布局）"
        );
    }

    const RM_MAGIC_LVEXP_TEST: u16 = 10123; // (byte)139；即时回退面显式 255

    /// **槽位机双形态泵牙（S4）**：struck 段就绪帧（167）与延迟 Params（255）同队——
    /// 槽位泵按堆序先出到期就绪帧、延迟项到点出，**不筛形态**（调用方分派发射/DM）；
    /// `pump_delayed_params` 的"到期 ReadyFrame = 漏排"断言面在交付段不成立（本牙钉住）。
    #[test]
    fn slot_pump_returns_both_forms_in_heap_order() {
        let mut qs = RefMsgQueues::new();
        const RM_STRUCKMAG_TEST: u16 = 8103; // (byte)167
        qs.enqueue_ready_frame_seg(1001, RM_STRUCKMAG_TEST, 167, vec![7], 0, REFMSG_SEG_STRUCK);
        qs.enqueue_delayed(1001, msg(RM_TRANSPARENT), 0, 800);
        let got = qs.pump_slot_items(1001, 0, true);
        assert_eq!(got.len(), 1, "now=0：只有就绪帧到期");
        assert!(
            matches!(got[0], RefMsgItem::ReadyFrame { .. }),
            "167 < 255：先出就绪帧（堆序，非入队序）"
        );
        assert_eq!(
            got[0].ident(),
            RM_STRUCKMAG_TEST,
            "出队的是 8103（167），延迟项未到点驻留"
        );
        let got2 = qs.pump_slot_items(1001, 800, true);
        assert_eq!(got2.len(), 1, "now=800：延迟项到点出");
        assert!(
            matches!(got2[0], RefMsgItem::Params(_)),
            "双形态：第二槽位泵出 Params（DM/毒分派面）"
        );
        assert!(
            !qs.ready_residue() && qs.is_empty(),
            "槽位泵排空后注册表必须空"
        );
    }
}
