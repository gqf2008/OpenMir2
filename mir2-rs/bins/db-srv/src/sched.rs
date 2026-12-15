//! 阶段 3（T-345）DBSrv 6000 面优先级调度纯状态机。
//!
//! 设计口径见 `DESIGN-R7.md` §3：高队列 = Load，低队列 = Save + Other；
//! 4:1 加权公平防低队列饿死；Account∪Chr 双键局部 FIFO 屏障（含执行中）；
//! 有界队列（1024 帧 / 8 MiB，容量包含 in-flight）；终止作业延后到所有已接受普通作业之后。
//! 本模块**不依赖 tokio 时序**，所有调度/屏障/计数语义都可由单元测试确定性驱动。
//! 仅 `MIR2_DBSRV_PRIORITY=1` 的 on 路径使用；off 路径不构造本状态机。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex as StdMutex, OnceLock, PoisonError};

/// 队列帧数上限（含 in-flight）。
pub(crate) const QUEUE_MAX_FRAMES: usize = 1024;
/// 队列字节上限 8 MiB（含 in-flight）。
pub(crate) const QUEUE_MAX_BYTES: usize = 8 * 1024 * 1024;
/// 4:1 加权公平：连续高优先级派发预算。
pub(crate) const FAIR_HIGH_BURST: u8 = 4;

/// 作业类别：高队列 = Load；低队列 = Save + Other。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JobClass {
    Load,
    Save,
    Other,
}

impl JobClass {
    #[must_use]
    pub(crate) fn is_high(self) -> bool {
        matches!(self, Self::Load)
    }
}

/// 折叠后的单键：`to_ascii_lowercase()`；空串/缺字段在 [`OrderKeys::from_raw`] 被过滤为 `None`。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Key {
    Account(String),
    Chr(String),
}

/// 顺序键集合：account 与 chr 各自可缺失；两键可同时存在。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OrderKeys {
    pub account: Option<String>,
    pub chr: Option<String>,
}

impl OrderKeys {
    /// 从原始字段构造：`fold(s)=s.to_ascii_lowercase()`；空串/缺字段 ⇒ `None`。
    #[must_use]
    pub(crate) fn from_raw(account: Option<&str>, chr: Option<&str>) -> Self {
        fn fold(raw: Option<&str>) -> Option<String> {
            let s = raw?;
            if s.is_empty() {
                return None;
            }
            Some(s.to_ascii_lowercase())
        }
        Self {
            account: fold(account),
            chr: fold(chr),
        }
    }

    /// 规范化键列表（稳定顺序：account 后 chr）。
    #[must_use]
    pub(crate) fn canonical_keys(&self) -> Vec<Key> {
        let mut out = Vec::new();
        if let Some(a) = &self.account {
            out.push(Key::Account(a.clone()));
        }
        if let Some(c) = &self.chr {
            out.push(Key::Chr(c.clone()));
        }
        out
    }
}

/// 作业流水号（全局严格递增，到达序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct JobId(pub(crate) u64);

/// 调度器内保存的作业。
#[derive(Debug, Clone)]
pub(crate) struct Job<T> {
    pub id: JobId,
    pub class: JobClass,
    pub keys: OrderKeys,
    #[allow(dead_code)]
    pub terminal: bool,
    pub bytes: usize,
    pub enqueued_ms: u64,
    pub payload: T,
}

/// 计数器快照（命名与 R7 §3.6 的 `priority_*` 对应；off 不采集/全 0）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PriorityStats {
    pub enqueued_total: u64,
    pub high_dispatched_total: u64,
    pub low_dispatched_total: u64,
    pub dispatched_total: u64,
    pub completed_total: u64,
    pub process_err_total: u64,
    pub aborted_total: u64,
    pub writer_aborted_total: u64,
    pub queued_current: u64,
    pub queued_bytes_current: u64,
    pub in_flight_current: u64,
    pub queue_wait_ms_max: u64,
}

impl PriorityStats {
    /// 两条守恒式（R7 §3.6）：
    /// `dispatched = completed + process_err = high_dispatched + low_dispatched`
    /// 且 `enqueued = dispatched + aborted + queued + in_flight`。
    #[must_use]
    pub(crate) fn conserved(&self) -> bool {
        self.dispatched_total == self.completed_total + self.process_err_total
            && self.dispatched_total == self.high_dispatched_total + self.low_dispatched_total
            && self.enqueued_total
                == self.dispatched_total
                    + self.aborted_total
                    + self.queued_current
                    + self.in_flight_current
    }
}

