//! 卡 `openmir2-gateway-backpressure-frame-drop`：网关背压的**策略 + 观测层**（总监裁决 A+B）。
//!
//! oracle `ChannelMessageHandler.ProcessBufferSend` 在两个分支**直接 return**、不留任何计数/日志：
//! ① `SendChecked > 0`（等网关回 `GM_RECEIVE_OK`，`:58-66`）——包括「刚超时清零、这一包仍压住」；
//! ② 单包就超 `CheckBlock*10` 且累计为 0（`:76-79`）。`game-svr` 的 `send_decision`/`send_gate_msg`
//! 逐条照搬了这两个丢帧点 ⇒ 高负载下是**静默丢包**（2026-11-15 03:00 窗口：716 条 SM_LOGON 里
//! 330 Send / 386 Hold，bot 侧 `in_world=330` 与 Send 数完全相等）。
//!
//! 总监裁决取 **A+B 混合**（本模块所在的这批实现）：
//!
//! - **A**：`SendChecked > 0` 的帧不再丢，按 FIFO 进 per-gate 有界队列（[`gate_queue`](crate::gate_queue)，
//!   默认 256KiB/4096 帧），回显/超时清零后**按序补发**。
//! - **B**：队列满 ⇒ **拒绝**该帧：计数 + 结构化日志 + 对该会话发 `GM_CLOSE`（客户端可见断开），
//!   不是静默丢（见 [`DropStats::note_overflow`] 与 `send_gate_msg` 的 overflow 分支）。
//! - **仍保持 oracle 的另一个丢点**：单包就超 `CheckBlock*10`（`:76-79`）——这种帧永远无法在
//!   流控前提下发出去，照 oracle 丢弃，但**必须计数 + 日志**（[`DropStats::note_oversize`]）。
//!
//! ## 两条通道（卡 `openmir2-gateway-frame-criticality-queue`，总监 2026-11-15 加严）
//!
//! 分类见 [`crate::gate_criticality`]：**关键帧**（登录/控制/持久状态）走上面的 A+B 队列；
//! **非关键帧**（AOI 位置/动作/状态类，如 `SM_TURN`/`SM_FEATURECHANGED`/`SM_CHARSTATUSCHANGED`）
//! **完全绕开队列**——队列非空或 `SendChecked>0` 时立即丢弃并计数（`drop_noncritical`），
//! 能直发时直发；**永不入队、永不因它关会话**。
//!
//! 关键帧溢出（B）按**会话阶段**分流（`rejected_sessions` 500/500 的反例裁决）：
//!
//! - **未进世界** ⇒ 明确拒绝登录：计数 `reject_login` + 对该会话发 `GM_CLOSE`（客户端可见断开）；
//! - **已进世界** ⇒ **绝不关会话**：丢弃这一帧并标记降级（`degrade_inworld` + 每会话标记），
//!   队列保持有界（不扩容、不清空），会话继续用既有队列/回显路径存活；
//! - `close_inworld`（针对已进世界会话发过 `GM_CLOSE` 的次数）**目标恒为 0**——它由
//!   [`DropStats::note_close_sent`] 在真正写出 `GM_CLOSE` 时按 `in_world` 记账，是这条不变量的
//!   可观测面（删掉降级分支会让它涨起来）。
//!
//! ## 顺序硬约束（总监裁决，实现见 `lib.rs::send_gate_msg`/`flush_pending`）
//!
//! **flush 只在 `SendChecked` 清零后、任何新帧直发之前完成**；否则共享 FIFO 会让同一会话的
//! `SM_SERVERUSERINDEX → SM_LOGON` 乱序——**乱序比丢帧更难查，因为不报错**。本模块只负责
//! 计数与日志，顺序由 `lib.rs` 的入队/补发路径保证。
//!
//! ## 指标口径（卡 `openmir2-gateway-observability-gauge`）
//!
//! - `degraded_sessions` 在输出里改名 **`degraded_sessions_total_capped`**：去重集合的**累计值**，
//!   集合上限 [`MAX_CLOSED_SESSIONS`] 且**从不清理** ⇒ 只增、到顶即恒定。「现在还降级吗」看
//!   新增的 **`degraded_sessions_current`**（会话释放/重入时移除）。
//! - `max_depth_frames_hw` / `max_depth_bytes_hw` 是**历史高水位**；当前深度看
//!   **`depth_frames` / `depth_bytes`**（最近一次事件时采样）。
//! - 队列账目闭合：`queued = flushed + purged + dequeued_oversize + 队列当前深度`。
//!   `purged_frames` = 会话释放清理掉的残留帧；`dequeued_oversize_frames` = 补发时按 oracle
//!   超阈值规则弹出丢弃的帧——这两类都「出队但未 flush」，此前会让 `queued−flushed` 被误读成
//!   队列深度（10k 实测出现 4097–4144 的假超限）。
//!
//! ## 曝光通道
//!
//! - **入队日志**（默认开）：`WRN`、每条 gate 线最多每 [`LOG_INTERVAL_MS`] 一条，
//!   `event=gate_frame_queued gate=… reason=SendChecked>0 ident=… session=… depth_frames=…`。
//! - **溢出日志**（默认开，独立限速）：`event=gate_frame_overflow gate=… reason=QueueFull
//!   ident=… session=… close_sent=…`——A5 归因「谁被拒了」看这条。
//! - **单包超阈值日志**（默认开，独立限速）：`event=gate_frame_drop reason=Oversize …`。
//! - **周期汇总**（默认开）：同一条 gate 线最早每 [`SUMMARY_INTERVAL_MS`] 在**有事件时**一条
//!   `event=gate_backpressure_summary`，含累计 queued/flushed/overflow/oversize 与队列高水位。
//! - **NDJSON**（仅 `MIR2_GATE_STATS_OUT=<dir>` 时）：汇总追加写 `<dir>/gate_stats.ndjson`，
//!   **累计值**——与 BotSrv `load_stats.ndjson`（`src/BotSrv/LoadMetrics.cs`）同口径：相邻两行
//!   差分即得窗口增量。行内含 `wall_ms`（绝对时钟）便于与窗口归档对齐。未设环境变量 ⇒ 不碰
//!   文件系统（生产默认零副作用）。
//!
//! 直方图键有上限（[`MAX_IDENT_KEYS`] / [`MAX_SESSION_KEYS`]），超出进 overflow 计数，防异常输入
//! 把内存撑爆。直方图统计的是**被拒绝的帧**（overflow + oversize）——即 A5 要归因的失败面；
//! 逐帧日志才是逐帧归因通道（reviewer F2 的口径）。

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// 统计输出目录（NDJSON）。未设 ⇒ 只走日志，不写文件。
pub(crate) const ENV_STATS_OUT: &str = "MIR2_GATE_STATS_OUT";

/// 同一条 gate 线的单类日志最小间隔（1s）。三类事件（queued/overflow/oversize）各自限速。
pub(crate) const LOG_INTERVAL_MS: i64 = 1_000;

/// 同一条 gate 线的汇总最小间隔（5s；与 BotSrv `load_stats.ndjson` 的 5s 采样同节奏）。
pub(crate) const SUMMARY_INTERVAL_MS: i64 = 5_000;

/// ident 直方图键上限（超出计入 `ident_overflow`）。
pub(crate) const MAX_IDENT_KEYS: usize = 48;

/// session 直方图键上限（超出计入 `session_overflow`）。
pub(crate) const MAX_SESSION_KEYS: usize = 48;

/// 已发 `GM_CLOSE` 的会话集合上限（去重用的内存上界；超出后仍发、只是不再去重）。
pub(crate) const MAX_CLOSED_SESSIONS: usize = 4096;

/// 汇总行里 top 列表的长度。
pub(crate) const TOP_N: usize = 5;

/// 溢出时对会话发 `GM_CLOSE` 的结果（落日志，便于证明「明确失败」真的发生）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseOutcome {
    /// 已写出 `GM_CLOSE`（客户端将看到断开）。
    Sent,
    /// 写 `GM_CLOSE` 失败（链路已坏；连接随后会被读错误收掉）。
    Failed,
    /// 该会话本连接内已发过 `GM_CLOSE`（去重）。
    Duplicate,
    /// 帧没有会话号（控制帧），无可关闭对象。
    NoSession,
}

impl CloseOutcome {
    fn sent(self) -> u8 {
        u8::from(self == CloseOutcome::Sent)
    }

    fn failed(self) -> u8 {
        u8::from(self == CloseOutcome::Failed)
    }

    fn as_str(self) -> &'static str {
        match self {
            CloseOutcome::Sent => "sent",
            CloseOutcome::Failed => "failed",
            CloseOutcome::Duplicate => "duplicate",
            CloseOutcome::NoSession => "no_session",
        }
    }
}

/// 非关键帧为什么没直发（只用于日志归因；两条都在 `drop_noncritical` 计数里）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NonCriticalDropReason {
    /// 本 gate 线正在等 `GM_RECEIVE_OK`（`SendChecked > 0` 未超时）⇒ 收不了。
    SendChecked,
    /// 关键帧队列非空：直发会越过积压（同会话乱序）⇒ 按「收不了」处理。
    CriticalPending,
}

impl NonCriticalDropReason {
    fn as_str(self) -> &'static str {
        match self {
            NonCriticalDropReason::SendChecked => "SendChecked>0",
            NonCriticalDropReason::CriticalPending => "CriticalPending",
        }
    }
}

/// 一次记账产生的待发日志（由调用方决定落到哪个日志通道）。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Note {
    /// 限速后的逐帧日志（`WRN`）。
    pub(crate) log: Option<String>,
    /// 周期汇总日志（`WRN`）。
    pub(crate) summary: Option<String>,
    /// 汇总的 NDJSON 形态（仅当配了 [`ENV_STATS_OUT`] 才写文件）。
    pub(crate) summary_json: Option<String>,
}

/// 卡 `openmir2-gate-noncritical-flood`（2026-12-08）：turn 帧合并槽开关（**默认关**；`=1` 开）。
///
/// 只对「本来就会丢」的非关键帧生效（见 `lib.rs::send_noncritical` 的两个丢弃分支），
/// 且只收 `SM_TURN(10)` / `SM_FEATURECHANGED(41)`（按 `(session, actor)` 留最新一帧）。
/// 窗口证据（2k 对拍 + gate stats 复算下降）后再单独一次变更翻默认开。
pub(crate) const ENV_COALESCE: &str = "MIR2_GATE_COALESCE";

/// 合并槽每会话帧数上限（总监 2026-12-08 定：256 actor/会话）。
pub(crate) const COALESCE_SESSION_MAX_FRAMES: usize = 256;

/// 合并槽每条 gate 线帧数上限（总监 2026-12-08 定：4096 帧/gate）。
pub(crate) const COALESCE_GATE_MAX_FRAMES: usize = 4096;

/// 合并槽空闲排空节拍（`gate_conn` select 定时臂；槽非空且可直发时 ≤100ms 内排空）。
pub(crate) const COALESCE_IDLE_FLUSH_MS: i64 = 100;

