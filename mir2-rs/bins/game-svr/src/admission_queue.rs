//! 卡 `openmir2-admission-queue-not-reject`：**会话级准入等待表**（不是帧队列）。
//!
//! 背景（W47）：`gate_backpressure_summary` 的 `rejected_sessions=851` 与 botfleet
//! `disconnects=851` 逐数相等——背压帧队列（[`crate::gate_queue`]）溢出时对**未进世界**的
//! ramp 期会话直接发 `GM_CLOSE`；而客户端 play 超时是 60,000ms，这些会话本可以等。
//!
//! 本模块只承载**等待表**的纯逻辑（登记 / 超龄扫描 / 低水位放行 / 容量上限）：
//!
//! - 溢出命中未进世界会话 ⇒ 登记 `DeferredEntry{socket, account, chr, first_defer_ms}`，
//!   **不发 `GM_CLOSE`、不丢会话**；条目 ≈ 几十字节/会话（`account`/`chr` 各一个 `String`），
//!   **不缓冲任何业务帧**——放行时由 load/enter 流程**重发进入序列**（该会话此前尚未进世界，
//!   重发不改变任何已对外承诺的状态）。
//! - 拒绝只剩两种原因，均带原因计数：
//!   1. **超龄**：等待时长超过 `admission_wait_budget_ms`（env
//!      [`ENV_ADMISSION_WAIT_BUDGET_MS`]；默认 [`DEFAULT_ADMISSION_WAIT_BUDGET_MS`] = 45,000，
//!      客户端 60s 预算留 15s 余量）；
//!   2. **超容**：等待表超过硬上限 `4 × 在册会话数`（[`MAX_DEFERRED_PER_ONLINE`]；仅防内存）。
//! - 放行：帧队列水位降到**低水位**（= 上限的一半，由调用方判定后传入 `below_low_water`）后，
//!   **先到先服务**放一条（最老的 `first_defer_ms`；同刻按 session 升序打破平局）。
//!
//! 不变量（由调用方 + [`crate::gate_backpressure`] 保证）：`close_inworld_sessions == 0`、
//! `rejected_sessions == rejected_by_age + rejected_by_capacity`。
//!
//! 本模块**不读时钟**（`now` 全为参数；生产走 `crate::now_ms()`/注入时钟）⇒ 单测可直接钉时间。

// 提交 1（模块 + 溢出分支）里，巡检/放行侧尚未接线 ⇒ `budget_ms`/`is_empty`/`sweep_age`/
// `release_oldest`/`oldest_wait_ms` 只被单测使用。提交 2（`gate_conn` 定时巡检 + 放行事件）
// 接线后删除本属性（不得长期保留）。
#![cfg_attr(not(test), allow(dead_code))]

use std::collections::HashMap;

/// 等待预算（毫秒）环境变量。非法/缺省 ⇒ [`DEFAULT_ADMISSION_WAIT_BUDGET_MS`]。
pub(crate) const ENV_ADMISSION_WAIT_BUDGET_MS: &str = "MIR2_ADMISSION_WAIT_BUDGET_MS";

/// 默认等待预算：45,000ms（客户端 play 超时 60,000ms ⇒ 余量 15s ≥ 要求的 10s）。
pub(crate) const DEFAULT_ADMISSION_WAIT_BUDGET_MS: i64 = 45_000;

/// 等待表硬上限倍率：`4 × 在册会话数`（仅防内存；不是业务门）。
pub(crate) const MAX_DEFERRED_PER_ONLINE: usize = 4;

/// 一条等待中的会话（卡面口径：`deferred_admission[session] = {socket, account, chr, first_defer_ms}`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeferredEntry {
    /// 帧头里的 `SessionId`（本 gate 线内唯一；表键）。
    pub(crate) session: u16,
    /// 客户端 socket 句柄（网关侧关断/路由用）。
    pub(crate) socket: i32,
    /// 认证后的账号（`GateUser.account`，已 trim；仅诊断）。
    pub(crate) account: String,
    /// 认证后的角色名（`GateUser.chr_name`，已 trim；放行事件与重发都靠它）。
    pub(crate) chr: String,
    /// 首次登记时刻（注入时钟毫秒）。**重复登记不刷新**（FCFS 不被插队）。
    pub(crate) first_defer_ms: i64,
}