// 进程级镜像（仅 on 路径更新；单锁读写保证快照字段一致，无跨字段撕裂）。
static PRIORITY_GLOBAL: OnceLock<StdMutex<PriorityStats>> = OnceLock::new();

fn global_state() -> &'static StdMutex<PriorityStats> {
    PRIORITY_GLOBAL.get_or_init(|| StdMutex::new(PriorityStats::default()))
}

fn with_global(f: impl FnOnce(&mut PriorityStats)) {
    let mut guard = global_state()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    f(&mut guard);
}

/// 进程级 `priority_*` 快照（仅 on 路径累计）。
#[must_use]
pub(crate) fn global_snapshot() -> PriorityStats {
    let guard = global_state()
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    guard.clone()
}

/// 生产 on-path 可读统计行：`[DBPRIO]` 独立前缀，不改 `[DB6000]` 行格式；
/// 字段名与 R7 §3.6 的 `priority_*` 计数一致，并附派生 `conserved=0|1`。
#[must_use]
pub(crate) fn format_stats_line(scope: &str, s: &PriorityStats) -> String {
    format!(
        "[DBPRIO] scope={scope} priority_enqueued_total={} priority_high_dispatched_total={} priority_low_dispatched_total={} priority_dispatched_total={} priority_completed_total={} priority_process_err_total={} priority_aborted_total={} priority_writer_aborted_total={} priority_queued_current={} priority_queued_bytes_current={} priority_in_flight_current={} priority_queue_wait_ms_max={} conserved={}",
        s.enqueued_total,
        s.high_dispatched_total,
        s.low_dispatched_total,
        s.dispatched_total,
        s.completed_total,
        s.process_err_total,
        s.aborted_total,
        s.writer_aborted_total,
        s.queued_current,
        s.queued_bytes_current,
        s.in_flight_current,
        s.queue_wait_ms_max,
        u8::from(s.conserved())
    )
}

#[derive(Debug, Clone)]
struct InFlight {
    id: JobId,
    class: JobClass,
    keys: Vec<Key>,
}

/// 纯确定性调度器（单 worker；`T` 为作业载荷）。
#[derive(Debug)]
pub(crate) struct Scheduler<T> {
    next_seq: u64,
    pending: HashMap<JobId, Job<T>>,
    terminal: VecDeque<Job<T>>,
    key_queues: HashMap<Key, VecDeque<JobId>>,
    ready_high: VecDeque<JobId>,
    ready_low: VecDeque<JobId>,
    ready_ids: HashSet<JobId>,
    in_flight: Option<InFlight>,
    in_flight_bytes: usize,
    high_burst_used: u8,
    stats: PriorityStats,
    global: bool,
}

impl<T> Scheduler<T> {
    /// `record_global=true` 时同步更新进程级 `PRIORITY_*` 计数器（生产 on 路径用）。
    #[must_use]
    pub(crate) fn new(record_global: bool) -> Self {
        Self {
            next_seq: 0,
            pending: HashMap::new(),
            terminal: VecDeque::new(),
            key_queues: HashMap::new(),
            ready_high: VecDeque::new(),
            ready_low: VecDeque::new(),
            ready_ids: HashSet::new(),
            in_flight: None,
            in_flight_bytes: 0,
            high_burst_used: 0,
            stats: PriorityStats::default(),
            global: record_global,
        }
    }

    /// 容量门：`queued+in-flight` 帧数 ≤1024 且字节 ≤8MiB（含本作业）。
    #[must_use]
    pub(crate) fn can_enqueue(&self, bytes: usize) -> bool {
        let frames = self.stats.queued_current + self.stats.in_flight_current + 1;
        let total_bytes = self
            .stats
            .queued_bytes_current
            .saturating_add(self.in_flight_bytes as u64)
            .saturating_add(bytes as u64);
        frames <= QUEUE_MAX_FRAMES as u64 && total_bytes <= QUEUE_MAX_BYTES as u64
    }