/// 可合并的 ident：turn 对（`SM_TURN` + `SM_FEATURECHANGED`，`RM_TURN` 支成对产生）。
///
/// 依据：两帧的内层 12B 命令头都带 actor 的 `Recog`，且「最新值即真相」；
/// 其余非关键 ident 维持现状丢弃（动作动画一次性；移动帧合并会改客户端插值，见卡面）。
#[must_use]
pub(crate) fn coalescible_ident(ident: u16) -> bool {
    ident == mir2_protocol::messages::SM_TURN || ident == mir2_protocol::messages::SM_FEATURECHANGED
}

/// 合并槽开关（进程级读一次；缺省 0，只有 `=1` 才开）。
pub(crate) fn coalesce_enabled_from_env() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os(ENV_COALESCE).is_some_and(|v| v == "1"))
}

/// 合并槽计数快照（汇总/NDJSON 用；`current` 是 gauge，`max` 是高水位）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CoalesceSnapshot {
    pub(crate) current: usize,
    pub(crate) max: usize,
    pub(crate) sent: u64,
    pub(crate) overwritten: u64,
    pub(crate) overflow: u64,
    pub(crate) purged: u64,
}

/// `(session, actor, ident)`：session 是网关 `SessionId`，actor 是内层命令头 `Recog`。
type CoalesceKey = (u32, i32, u16);

#[derive(Debug)]
struct SlotEntry {
    seq: u64,
    wire: Vec<u8>,
}

#[derive(Debug, Default)]
struct SessionSlots {
    count: usize,
}

/// 卡 `openmir2-gate-noncritical-flood`：**非关键 turn 帧合并槽**（默认关闭）。
///
/// 语义：只在「本来会丢」的决策点收帧（`send_noncritical` 的两个丢弃分支），同键
/// `(session, actor, ident)` **覆盖为最新**；`flush` 与直发同条件（`SendChecked == 0` 且
/// 关键队列空），按 `(session, actor, ident)` 升序发出（同 actor 的 10 必先于 41）。
/// **绝不越过关键帧积压、绝不改关键帧/直发路径。**
///
/// 有界：每会话 [`COALESCE_SESSION_MAX_FRAMES`] 帧、每 gate 线 [`COALESCE_GATE_MAX_FRAMES`] 帧；
/// 超限逐出**最旧**（按插入序 `seq`）并计数 `overflow`。内存上界 ≈ 4096 帧 × 帧长
/// （turn 帧通常 <150B）≈ 数百 KiB/gate 线，与既有 5MiB 队列口径同阶。
#[derive(Debug)]
pub(crate) struct CoalesceSlots {
    enabled: bool,
    slots: std::collections::BTreeMap<CoalesceKey, SlotEntry>,
    per_session: HashMap<u32, SessionSlots>,
    /// 全局最旧候选（惰性失效：堆顶 `seq` 与槽内不符即过期）；超 2×槽数+64 时重建。
    heap: std::collections::BinaryHeap<std::cmp::Reverse<(u64, CoalesceKey)>>,
    next_seq: u64,
    sent: u64,
    overwritten: u64,
    overflow: u64,
    purged: u64,
    max: usize,
}

impl Default for CoalesceSlots {
    fn default() -> Self {
        Self::new(coalesce_enabled_from_env())
    }
}

impl CoalesceSlots {
    /// 显式开关（测试与生产 `KeepAlive::default()` 都走这里）。
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            slots: std::collections::BTreeMap::new(),
            per_session: HashMap::new(),
            heap: std::collections::BinaryHeap::new(),
            next_seq: 1,
            sent: 0,
            overwritten: 0,
            overflow: 0,
            purged: 0,
            max: 0,
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// 测试读取面：某键是否仍在槽内。
    #[cfg(test)]
    pub(crate) fn contains(&self, session: u16, actor: i32, ident: u16) -> bool {
        self.slots.contains_key(&(u32::from(session), actor, ident))
    }

    pub(crate) fn snapshot(&self) -> CoalesceSnapshot {
        CoalesceSnapshot {
            current: self.slots.len(),
            max: self.max,
            sent: self.sent,
            overwritten: self.overwritten,
            overflow: self.overflow,
            purged: self.purged,
        }
    }

    /// 入槽（同键覆盖为最新）。关闭时零副作用返回 `false`。
    pub(crate) fn insert(&mut self, session: u16, actor: i32, ident: u16, wire: &[u8]) -> bool {
        if !self.enabled {
            return false;
        }
        let key: CoalesceKey = (u32::from(session), actor, ident);
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if let Some(entry) = self.slots.get_mut(&key) {
            entry.seq = seq;
            entry.wire.clear();
            entry.wire.extend_from_slice(wire);
            self.overwritten += 1;
            self.heap.push(std::cmp::Reverse((seq, key)));
            self.compact_heap();
            return true;
        }
        let session_key = u32::from(session);
        if self.per_session.get(&session_key).map_or(0, |s| s.count) >= COALESCE_SESSION_MAX_FRAMES
        {
            self.evict_oldest_in_session(session_key);
        }
        if self.slots.len() >= COALESCE_GATE_MAX_FRAMES {
            self.evict_oldest_global();
        }
        self.slots.insert(
            key,
            SlotEntry {
                seq,
                wire: wire.to_vec(),
            },
        );
        self.per_session.entry(session_key).or_default().count += 1;
        self.heap.push(std::cmp::Reverse((seq, key)));
        self.max = self.max.max(self.slots.len());
        self.compact_heap();
        true
    }

    /// 取按 `(session, actor, ident)` 最靠前的一帧（同 actor 的 10 必先于 41）。为空 ⇒ `None`。
    pub(crate) fn pop_first(&mut self) -> Option<Vec<u8>> {
        let (key, entry) = self.slots.pop_first()?;
        let mut drop_session = false;
        if let Some(s) = self.per_session.get_mut(&key.0) {
            s.count = s.count.saturating_sub(1);
            drop_session = s.count == 0;
        }
        if drop_session {
            self.per_session.remove(&key.0);
        }
        self.sent += 1;
        Some(entry.wire)
    }

    /// 会话释放：清掉该 `SessionId` 的全部槽帧（防 SessionId 复用误投）。返回清理帧数。
    pub(crate) fn purge_session(&mut self, session: u16) -> usize {
        let session = u32::from(session);
        let keys: Vec<CoalesceKey> = self
            .slots
            .range((session, i32::MIN, 0u16)..=(session, i32::MAX, u16::MAX))
            .map(|(k, _)| *k)
            .collect();
        for key in &keys {
            self.slots.remove(key);
        }
        self.per_session.remove(&session);
        self.purged += keys.len() as u64;
        keys.len()
    }

    /// 会话内逐出最旧一帧：会话内 ≤ `COALESCE_SESSION_MAX_FRAMES` 项，且只在「新 actor」超限时
    /// 发生（覆盖热路径不触发），扫描代价有界。
    fn evict_oldest_in_session(&mut self, session: u32) {
        let mut victim: Option<(u64, CoalesceKey)> = None;
        for (key, entry) in self
            .slots
            .range((session, i32::MIN, 0u16)..=(session, i32::MAX, u16::MAX))
        {
            match victim {
                None => victim = Some((entry.seq, *key)),
                Some((s, _)) if entry.seq < s => victim = Some((entry.seq, *key)),
                Some(_) => {}
            }
        }
        if let Some((_, key)) = victim {
            self.remove_slot(key);
        }
    }

    fn evict_oldest_global(&mut self) {
        while let Some(std::cmp::Reverse((seq, key))) = self.heap.pop() {
            if self.slots.get(&key).is_some_and(|e| e.seq == seq) {
                self.remove_slot(key);
                return;
            }
        }
    }

    fn remove_slot(&mut self, key: CoalesceKey) {
        if self.slots.remove(&key).is_none() {
            return;
        }
        self.overflow += 1;
        let mut drop_session = false;
        if let Some(s) = self.per_session.get_mut(&key.0) {
            s.count = s.count.saturating_sub(1);
            drop_session = s.count == 0;
        }
        if drop_session {
            self.per_session.remove(&key.0);
        }
    }

    fn compact_heap(&mut self) {
        if self.heap.len() <= 2 * self.slots.len() + 64 {
            return;
        }
        self.heap = self
            .slots
            .iter()
            .map(|(k, e)| std::cmp::Reverse((e.seq, *k)))
            .collect();
    }
}

/// 一条 gate 线（= `service_id` / oracle `GateIdx`）的背压计数。
///
/// 口径：
/// - `hold_frames` = 进入 oracle `SendChecked>0` 分支的帧数（= queued + queued_disabled + overflow）；
/// - `queued_frames` / `flushed_frames` = 入队成功 / 补发成功；
/// - `overflow_frames` = 队列满被拒绝（B）；`oversize_frames` = oracle `:76-79` 的单包超阈值丢弃；
/// - 直方图只统计 `overflow + oversize`（失败面归因）。
#[derive(Debug, Default)]
pub(crate) struct DropStats {
    gate: u8,
    start_ms: i64,
    queue_enabled: bool,
    queue_max_bytes: usize,
    queue_max_frames: usize,
    hold_frames: u64,
    hold_bytes: u64,
    queued_frames: u64,
    queued_bytes: u64,
    queue_disabled_frames: u64,
    flushed_frames: u64,
    flushed_bytes: u64,
    flush_waits: u64,
    timeout_flushes: u64,
    overflow_frames: u64,
    overflow_bytes: u64,
    rejected_sessions: u64,
    close_failures: u64,
    /// 收不了（`SendChecked>0` 或关键帧积压）而**直接丢弃**的非关键帧数（两条通道的 AOI 面）。
    drop_noncritical_frames: u64,
    drop_noncritical_bytes: u64,
    /// 非关键帧直发成功数（`drop_noncritical + noncritical_sent` = 非关键通道收到总数）。
    noncritical_sent_frames: u64,
    /// 非关键帧直发成功的字节数（与 `noncritical_sent_frames` 同点累加，saturating 防回绕）。
    noncritical_sent_bytes: u64,
    /// 卡 `openmir2-gate-noncritical-flood`：turn 帧合并槽计数快照（`current` 是 gauge）。
    coalesce: CoalesceSnapshot,
    /// 关键帧溢出且**未进世界** ⇒ 拒绝登录（含 `GM_CLOSE` 明确失败）的帧数。
    reject_login_frames: u64,
    /// 关键帧溢出且**已进世界** ⇒ 只降级、不关会话的帧数。
    degrade_inworld_frames: u64,
    /// 对**已进世界**会话真正发出 `GM_CLOSE` 的次数（不变量：目标恒 0）。
    close_inworld_sessions: u64,
    /// 卡 `openmir2-admission-queue-not-reject`：**累计新入表**的等待会话数
    /// （同一会话重复命中只算一次；`queued_admission_current` 是当前深度）。
    queued_admission_sessions: u64,
    /// 当前等待表深度（gauge；登记/放行/拒绝时按真实表深覆盖）。
    queued_admission_current: usize,
    /// 低水位放行成功的会话数（每次放行后由 load/enter 重发进入序列）。
    released_admission_sessions: u64,
    /// 超龄拒绝（等待 > `admission_wait_budget_ms`）的会话数。
    rejected_by_age: u64,
    /// 超容拒绝（等待表 > `4 × 在册会话数`）的会话数。
    rejected_by_capacity: u64,
    /// **旧路径**立即拒绝（无等待表的 `queue_or_reject` 分支；生产启用等待表后只剩
    /// `session == 0` 等不可达支 ⇒ 恒 0）。
    rejected_immediate: u64,
    /// 观测到的等待高水位（毫秒；`admission_wait_ms_max`）。
    admission_wait_ms_max: i64,
    /// 等待表深度高水位（`deferred_admission_max`）。
    deferred_admission_max: usize,
    /// deferred 会话在放行前被丢弃的帧数（**不是拒帧**：放行时进入序列整段重建）。
    admission_frame_dropped: u64,
    last_admission_log_ms: Option<i64>,
    admission_suppressed: u64,
    /// 被标记降级的会话（去重；与 `close_inworld` 相反，这里只标记、不断开）。
    degraded_sessions: HashSet<u16>,
    /// **当前**处于降级状态的会话（可回落；会话释放/重入时移除）——与累计集合分开。
    degraded_current: HashSet<u16>,
    max_depth_frames: usize,
    /// 最近一次事件时采样的队列深度（**当前值**；高水位见 `max_depth_*`）。
    last_depth_frames: usize,
    last_depth_bytes: usize,
    /// 从队列移除但**未补发**的帧（会话释放清理）：闭合
    /// `queued = flushed + purged + dequeued_oversize + 队列当前深度`。
    purged_frames: u64,
    /// 补发时因 oracle 单包超阈值而从队列弹出丢弃的帧（同属"出队未 flush"）。
    dequeued_oversize_frames: u64,
    max_depth_bytes: usize,
    oversize_frames: u64,
    oversize_bytes: u64,
    by_ident: HashMap<u16, u64>,
    ident_overflow: u64,
    by_session: HashMap<u16, u64>,
    session_overflow: u64,
    closed_sessions: HashSet<u16>,
    last_queued_log_ms: Option<i64>,
    queued_suppressed: u64,
    last_overflow_log_ms: Option<i64>,
    overflow_suppressed: u64,
    last_oversize_log_ms: Option<i64>,
    oversize_suppressed: u64,
    last_noncritical_log_ms: Option<i64>,
    noncritical_suppressed: u64,
    last_summary_ms: Option<i64>,
}

