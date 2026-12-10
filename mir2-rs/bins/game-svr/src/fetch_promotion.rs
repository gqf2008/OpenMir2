//! **卡 `openmir2-dbsrv-fetch-promotion-throughput`**：取档提升（fetch promotion）状态机。
//!
//! 逐条对照 C# oracle：
//! - `PlayerDataService.ProcessQueryQueue`（`src/GameSrv/Services/PlayerDataService.cs:136-166`）：
//!   每次调用只 `TryDequeue` **一条**；`GetDataSrvMessage` 命中 ⇒ 提升进 `LoadPlayDataMap`，miss ⇒
//!   `QueryCount++` 后**回队尾轮询**；`QueryCount >= 60` ⇒ `LogService.Warn("超过最大查询次数,放弃此次保存.")`
//!   并**丢弃**（`:139`）。
//! - `WorldServer.ProcessHumans`（`src/GameSrv/Word/WorldServer.cs:481-531`）：每 `>200ms`（`:488`，外层
//!   `UserProcessor` 是 50ms 定时器）扫一遍待开人列表；`FailCount >= 50`（`:501`）⇒
//!   `LogService.Warn("获取玩家数据[{ChrName}]失败.")`（`:507`）并踢；`GetPlayData` miss ⇒ `FailCount++`；
//!   命中 ⇒ 开人（进世界）。
//!
//! **本模块只放纯状态机**（队列/计数/阈值），不碰世界、DB 线上协议或宿主类型——宿主接线在
//! `lib.rs`，红牙在本文件底部。阈值与 cadence 常量从 oracle 原值搬：改任一个都会被牙咬。
//!
//! **已登记的偏离（卡面 T-*）**：
//! - 吞吐档（[`QueueMode::CAPACITY`]）：单次调用按 `drain_cap` 批量出队（oracle 是 1 条/调用），
//!   且 **不**复刻成功支的「再 `TryDequeue` 丢一条」（oracle `PlayerDataService.cs:150-160` 的双出队，
//!   每成功提升一条就静默丢弃下一个待提升项——它是 oracle 侧失败放大源之一，照抄会抵消本卡目标）。
//! - 忠实档（[`QueueMode::FAITHFUL`]）保留双出队，用于红牙复现 oracle 失败模式（`cap=1` + 丢下一条）。
//! - 放弃预算（卡 `openmir2-fetch-giveup-cadence-mismatch`）：容量档按**墙钟** [`GIVEUP_BUDGET_MS`]
//!   （= oracle 60 × 500ms = 30s）放弃，不再按「60 次调用」——每 200ms tick 调一次时后者只有
//!   ≈12s，短于 DB 串行回包 ~20s（F 窗 wF-02：818 条 distinct 回包到达前被误弃）。忠实档仍按
//!   `QueryCount >= 60` 计数，逐字不变。

use std::collections::VecDeque;