    /// 入队（调用前须 `can_enqueue`）；返回 jobs 流水号。
    pub(crate) fn enqueue(
        &mut self,
        class: JobClass,
        keys: OrderKeys,
        terminal: bool,
        bytes: usize,
        payload: T,
        now_ms: u64,
    ) -> JobId {
        assert!(
            self.can_enqueue(bytes),
            "enqueue called without capacity (frames/bytes bound)"
        );
        assert!(
            !terminal || self.terminal.is_empty(),
            "at most one terminal job per connection"
        );
        self.next_seq = self.next_seq.saturating_add(1);
        let id = JobId(self.next_seq);
        let job = Job {
            id,
            class,
            keys,
            terminal,
            bytes,
            enqueued_ms: now_ms,
            payload,
        };
        self.stats.enqueued_total += 1;
        self.stats.queued_current += 1;
        self.stats.queued_bytes_current += bytes as u64;
        if self.global {
            with_global(|g| {
                g.enqueued_total += 1;
                g.queued_current += 1;
                g.queued_bytes_current += bytes as u64;
            });
        }
        if terminal {
            self.terminal.push_back(job);
            return id;
        }
        let key_list = job.keys.canonical_keys();
        self.pending.insert(id, job);
        for key in &key_list {
            self.key_queues
                .entry(key.clone())
                .or_default()
                .push_back(id);
        }
        self.try_make_ready(id);
        id
    }

    /// 判断一个 pending 作业是否满足可执行条件（每个键队头 + 无 in-flight 占键）。
    fn try_make_ready(&mut self, id: JobId) {
        if self.ready_ids.contains(&id) {
            return;
        }
        let Some(job) = self.pending.get(&id) else {
            return;
        };
        let key_list = job.keys.canonical_keys();
        if !key_list.is_empty() {
            for key in &key_list {
                if self
                    .in_flight
                    .as_ref()
                    .is_some_and(|inf| inf.keys.contains(key))
                {
                    return;
                }
                if self.key_queues.get(key).and_then(VecDeque::front) != Some(&id) {
                    return;
                }
            }
        }
        self.ready_ids.insert(id);
        let high = job.class.is_high();
        if high {
            self.ready_high.push_back(id);
        } else {
            self.ready_low.push_back(id);
        }
    }

    /// 取下一个可执行作业；无 i 可执行/仅终止作业未到时机 ⇒ `None`。
    ///
    /// 终止作业只在所有已接受普通作业已派发完（`pending` 为空）且无 in-flight 时出队。
    pub(crate) fn pop_next(&mut self, now_ms: u64) -> Option<Job<T>> {
        if self.in_flight.is_some() {
            return None;
        }
        if self.pending.is_empty() && !self.terminal.is_empty() {
            let job = self.terminal.pop_front()?;
            self.stats.queued_current -= 1;
            self.stats.queued_bytes_current -= job.bytes as u64;
            self.stats.in_flight_current = 1;
            self.in_flight_bytes = job.bytes;
            let wait = now_ms.saturating_sub(job.enqueued_ms);
            self.stats.queue_wait_ms_max = self.stats.queue_wait_ms_max.max(wait);
            self.in_flight = Some(InFlight {
                id: job.id,
                class: job.class,
                keys: Vec::new(),
            });
            if self.global {
                with_global(|g| {
                    g.queued_current = g.queued_current.saturating_sub(1);
                    g.queued_bytes_current =
                        g.queued_bytes_current.saturating_sub(job.bytes as u64);
                    g.in_flight_current += 1;
                    g.queue_wait_ms_max = g.queue_wait_ms_max.max(wait);
                });
            }
            return Some(job);
        }
        if self.ready_high.is_empty() && self.ready_low.is_empty() {
            return None;
        }
        let pick_high = match (self.ready_high.is_empty(), self.ready_low.is_empty()) {
            (false, false) => self.high_burst_used < FAIR_HIGH_BURST,
            (false, true) => true,
            (true, false) => false,
            (true, true) => return None,
        };
        if pick_high {
            if self.ready_low.is_empty() {
                // 仅高存在：置满额度，下一次低一出现立即让低。
                self.high_burst_used = FAIR_HIGH_BURST;
            } else {
                self.high_burst_used = self.high_burst_used.saturating_add(1);
            }
        } else {
            self.high_burst_used = 0;
        }
        let id = if pick_high {
            self.ready_high.pop_front()?
        } else {
            self.ready_low.pop_front()?
        };
        self.ready_ids.remove(&id);
        let job = self.pending.remove(&id)?;
        let key_list = job.keys.canonical_keys();
        for key in &key_list {
            if let Some(q) = self.key_queues.get_mut(key) {
                debug_assert_eq!(q.front(), Some(&id));
                if q.front() == Some(&id) {
                    q.pop_front();
                }
                if q.is_empty() {
                    self.key_queues.remove(key);
                }
            }
        }
        self.stats.queued_current -= 1;
        self.stats.queued_bytes_current -= job.bytes as u64;
        self.stats.in_flight_current = 1;
        self.in_flight_bytes = job.bytes;
        let wait = now_ms.saturating_sub(job.enqueued_ms);
        self.stats.queue_wait_ms_max = self.stats.queue_wait_ms_max.max(wait);
        self.in_flight = Some(InFlight {
            id: job.id,
            class: job.class,
            keys: key_list,
        });
        if self.global {
            with_global(|g| {
                g.queued_current = g.queued_current.saturating_sub(1);
                g.queued_bytes_current = g.queued_bytes_current.saturating_sub(job.bytes as u64);
                g.in_flight_current += 1;
                g.queue_wait_ms_max = g.queue_wait_ms_max.max(wait);
            });
        }
        Some(job)
    }

