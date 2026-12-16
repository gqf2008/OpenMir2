//! **卡 `openmir2-dbsrv-fetch-promotion-throughput`**：取档提升（fetch promotion）状态机。
//!
//! 逐条对照 C# oracle：
//! - `PlayerDataService.ProcessQueryQueue`（`src/GameSrv/Services/PlayerDataService.cs:136-166`）：
//!   每次调用只 `TryDequeue` **一条**；`GetDataSrvMessage` 命中 ⇒ 提升进 `LoadPlayDataMap`，miss ⇒
//!   `QueryCount++` 后**回队尾轮询**；`QueryCount >= 60` ⇒ `LogService.Warn("超过最大查询次数,放弃此次保存.")`
//!   并**丢弃**（`:139`）。
//! - `WorldServer.ProcessHumans`（`src/GameSrv/Word/WorldServer.cs:594-632`）：每 `>200ms`（`:600`，外层
//!   `UserProcessor` 是 50ms 定时器）扫一遍待开人列表；`FailCount >= 50`（`:619`）⇒
//!   `LogService.Warn("获取玩家数据[{ChrName}]失败.")`（`:621`）并踢；`GetPlayData` miss ⇒ `FailCount++`；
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

use std::collections::{HashSet, VecDeque};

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

/// `QueryProcessList`（`PlayerDataService.cs:16`）的纯状态机。
///
/// 提升目标（`LoadPlayDataMap`）不在这里：`process` 把「命中的 `(query_id, T)`」交还调用方
/// （宿主放进提升表；测试用 `T` 模拟回包）。`T` 由调用方的 `take_reply` 闭包决定。
#[derive(Debug)]
pub struct QueryQueue {
    queue: VecDeque<PendingQuery>,
    /// `QueryCount >= 60` 放弃的条数（oracle 只打日志，这里计数 + 回调供宿主打同一行）。
    given_up: u64,
    /// 成功支「丢下一条」的条数（忠实档才会涨；容量档恒 0）。
    dropped_by_success: u64,
    /// 容量档墙钟放弃预算（ms）：默认 [`GIVEUP_BUDGET_MS`]（30s）；T-342 允许宿主按
    /// `MIR2_FETCH_GIVEUP_BUDGET_MS` 覆盖（默认不变）。忠实档不读它（仍按 `QueryCount>=60`）。
    giveup_budget_ms: i64,
}

impl Default for QueryQueue {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            given_up: 0,
            dropped_by_success: 0,
            giveup_budget_ms: GIVEUP_BUDGET_MS,
        }
    }
}

