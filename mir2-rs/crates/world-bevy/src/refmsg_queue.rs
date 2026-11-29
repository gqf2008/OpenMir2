//! **MG-12 阶段 2 S1**：oracle `MsgQueue` 全模型骨架（统一队列：即时 + 延迟同队）。
//!
//! 模型（refmsg-queue-model 设计稿 §6.0 / E3 裁定 2026-11-29）：每收件人一条队列装
//! **全部 RM**——即时项 `prio = (byte)wIdent`（`BaseObject.Message.cs:80`）、延迟项
//! `prio = Lowest(255)`（`:204/:222/:243`）同队；堆即 .NET 四叉（复用
//! [`crate::msgqueue::NetPriorityQueue`]）；泵 = `GetMessage` 语义（B17 已复刻的
//! 轮换形态，[`Self::pump_due`]）。
//!
//! **判别意义**：即时项**占队列位**（堆历史）——MG-48 的"堆历史差一段"假设的判别条件；
//! 154 个同批真反转（bigcloak 卡 §6 普查 v2）的根源就是 ident 优先级序。
//!
//! S1 = 骨架 + 机制牙（站点转换在 S2-S5）；真机泵 [`crate::slave`] 的
//! `deliver_self_delay_msgs_impl` 原样保留（生产/faithful 面继续用）。

use crate::msgqueue::NetPriorityQueue;
use crate::slave::{SelfDelayMsg, MESSAGE_PRIORITY_LOWEST};

// **S1 骨架**：站点转换在 S2-S5（fireball_parity_drive 等）接通前，本模块不被生产路径
// 消费 ⇒ dead_code 容忍（M0_MIN 常量同先例）；S2 接通后本 allow 删除。
#[allow(dead_code)]
/// 每收件人的统一 `MsgQueue`（oracle `ActorEntity.MsgQueue` 的全模型形态）。
pub struct RecipientMsgQueue {
    actor_id: i32,
    q: NetPriorityQueue<SelfDelayMsg>,
}

#[allow(dead_code)]
impl RecipientMsgQueue {
    #[must_use]
    pub fn new(actor_id: i32) -> Self {
        Self {
            actor_id,
            q: NetPriorityQueue::new(),
        }
    }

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
        self.q.enqueue(msg, prio);
    }

    /// **延迟 RM 入队**（oracle `SendSelfDelayMsg`，`BaseObject.Message.cs:204`）：
    /// `prio = Lowest(255)`、`deliver_at_ms = now + delay_ms`。
    pub fn enqueue_delayed(&mut self, mut msg: SelfDelayMsg, now: i64, delay_ms: i64) {
        msg.deliver_at_ms = now + delay_ms;
        let prio = MESSAGE_PRIORITY_LOWEST;
        msg.priority = prio;
        self.q.enqueue(msg, prio);
    }

    /// 队根（未弹出）。诊断/断言用。
    pub fn peek(&self) -> Option<&SelfDelayMsg> {
        self.q.peek()
    }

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
    pub fn pump_due(&mut self, now: i64, rotate_on_not_due: bool) -> Vec<SelfDelayMsg> {
        let mut out = Vec::new();
        while let Some(head) = self.q.peek() {
            if head.deliver_at_ms > now {
                if rotate_on_not_due {
                    // oracle：出队 + `Lowest` 重入队（堆布局改变）+ 停。
                    let mut msg = self.q.dequeue().expect("peek 成功 ⇒ 队非空");
                    msg.priority = MESSAGE_PRIORITY_LOWEST;
                    let prio = MESSAGE_PRIORITY_LOWEST;
                    self.q.enqueue(msg, prio);
                }
                break;
            }
            if let Some(msg) = self.q.dequeue() {
                out.push(msg);
            }
        }
        out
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
        let idents: Vec<u16> = got.iter().map(|m| m.ident).collect();
        assert_eq!(
            idents,
            vec![RM_MAGICFIRE],
            "now=0：只应出即时项（136 < 255）；延迟项未到点保留队中"
        );
        assert_eq!(q.len(), 1, "延迟项仍在队");
        let got2 = q.pump_due(800, true);
        let idents2: Vec<u16> = got2.iter().map(|m| m.ident).collect();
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
        let idents: Vec<u16> = got2.iter().map(|m| m.ident).collect();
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
        let idents: Vec<u16> = got2.iter().map(|m| m.ident).collect();
        assert_eq!(idents, vec![1, 2], "装置泵无轮换 ⇒ 保持入队序");
    }
}