/// `WorldServer.cs:619`：`FailCount >= 50` ⇒ 记失败并踢回（外层 50ms 轮询、内置 200ms 门 ⇒ ≈10s）。
pub const FAIL_COUNT_LIMIT: u16 = 50;
/// `PlayerDataService.cs:140`：`QueryCount >= 60` ⇒ 放弃（注释写「60秒后放弃」，即读档轮询 60 次）。
pub const QUERY_COUNT_LIMIT: u16 = 60;
/// `CharacterDataProcessor.cs:10`：oracle 读档线程定时器周期（ms）——提升每 500ms 一拍。
pub const ORACLE_PROMOTE_INTERVAL_MS: i64 = 500;
/// 容量档放弃预算（墙钟 ms）：oracle `QueryCount >= 60` × 500ms/次 = 30s。
///
/// **卡 `openmir2-fetch-giveup-cadence-mismatch`**：容量档每 200ms tick 调一次 `process`，若沿用
/// 「60 次调用」判据，放弃窗只有 ≈12s，短于 DB 串行回包 ~20s（F 窗 wF-02：818 条 distinct 在
/// 回包到达前被判死）。按**实测墙钟**对齐 oracle 的 30s；忠实档仍按 [`QUERY_COUNT_LIMIT`] 计数。
pub const GIVEUP_BUDGET_MS: i64 = QUERY_COUNT_LIMIT as i64 * ORACLE_PROMOTE_INTERVAL_MS;
/// `WorldServer.cs:600`：`(GetTickCount() - ProcessLoadPlayTick) > 200` ⇒ 本拍才扫待开人列表。
pub const PROCESS_HUMANS_INTERVAL_MS: i64 = 200;
/// 忠实档每次调用出队条数（`ProcessQueryQueue` 一次 `TryDequeue`）。
///
/// 注意 cadence：`CharacterDataProcessor` 是 **500ms** 定时器（`CharacterDataProcessor.cs:10`），
/// 即 oracle 提升吞吐 ≈ **2 条/s**（成功支双出队再丢一条 ⇒ 净 ≈1 条/s）；`UserProcessor` 是 50ms
/// 定时器 + `>200ms` 门（`WorldServer.cs:600`）⇒ `FailCount-50` ≈ 12.5s。这就是 1000 在途窗里
/// 991 条失败的算术来源。
pub const FAITHFUL_DRAIN_PER_CALL: usize = 1;
/// 容量档：一次调用把队列排空（登记偏离；配合 `drop_next_on_success=false`）。
pub const CAPACITY_DRAIN_PER_CALL: usize = usize::MAX;

/// `QueryPlayData`（`PlayerDataService.cs:3-8`）：已发请求、待提升的条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingQuery {
    pub query_id: i32,
    /// oracle `QueryPlayData.QueryCount`（miss 回队尾时 +1）。
    pub query_count: u16,
    /// 入队墙钟（ms）：容量档放弃预算 [`GIVEUP_BUDGET_MS`] 的起算点
    /// （卡 `openmir2-fetch-giveup-cadence-mismatch`）。
    pub enqueued_ms: i64,
}

/// 出队策略。忠实档 = oracle 原样；容量档 = 本卡登记的吞吐偏离。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueMode {
    /// 单次 `process` 最多出队条数。
    pub drain_cap: usize,
    /// 成功提升后是否照 oracle 再 `TryDequeue` **丢一条**（`PlayerDataService.cs:150-160`）。
    pub drop_next_on_success: bool,
}

impl QueueMode {
    /// oracle 原样：一条/调用 + 成功后丢弃下一条。
    pub const FAITHFUL: Self = Self {
        drain_cap: FAITHFUL_DRAIN_PER_CALL,
        drop_next_on_success: true,
    };
    /// 本卡容量档：排空 + 不丢弃（T-340 登记）。
    pub const CAPACITY: Self = Self {
        drain_cap: CAPACITY_DRAIN_PER_CALL,
        drop_next_on_success: false,
    };

    /// 提升档开关：`MIR2_FETCH_PROMOTION=faithful` ⇒ oracle 原样档（1 条/调用 + 成功丢一条），
    /// 其它/缺省 ⇒ 容量档（T-340 默认）。对拍窗用它把两侧拉到同一语义（faithful 复现 oracle
    /// 失败模式；capacity 是本卡吞吐目标）。启动期读一次，宿主把结果存进 `DbWiring`。
    pub const MODE_ENV: &'static str = "MIR2_FETCH_PROMOTION";

    /// 读环境变量选档；未知值按容量档（默认臂）+ 启动期告警由宿主打。
    #[must_use]
    pub fn from_env() -> Self {
        match std::env::var(Self::MODE_ENV).ok().as_deref() {
            Some("faithful") => Self::FAITHFUL,
            _ => Self::CAPACITY,
        }
    }

    #[must_use]
    pub fn is_faithful(self) -> bool {
        self == Self::FAITHFUL
    }
}

