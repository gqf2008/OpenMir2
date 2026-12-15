//! 阶段 2（T-344）：GameSrv 周期存档节流（`MIR2_SAVE_PACING=<正整数>`）。
//!
//! 本模块是**纯状态机**（无 I/O / 无时钟读取 / 不碰 DB 链）：环境值解析、token bucket
//! （u128 中间量，carry 余数防漂移）、有界 FIFO 与合并、循环 FIFO 队头 bypass、关服排空、
//! 计数与守恒；实际发送由 `lib.rs` 的 pacing 派发接线完成。默认 `Off`，off 不分配/不产生
//! 任何日志或计数变化。

use std::collections::VecDeque;

/// 环境变量名：正整数 = 周期存档正常派发上限（次/秒）；未设/空/0/非法 ⇒ off。
pub const ENV_SAVE_PACING: &str = "MIR2_SAVE_PACING";
/// 周期存档节流待发队列总字节上限（按 `packet.len()` 计）。
pub const MAX_SAVE_PACING_BYTES: u64 = 64 * 1024 * 1024;
/// 单条周期存档派发延迟超过该值 ⇒ 打 WRN 并计 `pacing_warn_30s_total`。
pub const SAVE_PACING_WARN_MS: i64 = 30_000;

/// 解析后的开关状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PacingMode {
    #[default]
    Off,
    On {
        /// 每秒允许的正常派发条数（同时是 token bucket 容量）。
        k: u64,
    },
}

impl PacingMode {
    #[must_use]
    pub fn is_on(self) -> bool {
        matches!(self, Self::On { .. })
    }

    #[must_use]
    pub fn k(self) -> u64 {
        match self {
            Self::Off => 0,
            Self::On { k } => k,
        }
    }
}

/// 纯解析（测试可注入）：返回 `(mode, invalid_nonempty)`。
///
/// - 未设置 / 空串 / 纯数字 `0` ⇒ `(Off, false)`（不打印任何日志）；
/// - 纯数字且 `>=1` 且可被 `u64` 解析 ⇒ `(On{k}, false)`；
/// - 非空但非纯数字 / 解析溢出（`u64` 失败）⇒ `(Off, true)`（调用方打一次 WRN 并 off）。
/// - 仅接受十进制数字串（trim 后）；`+1`/`-1`/`1.5`/`0x10` 都算非法。
#[must_use]
pub fn parse_config_value(raw: Option<&str>) -> (PacingMode, bool) {
    let Some(raw) = raw else {
        return (PacingMode::Off, false);
    };
    let s = raw.trim();
    if s.is_empty() {
        return (PacingMode::Off, false);
    }
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return (PacingMode::Off, true);
    }
    match s.parse::<u64>() {
        Ok(0) => (PacingMode::Off, false),
        Ok(k) => (PacingMode::On { k }, false),
        Err(_) => (PacingMode::Off, true),
    }
}

/// 纯版本 env 读取（测试注入 lookup；faithful 不读 env 的口径不适用于本阶段 2 开关）。
#[must_use]
pub fn mode_from_lookup(lookup: impl Fn(&str) -> Option<String>) -> (PacingMode, bool) {
    let raw = lookup(ENV_SAVE_PACING);
    parse_config_value(raw.as_deref())
}

/// 周期存档来源标签（R7 §2.2：跨源合并以最新快照为准）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacingSource {
    /// 区 0 周期存档：成功派发时置 `rcd_saved` 并打“周期存档触发（SaveHumanRcdTime=…）”。
    PeriodicZone0 { save_time: i64 },
    /// 区 k 周期存档：区线程收集时已置 `rcd_saved`（生产 inert）；派发沿用区断线 helper 日志。
    PeriodicZoneK,
}

/// 待派发的周期存档条目（快照在入队时已编码，不可变）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacingEntry {
    pub chr_name: String,
    pub account: String,
    pub packet: Vec<u8>,
    pub enqueued_ms: i64,
    pub source: PacingSource,
    /// `FrontEngine::begin_pending_save(account, chr)` 的票据；未派发/未覆盖前一直存活。
    pub pending_token: u64,
}

impl PacingEntry {
    #[must_use]
    pub fn bytes(&self) -> u64 {
        u64::try_from(self.packet.len()).unwrap_or(u64::MAX)
    }
}

/// 一次队列动作产出的派发项（`lib.rs` 负责真正发送/记账/日志）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacingDispatch {
    pub entry: PacingEntry,
    pub delay_ms: i64,
    /// true = 绕过节流（队列满循环队头 bypass / 关服排空 / oversized 直发）。
    pub bypass: bool,
    /// true = 关服排空子集。
    pub shutdown: bool,
    /// 延迟 > 30s（`lib.rs` 打 WRN；纯状态已计 `pacing_warn_30s_total`）。
    pub warn_delay: bool,
    /// 单包自身 > 64MiB 的异常 oversized 直发（`lib.rs` 打 WRN）。
    pub oversized_direct: bool,
}

/// `pacing_*` 计数（纯状态机自有；`lib.rs` 同步到 telemetry 汇总）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PacingCounters {
    pub enqueued_total: u64,
    pub new_total: u64,
    pub coalesced_total: u64,
    pub sends_total: u64,
    pub bypass_sends_total: u64,
    pub send_fail_total: u64,
    pub disconnected_total: u64,
    pub discarded_no_db_total: u64,
    pub superseded_total: u64,
    pub deferred_to_waiting_total: u64,
    pub shutdown_drained_total: u64,
    pub pending_current: u64,
    pub pending_bytes_current: u64,
    pub dispatch_delay_ms_max: i64,
    pub warn_30s_total: u64,
}