impl QueryQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `LoadRcd` 成功后 `QueryProcessList.Enqueue(...)`（`PlayerDataService.cs:172-179`）。
    ///
    /// `now_ms` = 入队墙钟（宿主 `clock::now_ms()`），容量档放弃预算的起算点。
    /// 配置容量档 give-up 预算（ms）。`<=0` 忽略（保持原值）；忠实档判定不读本字段。
    pub fn set_giveup_budget_ms(&mut self, budget_ms: i64) {
        if budget_ms > 0 {
            self.giveup_budget_ms = budget_ms;
        }
    }

    pub fn enqueue(&mut self, query_id: i32, now_ms: i64) {
        self.queue.push_back(PendingQuery {
            query_id,
            query_count: 0,
            enqueued_ms: now_ms,
        });
    }

    /// T-346 LinkReset：只按 qid 集合移除队列条目（保持其余相对序、不计 given_up/dropped、
    /// 不触发任何回调），返回**实际移除的 query_id 集合（原队列序）**。
    pub fn remove_abandoned(&mut self, qids: &HashSet<i32>) -> Vec<i32> {
        if qids.is_empty() || self.queue.is_empty() {
            return Vec::new();
        }
        let mut kept = VecDeque::with_capacity(self.queue.len());
        let mut removed = Vec::new();
        while let Some(p) = self.queue.pop_front() {
            if qids.contains(&p.query_id) {
                removed.push(p.query_id);
            } else {
                kept.push_back(p);
            }
        }
        self.queue = kept;
        removed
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
    /// 兼容包装（保留原签名与行为；宿主生产已改调 [`Self::process_with_abandon`]，本包装供纯状态机
    /// 测试与旧调用面使用；`allow(dead_code)` 仅因生产二进制不再直接调用）。
    #[allow(dead_code)]
    pub fn process<T>(
        &mut self,
        mode: QueueMode,
        now_ms: i64,
        take_reply: impl FnMut(i32) -> Option<T>,
        on_give_up: impl FnMut(i32),
    ) -> Vec<(i32, T)> {
        self.process_with_abandon(mode, now_ms, take_reply, on_give_up, |_| {})
    }

    /// T-342：同 [`Self::process`]，另带 `on_abandon(qid)` —— **仅** faithful
    /// `drop_next_on_success` 丢弃下一条时调用，实参是被 `pop_front` 丢弃的那条条目的
    /// `query_id`（不是本轮成功提升的当前 qid）；give-up 只走 `on_give_up`。
    pub fn process_with_abandon<T>(
        &mut self,
        mode: QueueMode,
        now_ms: i64,
        mut take_reply: impl FnMut(i32) -> Option<T>,
        mut on_give_up: impl FnMut(i32),
        mut on_abandon: impl FnMut(i32),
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
                now_ms.saturating_sub(item.enqueued_ms) >= self.giveup_budget_ms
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
                    if mode.drop_next_on_success {
                        if let Some(dropped) = self.queue.pop_front() {
                            self.dropped_by_success += 1;
                            on_abandon(dropped.query_id);
                        }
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
    /// oracle `UserOpenInfo.FailCount`（`WorldServer.cs:619-628`）。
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

    /// 诊断读数（宿主 `ENTRY_TELEMETRY` 的 `opens_remaining_current` 用；测试亦用）。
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

    /// T-346 LinkReset：按 qid 集合移除待开人条目并按原序返回其 keys（不触发 FailCount 回调）。
    pub fn remove_by_qids(&mut self, qids: &HashSet<i32>) -> Vec<K> {
        if qids.is_empty() || self.opens.is_empty() {
            return Vec::new();
        }
        let mut kept = Vec::with_capacity(self.opens.len());
        let mut removed = Vec::new();
        for p in self.opens.drain(..) {
            if qids.contains(&p.query_id) {
                removed.push(p.key);
            } else {
                kept.push(p);
            }
        }
        self.opens = kept;
        removed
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

// ---------------------------------------------------------------------------
// T-342（B-14）：容量档取档请求准入背压（bounded in-flight load admission）
// ---------------------------------------------------------------------------

/// T-342（1d 勘误 `R3-ERRATA-FAILKICK-DEFINITION`）：FailCount kick 的宿主侧账本。
///
/// 分类**按终态配对、事件序无关**：每个 `FailCount kick`（opens 摘除）按其同 qid 查询在
/// QueryQueue 的最终去向着色：
/// - **`abandoned_fail_kick`**：查询最终以 give-up 离开（应答从未被 take；r3 实测「先踢后
///   give-up」4683；若预算更短导致「先 give-up 后踢」同归此类）；
/// - **`fail_count_kick_inflight`**：查询最终以 `take_reply == Some` 离开
///   （`same_tick_kick`：同 tick 先 take 后 kick；`orphan_reply`：kick 后应答到达 take 命中
///   但 opens 已无）。
///
/// 宿主接线（lib.rs `run_sim_loop`）：kick 在 `failed_opens` 循环调
/// [`KickBook::classify_fail_kick`]，give-up 在 `given_up_now` 循环调
/// [`KickBook::on_give_up`]，孤儿应答在 promoted 循环 orphan 分支调
/// [`KickBook::on_orphan_take`]。kick 时先暂记 inflight；give-up 定色时从 inflight 归位到
/// abandoned ⇒ 守恒 `fail_count_kick = fail_count_kick_inflight + abandoned_fail_kick`
/// 恒成立（含未定色的挂起期间）。每个 qid 恰归类一次，两个集合离开时清空（无泄漏）。
#[derive(Debug, Default)]
pub struct KickBook {
    /// 已 kick、其 QueryQueue 条目尚未离开（等 take_reply / give-up 定色）。
    kicked_qids: HashSet<i32>,
    /// 先 give-up 后尚未 kick（逆序场景）：kick 时归 abandoned 并移除。
    given_up_qids: HashSet<i32>,
    kicked_total: u64,
    inflight_total: u64,
    abandoned_total: u64,
    same_tick_total: u64,
    orphan_total: u64,
}

/// [`KickBook::classify_fail_kick`] 的宿主动作（决定 `ENTRY_TELEMETRY` 记账）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KickAction {
    /// 同 tick 先 take 后 kick：`same_tick_kick++` 且计入 `fail_count_kick_inflight`。
    SameTick,
    /// 先 kick 后定色（r3 默认序）：暂计入 `fail_count_kick_inflight`，等该 qid 的
    /// QueryQueue 条目以 take（保持 inflight）或 give-up（归位 abandoned）离开。
    InflightPending,
    /// 反向序（先 give-up 后 kick）：直接归 `abandoned_fail_kick`（不进 inflight）。
    AbandonedAfterGiveUp,
}

/// [`KickBook::on_give_up`] 的宿主动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiveUpAction {
    /// 尚未 kick（或不会再 kick）：若 opens 仍在则记入 `given_up_qids`，等后续 kick 归
    /// abandoned；否则直接丢弃（不留集合）。
    GivenUp,
    /// 该 qid 已被 kick：归 `abandoned_fail_kick` 并从 `fail_count_kick_inflight` 归位。
    AbandonedAfterKick,
}

#[allow(dead_code)] // 计数器/集合 getter 供测试与诊断（生产记账走 telemetry action）
impl KickBook {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// FailCount kick（宿主 `failed_opens` 循环；每次 kick 恰调一次）。
    pub fn classify_fail_kick(&mut self, qid: i32, promoted_this_tick: bool) -> KickAction {
        self.kicked_total += 1;
        if self.given_up_qids.remove(&qid) {
            self.abandoned_total += 1;
            KickAction::AbandonedAfterGiveUp
        } else if promoted_this_tick {
            self.same_tick_total += 1;
            self.inflight_total += 1;
            KickAction::SameTick
        } else {
            self.kicked_qids.insert(qid);
            self.inflight_total += 1;
            KickAction::InflightPending
        }
    }

    /// QueryQueue give-up 离开点（宿主 `given_up_now` 循环；容量档每次 give-up 恰调一次）。
    /// `opens_present` = 该 qid 仍在 `w.opens`（反向序时它之后还会被 FailCount kick）。
    pub fn on_give_up(&mut self, qid: i32, opens_present: bool) -> GiveUpAction {
        if self.kicked_qids.remove(&qid) {
            self.abandoned_total += 1;
            self.inflight_total = self.inflight_total.saturating_sub(1);
            GiveUpAction::AbandonedAfterKick
        } else {
            if opens_present {
                self.given_up_qids.insert(qid);
            }
            GiveUpAction::GivenUp
        }
    }

    /// promoted take_reply 命中但 `opens.find(qid).is_none()`（孤儿应答分支）：该 qid 若曾
    /// 被 kick（挂起集成员），其终态为 take ⇒ 保持 `fail_count_kick_inflight` 并清挂起。
    pub fn on_orphan_take(&mut self, qid: i32) -> bool {
        self.orphan_total += 1;
        self.kicked_qids.remove(&qid)
    }

    #[cfg(test)]
    #[must_use]
    pub fn kicked_total(&self) -> u64 {
        self.kicked_total
    }

    #[cfg(test)]
    #[must_use]
    pub fn inflight_total(&self) -> u64 {
        self.inflight_total
    }

    #[cfg(test)]
    #[must_use]
    pub fn abandoned_total(&self) -> u64 {
        self.abandoned_total
    }

    #[cfg(test)]
    #[must_use]
    pub fn same_tick_total(&self) -> u64 {
        self.same_tick_total
    }

    #[cfg(test)]
    #[must_use]
    pub fn orphan_total(&self) -> u64 {
        self.orphan_total
    }

    /// `(kicked_qids, given_up_qids)` 当前长度（无泄漏检查：终态应为 `(0, 0)`）。
    #[cfg(test)]
    #[must_use]
    pub fn pending_len(&self) -> (usize, usize) {
        (self.kicked_qids.len(), self.given_up_qids.len())
    }
    /// T-346 LinkReset 终态配对：输入 qids 按稳定升序处理；
    /// `kicked_qids` 命中 ⇒ `inflight_total-=1, abandoned_total+=1` 并返回该 qid；
    /// `given_up_qids` 命中 ⇒ 仅摘除（不计新 given_up）；其余 no-op；
    /// 不改 `kicked_total`/`same_tick_total`/`orphan_total`；不触碰既有两个集合之外数据。
    pub fn retire_link_reset(&mut self, qids: &HashSet<i32>) -> Vec<i32> {
        let mut ordered: Vec<i32> = qids.iter().copied().collect();
        ordered.sort_unstable();
        let mut retired_kicked = Vec::new();
        for qid in ordered {
            if self.kicked_qids.remove(&qid) {
                self.inflight_total = self.inflight_total.saturating_sub(1);
                self.abandoned_total += 1;
                retired_kicked.push(qid);
            } else {
                let _ = self.given_up_qids.remove(&qid);
            }
        }
        retired_kicked
    }
}

/// 容量档准入默认在途槽（`MIR2_FETCH_LOAD_INFLIGHT` 缺省/非法/<=0 回落）。
pub const DEFAULT_LOAD_INFLIGHT: usize = 8;

/// 容量档 load admission 配置（纯值；env 读取只在容量档 `for_mode`/`from_lookup` 里做）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdmissionConfig {
    /// 在途槽上限 N（已 dispatch、尚未离开 QueryQueue 的请求数）。
    pub max_in_flight: usize,
    /// 容量档 give-up 墙钟预算（ms）；默认 30_000。
    pub giveup_budget_ms: i64,
    /// 可选 admission 等待硬上限（ms）；0 = 关闭（仅观测 `wait_ms_max`）。
    pub admission_max_wait_ms: i64,
}

impl Default for AdmissionConfig {
    fn default() -> Self {
        Self {
            max_in_flight: DEFAULT_LOAD_INFLIGHT,
            giveup_budget_ms: GIVEUP_BUDGET_MS,
            admission_max_wait_ms: 0,
        }
    }
}

impl AdmissionConfig {
    pub const ENV_LOAD_INFLIGHT: &'static str = "MIR2_FETCH_LOAD_INFLIGHT";
    pub const ENV_GIVEUP_BUDGET_MS: &'static str = "MIR2_FETCH_GIVEUP_BUDGET_MS";
    pub const ENV_ADMISSION_MAX_WAIT_MS: &'static str = "MIR2_FETCH_ADMISSION_MAX_WAIT_MS";

    /// 纯解析（测试用；不碰进程环境）：缺省/非法/越界回落默认。
    #[must_use]
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let def = Self::default();
        let pos_usize = |name: &str, fallback: usize| {
            lookup(name)
                .and_then(|v| v.trim().parse::<i64>().ok())
                .filter(|v| *v > 0)
                .map_or(fallback, |v| usize::try_from(v).unwrap_or(fallback))
        };
        let pos_i64 = |name: &str, fallback: i64| {
            lookup(name)
                .and_then(|v| v.trim().parse::<i64>().ok())
                .filter(|v| *v > 0)
                .unwrap_or(fallback)
        };
        Self {
            max_in_flight: pos_usize(Self::ENV_LOAD_INFLIGHT, def.max_in_flight),
            giveup_budget_ms: pos_i64(Self::ENV_GIVEUP_BUDGET_MS, def.giveup_budget_ms),
            admission_max_wait_ms: pos_i64(
                Self::ENV_ADMISSION_MAX_WAIT_MS,
                def.admission_max_wait_ms,
            ),
        }
    }

    /// 按档取配置：**faithful 不读 env**（直接返回默认值，发货/提升行为逐字不变）；容量档读 env。
    #[must_use]
    pub fn for_mode(mode: QueueMode) -> Self {
        Self::for_mode_lookup(mode, |k| std::env::var(k).ok())
    }

    /// 纯版本（测试注入 lookup）：faithful ⇒ 默认且**不调用 lookup**；容量 ⇒ 解析 lookup 值。
    #[must_use]
    pub fn for_mode_lookup(mode: QueueMode, lookup: impl Fn(&str) -> Option<String>) -> Self {
        if mode.is_faithful() {
            Self::default()
        } else {
            Self::from_lookup(lookup)
        }
    }
}