impl DropStats {
    /// 新建（`start_ms` 用于日志/NDJSON 的相对时间基线）。
    pub(crate) fn new(gate: u8, start_ms: i64) -> Self {
        Self {
            gate,
            start_ms,
            ..Self::default()
        }
    }

    /// 记录本连接队列的容量口径（NDJSON/汇总里带上，便于 A5 区分配置）。
    pub(crate) fn set_queue_limits(&mut self, enabled: bool, max_bytes: usize, max_frames: usize) {
        self.queue_enabled = enabled;
        self.queue_max_bytes = max_bytes;
        self.queue_max_frames = max_frames;
    }

    /// 累计新入表等待的会话数（`queued_admission_sessions`）。
    #[cfg(test)] // 测试读取面（生产侧读写都是字段直用）
    pub(crate) fn queued_admission_sessions(&self) -> u64 {
        self.queued_admission_sessions
    }

    /// 当前等待表深度（gauge）。
    #[cfg(test)] // 测试读取面（生产侧读写都是字段直用）
    pub(crate) fn queued_admission_current(&self) -> usize {
        self.queued_admission_current
    }

    /// 低水位放行成功的会话数。
    #[cfg(test)] // 测试读取面（生产侧读写都是字段直用）
    pub(crate) fn released_admission_sessions(&self) -> u64 {
        self.released_admission_sessions
    }

    /// 超龄拒绝数 / 超容拒绝数 / 旧路径立即拒绝数（`rejected_sessions` 的分解）。
    #[cfg(test)] // 测试读取面（生产侧读写都是字段直用）
    pub(crate) fn rejected_by_age(&self) -> u64 {
        self.rejected_by_age
    }

    #[cfg(test)] // 测试读取面（生产侧读写都是字段直用）
    pub(crate) fn rejected_by_capacity(&self) -> u64 {
        self.rejected_by_capacity
    }

    #[cfg(test)] // 测试读取面（生产侧读写都是字段直用）
    pub(crate) fn rejected_immediate(&self) -> u64 {
        self.rejected_immediate
    }

    #[cfg(test)] // 测试读取面（生产侧读写都是字段直用）
    pub(crate) fn deferred_admission_max(&self) -> usize {
        self.deferred_admission_max
    }

    #[cfg(test)] // 测试读取面（生产侧读写都是字段直用）
    pub(crate) fn admission_frame_dropped(&self) -> u64 {
        self.admission_frame_dropped
    }