/// `QueryProcessList`（`PlayerDataService.cs:18`）的纯状态机。
///
/// 提升目标（`LoadPlayDataMap`）不在这里：`process` 把「命中的 `(query_id, T)`」交还调用方
/// （宿主放进提升表；测试用 `T` 模拟回包）。`T` 由调用方的 `take_reply` 闭包决定。
#[derive(Debug, Default)]
pub struct QueryQueue {
    queue: VecDeque<PendingQuery>,
    /// `QueryCount >= 60` 放弃的条数（oracle 只打日志，这里计数 + 回调供宿主打同一行）。
    given_up: u64,
    /// 成功支「丢下一条」的条数（忠实档才会涨；容量档恒 0）。
    dropped_by_success: u64,
}

impl QueryQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `LoadRcd` 成功后 `QueryProcessList.Enqueue(...)`（`PlayerDataService.cs:172-179`）。
    ///
    /// `now_ms` = 入队墙钟（宿主 `clock::now_ms()`），容量档放弃预算的起算点。
    pub fn enqueue(&mut self, query_id: i32, now_ms: i64) {
        self.queue.push_back(PendingQuery {
            query_id,
            query_count: 0,
            enqueued_ms: now_ms,
        });
    }

    /// 诊断读数（仅测试；生产由宿主 `opens`/应答表观测）。
    #[cfg(test)]
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    #[cfg(test)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// 队列快照 `(query_id, query_count)`（队首在前；测试/诊断用）。
    #[cfg(test)]
    #[must_use]
    pub fn snapshot(&self) -> Vec<(i32, u16)> {
        self.queue
            .iter()
            .map(|p| (p.query_id, p.query_count))
            .collect()
    }

    #[cfg(test)]
    #[must_use]
    pub fn given_up_count(&self) -> u64 {
        self.given_up
    }

    #[cfg(test)]
    #[must_use]
    pub fn dropped_by_success_count(&self) -> u64 {
        self.dropped_by_success
    }

    /// 一次 `ProcessQueryQueue`：最多出队 `mode.drain_cap` 条。
    ///
    /// - `take_reply(qid)`：等价 `GetDataSrvMessage`（命中即从应答表移除并返回回包）；
    /// - `on_give_up(qid)`：`QueryCount >= 60` 时回调（宿主照 oracle 打
    ///   `超过最大查询次数,放弃此次保存.`）；
    /// - 返回命中并提升的 `(query_id, T)`（宿主放进提升表；顺序 = 出队顺序）。
    ///
    /// miss 分支照 oracle：`QueryCount++` 后**回队尾**（轮询）；丢弃分支只在忠实档发生。
    pub fn process<T>(
        &mut self,
        mode: QueueMode,
        now_ms: i64,
        mut take_reply: impl FnMut(i32) -> Option<T>,
        mut on_give_up: impl FnMut(i32),
    ) -> Vec<(i32, T)> {
        let mut promoted = Vec::new();
        // 单次调用只处理**入口时已在队**的条目一次（miss 回队尾后本拍不再碰）：oracle 一次调用
        // 只出队 1 条；容量档把它放大成「入口队长」。否则 miss 回队尾 + 无限 cap 会在同一拍里
        // 把同一条反复轮询到 `QueryCount>=60` 并立刻放弃（回包还没到就误判）。
        let budget = mode.drain_cap.min(self.queue.len());
        let mut dequeued = 0usize;
        while dequeued < budget {
            let Some(item) = self.queue.pop_front() else {
                break;
            };
            dequeued += 1;
            // `if (queryData.QueryCount >= 60) { Warn; return; }`（`:139-143`）：先判后取，丢弃不回队。
            // 忠实档逐字照 oracle 计数；容量档按墙钟预算（卡 `openmir2-fetch-giveup-cadence-mismatch`）。
            let give_up = if mode.is_faithful() {
                item.query_count >= QUERY_COUNT_LIMIT
            } else {
                now_ms.saturating_sub(item.enqueued_ms) >= GIVEUP_BUDGET_MS
            };
            if give_up {
                self.given_up += 1;
                on_give_up(item.query_id);
                continue;
            }
            match take_reply(item.query_id) {
                Some(reply) => {
                    promoted.push((item.query_id, reply));
                    // oracle `:150-160`：成功支末尾还有一条 `QueryProcessList.TryDequeue(out _)`
                    // ——**丢弃下一个待提升项**。忠实档照抄；容量档登记不复刻。
                    if mode.drop_next_on_success && self.queue.pop_front().is_some() {
                        self.dropped_by_success += 1;
                    }
                }
                None => {
                    self.queue.push_back(PendingQuery {
                        query_id: item.query_id,
                        query_count: item.query_count + 1,
                        enqueued_ms: item.enqueued_ms,
                    });
                }
            }
        }
        promoted
    }
}