/// 准入队列里一条待 dispatch 的取档请求（未分配 qid、未建 opens/QueryQueue、不占槽）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedLoad<K> {
    pub key: K,
    pub arrival_ms: i64,
}

/// `LoadAdmission::pop_ready` 的结果。
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionPop<K> {
    /// 有槽且队首未超时 ⇒ 交给 host 立即 dispatch（成功后必须 `mark_dispatched(wait_ms)`）。
    Ready { key: K, wait_ms: i64 },
    /// 队首已超 `admission_max_wait_ms`（>0 时）⇒ host 踢人 + `AdmissionTimeout`（已计 failed/timeout）。
    Timeout { key: K, wait_ms: i64 },
    /// 无槽或队列空。
    Empty,
}

/// T-342 容量档准入 FIFO + 在途槽状态机（纯、可注入时钟；host 接线在 `lib.rs`）。
#[derive(Debug)]
pub struct LoadAdmission<K> {
    cfg: AdmissionConfig,
    fifo: VecDeque<QueuedLoad<K>>,
    in_flight: usize,
    in_flight_max: usize,
    wait_ms_max: i64,
    enqueued_total: u64,
    dispatched_total: u64,
    cancelled_total: u64,
    failed_total: u64,
    disconnected_kicks_total: u64,
    send_fail_total: u64,
    timeout_total: u64,
}

#[allow(dead_code)] // 测试/诊断 getter 在非 test 构建不消耗（host 只直接读字段级 gauge 函数）
impl<K> LoadAdmission<K> {
    #[must_use]
    pub fn new(cfg: AdmissionConfig) -> Self {
        Self {
            cfg,
            fifo: VecDeque::new(),
            in_flight: 0,
            in_flight_max: 0,
            wait_ms_max: 0,
            enqueued_total: 0,
            dispatched_total: 0,
            cancelled_total: 0,
            failed_total: 0,
            disconnected_kicks_total: 0,
            send_fail_total: 0,
            timeout_total: 0,
        }
    }

    #[must_use]
    pub fn config(&self) -> AdmissionConfig {
        self.cfg
    }

    /// 入队（logon 到达且容量档已连接）：不占槽、不分配 qid。
    pub fn enqueue(&mut self, key: K, now_ms: i64) {
        self.fifo.push_back(QueuedLoad {
            key,
            arrival_ms: now_ms,
        });
        self.enqueued_total += 1;
    }

    #[must_use]
    pub fn slot_available(&self) -> bool {
        self.in_flight < self.cfg.max_in_flight
    }

    /// 弹队首准备 dispatch：超时上限优先（>0 且 wait>=cap ⇒ Timeout，已计 failed/timeout）；否则有槽才 Ready。
    pub fn pop_ready(&mut self, now_ms: i64) -> AdmissionPop<K> {
        let Some(front) = self.fifo.front() else {
            return AdmissionPop::Empty;
        };
        let wait_ms = now_ms.saturating_sub(front.arrival_ms).max(0);
        if self.cfg.admission_max_wait_ms > 0 && wait_ms >= self.cfg.admission_max_wait_ms {
            let Some(q) = self.fifo.pop_front() else {
                return AdmissionPop::Empty;
            };
            self.timeout_total += 1;
            self.failed_total += 1;
            if wait_ms > self.wait_ms_max {
                self.wait_ms_max = wait_ms;
            }
            return AdmissionPop::Timeout {
                key: q.key,
                wait_ms,
            };
        }
        if self.in_flight >= self.cfg.max_in_flight {
            return AdmissionPop::Empty;
        }
        let Some(q) = self.fifo.pop_front() else {
            return AdmissionPop::Empty;
        };
        AdmissionPop::Ready {
            key: q.key,
            wait_ms,
        }
    }

    /// T-344（R7 §2.3 / §4.4）：带 busy 谓词的队首选择（不改变 `pop_ready` 既有语义）。
    ///
    /// - busy 条目原位保留、不改 `arrival_ms`、不占槽、不阻塞后续非 busy 条目；
    /// - 仅对被选中的非 busy 条目评估 `admission_max_wait_ms` 超时（busy 期间不计超时/不踢，
    ///   其等待时钟照常数累积，变为非 busy 被选中时若已超限则按 Timeout 移除）；
    /// - 无槽时保持原 `pop_ready` 对“队首非 busy”的超时先判，否则 Empty；
    /// - 全 busy 返回 Empty 且无任何队列变更；队列守恒保持。
    pub fn pop_ready_skipping(
        &mut self,
        now_ms: i64,
        mut is_busy: impl FnMut(&K) -> bool,
    ) -> AdmissionPop<K> {
        let Some(front) = self.fifo.front() else {
            return AdmissionPop::Empty;
        };
        let front_wait = now_ms.saturating_sub(front.arrival_ms).max(0);
        let front_busy = is_busy(&front.key);
        if !front_busy
            && self.cfg.admission_max_wait_ms > 0
            && front_wait >= self.cfg.admission_max_wait_ms
        {
            let Some(q) = self.fifo.pop_front() else {
                return AdmissionPop::Empty;
            };
            self.timeout_total += 1;
            self.failed_total += 1;
            if front_wait > self.wait_ms_max {
                self.wait_ms_max = front_wait;
            }
            return AdmissionPop::Timeout {
                key: q.key,
                wait_ms: front_wait,
            };
        }
        if self.in_flight >= self.cfg.max_in_flight {
            return AdmissionPop::Empty;
        }
        let Some(idx) = self.fifo.iter().position(|q| !is_busy(&q.key)) else {
            return AdmissionPop::Empty;
        };
        let wait_ms = now_ms.saturating_sub(self.fifo[idx].arrival_ms).max(0);
        if self.cfg.admission_max_wait_ms > 0 && wait_ms >= self.cfg.admission_max_wait_ms {
            let Some(q) = self.fifo.remove(idx) else {
                return AdmissionPop::Empty;
            };
            self.timeout_total += 1;
            self.failed_total += 1;
            if wait_ms > self.wait_ms_max {
                self.wait_ms_max = wait_ms;
            }
            return AdmissionPop::Timeout {
                key: q.key,
                wait_ms,
            };
        }
        let Some(q) = self.fifo.remove(idx) else {
            return AdmissionPop::Empty;
        };
        AdmissionPop::Ready {
            key: q.key,
            wait_ms,
        }
    }