    /// 累计进入 `SendChecked>0` 分支的帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn hold_frames(&self) -> u64 {
        self.hold_frames
    }

    /// 入队成功帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn queued_frames(&self) -> u64 {
        self.queued_frames
    }

    /// 补发成功帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn flushed_frames(&self) -> u64 {
        self.flushed_frames
    }

    /// 队列满被拒绝的帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn overflow_frames(&self) -> u64 {
        self.overflow_frames
    }

    /// 单包超阈值丢弃帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn oversize_frames(&self) -> u64 {
        self.oversize_frames
    }

    /// 超时触发的补发次数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn timeout_flushes(&self) -> u64 {
        self.timeout_flushes
    }

    /// 已发 `GM_CLOSE` 的会话数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn rejected_sessions(&self) -> u64 {
        self.rejected_sessions
    }

    /// 非关键帧被丢弃数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn drop_noncritical_frames(&self) -> u64 {
        self.drop_noncritical_frames
    }

    /// 非关键帧直发成功数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn noncritical_sent_frames(&self) -> u64 {
        self.noncritical_sent_frames
    }

    /// 非关键帧直发成功字节数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn noncritical_sent_bytes(&self) -> u64 {
        self.noncritical_sent_bytes
    }

    /// 关键帧溢出且未进世界（拒绝登录）的帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn reject_login_frames(&self) -> u64 {
        self.reject_login_frames
    }

    /// 关键帧溢出且已进世界（降级）的帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn degrade_inworld_frames(&self) -> u64 {
        self.degrade_inworld_frames
    }

    /// 被标记降级的会话数（**累计去重、上限截断**；只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn degraded_sessions(&self) -> usize {
        self.degraded_sessions.len()
    }

    /// **当前**处于降级的会话数（可回落；只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn degraded_current(&self) -> usize {
        self.degraded_current.len()
    }

    /// 会话释放清理掉的队列残余帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn purged_frames(&self) -> u64 {
        self.purged_frames
    }

    /// 补发时按超阈值规则弹出丢弃的帧数（只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn dequeued_oversize_frames(&self) -> u64 {
        self.dequeued_oversize_frames
    }

    /// 对已进世界会话发过 `GM_CLOSE` 的次数（不变量，目标 0；只给判据/测试读）。
    #[cfg(test)]
    pub(crate) fn close_inworld_sessions(&self) -> u64 {
        self.close_inworld_sessions
    }

    /// 首次为某会话发 `GM_CLOSE` 时返回 true（去重；集合上限 [`MAX_CLOSED_SESSIONS`]，
    /// 超出后仍返回 true 让调用方继续发——明确失败优先于去重内存）。
    pub(crate) fn claim_session_close(&mut self, session: u16) -> bool {
        if self.closed_sessions.contains(&session) {
            return false;
        }
        if self.closed_sessions.len() < MAX_CLOSED_SESSIONS {
            self.closed_sessions.insert(session);
        }
        true
    }

    /// 记录一次 **A：入队成功**。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_queued(
        &mut self,
        ident: u16,
        session: u16,
        bytes: usize,
        depth_frames: usize,
        depth_bytes: usize,
        send_block_count: usize,
        now: i64,
    ) -> Note {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.hold_frames += 1;
        self.hold_bytes = self.hold_bytes.saturating_add(bytes);
        self.queued_frames += 1;
        self.queued_bytes = self.queued_bytes.saturating_add(bytes);
        self.max_depth_frames = self.max_depth_frames.max(depth_frames);
        self.max_depth_bytes = self.max_depth_bytes.max(depth_bytes);
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;

        let mut out = Note::default();
        let due = due(self.last_queued_log_ms, now);
        if due {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=gate_frame_queued gate={} reason=SendChecked>0 ident={ident} session={session} \
                 bytes={bytes} depth_frames={depth_frames} depth_bytes={depth_bytes} \
                 queue_max_bytes={} queue_max_frames={} send_block_count={send_block_count} \
                 suppressed_since_last={} hold_frames={} queued_frames={} overflow_frames={} uptime_ms={}",
                self.gate,
                self.queue_max_bytes,
                self.queue_max_frames,
                self.queued_suppressed,
                self.hold_frames,
                self.queued_frames,
                self.overflow_frames,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_queued_log_ms = Some(now);
            self.queued_suppressed = 0;
        } else {
            self.queued_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 记录一次 **回退开关禁用**（`MIR2_GATE_SEND_QUEUE=0`）：按 oracle 直接丢，但**不静默**。
    pub(crate) fn note_dropped_hold(
        &mut self,
        ident: u16,
        session: u16,
        bytes: usize,
        now: i64,
    ) -> Note {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.hold_frames += 1;
        self.hold_bytes = self.hold_bytes.saturating_add(bytes);
        self.queue_disabled_frames += 1;
        bump(
            &mut self.by_ident,
            &mut self.ident_overflow,
            ident,
            MAX_IDENT_KEYS,
        );
        bump(
            &mut self.by_session,
            &mut self.session_overflow,
            session,
            MAX_SESSION_KEYS,
        );

        let mut out = Note::default();
        let due = due(self.last_oversize_log_ms, now);
        if due {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=gate_frame_drop gate={} reason=SendChecked>0 queue=disabled ident={ident} \
                 session={session} bytes={bytes} suppressed_since_last={} hold_frames={} \
                 queue_disabled_frames={} uptime_ms={}",
                self.gate,
                self.oversize_suppressed,
                self.hold_frames,
                self.queue_disabled_frames,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_oversize_log_ms = Some(now);
            self.oversize_suppressed = 0;
        } else {
            self.oversize_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 记录一次 `GM_CLOSE` **真正写出**（`Ok(())` 之后调用）；`in_world=true` ⇒ 涨
    /// [`DropStats::close_inworld_sessions`]（不变量被破坏的可观测面）。
    pub(crate) fn note_close_sent(&mut self, in_world: bool) {
        if in_world {
            self.close_inworld_sessions += 1;
        }
    }

    /// 非关键帧（AOI 瞬时帧）直发成功：帧数与字节数**同点**累加（失败面才需要日志/限速）。
    pub(crate) fn note_noncritical_sent(&mut self, bytes: usize) {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.noncritical_sent_frames += 1;
        self.noncritical_sent_bytes = self.noncritical_sent_bytes.saturating_add(bytes);
    }

    /// 记录合并槽的最新快照（计数 + 深度 gauge），并按既有限速产出汇总行。
    pub(crate) fn note_coalesce(&mut self, snap: CoalesceSnapshot, now: i64) -> Note {
        self.coalesce = snap;
        let mut out = Note::default();
        self.summarize(&mut out, now);
        out
    }

    /// 记录一次 **非关键帧收不了 ⇒ 立即丢弃**（永不入队、永不关会话）。
    ///
    /// `depth_frames/depth_bytes` 是丢弃瞬间的关键帧队列深度（关键帧积压导致的丢弃会显示非 0）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_drop_noncritical(
        &mut self,
        ident: u16,
        session: u16,
        bytes: usize,
        reason: NonCriticalDropReason,
        in_world: bool,
        depth_frames: usize,
        depth_bytes: usize,
        now: i64,
    ) -> Note {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.drop_noncritical_frames += 1;
        self.drop_noncritical_bytes = self.drop_noncritical_bytes.saturating_add(bytes);
        self.max_depth_frames = self.max_depth_frames.max(depth_frames);
        self.max_depth_bytes = self.max_depth_bytes.max(depth_bytes);
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;
        self.bump_failure_hist(ident, session);

        let mut out = Note::default();
        let due = due(self.last_noncritical_log_ms, now);
        if due {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=gate_frame_drop gate={} reason=NonCritical channel=noncritical why={} \
                 in_world={} ident={ident} session={session} bytes={bytes} \
                 depth_frames={depth_frames} depth_bytes={depth_bytes} queue_max_bytes={} \
                 queue_max_frames={} suppressed_since_last={} drop_noncritical_frames={} \
                 noncritical_sent_frames={} uptime_ms={}",
                self.gate,
                reason.as_str(),
                u8::from(in_world),
                self.queue_max_bytes,
                self.queue_max_frames,
                self.noncritical_suppressed,
                self.drop_noncritical_frames,
                self.noncritical_sent_frames,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_noncritical_log_ms = Some(now);
            self.noncritical_suppressed = 0;
        } else {
            self.noncritical_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 记录一次 **B：关键帧队列满且会话未进世界** ⇒ 拒绝登录（计数 + `GM_CLOSE` 结果）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_reject_login(
        &mut self,
        ident: u16,
        session: u16,
        bytes: usize,
        depth_frames: usize,
        depth_bytes: usize,
        close: CloseOutcome,
        now: i64,
    ) -> Note {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.hold_frames += 1;
        self.hold_bytes = self.hold_bytes.saturating_add(bytes);
        self.overflow_frames += 1;
        self.overflow_bytes = self.overflow_bytes.saturating_add(bytes);
        self.reject_login_frames += 1;
        self.max_depth_frames = self.max_depth_frames.max(depth_frames);
        self.max_depth_bytes = self.max_depth_bytes.max(depth_bytes);
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;
        // 卡 `openmir2-admission-queue-not-reject`：`rejected_sessions` 的口径改为
        // **拒绝决策数**（不再只在「关断发送成功」时 +1）——这样
        // `rejected_sessions == rejected_by_age + rejected_by_capacity + rejected_immediate`
        // 恒成立（本支 = 无等待表的旧路径 ⇒ `rejected_immediate`）。
        self.rejected_sessions += 1;
        self.rejected_immediate += 1;
        if close == CloseOutcome::Failed {
            self.close_failures += 1;
        }
        self.bump_failure_hist(ident, session);

        let mut out = Note::default();
        let due = due(self.last_overflow_log_ms, now);
        if due {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=gate_frame_overflow gate={} reason=QueueFull channel=critical stage=login \
                 in_world=0 ident={ident} session={session} bytes={bytes} \
                 depth_frames={depth_frames} depth_bytes={depth_bytes} queue_max_bytes={} \
                 queue_max_frames={} close={} close_sent={} close_failed={} \
                 suppressed_since_last={} overflow_frames={} overflow_bytes={} \
                 reject_login_frames={} rejected_sessions={} close_inworld_sessions={} \
                 uptime_ms={}",
                self.gate,
                self.queue_max_bytes,
                self.queue_max_frames,
                close.as_str(),
                close.sent(),
                close.failed(),
                self.overflow_suppressed,
                self.overflow_frames,
                self.overflow_bytes,
                self.reject_login_frames,
                self.rejected_sessions,
                self.close_inworld_sessions,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_overflow_log_ms = Some(now);
            self.overflow_suppressed = 0;
        } else {
            self.overflow_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 卡 `openmir2-admission-queue-not-reject`：关键帧溢出 + **未进世界** ⇒ 会话**入等待表**
    /// （不发 `GM_CLOSE`、不丢会话；帧本身丢弃，放行时由 load/enter 整段重发）。
    ///
    /// 不是拒绝：`rejected_sessions` / `reject_login_frames` **不动**（队列确实满，故仍计
    /// `overflow_frames`，与既有失败面归因一致）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_admission_deferred(
        &mut self,
        ident: u16,
        entry: &crate::admission_queue::DeferredEntry,
        bytes: usize,
        depth_frames: usize,
        depth_bytes: usize,
        table_len: usize,
        wait_ms_max: i64,
        max_deferred: usize,
        now: i64,
    ) -> Note {
        let session = entry.session;
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.hold_frames += 1;
        self.hold_bytes = self.hold_bytes.saturating_add(bytes);
        self.overflow_frames += 1;
        self.overflow_bytes = self.overflow_bytes.saturating_add(bytes);
        self.queued_admission_sessions += 1;
        self.queued_admission_current = table_len;
        self.deferred_admission_max = self.deferred_admission_max.max(table_len);
        self.admission_wait_ms_max = self.admission_wait_ms_max.max(wait_ms_max);
        self.max_depth_frames = self.max_depth_frames.max(depth_frames);
        self.max_depth_bytes = self.max_depth_bytes.max(depth_bytes);
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;
        self.bump_failure_hist(ident, session);

        let mut out = Note::default();
        if due(self.last_admission_log_ms, now) {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=admission_deferred gate={} reason=QueueFull channel=critical stage=login in_world=0 ident={ident} session={session} socket={} account={} chr={} bytes={bytes} table_len={table_len} max_deferred={max_deferred} wait_ms_max={wait_ms_max} queued_admission_sessions={} deferred_admission_max={} overflow_frames={} suppressed_since_last={} uptime_ms={}",
                self.gate,
                entry.socket,
                entry.account,
                entry.chr,
                self.queued_admission_sessions,
                self.deferred_admission_max,
                self.overflow_frames,
                self.admission_suppressed,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_admission_log_ms = Some(now);
            self.admission_suppressed = 0;
        } else {
            self.admission_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 卡 `openmir2-admission-queue-not-reject`：deferred 会话在放行前到达的帧被丢弃
    /// （整段进入序列在放行时重建；这里只计数，不关会话、不计拒绝）。
    pub(crate) fn note_admission_frame_dropped(&mut self, _bytes: usize) -> Note {
        self.admission_frame_dropped += 1;
        Note::default()
    }

    /// 卡 `openmir2-admission-queue-not-reject`：低水位放行一条会话（FCFS）。
    ///
    /// 放行本身**不是**成功投递——帧队列已降到低水位，sim 会按 load/enter 流程重发进入序列；
    /// 重发若再溢出就再入表（闭环）。
    pub(crate) fn note_admission_released(
        &mut self,
        ident: u16,
        session: u16,
        waited_ms: i64,
        table_len: usize,
        now: i64,
    ) -> Note {
        self.released_admission_sessions += 1;
        self.queued_admission_current = table_len;
        self.admission_wait_ms_max = self.admission_wait_ms_max.max(waited_ms);
        let mut out = Note::default();
        if due(self.last_admission_log_ms, now) {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=admission_released gate={} ident={ident} session={session} \
                 waited_ms={waited_ms} table_len={table_len} \
                 released_admission_sessions={} wait_ms_max={} uptime_ms={}",
                self.gate,
                self.released_admission_sessions,
                self.admission_wait_ms_max,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_admission_log_ms = Some(now);
            self.admission_suppressed = 0;
        } else {
            self.admission_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 卡 `openmir2-admission-queue-not-reject`：等待表**超龄/超容**拒绝（发 `GM_CLOSE`）。
    ///
    /// 与 [`Self::note_reject_login`]（旧路径）分开记账：`rejected_sessions` +1 并按
    /// `reason` 落 `rejected_by_age` / `rejected_by_capacity` ⇒ 不变量
    /// `rejected_sessions == by_age + by_capacity`（生产路径）可机判。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_admission_rejected(
        &mut self,
        ident: u16,
        session: u16,
        bytes: usize,
        depth_frames: usize,
        depth_bytes: usize,
        reason: crate::admission_queue::RejectReason,
        close: CloseOutcome,
        table_len: usize,
        now: i64,
    ) -> Note {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.hold_frames += 1;
        self.hold_bytes = self.hold_bytes.saturating_add(bytes);
        self.overflow_frames += 1;
        self.overflow_bytes = self.overflow_bytes.saturating_add(bytes);
        self.reject_login_frames += 1;
        self.rejected_sessions += 1;
        self.queued_admission_current = table_len;
        match reason {
            crate::admission_queue::RejectReason::Age => self.rejected_by_age += 1,
            crate::admission_queue::RejectReason::Capacity => self.rejected_by_capacity += 1,
        }
        if close == CloseOutcome::Failed {
            self.close_failures += 1;
        }
        self.max_depth_frames = self.max_depth_frames.max(depth_frames);
        self.max_depth_bytes = self.max_depth_bytes.max(depth_bytes);
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;
        self.bump_failure_hist(ident, session);

        let mut out = Note::default();
        if due(self.last_admission_log_ms, now) {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=admission_rejected gate={} reason={} channel=critical stage=login \
                 in_world=0 ident={ident} session={session} bytes={bytes} close={} table_len={table_len} \
                 rejected_by_age={} rejected_by_capacity={} rejected_sessions={} \
                 close_inworld_sessions={} uptime_ms={}",
                self.gate,
                reason.as_str(),
                close.as_str(),
                self.rejected_by_age,
                self.rejected_by_capacity,
                self.rejected_sessions,
                self.close_inworld_sessions,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_admission_log_ms = Some(now);
            self.admission_suppressed = 0;
        } else {
            self.admission_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 记录一次 **B：关键帧队列满且会话已进世界** ⇒ **只降级、绝不关**。
    ///
    /// 该帧被丢弃（队列保持有界：不扩容也不清空），会话打上「降级」标记后继续存活；
    /// 本函数**不碰** `closed_sessions` / `rejected_sessions` / `close_inworld_sessions`。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn note_degrade_inworld(
        &mut self,
        ident: u16,
        session: u16,
        bytes: usize,
        depth_frames: usize,
        depth_bytes: usize,
        now: i64,
    ) -> Note {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.hold_frames += 1;
        self.hold_bytes = self.hold_bytes.saturating_add(bytes);
        self.overflow_frames += 1;
        self.overflow_bytes = self.overflow_bytes.saturating_add(bytes);
        self.degrade_inworld_frames += 1;
        self.max_depth_frames = self.max_depth_frames.max(depth_frames);
        self.max_depth_bytes = self.max_depth_bytes.max(depth_bytes);
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;
        let newly_marked = self.claim_session_degrade(session);
        self.bump_failure_hist(ident, session);

        let mut out = Note::default();
        let due = due(self.last_overflow_log_ms, now);
        if due {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=gate_frame_degrade gate={} reason=QueueFull channel=critical stage=in_world \
                 in_world=1 ident={ident} session={session} bytes={bytes} \
                 depth_frames={depth_frames} depth_bytes={depth_bytes} queue_max_bytes={} \
                 queue_max_frames={} close=none degraded_session={} degraded_sessions_total_capped={} \
                 suppressed_since_last={} overflow_frames={} overflow_bytes={} \
                 degrade_inworld_frames={} close_inworld_sessions={} uptime_ms={}",
                self.gate,
                self.queue_max_bytes,
                self.queue_max_frames,
                u8::from(newly_marked),
                self.degraded_sessions.len(),
                self.overflow_suppressed,
                self.overflow_frames,
                self.overflow_bytes,
                self.degrade_inworld_frames,
                self.close_inworld_sessions,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_overflow_log_ms = Some(now);
            self.overflow_suppressed = 0;
        } else {
            self.overflow_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 首次把某会话标成「当前降级」时返回 true（去重；集合上限 [`MAX_CLOSED_SESSIONS`]）。
    ///
    /// **修正（卡 `openmir2-gateway-observability-gauge`）**：此前在集合已满、实际未插入时也返回
    /// true ⇒ 逐帧日志 `degraded_session=1` 会虚报"首次标记"。现在返回**当前集合是否真的插入**。
    /// **只标记、不断开**——与 [`DropStats::claim_session_close`] 的语义严格分开。
    pub(crate) fn claim_session_degrade(&mut self, session: u16) -> bool {
        let newly_current = if self.degraded_current.len() < MAX_CLOSED_SESSIONS {
            self.degraded_current.insert(session)
        } else {
            false
        };
        if self.degraded_sessions.len() < MAX_CLOSED_SESSIONS {
            self.degraded_sessions.insert(session);
        }
        newly_current
    }

    /// 会话释放：从**当前**降级集合移除（累计集合保留，作 `degraded_sessions_total_capped`）。
    pub(crate) fn note_session_released(&mut self, session: u16) {
        self.degraded_current.remove(&session);
    }

    /// 从队列**移除但未补发**的帧（会话释放清理）：计入 `purged_frames` 并刷新当前深度。
    pub(crate) fn note_purged(&mut self, frames: usize, depth_frames: usize, depth_bytes: usize) {
        self.purged_frames = self
            .purged_frames
            .saturating_add(u64::try_from(frames).unwrap_or(u64::MAX));
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;
    }

    /// 补发时因 oracle 单包超阈值从队列弹出丢弃（同属"出队但未 flush"）。
    pub(crate) fn note_dequeued_oversize(&mut self, depth_frames: usize, depth_bytes: usize) {
        self.dequeued_oversize_frames = self.dequeued_oversize_frames.saturating_add(1);
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;
    }

    /// 失败面直方图（reject/degrade/oversize/drop_noncritical 共用，按 ident/session 归因）。
    fn bump_failure_hist(&mut self, ident: u16, session: u16) {
        bump(
            &mut self.by_ident,
            &mut self.ident_overflow,
            ident,
            MAX_IDENT_KEYS,
        );
        bump(
            &mut self.by_session,
            &mut self.session_overflow,
            session,
            MAX_SESSION_KEYS,
        );
    }

    /// 记录一次 **oracle 单包超阈值丢弃**（`:76-79`；保持 oracle 语义，只加观测）。
    pub(crate) fn note_oversize(
        &mut self,
        ident: u16,
        session: u16,
        bytes: usize,
        now: i64,
    ) -> Note {
        let bytes_u64 = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.oversize_frames += 1;
        self.oversize_bytes = self.oversize_bytes.saturating_add(bytes_u64);
        self.bump_failure_hist(ident, session);

        let mut out = Note::default();
        let due = due(self.last_oversize_log_ms, now);
        if due {
            let mut line = String::new();
            let _ = write!(
                line,
                "event=gate_frame_drop gate={} reason=Oversize ident={ident} session={session} \
                 bytes={bytes} suppressed_since_last={} oversize_frames={} oversize_bytes={} \
                 uptime_ms={}",
                self.gate,
                self.oversize_suppressed,
                self.oversize_frames,
                self.oversize_bytes,
                now.saturating_sub(self.start_ms),
            );
            out.log = Some(line);
            self.last_oversize_log_ms = Some(now);
            self.oversize_suppressed = 0;
        } else {
            self.oversize_suppressed += 1;
        }
        self.summarize(&mut out, now);
        out
    }

    /// 记录一次补发：`waited=true` 表示这一帧发完后撞了阈值、已发 `GM_RECEIVE_OK` 并等待回显。
    pub(crate) fn note_flushed(
        &mut self,
        bytes: usize,
        waited: bool,
        depth_frames: usize,
        depth_bytes: usize,
    ) {
        self.flushed_frames += 1;
        self.flushed_bytes = self
            .flushed_bytes
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        if waited {
            self.flush_waits += 1;
        }
        self.last_depth_frames = depth_frames;
        self.last_depth_bytes = depth_bytes;
    }

    /// 记录一次「因 50ms 超时（网关未回显）而清零并补发」。
    pub(crate) fn note_timeout_flush(&mut self) {
        self.timeout_flushes += 1;
    }

    /// 是否发生过任何值得落终值汇总的事件。
    fn has_activity(&self) -> bool {
        self.hold_frames > 0
            || self.oversize_frames > 0
            || self.drop_noncritical_frames > 0
            || self.noncritical_sent_frames > 0
            || self.coalesce.sent > 0
            || self.coalesce.overwritten > 0
            || self.coalesce.overflow > 0
            || self.coalesce.purged > 0
            || self.queued_admission_sessions > 0
            || self.released_admission_sessions > 0
            || self.rejected_by_age > 0
            || self.rejected_by_capacity > 0
            || self.admission_frame_dropped > 0
    }

    fn summarize(&mut self, out: &mut Note, now: i64) {
        if !due_after(self.last_summary_ms, now, SUMMARY_INTERVAL_MS) {
            return;
        }
        out.summary = Some(self.format_summary(now));
        out.summary_json = Some(self.format_summary_json(now));
        self.last_summary_ms = Some(now);
    }

    /// **停止排水事件**（卡 `openmir2-drain-stopped-event`，botfleet 规格）：网关连接退出、
    /// 排水停止的那一刻打一条独立事件（不是累计快照），供「Δ关服段 = 终值 − 本行」精确对账。
    ///
    /// 口径（报告必须照抄）：`sessions_alive` = **本网关线上的在册会话数**；
    /// `downlink_pending_frames/bytes` = 本线未消费下行积压；
    /// `tombstone_skipped / downlink_dead_socket / close_total` 是**进程级全局静态**，
    /// 多条线各打一行时值相同——汇总只取一次，**不得相加**。
    /// `uptime_ms` 取**绝对 wall ms**（停排时刻；便于与日志时间戳直接对齐），另给 `since_start_ms` 供人读。
    pub(crate) fn drain_stopped_line(
        &self,
        now: i64,
        sessions_alive: usize,
        pending_frames: usize,
        pending_bytes: usize,
    ) -> String {
        use std::sync::atomic::Ordering;
        format!(
            "event=drain_stopped uptime_ms={} since_start_ms={} gate={} sessions_alive={} \
             downlink_pending_frames={} downlink_pending_bytes={} tombstone_skipped={} \
             downlink_dead_socket={} close_total={}",
            now,
            now.saturating_sub(self.start_ms),
            self.gate,
            sessions_alive,
            pending_frames,
            pending_bytes,
            crate::telemetry::DOWNLINK_SKIPPED_BY_TOMBSTONE_TOTAL.load(Ordering::Relaxed),
            crate::telemetry::DOWNLINK_DEAD_SOCKET_TOTAL.load(Ordering::Relaxed),
            crate::telemetry::CLOSE_TOTAL.load(Ordering::Relaxed),
        )
    }

    /// 连接结束时补一条汇总（有事件才产出）：避免「最后 5s 内的事件只在限速日志里、NDJSON 没落」。
    pub(crate) fn final_summary(&self, now: i64) -> Option<String> {
        self.has_activity().then(|| self.format_summary(now))
    }

    /// 连接结束时的 NDJSON 终值（写文件用；调用方负责环境变量与 I/O）。
    pub(crate) fn final_summary_json(&self, now: i64) -> Option<String> {
        self.has_activity().then(|| self.format_summary_json(now))
    }

    fn format_summary(&self, now: i64) -> String {
        let mut out = String::new();
        let _ = write!(
            out,
            "event=gate_backpressure_summary gate={} queue_enabled={} queue_max_bytes={} \
             queue_max_frames={} hold_frames={} hold_bytes={} queued_frames={} queued_bytes={} \
             queue_disabled_frames={} flushed_frames={} flushed_bytes={} flush_waits={} \
             timeout_flushes={} overflow_frames={} overflow_bytes={} oversize_frames={} \
             oversize_bytes={} rejected_sessions={} close_failures={} \
             drop_noncritical_frames={} drop_noncritical_bytes={} noncritical_sent_frames={} noncritical_sent_bytes={} coalesce_slots_current={} coalesce_slots_max={} coalesce_sent_frames={} coalesce_overwritten_frames={} coalesce_overflow_frames={} coalesce_purged_frames={} \
             reject_login_frames={} degrade_inworld_frames={} degraded_sessions_total_capped={} \
             degraded_sessions_current={} close_inworld_sessions={} purged_frames={} \
             dequeued_oversize_frames={} max_depth_frames_hw={} max_depth_bytes_hw={} \
             depth_frames={} depth_bytes={} top_idents={} top_sessions={} overflow_idents={} \
 overflow_sessions={} queued_admission_sessions={} queued_admission_current={} released_admission_sessions={} rejected_by_age={} rejected_by_capacity={} rejected_immediate={} admission_wait_ms_max={} deferred_admission_max={} admission_frame_dropped={} uptime_ms={}",
            self.gate,
            u8::from(self.queue_enabled),
            self.queue_max_bytes,
            self.queue_max_frames,
            self.hold_frames,
            self.hold_bytes,
            self.queued_frames,
            self.queued_bytes,
            self.queue_disabled_frames,
            self.flushed_frames,
            self.flushed_bytes,
            self.flush_waits,
            self.timeout_flushes,
            self.overflow_frames,
            self.overflow_bytes,
            self.oversize_frames,
            self.oversize_bytes,
            self.rejected_sessions,
            self.close_failures,
            self.drop_noncritical_frames,
            self.drop_noncritical_bytes,
            self.noncritical_sent_frames,
            self.noncritical_sent_bytes,
            self.coalesce.current,
            self.coalesce.max,
            self.coalesce.sent,
            self.coalesce.overwritten,
            self.coalesce.overflow,
            self.coalesce.purged,
            self.reject_login_frames,
            self.degrade_inworld_frames,
            self.degraded_sessions.len(),
            self.degraded_current.len(),
            self.close_inworld_sessions,
            self.purged_frames,
            self.dequeued_oversize_frames,
            self.max_depth_frames,
            self.max_depth_bytes,
            self.last_depth_frames,
            self.last_depth_bytes,
            top_pairs(&self.by_ident),
            top_pairs(&self.by_session),
            self.ident_overflow,
            self.session_overflow,
            self.queued_admission_sessions,
            self.queued_admission_current,
            self.released_admission_sessions,
            self.rejected_by_age,
            self.rejected_by_capacity,
            self.rejected_immediate,
            self.admission_wait_ms_max,
            self.deferred_admission_max,
            self.admission_frame_dropped,
            now.saturating_sub(self.start_ms),
        );
        out
    }

    fn format_summary_json(&self, now: i64) -> String {
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"wall_ms\":{now},\"t_ms\":{},\"gate\":{},\"queue_enabled\":{},\
             \"queue_max_bytes\":{},\"queue_max_frames\":{},\"hold_frames\":{},\"hold_bytes\":{},\
             \"queued_frames\":{},\"queued_bytes\":{},\"queue_disabled_frames\":{},\
             \"flushed_frames\":{},\"flushed_bytes\":{},\"flush_waits\":{},\"timeout_flushes\":{},\
             \"overflow_frames\":{},\"overflow_bytes\":{},\"oversize_frames\":{},\
             \"oversize_bytes\":{},\"rejected_sessions\":{},\"close_failures\":{},\
             \"drop_noncritical_frames\":{},\"drop_noncritical_bytes\":{},\
             \"noncritical_sent_frames\":{},\"noncritical_sent_bytes\":{},\"coalesce_slots_current\":{},\"coalesce_slots_max\":{},\"coalesce_sent_frames\":{},\"coalesce_overwritten_frames\":{},\"coalesce_overflow_frames\":{},\"coalesce_purged_frames\":{},\"reject_login_frames\":{},\
             \"degrade_inworld_frames\":{},\"degraded_sessions_total_capped\":{},\
             \"degraded_sessions_current\":{},\"close_inworld_sessions\":{},\
             \"purged_frames\":{},\"dequeued_oversize_frames\":{},\
             \"max_depth_frames_hw\":{},\"max_depth_bytes_hw\":{},\
             \"depth_frames\":{},\"depth_bytes\":{},\"top_idents\":\"{}\",\
 \"top_sessions\":\"{}\",\"overflow_idents\":{},\"overflow_sessions\":{},\"queued_admission_sessions\":{},\"queued_admission_current\":{},\"released_admission_sessions\":{},\"rejected_by_age\":{},\"rejected_by_capacity\":{},\"rejected_immediate\":{},\"admission_wait_ms_max\":{},\"deferred_admission_max\":{},\"admission_frame_dropped\":{}}}",
            now.saturating_sub(self.start_ms),
            self.gate,
            u8::from(self.queue_enabled),
            self.queue_max_bytes,
            self.queue_max_frames,
            self.hold_frames,
            self.hold_bytes,
            self.queued_frames,
            self.queued_bytes,
            self.queue_disabled_frames,
            self.flushed_frames,
            self.flushed_bytes,
            self.flush_waits,
            self.timeout_flushes,
            self.overflow_frames,
            self.overflow_bytes,
            self.oversize_frames,
            self.oversize_bytes,
            self.rejected_sessions,
            self.close_failures,
            self.drop_noncritical_frames,
            self.drop_noncritical_bytes,
            self.noncritical_sent_frames,
            self.noncritical_sent_bytes,
            self.coalesce.current,
            self.coalesce.max,
            self.coalesce.sent,
            self.coalesce.overwritten,
            self.coalesce.overflow,
            self.coalesce.purged,
            self.reject_login_frames,
            self.degrade_inworld_frames,
            self.degraded_sessions.len(),
            self.degraded_current.len(),
            self.close_inworld_sessions,
            self.purged_frames,
            self.dequeued_oversize_frames,
            self.max_depth_frames,
            self.max_depth_bytes,
            self.last_depth_frames,
            self.last_depth_bytes,
            top_pairs(&self.by_ident),
            top_pairs(&self.by_session),
            self.ident_overflow,
            self.session_overflow,
            self.queued_admission_sessions,
            self.queued_admission_current,
            self.released_admission_sessions,
            self.rejected_by_age,
            self.rejected_by_capacity,
            self.rejected_immediate,
            self.admission_wait_ms_max,
            self.deferred_admission_max,
            self.admission_frame_dropped,
        );
        out
    }
}

/// 限速判定：首次或距上次 ≥ [`LOG_INTERVAL_MS`]。
fn due(last: Option<i64>, now: i64) -> bool {
    due_after(last, now, LOG_INTERVAL_MS)
}

/// 通用的「首次或距上次 ≥ `interval_ms`」判定（汇总用 [`SUMMARY_INTERVAL_MS`]）。
fn due_after(last: Option<i64>, now: i64, interval_ms: i64) -> bool {
    last.is_none_or(|last| now.saturating_sub(last) >= interval_ms)
}

/// 直方图 +1；键数到上限后只记 overflow（与 BotSvr `LoadMetrics` 的键上限同思路）。
fn bump(map: &mut HashMap<u16, u64>, overflow: &mut u64, key: u16, cap: usize) {
    if let Some(count) = map.get_mut(&key) {
        *count += 1;
    } else if map.len() < cap {
        map.insert(key, 1);
    } else {
        *overflow += 1;
    }
}

/// `k1:c1,k2:c2,...`（按计数降序、键升序打破平局；最多 [`TOP_N`] 项）。
fn top_pairs(map: &HashMap<u16, u64>) -> String {
    let mut pairs: Vec<(u16, u64)> = map.iter().map(|(&k, &v)| (k, v)).collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut out = String::new();
    for (i, (key, count)) in pairs.iter().take(TOP_N).enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, "{key}:{count}");
    }
    out
}

/// [`ENV_STATS_OUT`] 指向的目录（仅字面非空；相对路径按进程 cwd 解释）。
pub(crate) fn stats_out_dir() -> Option<PathBuf> {
    std::env::var_os(ENV_STATS_OUT)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// 追加一行到 `<dir>/gate_stats.ndjson`（目录不存在会创建）。
pub(crate) fn append_ndjson(dir: &Path, line: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("gate_stats.ndjson"))?;
    writeln!(file, "{line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats() -> DropStats {
        let mut s = DropStats::new(3, 0);
        s.set_queue_limits(true, 256 * 1024, 4096);
        s
    }

    fn queued(s: &mut DropStats, ident: u16, session: u16, now: i64) -> Note {
        s.note_queued(ident, session, 120, 1, 120, 0, now)
    }

    /// 判据 A/A+（总监裁决）：`SendChecked>0` 的帧入队必须计数，并产出含 ident/session/深度
    /// 的结构化日志；`hold_frames = queued_frames`。删掉计数或日志分支 ⇒ 本用例必红。
    #[test]
    fn held_frame_is_queued_and_logged() {
        let mut s = stats();
        let note = queued(&mut s, 50, 42, 1_000);
        assert_eq!(s.hold_frames, 1, "Hold 必须计数");
        assert_eq!(s.queued_frames, 1, "入队必须计数");
        assert_eq!(s.queued_bytes, 120);
        assert_eq!(s.overflow_frames, 0);
        let log = note.log.expect("首次入队必须产出行");
        for needle in [
            "event=gate_frame_queued",
            "gate=3",
            "reason=SendChecked>0",
            "ident=50",
            "session=42",
            "depth_frames=1",
            "queue_max_bytes=262144",
            "hold_frames=1",
            "queued_frames=1",
        ] {
            assert!(log.contains(needle), "入队日志缺 {needle}：{log}");
        }
        let summary = note.summary.expect("首次事件必须产出汇总");
        assert!(summary.contains("event=gate_backpressure_summary"));
        assert!(summary.contains("queued_frames=1"));
        assert!(summary.contains("queue_enabled=1"));
    }

    /// 入队日志 1s 限速，但计数继续长；第 1s 的那条带 `suppressed_since_last`。
    #[test]
    fn queued_log_is_rate_limited_but_counters_grow() {
        let mut s = stats();
        assert!(queued(&mut s, 50, 1, 10_000).log.is_some());
        assert!(queued(&mut s, 50, 1, 10_010).log.is_none(), "1s 内必须限速");
        assert_eq!(s.queued_frames, 2);
        let log = queued(&mut s, 50, 1, 11_000)
            .log
            .expect("到 1s 必须再出一行");
        assert!(log.contains("suppressed_since_last=1"), "{log}");
        assert!(log.contains("queued_frames=3"));
        assert!(queued(&mut s, 50, 1, 11_001).log.is_none());
    }

    /// 判据 B（总监裁决）：关键帧溢出且**未进世界** ⇒ 拒绝登录计数 +1、日志 `stage=login`，
    /// 且 `close=sent` / `rejected_sessions=1`（明确失败发生了）。删掉该分支 ⇒ 本用例必红。
    #[test]
    fn reject_login_is_counted_and_logged_with_close() {
        let mut s = stats();
        let note = s.note_reject_login(51, 43, 900, 4096, 262_144, CloseOutcome::Sent, 2_000);
        assert_eq!(s.overflow_frames, 1);
        assert_eq!(s.overflow_bytes, 900);
        assert_eq!(
            s.reject_login_frames, 1,
            "未进世界的溢出必须记 reject_login"
        );
        assert_eq!(s.degrade_inworld_frames, 0);
        assert_eq!(s.rejected_sessions, 1);
        assert_eq!(
            s.close_inworld_sessions, 0,
            "登录阶段关闭不是 close_inworld"
        );
        assert_eq!(s.queued_frames, 0);
        assert_eq!(s.by_ident.get(&51), Some(&1), "拒绝帧要按 ident 归因");
        assert_eq!(s.by_session.get(&43), Some(&1), "拒绝帧要按 session 归因");
        let log = note.log.expect("溢出必须立即出行（独立限速）");
        for needle in [
            "event=gate_frame_overflow",
            "reason=QueueFull",
            "channel=critical",
            "stage=login",
            "in_world=0",
            "ident=51",
            "session=43",
            "depth_frames=4096",
            "queue_max_bytes=262144",
            "close=sent",
            "close_sent=1",
            "overflow_frames=1",
            "reject_login_frames=1",
            "rejected_sessions=1",
            "close_inworld_sessions=0",
        ] {
            assert!(log.contains(needle), "拒绝登录日志缺 {needle}：{log}");
        }
        assert_eq!(s.max_depth_frames, 4096);
        assert_eq!(s.max_depth_bytes, 262_144);
    }

    /// **不变量**：关键帧溢出且**已进世界** ⇒ 只降级、不关会话；`close_inworld` 恒 0。
    ///
    /// 删掉 `in_world` 分支（让它也走关闭）⇒ 本用例的 `degrade_inworld_frames`/`degraded_sessions`
    /// 断言与 `close_inworld_sessions=0` 同时红。
    #[test]
    fn inworld_overflow_degrades_never_closes() {
        let mut s = stats();
        let note = s.note_degrade_inworld(41, 77, 44, 4096, 262_144, 3_000);
        assert_eq!(s.overflow_frames, 1);
        assert_eq!(s.degrade_inworld_frames, 1);
        assert_eq!(s.reject_login_frames, 0, "已进世界不得记成拒绝登录");
        assert_eq!(s.rejected_sessions, 0, "已进世界不得关会话");
        assert_eq!(s.close_failures, 0);
        assert_eq!(s.close_inworld_sessions, 0, "close_inworld 目标恒 0");
        assert_eq!(s.degraded_sessions(), 1, "必须有降级标记");
        assert!(!s.claim_session_degrade(77), "同一会话降级标记去重");
        let log = note.log.expect("降级必须出行");
        for needle in [
            "event=gate_frame_degrade",
            "channel=critical",
            "stage=in_world",
            "in_world=1",
            "close=none",
            "degraded_session=1",
            "degraded_sessions_total_capped=1",
            "degrade_inworld_frames=1",
            "close_inworld_sessions=0",
        ] {
            assert!(log.contains(needle), "降级日志缺 {needle}：{log}");
        }
    }

    /// `close_inworld` 的可观测面：只有真对已进世界会话写 `GM_CLOSE` 才涨（用于钉不变量）。
    #[test]
    fn close_inworld_counter_tracks_inworld_closes_only() {
        let mut s = stats();
        s.note_close_sent(false);
        assert_eq!(s.close_inworld_sessions, 0);
        s.note_close_sent(true);
        assert_eq!(s.close_inworld_sessions, 1);
    }

    /// 非关键帧丢弃：计数 + 归因 + 日志；不占 `hold_frames`、不进队列（`queued_frames` 不动）。
    #[test]
    fn noncritical_drop_is_counted_and_logged() {
        let mut s = stats();
        let note = s.note_drop_noncritical(
            41,
            9,
            44,
            NonCriticalDropReason::SendChecked,
            true,
            0,
            0,
            1_000,
        );
        assert_eq!(s.drop_noncritical_frames, 1);
        assert_eq!(s.drop_noncritical_bytes, 44);
        assert_eq!(s.hold_frames, 0, "非关键通道不是 Hold 分支");
        assert_eq!(s.queued_frames, 0, "非关键帧永不入队");
        assert_eq!(s.overflow_frames, 0);
        assert_eq!(s.by_ident.get(&41), Some(&1));
        let log = note.log.expect("丢弃必须出行");
        for needle in [
            "event=gate_frame_drop",
            "reason=NonCritical",
            "channel=noncritical",
            "why=SendChecked>0",
            "in_world=1",
            "ident=41",
            "session=9",
            "drop_noncritical_frames=1",
        ] {
            assert!(log.contains(needle), "非关键丢弃日志缺 {needle}：{log}");
        }
        s.note_drop_noncritical(
            10,
            9,
            44,
            NonCriticalDropReason::CriticalPending,
            true,
            2,
            88,
            1_001,
        );
        assert_eq!(s.drop_noncritical_frames, 2);
        let log = s
            .note_drop_noncritical(
                10,
                9,
                44,
                NonCriticalDropReason::CriticalPending,
                true,
                2,
                88,
                2_500,
            )
            .log
            .expect("限速到点必须再出行");
        assert!(log.contains("why=CriticalPending"), "{log}");
        assert!(
            log.contains("depth_frames=2"),
            "必须记录丢弃时的关键帧积压：{log}"
        );
    }

    /// 溢出日志与入队日志**各自限速**：同一秒内先入队再溢出，溢出那条仍要出行（不允许被吞）。
    #[test]
    fn overflow_log_not_suppressed_by_queued_log() {
        let mut s = stats();
        assert!(queued(&mut s, 50, 1, 5_000).log.is_some());
        let log = s
            .note_reject_login(50, 2, 10, 1, 10, CloseOutcome::Sent, 5_010)
            .log
            .expect("溢出日志不得被入队日志限速吞掉");
        assert!(log.contains("event=gate_frame_overflow"), "{log}");
    }

    /// `GM_CLOSE` 去重：同一会话只 true 一次；不同会话各 true。
    #[test]
    fn close_is_sent_once_per_session() {
        let mut s = stats();
        assert!(s.claim_session_close(42));
        assert!(!s.claim_session_close(42), "同一会话不得重复关闭");
        assert!(s.claim_session_close(43));
        assert_eq!(s.closed_sessions.len(), 2);
    }

    /// 回退开关路径：`Hold` 帧按 oracle 直接丢，但必须计数 + 日志（不静默）。
    #[test]
    fn disabled_queue_drop_is_still_observed() {
        let mut s = DropStats::new(9, 0);
        s.set_queue_limits(false, 0, 0);
        let note = s.note_dropped_hold(50, 7, 333, 1_000);
        assert_eq!(s.hold_frames, 1);
        assert_eq!(s.queue_disabled_frames, 1);
        assert_eq!(s.queued_frames, 0);
        let log = note.log.expect("回退路径也必须出行");
        assert!(log.contains("reason=SendChecked>0"), "{log}");
        assert!(log.contains("queue=disabled"), "{log}");
        assert!(log.contains("queue_disabled_frames=1"), "{log}");
        let summary = note.summary.unwrap();
        assert!(summary.contains("queue_enabled=0"), "{summary}");
    }

    /// oracle 单包超阈值丢点：单独计数、reason 不同、仍进失败直方图。
    #[test]
    fn oversize_drop_is_counted_separately() {
        let mut s = stats();
        let note = s.note_oversize(50, 7, 999, 0);
        assert_eq!(s.oversize_frames, 1);
        assert_eq!(s.hold_frames, 0);
        assert_eq!(s.oversize_bytes, 999);
        assert_eq!(s.by_ident.get(&50), Some(&1));
        let log = note.log.unwrap();
        assert!(log.contains("reason=Oversize"), "{log}");
        assert!(log.contains("ident=50"));
        assert!(log.contains("session=7"));
    }

    /// 补发计数：`flush_waits` 只在撞阈值等待回显时 +1；超时补发单独计数。
    #[test]
    fn flush_counters() {
        let mut s = stats();
        s.note_flushed(100, false, 0, 0);
        s.note_flushed(100, true, 0, 0);
        s.note_flushed(50, false, 0, 0);
        assert_eq!(s.flushed_frames, 3);
        assert_eq!(s.flushed_bytes, 250);
        assert_eq!(s.flush_waits, 1);
        s.note_timeout_flush();
        s.note_timeout_flush();
        assert_eq!(s.timeout_flushes, 2);
    }

    /// 非关键直发计数：帧数与字节数在**同一点**累加，字节数饱和不回绕。
    /// 删掉 `note_noncritical_sent` 里的字节累加（只数帧）⇒ 第二个断言必红；
    /// 把 `saturating_add` 换成 `+=`（溢出回绕/调试期 panic）⇒ 饱和断言必红。
    #[test]
    fn noncritical_sent_counts_frames_and_bytes_together() {
        let mut s = stats();
        s.note_noncritical_sent(44);
        s.note_noncritical_sent(100);
        assert_eq!(s.noncritical_sent_frames, 2);
        assert_eq!(s.noncritical_sent_bytes, 144);
        // 饱和：再累加 usize::MAX 不回绕，钳在 u64::MAX。
        s.note_noncritical_sent(usize::MAX);
        assert_eq!(s.noncritical_sent_frames, 3, "饱和路径也照样数帧");
        assert_eq!(
            s.noncritical_sent_bytes,
            u64::MAX,
            "字节数必须钳在 u64::MAX"
        );
    }

    /// 退化输入：零字节 / ident=session=0 也必须计数并出行（不允许空集静默）。
    #[test]
    fn zero_sized_frame_is_still_observed() {
        let mut s = stats();
        let note = s.note_queued(0, 0, 0, 1, 0, 0, 0);
        assert_eq!(s.queued_frames, 1);
        let log = note.log.unwrap();
        assert!(log.contains("ident=0") && log.contains("session=0") && log.contains("bytes=0"));
    }

    /// 按线观测牙（卡 `openmir2-gateway-throughput-pipeline` 方案 S）：
    /// 两条线各自的 queued/flushed/dropped/overflow 互不串扰，JSON 行携带自己的线号。
    /// 删掉 `DropStats::new` 里的 `gate` 参数写入、或把计数做成全局共享 ⇒ 本用例必红。
    #[test]
    fn per_line_counters_are_independent() {
        let mut a = DropStats::new(0, 1_000);
        let mut b = DropStats::new(1, 1_000);
        let _ = queued(&mut a, 41, 9, 2_000);
        let _ = b.note_drop_noncritical(
            41,
            9,
            44,
            NonCriticalDropReason::SendChecked,
            false,
            0,
            0,
            2_002,
        );
        let ja = a.final_summary_json(3_000).expect("0 线有事件");
        let jb = b.final_summary_json(3_000).expect("1 线有事件");
        for key in [
            "\"gate\":0",
            "\"queued_frames\":1",
            "\"drop_noncritical_frames\":0",
        ] {
            assert!(ja.contains(key), "0 线缺 {key}：{ja}");
        }
        for key in [
            "\"gate\":1",
            "\"queued_frames\":0",
            "\"drop_noncritical_frames\":1",
        ] {
            assert!(jb.contains(key), "1 线缺 {key}：{jb}");
        }
        assert_eq!(a.overflow_frames, 0);
        assert_eq!(b.overflow_frames, 0);
    }

    /// 直方图键上限：第 49 个 ident / session 进 overflow，不无限长。
    #[test]
    fn histograms_are_bounded() {
        let mut s = stats();
        for i in 0..100u16 {
            let _ = s.note_reject_login(i, u16::MAX - i, 1, 1, 1, CloseOutcome::Duplicate, 0);
        }
        assert_eq!(s.by_ident.len(), MAX_IDENT_KEYS);
        assert_eq!(
            s.ident_overflow,
            u64::from(100 - u16::try_from(MAX_IDENT_KEYS).unwrap())
        );
        assert_eq!(s.by_session.len(), MAX_SESSION_KEYS);
        assert_eq!(
            s.session_overflow,
            u64::from(100 - u16::try_from(MAX_SESSION_KEYS).unwrap())
        );
    }

    /// NDJSON：字段可被下行脚本按 JSON 解析（键名/数值形态），含绝对 `wall_ms` 与队列口径。
    /// 直方图只统计**被拒绝**的帧（overflow + oversize），故这里同时制造一次溢出。
    #[test]
    fn ndjson_summary_is_valid_json_and_appends() {
        let mut s = DropStats::new(4, 1_000);
        s.set_queue_limits(true, 262_144, 4096);
        let _ = queued(&mut s, 50, 9, 2_000);
        let _ = s.note_reject_login(50, 9, 10, 1, 130, CloseOutcome::Sent, 2_001);
        let _ = s.note_drop_noncritical(
            41,
            9,
            44,
            NonCriticalDropReason::SendChecked,
            false,
            0,
            0,
            2_002,
        );
        let json = s.final_summary_json(6_000).expect("有事件就要有终值");
        for key in [
            "\"wall_ms\":6000",
            "\"t_ms\":5000",
            "\"gate\":4",
            "\"queue_enabled\":1",
            "\"queue_max_bytes\":262144",
            "\"hold_frames\":2",
            "\"queued_frames\":1",
            "\"flushed_frames\":0",
            "\"overflow_frames\":1",
            "\"rejected_sessions\":1",
            "\"reject_login_frames\":1",
            "\"degrade_inworld_frames\":0",
            "\"degraded_sessions_total_capped\":0",
            "\"close_inworld_sessions\":0",
            "\"drop_noncritical_frames\":1",
            "\"noncritical_sent_frames\":0",
            "\"noncritical_sent_bytes\":0",
            "\"top_idents\":\"41:1,50:1\"",
            "\"top_sessions\":\"9:2\"",
        ] {
            assert!(json.contains(key), "NDJSON 缺 {key}：{json}");
        }
        assert!(!json.contains(' '), "NDJSON 不许带空白：{json}");
        assert!(json.starts_with('{') && json.ends_with('}'));
        // 追加写：两行都能读回。
        let dir = std::env::temp_dir().join(format!(
            "gate-backpressure-ndjson-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        append_ndjson(&dir, &json).unwrap();
        append_ndjson(&dir, &json).unwrap();
        let text = std::fs::read_to_string(dir.join("gate_stats.ndjson")).unwrap();
        assert_eq!(text.lines().count(), 2, "两行累计值：{text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 没有任何事件 ⇒ 不产出终值汇总（不制造噪声）。
    #[test]
    fn final_summary_is_absent_without_events() {
        let s = DropStats::new(0, 0);
        assert!(s.final_summary(10_000).is_none());
        assert!(s.final_summary_json(10_000).is_none());
    }

    /// **停止排水事件**（卡 `openmir2-drain-stopped-event`）：字段集合与口径写死。
    /// `sessions_alive` / `downlink_pending_*` 是**本线**量；`tombstone_skipped` /
    /// `downlink_dead_socket` / `close_total` 是**进程级全局**（多线汇总只取一次、不得相加）。
    /// 变异：删任一字段 ⇒ 本用例红。
    #[test]
    fn drain_stopped_line_has_fixed_fields() {
        let stats = DropStats::default();
        let line = stats.drain_stopped_line(1_791_000_000_500, 7, 12, 3456);
        for needle in [
            "event=drain_stopped ",
            "uptime_ms=1791000000500",
            "since_start_ms=",
            "gate=",
            "sessions_alive=7",
            "downlink_pending_frames=12",
            "downlink_pending_bytes=3456",
            "tombstone_skipped=",
            "downlink_dead_socket=",
            "close_total=",
        ] {
            assert!(line.contains(needle), "停止排水事件缺 {needle}：{line}");
        }
    }

    /// 观测卡：满集合时必须返回 false（不再虚报首次标记），当前 gauge 与累计值分开。
    #[test]
    fn degrade_claim_returns_false_when_capped_and_split_from_total() {
        let mut s = stats();
        for id in 0..MAX_CLOSED_SESSIONS as u16 {
            assert!(
                s.claim_session_degrade(id),
                "前 {MAX_CLOSED_SESSIONS} 个必须首次为 true"
            );
        }
        assert_eq!(s.degraded_sessions(), MAX_CLOSED_SESSIONS);
        assert_eq!(s.degraded_current(), MAX_CLOSED_SESSIONS);
        assert!(
            !s.claim_session_degrade(60_000),
            "集合已满、实际未插入 ⇒ 必须返回 false（日志不得虚报 degraded_session=1）"
        );
        assert_eq!(
            s.degraded_sessions(),
            MAX_CLOSED_SESSIONS,
            "累计集合到顶后不变"
        );
    }

    /// 会话释放只清**当前** gauge，累计值不动。
    #[test]
    fn session_release_clears_current_only() {
        let mut s = stats();
        assert!(s.claim_session_degrade(7));
        s.note_session_released(7);
        assert_eq!(s.degraded_current(), 0, "当前降级数必须回落到 0");
        assert_eq!(s.degraded_sessions(), 1, "累计（_total_capped）保持");
    }

    /// 汇总行口径：当前深度 + 历史高水位分开；暴露改名后的字段。
    #[test]
    fn summary_reports_current_depth_and_capped_total() {
        let mut s = stats();
        let _ = s.note_queued(41, 7, 100, 3, 300, 0, 1_000);
        s.note_purged(2, 1, 100);
        s.note_dequeued_oversize(0, 0);
        let line = s.format_summary(6_000);
        for needle in [
            "degraded_sessions_total_capped=",
            "degraded_sessions_current=",
            "max_depth_frames_hw=3",
            "depth_frames=0",
            "purged_frames=2",
            "dequeued_oversize_frames=1",
            "noncritical_sent_bytes=0",
        ] {
            assert!(line.contains(needle), "汇总行缺 {needle}：{line}");
        }
        let json = s.format_summary_json(6_000);
        assert!(
            json.contains("\"depth_frames\":0"),
            "JSON 缺当前深度：{json}"
        );
        assert!(
            json.contains("\"degraded_sessions_total_capped\":0"),
            "JSON 缺改名后的累计字段：{json}"
        );
        assert!(
            json.contains("\"noncritical_sent_bytes\":0"),
            "JSON 缺非关键直发字节数：{json}"
        );
    }

    /// 队列账目闭合：`queued = flushed + purged + dequeued_oversize + 队列当前深度`。
    #[test]
    fn queue_accounting_closes_with_purge() {
        use crate::gate_queue::{EnqueueOutcome, PendingQueue};
        let mut q = PendingQueue::new(true, 1_024, 8);
        let mut s = stats();
        for i in 0..3u8 {
            assert_eq!(q.enqueue(vec![i; 10]), EnqueueOutcome::Queued);
            let _ = s.note_queued(41, 7, 10, q.len(), q.bytes(), 0, 1_000 + i64::from(i));
        }
        let frame = q.pop_front().expect("有帧");
        s.note_flushed(frame.len(), false, q.len(), q.bytes());
        // 模拟"会话释放清理"：移除首字节为 2 的帧
        let purged = q.retain(|wire| wire.first() != Some(&2));
        s.note_purged(purged, q.len(), q.bytes());
        let lhs = s.queued_frames();
        let rhs =
            s.flushed_frames() + s.purged_frames() + s.dequeued_oversize_frames() + q.len() as u64;
        assert_eq!(lhs, rhs, "队列账目必须闭合：queued={lhs} rhs={rhs}");
        assert_eq!(s.last_depth_frames, q.len(), "当前深度必须等于队列实际长度");
    }

    // ---- 卡 `openmir2-gate-noncritical-flood`：合并槽 ----

    /// 默认关闭时零副作用：不入槽、不分配、不计数。
    #[test]
    fn coalesce_off_is_transparent() {
        let mut c = CoalesceSlots::new(false);
        assert!(!c.insert(7, 77, 10, &[1, 2, 3]));
        assert!(c.is_empty());
        assert_eq!(c.snapshot(), CoalesceSnapshot::default());
        assert!(c.pop_first().is_none());
    }

    /// 同键覆盖为最新；冲刷按 `(session, actor, ident)` 升序（同 actor 的 10 先于 41）。
    #[test]
    fn coalesce_keeps_latest_per_key_and_flushes_in_key_order() {
        let mut c = CoalesceSlots::new(true);
        for i in 0..3u8 {
            assert!(c.insert(7, 77, 10, &[10, i]));
            assert!(c.insert(7, 77, 41, &[41, i]));
        }
        let snap = c.snapshot();
        assert_eq!(snap.current, 2, "同键只留一帧");
        assert_eq!(snap.overwritten, 4, "3 次 10 + 3 次 41 ⇒ 4 次覆盖");
        assert_eq!(c.pop_first(), Some(vec![10, 2]), "必须是最新一转");
        assert_eq!(c.pop_first(), Some(vec![41, 2]), "10 必须先于 41");
        assert!(c.pop_first().is_none());
        assert_eq!(c.snapshot().sent, 2);
    }

    /// 每会话上限 256：超限逐出最旧并计入 overflow（不无界增长）。
    #[test]
    fn coalesce_session_cap_evicts_oldest_and_counts() {
        let mut c = CoalesceSlots::new(true);
        let extra = 44i32;
        for actor in 0..(i32::try_from(COALESCE_SESSION_MAX_FRAMES).unwrap() + extra) {
            assert!(c.insert(7, actor, 10, &[1]));
        }
        let snap = c.snapshot();
        assert_eq!(snap.current, COALESCE_SESSION_MAX_FRAMES);
        assert_eq!(snap.overflow, u64::try_from(extra).unwrap());
        assert!(!c.contains(7, 0, 10), "最旧的必须先被逐出");
        assert!(c.contains(7, extra, 10), "新 actor 必须留住");
        let mut flushed = 0usize;
        while c.pop_first().is_some() {
            flushed += 1;
        }
        assert_eq!(flushed, COALESCE_SESSION_MAX_FRAMES);
    }

    /// 每条 gate 线上限 4096（跨会话合计）：超限逐出全局最旧并计入 overflow。
    #[test]
    fn coalesce_gate_cap_evicts_oldest_across_sessions() {
        let mut c = CoalesceSlots::new(true);
        let (sessions, per_session) = (20u16, 250i32);
        for session in 0..sessions {
            for actor in 0..per_session {
                assert!(c.insert(session, actor, 10, &[1]));
            }
        }
        let total = usize::from(sessions) * usize::try_from(per_session).unwrap();
        let snap = c.snapshot();
        assert_eq!(snap.current, COALESCE_GATE_MAX_FRAMES);
        assert_eq!(
            snap.overflow,
            u64::try_from(total - COALESCE_GATE_MAX_FRAMES).unwrap()
        );
        assert!(!c.contains(0, 0, 10), "全局最旧必须被逐出");
        assert!(c.contains(19, 249, 10), "最新插入必须留住");
    }

    /// 会话释放清理只删该 `SessionId` 的槽帧（防 SessionId 复用误投），并计入 purged。
    #[test]
    fn coalesce_purge_session_removes_only_that_session() {
        let mut c = CoalesceSlots::new(true);
        assert!(c.insert(7, 1, 10, &[1]));
        assert!(c.insert(7, 1, 41, &[2]));
        assert!(c.insert(8, 1, 10, &[3]));
        assert_eq!(c.purge_session(7), 2);
        assert_eq!(c.purge_session(7), 0, "重复清理无副作用");
        assert_eq!(c.snapshot().current, 1);
        assert_eq!(c.snapshot().purged, 2);
        assert_eq!(c.pop_first(), Some(vec![3]));
    }
}