/// `UserOpenInfo`（`WorldServer.cs:612-643` 用的待开人条目）；`K` = 宿主的不透明键（chr/socket 等）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOpen<K> {
    pub key: K,
    pub query_id: i32,
    /// oracle `UserOpenInfo.FailCount`（`WorldServer.cs:495-513`）。
    pub fail_count: u16,
}

/// `LoadPlayList` + `ProcessHumans` 的取档半边（纯状态机）。
///
/// 只做 oracle `:495-513` 的三分支：`FailCount >= 50` ⇒ `on_fail` 并摘除；`GetPlayData` 命中 ⇒
/// 返回 `(key, 数据)` 交宿主开人；miss ⇒ `FailCount++`。`!IsFull()` 恒真（`FrnEngn.IsFull` 是
/// `Count >= int.MaxValue` 的死门）与「已登录 ⇒ 踢旧」属宿主既有路径，不在这里。
#[derive(Debug)]
pub struct OpenProcessor<K> {
    opens: Vec<PendingOpen<K>>,
    last_scan_ms: Option<i64>,
}

impl<K> Default for OpenProcessor<K> {
    fn default() -> Self {
        Self {
            opens: Vec::new(),
            last_scan_ms: None,
        }
    }
}

impl<K> OpenProcessor<K> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `AddUserOpenInfo`（`CharacterDataProcessor.cs:171-178`）。
    pub fn add(&mut self, key: K, query_id: i32) {
        self.add_with_fail_count(key, query_id, 0);
    }

    /// 测试/续接用：带初始 `FailCount`。
    pub fn add_with_fail_count(&mut self, key: K, query_id: i32, fail_count: u16) {
        self.opens.push(PendingOpen {
            key,
            query_id,
            fail_count,
        });
    }

    /// 诊断读数（仅测试；生产读 `opens` 的副作用在宿主日志）。
    #[cfg(test)]
    #[must_use]
    pub fn len(&self) -> usize {
        self.opens.len()
    }

    #[cfg(test)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.opens.is_empty()
    }

    /// 当前 `FailCount` 快照（测试/诊断）。
    #[cfg(test)]
    #[must_use]
    pub fn fail_counts(&self) -> Vec<u16> {
        self.opens.iter().map(|p| p.fail_count).collect()
    }

    /// 按 query 查待开人（只读；读侧判孤儿/取账号用）。
    #[must_use]
    pub fn find(&self, query_id: i32) -> Option<&PendingOpen<K>> {
        self.opens.iter().find(|p| p.query_id == query_id)
    }

    /// 一次 `ProcessHumans` 的取档半边。
    ///
    /// 门照 `:488`：oracle 是 50ms 定时器 + **严格 `>200ms`**（实际 250ms 一拍）；
    /// 本仓 tick=200ms，取 **`>=200ms`** ⇒ 每 tick 一拍（FailCount-50 ≈ 10s，同量级）。
    /// `last_scan` 为 `None` 时首拍必跑（oracle `ProcessLoadPlayTick` 初值 0）。判定顺序照
    /// oracle：**先** `FailCount>=50`（即便本拍数据已到也按失败处理），**再**取数据，最后才
    /// `FailCount++`。
    ///
    /// 返回 `(key, query_id, 数据)`，**顺序 = 待开人插入序**（oracle `LoadPlayList` 的扫描序；
    /// 宿主据此按插入序开人，不是按回包到达序）。
    pub fn process<T>(
        &mut self,
        now_ms: i64,
        mut take_loaded: impl FnMut(i32) -> Option<T>,
        mut on_fail: impl FnMut(&K, i32),
    ) -> Vec<(K, i32, T)> {
        if let Some(last) = self.last_scan_ms {
            // oracle 是 50ms 定时器 + 严格 `>200ms` ⇒ 实际 250ms 一拍；本仓 tick=200ms，
            // 用 `>=` 让每 tick 一拍（FailCount-50 ≈ 10s，同量级；见模块头）。
            if now_ms.saturating_sub(last) < PROCESS_HUMANS_INTERVAL_MS {
                return Vec::new();
            }
        }
        self.last_scan_ms = Some(now_ms);
        let mut promoted = Vec::new();
        let mut remaining = Vec::with_capacity(self.opens.len());
        for mut p in self.opens.drain(..) {
            if p.fail_count >= FAIL_COUNT_LIMIT {
                on_fail(&p.key, p.query_id);
                continue;
            }
            match take_loaded(p.query_id) {
                Some(data) => promoted.push((p.key, p.query_id, data)),
                None => {
                    p.fail_count += 1;
                    remaining.push(p);
                }
            }
        }
        self.opens = remaining;
        promoted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// 红牙 T1：**忠实档复现 oracle 失败模式**——1000 在途；oracle 读档线程 500ms 一次
    /// `ProcessQueryQueue`（`cap=1` + 成功丢下一条 ⇒ 净 ≈1 条/s），人扫 200ms 一拍（本仓 tick；
    /// oracle 是 50ms 定时器 + `>200ms` 门 ≈250ms，同量级）⇒ ≈10s 阈值内绝大多数轮不到 ⇒
    /// 大批 `FailCount-50` 记失败。
    #[test]
    fn faithful_single_dequeue_reproduces_failcount_starvation() {
        const N: i32 = 1000;
        let mut queue = QueryQueue::new();
        let mut opens = OpenProcessor::<i32>::new();
        let mut replies: HashMap<i32, u8> = HashMap::new();
        for qid in 0..N {
            queue.enqueue(qid, 0);
            opens.add(qid, qid);
            replies.insert(qid, 1); // DB 全部就绪（最有利情形），瓶颈完全在提升侧
        }
        let mut loaded: HashMap<i32, u8> = HashMap::new();
        let mut failures = 0u32;
        let mut entered = 0u32;
        // 50ms 步进，跑 30s：读档每 10 步（500ms）调用一次；人扫每步进调用（模块内部 >200ms 门）。
        for step in 0..=600i64 {
            let t = step * 50;
            if step % 10 == 0 {
                let promoted =
                    queue.process(QueueMode::FAITHFUL, t, |qid| replies.remove(&qid), |_| {});
                for (qid, v) in promoted {
                    loaded.insert(qid, v);
                }
            }
            let done = opens.process(t, |qid| loaded.remove(&qid), |_, _| failures += 1);
            entered += u32::try_from(done.len()).expect("1000 < u32");
        }
        assert!(
            entered + failures <= u32::try_from(N).expect("1000 < u32"),
            "人要么进要么失败（不重复计）：entered={entered} failures={failures}"
        );
        assert!(
            failures >= 800,
            "忠实档必须大批失败（oracle 991/1000 同型）：failures={failures} entered={entered}"
        );
        assert!(
            queue.given_up_count() == 0,
            "30s 内还不到 QueryCount-60 放弃（oracle 每 500ms 才出队一次）：given_up={}",
            queue.given_up_count()
        );
        eprintln!(
            "T1 faithful(1000 在途/30s): entered={entered} failures={failures} still_queued={}",
            queue.len()
        );
    }

    /// 红牙 T2：**容量档消除失败模式**——同样 1000 在途、回包全部就绪，per-tick 排空 ⇒ 0 失败、
    /// 一个 200ms 扫内全部提升/开人。
    #[test]
    fn capacity_drain_all_clears_1000_in_flight() {
        const N: i32 = 1000;
        let mut queue = QueryQueue::new();
        let mut opens = OpenProcessor::<i32>::new();
        let mut replies: HashMap<i32, u8> = HashMap::new();
        for qid in 0..N {
            queue.enqueue(qid, 0);
            opens.add(qid, qid);
            replies.insert(qid, 1);
        }
        let mut loaded: HashMap<i32, u8> = HashMap::new();
        let mut failures = 0u32;
        let mut entered = 0u32;
        let promoted = queue.process(QueueMode::CAPACITY, 0, |qid| replies.remove(&qid), |_| {});
        for (qid, v) in promoted {
            loaded.insert(qid, v);
        }
        let done = opens.process(0, |qid| loaded.remove(&qid), |_, _| failures += 1);
        entered += u32::try_from(done.len()).expect("1000 < u32");
        assert_eq!(failures, 0, "容量档不得有 FailCount-50 失败");
        assert_eq!(
            entered,
            u32::try_from(N).expect("1000 < u32"),
            "一个扫内全开人"
        );
        eprintln!("T2 capacity(1000 在途/1 拍): entered={entered} failures={failures}");
        assert_eq!(queue.len(), 0);
        assert_eq!(
            queue.dropped_by_success_count(),
            0,
            "容量档不复刻成功丢一条"
        );
    }

    /// 忠实档 vs 容量档的「成功丢下一条」对照（把 oracle 双出队 bug 钉成可见行为）。
    ///
    /// `process` 的一次调用 = oracle `ProcessQueryQueue` 的一次调用（500ms 一拍）：忠实档每次
    /// 只出队 1 条，成功后**再**丢 1 条（`PlayerDataService.cs:150-160`）；容量档一次排空、不丢。
    #[test]
    fn oracle_double_dequeue_drops_one_pending_per_success() {
        // 忠实档：3 条、调用三次 —— 第 1 拍提升 A 丢 B，第 2 拍提升 C，第 3 拍空。
        let mut q = QueryQueue::new();
        for qid in 0..3 {
            q.enqueue(qid, 0);
        }
        let first = q.process(QueueMode::FAITHFUL, 0, |qid| Some::<u8>(qid as u8), |_| {});
        assert_eq!(
            first.len(),
            1,
            "忠实档一拍只提升 1 条（oracle 单次 TryDequeue）"
        );
        assert_eq!(q.dropped_by_success_count(), 1, "成功支再丢 1 条（双出队）");
        let second = q.process(QueueMode::FAITHFUL, 0, |qid| Some::<u8>(qid as u8), |_| {});
        assert_eq!(second.len(), 1, "第 2 拍提升被压后的那条");
        assert!(q.is_empty(), "3 条 → 提升 2、丢 1（A 提升/B 丢/C 提升）");

        // 容量档：同一初始状态一次调用全出队、不丢。
        let mut q = QueryQueue::new();
        for qid in 0..3 {
            q.enqueue(qid, 0);
        }
        let promoted = q.process(QueueMode::CAPACITY, 0, |qid| Some::<u8>(qid as u8), |_| {});
        assert_eq!(promoted.len(), 3, "容量档一次排空");
        assert_eq!(q.dropped_by_success_count(), 0, "容量档不复刻成功丢一条");
    }

    /// miss 回队尾轮询 + QueryCount 递增（oracle `:157-161`）。
    #[test]
    fn miss_requeues_to_tail_and_increments_query_count() {
        let mut q = QueryQueue::new();
        q.enqueue(10, 0);
        q.enqueue(20, 0);
        let p = q.process(
            QueueMode {
                drain_cap: 1,
                drop_next_on_success: false,
            },
            0,
            |_| None::<u8>,
            |_| {},
        );
        assert!(p.is_empty());
        assert_eq!(
            q.snapshot(),
            vec![(20, 0), (10, 1)],
            "miss ⇒ 回队尾且 QueryCount+1"
        );
        let p = q.process(
            QueueMode {
                drain_cap: 2,
                drop_next_on_success: false,
            },
            0,
            |qid| (qid == 20).then_some(9u8),
            |_| {},
        );
        assert_eq!(p, vec![(20, 9)], "轮询后命中 20");
        assert_eq!(q.snapshot(), vec![(10, 2)], "10 第二次 miss ⇒ 计数 2");
    }

    /// 容量档**单拍每条只处理一次**：无回包时不得在同一个 `process` 调用里把同一条反复轮询
    /// 到 `QueryCount>=60` 而立刻放弃（该 bug 曾让容量档在回包未到时秒弃所有取档）。
    #[test]
    fn capacity_processes_each_pending_once_per_call_without_spinning_to_give_up() {
        let mut q = QueryQueue::new();
        for qid in 0..3 {
            q.enqueue(qid, 0);
        }
        let mut gave_up = 0u32;
        let p = q.process(QueueMode::CAPACITY, 0, |_| None::<u8>, |_| gave_up += 1);
        assert!(p.is_empty());
        assert_eq!(gave_up, 0, "无回包不得在同一拍触发 QueryCount-60 放弃");
        assert_eq!(
            q.snapshot(),
            vec![(0, 1), (1, 1), (2, 1)],
            "每条 miss 每拍只 +1（回队尾后本拍不再碰）"
        );
        let _ = q.process(QueueMode::CAPACITY, 200, |_| None::<u8>, |_| gave_up += 1);
        assert_eq!(q.snapshot(), vec![(0, 2), (1, 2), (2, 2)], "第二拍再 +1");
        assert_eq!(gave_up, 0);
    }

    /// `QueryCount >= 60` ⇒ 放弃（丢弃 + 回调；oracle `:139-143`）。
    #[test]
    fn query_count_60_gives_up() {
        let mut q = QueryQueue::new();
        q.enqueue(7, 0);
        let mut gave_up = Vec::new();
        for _ in 0..70 {
            let p = q.process(
                QueueMode::FAITHFUL,
                0, // 时钟冻结：放弃只由 QueryCount 决定（oracle 计数口径）
                |_| None::<u8>,
                |qid| gave_up.push(qid),
            );
            assert!(p.is_empty());
            if !gave_up.is_empty() {
                break;
            }
        }
        assert_eq!(gave_up, vec![7], "第 61 次出队（count=60）放弃");
        assert!(q.is_empty(), "放弃即丢弃、不回队");
        assert_eq!(q.given_up_count(), 1);
    }

    /// 开人扫描返回**待开人插入序**（oracle `LoadPlayList` 扫描序），与回包到达序无关：
    /// 数据映射里就算后进的先有数据，也按插入序返回。
    #[test]
    fn open_scan_returns_insertion_order_not_reply_order() {
        let mut opens = OpenProcessor::<i32>::new();
        opens.add(10, 100);
        opens.add(11, 101);
        opens.add(12, 102);
        let mut loaded: HashMap<i32, u8> = HashMap::new();
        // 只给 100 和 102 数据；101 miss。
        loaded.insert(100, 1);
        loaded.insert(102, 3);
        let entered = opens.process(0, |qid| loaded.remove(&qid), |_, _| {});
        assert_eq!(
            entered,
            vec![(10, 100, 1u8), (12, 102, 3u8)],
            "按插入序返回（10 → 12），不是按数据可用序"
        );
        assert_eq!(
            opens.fail_counts(),
            vec![1],
            "101 miss ⇒ FailCount 1 且留队"
        );
    }

    /// `FailCount` 49/50 边界 + 「先判失败后取数据」顺序（oracle `:501-513`）。
    #[test]
    fn fail_count_boundary_and_order() {
        let mut opens = OpenProcessor::<i32>::new();
        opens.add_with_fail_count(1, 100, 49);
        opens.add_with_fail_count(2, 200, 50);
        let mut failed = Vec::new();
        // 本拍数据都没到（oracle 的最坏情形）：49 的只 +1，50 的直接失败并摘除。
        let done = opens.process(0, |_| None::<u8>, |key, _| failed.push(*key));
        assert!(done.is_empty());
        assert_eq!(failed, vec![2], "50 的那条即便（将来）数据到达也按失败处理");
        assert_eq!(opens.len(), 1, "49→50 仍留队");
        assert_eq!(opens.fail_counts(), vec![50]);
        // 下一拍（>200ms）50 ⇒ 失败；此时即便数据已到也先走失败判据。
        let mut failed2 = Vec::new();
        let done2 = opens.process(201, |_| Some(1u8), |key, _| failed2.push(*key));
        assert!(done2.is_empty(), "先判失败，不再取数据");
        assert_eq!(failed2, vec![1], "下一拍 50 ⇒ 失败");
        assert!(opens.is_empty());
    }

    /// 牙①（卡 `openmir2-fetch-giveup-cadence-mismatch`）：**合成慢回包 20s**——容量档 200ms 一拍
    /// 连续 100 拍（=20s）不得放弃；回包在此后到达必须被提升。
    ///
    /// 变异（容量档判据改回 `query_count >= 60`）⇒ 第 61 拍（≈12.2s）即放弃，本牙红。
    #[test]
    fn capacity_slow_reply_20s_survives_past_60_calls() {
        let mut q = QueryQueue::new();
        q.enqueue(42, 0);
        let mut gave_up = Vec::new();
        for tick in 1..=100i64 {
            let p = q.process(
                QueueMode::CAPACITY,
                tick * 200,
                |_| None::<u8>,
                |qid| {
                    gave_up.push(qid);
                },
            );
            assert!(p.is_empty());
            assert!(
                gave_up.is_empty(),
                "20s < 30s 墙钟预算，不得放弃（拍数判据会在第 61 拍 ≈12s 放弃）；tick={tick}"
            );
        }
        assert_eq!(q.len(), 1, "20s 内一直在途");
        let p = q.process(
            QueueMode::CAPACITY,
            20_000,
            |qid| Some(qid as u8),
            |qid| {
                gave_up.push(qid);
            },
        );
        assert_eq!(
            p,
            vec![(42, 42u8)],
            "20s 到达的回包必须被提升（wF-02 818 条误弃的正面）"
        );
        assert!(q.is_empty());
        assert!(gave_up.is_empty());
    }

    /// 牙②：**回包恰在预算边界**——elapsed=29_999ms 照常取回包；elapsed=30_000ms 放弃且**先判后取**
    /// （同 oracle `:139`，take 不被调用）。
    #[test]
    fn capacity_budget_boundary_gives_up_before_take() {
        let mut q = QueryQueue::new();
        q.enqueue(1, 1_000);
        let mut takes = 0u32;
        let p = q.process(
            QueueMode::CAPACITY,
            30_999,
            |qid| {
                takes += 1;
                Some(qid as u8)
            },
            |_| {},
        );
        assert_eq!(p, vec![(1, 1u8)], "elapsed=29_999ms < 30_000 ⇒ 照常提升");
        assert_eq!(takes, 1);

        let mut q = QueryQueue::new();
        q.enqueue(2, 1_000);
        let mut takes = 0u32;
        let mut gave_up = Vec::new();
        let p = q.process(
            QueueMode::CAPACITY,
            31_000, // elapsed == GIVEUP_BUDGET_MS（边界含在内）
            |qid| {
                takes += 1;
                Some(qid as u8)
            },
            |qid| gave_up.push(qid),
        );
        assert!(p.is_empty(), "边界到达即放弃，即便回包已在表里");
        assert_eq!(takes, 0, "放弃判据先于 take（oracle 先判后取）");
        assert_eq!(gave_up, vec![2]);
        assert!(q.is_empty(), "放弃即丢弃、不回队");
    }

    /// 牙③（红对照）：**忠实档 60 次放弃语义不变**——墙钟远超 30s 也只看 `QueryCount`。
    #[test]
    fn faithful_gives_up_on_count_even_far_past_wall_budget() {
        let mut q = QueryQueue::new();
        q.enqueue(9, 0);
        let mut gave_up = Vec::new();
        for i in 0..70i64 {
            let p = q.process(
                QueueMode::FAITHFUL,
                1_000_000_000 + i, // 墙钟 10^9ms ≫ 30s
                |_| None::<u8>,
                |qid| gave_up.push(qid),
            );
            assert!(p.is_empty());
            if !gave_up.is_empty() {
                break;
            }
        }
        assert_eq!(
            gave_up,
            vec![9],
            "faithful 档只在 QueryCount>=60（第 61 拍）放弃，墙钟不参与"
        );
        assert_eq!(q.given_up_count(), 1);
        assert!(q.is_empty());
    }
}