    /// dispatch 的 `req_tx.send` 成功：取槽 + 计数。
    pub fn mark_dispatched(&mut self, wait_ms: i64) {
        self.in_flight += 1;
        if self.in_flight > self.in_flight_max {
            self.in_flight_max = self.in_flight;
        }
        if wait_ms > self.wait_ms_max {
            self.wait_ms_max = wait_ms;
        }
        self.dispatched_total += 1;
    }

    /// dispatch 的 `req_tx.send` 失败：未取槽（不 touch in_flight），计 failed/send_fail。
    pub fn mark_send_fail(&mut self) {
        self.failed_total += 1;
        self.send_fail_total += 1;
    }

    /// DB 断链：admission FIFO 整队排空踢出（不占槽、不建 opens/QueryQueue）。
    pub fn drain_disconnected(&mut self) -> Vec<K> {
        let keys: Vec<K> = self.fifo.drain(..).map(|q| q.key).collect();
        let n = keys.len() as u64;
        self.failed_total += n;
        self.disconnected_kicks_total += n;
        keys
    }

    /// 断线取消：按 socket 摘除未 dispatch 的条目（不占槽）。
    pub fn cancel_socket(&mut self, socket_id: i32, socket_of: impl Fn(&K) -> i32) -> usize {
        let before = self.fifo.len();
        self.fifo.retain(|q| socket_of(&q.key) != socket_id);
        let removed = before - self.fifo.len();
        self.cancelled_total += removed as u64;
        removed
    }

    /// 槽单次归还（host 在 QueryQueue 离开点：take_reply==Some 或 given_up 各调一次）。
    pub fn release_slot(&mut self) {
        if self.in_flight > 0 {
            self.in_flight -= 1;
        }
    }

    #[must_use]
    pub fn queued_current(&self) -> usize {
        self.fifo.len()
    }

    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    #[must_use]
    pub fn in_flight_max(&self) -> usize {
        self.in_flight_max
    }

    #[must_use]
    pub fn wait_ms_max(&self) -> i64 {
        self.wait_ms_max
    }

    #[must_use]
    pub fn enqueued_total(&self) -> u64 {
        self.enqueued_total
    }

    #[must_use]
    pub fn dispatched_total(&self) -> u64 {
        self.dispatched_total
    }

    #[must_use]
    pub fn cancelled_total(&self) -> u64 {
        self.cancelled_total
    }

    #[must_use]
    pub fn failed_total(&self) -> u64 {
        self.failed_total
    }

    #[must_use]
    pub fn disconnected_kicks_total(&self) -> u64 {
        self.disconnected_kicks_total
    }

    #[must_use]
    pub fn send_fail_total(&self) -> u64 {
        self.send_fail_total
    }

    #[must_use]
    pub fn timeout_total(&self) -> u64 {
        self.timeout_total
    }