impl PacingCounters {
    /// 守恒式（设计 R7 §2.7）：
    /// - `enqueued_total = new_total + coalesced_total`
    /// - `new_total = pending_current + sends_total + bypass_sends_total + superseded_total
    ///    + discarded_no_db_total + deferred_to_waiting_total`
    /// - `send_fail_total <= sends_total + bypass_sends_total`
    #[allow(dead_code)]
    #[must_use]
    pub fn conservation_ok(&self) -> bool {
        self.enqueued_total == self.new_total.saturating_add(self.coalesced_total)
            && self.new_total
                == self
                    .pending_current
                    .saturating_add(self.sends_total)
                    .saturating_add(self.bypass_sends_total)
                    .saturating_add(self.superseded_total)
                    .saturating_add(self.discarded_no_db_total)
                    .saturating_add(self.deferred_to_waiting_total)
            && self.send_fail_total <= self.sends_total.saturating_add(self.bypass_sends_total)
    }
}

/// 一次 `enqueue` 的结果：`bypass` 需调用方按序立即发送；`ended_tokens` 是合并时被丢弃的
/// 重复 token（调用方须 `end_pending_save` 恰一次；正常路径为空）。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PacingEnqueueOutcome {
    pub bypass: Vec<PacingDispatch>,
    pub ended_tokens: Vec<u64>,
}

/// 合并/覆盖时的 token 仲裁（纯函数，供阶段 2 与阶段 4 共用；R5-16-N1/R6 规则）。
///
/// - `reconcile_waiting_merge(existing, incoming)`：保留已有 waiting token；incoming 若存在且不同，
///   立即 ended 恰一次（已有 token 仍覆盖门，无空窗）。
#[allow(dead_code)]
#[must_use]
pub fn reconcile_waiting_merge(
    existing_waiting_token: Option<u64>,
    incoming_token: u64,
) -> (u64, Vec<u64>) {
    match existing_waiting_token {
        Some(t) if t == incoming_token => (t, Vec::new()),
        Some(t) => (t, vec![incoming_token]),
        None => (incoming_token, Vec::new()),
    }
}

/// - `reconcile_direct_override(old_tokens)`：保留最小 token id 一个（若有），其余各 end 恰一次；
///   `old_tokens` 为空 ⇒ `(None, [])`，调用方新建 token。
#[must_use]
pub fn reconcile_direct_override(old_tokens: &[u64]) -> (Option<u64>, Vec<u64>) {
    let mut sorted: Vec<u64> = old_tokens.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.is_empty() {
        (None, Vec::new())
    } else {
        let kept = sorted[0];
        (Some(kept), sorted[1..].to_vec())
    }
}

/// 周期存档节流纯状态机。
#[derive(Debug)]
pub struct SavePacing {
    mode: PacingMode,
    tokens: u64,
    last_refill_ms: Option<i64>,
    carry_rem: u64,
    queue: VecDeque<PacingEntry>,
    pending_bytes: u64,
    counters: PacingCounters,
}

impl Default for SavePacing {
    fn default() -> Self {
        Self::new(PacingMode::Off)
    }
}

fn warning_delay(delay_ms: i64) -> bool {
    delay_ms > SAVE_PACING_WARN_MS
}

#[allow(dead_code)]
impl SavePacing {
    #[must_use]
    pub fn new(mode: PacingMode) -> Self {
        let tokens = mode.k();
        Self {
            mode,
            tokens,
            last_refill_ms: None,
            carry_rem: 0,
            queue: VecDeque::new(),
            pending_bytes: 0,
            counters: PacingCounters::default(),
        }
    }

    #[allow(dead_code)]
    #[must_use]
    pub fn mode(&self) -> PacingMode {
        self.mode
    }

    #[must_use]
    pub fn enabled(&self) -> bool {
        self.mode.is_on()
    }

    #[must_use]
    pub fn counters(&self) -> PacingCounters {
        self.counters
    }

    #[must_use]
    pub fn pending_len(&self) -> usize {
        self.queue.len()
    }

    #[must_use]
    pub fn pending_bytes(&self) -> u64 {
        self.pending_bytes
    }

    #[must_use]
    pub fn tokens(&self) -> u64 {
        self.tokens
    }

    /// 供测试/诊断直接窥视队列（不用于生产路由）。
    #[must_use]
    pub fn pending_entries(&self) -> Vec<&PacingEntry> {
        self.queue.iter().collect()
    }

    /// 同 chr 当前 pending 条目的 token（用于入队前发现已有 pending，避免多建 token）。
    #[must_use]
    pub fn pending_token_for_chr(&self, chr_name: &str) -> Option<u64> {
        self.queue
            .iter()
            .find(|e| e.chr_name.eq_ignore_ascii_case(chr_name))
            .map(|e| e.pending_token)
    }

    /// token bucket 补充（u128 中间量防任意合法 K/长时 elapsed 溢出）。
    pub fn refill(&mut self, now_ms: i64) {
        let PacingMode::On { k } = self.mode else {
            return;
        };
        let Some(last) = self.last_refill_ms else {
            self.last_refill_ms = Some(now_ms);
            return;
        };
        if now_ms <= last {
            return;
        }
        let elapsed = usize::try_from(now_ms.saturating_sub(last))
            .ok()
            .and_then(|v| u128::try_from(v).ok())
            .unwrap_or(u128::MAX);
        let prod = elapsed.saturating_mul(u128::from(k));
        let num = prod.saturating_add(u128::from(self.carry_rem));
        let add128 = num / 1000;
        self.carry_rem = u64::try_from(num % 1000).unwrap_or(0);
        let add = u64::try_from(add128).unwrap_or(u64::MAX);
        self.tokens = self.tokens.saturating_add(add).min(k);
        self.last_refill_ms = Some(now_ms);
    }