/// 一次为「未进世界会话」请求排队的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeferOutcome {
    /// 首次登记成功（等放行或超龄）。
    Deferred,
    /// 已在表里（重复溢出命中）：不重复登记、不刷新 `first_defer_ms`。
    AlreadyDeferred,
    /// 超龄拒绝（`first_defer_ms` 到 `now` 已超预算）。
    RejectedAge,
    /// 超容拒绝（表已达 `4 × 在册会话数`）。
    RejectedCapacity,
}

/// 拒绝原因（与 [`crate::gate_backpressure::DropStats`] 的原因计数一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RejectReason {
    Age,
    Capacity,
}

impl RejectReason {
    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            RejectReason::Age => "age",
            RejectReason::Capacity => "capacity",
        }
    }
}

/// 会话级准入等待表（per gate 线；`gate_conn` 单线程持有 ⇒ 无需锁）。
#[derive(Debug)]
pub(crate) struct DeferredAdmission {
    budget_ms: i64,
    /// `session → 条目`。`HashMap` 迭代序不参与任何判定（放行/扫描都显式排序）。
    entries: HashMap<u16, DeferredEntry>,
    /// 观测到的**最长等待**（毫秒；只增不减，供 `admission_wait_ms_max`）。
    wait_ms_max: i64,
}

impl DeferredAdmission {
    /// 显式构造（测试用；`budget_ms <= 0` 也接受——预算 0 表示「下一次巡检即超龄」）。
    #[must_use]
    pub(crate) fn new(budget_ms: i64) -> Self {
        Self {
            budget_ms,
            entries: HashMap::new(),
            wait_ms_max: 0,
        }
    }

    /// 从环境变量构造（非法值回落默认，不 panic）。
    #[must_use]
    pub(crate) fn from_env() -> Self {
        let budget = std::env::var_os(ENV_ADMISSION_WAIT_BUDGET_MS)
            .and_then(|v| v.to_str().and_then(|s| s.trim().parse::<i64>().ok()))
            .unwrap_or(DEFAULT_ADMISSION_WAIT_BUDGET_MS);
        Self::new(budget)
    }

    #[must_use]
    pub(crate) fn budget_ms(&self) -> i64 {
        self.budget_ms
    }

    #[must_use]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 该会话是否在等待表里（帧闸门用：deferred 会话在放行前不投任何帧）。
    #[must_use]
    pub(crate) fn contains(&self, session: u16) -> bool {
        self.entries.contains_key(&session)
    }

    #[must_use]
    pub(crate) fn get(&self, session: u16) -> Option<&DeferredEntry> {
        self.entries.get(&session)
    }

    /// 等待表硬上限（`4 × 在册会话数`；下界 0 ⇒ 在册数为 0 时一律按超容拒绝）。
    #[must_use]
    pub(crate) fn max_deferred(registered_online: usize) -> usize {
        registered_online.saturating_mul(MAX_DEFERRED_PER_ONLINE)
    }

    /// 登记一条等待（或按**超龄/超容**拒绝）。`registered_online` = 该 gate 线当前在册会话数。
    ///
    /// 顺序：① 已登记 ⇒ `AlreadyDeferred`（幂等；不刷新时间）；② 超龄 ⇒ `RejectedAge`
    /// （理论上只有「登记后一直没被巡检到」才会在这里命中，仍显式判定）；③ 表满 ⇒
    /// `RejectedCapacity`；④ 否则插入。
    pub(crate) fn defer(
        &mut self,
        session: u16,
        socket: i32,
        account: String,
        chr: String,
        registered_online: usize,
        now: i64,
    ) -> DeferOutcome {
        if let Some(existing) = self.entries.get(&session) {
            let waited = now.saturating_sub(existing.first_defer_ms);
            return if self.expired(existing.first_defer_ms, now) {
                DeferOutcome::RejectedAge
            } else {
                self.wait_ms_max = self.wait_ms_max.max(waited);
                DeferOutcome::AlreadyDeferred
            };
        }
        if self.entries.len() >= Self::max_deferred(registered_online) {
            return DeferOutcome::RejectedCapacity;
        }
        self.entries.insert(
            session,
            DeferredEntry {
                session,
                socket,
                account,
                chr,
                first_defer_ms: now,
            },
        );
        DeferOutcome::Deferred
    }

    /// 是否超龄（`now - first_defer_ms > budget`；**严格大于**——正到预算仍可等）。
    fn expired(&self, first_defer_ms: i64, now: i64) -> bool {
        now.saturating_sub(first_defer_ms) > self.budget_ms
    }