    /// 守恒式（§3.1）：`enqueued = queued_current + cancelled + failed + dispatched`。
    #[must_use]
    pub fn conservation_ok(&self) -> bool {
        self.enqueued_total
            == self.queued_current() as u64
                + self.cancelled_total
                + self.failed_total
                + self.dispatched_total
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
    // ------------------------------------------------------------------
    // T-342（B-14）新增牙：admission 状态机 / 配置 / 守恒
    // ------------------------------------------------------------------

    fn env_lookup<'a>(
        map: &'a [(&'static str, &'static str)],
    ) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            map.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        }
    }

    /// N5a（配置解析）：缺省 = 8 / 30000 / 0；合法正整数生效；非法/≤0 回落默认；
    /// **faithful 不读 env**（lookup 返回覆盖值也不生效）。
    #[test]
    fn admission_config_defaults_parsing_and_faithful_not_reading_env() {
        let d = AdmissionConfig::default();
        assert_eq!(
            (d.max_in_flight, d.giveup_budget_ms, d.admission_max_wait_ms),
            (8, 30_000, 0)
        );
        let over = [
            (AdmissionConfig::ENV_LOAD_INFLIGHT, "12"),
            (AdmissionConfig::ENV_GIVEUP_BUDGET_MS, "45000"),
            (AdmissionConfig::ENV_ADMISSION_MAX_WAIT_MS, "60000"),
        ];
        let c = AdmissionConfig::from_lookup(env_lookup(&over));
        assert_eq!(
            (c.max_in_flight, c.giveup_budget_ms, c.admission_max_wait_ms),
            (12, 45_000, 60_000)
        );
        let bad = [
            (AdmissionConfig::ENV_LOAD_INFLIGHT, "abc"),
            (AdmissionConfig::ENV_GIVEUP_BUDGET_MS, "0"),
            (AdmissionConfig::ENV_ADMISSION_MAX_WAIT_MS, "-5"),
        ];
        assert_eq!(AdmissionConfig::from_lookup(env_lookup(&bad)), d);
        let zero_n = [(AdmissionConfig::ENV_LOAD_INFLIGHT, "-1")];
        assert_eq!(
            AdmissionConfig::from_lookup(env_lookup(&zero_n)).max_in_flight,
            8
        );
        // faithful：即使 env 值合法有效也不读（返回默认）
        assert_eq!(
            AdmissionConfig::for_mode_lookup(QueueMode::FAITHFUL, env_lookup(&over)),
            d
        );
        assert_eq!(
            AdmissionConfig::for_mode_lookup(QueueMode::CAPACITY, env_lookup(&over)).max_in_flight,
            12
        );
    }

    /// N5b：容量档 give-up 预算可配（`set_giveup_budget_ms`），faithful 仍按 60 次计数不受影响。
    #[test]
    fn query_queue_giveup_budget_override_and_faithful_count_unchanged() {
        let mut q = QueryQueue::new();
        q.set_giveup_budget_ms(5_000);
        q.enqueue(1, 0);
        let mut given = Vec::new();
        let p = q.process(
            QueueMode::CAPACITY,
            4_999,
            |_| None::<u8>,
            |id| given.push(id),
        );
        assert!(p.is_empty() && given.is_empty(), "未到 5s 不放弃");
        let p = q.process(
            QueueMode::CAPACITY,
            5_000,
            |_| None::<u8>,
            |id| given.push(id),
        );
        assert!(p.is_empty() && given == vec![1], "到 5s 墙钟 ⇒ 放弃");
        // faithful 不受 giveup_budget_ms 影响：仍按 QueryCount>=60
        let mut fq = QueryQueue::new();
        fq.set_giveup_budget_ms(1);
        fq.enqueue(2, 0);
        let mut fgiven = Vec::new();
        let _ = fq.process(QueueMode::FAITHFUL, 1, |_| None::<u8>, |id| fgiven.push(id));
        assert!(fgiven.is_empty(), "faithful 不按墙钟预算放弃");
        let mut last = Vec::new();
        for _ in 0..70 {
            last = Vec::new();
            let _ = fq.process(
                QueueMode::FAITHFUL,
                10_000,
                |_| None::<u8>,
                |id| last.push(id),
            );
            if !last.is_empty() {
                break;
            }
        }
        assert_eq!(last, vec![2], "faithful 在 QueryCount>=60 放弃");
    }

    /// N1（根因牙）：容量档 N=8 + 50/s logon + DB 8.5/s（118ms/条）模拟 5000 档——
    /// 全部提升进世界、0 FailCount kick、0 given-up、in_flight 峰值 ≤8、守恒成立。
    #[test]
    fn admission_capacity_sim_5000_all_enter_no_kick_no_giveup_within_bound() {
        const TOTAL: i32 = 5000;
        const MAXN: usize = 8;
        const DB_PER_MS: i64 = 118;
        let cfg = AdmissionConfig {
            max_in_flight: MAXN,
            giveup_budget_ms: 30_000,
            admission_max_wait_ms: 0,
        };
        let mut adm: LoadAdmission<i32> = LoadAdmission::new(cfg);
        let mut queue = QueryQueue::new();
        queue.set_giveup_budget_ms(cfg.giveup_budget_ms);
        let mut opens = OpenProcessor::<i32>::new();
        let mut loaded: std::collections::HashMap<i32, u8> = std::collections::HashMap::new();
        let mut pending_replies: Vec<(i64, i32)> = Vec::new();
        let mut next_db_free: i64 = 0;
        let mut next_qid: i32 = 0;
        let mut next_load: i32 = 0;
        let mut entered = 0u32;
        let mut fail_kick = 0u32;
        let mut given_up_total = 0u32;
        let mut reply_taken_total = 0u32;
        let mut t = 0i64;
        let mut guard = 0;
        while (entered < TOTAL as u32 || next_load < TOTAL) && guard < 5000 {
            guard += 1;
            // arrivals: 50/s ⇒ 20ms 一个；在 tick 边界前入队
            while next_load < TOTAL && i64::from(next_load) * 20 <= t {
                adm.enqueue(next_load, i64::from(next_load) * 20);
                next_load += 1;
            }
            // 1) admission dispatch
            loop {
                match adm.pop_ready(t) {
                    AdmissionPop::Ready { key, wait_ms } => {
                        let qid = next_qid;
                        next_qid += 1;
                        adm.mark_dispatched(wait_ms);
                        queue.enqueue(qid, t);
                        opens.add(qid, qid);
                        let start = next_db_free.max(t);
                        let reply_at = start + DB_PER_MS;
                        next_db_free = reply_at;
                        pending_replies.push((reply_at, qid));
                        let _ = key;
                    }
                    AdmissionPop::Timeout { .. } => panic!("默认 admission_max_wait_ms=0 不得超时"),
                    AdmissionPop::Empty => break,
                }
            }
            // 2) deliver replies ready by t
            let mut replies_now: std::collections::HashMap<i32, u8> =
                std::collections::HashMap::new();
            pending_replies.retain(|(at, qid)| {
                if *at <= t {
                    replies_now.insert(*qid, 1);
                    false
                } else {
                    true
                }
            });
            // 3) QueryQueue process (capacity)
            let mut given = Vec::new();
            let promoted = queue.process(
                QueueMode::CAPACITY,
                t,
                |qid| replies_now.remove(&qid),
                |qid| given.push(qid),
            );
            for q in &given {
                let _ = q;
                given_up_total += 1;
                adm.release_slot();
            }
            for (qid, v) in promoted {
                reply_taken_total += 1;
                adm.release_slot();
                loaded.insert(qid, v);
            }
            // 4) OpenProcessor process (FailCount)
            let mut fails = Vec::new();
            let done = opens.process(t, |qid| loaded.remove(&qid), |_k, qid| fails.push(qid));
            entered += done.len() as u32;
            fail_kick += fails.len() as u32;
            // 5) dispatch again after slot release
            loop {
                match adm.pop_ready(t) {
                    AdmissionPop::Ready { key: _k, wait_ms } => {
                        let qid = next_qid;
                        next_qid += 1;
                        adm.mark_dispatched(wait_ms);
                        queue.enqueue(qid, t);
                        opens.add(qid, qid);
                        let start = next_db_free.max(t);
                        let reply_at = start + DB_PER_MS;
                        next_db_free = reply_at;
                        pending_replies.push((reply_at, qid));
                    }
                    AdmissionPop::Timeout { .. } => panic!("unexpected timeout"),
                    AdmissionPop::Empty => break,
                }
            }
            t += 200;
        }
        assert_eq!(entered, TOTAL as u32, "全部进世界（t={t}ms）");
        assert_eq!(fail_kick, 0, "无 FailCount-50 踢");
        assert_eq!(given_up_total, 0, "无 give-up");
        assert_eq!(reply_taken_total, TOTAL as u32, "take_reply 全部命中");
        assert!(
            adm.in_flight_max() <= MAXN,
            "in_flight 峰值 ≤ N：{}",
            adm.in_flight_max()
        );
        assert_eq!(adm.in_flight(), 0, "末态 in_flight=0");
        assert_eq!(adm.queued_current(), 0, "末态 queued=0");
        assert_eq!(adm.enqueued_total(), TOTAL as u64);
        assert_eq!(adm.dispatched_total(), TOTAL as u64);
        assert!(adm.conservation_ok(), "准入守恒式成立");
        assert_eq!(
            adm.dispatched_total(),
            adm.in_flight() as u64 + u64::from(reply_taken_total) + u64::from(given_up_total),
            "槽守恒：dispatched = in_flight + reply_taken + given_up"
        );
        assert!(adm.wait_ms_max() > 0, "有等待（观测值）");
    }

    /// N3：FailCount kick **不释放槽**（只摘 opens）；give-up（离开 QueryQueue）才单次归还并放行下一条。
    #[test]
    fn fail_count_kick_does_not_release_slot_giveup_does() {
        let cfg = AdmissionConfig {
            max_in_flight: 1,
            giveup_budget_ms: 30_000,
            admission_max_wait_ms: 0,
        };
        let mut adm: LoadAdmission<i32> = LoadAdmission::new(cfg);
        let mut queue = QueryQueue::new();
        queue.set_giveup_budget_ms(cfg.giveup_budget_ms);
        let mut opens = OpenProcessor::<i32>::new();
        adm.enqueue(10, 0);
        adm.enqueue(20, 0);
        // dispatch A only (slot=1)
        match adm.pop_ready(0) {
            AdmissionPop::Ready { key, wait_ms } => {
                assert_eq!(key, 10);
                adm.mark_dispatched(wait_ms);
                queue.enqueue(1, 0); // enqueued at dispatch time
                opens.add(10, 1);
            }
            _ => panic!("first must be Ready"),
        }
        assert!(
            matches!(adm.pop_ready(0), AdmissionPop::Empty),
            "槽满 ⇒ B 不得 dispatch"
        );
        // 50 拍 FailCount kick（不 reply、不 give-up）
        let mut kicked = 0;
        for step in 1..=60i64 {
            let t = step * 200;
            let mut fails = Vec::new();
            let _done = opens.process(t, |_qid| None::<u8>, |_k, _qid| fails.push(()));
            kicked += fails.len();
            let mut given = Vec::new();
            let promoted = queue.process(
                QueueMode::CAPACITY,
                t,
                |_qid| None::<u8>,
                |qid| given.push(qid),
            );
            assert!(promoted.is_empty());
            for _ in given {
                // give-up 前不应发生（预算 30s）
            }
            if t < 10_000 {
                assert_eq!(adm.in_flight(), 1, "FailCount kick 前/时槽仍被 A 占");
                assert!(
                    matches!(adm.pop_ready(t), AdmissionPop::Empty),
                    "槽被占 ⇒ B 仍不得放行"
                );
            }
        }
        assert_eq!(kicked, 1, "A 在 FailCount>=50 被踢一次");
        assert_eq!(adm.in_flight(), 1, "kick 不释放槽");
        // 继续到 30s give-up
        let t_gu = 30_000;
        let mut given = Vec::new();
        let _ = queue.process(
            QueueMode::CAPACITY,
            t_gu,
            |_qid| None::<u8>,
            |qid| given.push(qid),
        );
        assert_eq!(given, vec![1], "30s 墙钟 give-up 发生");
        adm.release_slot();
        assert_eq!(adm.in_flight(), 0);
        match adm.pop_ready(t_gu) {
            AdmissionPop::Ready { key, .. } => assert_eq!(key, 20, "槽归还后 FIFO 放行 B"),
            _ => panic!("释放后 B 必须 Ready"),
        }
    }

    /// N4：FIFO 次序 + 未 dispatch 取消（不占槽）+ 守恒式；timeout 上限与断链排空。
    #[test]
    fn admission_fifo_cancel_timeout_disconnected_and_conservation() {
        let cfg = AdmissionConfig {
            max_in_flight: 2,
            giveup_budget_ms: 30_000,
            admission_max_wait_ms: 100,
        };
        let mut adm: LoadAdmission<(i32, i32)> = LoadAdmission::new(cfg); // (socket, id)
        adm.enqueue((1, 100), 0);
        adm.enqueue((2, 101), 0);
        adm.enqueue((3, 102), 0);
        // 取消 socket=2（未 dispatch）
        let n = adm.cancel_socket(2, |k| k.0);
        assert_eq!(n, 1);
        assert_eq!(adm.cancelled_total(), 1);
        assert_eq!(adm.in_flight(), 0, "取消不占槽");
        // FIFO：先 socket1 后 socket3
        match adm.pop_ready(0) {
            AdmissionPop::Ready { key, wait_ms } => {
                assert_eq!(key, (1, 100));
                adm.mark_dispatched(wait_ms);
            }
            _ => panic!("FIFO first"),
        }
        match adm.pop_ready(0) {
            AdmissionPop::Ready { key, wait_ms } => {
                assert_eq!(key, (3, 102));
                adm.mark_dispatched(wait_ms);
            }
            _ => panic!("FIFO second"),
        }
        assert!(adm.conservation_ok());
        // timeout 上限：cap=100ms，队首等待 >=100 ⇒ Timeout
        adm.enqueue((4, 103), 500);
        match adm.pop_ready(600) {
            AdmissionPop::Timeout { key, wait_ms } => {
                assert_eq!(key, (4, 103));
                assert_eq!(wait_ms, 100);
            }
            _ => panic!("expect timeout"),
        }
        assert_eq!(adm.timeout_total(), 1);
        assert_eq!(adm.failed_total(), 1);
        // 断链排空
        adm.enqueue((5, 104), 700);
        adm.enqueue((6, 105), 700);
        let drained = adm.drain_disconnected();
        assert_eq!(drained.len(), 2);
        assert_eq!(adm.disconnected_kicks_total(), 2);
        assert_eq!(adm.failed_total(), 3);
        assert_eq!(adm.queued_current(), 0);
        assert!(
            adm.conservation_ok(),
            "守恒：enqueued = dispatched + cancelled + failed"
        );
    }

    /// N5c：in_flight 不超过 N（N=2 时第 3 条必须等）；send_fail 不占槽。
    #[test]
    fn admission_never_exceeds_max_in_flight_and_send_fail_takes_no_slot() {
        let cfg = AdmissionConfig {
            max_in_flight: 2,
            giveup_budget_ms: 30_000,
            admission_max_wait_ms: 0,
        };
        let mut adm: LoadAdmission<i32> = LoadAdmission::new(cfg);
        adm.enqueue(1, 0);
        adm.enqueue(2, 0);
        adm.enqueue(3, 0);
        for _ in 0..2 {
            match adm.pop_ready(0) {
                AdmissionPop::Ready { wait_ms, .. } => adm.mark_dispatched(wait_ms),
                _ => panic!("two slots"),
            }
        }
        assert!(matches!(adm.pop_ready(0), AdmissionPop::Empty));
        assert_eq!(adm.in_flight(), 2);
        assert!(adm.in_flight_max() <= 2);
        adm.release_slot();
        match adm.pop_ready(0) {
            AdmissionPop::Ready { key, wait_ms } => {
                assert_eq!(key, 3);
                adm.mark_send_fail();
                let _ = wait_ms;
            }
            _ => panic!("third ready after release"),
        }
        assert_eq!(adm.in_flight(), 1, "send 失败不取槽");
        assert_eq!(adm.send_fail_total(), 1);
        assert_eq!(adm.failed_total(), 1);
        assert!(adm.conservation_ok());
    }
    /// R1（7c 评审 + 1d 勘误 R3-ERRATA-FAILKICK-DEFINITION）：按 r3 实测事件序驱动
    /// `LoadAdmission` + `QueryQueue` + `OpenProcessor` + `KickBook`（与 lib.rs `run_sim_loop`
    /// 同序：① admission dispatch ② QueryQueue.process（promoted/given_up）③ opens.process
    /// （failed_opens）④ KickBook 分类/定色），结果由状态机事件运行得出，不手写数字。
    ///
    /// r3 事件序：qid 1..103 立即 take → opened；104/105 在 FailCount kick 拍先 take 后 kick
    /// （same_tick）；106..317 kick 后应答到达 take 命中（orphan）；318..5000 先 kick（t=10s）
    /// 后 give-up（t=30s）⇒ abandoned。
    #[test]
    fn r3_event_order_kick_before_giveup_reconciles_through_host_state_machines() {
        const TOTAL: i32 = 5000;
        const T_OPENS_KICK: i64 = 10_000; // FailCount 50 × 200ms 拍
        let mut adm: LoadAdmission<i32> = LoadAdmission::new(AdmissionConfig {
            max_in_flight: TOTAL as usize, // r3 实测无准入背压（T-342 之前）⇒ 5000 同时发出
            giveup_budget_ms: GIVEUP_BUDGET_MS,
            admission_max_wait_ms: 0,
        });
        for i in 0..TOTAL {
            adm.enqueue(i, 0);
        }
        let mut queue = QueryQueue::new();
        queue.set_giveup_budget_ms(GIVEUP_BUDGET_MS);
        let mut opens = OpenProcessor::<i32>::new();
        let mut book = KickBook::new();
        let mut loaded: HashMap<i32, u8> = HashMap::new();
        let mut taken: std::collections::HashSet<i32> = std::collections::HashSet::new();
        let mut next_qid = 1i32;
        while let AdmissionPop::Ready {
            key: _arrival,
            wait_ms,
        } = adm.pop_ready(0)
        {
            adm.mark_dispatched(wait_ms);
            let qid = next_qid;
            next_qid += 1;
            queue.enqueue(qid, 0);
            opens.add(qid, qid);
        }
        assert_eq!(next_qid, TOTAL + 1, "5000 条全部 dispatch（qid 1..=5000）");
        // r3 应答可达时点（按观测事件序）：1..=103 立即；104/105 在 kick 拍；106..=317 在 kick
        // 后一拍；318..=5000 在 30s give-up 前无应答（r3：应答最晚 08:20:18，give-up 08:11–08:12）。
        let reply_ready = |qid: i32, t: i64| -> bool {
            match qid {
                1..=103 => t >= 0,
                104 | 105 => t >= T_OPENS_KICK,
                106..=317 => t > T_OPENS_KICK,
                _ => false,
            }
        };
        let mut entered = 0u32;
        let mut reply_taken = 0u32;
        let mut given_up = 0u32;
        let mut fail_kick = 0u32;
        let mut first_kick_t: Option<i64> = None;
        let mut first_giveup_t: Option<i64> = None;
        for t in (0..=40_000).step_by(200) {
            // ② QueryQueue.process（容量档排空）
            let mut given_now = Vec::new();
            let promoted = queue.process(
                QueueMode::CAPACITY,
                t,
                |qid| {
                    if reply_ready(qid, t) && taken.insert(qid) {
                        Some(1u8)
                    } else {
                        None
                    }
                },
                |qid| given_now.push(qid),
            );
            // 宿主 given_up_now 循环：release_slot + KickBook::on_give_up 定色
            for qid in given_now {
                given_up += 1;
                if first_giveup_t.is_none() {
                    first_giveup_t = Some(t);
                }
                match book.on_give_up(qid, opens.find(qid).is_some()) {
                    GiveUpAction::AbandonedAfterKick | GiveUpAction::GivenUp => {}
                }
                adm.release_slot();
            }
            // 宿主 promoted 循环：release_slot + orphan 分支 KickBook::on_orphan_take
            let mut promoted_this_tick: std::collections::HashSet<i32> =
                std::collections::HashSet::new();
            for (qid, v) in promoted {
                reply_taken += 1;
                adm.release_slot();
                promoted_this_tick.insert(qid);
                if opens.find(qid).is_none() {
                    assert!(
                        book.on_orphan_take(qid),
                        "r3 孤儿应答必须对应先前 FailCount kick（qid={qid}）"
                    );
                } else {
                    loaded.insert(qid, v);
                }
            }
            // ③ opens.process（FailCount>=50 kick）
            let mut failed_opens = Vec::new();
            let done = opens.process(
                t,
                |qid| loaded.remove(&qid),
                |_k, qid| failed_opens.push(qid),
            );
            entered += done.len() as u32;
            // ④ 宿主 failed_opens 循环：KickBook::classify_fail_kick（不释放槽）
            for qid in failed_opens {
                fail_kick += 1;
                if first_kick_t.is_none() {
                    first_kick_t = Some(t);
                }
                match book.classify_fail_kick(qid, promoted_this_tick.contains(&qid)) {
                    KickAction::SameTick
                    | KickAction::InflightPending
                    | KickAction::AbandonedAfterGiveUp => {}
                }
            }
        }
        // r3 保持口径（全部由状态机事件运行得出）
        assert_eq!(entered, 103, "opened_total=103");
        assert_eq!(reply_taken, 317, "reply_taken_total=317");
        assert_eq!(given_up, 4683, "given_up=4683");
        assert_eq!(fail_kick, 4897, "fail_count_kick=4897");
        assert_eq!(book.same_tick_total(), 2, "same_tick_kick=2 (qid 104/105)");
        assert_eq!(book.orphan_total(), 212, "orphan_reply=212 (qid 106..317)");
        assert_eq!(
            book.abandoned_total(),
            4683,
            "abandoned_fail_kick=4683（kick 先、give-up 后）"
        );
        assert_eq!(
            book.inflight_total(),
            214,
            "fail_count_kick_inflight=214（same_tick 2 + orphan 212）"
        );
        assert_eq!(
            reply_taken,
            entered + book.same_tick_total() as u32 + book.orphan_total() as u32,
            "I5: reply_taken 317 = opened 103 + same_tick 2 + orphan 212"
        );
        assert_eq!(
            fail_kick,
            book.inflight_total() as u32 + book.abandoned_total() as u32,
            "I4: fail_count_kick 4897 = inflight 214 + abandoned 4683"
        );
        assert_eq!(book.pending_len(), (0, 0), "挂起集合清空（无泄漏）");
        assert_eq!(adm.in_flight(), 0, "终态 in_flight=0");
        assert_eq!(adm.dispatched_total(), 5000);
        assert_eq!(
            adm.dispatched_total(),
            adm.in_flight() as u64 + u64::from(reply_taken) + u64::from(given_up),
            "I2: dispatched 5000 = in_flight 0 + reply_taken 317 + given_up 4683"
        );
        assert!(adm.conservation_ok(), "admission 守恒式成立");
        assert!(
            matches!((first_kick_t, first_giveup_t), (Some(k), Some(g)) if k < g),
            "r3 事件序：kick 先于 give-up（first_kick_t={first_kick_t:?} first_giveup_t={first_giveup_t:?}）"
        );
    }

    /// R1 反向序：give-up 先（短预算/扫描延迟）→ 后 FailCount kick ⇒ 同归 abandoned，
    /// 不进 inflight、集合清空、每 qid 恰归类一次。
    #[test]
    fn kickbook_giveup_before_kick_reverse_order_counts_abandoned_once() {
        let mut book = KickBook::new();
        // give-up 时 opens 仍在 ⇒ 挂 given_up_qids
        assert_eq!(book.on_give_up(7, true), GiveUpAction::GivenUp);
        assert_eq!(book.pending_len(), (0, 1));
        // 之后 FailCount kick ⇒ 直接 abandoned（不进 inflight）
        assert_eq!(
            book.classify_fail_kick(7, false),
            KickAction::AbandonedAfterGiveUp
        );
        assert_eq!(book.kicked_total(), 1);
        assert_eq!(book.abandoned_total(), 1);
        assert_eq!(book.inflight_total(), 0);
        assert_eq!(
            book.kicked_total(),
            book.inflight_total() + book.abandoned_total(),
            "I4 成立"
        );
        assert_eq!(book.pending_len(), (0, 0), "集合清空");
        // opens 已不在 ⇒ 不挂集合（不会再有 kick）
        assert_eq!(book.on_give_up(8, false), GiveUpAction::GivenUp);
        assert_eq!(book.pending_len(), (0, 0));
    }

    /// R1：kick 后 take（孤儿）⇒ kick_inflight 保持、orphan 计、集合清空；同 tick ⇒ same_tick。
    #[test]
    fn kickbook_kick_then_take_orphan_and_same_tick_are_inflight() {
        let mut book = KickBook::new();
        assert_eq!(
            book.classify_fail_kick(10, false),
            KickAction::InflightPending
        );
        assert_eq!(book.inflight_total(), 1);
        assert_eq!(book.pending_len(), (1, 0));
        assert!(book.on_orphan_take(10), "孤儿应答命中挂起集");
        assert_eq!(book.orphan_total(), 1);
        assert_eq!(book.inflight_total(), 1, "kick_inflight 保持");
        assert_eq!(book.abandoned_total(), 0);
        assert_eq!(book.pending_len(), (0, 0));
        // 同 tick：promoted_this_tick true ⇒ SameTick，不挂起
        assert_eq!(book.classify_fail_kick(11, true), KickAction::SameTick);
        assert_eq!(book.same_tick_total(), 1);
        assert_eq!(book.inflight_total(), 2);
        assert_eq!(book.pending_len(), (0, 0));
        assert_eq!(
            book.kicked_total(),
            book.inflight_total() + book.abandoned_total()
        );
    }

    /// R1：kick → give-up 把暂记的 inflight 归位到 abandoned（恰一次、无泄漏）。
    #[test]
    fn kickbook_kick_then_giveup_moves_inflight_to_abandoned_once() {
        let mut book = KickBook::new();
        assert_eq!(
            book.classify_fail_kick(9, false),
            KickAction::InflightPending
        );
        assert_eq!(book.kicked_total(), 1);
        assert_eq!(book.inflight_total(), 1);
        assert_eq!(book.on_give_up(9, false), GiveUpAction::AbandonedAfterKick);
        assert_eq!(book.abandoned_total(), 1);
        assert_eq!(book.inflight_total(), 0);
        assert_eq!(book.kicked_total(), 1, "恰归类一次");
        assert_eq!(book.pending_len(), (0, 0));
        assert_eq!(
            book.kicked_total(),
            book.inflight_total() + book.abandoned_total()
        );
    }

    /// T-344 2-R28：pop_ready_skipping 五条语义（busy 原位/arrival 不变、跳过中间 busy、
    /// 全 busy Empty、超时只在选中非 busy 评估、无槽行为、守恒、连续 busy 不饿死）。
    #[test]
    fn r28_pop_ready_skipping_semantics() {
        let cfg = AdmissionConfig {
            max_in_flight: 1,
            giveup_budget_ms: 30_000,
            admission_max_wait_ms: 100,
        };
        let mut adm = LoadAdmission::<(&'static str, i64)>::new(cfg);
        adm.enqueue(("busy", 0), 0);
        adm.enqueue(("ok", 10), 10);
        // front busy at t=20: 选中 ok（idx 1），busy 原位且 arrival 不变
        let pop = adm.pop_ready_skipping(20, |k| k.0 == "busy");
        match pop {
            AdmissionPop::Ready { key, wait_ms } => {
                assert_eq!(key.0, "ok");
                assert_eq!(wait_ms, 10);
            }
            other => panic!("expected Ready, got {other:?}"),
        }
        assert_eq!(adm.queued_current(), 1, "busy 条目原位保留");
        adm.mark_dispatched(10);
        assert_eq!(adm.in_flight(), 1);
        // 无槽：返回 Empty 不改队列（即使 busy 队首已超时也不踢）
        assert!(matches!(
            adm.pop_ready_skipping(500, |k| k.0 == "busy"),
            AdmissionPop::Empty
        ));
        assert_eq!(adm.queued_current(), 1, "无槽不得弹出");
        adm.release_slot();
        // busy 变为非 busy 且已超 100ms ⇒ Timeout（按原 arrival=0 计 wait=500）
        let pop = adm.pop_ready_skipping(500, |_k| false);
        match pop {
            AdmissionPop::Timeout { key, wait_ms } => {
                assert_eq!(key.0, "busy");
                assert_eq!(wait_ms, 500);
            }
            other => panic!("expected Timeout, got {other:?}"),
        }
        assert_eq!(adm.queued_current(), 0);
        assert_eq!(adm.timeout_total(), 1);
        assert_eq!(adm.failed_total(), 1);
        assert!(adm.conservation_ok());

        // 全 busy ⇒ Empty 无变更；连续 busy 不饿死后面非 busy
        let mut adm2 = LoadAdmission::<(&'static str, i64)>::new(cfg);
        adm2.enqueue(("b1", 0), 0);
        adm2.enqueue(("b2", 1), 1);
        assert!(matches!(
            adm2.pop_ready_skipping(10, |_| true),
            AdmissionPop::Empty
        ));
        assert_eq!(adm2.queued_current(), 2);
        adm2.enqueue(("free", 2), 2);
        match adm2.pop_ready_skipping(10, |k| k.0.starts_with('b')) {
            AdmissionPop::Ready { key, wait_ms } => {
                assert_eq!(key.0, "free");
                adm2.mark_dispatched(wait_ms);
            }
            other => panic!("expected free Ready, got {other:?}"),
        }
        assert_eq!(adm2.queued_current(), 2, "两个 busy 原位保留");
        assert!(adm2.conservation_ok());

        // 非队首非 busy 超时：只移除该条目，其余保持相对序
        let mut adm3 = LoadAdmission::<(&'static str, i64)>::new(cfg);
        adm3.enqueue(("b", 0), 0);
        adm3.enqueue(("late", 1), 0);
        adm3.enqueue(("tail", 2), 60);
        match adm3.pop_ready_skipping(150, |k| k.0 == "b") {
            AdmissionPop::Timeout { key, wait_ms } => {
                assert_eq!(key.0, "late");
                assert_eq!(wait_ms, 150);
            }
            other => panic!("expected late Timeout, got {other:?}"),
        }
        assert_eq!(adm3.queued_current(), 2);
        assert!(adm3.conservation_ok());
    }

    /// T-342（LR-19 faithful / LR-1 状态机臂）：faithful 轮询 60 次 miss 后 give-up 只走
    /// `on_give_up`，不调 `on_abandon`（两表无交集）。
    #[test]
    fn t342_process_with_abandon_give_up_only_calls_on_give_up() {
        let mut q = QueryQueue::new();
        q.enqueue(41, 0);
        let mut given_up = Vec::new();
        let mut abandoned = Vec::new();
        for _ in 0..60 {
            let p = q.process_with_abandon(
                QueueMode::FAITHFUL,
                0,
                |_| None::<u8>,
                |qid| given_up.push(qid),
                |qid| abandoned.push(qid),
            );
            assert!(p.is_empty());
        }
        assert_eq!(q.snapshot(), vec![(41, 60)], "60 次 miss ⇒ query_count=60");
        let p = q.process_with_abandon(
            QueueMode::FAITHFUL,
            0,
            |_| None::<u8>,
            |qid| given_up.push(qid),
            |qid| abandoned.push(qid),
        );
        assert!(p.is_empty());
        assert_eq!(given_up, vec![41], "give-up 只进 on_give_up");
        assert!(
            abandoned.is_empty(),
            "give-up 不得进 on_abandon（两表无交集）"
        );
        assert_eq!(q.given_up_count(), 1);
        assert!(q.is_empty());
    }

    /// T-342（LR-11 状态机臂 + M-LR11-QID）：faithful drop_next 丢弃的是队列下一条 B，
    /// `on_abandon` 必须收到 B 的 query_id（不是本轮提升的 A）；`on_give_up` 不得调用。
    #[test]
    fn t342_process_with_abandon_drop_next_passes_dropped_qid() {
        let mut q = QueryQueue::new();
        q.enqueue(10, 0); // A
        q.enqueue(20, 0); // B（A 成功后应被 pop_front 丢弃）
        let mut given_up = Vec::new();
        let mut abandoned = Vec::new();
        let promoted = q.process_with_abandon(
            QueueMode::FAITHFUL,
            0,
            |qid| (qid == 10).then_some("REPLY-A"),
            |qid| given_up.push(qid),
            |qid| abandoned.push(qid),
        );
        assert_eq!(promoted, vec![(10, "REPLY-A")], "A 被提升");
        assert_eq!(
            abandoned,
            vec![20],
            "on_abandon 必须收到被丢弃的下一条 B 的 qid"
        );
        assert!(given_up.is_empty(), "drop_next 不是 give-up");
        assert!(q.is_empty(), "B 已从队列弹出");
        assert_eq!(q.dropped_by_success_count(), 1);
    }
    /// T-346（4-R19/R31）：LinkReset helpers 只移除、不计 given_up/dropped/回调且保序。
    #[test]
    fn t346_link_reset_helpers_remove_only_and_retire() {
        let mut q = QueryQueue::new();
        for qid in [1, 2, 3, 4] {
            q.enqueue(qid, 0);
        }
        let set: HashSet<i32> = [2, 4].into_iter().collect();
        let removed = q.remove_abandoned(&set);
        assert_eq!(removed, vec![2, 4], "返回实际移除 qid（队列原序）");
        assert_eq!(
            q.snapshot().iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![1, 3]
        );
        assert_eq!(q.given_up_count(), 0);
        assert_eq!(q.dropped_by_success_count(), 0);
        assert!(q.remove_abandoned(&[99].into_iter().collect()).is_empty());

        let mut opens: OpenProcessor<String> = OpenProcessor::new();
        opens.add("a".to_string(), 1);
        opens.add("b".to_string(), 2);
        opens.add("c".to_string(), 3);
        let removed_keys = opens.remove_by_qids(&[1, 3].into_iter().collect());
        assert_eq!(removed_keys, vec!["a".to_string(), "c".to_string()]);
        assert_eq!(opens.len(), 1);
        assert!(opens.find(2).is_some());

        let mut kb = KickBook::new();
        assert_eq!(
            kb.classify_fail_kick(10, false),
            KickAction::InflightPending
        );
        assert_eq!(
            kb.classify_fail_kick(11, false),
            KickAction::InflightPending
        );
        let _ = kb.on_give_up(11, true); // kick 后 give-up ⇒ abandoned 定色
        assert_eq!(kb.inflight_total(), 1);
        assert_eq!(kb.abandoned_total(), 1);
        let qs: HashSet<i32> = [10, 11, 99].into_iter().collect();
        let retired = kb.retire_link_reset(&qs);
        assert_eq!(retired, vec![10], "仅 kicked_qids 命中转入 retired");
        assert_eq!(kb.inflight_total(), 0);
        assert_eq!(kb.abandoned_total(), 2);
        assert_eq!(kb.pending_len(), (0, 0));
        assert_eq!(kb.retire_link_reset(&qs), Vec::<i32>::new(), "幂等");
    }
}