    /// 作业终态：无论 Ok/Err/吞错/解析失败回包都释放全部键并推进受影响队列。
    ///
    /// `dispatched_total` / `high|low_dispatched` 在此按结果记账（含 Err），
    /// 从而 `dispatched = completed + process_err` 且
    /// `enqueued = dispatched + aborted + queued + in_flight` 同时成立。
    pub(crate) fn complete(&mut self, id: JobId, ok: bool) {
        let Some(inf) = self.in_flight.take() else {
            return;
        };
        debug_assert_eq!(inf.id, id);
        self.stats.in_flight_current = 0;
        self.in_flight_bytes = 0;
        self.stats.dispatched_total += 1;
        if inf.class.is_high() {
            self.stats.high_dispatched_total += 1;
        } else {
            self.stats.low_dispatched_total += 1;
        }
        if ok {
            self.stats.completed_total += 1;
        } else {
            self.stats.process_err_total += 1;
        }
        if self.global {
            let high = inf.class.is_high();
            with_global(|g| {
                g.dispatched_total += 1;
                if high {
                    g.high_dispatched_total += 1;
                } else {
                    g.low_dispatched_total += 1;
                }
                if ok {
                    g.completed_total += 1;
                } else {
                    g.process_err_total += 1;
                }
                g.in_flight_current = g.in_flight_current.saturating_sub(1);
            });
        }
        for key in &inf.keys {
            if let Some(front) = self.key_queues.get(key).and_then(VecDeque::front).copied() {
                self.try_make_ready(front);
            }
        }
    }

    /// 强制取消 in-flight 作业（worker panic/被 abort 时 RAII guard 调用）：释放键并计 aborted。
    pub(crate) fn abort_in_flight(&mut self, id: JobId) -> bool {
        let Some(inf) = self.in_flight.take() else {
            return false;
        };
        if inf.id != id {
            self.in_flight = Some(inf);
            return false;
        }
        self.stats.in_flight_current = 0;
        self.in_flight_bytes = 0;
        self.stats.aborted_total += 1;
        if self.global {
            with_global(|g| {
                g.in_flight_current = g.in_flight_current.saturating_sub(1);
                g.aborted_total += 1;
            });
        }
        for key in &inf.keys {
            if let Some(front) = self.key_queues.get(key).and_then(VecDeque::front).copied() {
                self.try_make_ready(front);
            }
        }
        true
    }

    /// 强制终止/收尾超时：清空全部 queued（含 terminal）+ in-flight，释放全部键，
    /// 一次性按快照计入 `aborted_total`。返回被丢弃作业数。
    pub(crate) fn abort_all(&mut self) -> u64 {
        let queued = self.stats.queued_current;
        let queued_bytes = self.stats.queued_bytes_current;
        let inflight = self.stats.in_flight_current;
        let total = queued + inflight;
        self.stats.aborted_total += total;
        self.stats.queued_current = 0;
        self.stats.queued_bytes_current = 0;
        self.stats.in_flight_current = 0;
        self.in_flight_bytes = 0;
        self.pending.clear();
        self.terminal.clear();
        self.key_queues.clear();
        self.ready_high.clear();
        self.ready_low.clear();
        self.ready_ids.clear();
        self.in_flight = None;
        self.high_burst_used = 0;
        if self.global {
            with_global(|g| {
                g.queued_current = g.queued_current.saturating_sub(queued);
                g.queued_bytes_current = g.queued_bytes_current.saturating_sub(queued_bytes);
                g.in_flight_current = g.in_flight_current.saturating_sub(inflight);
                g.aborted_total += total;
            });
        }
        total
    }

    /// 记录 writer flush 超时/强制 abort（独立计数，不混入 job 守恒）。
    pub(crate) fn record_writer_abort(&mut self) {
        self.stats.writer_aborted_total += 1;
        if self.global {
            with_global(|g| g.writer_aborted_total += 1);
        }
    }

    /// 完全空闲（无 queued、无 in-flight）。
    #[must_use]
    pub(crate) fn is_idle(&self) -> bool {
        self.stats.queued_current == 0 && self.stats.in_flight_current == 0
    }