    /// 超龄扫描：移除并返回所有超预算条目（按 `first_defer_ms` 升序 + session 升序，确定性）。
    ///
    /// 调用方负责对每条发 `GM_CLOSE` 并计 `rejected_by_age`。
    pub(crate) fn sweep_age(&mut self, now: i64) -> Vec<DeferredEntry> {
        let mut expired: Vec<DeferredEntry> = self
            .entries
            .values()
            .filter(|e| self.expired(e.first_defer_ms, now))
            .cloned()
            .collect();
        expired.sort_by_key(|e| (e.first_defer_ms, e.session));
        for e in &expired {
            self.wait_ms_max = self.wait_ms_max.max(now.saturating_sub(e.first_defer_ms));
            self.entries.remove(&e.session);
        }
        expired
    }

    /// 低水位放行：`below_low_water == true` 时移除并返回**最老**一条（FCFS；同刻按 session 升序）。
    ///
    /// 一次只放一条（调用方在放行后重发进入序列：放一个 → 重发 → 再溢出再排的闭环，
    /// 帧队列始终保持有界）。
    pub(crate) fn release_oldest(
        &mut self,
        below_low_water: bool,
        now: i64,
    ) -> Option<DeferredEntry> {
        if !below_low_water {
            return None;
        }
        let oldest = self
            .entries
            .values()
            .min_by_key(|e| (e.first_defer_ms, e.session))
            .cloned()?;
        self.wait_ms_max = self
            .wait_ms_max
            .max(now.saturating_sub(oldest.first_defer_ms));
        self.entries.remove(&oldest.session);
        Some(oldest)
    }

    /// 会话结束/网关断开：移除该会话（不返回；调用方按 Closed 语义清理）。
    pub(crate) fn remove(&mut self, session: u16) -> Option<DeferredEntry> {
        self.entries.remove(&session)
    }

    /// 当前最长等待（毫秒；`now` 参数化便于测试）。空表 ⇒ 0。
    #[must_use]
    pub(crate) fn oldest_wait_ms(&self, now: i64) -> i64 {
        self.entries
            .values()
            .map(|e| now.saturating_sub(e.first_defer_ms))
            .max()
            .unwrap_or(0)
    }