    fn make_dispatch(
        &mut self,
        entry: PacingEntry,
        now_ms: i64,
        bypass: bool,
        shutdown: bool,
        oversized_direct: bool,
    ) -> PacingDispatch {
        let delay_ms = now_ms.saturating_sub(entry.enqueued_ms).max(0);
        if delay_ms > self.counters.dispatch_delay_ms_max {
            self.counters.dispatch_delay_ms_max = delay_ms;
        }
        let warn_delay = warning_delay(delay_ms);
        if warn_delay {
            self.counters.warn_30s_total = self.counters.warn_30s_total.saturating_add(1);
        }
        if bypass {
            self.counters.bypass_sends_total = self.counters.bypass_sends_total.saturating_add(1);
        }
        if shutdown {
            self.counters.shutdown_drained_total =
                self.counters.shutdown_drained_total.saturating_add(1);
        }
        PacingDispatch {
            entry,
            delay_ms,
            bypass,
            shutdown,
            warn_delay,
            oversized_direct,
        }
    }

    fn sync_pending_counters(&mut self) {
        self.counters.pending_current = u64::try_from(self.queue.len()).unwrap_or(u64::MAX);
        self.counters.pending_bytes_current = self.pending_bytes;
    }

    /// 入队一个周期请求（R7 §2.5 写死算法：合并按净增量、队列满循环 FIFO 队头 bypass、
    /// 仅队列空且新项自身 >MAX 才直发新项）。返回需立即发送的 bypass 列表（FIFO 序）。
    pub fn enqueue(&mut self, entry: PacingEntry, now_ms: i64) -> PacingEnqueueOutcome {
        let mut outcome = PacingEnqueueOutcome::default();
        if !self.enabled() {
            outcome.ended_tokens.push(entry.pending_token);
            return outcome;
        }
        self.counters.enqueued_total = self.counters.enqueued_total.saturating_add(1);
        let new_bytes = entry.bytes();
        let max = u128::from(MAX_SAVE_PACING_BYTES);

        // 同 chr 已有 pending 条目 E？
        if let Some(idx) = self
            .queue
            .iter()
            .position(|e| e.chr_name.eq_ignore_ascii_case(&entry.chr_name))
        {
            self.counters.coalesced_total = self.counters.coalesced_total.saturating_add(1);
            let old_bytes = self.queue[idx].bytes();
            let old_token = self.queue[idx].pending_token;
            if old_token != entry.pending_token {
                outcome.ended_tokens.push(entry.pending_token);
            }
            let mut projected =
                u128::from(self.pending_bytes) - u128::from(old_bytes) + u128::from(new_bytes);
            if projected <= max {
                let e = self.queue.get_mut(idx).expect("idx from position");
                e.account = entry.account;
                e.packet = entry.packet;
                e.enqueued_ms = entry.enqueued_ms;
                e.source = entry.source;
                // 保留原 token（已存在条目唯一 token；若 incoming token 不同已记入 ended）
                self.pending_bytes = u64::try_from(projected).unwrap_or(MAX_SAVE_PACING_BYTES);
                self.sync_pending_counters();
                return outcome;
            }
            // 循环按 FIFO 弹队头，直到 projected <= MAX 或队列为空；
            // 合并目标 E 成为队头时以最新快照派发，绝不移动队尾。
            while !self.queue.is_empty() && projected > max {
                let head = self.queue.pop_front().expect("non-empty");
                self.pending_bytes = self.pending_bytes.saturating_sub(head.bytes());
                if head.chr_name.eq_ignore_ascii_case(&entry.chr_name)
                    || head.pending_token == old_token
                {
                    let mut latest = head;
                    latest.account = entry.account.clone();
                    latest.packet = entry.packet.clone();
                    latest.enqueued_ms = entry.enqueued_ms;
                    latest.source = entry.source;
                    let d = self.make_dispatch(latest, now_ms, true, false, false);
                    outcome.bypass.push(d);
                    self.sync_pending_counters();
                    return outcome;
                }
                let d = self.make_dispatch(head, now_ms, true, false, false);
                outcome.bypass.push(d);
                // E 仍在队列中：pending_bytes 仍含 E.old_bytes
                projected =
                    u128::from(self.pending_bytes) - u128::from(old_bytes) + u128::from(new_bytes);
            }
            // 队列清空仍未收敛：E 只可能是最后一个条目（在上轮被弹出返回），不会到这里。
            // 若 E 仍在队列且 projected <= MAX：原位更新。
            if let Some(i) = self
                .queue
                .iter()
                .position(|e| e.chr_name.eq_ignore_ascii_case(&entry.chr_name))
            {
                let e = self.queue.get_mut(i).expect("idx from position");
                e.account = entry.account;
                e.packet = entry.packet;
                e.enqueued_ms = entry.enqueued_ms;
                e.source = entry.source;
                self.pending_bytes = u64::try_from(projected).unwrap_or(MAX_SAVE_PACING_BYTES);
            }
            self.sync_pending_counters();
            return outcome;
        }

        // 同 chr 无 pending（新请求）：new+1（到达即计，最终入队或 oversized 直发都只计一次）。
        self.counters.new_total = self.counters.new_total.saturating_add(1);
        let mut projected = u128::from(self.pending_bytes) + u128::from(new_bytes);
        while !self.queue.is_empty() && projected > max {
            let head = self.queue.pop_front().expect("non-empty");
            self.pending_bytes = self.pending_bytes.saturating_sub(head.bytes());
            let d = self.make_dispatch(head, now_ms, true, false, false);
            outcome.bypass.push(d);
            projected = u128::from(self.pending_bytes) + u128::from(new_bytes);
        }
        if projected <= max {
            self.pending_bytes = u64::try_from(projected).unwrap_or(MAX_SAVE_PACING_BYTES);
            self.queue.push_back(entry);
        } else {
            // 队列必为空且 new_bytes > MAX（异常超大单包）：不入队，直接 bypass + WRN 标记。
            debug_assert!(self.queue.is_empty());
            let d = self.make_dispatch(entry, now_ms, true, false, true);
            outcome.bypass.push(d);
        }
        self.sync_pending_counters();
        outcome
    }