    #[must_use]
    pub(crate) fn stats(&self) -> PriorityStats {
        self.stats.clone()
    }

    /// 仅测试：某 pending 作业当前是否已进入 ready 队列。
    #[cfg(test)]
    #[must_use]
    pub(crate) fn is_ready(&self, id: JobId) -> bool {
        self.ready_ids.contains(&id)
    }

    /// 守恒断言（仅调试/测试）。
    #[cfg(test)]
    #[must_use]
    pub(crate) fn conserved(&self) -> bool {
        self.stats.conserved()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::many_single_char_names)]
    use super::*;

    fn enq<T>(
        s: &mut Scheduler<T>,
        class: JobClass,
        acct: Option<&str>,
        chr: Option<&str>,
        bytes: usize,
        payload: T,
        now: u64,
    ) -> JobId {
        assert!(s.can_enqueue(bytes), "test enqueue capacity");
        s.enqueue(
            class,
            OrderKeys::from_raw(acct, chr),
            false,
            bytes,
            payload,
            now,
        )
    }

    #[test]
    fn order_keys_fold_and_empty_none() {
        let k = OrderKeys::from_raw(Some("AlPhA"), Some("ChR"));
        assert_eq!(k.account.as_deref(), Some("alpha"));
        assert_eq!(k.chr.as_deref(), Some("chr"));
        let k = OrderKeys::from_raw(Some(""), Some(""));
        assert_eq!(k, OrderKeys::default());
        assert_eq!(k.canonical_keys(), Vec::<Key>::new());
        let k = OrderKeys::from_raw(None, Some("X"));
        assert_eq!(k.account, None);
        assert_eq!(k.chr.as_deref(), Some("x"));
        // ascii_lowercase only: 非 ASCII 不折叠
        let k = OrderKeys::from_raw(Some("Ä"), None);
        assert_eq!(k.account.as_deref(), Some("Ä"));
    }

    #[test]
    fn priority_load_over_low_no_shared_key() {
        let mut s = Scheduler::<u64>::new(false);
        enq(&mut s, JobClass::Save, Some("s1"), Some("c1"), 10, 1, 0);
        enq(&mut s, JobClass::Load, Some("l1"), Some("c2"), 10, 2, 0);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.payload, 2, "跨无共享键 Load 必须先于 Save 派发");
        s.complete(j.id, true);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.payload, 1);
        s.complete(j.id, true);
        assert!(s.pop_next(0).is_none());
        assert_eq!(s.stats().high_dispatched_total, 1);
        assert!(s.conserved());
    }

    #[test]
    fn fair_four_to_one_no_starvation() {
        let mut s = Scheduler::<usize>::new(false);
        for i in 0..20 {
            // 两键都无冲突：Load/Save 使用互不相交的键，确保均可立即派发
            enq(
                &mut s,
                JobClass::Load,
                Some(&format!("lk{i}")),
                None,
                1,
                i,
                0,
            );
            enq(
                &mut s,
                JobClass::Save,
                None,
                Some(&format!("sk{i}")),
                1,
                100 + i,
                0,
            );
        }
        let mut classes = Vec::new();
        while let Some(j) = s.pop_next(0) {
            classes.push(j.class);
            s.complete(j.id, true);
        }
        assert_eq!(classes.len(), 40);
        // 高队列还有 20 个时可被消耗的 5 轮里，每轮严格 4 高 1 低（低不被饿死）
        let expect_cycle = [
            JobClass::Load,
            JobClass::Load,
            JobClass::Load,
            JobClass::Load,
            JobClass::Save,
        ];
        for round in 0..5 {
            assert_eq!(&classes[round * 5..round * 5 + 5], expect_cycle);
        }
        // 高队列耗尽后剩余 15 个低队列条目依次排空
        assert!(classes[25..].iter().all(|c| *c == JobClass::Save));
        assert_eq!(classes.iter().filter(|c| **c == JobClass::Save).count(), 20);
        assert!(s.conserved());
    }

    #[test]
    fn high_only_then_low_arrival_yields_immediately() {
        let mut s = Scheduler::<u64>::new(false);
        enq(&mut s, JobClass::Load, None, None, 1, 1, 0);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.class, JobClass::Load);
        s.complete(j.id, true);
        // 仅高存在时额度置满；低到达后下一次立即选低
        enq(&mut s, JobClass::Load, None, None, 1, 2, 0);
        enq(&mut s, JobClass::Save, None, None, 1, 3, 0);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.payload, 3, "低到达后高额度已满 ⇒ 让低");
    }

    #[test]
    fn same_account_blocks_all_chrs_and_in_flight_holds_key() {
        let mut s = Scheduler::<u64>::new(false);
        let a = enq(&mut s, JobClass::Save, Some("Acct"), Some("C1"), 1, 1, 0);
        assert_eq!(s.pop_next(0).unwrap().id, a);
        // a 执行中（in-flight）到达的同 account 另一角色高优先级 Load：
        // 不得在 a 完成前进入 ready（屏障必须含执行中）。
        let b = enq(&mut s, JobClass::Load, Some("acct"), Some("C2"), 1, 2, 0);
        assert!(
            !s.is_ready(b),
            "in-flight 占用的 account 键不得让同键作业提前 ready"
        );
        assert!(s.pop_next(0).is_none());
        s.complete(a, true);
        assert!(s.is_ready(b), "in-flight 完成后受影响键队头应进入 ready");
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, b);
        s.complete(b, true);
        assert!(s.conserved());
    }

    #[test]
    fn same_chr_blocks_cross_account_and_in_flight() {
        let mut s = Scheduler::<u64>::new(false);
        let a = enq(&mut s, JobClass::Save, Some("A1"), Some("Hero"), 1, 1, 0);
        let b = enq(&mut s, JobClass::Load, Some("A2"), Some("hero"), 1, 2, 0);
        assert_eq!(s.pop_next(0).unwrap().id, a);
        assert!(
            s.pop_next(0).is_none(),
            "同 chr 跨账号也必须等 in-flight 完成"
        );
        s.complete(a, true);
        assert_eq!(s.pop_next(0).unwrap().id, b);
        s.complete(b, true);
        assert!(s.conserved());
    }

    #[test]
    fn same_key_local_fifo_keeps_arrival_order_across_classes() {
        let mut s = Scheduler::<u64>::new(false);
        let a = enq(&mut s, JobClass::Save, Some("X"), Some("C1"), 1, 1, 0);
        let b = enq(&mut s, JobClass::Load, Some("X"), Some("C2"), 1, 2, 0);
        let c = enq(&mut s, JobClass::Save, Some("x"), Some("C3"), 1, 3, 0);
        let d = enq(&mut s, JobClass::Load, Some("X"), Some("C1"), 1, 4, 0);
        for expect in [a, b, c, d] {
            let j = s.pop_next(0).unwrap();
            assert_eq!(j.id, expect, "同 account 到达序严格 FIFO");
            s.complete(j.id, true);
        }
        assert!(s.conserved());
    }

    #[test]
    fn cross_keys_ready_after_all_shared_heads_finish() {
        let mut s = Scheduler::<u64>::new(false);
        let j1 = enq(&mut s, JobClass::Save, Some("A"), Some("C1"), 1, 1, 0);
        let j2 = enq(&mut s, JobClass::Save, Some("B"), Some("C2"), 1, 2, 0);
        let j3 = enq(&mut s, JobClass::Load, Some("A"), Some("C2"), 1, 3, 0);
        // j3 与 j1 共享 account A、与 j2 共享 chr C2，需等两者都完成
        assert_eq!(s.pop_next(0).unwrap().id, j1);
        s.complete(j1, true);
        assert_eq!(s.pop_next(0).unwrap().id, j2);
        s.complete(j2, true);
        assert_eq!(s.pop_next(0).unwrap().id, j3);
        s.complete(j3, true);
        assert!(s.conserved());
    }

    #[test]
    fn none_key_priority_and_no_false_barrier() {
        let mut s = Scheduler::<u64>::new(false);
        // 空串/缺字段均不构造键；无键 Load 高、无键 Save/Other 低
        let l = s.enqueue(
            JobClass::Load,
            OrderKeys::from_raw(Some(""), Some("")),
            false,
            1,
            1,
            0,
        );
        let sv = s.enqueue(
            JobClass::Save,
            OrderKeys::from_raw(None, None),
            false,
            1,
            2,
            0,
        );
        let ot = s.enqueue(JobClass::Other, OrderKeys::default(), false, 1, 3, 0);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, l, "Load 无键仍进高队列");
        assert_eq!(j.class, JobClass::Load);
        s.complete(l, true);
        // 无键 Save/Other 之间不因空串串行，低队列 FIFO
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, sv);
        s.complete(sv, true);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, ot);
        s.complete(ot, true);
    }

    #[test]
    fn single_remaining_key_still_serializes() {
        let mut s = Scheduler::<u64>::new(false);
        // 仅 account 有效（chr 缺失）：仍按 account 串行
        let a = enq(&mut s, JobClass::Save, Some("OnlyAcct"), None, 1, 1, 0);
        let b = enq(&mut s, JobClass::Load, Some("onlyacct"), None, 1, 2, 0);
        assert_eq!(s.pop_next(0).unwrap().id, a);
        assert!(s.pop_next(0).is_none());
        s.complete(a, true);
        assert_eq!(s.pop_next(0).unwrap().id, b);
        s.complete(b, true);
    }

    #[test]
    fn err_and_parse_failure_release_keys() {
        let mut s = Scheduler::<u64>::new(false);
        let a = enq(&mut s, JobClass::Save, Some("A"), Some("C"), 1, 1, 0);
        let b = enq(&mut s, JobClass::Load, Some("A"), Some("C"), 1, 2, 0);
        assert_eq!(s.pop_next(0).unwrap().id, a);
        assert!(s.pop_next(0).is_none());
        // Err 返回也必须释放键
        s.complete(a, false);
        assert_eq!(s.stats().process_err_total, 1);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, b, "Err 后同键后续请求必须可继续");
        s.complete(b, true);
        assert!(s.conserved());
    }

    #[test]
    fn terminal_close_deferred_after_all_regular() {
        let mut s = Scheduler::<u64>::new(false);
        let a = enq(&mut s, JobClass::Save, Some("A"), Some("C"), 1, 1, 0);
        // 终止作业入队时即使高优先级 Load 后来仍先处理所有普通作业
        let t = s.enqueue(JobClass::Other, OrderKeys::default(), true, 1, 99, 0);
        let b = enq(&mut s, JobClass::Load, Some("B"), Some("D"), 1, 2, 0);
        // 普通作业两件按优先级（高 Load 先于低 Save）派发，但都在终止作业前
        let first = s.pop_next(0).unwrap();
        let second = s.pop_next(0);
        assert_eq!(first.id, b);
        assert!(second.is_none(), "单 worker 同一时刻仅 1 个 in-flight");
        s.complete(b, true);
        assert_eq!(s.pop_next(0).unwrap().id, a);
        s.complete(a, true);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, t, "终止作业不得抢跑");
        assert!(j.terminal);
        s.complete(t, true);
        assert!(s.pop_next(0).is_none());
        assert!(s.is_idle());
        assert!(s.conserved());
    }

    #[test]
    fn bounded_capacity_frames_and_bytes_and_inflight() {
        let mut s = Scheduler::<u8>::new(false);
        for _ in 0..QUEUE_MAX_FRAMES {
            enq(&mut s, JobClass::Save, None, None, 1, 0, 0);
        }
        assert!(!s.can_enqueue(1), "1024 帧满后不可再入队");
        let j = s.pop_next(0).unwrap();
        assert!(!s.can_enqueue(0), "in-flight 也计入帧数上限");
        s.complete(j.id, true);
        assert!(s.can_enqueue(1));
        // 字节上限：8MiB
        let mut b = Scheduler::<u64>::new(false);
        let chunk = 64 * 1024;
        let n = QUEUE_MAX_BYTES / chunk;
        for i in 0..n {
            enq(
                &mut b,
                JobClass::Save,
                None,
                None,
                chunk,
                u64::try_from(i).unwrap(),
                0,
            );
        }
        assert_eq!(
            usize::try_from(b.stats().queued_bytes_current).unwrap(),
            QUEUE_MAX_BYTES
        );
        assert!(!b.can_enqueue(1), "8MiB 满后不可再入队");
        let j = b.pop_next(0).unwrap();
        assert!(!b.can_enqueue(chunk), "in-flight 字节计入容量");
        b.complete(j.id, true);
        assert!(b.can_enqueue(chunk));
        assert!(b.conserved());
    }

    #[test]
    fn abort_all_releases_keys_and_counts_once() {
        let mut s = Scheduler::<u64>::new(false);
        let a = enq(&mut s, JobClass::Save, Some("A"), Some("C"), 5, 1, 0);
        enq(&mut s, JobClass::Load, Some("A"), Some("C"), 7, 2, 0);
        enq(&mut s, JobClass::Save, Some("B"), Some("D"), 3, 3, 0);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, a);
        let aborted = s.abort_all();
        assert_eq!(aborted, 3, "queued(2)+inflight(1)");
        assert!(s.is_idle());
        assert_eq!(s.stats().aborted_total, 3);
        assert_eq!(s.stats().queued_current, 0);
        assert_eq!(s.stats().queued_bytes_current, 0);
        assert_eq!(s.stats().in_flight_current, 0);
        assert!(s.conserved());
        // 键已释放，新作业同键可继续
        let n = enq(&mut s, JobClass::Load, Some("A"), Some("C"), 1, 4, 0);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, n);
        s.complete(j.id, true);
        assert!(s.conserved());
    }

    #[test]
    fn abort_in_flight_releases_keys_then_queue_aborts_rest() {
        let mut s = Scheduler::<u64>::new(false);
        let a = enq(&mut s, JobClass::Save, Some("A"), Some("C"), 5, 1, 0);
        enq(&mut s, JobClass::Load, Some("A"), Some("C"), 7, 2, 0);
        let j = s.pop_next(0).unwrap();
        assert_eq!(j.id, a);
        assert!(s.abort_in_flight(a));
        assert_eq!(s.stats().aborted_total, 1);
        assert_eq!(s.stats().in_flight_current, 0);
        let rest = s.abort_all();
        assert_eq!(rest, 1);
        assert_eq!(s.stats().aborted_total, 2);
        assert!(s.conserved());
    }

    #[test]
    fn wait_ms_max_tracks_enqueue_to_dispatch() {
        let mut s = Scheduler::<u64>::new(false);
        enq(&mut s, JobClass::Save, None, None, 1, 1, 100);
        let j = s.pop_next(175).unwrap();
        s.complete(j.id, true);
        assert_eq!(s.stats().queue_wait_ms_max, 75);
    }

    #[test]
    fn conservation_across_mixed_ops() {
        let mut s = Scheduler::<u64>::new(false);
        let ids: Vec<_> = (0..8)
            .map(|i| {
                enq(
                    &mut s,
                    if i % 2 == 0 {
                        JobClass::Load
                    } else {
                        JobClass::Save
                    },
                    Some(&format!("a{}", i % 3)),
                    Some(&format!("c{}", i % 4)),
                    10,
                    i,
                    i,
                )
            })
            .collect();
        let mut done = 0;
        while let Some(j) = s.pop_next(100) {
            s.complete(j.id, done % 3 != 0);
            done += 1;
            assert!(s.conserved());
        }
        assert_eq!(done, ids.len());
        let st = s.stats();
        assert_eq!(st.enqueued_total, 8);
        assert_eq!(st.dispatched_total, 8);
        assert_eq!(st.completed_total + st.process_err_total, 8);
        assert_eq!(st.high_dispatched_total + st.low_dispatched_total, 8);
        assert!(s.is_idle());
    }

    #[test]
    fn stats_line_has_all_fields_and_conserved_flag() {
        let ok = PriorityStats {
            enqueued_total: 5,
            high_dispatched_total: 2,
            low_dispatched_total: 2,
            dispatched_total: 4,
            completed_total: 3,
            process_err_total: 1,
            aborted_total: 1,
            writer_aborted_total: 2,
            queued_current: 0,
            queued_bytes_current: 0,
            in_flight_current: 0,
            queue_wait_ms_max: 42,
        };
        let line = format_stats_line("periodic", &ok);
        for key in [
            "[DBPRIO] scope=periodic",
            "priority_enqueued_total=5",
            "priority_high_dispatched_total=2",
            "priority_low_dispatched_total=2",
            "priority_dispatched_total=4",
            "priority_completed_total=3",
            "priority_process_err_total=1",
            "priority_aborted_total=1",
            "priority_writer_aborted_total=2",
            "priority_queued_current=0",
            "priority_queued_bytes_current=0",
            "priority_in_flight_current=0",
            "priority_queue_wait_ms_max=42",
            "conserved=1",
        ] {
            assert!(line.contains(key), "缺字段 {key}: {line}");
        }
        let mut bad = ok.clone();
        bad.aborted_total = 0;
        let bad_line = format_stats_line("conn_close", &bad);
        assert!(bad_line.contains("[DBPRIO] scope=conn_close"));
        assert!(bad_line.contains("conserved=0"), "{bad_line}");
        assert!(ok.conserved());
        assert!(!bad.conserved());
    }

    #[test]
    fn complete_without_inflight_is_noop_and_bad_abort_id_safe() {
        let mut s = Scheduler::<u64>::new(false);
        s.complete(JobId(9), true);
        assert_eq!(s.stats(), PriorityStats::default());
        let a = enq(&mut s, JobClass::Load, None, None, 1, 1, 0);
        let _ = s.pop_next(0).unwrap();
        assert!(!s.abort_in_flight(JobId(999)));
        assert_eq!(s.stats().aborted_total, 0);
        assert!(s.abort_in_flight(a));
    }
}