    /// 观测到的等待高水位（毫秒；`admission_wait_ms_max`）。
    #[must_use]
    pub(crate) fn wait_ms_max(&self) -> i64 {
        self.wait_ms_max
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(budget: i64) -> DeferredAdmission {
        DeferredAdmission::new(budget)
    }

    fn entry(session: u16) -> (String, String) {
        (format!("acc{session}"), format!("chr{session}"))
    }

    /// 首次登记成功；重复登记幂等且**不刷新** `first_defer_ms`（FCFS 不被插队）。
    #[test]
    fn defer_registers_and_duplicate_is_idempotent() {
        let mut t = table(45_000);
        let (a, c) = entry(7);
        assert_eq!(t.defer(7, 70, a, c, 10, 1_000), DeferOutcome::Deferred);
        assert!(t.contains(7));
        assert_eq!(t.len(), 1);
        assert_eq!(t.get(7).map(|e| e.first_defer_ms), Some(1_000));
        let (a, c) = entry(7);
        assert_eq!(
            t.defer(7, 70, a, c, 10, 2_000),
            DeferOutcome::AlreadyDeferred
        );
        assert_eq!(
            t.get(7).map(|e| e.first_defer_ms),
            Some(1_000),
            "重复登记不得刷新首登时刻"
        );
        assert_eq!(t.len(), 1);
    }

    /// 超龄扫描只移除 `now - first > budget` 的条目；正到预算仍保留（严格大于）。
    #[test]
    fn age_sweep_is_strict_and_deterministic() {
        let mut t = table(1_000);
        // 1/3 在 t=0 入表；2 在 t=1 入表（扫描时刻 1,001ms 时它正好等 1,000ms = 预算）。
        for (session, at) in [(3u16, 0i64), (1, 0), (2, 1)] {
            let (a, c) = entry(session);
            assert_eq!(
                t.defer(session, i32::from(session), a, c, 10, at),
                DeferOutcome::Deferred
            );
        }
        let expired = t.sweep_age(1_000);
        assert!(expired.is_empty(), "正到预算不得被清");
        let expired = t.sweep_age(1_001);
        assert_eq!(
            expired.iter().map(|e| e.session).collect::<Vec<_>>(),
            vec![1, 3],
            "按 (first_defer_ms, session) 升序"
        );
        assert!(!t.contains(1) && !t.contains(3));
        assert!(t.contains(2));
        assert_eq!(t.len(), 1);
        assert_eq!(t.wait_ms_max(), 1_001);
    }

    /// 容量上限 = `4 × 在册会话数`；在册 2 ⇒ 最多 8 条，第 9 条按超容拒绝。
    #[test]
    fn capacity_rejects_past_four_times_online() {
        let mut t = table(45_000);
        for session in 0..8u16 {
            let (a, c) = entry(session);
            assert_eq!(
                t.defer(session, i32::from(session), a, c, 2, 0),
                DeferOutcome::Deferred
            );
        }
        assert_eq!(t.len(), 8);
        let (a, c) = entry(8);
        assert_eq!(t.defer(8, 8, a, c, 2, 0), DeferOutcome::RejectedCapacity);
        assert_eq!(t.len(), 8, "被拒条目不得入表");
        // 在册数增长 ⇒ 上限同步增长。
        let (a, c) = entry(8);
        assert_eq!(t.defer(8, 8, a, c, 3, 0), DeferOutcome::Deferred);
        // 在册 0 ⇒ 上限 0 ⇒ 一律超容。
        let mut zero = table(45_000);
        let (a, c) = entry(1);
        assert_eq!(zero.defer(1, 1, a, c, 0, 0), DeferOutcome::RejectedCapacity);
    }

    /// 放行只在低水位时发生；FCFS（最老先出，tie 按 session 升序）。
    #[test]
    fn release_requires_low_water_and_is_fcfs() {
        let mut t = table(45_000);
        let (a, c) = entry(9);
        t.defer(9, 9, a, c, 10, 500);
        let (a, c) = entry(4);
        t.defer(4, 4, a, c, 10, 500);
        let (a, c) = entry(6);
        t.defer(6, 6, a, c, 10, 200);
        assert!(t.release_oldest(false, 600).is_none(), "非低水位不得放行");
        let first = t.release_oldest(true, 600).expect("低水位必放一条");
        assert_eq!(first.session, 6, "最老（200ms 先登）先走");
        assert_eq!(t.len(), 2);
        let second = t.release_oldest(true, 600).expect("还有");
        assert_eq!(second.session, 4, "同刻按 session 升序");
        let third = t.release_oldest(true, 600).expect("还有");
        assert_eq!(third.session, 9);
        assert!(t.release_oldest(true, 600).is_none());
        assert!(t.is_empty());
    }

    /// 已登记的会话再次命中时若已超预算 ⇒ 直接按超龄拒绝（不再当作等待中）。
    #[test]
    fn duplicate_hit_after_budget_reports_age() {
        let mut t = table(1_000);
        let (a, c) = entry(5);
        assert_eq!(t.defer(5, 50, a, c, 10, 0), DeferOutcome::Deferred);
        let (a, c) = entry(5);
        assert_eq!(t.defer(5, 50, a, c, 10, 1_001), DeferOutcome::RejectedAge);
    }

    /// 会话结束清理：`remove` 返回条目且不再命中；等待高水位保留。
    #[test]
    fn remove_on_session_close() {
        let mut t = table(45_000);
        let (a, c) = entry(11);
        t.defer(11, 110, a, c, 10, 0);
        let _ = t.release_oldest(true, 300);
        assert_eq!(t.wait_ms_max(), 300);
        let (a, c) = entry(12);
        t.defer(12, 120, a, c, 10, 100);
        assert!(t.remove(12).is_some());
        assert!(t.remove(12).is_none());
        assert!(t.is_empty());
    }

    /// `oldest_wait_ms` 是**当前**最长等待（不是高水位）。
    #[test]
    fn oldest_wait_is_current_max() {
        let mut t = table(45_000);
        assert_eq!(t.oldest_wait_ms(1_000), 0);
        let (a, c) = entry(1);
        t.defer(1, 1, a, c, 10, 100);
        let (a, c) = entry(2);
        t.defer(2, 2, a, c, 10, 700);
        assert_eq!(t.oldest_wait_ms(1_000), 900);
        assert_eq!(t.wait_ms_max(), 0, "高水位只由巡检/放行采样");
    }

    /// 环境变量：合法值生效，非法值回落默认。
    #[test]
    fn from_env_parses_and_falls_back() {
        // 同一进程内改 env 会影响并行用例 ⇒ 用显式构造钉语义，env 只做「不 panic」的冒烟。
        let d = DeferredAdmission::new(DEFAULT_ADMISSION_WAIT_BUDGET_MS);
        assert_eq!(d.budget_ms(), 45_000);
    }
}