    /// 正常 token 派发（先补充 token）；返回按 FIFO 的派发项。
    pub fn pump(&mut self, now_ms: i64) -> Vec<PacingDispatch> {
        if !self.enabled() {
            return Vec::new();
        }
        self.refill(now_ms);
        let mut out = Vec::new();
        while self.tokens > 0 {
            let Some(entry) = self.queue.pop_front() else {
                break;
            };
            self.pending_bytes = self.pending_bytes.saturating_sub(entry.bytes());
            self.tokens = self.tokens.saturating_sub(1);
            self.counters.sends_total = self.counters.sends_total.saturating_add(1);
            let d = self.make_dispatch(entry, now_ms, false, false, false);
            out.push(d);
        }
        self.sync_pending_counters();
        out
    }

    /// 关服排空：把队列全部按 FIFO 绕过 token 派发并清空（计 bypass + shutdown_drained）。
    pub fn shutdown_drain(&mut self, now_ms: i64) -> Vec<PacingDispatch> {
        if !self.enabled() {
            return Vec::new();
        }
        let mut out = Vec::new();
        while let Some(entry) = self.queue.pop_front() {
            self.pending_bytes = self.pending_bytes.saturating_sub(entry.bytes());
            let d = self.make_dispatch(entry, now_ms, true, true, false);
            out.push(d);
        }
        self.sync_pending_counters();
        out
    }

    /// 直接保存覆盖同 chr 的全部 pending 条目（FIFO 原位删）；计 `superseded_total`。
    pub fn supersede_chr(&mut self, chr_name: &str) -> Vec<PacingEntry> {
        if !self.enabled() {
            return Vec::new();
        }
        let mut removed = Vec::new();
        let mut keep = VecDeque::with_capacity(self.queue.len());
        while let Some(e) = self.queue.pop_front() {
            if e.chr_name.eq_ignore_ascii_case(chr_name) {
                self.pending_bytes = self.pending_bytes.saturating_sub(e.bytes());
                self.counters.superseded_total = self.counters.superseded_total.saturating_add(1);
                removed.push(e);
            } else {
                keep.push_back(e);
            }
        }
        self.queue = keep;
        self.sync_pending_counters();
        removed
    }

    /// 阶段 4 迁移 sink（仅纯状态/单测；阶段 2 生产不调用）：记录曾进 pacing 队列的条目
    /// 离开队列进入 waiting_save（含防御性合并）；调用方需先从 queue 移除并调整 pending_bytes。
    pub fn note_deferred_to_waiting(&mut self, n: u64) {
        self.counters.deferred_to_waiting_total =
            self.counters.deferred_to_waiting_total.saturating_add(n);
    }

    /// 发送失败（send Err 等非断链失败）：计 `pacing_send_fail_total`。
    pub fn note_send_fail(&mut self) {
        self.counters.send_fail_total = self.counters.send_fail_total.saturating_add(1);
    }

    /// 派发时链路未连接：跳过，计 `pacing_disconnected_total` 与 `pacing_send_fail_total`。
    pub fn note_disconnected(&mut self) {
        self.counters.disconnected_total = self.counters.disconnected_total.saturating_add(1);
        self.counters.send_fail_total = self.counters.send_fail_total.saturating_add(1);
    }

    /// 派发项出队后 DB 链路未装配（`db == None`）：跳过并把它从发送/绕过节流 sink 改记入
    /// `pacing_discarded_no_db_total`（守恒式 `new = pending + sends + bypass + ... + discarded_no_db`
    /// 不双计；关服排空子集相应回冲）。
    pub fn note_discarded_no_db_after_pop(&mut self, bypass: bool, shutdown: bool) {
        if bypass {
            self.counters.bypass_sends_total = self.counters.bypass_sends_total.saturating_sub(1);
        } else {
            self.counters.sends_total = self.counters.sends_total.saturating_sub(1);
        }
        if shutdown {
            self.counters.shutdown_drained_total =
                self.counters.shutdown_drained_total.saturating_sub(1);
        }
        self.counters.discarded_no_db_total = self.counters.discarded_no_db_total.saturating_add(1);
    }

    /// 尚无出队记账时的纯 no-db 丢弃计数（仅测试/未来路径；生产派发用 after_pop）。
    #[allow(dead_code)]
    pub fn note_discarded_no_db(&mut self) {
        self.counters.discarded_no_db_total = self.counters.discarded_no_db_total.saturating_add(1);
    }

    /// 阶段 4 防御性合并的纯状态迁移（供阶段 2/4 共用单测）：把 incoming 条目从 pacing queue
    /// 移除并记 deferred（若 incoming 已带 token 且与 existing 不同，返回需 end 的 token）。
    pub fn take_pacing_entry_for_waiting_merge(
        &mut self,
        chr_name: &str,
        existing_waiting_token: Option<u64>,
    ) -> Option<(PacingEntry, Vec<u64>)> {
        if !self.enabled() {
            return None;
        }
        let idx = self
            .queue
            .iter()
            .position(|e| e.chr_name.eq_ignore_ascii_case(chr_name))?;
        let entry = self.queue.remove(idx).expect("idx from position");
        self.pending_bytes = self.pending_bytes.saturating_sub(entry.bytes());
        self.note_deferred_to_waiting(1);
        let (_kept, ended) = reconcile_waiting_merge(existing_waiting_token, entry.pending_token);
        self.sync_pending_counters();
        Some((entry, ended))
    }
}

#[cfg(test)]
pub(crate) static T344_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(chr: &str, acct: &str, bytes: usize, token: u64, now: i64) -> PacingEntry {
        PacingEntry {
            chr_name: chr.to_string(),
            account: acct.to_string(),
            packet: vec![u8::try_from(token % 251).unwrap_or(0); bytes],
            enqueued_ms: now,
            source: PacingSource::PeriodicZone0 { save_time: 5000 },
            pending_token: token,
        }
    }

    fn names(items: &[PacingDispatch]) -> Vec<String> {
        items.iter().map(|d| d.entry.chr_name.clone()).collect()
    }

    #[test]
    fn env_parse_off_on_invalid() {
        assert_eq!(parse_config_value(None), (PacingMode::Off, false));
        assert_eq!(parse_config_value(Some("")), (PacingMode::Off, false));
        assert_eq!(parse_config_value(Some(" 0 ")), (PacingMode::Off, false));
        assert_eq!(
            parse_config_value(Some("8")),
            (PacingMode::On { k: 8 }, false)
        );
        assert_eq!(
            parse_config_value(Some(" 2 ")),
            (PacingMode::On { k: 2 }, false)
        );
        assert_eq!(parse_config_value(Some("abc")), (PacingMode::Off, true));
        assert_eq!(parse_config_value(Some("-1")), (PacingMode::Off, true));
        assert_eq!(parse_config_value(Some("1.5")), (PacingMode::Off, true));
        assert_eq!(
            parse_config_value(Some("999999999999999999999999")),
            (PacingMode::Off, true)
        );
    }

    /// 2-R1 token bucket：K=1 同 tick 到点 N 条，只派发 ≤K，其余留队，之后逐 tick 派发。
    #[test]
    fn r1_token_bucket_caps_sends_per_second() {
        let mut p = SavePacing::new(PacingMode::On { k: 1 });
        for i in 0..3 {
            let o = p.enqueue(entry(&format!("c{i}"), "a", 10, i + 1, 1000), 1000);
            assert!(o.bypass.is_empty());
        }
        let out = p.pump(1000);
        assert_eq!(names(&out), vec!["c0"], "K=1 首 tick 至多 1 条");
        assert_eq!(p.pending_len(), 2);
        assert!(p.pump(1001).is_empty(), "不足 1s 不得补充 token");
        assert_eq!(p.tokens(), 0);
        let out = p.pump(2000);
        assert_eq!(names(&out), vec!["c1"]);
        let out = p.pump(3000);
        assert_eq!(names(&out), vec!["c2"]);
        assert!(p.counters().conservation_ok());
    }

    /// 2-R2 补充算术含 carry：跨 1000ms 边界多 tick 不丢余数、不漂移（K=3 每 1000ms 3 token）。
    #[test]
    fn r2_refill_uses_carry_without_drift() {
        let mut p = SavePacing::new(PacingMode::On { k: 3 });
        p.tokens = 0;
        p.last_refill_ms = Some(0);
        // 333ms * 3 = 999ms-token ⇒ 0 add, carry=999
        p.refill(333);
        assert_eq!(p.tokens(), 0);
        assert_eq!(p.carry_rem, 999);
        // +1ms: 4*3+999=1011 ⇒ add 1, carry 11
        p.refill(334);
        assert_eq!(p.tokens(), 1);
        assert_eq!(p.carry_rem, 2);
        // 再走 1000ms: 3000+2=3002 ⇒ add 3 (capped 3), carry 2
        p.refill(1334);
        assert_eq!(p.tokens(), 3);
        assert_eq!(p.carry_rem, 2);
    }

    /// 2-R20 极大 K / elapsed 不 panic、不回绕、tokens<=K、carry<1000。
    #[test]
    fn r20_refill_u128_saturates_at_huge_k_and_elapsed() {
        for k in [u64::MAX / 2, u64::MAX] {
            let mut p = SavePacing::new(PacingMode::On { k });
            p.tokens = 0;
            p.last_refill_ms = Some(0);
            p.carry_rem = 999;
            p.refill(i64::MAX);
            assert!(p.tokens() <= k);
            assert!(p.carry_rem < 1000);
            assert_eq!(p.tokens(), k, "极大 elapsed 应补满至 K 上限");
            // 再调用一次同样安全
            p.refill(i64::MAX);
            assert!(p.tokens() <= k);
            assert!(p.carry_rem < 1000);
        }
    }

    /// 2-R3/2-R4 队列满：5+58+10 反例必须循环 FIFO 弹头，C 只能追加队尾/绝不越旧项。
    #[test]
    fn r3_r4_queue_full_loops_fifo_heads_no_jump() {
        const MIB: usize = 1024 * 1024;
        let mut p = SavePacing::new(PacingMode::On { k: 10 });
        // 构造：A=5MiB 队头 + old2=30MiB + old3=28MiB（总 63MiB）
        let o = p.enqueue(entry("A", "acctA", 5 * MIB, 1, 1000), 1000);
        assert!(o.bypass.is_empty());
        p.enqueue(entry("B", "acctB", 30 * MIB, 2, 1001), 1001);
        p.enqueue(entry("C0", "acctC0", 28 * MIB, 3, 1002), 1002);
        assert_eq!(p.pending_bytes(), 63 * MIB as u64);
        // 新项 C=10MiB：63+10=73>64 ⇒ 弹 A(5)→58+10=68>64 ⇒ 再弹 B(30)→28+10=38<=64
        let out = p.enqueue(entry("D", "acctD", 10 * MIB, 4, 2000), 2000);
        assert_eq!(names(&out.bypass), vec!["A", "B"], "按 FIFO 循环弹头");
        let entries = p.pending_entries();
        let pending_names: Vec<&str> = entries.iter().map(|e| e.chr_name.as_str()).collect();
        assert_eq!(
            pending_names,
            vec!["C0", "D"],
            "剩余旧项仍在 D 之前，D 只追加队尾"
        );
        assert_eq!(p.pending_bytes(), (28 + 10) * MIB as u64);
        assert!(out.bypass.iter().all(|d| d.bypass));
        assert!(p.counters().conservation_ok());
    }

    /// 2-R24 合并净增量：E 2MiB→6MiB，pending=63MiB ⇒ projected=67>64，只按净增量弹头；
    /// E 成为队头时派发最新快照，不进队尾。
    #[test]
    fn r24_merge_uses_net_delta_and_latest_snapshot() {
        const MIB: usize = 1024 * 1024;
        let mut p = SavePacing::new(PacingMode::On { k: 10 });
        // A(1), B(2), C(60) total63; E is B (2MiB); grow B to 6MiB => projected 67>64
        p.enqueue(entry("A", "a", MIB, 1, 0), 0);
        p.enqueue(entry("B", "a", 2 * MIB, 2, 1), 1);
        p.enqueue(entry("C", "a", 60 * MIB, 3, 2), 2);
        assert_eq!(p.pending_bytes(), 63 * MIB as u64);
        // B 更新为 6MiB：need pending <= 58+? net: 63-2+6=67>64 => pop A(1) => 62+? =59? calculate:
        // after pop A: pending 62; projected = 62 - 2 + 6 = 66 >64 => pop B (target!) latest 6MiB.
        let mut latest = entry("B", "a", 6 * MIB, 2, 100);
        latest.packet[0] = 0xAA;
        let out = p.enqueue(latest, 100);
        assert_eq!(names(&out.bypass), vec!["A", "B"]);
        assert_eq!(out.bypass[1].entry.packet.len(), 6 * MIB);
        assert_eq!(out.bypass[1].entry.packet[0], 0xAA, "派发最新快照");
        assert!(out.bypass[1].entry.enqueued_ms == 100);
        assert_eq!(p.pending_entries().len(), 1);
        assert_eq!(p.pending_entries()[0].chr_name, "C");
        assert!(p.counters().conservation_ok());
        assert_eq!(p.counters().coalesced_total, 1);
        assert_eq!(p.counters().new_total, 3, "合并更新不计 new");

        // 净增量 vs 全量判别：pending=62（A10+E10+C42），E 10→12：
        // 净增量 projected=62-10+12=64<=64 ⇒ 必须原位更新、0 bypass；
        // 若误用全量 pending+new=74>64 会多弹队头 A（本变异存活 ⇒ 此断言杀死）。
        const MIB2: usize = 1024 * 1024;
        let mut q = SavePacing::new(PacingMode::On { k: 10 });
        q.enqueue(entry("A", "a", 10 * MIB2, 1, 0), 0);
        q.enqueue(entry("E", "a", 10 * MIB2, 2, 1), 1);
        q.enqueue(entry("C", "a", 42 * MIB2, 3, 2), 2);
        assert_eq!(q.pending_bytes(), 62 * MIB2 as u64);
        let mut e_latest = entry("E", "a", 12 * MIB2, 2, 50);
        e_latest.packet[0] = 0x5A;
        let out = q.enqueue(e_latest, 50);
        assert!(out.bypass.is_empty(), "净增量 64<=64 不得弹任何旧项");
        let es = q.pending_entries();
        let order: Vec<&str> = es.iter().map(|e| e.chr_name.as_str()).collect();
        assert_eq!(order, vec!["A", "E", "C"], "原位更新保 FIFO 位置");
        assert_eq!(es[1].packet.len(), 12 * MIB2);
        assert_eq!(es[1].packet[0], 0x5A);
        assert_eq!(q.pending_bytes(), 64 * MIB2 as u64);
        assert!(q.counters().conservation_ok());
    }

    /// 2-R24 变体：合并后仍 <= 64MiB 必须原位更新（保 FIFO 位置），不弹头、不进队尾。
    #[test]
    fn r24_merge_in_place_keeps_position_when_fits() {
        let mut p = SavePacing::new(PacingMode::On { k: 10 });
        p.enqueue(entry("A", "a", 10, 1, 0), 0);
        p.enqueue(entry("B", "a", 10, 2, 1), 1);
        p.enqueue(entry("C", "a", 10, 3, 2), 2);
        let mut latest = entry("A", "a", 12, 1, 50);
        latest.packet[0] = 0x55;
        let out = p.enqueue(latest, 50);
        assert!(out.bypass.is_empty());
        let entries = p.pending_entries();
        assert_eq!(entries[0].chr_name, "A", "合并保留原 FIFO 位置");
        assert_eq!(entries[0].packet.len(), 12);
        assert_eq!(entries[0].packet[0], 0x55);
        assert_eq!(p.pending_bytes(), 32);
        assert_eq!(p.counters().coalesced_total, 1);
        assert_eq!(p.counters().new_total, 3);
        assert!(p.counters().conservation_ok());
    }

    /// 2-R25 队列空 oversized 直发；队列非空 oversized 新项先按 FIFO 弹空旧项再直发新项（最后）。
    #[test]
    fn r25_oversized_direct_only_after_queue_empty() {
        let max = usize::try_from(MAX_SAVE_PACING_BYTES).expect("64MiB fits usize");
        let mut p = SavePacing::new(PacingMode::On { k: 10 });
        let out = p.enqueue(entry("X", "a", max + 1, 9, 0), 0);
        assert_eq!(names(&out.bypass), vec!["X"]);
        assert!(out.bypass[0].oversized_direct);
        assert_eq!(p.pending_len(), 0);
        assert_eq!(p.counters().new_total, 1);
        assert_eq!(p.counters().bypass_sends_total, 1);

        let mut p2 = SavePacing::new(PacingMode::On { k: 10 });
        p2.enqueue(entry("A", "a", 10, 1, 0), 0);
        p2.enqueue(entry("B", "a", 10, 2, 1), 1);
        let out = p2.enqueue(entry("Y", "a", max + 1, 3, 2), 2);
        assert_eq!(
            names(&out.bypass),
            vec!["A", "B", "Y"],
            "旧项先按 FIFO 弹空，Y 最后直发"
        );
        assert!(out.bypass[2].oversized_direct);
        assert_eq!(p2.pending_len(), 0);
        assert!(p2.counters().conservation_ok());
    }

    /// 2-R22 oversized 直发计 new+bypass 且守恒；on fired 语义在 lib 测试。
    #[test]
    fn r22_oversized_conservation() {
        let max = usize::try_from(MAX_SAVE_PACING_BYTES).expect("64MiB fits usize");
        let mut p = SavePacing::new(PacingMode::On { k: 1 });
        let out = p.enqueue(entry("X", "a", max + 1, 1, 0), 0);
        assert_eq!(out.bypass.len(), 1);
        let c = p.counters();
        assert_eq!(c.enqueued_total, 1);
        assert_eq!(c.new_total, 1);
        assert_eq!(c.coalesced_total, 0);
        assert_eq!(c.bypass_sends_total, 1);
        assert_eq!(c.pending_current, 0);
        assert_eq!(c.pending_bytes_current, 0);
        assert!(c.conservation_ok());
    }

    /// 2-R5/2-R21 合并：保留最新快照/来源/save_time、保留位置、不计 new。
    #[test]
    fn r5_r21_coalesce_updates_snapshot_source_and_keeps_position() {
        let mut p = SavePacing::new(PacingMode::On { k: 10 });
        p.enqueue(entry("A", "a", 10, 1, 100), 100);
        p.enqueue(entry("B", "a", 10, 2, 100), 100);
        let mut upd = entry("A", "a", 20, 1, 500);
        upd.packet[0] = 0x77;
        upd.source = PacingSource::PeriodicZoneK;
        let out = p.enqueue(upd, 500);
        assert!(out.bypass.is_empty());
        let entries = p.pending_entries();
        assert_eq!(entries[0].chr_name, "A");
        assert_eq!(entries[0].packet.len(), 20);
        assert_eq!(entries[0].packet[0], 0x77);
        assert_eq!(entries[0].source, PacingSource::PeriodicZoneK);
        assert_eq!(entries[0].enqueued_ms, 500);
        assert_eq!(p.counters().coalesced_total, 1);
        assert_eq!(p.counters().new_total, 2);
        assert_eq!(p.counters().pending_bytes_current, 30);
        assert!(p.counters().conservation_ok());
    }

    /// 2-R15 延迟 >30s：dispatch_delay_ms_max 更新 + warn_30s_total 计数 + warn_delay 标记。
    #[test]
    fn r15_delay_over_30s_warns_and_tracks_max() {
        let mut p = SavePacing::new(PacingMode::On { k: 5 });
        p.enqueue(entry("A", "a", 10, 1, 1_000), 1_000);
        let out = p.pump(1_000 + SAVE_PACING_WARN_MS + 1);
        assert_eq!(out.len(), 1);
        assert!(out[0].warn_delay);
        assert_eq!(out[0].delay_ms, SAVE_PACING_WARN_MS + 1);
        assert_eq!(p.counters().dispatch_delay_ms_max, SAVE_PACING_WARN_MS + 1);
        assert_eq!(p.counters().warn_30s_total, 1);
    }

    /// 2-R13 关服排空：全部 FIFO bypass、不耗 token、清 pending、shutdown_drained 计数。
    #[test]
    fn r13_shutdown_drain_bypasses_all_fifo_and_clears() {
        let mut p = SavePacing::new(PacingMode::On { k: 1 });
        for i in 0..3 {
            p.enqueue(entry(&format!("c{i}"), "a", 10, i + 1, 1000), 1000);
        }
        p.tokens = 0;
        let out = p.shutdown_drain(2000);
        assert_eq!(names(&out), vec!["c0", "c1", "c2"]);
        assert!(out.iter().all(|d| d.bypass && d.shutdown));
        assert_eq!(p.pending_len(), 0);
        assert_eq!(p.pending_bytes(), 0);
        assert_eq!(p.tokens(), 0, "bypass 不耗 token");
        let c = p.counters();
        assert_eq!(c.bypass_sends_total, 3);
        assert_eq!(c.shutdown_drained_total, 3);
        assert!(c.conservation_ok());
    }

    /// 2-R11 直接保存覆盖：删除同 chr pending、计 superseded、原序其他保留；2-R27 双 token 仲裁。
    #[test]
    fn r11_r27_supersede_and_token_reconciliation() {
        let mut p = SavePacing::new(PacingMode::On { k: 0 });
        p.enqueue(entry("A", "a", 10, 1, 0), 0);
        p.enqueue(entry("B", "a", 10, 2, 0), 0);
        let removed = p.supersede_chr("a");
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].pending_token, 1);
        assert_eq!(p.pending_entries().len(), 1);
        assert_eq!(p.pending_entries()[0].chr_name, "B");
        assert_eq!(p.counters().superseded_total, 1);
        assert!(p.counters().conservation_ok());

        let (kept, ended) = reconcile_direct_override(&[7, 3, 7]);
        assert_eq!(kept, Some(3), "保留最小 token id");
        assert_eq!(ended, vec![7], "其余 token 恰一次 end");
        let (kept, ended) = reconcile_direct_override(&[]);
        assert_eq!(kept, None);
        assert!(ended.is_empty());
    }

    /// 2-R27 waiting_save 已有 T1、pacing T2 防御性合并：保留 T1、T2 结束恰一次；
    /// 入队直接并入 waiting 不产生 pacing 条目/不计 deferred（纯 helper 口径）。
    #[test]
    fn r27_waiting_merge_token_and_deferred_rules() {
        let (kept, ended) = reconcile_waiting_merge(Some(11), 12);
        assert_eq!(kept, 11);
        assert_eq!(ended, vec![12]);
        let (kept, ended) = reconcile_waiting_merge(None, 12);
        assert_eq!(kept, 12);
        assert!(ended.is_empty());

        let mut p = SavePacing::new(PacingMode::On { k: 0 });
        p.enqueue(entry("A", "a", 10, 7, 0), 0);
        p.enqueue(entry("B", "a", 10, 8, 0), 0);
        // 防御性：pacing B(T2=8) 遇已有 waiting token T1=3
        let (entry, ended) = p
            .take_pacing_entry_for_waiting_merge("B", Some(3))
            .expect("B exists");
        assert_eq!(entry.pending_token, 8);
        assert_eq!(ended, vec![8], "T2 需 end 恰一次");
        let c = p.counters();
        assert_eq!(c.deferred_to_waiting_total, 1);
        assert_eq!(c.pending_current, 1);
        assert_eq!(c.pending_bytes_current, 10, "T2 字节从 pacing 账本移除");
        assert!(c.conservation_ok());
    }

    /// 2-R17 跨源合并/store：最新 source/save_time 覆盖旧值。
    #[test]
    fn r17_cross_source_merge_latest_wins() {
        let mut p = SavePacing::new(PacingMode::On { k: 0 });
        let mut z0 = entry("A", "a", 10, 1, 0);
        z0.source = PacingSource::PeriodicZone0 { save_time: 5000 };
        p.enqueue(z0, 0);
        let mut zk = entry("A", "a", 10, 1, 10);
        zk.source = PacingSource::PeriodicZoneK;
        p.enqueue(zk, 10);
        assert_eq!(p.pending_entries()[0].source, PacingSource::PeriodicZoneK);
        let mut z02 = entry("A", "a", 10, 1, 20);
        z02.source = PacingSource::PeriodicZone0 { save_time: 7000 };
        p.enqueue(z02, 20);
        assert_eq!(
            p.pending_entries()[0].source,
            PacingSource::PeriodicZone0 { save_time: 7000 }
        );
    }

    /// 2-R18 发送失败/断链计数不破坏守恒；2-R14 db none 丢弃计数。
    #[test]
    fn r14_r18_send_result_counters_and_conservation() {
        let mut p = SavePacing::new(PacingMode::On { k: 1 });
        p.enqueue(entry("A", "a", 10, 1, 0), 0);
        let out = p.pump(0);
        assert_eq!(out.len(), 1);
        p.note_send_fail();
        let c = p.counters();
        assert_eq!(c.sends_total, 1);
        assert_eq!(c.send_fail_total, 1);
        assert!(c.conservation_ok());

        let mut p2 = SavePacing::new(PacingMode::On { k: 1 });
        p2.enqueue(entry("A", "a", 10, 1, 0), 0);
        let _ = p2.pump(0);
        p2.note_disconnected();
        let c = p2.counters();
        assert_eq!(c.disconnected_total, 1);
        assert_eq!(c.send_fail_total, 1);
        assert!(c.conservation_ok());

        let mut p3 = SavePacing::new(PacingMode::On { k: 1 });
        p3.enqueue(entry("A", "a", 10, 1, 0), 0);
        let _ = p3.pump(0);
        p3.note_discarded_no_db_after_pop(false, false);
        let c = p3.counters();
        assert_eq!(c.discarded_no_db_total, 1);
        assert_eq!(c.sends_total, 0, "无链路跳过从 sends sink 回冲");
        assert!(c.conservation_ok());
    }

    /// 2-R16 off 路径：不建队列/不计数/任何操作无输出（纯 off）。
    #[test]
    fn r16_off_is_inert() {
        let mut p = SavePacing::new(PacingMode::Off);
        let mut e = entry("A", "a", 10, 1, 0);
        e.pending_token = 1;
        let out = p.enqueue(e, 0);
        assert_eq!(out.bypass.len(), 0);
        assert_eq!(
            out.ended_tokens,
            vec![1],
            "off 调用属错误用法，token 交回释放"
        );
        assert!(p.pump(1000).is_empty());
        assert!(p.shutdown_drain(1000).is_empty());
        assert_eq!(p.pending_len(), 0);
        assert_eq!(p.counters(), PacingCounters::default());
    }
}
