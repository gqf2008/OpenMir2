//! **入口三段计数**（卡 `openmir2-game-svr-entry-triple`）。
//!
//! 背景（2026-11-17 仪表态 1000 档）：DBSrv 侧 `525_sent=1000 525_fail=0` 已把入口第一段闭合，
//! 客户端 `in_world 975/1000`，剩下 **25** 个卡在「525 之后、进世界之前」。这一段服务端此前
//! **没有任何观测**（`658_sent = enter_ok` 的理由不成立：658 只说明发了 `SM_SENDNOTICE`）。
//!
//! 本模块只做**旁路计数**，三个原子量与三个调用点一一对应：
//!
//! | 计数 | 调用点（唯一） | 语义 |
//! | --- | --- | --- |
//! | [`LOGON_FRAMES_SEEN`] | `GateEvent::LoadDbRequest` 分支 | 网关侧认证通过、取角色进世界的登录事件到达 |
//! | [`ENTER_ATTEMPT`] | `DBR_LOADHUMANRCD(1100) recog==1` 回包分支入口 | 拿到角色数据、开始进世界流程 |
//! | [`ENTER_OK`] | `world.enter_map_at(..)` 返回 `Ok(id)` 分支 | 真正进入世界（会话 + 实体落图） |
//! | [`LOAD_REPLY_OTHER`] | `ident == DBR_LOADHUMANRCD && recog != 1` 的 else 分支 | 取档应答到了但**不是成功码**（修复前该分支完全静默） |
//!
//! 相邻两两之差即缺口：
//! - `logon_frames_seen - enter_attempt - load_reply_other`：**连应答都没等到**（请求没到 DBSvr /
//!   应答在单连接上丢或错配 / DBSvr 侧静默丢弃）——这是卡 `openmir2-entry-load-reply-buckets` 要分开的那一段；
//! - `enter_attempt - enter_ok`：开始进世界但失败（解析失败/准入拒绝/落图失败）。
//!
//! `load_reply_other` 另采样前 [`SAMPLE_LIMIT`] 条原样字段（`ENTRY_SAMPLE load_reply_recog_other …`）。
//!
//! **不改任何协议/回包/业务分支**；打印沿用 gate 的 `ENTRY_TELEMETRY` 单行风格，带 `svc=game-svr`
//! 便于与 gate 行区分。每 `PRINT_EVERY` 次事件打印一行（用 `fetch_add` 的返回值判档，
//! 不要打印时再读全局量——多线程下会漏档或重复打）。
//!
//! 计数语义的一个诚实边界：`RequeueSaving`（角色数据保存中）会把同一次登录**重新入队**，
//! 其后的新一次尝试会让 `enter_attempt` 超出 `logon_frames_seen`。所以
//! `logon ≥ attempt ≥ ok` 只在「无重排队」时成立；若读数违背它，先数日志里的
//! 「角色数据保存中,稍后重新读取」。

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// 汇总打印的事件间隔（每 N 次事件打印一行；0 = 从不打印）。
const PRINT_EVERY: u64 = 100;

/// 网关侧登录事件到达数（`GateEvent::LoadDbRequest`）。
pub static LOGON_FRAMES_SEEN: AtomicU64 = AtomicU64::new(0);
/// 开始进世界流程的次数（`DBR_LOADHUMANRCD(1100) recog==1` 回包分支入口）。
pub static ENTER_ATTEMPT: AtomicU64 = AtomicU64::new(0);
/// 真正进入世界的次数（`world.enter_map_at(..)` 返回 `Ok`）。
pub static ENTER_OK: AtomicU64 = AtomicU64::new(0);
/// `DBR_LOADHUMANRCD(1100)` 且 **`recog != 1`** 的取档应答数（卡 `openmir2-entry-load-reply-buckets`）。
///
/// 该分支**修复前完全静默**：应答被取走、不打日志、不计 [`ENTER_ATTEMPT`] ⇒
/// 「`logon_frames_seen - enter_attempt` 的缺口」到底是「没回包」还是「回了失败码」分不开。
pub static LOAD_REPLY_OTHER: AtomicU64 = AtomicU64::new(0);

/// **首个登录事件**的会话时钟（`world.clock_ms`）；只写一次（卡 `openmir2-entry-rate-instrument`）。
/// 未发生 = `-1`。速率 = (`last_enter_ms` − `first_enter_ms`) 与条数一起算，不再靠外部日志推。
static FIRST_ENTER_MS: AtomicI64 = AtomicI64::new(-1);
/// **末次进世界成功**的会话时钟；每次成功覆盖（只保留最后一条）。
static LAST_ENTER_MS: AtomicI64 = AtomicI64::new(-1);

/// 发往 6000 面的取档请求数（`req_tx.send` 成功 = 已排进 DB 链路；卡 `openmir2-entry-db-chain-counters`）。
///
/// 链路：`logon_frames_seen` → **`loaddb_request_sent`** → （DBSrv `load_request_seen`）→
/// **`loaddb_reply_seen`** → `enter_attempt` → `enter_ok`，每一段独立对账。
pub static LOADDB_REQUEST_SENT: AtomicU64 = AtomicU64::new(0);
/// 写 6000 面失败次数（`run_db_link` 的 `write_all/flush` 失败 ⇒ 已排队的请求丢了）。
pub static LOADDB_WRITE_ERROR: AtomicU64 = AtomicU64::new(0);
/// Q15/阶段 4 per-link pending 上限（配置保证 link < 本值）。
pub const MULTICONN_MAX_LINKS: usize = 8;

/// **已排进 DB 链路但尚未写出**的帧数（卡 `openmir2-db-write-stall`）：
/// 计数域=**经 `req_tx` 的全部帧**（取档 + 各区断线/周期存档 + 单存档）——writer 对每帧写出
/// 都递减 1，两侧必须同源（卡 `openmir2-db-write-pending-counter-mismatch`）。
/// 入队端一律「**先计数后 send**」，send 失败用 [`record_db_written`] 回滚占位；
/// `loaddb_request_sent` 是**排队成功**计数（`req_tx.send` 返回 Ok），不等于已写到 socket；
/// 本计数在 `run_db_link` 的 `write_all+flush` 成功后递减，因此
/// `db_write_pending > 0 且 db_flush_age_ms 持续增大` = 写端被对端背压卡住。
/// 兼容镜像：与内部 `DB_PENDING` 同一临界区内更新；**一致性快照用 `db_pending_snapshot`**，
/// 不要用本静态量与 per-link 字段拼快照（卡 `openmir2-db-pending-counter-atomicity`）。
pub static DB_WRITE_PENDING: AtomicU64 = AtomicU64::new(0);

/// `db_write_pending` / `db_pending_link_0..7` / `db_flush_age_ms` 的同一份一致快照。
#[derive(Clone, Copy)]
struct PendingSnapshot {
    total: u64,
    oldest_ms: i64,
    links: [u64; MULTICONN_MAX_LINKS],
}

/// global 与 per-link pending 放在同一受保护结构里：更新与快照读共享同一把短锁，
/// 因此任意一次快照都满足 `total == Σ links`（on N>=2）。
struct PendingState {
    total: u64,
    oldest_ms: i64,
    links: [u64; MULTICONN_MAX_LINKS],
}

static DB_PENDING: Mutex<PendingState> = Mutex::new(PendingState {
    total: 0,
    oldest_ms: 0,
    links: [0; MULTICONN_MAX_LINKS],
});

fn db_pending_lock() -> std::sync::MutexGuard<'static, PendingState> {
    DB_PENDING.lock().unwrap_or_else(|e| e.into_inner())
}

fn db_pending_snapshot_locked(st: &PendingState) -> PendingSnapshot {
    PendingSnapshot {
        total: st.total,
        oldest_ms: st.oldest_ms,
        links: st.links,
    }
}

fn db_pending_snapshot() -> PendingSnapshot {
    db_pending_snapshot_locked(&db_pending_lock())
}

fn db_pending_decrement_locked(st: &mut PendingState) {
    if st.total <= 1 {
        st.total = 0;
        st.oldest_ms = 0;
    } else {
        st.total -= 1;
    }
}

/// 扣减指定 link 的实际在途量，并让 global total 同步扣减同一数量（saturating）。
/// 正常配对路径 `n <= links[idx]` 与旧「global/link 各自 saturating_sub(n)」同值；
/// link 欠账时也不会把其他 link 的 global 份额扣掉，保持 `total == Σ links`。
fn db_pending_decrement_link_locked(st: &mut PendingState, idx: usize, n: u64) {
    let dec = st.links[idx].min(n);
    st.links[idx] -= dec;
    if st.total <= dec {
        st.total = 0;
        st.oldest_ms = 0;
    } else {
        st.total -= dec;
    }
}

// ---------------------------------------------------------------------------
// T-344 阶段 2：周期存档节流（`MIR2_SAVE_PACING`）计数/仪表。
// 仅 on 路径由 `sync_pacing_counters` 同步；off 不调用 ⇒ 全 0、零开销。
// ---------------------------------------------------------------------------
pub static PACING_ENQUEUED_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_NEW_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_COALESCED_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_SENDS_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_BYPASS_SENDS_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_SEND_FAIL_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_DISCONNECTED_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_DISCARDED_NO_DB_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_SUPERSEDED_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_DEFERRED_TO_WAITING_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_SHUTDOWN_DRAINED_TOTAL: AtomicU64 = AtomicU64::new(0);
pub static PACING_PENDING_CURRENT: AtomicU64 = AtomicU64::new(0);
pub static PACING_PENDING_BYTES_CURRENT: AtomicU64 = AtomicU64::new(0);
pub static PACING_PENDING_TOKENS_CURRENT: AtomicU64 = AtomicU64::new(0);
pub static PACING_DISPATCH_DELAY_MS_MAX: AtomicI64 = AtomicI64::new(0);
pub static PACING_WARN_30S_TOTAL: AtomicU64 = AtomicU64::new(0);

/// 同步纯状态机计数到全局仪表（totals/gauges；仅 on 路径调用）。
pub fn sync_pacing_counters(c: &crate::save_pacing::PacingCounters) {
    PACING_ENQUEUED_TOTAL.store(c.enqueued_total, Relaxed);
    PACING_NEW_TOTAL.store(c.new_total, Relaxed);
    PACING_COALESCED_TOTAL.store(c.coalesced_total, Relaxed);
    PACING_SENDS_TOTAL.store(c.sends_total, Relaxed);
    PACING_BYPASS_SENDS_TOTAL.store(c.bypass_sends_total, Relaxed);
    PACING_SEND_FAIL_TOTAL.store(c.send_fail_total, Relaxed);
    PACING_DISCONNECTED_TOTAL.store(c.disconnected_total, Relaxed);
    PACING_DISCARDED_NO_DB_TOTAL.store(c.discarded_no_db_total, Relaxed);
    PACING_SUPERSEDED_TOTAL.store(c.superseded_total, Relaxed);
    PACING_DEFERRED_TO_WAITING_TOTAL.store(c.deferred_to_waiting_total, Relaxed);
    PACING_SHUTDOWN_DRAINED_TOTAL.store(c.shutdown_drained_total, Relaxed);
    PACING_PENDING_CURRENT.store(c.pending_current, Relaxed);
    PACING_PENDING_BYTES_CURRENT.store(c.pending_bytes_current, Relaxed);
    PACING_DISPATCH_DELAY_MS_MAX.store(c.dispatch_delay_ms_max, Relaxed);
    PACING_WARN_30S_TOTAL.store(c.warn_30s_total, Relaxed);
}

/// `pacing_pending_tokens_current` 采样入口：`FrontEngine::begin_pending_save` /
/// `end_pending_save` 变更即更新（两阶段均 off 时无人调用 ⇒ 恒 0；任一阶段 on 反映全量 token）。
pub fn set_pacing_pending_tokens_current(v: u64) {
    PACING_PENDING_TOKENS_CURRENT.store(v, Relaxed);
}

#[allow(dead_code)]
#[must_use]
pub fn pacing_pending_tokens_current() -> u64 {
    PACING_PENDING_TOKENS_CURRENT.load(Relaxed)
}

/// 一帧入队（**先于 `req_tx.send` 调用**）：队首时刻只在 **0→1** 时写，保证是「最老」而不是「最新」。
#[allow(dead_code)]
pub fn record_db_enqueued(now_ms: i64) {
    let mut st = db_pending_lock();
    if st.total == 0 {
        st.oldest_ms = now_ms;
    }
    st.total = st.total.wrapping_add(1);
    DB_WRITE_PENDING.store(st.total, Relaxed);
}

/// 一帧写出（`write_all+flush` 成功）：递减；回到 0 时清空队首时刻。
/// 亦用于「先计数后 send」的 **send 失败回滚**（该帧不会写出）。
pub fn record_db_written() {
    let mut st = db_pending_lock();
    db_pending_decrement_locked(&mut st);
    DB_WRITE_PENDING.store(st.total, Relaxed);
}

/// 链路断开：已排队但未写出的帧随连接一起丢（重连后不会重放），计数归零。
pub fn record_db_pending_reset() {
    let mut st = db_pending_lock();
    st.total = 0;
    st.oldest_ms = 0;
    st.links = [0; MULTICONN_MAX_LINKS];
    DB_WRITE_PENDING.store(0, Relaxed);
}

// ---------------------------------------------------------------------------
// T-346 阶段 4：多连接 / account 分片 / OrderGate 计数（仅 on 路径更新；off 全 0）。
// Q15：ENTRY_TELEMETRY 仅在 on N>=2 时于行尾追加固定 schema；`[DBMULTI]` 仅 env 开时输出。
// ---------------------------------------------------------------------------
static MULTICONN_LINKS_CONFIGURED: AtomicU64 = AtomicU64::new(0);
static MULTICONN_LINKS_CONNECTED_CURRENT: AtomicU64 = AtomicU64::new(0);
static MULTICONN_LINK_WRITE_ERRORS_TOTAL: [AtomicU64; MULTICONN_MAX_LINKS] =
    [const { AtomicU64::new(0) }; MULTICONN_MAX_LINKS];
static MULTICONN_LINK_DISCARDED_FRAMES_TOTAL: [AtomicU64; MULTICONN_MAX_LINKS] =
    [const { AtomicU64::new(0) }; MULTICONN_MAX_LINKS];
static MULTICONN_LINK_RECONNECTS_TOTAL: [AtomicU64; MULTICONN_MAX_LINKS] =
    [const { AtomicU64::new(0) }; MULTICONN_MAX_LINKS];
static MULTICONN_LINK_RESET_ABANDONED_TOTAL: AtomicU64 = AtomicU64::new(0);
static MULTICONN_LINK_RESET_REMOVED_LOADS_TOTAL: AtomicU64 = AtomicU64::new(0);
static MULTICONN_LINK_RESET_RETIRED_KICKED_TOTAL: AtomicU64 = AtomicU64::new(0);
static MULTICONN_LINK_RESET_SWEPT_LOAD_REPLIES_TOTAL: AtomicU64 = AtomicU64::new(0);
static MULTICONN_LINK_RESET_REMOVED_OPENS_TOTAL: AtomicU64 = AtomicU64::new(0);
static MULTICONN_LINK_RESET_KICKED_OPENS_TOTAL: AtomicU64 = AtomicU64::new(0);
static MULTICONN_EMPTY_KEY_ROUTED_TOTAL: AtomicU64 = AtomicU64::new(0);
static MULTICONN_LOAD_REQUEUED_BUSY_TOTAL: AtomicU64 = AtomicU64::new(0);
static DB_ENQUEUED_TOTAL: AtomicU64 = AtomicU64::new(0);
static DB_WRITTEN_TOTAL: AtomicU64 = AtomicU64::new(0);
static DB_SEND_ERR_ROLLBACKS: AtomicU64 = AtomicU64::new(0);
static DB_LINK_WRITE_FAIL_FRAMES: AtomicU64 = AtomicU64::new(0);
static DB_LINK_DISCARDED_FRAMES: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_ENTERED_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_RELEASED_REPLY_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_RELEASED_SEND_FAIL_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_RELEASED_GIVE_UP_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_RELEASED_QUEUE_DROP_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_RELEASED_ABANDON_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_RELEASED_LINK_RESET_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_RELEASED_TIMEOUT_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_INFLIGHT_CURRENT: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_WAITING_CURRENT: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_SAVE_COALESCED_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_SAVE_SUPERSEDED_TOTAL: AtomicU64 = AtomicU64::new(0);
static CHR_GATE_WAIT_DISCARDED_ON_LINK_RESET_TOTAL: AtomicU64 = AtomicU64::new(0);

fn sat_dec(a: &AtomicU64, n: u64) {
    let _ = a.try_update(Relaxed, Relaxed, |v| Some(v.saturating_sub(n)));
}

/// 阶段 4 on 配置的 link 数（0 = off/N=1）。启动装配时设置。
pub fn set_multiconn_links_configured(n: u64) {
    MULTICONN_LINKS_CONFIGURED.store(n, Relaxed);
}
#[must_use]
pub fn multiconn_links_configured() -> u64 {
    MULTICONN_LINKS_CONFIGURED.load(Relaxed)
}
#[must_use]
pub fn multiconn_on() -> bool {
    multiconn_links_configured() >= 2
}
pub fn record_multiconn_link_connected(up: bool) {
    if up {
        MULTICONN_LINKS_CONNECTED_CURRENT.fetch_add(1, Relaxed);
    } else {
        sat_dec(&MULTICONN_LINKS_CONNECTED_CURRENT, 1);
    }
}

/// 一帧入队（先于 send）：N=1/off 与 `record_db_enqueued` 同值；on N>=2 另更新 per-link pending。
/// global 与 per-link 在同一临界区更新（卡 `openmir2-db-pending-counter-atomicity`）。
pub fn record_db_enqueued_for_link(link: usize, on: bool, now_ms: i64) {
    {
        let mut st = db_pending_lock();
        if st.total == 0 {
            st.oldest_ms = now_ms;
        }
        st.total = st.total.wrapping_add(1);
        if on && link < MULTICONN_MAX_LINKS {
            st.links[link] = st.links[link].wrapping_add(1);
        }
        DB_WRITE_PENDING.store(st.total, Relaxed);
    }
    DB_ENQUEUED_TOTAL.fetch_add(1, Relaxed);
}

/// 一帧写出（或 send Err 回滚）：rollback=true 计 send_err_rollbacks，否则计 written。
/// global 与 per-link 在同一临界区更新（卡 `openmir2-db-pending-counter-atomicity`）。
pub fn record_db_written_for_link(link: usize, on: bool, rollback: bool) {
    {
        let mut st = db_pending_lock();
        if on && link < MULTICONN_MAX_LINKS {
            db_pending_decrement_link_locked(&mut st, link, 1);
        } else {
            db_pending_decrement_locked(&mut st);
        }
        DB_WRITE_PENDING.store(st.total, Relaxed);
    }
    if rollback {
        DB_SEND_ERR_ROLLBACKS.fetch_add(1, Relaxed);
    } else {
        DB_WRITTEN_TOTAL.fetch_add(1, Relaxed);
    }
}

/// 单 link 写失败帧：回冲该 link/全局 pending，计 write_fail 与 per-link write_errors。
/// global 与 per-link 在同一临界区更新（卡 `openmir2-db-pending-counter-atomicity`）。
pub fn record_db_link_write_fail(link: usize) {
    {
        let mut st = db_pending_lock();
        if link < MULTICONN_MAX_LINKS {
            db_pending_decrement_link_locked(&mut st, link, 1);
        } else {
            db_pending_decrement_locked(&mut st);
        }
        DB_WRITE_PENDING.store(st.total, Relaxed);
    }
    DB_LINK_WRITE_FAIL_FRAMES.fetch_add(1, Relaxed);
    if link < MULTICONN_MAX_LINKS {
        MULTICONN_LINK_WRITE_ERRORS_TOTAL[link].fetch_add(1, Relaxed);
    } else {
        MULTICONN_LINK_WRITE_ERRORS_TOTAL[0].fetch_add(1, Relaxed);
    }
}

/// writer 排空通道丢弃 n 帧：逐帧回冲 pending（不写 DB），计 per-link/全局 discard。
/// global 与 per-link 在同一临界区更新（卡 `openmir2-db-pending-counter-atomicity`）。
pub fn record_db_link_discard(link: usize, n: u64) {
    if n == 0 {
        return;
    }
    let idx = if link < MULTICONN_MAX_LINKS { link } else { 0 };
    {
        let mut st = db_pending_lock();
        db_pending_decrement_link_locked(&mut st, idx, n);
        DB_WRITE_PENDING.store(st.total, Relaxed);
    }
    DB_LINK_DISCARDED_FRAMES.fetch_add(n, Relaxed);
    MULTICONN_LINK_DISCARDED_FRAMES_TOTAL[idx].fetch_add(n, Relaxed);
}

/// on N>=2 每 link 重连成功 +1（同时保留全局 db_link_reconnect）并返回可追加 link 字段的日志前缀行。
#[must_use]
pub fn record_db_link_reconnect_for_link(link: usize) -> Option<String> {
    let idx = if link < MULTICONN_MAX_LINKS { link } else { 0 };
    MULTICONN_LINK_RECONNECTS_TOTAL[idx].fetch_add(1, Relaxed);
    record_db_link_reconnect()
}

pub fn record_multiconn_link_reset_abandoned(n: u64) {
    MULTICONN_LINK_RESET_ABANDONED_TOTAL.fetch_add(n, Relaxed);
}
pub fn record_multiconn_link_reset_removed_loads(n: u64) {
    MULTICONN_LINK_RESET_REMOVED_LOADS_TOTAL.fetch_add(n, Relaxed);
}
pub fn record_multiconn_link_reset_retired_kicked(n: u64) {
    MULTICONN_LINK_RESET_RETIRED_KICKED_TOTAL.fetch_add(n, Relaxed);
}
pub fn record_multiconn_link_reset_swept_load_reply() {
    MULTICONN_LINK_RESET_SWEPT_LOAD_REPLIES_TOTAL.fetch_add(1, Relaxed);
}
pub fn record_multiconn_link_reset_removed_opens(n: u64) {
    MULTICONN_LINK_RESET_REMOVED_OPENS_TOTAL.fetch_add(n, Relaxed);
}
pub fn record_multiconn_link_reset_kicked_opens(n: u64) {
    MULTICONN_LINK_RESET_KICKED_OPENS_TOTAL.fetch_add(n, Relaxed);
}
pub fn record_multiconn_empty_key_routed() {
    MULTICONN_EMPTY_KEY_ROUTED_TOTAL.fetch_add(1, Relaxed);
}
pub fn record_multiconn_load_requeued_busy() {
    MULTICONN_LOAD_REQUEUED_BUSY_TOTAL.fetch_add(1, Relaxed);
}

pub fn record_chr_gate_entered() {
    CHR_GATE_ENTERED_TOTAL.fetch_add(1, Relaxed);
}
/// `cause` 取值：Reply/SendFail/GiveUp/QueueDrop/Abandon/LinkReset/Timeout。
pub fn record_chr_gate_released(cause: crate::chr_order::GateRelease) {
    use crate::chr_order::GateRelease as G;
    match cause {
        G::Reply => CHR_GATE_RELEASED_REPLY_TOTAL.fetch_add(1, Relaxed),
        G::SendFail => CHR_GATE_RELEASED_SEND_FAIL_TOTAL.fetch_add(1, Relaxed),
        G::GiveUp => CHR_GATE_RELEASED_GIVE_UP_TOTAL.fetch_add(1, Relaxed),
        G::QueueDrop => CHR_GATE_RELEASED_QUEUE_DROP_TOTAL.fetch_add(1, Relaxed),
        G::Abandon => CHR_GATE_RELEASED_ABANDON_TOTAL.fetch_add(1, Relaxed),
        G::LinkReset => CHR_GATE_RELEASED_LINK_RESET_TOTAL.fetch_add(1, Relaxed),
        G::ShutdownTimeout | G::StaleTimeout => {
            CHR_GATE_RELEASED_TIMEOUT_TOTAL.fetch_add(1, Relaxed)
        }
    };
}
pub fn set_chr_gate_inflight_current(n: u64) {
    CHR_GATE_INFLIGHT_CURRENT.store(n, Relaxed);
}
pub fn set_chr_gate_waiting_current(n: u64) {
    CHR_GATE_WAITING_CURRENT.store(n, Relaxed);
}
pub fn record_chr_gate_save_coalesced() {
    CHR_GATE_SAVE_COALESCED_TOTAL.fetch_add(1, Relaxed);
}
pub fn record_chr_gate_save_superseded() {
    CHR_GATE_SAVE_SUPERSEDED_TOTAL.fetch_add(1, Relaxed);
}
pub fn record_chr_gate_wait_discarded_on_link_reset() {
    CHR_GATE_WAIT_DISCARDED_ON_LINK_RESET_TOTAL.fetch_add(1, Relaxed);
}

// 只读诊断/守恒断言（测试/窗口）。
#[cfg(test)]
#[allow(dead_code)]
#[must_use]
pub fn db_conservation_totals() -> (u64, u64, u64, u64, u64, u64) {
    (
        DB_ENQUEUED_TOTAL.load(Relaxed),
        DB_WRITTEN_TOTAL.load(Relaxed),
        DB_SEND_ERR_ROLLBACKS.load(Relaxed),
        DB_LINK_WRITE_FAIL_FRAMES.load(Relaxed),
        DB_LINK_DISCARDED_FRAMES.load(Relaxed),
        db_write_pending(),
    )
}
#[cfg(test)]
#[allow(dead_code)]
#[must_use]
pub fn multiconn_link_pending(link: usize) -> u64 {
    db_pending_snapshot().links.get(link).copied().unwrap_or(0)
}
#[cfg(test)]
#[allow(dead_code)]
#[must_use]
pub fn chr_gate_entered_total() -> u64 {
    CHR_GATE_ENTERED_TOTAL.load(Relaxed)
}
#[cfg(test)]
#[allow(dead_code)]
#[must_use]
pub fn chr_gate_released_totals() -> [u64; 7] {
    [
        CHR_GATE_RELEASED_REPLY_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_SEND_FAIL_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_GIVE_UP_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_QUEUE_DROP_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_ABANDON_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_LINK_RESET_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_TIMEOUT_TOTAL.load(Relaxed),
    ]
}
#[cfg(test)]
#[allow(dead_code)]
#[must_use]
pub fn chr_gate_inflight_current() -> u64 {
    CHR_GATE_INFLIGHT_CURRENT.load(Relaxed)
}
#[cfg(test)]
#[allow(dead_code)]
#[must_use]
pub fn chr_gate_waiting_current() -> u64 {
    CHR_GATE_WAITING_CURRENT.load(Relaxed)
}

/// 阶段 4 固定 schema 片段（仅在 on N>=2 且 configured>0 时追加到 ENTRY_TELEMETRY）。
fn multiconn_schema_fragment(pending: &PendingSnapshot) -> String {
    let configured = multiconn_links_configured();
    let mut out = format!(
        " multiconn_links_configured={configured} multiconn_links_connected_current={}",
        MULTICONN_LINKS_CONNECTED_CURRENT.load(Relaxed)
    );
    for arr in [
        &MULTICONN_LINK_WRITE_ERRORS_TOTAL,
        &MULTICONN_LINK_DISCARDED_FRAMES_TOTAL,
        &MULTICONN_LINK_RECONNECTS_TOTAL,
    ] {
        let names = if std::ptr::eq(arr, &MULTICONN_LINK_WRITE_ERRORS_TOTAL) {
            "multiconn_link_write_errors_total"
        } else if std::ptr::eq(arr, &MULTICONN_LINK_DISCARDED_FRAMES_TOTAL) {
            "multiconn_link_discarded_frames_total"
        } else {
            "multiconn_link_reconnects_total"
        };
        for (i, a) in arr.iter().enumerate() {
            out.push_str(&format!(" {names}_{i}={}", a.load(Relaxed)));
        }
    }
    out.push_str(&format!(
        " multiconn_link_reset_abandoned_total={} multiconn_link_reset_removed_loads_total={} multiconn_link_reset_retired_kicked_total={} multiconn_link_reset_swept_load_replies_total={} multiconn_link_reset_removed_opens_total={} multiconn_link_reset_kicked_opens_total={} multiconn_empty_key_routed_total={} multiconn_load_requeued_busy_total={}",
        MULTICONN_LINK_RESET_ABANDONED_TOTAL.load(Relaxed),
        MULTICONN_LINK_RESET_REMOVED_LOADS_TOTAL.load(Relaxed),
        MULTICONN_LINK_RESET_RETIRED_KICKED_TOTAL.load(Relaxed),
        MULTICONN_LINK_RESET_SWEPT_LOAD_REPLIES_TOTAL.load(Relaxed),
        MULTICONN_LINK_RESET_REMOVED_OPENS_TOTAL.load(Relaxed),
        MULTICONN_LINK_RESET_KICKED_OPENS_TOTAL.load(Relaxed),
        MULTICONN_EMPTY_KEY_ROUTED_TOTAL.load(Relaxed),
        MULTICONN_LOAD_REQUEUED_BUSY_TOTAL.load(Relaxed)
    ));
    for (i, v) in pending.links.iter().enumerate() {
        out.push_str(&format!(" db_pending_link_{i}={v}"));
    }
    out.push_str(&format!(
        " chr_gate_entered_total={} chr_gate_released_reply_total={} chr_gate_released_send_fail_total={} chr_gate_released_give_up_total={} chr_gate_released_queue_drop_total={} chr_gate_released_abandon_total={} chr_gate_released_link_reset_total={} chr_gate_released_timeout_total={} chr_gate_inflight_current={} chr_gate_waiting_current={} chr_gate_save_coalesced_total={} chr_gate_save_superseded_total={} chr_gate_wait_discarded_on_link_reset_total={}",
        CHR_GATE_ENTERED_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_REPLY_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_SEND_FAIL_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_GIVE_UP_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_QUEUE_DROP_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_ABANDON_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_LINK_RESET_TOTAL.load(Relaxed),
        CHR_GATE_RELEASED_TIMEOUT_TOTAL.load(Relaxed),
        CHR_GATE_INFLIGHT_CURRENT.load(Relaxed),
        CHR_GATE_WAITING_CURRENT.load(Relaxed),
        CHR_GATE_SAVE_COALESCED_TOTAL.load(Relaxed),
        CHR_GATE_SAVE_SUPERSEDED_TOTAL.load(Relaxed),
        CHR_GATE_WAIT_DISCARDED_ON_LINK_RESET_TOTAL.load(Relaxed)
    ));
    out
}

/// `[DBMULTI]` 周期快照行（仅 `MIR2_DB_MULTI_STATS=1` 且 on N>=2 使用；字段同 ENTRY_TELEMETRY schema）。
#[must_use]
pub fn multiconn_stats_line(scope: &str) -> String {
    let pending = db_pending_snapshot();
    format!(
        "[DBMULTI] scope={scope}{}",
        multiconn_schema_fragment(&pending)
    )
}

static MULTI_STATS_ON: OnceLock<bool> = OnceLock::new();
static MULTI_STATS_LAST_MS: AtomicI64 = AtomicI64::new(0);

/// 可选周期快照 env：只有字面 `"1"` 开启（默认关零输出）。
#[must_use]
pub fn multiconn_stats_enabled() -> bool {
    *MULTI_STATS_ON
        .get_or_init(|| std::env::var_os("MIR2_DB_MULTI_STATS").is_some_and(|v| v == "1"))
}

/// 每 5s 至多返回一条 `[DBMULTI]` 行（仅 env 开且 multiconn on）；off/未设 ⇒ None。
#[must_use]
pub fn multiconn_periodic_line(now_ms: i64) -> Option<String> {
    if !multiconn_stats_enabled() || !multiconn_on() {
        return None;
    }
    let last = MULTI_STATS_LAST_MS.load(Relaxed);
    if last != 0 && now_ms.saturating_sub(last) < 5_000 {
        return None;
    }
    MULTI_STATS_LAST_MS.store(now_ms, Relaxed);
    Some(multiconn_stats_line("periodic"))
}

/// 收半边**最后一次读到字节**的时刻（进程时钟 ms；0 = 从未读到）。
/// `db_read_age_ms = now − 本值`：停写时若它持续变大，说明 svr 的读任务**没在跑**
/// （被饿死/已退出）——这是「DBSrv 卡在 send」的另一半证据（对端不读 ⇒ 发送缓冲满）。
static DB_LAST_READ_MS: AtomicI64 = AtomicI64::new(0);

/// 收半边读到 n>0 字节（drain 任务里调用）。只记时刻，不改分帧行为。
pub fn record_db_read(now_ms: i64) {
    DB_LAST_READ_MS.store(now_ms, Relaxed);
}

/// T-346：per-link reader 的读时刻记录（复用同一 DB_LAST_READ_MS；off 静态牙钉 off 唯一调用点）。
pub fn record_db_read_for_link(link: usize, now_ms: i64) {
    let _ = link;
    record_db_read(now_ms);
}

/// 距上次读到字节的年龄（ms）；从未读到 ⇒ 0（不伪造"很久没读"）。
#[must_use]
pub fn db_read_age_ms(now_ms: i64) -> i64 {
    db_read_age_from(DB_LAST_READ_MS.load(Relaxed), now_ms)
}

/// 纯函数：由最后读时刻算年龄（0 哨兵 ⇒ 0）；拆出便于在全局并发写入下确定性测试。
fn db_read_age_from(last_ms: i64, now_ms: i64) -> i64 {
    if last_ms == 0 {
        0
    } else {
        now_ms.saturating_sub(last_ms)
    }
}

/// 当前排队未写出的帧数（与 per-link 同一一致快照）。
#[allow(dead_code)]
#[must_use]
pub fn db_write_pending() -> u64 {
    db_pending_snapshot().total
}

fn db_flush_age_from(oldest_ms: i64, now_ms: i64) -> i64 {
    if oldest_ms == 0 {
        0
    } else {
        now_ms.saturating_sub(oldest_ms)
    }
}

/// 队首未写出帧的年龄（ms）；队列空 ⇒ 0。
#[allow(dead_code)]
#[must_use]
pub fn db_flush_age_ms(now_ms: i64) -> i64 {
    db_flush_age_from(db_pending_snapshot().oldest_ms, now_ms)
}

/// **收到 logon 但没发出取档请求**的四条分支（卡 `openmir2-entry-gap-buckets`）：
/// `logon_no_request_disconnected`（DB 链路未连）/ `_send_fail`（req_tx.send 失败）/
/// `_zero_session`（`SessionID == 0` 被读档循环跳过）/ `_requeue`（角色数据保存中 ⇒ 重排队）。
pub static LOGON_NO_REQUEST_DISCONNECTED: AtomicU64 = AtomicU64::new(0);
/// 见 [`LOGON_NO_REQUEST_DISCONNECTED`]：`req_tx.send` 失败。
pub static LOGON_NO_REQUEST_SEND_FAIL: AtomicU64 = AtomicU64::new(0);
/// 见 [`LOGON_NO_REQUEST_DISCONNECTED`]：`SessionID == 0` 跳过。
pub static LOGON_NO_REQUEST_ZERO_SESSION: AtomicU64 = AtomicU64::new(0);
/// 见 [`LOGON_NO_REQUEST_DISCONNECTED`]：保存中重排队。
pub static LOGON_NO_REQUEST_REQUEUE: AtomicU64 = AtomicU64::new(0);
/// **logon 处理函数入口**（`GateEvent::LoadDbRequest` 臂首行）：恒等式
/// `logon_handler_enter == loaddb_request_sent + Σ(logon_no_request_*)`（**无重排队时**成立；
/// `RequeueSaving` 会把同一次 logon 再处理一遍，此时按「每遍处理」计）。
pub static LOGON_HANDLER_ENTER: AtomicU64 = AtomicU64::new(0);
/// 「收到 logon 但没发请求」分支⑤：`db` 装配缺失（`drain_read_storage(|_| None)` 直接踢）。
pub static LOGON_NO_REQUEST_NO_DB_LINK: AtomicU64 = AtomicU64::new(0);
/// 取档循环里**被取走但 ident 不是 `DBR_LOADHUMANRCD`** 的应答数（原静默丢弃）。
pub static REPLY_IDENT_OTHER: AtomicU64 = AtomicU64::new(0);
/// `feed` 时同一 query_id **重复到达**（表按 qid 覆盖 ⇒ 多出的应答消失）的次数。
pub static REPLY_DUPLICATE_QID: AtomicU64 = AtomicU64::new(0);
/// T-342：被放弃 qid 的**迟到**取档应答（命中 abandoned tombstone，未入表）次数。
pub static REPLY_DROPPED_ABANDONED_LATE: AtomicU64 = AtomicU64::new(0);
/// T-342：放弃时扫表**扫出**的已到取档应答（feed 先到、mark 后到）次数；计入 LOAD 守恒。
pub static REPLY_DROPPED_ABANDONED_SWEPT: AtomicU64 = AtomicU64::new(0);
/// T-342：命中 abandoned tombstone 的**非取档**应答（存档等）丢弃次数。
pub static REPLY_DROPPED_ABANDONED_OTHER: AtomicU64 = AtomicU64::new(0);
/// T-342：不在 expected 也不在 abandoned 的取档应答（unknown/evicted/从未派发）丢弃次数。
pub static REPLY_DROPPED_UNKNOWN: AtomicU64 = AtomicU64::new(0);
/// T-342：同上但为**非取档**应答的丢弃次数。
pub static REPLY_DROPPED_UNKNOWN_OTHER: AtomicU64 = AtomicU64::new(0);
/// T-342：abandoned tombstone FIFO 满（cap 4096）淘汰最旧 qid 的次数。
pub static ABANDONED_QID_EVICTED: AtomicU64 = AtomicU64::new(0);
/// T-342：同 qid 重复到达覆盖旧表项（被覆盖掉的那条）次数；与 `reply_stored` 分开。
pub static REPLY_DUP_OVERWRITTEN: AtomicU64 = AtomicU64::new(0);

/// **logon 侧出口恒等式的两条边**（卡 `openmir2-entry-gap-buckets` 第三轮）：
/// `logon_handler_exit_total` 在每个「离开 logon 处理链」的出口 +1（成功发出请求也计入），
/// 断言 `logon_handler_enter == logon_handler_exit_total`；不闭合就说明还有没被计数的出口。
pub static LOGON_HANDLER_EXIT_TOTAL: AtomicU64 = AtomicU64::new(0);
/// logon 出口理由里**未标注**的次数（RAII 守卫 `Uncounted`；>0 即有一条路径没标）。
pub static LOGON_EXIT_UNCOUNTED: AtomicU64 = AtomicU64::new(0);
/// 排水后**仍滞留在读档缓冲**里的 logon 条数（历史最大值；用来给「没有出口」的缺口归位）。
pub static LOGON_PENDING_LISTS_MAX: AtomicU64 = AtomicU64::new(0);
/// 应答**存进表**的次数（只数取档应答）：`reply_seen == reply_stored` 应恒成立。
pub static REPLY_STORED: AtomicU64 = AtomicU64::new(0);
/// 终值行一次性开关（`final_line_once` 用；测试可复位）。
static FINAL_LINE_TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 关服时**残留并被记账丢弃**的应答条数（卡 `openmir2-entry-gap-buckets`）：排水窗口后仍在表里的，
/// 不再"消失"而是记在这里。判据：`reply_in_flight == reply_dropped_at_shutdown`（恒等，不是 0）。
pub static REPLY_DROPPED_AT_SHUTDOWN: AtomicU64 = AtomicU64::new(0);
/// `logon_in_flight` 的历史峰值（在**排水结束处**采样；守卫活着 = 该条目正在被处理）。
pub static LOGON_IN_FLIGHT_MAX: AtomicU64 = AtomicU64::new(0);
/// 断线抢占：`FrontEngine::delete_human` 把**尚未排水**的 logon 从 load/temp 两个缓冲里摘掉的条数。
pub static LOGON_EXIT_DISCONNECT_DROP: AtomicU64 = AtomicU64::new(0);
/// **应答表移除**计数（只数 `DBR_LOADHUMANRCD`）：`DbReplies::take` 取走条目时 +1。
pub static REPLY_CONSUMED: AtomicU64 = AtomicU64::new(0);
/// **匹配到等待者**：取档循环里 `take(qid)` 命中后、进入 ident 判断之前 +1。
pub static REPLY_MATCHED: AtomicU64 = AtomicU64::new(0);

/// 6000 面应答**签名/长度校验不过**的帧数（`ReplyVerdict` 非 Accept 且非 TooShort）。
pub static REPLY_VERIFY_FAIL: AtomicU64 = AtomicU64::new(0);
/// 应答表读数 ①：**排水后残留峰值**（取**历史最大值**）。语义是「**真滞留**」——
/// 本轮 `take` 扫过一遍后仍没人取（qid 对不上 / 会话已摘），也就是「fed 了但没进 attempt」。
///
/// **口径（旧语义，历史可比）**：2026-11-17 那轮 649 的报告里 `reply_pending_max=0` 就是本字段，
/// 按「排水后残留」读；修复前后的窗口读数可以直接横向对比。
///
/// 与 [`REPLY_TABLE_MAX`]（顶部=到达积压）**不是一个量**，两者都要：
/// 排水后的这个数才是诊断「649 条躺在表里没人取」的判据；只说「表里有多少」会把本轮
/// 本来就会被取走的新到达也算成滞留（2000 档每轮到达几十~上百条，那个数会常态很大）。
pub static REPLY_PENDING_MAX: AtomicU64 = AtomicU64::new(0);
/// 应答表读数 ②：**每轮开头表内条数峰值**（取**历史最大值**）。语义是「**到达积压**」——
/// 本轮开头表里有多少条待处理（含本轮排水就会取走的新到达），度量的是消费端活性，
/// **不度量滞留**。它放在 tick 循环顶部 ⇒ 即使事件排水被预算截断也**每轮必采**。
///
/// **口径（本轮新增）**：没有历史值可比，**不与旧窗口的 `reply_pending_max` 横比**——
/// 两者量的不是一件事（见上）。与 [`REPLY_PENDING_MAX`] 对读：顶部大而排水后小 = 到达多
/// 但都在被消费；两者都大 = 真的有滞留。只留一个读数就会像今晚一样被误读。
pub static REPLY_TABLE_MAX: AtomicU64 = AtomicU64::new(0);

/// **事件排水累计取走条数**（卡 `openmir2-tick-starvation`）：每轮 tick 从 `ev_rx` 取走一条 +1。
/// 与 [`DRAIN_BUDGET_HIT`] 对读：没有预算时它会在**同一次 tick 内**无限增长（tick 永不返回）。
pub static DRAIN_EVENTS_DRAINED: AtomicU64 = AtomicU64::new(0);
/// **事件排水因预算被截断的轮次数**（卡 `openmir2-tick-starvation`）：>0 = 本轮还有事件留在
/// 通道里、被延后到下一轮。它与 `world.clock_ms` 对读：截断而时钟仍前进 = 预算生效。
pub static DRAIN_BUDGET_HIT: AtomicU64 = AtomicU64::new(0);

/// 6000 面**断链重连**次数（成功建连但不是第一次；卡 `openmir2-db-link-request-drop`）。
/// 与 `loaddb_request_sent`/`loaddb_write_error` 对读：重连前写成功的请求可能随旧连接一起丢。
pub static DB_LINK_RECONNECT: AtomicU64 = AtomicU64::new(0);
/// 收到 `DBR_LOADHUMANRCD` 应答的次数——**在 `recog` 判断之前**（签名通过即计），
/// 用来区分「应答没回来」与「回来了却没进 attempt」（query 对不上的那 8 个）。
pub static LOADDB_REPLY_SEEN: AtomicU64 = AtomicU64::new(0);

/// **下发时目标槽已不存在**而丢弃的帧数（进程级；卡 `openmir2-missing-socket-warn-storm`）。
///
/// 每次落空 **+1**，**与是否已告警无关**——告警节流只压日志，不压计数。窗口 37（5000 档）
/// 这一个口子打了 2,303,294 条 WRN（占全部 WRN 99.7%，日志 238MB）：客户端 60s play 超时先于
/// 取档排队（尾部 p90 85s）⇒ 断开后世界仍保留会话每 tick 广播，每次落空逐条同步打一行。
/// 该字段进 [`summary_line`]（`ENTRY_TELEMETRY`），降噪后的落空量仍可对账。
pub static DOWNLINK_DEAD_SOCKET_TOTAL: AtomicU64 = AtomicU64::new(0);

/// **墓碑命中、在入队前就被放弃的帧批次**（进程级；卡 `openmir2-world-keeps-dead-session`）。
///
/// 与 [`DOWNLINK_DEAD_SOCKET_TOTAL`] **分开计**：后者是「帧一路排到最后一公里、到网关侧
/// 才发现槽已不存在」，本字段是「世界侧路由时就知道该 `(线号, socket)` 已死、根本没产生帧」。
/// 一个降一个升各自说明修复面的位置——混进同一个字段就分不开「帧没发」与「发了才发现没人收」。
///
/// 计数点在**生产者路由**（`route_to_gate`）：多数调用点一次路由 = 一帧；同一次路由后成批
/// 入队的调用点按**批**计（真实帧数由最后一公里的 `downlink_dead_socket_total` 对账）。
pub static DOWNLINK_SKIPPED_BY_TOMBSTONE_TOTAL: AtomicU64 = AtomicU64::new(0);

/// 已告警过的 `(网关线号, socket)`。键**必须带线号**：socket 号只在一条网关线内唯一
/// （不同网关线的同号 socket 是不同会话，各自都该有自己的首告警）。
static DEAD_SOCKET_WARNED: OnceLock<Mutex<HashSet<(u8, i32)>>> = OnceLock::new();

/// 两次「落空聚合行」之间的最小间隔（毫秒）：非首次落空**最多 1 行/秒**，取代逐帧 WRN。
const DEAD_SOCKET_AGG_INTERVAL_MS: i64 = 1_000;
/// 自上次聚合行以来被抑制（未逐条 WRN）的落空次数。
static DEAD_SOCKET_SUPPRESSED: AtomicU64 = AtomicU64::new(0);
/// 上次聚合行的时钟（`i64::MIN` = 从未打过 ⇒ 第一条被抑制的落空立即聚合成行）。
static DEAD_SOCKET_LAST_AGG_MS: AtomicI64 = AtomicI64::new(i64::MIN);

/// 每个样本类别最多打印几条（前 N 条原样字段；之后只计数）。
const SAMPLE_LIMIT: u64 = 5;

/// `recog != 1` 样本的打印序号计数器（与计数无关，只用于截断前 N 条）。
static SAMPLE_LOG_REPLY_OTHER: AtomicU64 = AtomicU64::new(0);

fn bump(counter: &AtomicU64) -> Option<String> {
    let n = counter.fetch_add(1, Relaxed) + 1;
    if PRINT_EVERY == 0 || !n.is_multiple_of(PRINT_EVERY) {
        return None;
    }
    Some(summary_line())
}

/// 网关侧登录事件 +1，并把**首个**事件时刻记进 `FIRST_ENTER_MS`（只写一次，不碰热路径的时钟）；
/// 该次触达整百 ⇒ 返回一行汇总（调用方负责 `glog!`）。
#[must_use]
pub fn record_logon(now_ms: i64) -> Option<String> {
    let _ = FIRST_ENTER_MS.compare_exchange(-1, now_ms, Relaxed, Relaxed);
    bump(&LOGON_FRAMES_SEEN)
}

/// 进世界尝试 +1；该次触达整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_attempt() -> Option<String> {
    bump(&ENTER_ATTEMPT)
}

/// 进世界成功 +1，并把本次时刻记进 `LAST_ENTER_MS`（**末次覆盖**：只留最后一条成功）；
/// 该次触达整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_ok(now_ms: i64) -> Option<String> {
    LAST_ENTER_MS.store(now_ms, Relaxed);
    bump(&ENTER_OK)
}

/// 取档请求已排队 +1；整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_loaddb_request_sent() -> Option<String> {
    bump(&LOADDB_REQUEST_SENT)
}

/// 写 6000 面失败 +1；整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_loaddb_write_error() -> Option<String> {
    bump(&LOADDB_WRITE_ERROR)
}

/// 断线抢占摘掉未排水 logon 的条数（**同时计入 exit_total**：被摘的条目也已离开处理链）。
pub fn record_logon_disconnect_drop(n: u64) {
    if n > 0 {
        LOGON_EXIT_DISCONNECT_DROP.fetch_add(n, Relaxed);
        LOGON_HANDLER_EXIT_TOTAL.fetch_add(n, Relaxed);
    }
}

/// 应答存进表 +1（「记到」≠「存进表」，分开计）。
pub fn record_reply_stored() {
    REPLY_STORED.fetch_add(1, Relaxed);
}

/// **在飞量**：`enter − exit_total`。>0 = 有守卫还活着（条目正在处理，或处理被卡住）；
/// **不等于丢失**。终值行应把它打到 0（关服后无处理在飞）。
#[must_use]
pub fn logon_in_flight() -> i64 {
    let enter = LOGON_HANDLER_ENTER.load(Relaxed);
    let exit = LOGON_HANDLER_EXIT_TOTAL.load(Relaxed);
    i64::try_from(enter).unwrap_or(i64::MAX) - i64::try_from(exit).unwrap_or(i64::MAX)
}

/// **应答在飞量**：`stored − consumed − dropped_abandoned_swept`（>0 = 表内仍在的活跃取档应答；
/// T-342 起扫表丢弃的条目不算在飞）。
#[must_use]
pub fn reply_in_flight() -> i64 {
    let stored = REPLY_STORED.load(Relaxed);
    let consumed = REPLY_CONSUMED.load(Relaxed);
    let swept = REPLY_DROPPED_ABANDONED_SWEPT.load(Relaxed);
    i64::try_from(stored).unwrap_or(i64::MAX)
        - i64::try_from(consumed).unwrap_or(i64::MAX)
        - i64::try_from(swept).unwrap_or(i64::MAX)
}

/// 在排水结束处采样 `logon_in_flight` 的峰值。
pub fn record_logon_in_flight_sample() {
    let v = logon_in_flight();
    if v <= 0 {
        return;
    }
    let v = u64::try_from(v).unwrap_or(0);
    let mut cur = LOGON_IN_FLIGHT_MAX.load(Relaxed);
    while v > cur {
        match LOGON_IN_FLIGHT_MAX.compare_exchange(cur, v, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
}

/// 关服排水窗口结束后仍残留的应答 ⇒ 记账（调用方传入当时的 `reply_in_flight`）。
pub fn record_reply_dropped_at_shutdown(n: u64) {
    REPLY_DROPPED_AT_SHUTDOWN.store(n, Relaxed);
}

/// 记录读档缓冲里的滞留条数（取历史最大值）。
pub fn record_logon_pending(n: u64) {
    let mut cur = LOGON_PENDING_LISTS_MAX.load(Relaxed);
    while n > cur {
        match LOGON_PENDING_LISTS_MAX.compare_exchange(cur, n, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
}

/// logon 出口理由（RAII 守卫用）。**未标注 = `Uncounted`**：它在读数里出现就说明有一条路径没标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogonExitReason {
    /// 没有在任何出口显式设置理由（**漏标注**的直接信号）。
    Uncounted,
    /// 成功发出取档请求。
    Success,
    /// `SessionID == 0` 被读档循环跳过。
    ZeroSession,
    /// 角色数据保存中 ⇒ 重排队。
    Requeue,
    /// 读档失败/未连接 ⇒ 踢出。
    Kicked,
    /// T-342 容量档：请求已进 admission FIFO、尚未 dispatch（无 qid、不发请求）。
    Admitted,
}

/// **RAII 出口守卫**（卡 `openmir2-entry-gap-buckets` 第四轮）：入口创建、出口 `set(reason)`，
/// `Drop` 统一 `exit_total += 1`（`Uncounted` 另计）。任何 `return`/`continue`/`?`/panic 展开都必然
/// 经过 `Drop` ⇒ `enter == exit_total` 结构上不可能漏；漏的只可能是**理由**，由 `Uncounted` 暴露。
pub struct LogonExitGuard {
    reason: LogonExitReason,
}

impl LogonExitGuard {
    #[must_use]
    pub fn new() -> Self {
        Self {
            reason: LogonExitReason::Uncounted,
        }
    }

    /// 离开作用域前标明出口理由。
    pub fn set(&mut self, reason: LogonExitReason) {
        self.reason = reason;
    }
}

impl Drop for LogonExitGuard {
    fn drop(&mut self) {
        LOGON_HANDLER_EXIT_TOTAL.fetch_add(1, Relaxed);
        if self.reason == LogonExitReason::Uncounted {
            LOGON_EXIT_UNCOUNTED.fetch_add(1, Relaxed);
        }
    }
}

/// 应答被从表里移除（只数取档应答）。
pub fn record_reply_consumed() {
    REPLY_CONSUMED.fetch_add(1, Relaxed);
}

/// 应答匹配到等待者。
pub fn record_reply_matched() {
    REPLY_MATCHED.fetch_add(1, Relaxed);
}

/// logon 处理函数入口 +1。
#[must_use]
pub fn record_logon_handler_enter() -> Option<String> {
    let out = bump(&LOGON_HANDLER_ENTER);
    // **峰值在增量处采样**（排水结束处采样会错过瞬时峰值：那时多半已排空）。
    let v = logon_in_flight();
    if v > 0 {
        if let Ok(v) = u64::try_from(v) {
            let mut cur = LOGON_IN_FLIGHT_MAX.load(Relaxed);
            while v > cur {
                match LOGON_IN_FLIGHT_MAX.compare_exchange(cur, v, Relaxed, Relaxed) {
                    Ok(_) => break,
                    Err(observed) => cur = observed,
                }
            }
        }
    }
    out
}

/// 「收到 logon 但没发请求」分支⑤：`db` 未装配。
#[must_use]
pub fn record_logon_no_db_link() -> Option<String> {
    bump(&LOGON_NO_REQUEST_NO_DB_LINK)
}

/// 取走但 ident 不是取档应答 +1。
#[must_use]
pub fn record_reply_ident_other() -> Option<String> {
    bump(&REPLY_IDENT_OTHER)
}

/// 同一 qid 的重复应答 +1。
#[must_use]
pub fn record_reply_duplicate_qid() -> Option<String> {
    bump(&REPLY_DUPLICATE_QID)
}

/// T-342：被放弃 qid 的迟到取档应答丢弃 +1。
pub fn record_reply_dropped_abandoned_late() {
    REPLY_DROPPED_ABANDONED_LATE.fetch_add(1, Relaxed);
}

/// T-342：放弃时扫表扫出的取档应答 +1（计入 LOAD 守恒）。
pub fn record_reply_dropped_abandoned_swept() {
    REPLY_DROPPED_ABANDONED_SWEPT.fetch_add(1, Relaxed);
}

/// T-342：命中 abandoned tombstone 的非取档应答丢弃 +1。
pub fn record_reply_dropped_abandoned_other() {
    REPLY_DROPPED_ABANDONED_OTHER.fetch_add(1, Relaxed);
}

/// T-342：unknown/evicted 取档应答丢弃 +1。
pub fn record_reply_dropped_unknown() {
    REPLY_DROPPED_UNKNOWN.fetch_add(1, Relaxed);
}

/// T-342：unknown/evicted 非取档应答丢弃 +1。
pub fn record_reply_dropped_unknown_other() {
    REPLY_DROPPED_UNKNOWN_OTHER.fetch_add(1, Relaxed);
}

/// T-342：abandoned tombstone 淘汰最旧 +1。
pub fn record_abandoned_qid_evicted() {
    ABANDONED_QID_EVICTED.fetch_add(1, Relaxed);
}

/// T-342：重复 qid 覆盖旧表项 +1。
pub fn record_reply_dup_overwritten() {
    REPLY_DUP_OVERWRITTEN.fetch_add(1, Relaxed);
}

/// 「收到 logon 但没发请求」的四条分支各记一次；整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_logon_no_request(bucket: LogonNoRequest) -> Option<String> {
    match bucket {
        LogonNoRequest::Disconnected => bump(&LOGON_NO_REQUEST_DISCONNECTED),
        LogonNoRequest::SendFail => bump(&LOGON_NO_REQUEST_SEND_FAIL),
        LogonNoRequest::ZeroSession => bump(&LOGON_NO_REQUEST_ZERO_SESSION),
        LogonNoRequest::Requeue => bump(&LOGON_NO_REQUEST_REQUEUE),
    }
}

/// [`record_logon_no_request`] 的分支枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogonNoRequest {
    /// DB 链路未连接（`drain_read_storage` 的闭包直接 None）。
    Disconnected,
    /// `req_tx.send` 失败（链路已断）。
    SendFail,
    /// `SessionID == 0`（读档循环跳过）。
    ZeroSession,
    /// 角色数据保存中 ⇒ 重排队。
    Requeue,
}

/// 应答签名/长度校验不过 +1；整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_reply_verify_fail() -> Option<String> {
    bump(&REPLY_VERIFY_FAIL)
}

/// 记录「**排水后残留峰值**」（取历史最大值；>0 时返回一行汇总供日志）。
///
/// 口径与 [`REPLY_PENDING_MAX`] 一致：调用点必须在**应答排水块结束处**（`w.save_outstanding`
/// 赋值行之后、用 `r.len()`），否则读数就不是「真滞留」。历史可比（649 那轮就是它）。
#[must_use]
pub fn record_reply_pending(pending: u64) -> Option<String> {
    let mut cur = REPLY_PENDING_MAX.load(Relaxed);
    while pending > cur {
        match REPLY_PENDING_MAX.compare_exchange(cur, pending, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
    if pending == 0 {
        None
    } else {
        Some(summary_line())
    }
}

/// 记录「停止排水」时刻（wall ms）。只在网关连接退出路径调用一次；后到者覆盖为同一关服时刻。
pub fn record_drain_stopped_ms(ms: i64) {
    DRAIN_STOPPED_MS.store(ms, Relaxed);
}

/// 记录「**每轮开头应答表内条数峰值**」（取历史最大值；>0 时返回一行汇总供日志）。
///
/// 口径与 [`REPLY_TABLE_MAX`] 一致：调用点必须在 **tick 循环顶部**（每轮必采）；它度量的是
/// 到达积压/消费端活性，**不是**滞留。本轮新增、无历史值可比（不与旧窗口横比）。
#[must_use]
pub fn record_reply_table(len: u64) -> Option<String> {
    let mut cur = REPLY_TABLE_MAX.load(Relaxed);
    while len > cur {
        match REPLY_TABLE_MAX.compare_exchange(cur, len, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
    if len == 0 {
        None
    } else {
        Some(summary_line())
    }
}

/// 事件排水从通道取走一条 +1（调用点唯一：sim 侧带预算排水器的取事件处）。
/// 无打印：它每 tick 都要动，汇总行里给累计值即可。
pub fn record_drain_event_drained() {
    DRAIN_EVENTS_DRAINED.fetch_add(1, Relaxed);
}

/// 本轮事件排水**因条数/墙钟预算被截断** +1；整百 ⇒ 返回一行汇总（调用方按 WRN 打）。
///
/// 用 [`bump`] 的节流：预算被触达可能是常态（高负载档每轮都触达），逐轮打会刷屏。
#[must_use]
pub fn record_drain_budget_hit() -> Option<String> {
    bump(&DRAIN_BUDGET_HIT)
}

/// 6000 面重连 +1；整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_db_link_reconnect() -> Option<String> {
    bump(&DB_LINK_RECONNECT)
}

/// 收到 `DBR_LOADHUMANRCD` 应答（recog 判断之前）+1；整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_loaddb_reply_seen() -> Option<String> {
    bump(&LOADDB_REPLY_SEEN)
}

fn dead_socket_warned() -> &'static Mutex<HashSet<(u8, i32)>> {
    DEAD_SOCKET_WARNED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// 记一次「下发时槽不存在」并判定**该不该打 WRN**（卡 `openmir2-missing-socket-warn-storm`）。
///
/// - 计数 [`DOWNLINK_DEAD_SOCKET_TOTAL`] **总是 +1**（节流只压日志，不压计数）；
/// - 返回 `true` = 该 `(网关线号, socket)` **首次**落空 ⇒ 调用方打**一条** WRN；
///   同一键此后恒 `false`（不再逐条 WRN，后续量走 [`aggregate_downlink_dead_socket`] 的
///   按秒聚合行 + 汇总行里的累计字段）。
#[must_use]
pub fn record_downlink_dead_socket(gate_line: u8, socket: i32) -> bool {
    DOWNLINK_DEAD_SOCKET_TOTAL.fetch_add(1, Relaxed);
    let mut warned = dead_socket_warned()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    warned.insert((gate_line, socket))
}

/// 墓碑命中一次（入队前丢弃）：+1 并返回累计值。与 [`DOWNLINK_DEAD_SOCKET_TOTAL`] 分开。
#[must_use]
pub fn record_downlink_skipped_by_tombstone() -> u64 {
    DOWNLINK_SKIPPED_BY_TOMBSTONE_TOTAL.fetch_add(1, Relaxed) + 1
}

/// 读「墓碑跳过」累计值（测试/窗口对账用；生产日志走 [`summary_line`]）。
#[cfg_attr(not(test), allow(dead_code))]
#[must_use]
pub fn downlink_skipped_by_tombstone_total() -> u64 {
    DOWNLINK_SKIPPED_BY_TOMBSTONE_TOTAL.load(Relaxed)
}

/// 非首次落空的**按秒聚合**：`Some(行)` = 距上次聚合 ≥ [`DEAD_SOCKET_AGG_INTERVAL_MS`]，
/// 行内带这段时间被抑制（未逐条 WRN）的条数与进程累计值。
///
/// **前缀必须是 `DOWNLINK_DEAD_SOCKET_AGG`，不得以 `ENTRY_TELEMETRY` 开头**：本项目口径是
/// 「日志里**最后一条** `ENTRY_TELEMETRY` 行 = 终值」，舰队归档/停止脚本与窗口复核都按
/// `Select-String 'ENTRY_TELEMETRY' | Select-Object -Last 1` 取它；风暴恰在窗口末段，若聚合行
/// 复用该前缀，最后一条终值会被只有两个字段的聚合行顶掉、所有计数丢失
/// （卡 `openmir2-missing-socket-warn-storm` P1 返工）。
///
/// 逐帧只做一次原子加、一次读：不到 1s 不分配、不打印 ⇒ 高负载下这个口子最多 1 行/秒。
pub fn aggregate_downlink_dead_socket(now_ms: i64) -> Option<String> {
    DEAD_SOCKET_SUPPRESSED.fetch_add(1, Relaxed);
    let last = DEAD_SOCKET_LAST_AGG_MS.load(Relaxed);
    if now_ms.saturating_sub(last) < DEAD_SOCKET_AGG_INTERVAL_MS {
        return None;
    }
    // 只有抢到窗口的那一次打印（并发调用不会各打一行）。
    if DEAD_SOCKET_LAST_AGG_MS
        .compare_exchange(last, now_ms, Relaxed, Relaxed)
        .is_err()
    {
        return None;
    }
    let suppressed = DEAD_SOCKET_SUPPRESSED.swap(0, Relaxed);
    Some(format!(
        "DOWNLINK_DEAD_SOCKET_AGG svc=game-svr suppressed={suppressed} total={}",
        DOWNLINK_DEAD_SOCKET_TOTAL.load(Relaxed)
    ))
}

/// `recog != 1` 的取档应答 +1；整百 ⇒ 返回一行汇总。
#[must_use]
pub fn record_load_reply_other() -> Option<String> {
    bump(&LOAD_REPLY_OTHER)
}

/// 该 `recog != 1` 应答是否该打样本行（前 [`SAMPLE_LIMIT`] 条为真，其余为假）。
#[must_use]
pub fn sample_load_reply_other() -> bool {
    SAMPLE_LOG_REPLY_OTHER.fetch_add(1, Relaxed) < SAMPLE_LIMIT
}

/// **终值行只打一次**（信号处理路径与关服分支共用）：首次返回 `Some`，其后恒 `None`。
/// 判据「关服后日志里有且仅有一条终值行」就靠它——重复调用不会多打，漏调用则由日志缺失暴露。
#[must_use]
pub fn final_line_once() -> Option<String> {
    if FINAL_LINE_TAKEN.swap(true, Relaxed) {
        return None;
    }
    // **唯一记账出口**（卡 `openmir2-entry-gap-buckets`）：所有退出路径（正常/超时/信号/管道）都经过这里。
    // 语义：`reply_dropped_at_shutdown` = **关服时仍未被消费的残留**的定义值，**不是"被处理过"**。
    let inflight = reply_in_flight();
    if inflight > 0 {
        if let Ok(n) = u64::try_from(inflight) {
            record_reply_dropped_at_shutdown(n);
            crate::glog!(
                "WRN",
                "{} replies unconsumed at shutdown (reply_in_flight={})",
                n,
                inflight
            );
        }
    }
    Some(summary_line())
}

/// 测试专用：复位终值行的一次性开关（生产路径不调用）。
#[cfg(test)]
pub(crate) fn reset_final_line_once_for_tests() {
    FINAL_LINE_TAKEN.store(false, Relaxed);
}

// ===========================================================================
// 会话拆除归因（卡 `openmir2-session-close-attribution`）
// ===========================================================================
//
// 与 gate 侧同名同取值（`game-gate/src/close_attr.rs`）：`client_fin / server_kick /
// tombstone / timeout / error(errno) / unknown`。game-svr 能观测到的子集与 gate 不同：
//
// - `GateEvent::Closed`：gate 已把该会话关了（原因只有 gate 知道）⇒ **非墓碑时落 `unknown`**
//   （绝不默认塞进 `client_fin`）；已被墓碑化（下行槽早已不存在）⇒ `tombstone`；
// - `UnregisterGate`：整条线注销时清掉的墓碑 = 该线已判死的会话 ⇒ 逐个 `tombstone`；
// - `drain_kicks` / `drain_soft_close`（世界侧摘会话）⇒ `server_kick`（服务端主动踢/顶号）。
//
// 恒等式：`Σ 各原因 == close_total`（同一次 [`record_close`] 里递增）。

/// 拆除原因（与 gate 侧同名字/同取值；本侧只用到其中几个）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CloseReason {
    /// 客户端 socket 先 FIN（本侧只能由 gate 转述，故本进程不直接产生）。
    ClientFin = 0,
    /// 服务端主动踢/顶号（`drain_kicks` / `drain_soft_close`）。
    ServerKick = 1,
    /// 已判死的网关会话（墓碑）被清掉。
    Tombstone = 2,
    /// 空闲清理关会话（本侧不产生；gate 侧为准）。
    Timeout = 3,
    /// 套接字错误（本侧不产生；gate 侧带 errno）。
    Error = 4,
    /// 无法归因（`Closed` 非墓碑时的诚实默认值；**不得**并入 `client_fin`）。
    Unknown = 255,
    /// 背压拒绝登录（卡 `openmir2-close-attr-hardening` scope 5）：svr 发 `GM_CLOSE` 前已置
    /// 墓碑并登记本桶 ⇒ 随后的 `Closed` 记 `reject_login` 而不是 `unknown`。
    /// gate 侧对同一会话仍记 `tombstone`（gate 只看到 `GM_CLOSE`）。
    RejectLogin = 5,
}

impl CloseReason {
    /// 日志/聚合键名（与 gate 侧一致）。
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ClientFin => "client_fin",
            Self::ServerKick => "server_kick",
            Self::Tombstone => "tombstone",
            Self::Timeout => "timeout",
            Self::Error => "error",
            Self::Unknown => "unknown",
            Self::RejectLogin => "reject_login",
        }
    }

    fn slot(self) -> usize {
        match self {
            Self::ClientFin => 0,
            Self::ServerKick => 1,
            Self::Tombstone => 2,
            Self::Timeout => 3,
            Self::Error => 4,
            Self::Unknown => 5,
            Self::RejectLogin => 6,
        }
    }
}

/// 本进程记到的拆除总数（与各原因桶同源递增）。
pub static CLOSE_TOTAL: AtomicU64 = AtomicU64::new(0);

/// 关服收尾「停止排水」时刻（wall ms；`-1` = 未发生）。由网关连接退出路径写入，
/// 并在 `summary_line()` 回填 `drain_stopped_ms=`——使「Δ关服段 = 终值 − 停排快照」有同一时刻的对账点。
/// 卡 `openmir2-drain-stopped-event`（botfleet 规格）。
pub static DRAIN_STOPPED_MS: AtomicI64 = AtomicI64::new(-1);

static CLOSE_BY_REASON: [AtomicU64; 7] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn close_errno_map() -> &'static Mutex<std::collections::BTreeMap<i32, u64>> {
    static MAP: OnceLock<Mutex<std::collections::BTreeMap<i32, u64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(std::collections::BTreeMap::new()))
}

/// 记一次拆除：总数与分类桶同一次调用递增（恒等式按构造成立）。返回新总数。
pub fn record_close(reason: CloseReason, errno: Option<i32>) -> u64 {
    let total = CLOSE_TOTAL.fetch_add(1, Relaxed) + 1;
    CLOSE_BY_REASON[reason.slot()].fetch_add(1, Relaxed);
    if reason == CloseReason::Error {
        if let Ok(mut m) = close_errno_map().lock() {
            *m.entry(errno.unwrap_or(0)).or_insert(0) += 1;
        }
    }
    total
}

/// 计数器快照（测试/对账用；生产日志走 [`summary_line`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseSnapshot {
    pub total: u64,
    /// 顺序同 `client_fin / server_kick / tombstone / timeout / error / unknown / reject_login`。
    pub by_reason: [u64; 7],
    pub errno: Vec<(i32, u64)>,
}

/// 读当前计数快照。
#[cfg_attr(not(test), allow(dead_code))]
#[must_use]
pub fn close_snapshot() -> CloseSnapshot {
    let mut by_reason = [0u64; 7];
    for (i, c) in CLOSE_BY_REASON.iter().enumerate() {
        by_reason[i] = c.load(Relaxed);
    }
    let errno = close_errno_map()
        .lock()
        .map(|m| m.iter().map(|(k, v)| (*k, *v)).collect())
        .unwrap_or_default();
    CloseSnapshot {
        total: CLOSE_TOTAL.load(Relaxed),
        by_reason,
        errno,
    }
}

impl CloseSnapshot {
    /// 某原因当前计数。
    #[must_use]
    pub fn count(&self, reason: CloseReason) -> u64 {
        self.by_reason[reason.slot()]
    }

    /// 各原因之和（恒等式牙 / 汇总行 `close_identity=` 用；含 unknown / reject_login）。
    #[must_use]
    pub fn sum_reasons(&self) -> u64 {
        self.by_reason.iter().sum()
    }
}

/// 汇总片段（拼进 `ENTRY_TELEMETRY` 汇总行）。
#[must_use]
pub fn close_summary_fragment() -> String {
    let s = close_snapshot();
    let errno = s
        .errno
        .iter()
        .map(|(code, n)| format!("{code}:{n}"))
        .collect::<Vec<_>>()
        .join(",");
    // scope 6：Σ breakdown == close_total 必须可机判（缺字段 = 读数看不出恒等式破没破）。
    let identity = if s.sum_reasons() == s.total {
        "ok"
    } else {
        "mismatch"
    };
    format!(
        "close_total={} close_breakdown[client_fin={} server_kick={} tombstone={} timeout={} \
         error={} unknown={} reject_login={}] close_identity={identity} close_errno=[{errno}]",
        s.total,
        s.count(CloseReason::ClientFin),
        s.count(CloseReason::ServerKick),
        s.count(CloseReason::Tombstone),
        s.count(CloseReason::Timeout),
        s.count(CloseReason::Error),
        s.count(CloseReason::Unknown),
        s.count(CloseReason::RejectLogin),
    )
}

/// 每会话拆除行（与 gate 侧同前缀/同字段名；`sid` 在本侧可能未知 ⇒ `-`）。
#[must_use]
pub fn session_close_line(
    ts_ms: i64,
    gate_line: u8,
    socket: i32,
    sid: Option<u16>,
    chr: &str,
    reason: CloseReason,
    errno: Option<i32>,
) -> String {
    let sid = sid.map_or_else(|| "-".to_string(), |s| s.to_string());
    let errno = errno.map_or_else(|| "-".to_string(), |e| e.to_string());
    format!(
        "SESSION_CLOSE ts_ms={ts_ms} svc=game-svr gate_line={gate_line} socket={socket} sid={sid} \
         cause={} errno={errno} chr={chr}",
        reason.name()
    )
}

// ---------------------------------------------------------------------------
// T-342（B-14）：取档请求准入背压 / 槽 / opens 守恒计数
// ---------------------------------------------------------------------------
/// admission FIFO 入队累计（容量档已连接时的 logon）。
pub static LOAD_ADMISSION_ENQUEUED_TOTAL: AtomicU64 = AtomicU64::new(0);
/// admission FIFO 当前排队条数（gauge，host 每 tick/每次变更同步）。
pub static LOAD_ADMISSION_QUEUED_CURRENT: AtomicU64 = AtomicU64::new(0);
/// 已 dispatch（`req_tx.send` 成功）累计。
pub static LOAD_ADMISSION_DISPATCHED_TOTAL: AtomicU64 = AtomicU64::new(0);
/// 未 dispatch 即被断线取消（`delete_human(socket)` 钩子摘除）累计。
pub static LOAD_ADMISSION_CANCELLED_TOTAL: AtomicU64 = AtomicU64::new(0);
/// 未 dispatch 即失败累计 = disconnected_kicks + send_fail + timeout。
pub static LOAD_ADMISSION_FAILED_TOTAL: AtomicU64 = AtomicU64::new(0);
/// 其中：DB 未连/断链 ⇒ 排队项排空踢出。
pub static LOAD_ADMISSION_DISCONNECTED_KICKS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// 其中：dispatch 时 `req_tx.send` 失败。
pub static LOAD_ADMISSION_SEND_FAIL_TOTAL: AtomicU64 = AtomicU64::new(0);
/// 其中：admission 等待硬上限（默认 0 = 关闭）。
pub static LOAD_ADMISSION_TIMEOUT_TOTAL: AtomicU64 = AtomicU64::new(0);
/// 当前在途槽数（gauge）。
pub static LOAD_ADMISSION_IN_FLIGHT_CURRENT: AtomicU64 = AtomicU64::new(0);
/// 在途槽历史峰值。
pub static LOAD_ADMISSION_IN_FLIGHT_MAX: AtomicU64 = AtomicU64::new(0);
/// admission 等待时长历史峰值（ms）。
static LOAD_ADMISSION_WAIT_MS_MAX: AtomicI64 = AtomicI64::new(0);
/// QueryQueue `take_reply == Some` 累计（含正常命中/同 tick/孤儿应答）。
pub static REPLY_TAKEN_TOTAL: AtomicU64 = AtomicU64::new(0);
/// 容量档 30s 墙钟 give-up 累计。
pub static GIVEN_UP: AtomicU64 = AtomicU64::new(0);
/// 取档应答孤儿（`take_reply==Some` 且 `opens.find(qid).is_none()`，未落同 tick FailCount）。
pub static ORPHAN_REPLY: AtomicU64 = AtomicU64::new(0);
/// 同 tick 先 take 后被 FailCount 踢（qid 104/105 型）。
pub static SAME_TICK_KICK: AtomicU64 = AtomicU64::new(0);
/// `OpenProcessor.process` 的 `FailCount>=50` 踢累计（opens 侧事件，不进槽守恒）。
pub static FAIL_COUNT_KICK: AtomicU64 = AtomicU64::new(0);
/// 其中：被 kick 且该 qid 查询最终以 `take_reply == Some` 离开 QueryQueue
/// （= orphan_reply + same_tick_kick；终态配对、事件序无关）。
pub static FAIL_COUNT_KICK_INFLIGHT: AtomicU64 = AtomicU64::new(0);
/// 其中：被 kick 且该 qid 查询最终以 give-up 离开 QueryQueue（应答从未被 take；
/// 先踢后 give-up 或先 give-up 后踢均归此类）。
pub static ABANDONED_FAIL_KICK: AtomicU64 = AtomicU64::new(0);
/// 应答在飞量（stored−consumed）历史峰值。
pub static REPLY_IN_FLIGHT_MAX: AtomicU64 = AtomicU64::new(0);
/// `opens.add` 累计。
pub static OPENS_ADDED_TOTAL: AtomicU64 = AtomicU64::new(0);
/// `opens` 当前条数（gauge）。
pub static OPENS_REMAINING_CURRENT: AtomicU64 = AtomicU64::new(0);
/// 未发请求分支：admission 等待超时（默认 0 不发生）。
pub static LOGON_NO_REQUEST_ADMISSION_TIMEOUT: AtomicU64 = AtomicU64::new(0);

fn bump_max_u64(counter: &AtomicU64, v: u64) {
    let mut cur = counter.load(Relaxed);
    while v > cur {
        match counter.compare_exchange(cur, v, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
}

fn bump_max_i64(counter: &AtomicI64, v: i64) {
    let mut cur = counter.load(Relaxed);
    while v > cur {
        match counter.compare_exchange(cur, v, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
}

pub fn record_load_admission_enqueued() {
    LOAD_ADMISSION_ENQUEUED_TOTAL.fetch_add(1, Relaxed);
}

pub fn record_load_admission_queued_current(n: u64) {
    LOAD_ADMISSION_QUEUED_CURRENT.store(n, Relaxed);
}

pub fn record_load_admission_dispatched() {
    LOAD_ADMISSION_DISPATCHED_TOTAL.fetch_add(1, Relaxed);
}

pub fn record_load_admission_cancelled(n: u64) {
    LOAD_ADMISSION_CANCELLED_TOTAL.fetch_add(n, Relaxed);
}

/// DB 未连/断链排空 admission FIFO 的 n 条：failed/disconnected 计数 + 同时计
/// `logon_no_request[disconnected]`（每个被排空 logon 仍属于「收到 logon 但没发请求」）。
pub fn record_load_admission_disconnected_kicks(n: u64) {
    LOAD_ADMISSION_FAILED_TOTAL.fetch_add(n, Relaxed);
    LOAD_ADMISSION_DISCONNECTED_KICKS_TOTAL.fetch_add(n, Relaxed);
    LOGON_NO_REQUEST_DISCONNECTED.fetch_add(n, Relaxed);
}

pub fn record_load_admission_send_fail() {
    LOAD_ADMISSION_FAILED_TOTAL.fetch_add(1, Relaxed);
    LOAD_ADMISSION_SEND_FAIL_TOTAL.fetch_add(1, Relaxed);
}

/// admission 超时失败：failed + timeout 计数，并经 `bump` 对
/// `logon_no_request[admission_timeout]` **恰好 bump 一次**（整百返回汇总行）。
/// 唯一记账点：调用方不得再调 `record_logon_no_request` 重复计。
#[must_use]
pub fn record_load_admission_timeout() -> Option<String> {
    LOAD_ADMISSION_FAILED_TOTAL.fetch_add(1, Relaxed);
    LOAD_ADMISSION_TIMEOUT_TOTAL.fetch_add(1, Relaxed);
    bump(&LOGON_NO_REQUEST_ADMISSION_TIMEOUT)
}

pub fn record_load_admission_in_flight(current: u64) {
    LOAD_ADMISSION_IN_FLIGHT_CURRENT.store(current, Relaxed);
    bump_max_u64(&LOAD_ADMISSION_IN_FLIGHT_MAX, current);
}

pub fn record_load_admission_wait_ms_max(ms: i64) {
    bump_max_i64(&LOAD_ADMISSION_WAIT_MS_MAX, ms);
}

pub fn record_reply_taken_total() {
    REPLY_TAKEN_TOTAL.fetch_add(1, Relaxed);
}

pub fn record_given_up() {
    GIVEN_UP.fetch_add(1, Relaxed);
}

pub fn record_orphan_reply() {
    ORPHAN_REPLY.fetch_add(1, Relaxed);
}

pub fn record_same_tick_kick() {
    SAME_TICK_KICK.fetch_add(1, Relaxed);
}

pub fn record_fail_count_kick() {
    FAIL_COUNT_KICK.fetch_add(1, Relaxed);
}

pub fn record_fail_count_kick_inflight() {
    FAIL_COUNT_KICK_INFLIGHT.fetch_add(1, Relaxed);
}

/// 反向序（先 give-up 后 kick）：该 kick 直接归 abandoned（kick 时未暂记 inflight）。
pub fn record_abandoned_fail_kick() {
    ABANDONED_FAIL_KICK.fetch_add(1, Relaxed);
}

/// 默认 r3 序（先 kick 后 give-up）：归 abandoned 并从 `fail_count_kick_inflight` 归位
/// （守恒 `fail_count_kick = inflight + abandoned` 恒成立）。
pub fn record_abandoned_fail_kick_after_kick() {
    ABANDONED_FAIL_KICK.fetch_add(1, Relaxed);
    let mut cur = FAIL_COUNT_KICK_INFLIGHT.load(Relaxed);
    while cur > 0 {
        match FAIL_COUNT_KICK_INFLIGHT.compare_exchange(cur, cur - 1, Relaxed, Relaxed) {
            Ok(_) => break,
            Err(observed) => cur = observed,
        }
    }
}

pub fn record_reply_in_flight_max_sample() {
    let v = reply_in_flight();
    if v > 0 {
        if let Ok(v) = u64::try_from(v) {
            bump_max_u64(&REPLY_IN_FLIGHT_MAX, v);
        }
    }
}

pub fn record_opens_added() {
    OPENS_ADDED_TOTAL.fetch_add(1, Relaxed);
}

pub fn record_opens_remaining(n: u64) {
    OPENS_REMAINING_CURRENT.store(n, Relaxed);
}

/// 一行汇总（调用方决定何时打印（字段名固定，供日志侧机判）。
///
/// 应答表两个读数**不要混读**：`reply_pending_max` = **排水后残留峰值**（旧语义，历史可比）；
/// `reply_table_max` = **每轮开头表内条数峰值**（本轮新增，不与旧值横比）。
#[must_use]
pub fn summary_line() -> String {
    // DB pending 全局值、per-link 值与队首年龄取自同一份一致快照（on N>=2 恒等式）。
    let pending = db_pending_snapshot();
    let base = format!(
        "ENTRY_TELEMETRY svc=game-svr logon_frames_seen={} enter_attempt={} enter_ok={}          load_reply_other={} first_enter_ms={} last_enter_ms={}          loaddb_request_sent={} loaddb_reply_seen={} loaddb_write_error={} db_link_reconnect={}          logon_handler_enter={} logon_handler_exit_total={} logon_exit_uncounted={} logon_disconnect_drop={} logon_pending_lists_max={} logon_in_flight={} logon_in_flight_max={} reply_in_flight={} reply_dropped_at_shutdown={} logon_no_request[disconnected={} send_fail={} zero_session={} requeue={} no_db_link={} admission_timeout={}] reply_ident_other={} reply_duplicate_qid={} reply_stored={} reply_consumed={} reply_matched={}          reply_verify_fail={} reply_pending_max={}          drain_events_drained={} drain_budget_hit={}          reply_table_max={} downlink_dead_socket_total={} downlink_skipped_by_tombstone_total={} db_write_pending={} db_flush_age_ms={} db_read_age_ms={} drain_stopped_ms={} load_admission_enqueued_total={} load_admission_queued_current={} load_admission_dispatched_total={} load_admission_cancelled_total={} load_admission_failed_total={} load_admission_disconnected_kicks_total={} load_admission_send_fail_total={} load_admission_timeout_total={} load_admission_in_flight_current={} load_admission_in_flight_max={} load_admission_wait_ms_max={} reply_taken_total={} given_up={} orphan_reply={} same_tick_kick={} fail_count_kick={} fail_count_kick_inflight={} abandoned_fail_kick={} reply_in_flight_max={} opens_added_total={} opened_total={} opens_remaining_current={} reply_dropped_abandoned_late={} reply_dropped_abandoned_swept={} reply_dropped_abandoned_other={} reply_dropped_unknown={} reply_dropped_unknown_other={} abandoned_qid_evicted={} reply_dup_overwritten={} pacing_enqueued_total={} pacing_new_total={} pacing_coalesced_total={} pacing_sends_total={} pacing_bypass_sends_total={} pacing_send_fail_total={} pacing_disconnected_total={} pacing_discarded_no_db_total={} pacing_superseded_total={} pacing_deferred_to_waiting_total={} pacing_shutdown_drained_total={} pacing_pending_current={} pacing_pending_bytes_current={} pacing_pending_tokens_current={} pacing_dispatch_delay_ms_max={} pacing_warn_30s_total={}",
        LOGON_FRAMES_SEEN.load(Relaxed),
        ENTER_ATTEMPT.load(Relaxed),
        ENTER_OK.load(Relaxed),
        LOAD_REPLY_OTHER.load(Relaxed),
        FIRST_ENTER_MS.load(Relaxed),
        LAST_ENTER_MS.load(Relaxed),
        LOADDB_REQUEST_SENT.load(Relaxed),
        LOADDB_REPLY_SEEN.load(Relaxed),
        LOADDB_WRITE_ERROR.load(Relaxed),
        DB_LINK_RECONNECT.load(Relaxed),
        LOGON_HANDLER_ENTER.load(Relaxed),
        LOGON_HANDLER_EXIT_TOTAL.load(Relaxed),
        LOGON_EXIT_UNCOUNTED.load(Relaxed),
        LOGON_EXIT_DISCONNECT_DROP.load(Relaxed),
        LOGON_PENDING_LISTS_MAX.load(Relaxed),
        logon_in_flight(),
        LOGON_IN_FLIGHT_MAX.load(Relaxed),
        reply_in_flight(),
        REPLY_DROPPED_AT_SHUTDOWN.load(Relaxed),
        LOGON_NO_REQUEST_DISCONNECTED.load(Relaxed),
        LOGON_NO_REQUEST_SEND_FAIL.load(Relaxed),
        LOGON_NO_REQUEST_ZERO_SESSION.load(Relaxed),
        LOGON_NO_REQUEST_REQUEUE.load(Relaxed),
        LOGON_NO_REQUEST_NO_DB_LINK.load(Relaxed),
        LOGON_NO_REQUEST_ADMISSION_TIMEOUT.load(Relaxed),
        REPLY_IDENT_OTHER.load(Relaxed),
        REPLY_DUPLICATE_QID.load(Relaxed),
        REPLY_STORED.load(Relaxed),
        REPLY_CONSUMED.load(Relaxed),
        REPLY_MATCHED.load(Relaxed),
        REPLY_VERIFY_FAIL.load(Relaxed),
        REPLY_PENDING_MAX.load(Relaxed),
        DRAIN_EVENTS_DRAINED.load(Relaxed),
        DRAIN_BUDGET_HIT.load(Relaxed),
        REPLY_TABLE_MAX.load(Relaxed),
        DOWNLINK_DEAD_SOCKET_TOTAL.load(Relaxed),
        DOWNLINK_SKIPPED_BY_TOMBSTONE_TOTAL.load(Relaxed),
        pending.total,
        db_flush_age_from(pending.oldest_ms, crate::clock::now_ms()),
        db_read_age_ms(crate::clock::now_ms()),
        DRAIN_STOPPED_MS.load(Relaxed),
        LOAD_ADMISSION_ENQUEUED_TOTAL.load(Relaxed),
        LOAD_ADMISSION_QUEUED_CURRENT.load(Relaxed),
        LOAD_ADMISSION_DISPATCHED_TOTAL.load(Relaxed),
        LOAD_ADMISSION_CANCELLED_TOTAL.load(Relaxed),
        LOAD_ADMISSION_FAILED_TOTAL.load(Relaxed),
        LOAD_ADMISSION_DISCONNECTED_KICKS_TOTAL.load(Relaxed),
        LOAD_ADMISSION_SEND_FAIL_TOTAL.load(Relaxed),
        LOAD_ADMISSION_TIMEOUT_TOTAL.load(Relaxed),
        LOAD_ADMISSION_IN_FLIGHT_CURRENT.load(Relaxed),
        LOAD_ADMISSION_IN_FLIGHT_MAX.load(Relaxed),
        LOAD_ADMISSION_WAIT_MS_MAX.load(Relaxed),
        REPLY_TAKEN_TOTAL.load(Relaxed),
        GIVEN_UP.load(Relaxed),
        ORPHAN_REPLY.load(Relaxed),
        SAME_TICK_KICK.load(Relaxed),
        FAIL_COUNT_KICK.load(Relaxed),
        FAIL_COUNT_KICK_INFLIGHT.load(Relaxed),
        ABANDONED_FAIL_KICK.load(Relaxed),
        REPLY_IN_FLIGHT_MAX.load(Relaxed),
        OPENS_ADDED_TOTAL.load(Relaxed),
        ENTER_OK.load(Relaxed),
        OPENS_REMAINING_CURRENT.load(Relaxed),
        REPLY_DROPPED_ABANDONED_LATE.load(Relaxed),
        REPLY_DROPPED_ABANDONED_SWEPT.load(Relaxed),
        REPLY_DROPPED_ABANDONED_OTHER.load(Relaxed),
        REPLY_DROPPED_UNKNOWN.load(Relaxed),
        REPLY_DROPPED_UNKNOWN_OTHER.load(Relaxed),
        ABANDONED_QID_EVICTED.load(Relaxed),
        REPLY_DUP_OVERWRITTEN.load(Relaxed),
        PACING_ENQUEUED_TOTAL.load(Relaxed),
        PACING_NEW_TOTAL.load(Relaxed),
        PACING_COALESCED_TOTAL.load(Relaxed),
        PACING_SENDS_TOTAL.load(Relaxed),
        PACING_BYPASS_SENDS_TOTAL.load(Relaxed),
        PACING_SEND_FAIL_TOTAL.load(Relaxed),
        PACING_DISCONNECTED_TOTAL.load(Relaxed),
        PACING_DISCARDED_NO_DB_TOTAL.load(Relaxed),
        PACING_SUPERSEDED_TOTAL.load(Relaxed),
        PACING_DEFERRED_TO_WAITING_TOTAL.load(Relaxed),
        PACING_SHUTDOWN_DRAINED_TOTAL.load(Relaxed),
        PACING_PENDING_CURRENT.load(Relaxed),
        PACING_PENDING_BYTES_CURRENT.load(Relaxed),
        PACING_PENDING_TOKENS_CURRENT.load(Relaxed),
        PACING_DISPATCH_DELAY_MS_MAX.load(Relaxed),
        PACING_WARN_30S_TOTAL.load(Relaxed)
    );
    // 卡 `openmir2-session-close-attribution`：拆除归因终值拼进同一行。
    let mut out = format!("{base} {}", close_summary_fragment());
    // T-346 Q15：off/N=1 行逐字节不变；仅 on N>=2（configured>0）尾部追加固定 schema。
    if multiconn_on() {
        out.push_str(&multiconn_schema_fragment(&pending));
    }
    out
}

/// 测试专用：复位两个时间戳（生产路径不调用；计数器本身单调不减，只按差值断言）。
#[cfg(test)]
pub(crate) fn reset_timestamps_for_tests() {
    FIRST_ENTER_MS.store(-1, Relaxed);
    LAST_ENTER_MS.store(-1, Relaxed);
}

/// 测试专用：清空「已告警键」与按秒聚合的状态（生产路径不调用；累计计数只按差值断言）。
#[cfg(test)]
pub(crate) fn reset_dead_socket_state_for_tests() {
    dead_socket_warned()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    DEAD_SOCKET_SUPPRESSED.store(0, Relaxed);
    DEAD_SOCKET_LAST_AGG_MS.store(i64::MIN, Relaxed);
}

/// 进程级计数器被并行用例共享 ⇒ 会互相改数的用例必须串行（否则断言「另一个计数不变」会被
/// 同模块/别模块的用例 bump 掉，表现为 flaky 而不是真红）。接线牙不碰计数器，无需加锁。
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

// ---------------------------------------------------------------------------
// 卡 `openmir2-fetch-read-trace`（判别实验，默认关）：DB 应答**读侧**轨迹。
//
// 背景（G 窗归因分析 ANALYSIS-in_world124.md）：1000 条取档应答在 DB 侧 p50=1ms 处理完，
// 但 game 侧只以恒定 ~10.65 帧/s 摄取（相邻间隔 p50=89ms、无 tick 成簇）。两种解释在现有
// 日志上不可区分：
//   (a) **socket 无数据（真慢）**：应答直到那时才到（对端写侧背压/延迟）；
//   (b) **调度节流**：数据早已在 socket 里，读任务每 ~94ms 才被调度读到一次。
// 本轨迹让三段日志（`FRT_WAIT` / `FRT_READ` / 离线分类）能直接区分：
//   * `FRT_READ` 行：每次读到字节记 `t/bytes/tick(world 序号)/conn/wait_ms/gap_ms/ready`。
//     `ready=1` 表示**本次尝试时数据已就绪**（try_read 直接命中，wait≈0）——说明读任务
//     本来可以更早取走，是被**调度**推迟的；
//   * `FRT_WAIT` 行：本次尝试发现 socket 无就绪数据、即将 `await`（空转计数 +1）——
//     空转多 + `wait_ms` 大 ⇒ 读任务常在等数据（**socket 无数据**）。
// * 默认关（env 未设/非法 ⇒ 完全静默、读路径与旧版逐调用一致）；`MIR2_FETCH_READ_TRACE`
//   取 `1/true/on/yes`（大小写不敏感、去空白）才开——其余值一律关（fail-closed）。
// ---------------------------------------------------------------------------

/// 读侧轨迹开关（默认关；见模块尾注的判别口径）。
pub const FETCH_READ_TRACE_ENV: &str = "MIR2_FETCH_READ_TRACE";

static FETCH_READ_TRACE_ON: OnceLock<bool> = OnceLock::new();

/// 开关是否打开（**进程内只解析一次**；非法/未设 ⇒ false）。
#[must_use]
pub fn fetch_read_trace_enabled() -> bool {
    *FETCH_READ_TRACE_ON.get_or_init(|| {
        std::env::var(FETCH_READ_TRACE_ENV).is_ok_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "on" | "yes"
            )
        })
    })
}

/// 当前 world tick 序号（`FRT_*` 行用；由 host tick 循环在轨迹开启时每 tick 写一次）。
static WORLD_TICK: AtomicU64 = AtomicU64::new(0);

/// 记录本 tick 的 world 序号（只在 [`fetch_read_trace_enabled`] 时被调用）。
pub fn record_world_tick(tick: u64) {
    WORLD_TICK.store(tick, Relaxed);
}

/// 读 [`WORLD_TICK`]（轨迹关时恒 0；不伪造「tick 0 发生」以外的语义）。
#[must_use]
pub fn world_tick() -> u64 {
    WORLD_TICK.load(Relaxed)
}

/// 判定「数据已就绪」的 `wait_ms` 上限：try_read 直接命中 ⇒ 0ms。
const READY_WAIT_MS: i64 = 1;
/// 判定「取帧间隔大」的下限（ms）：ready 读用它认调度节流，非 ready 读用它认生产端节拍。
const PACED_GAP_MS: i64 = 20;
/// 判定「链路真停/超长空窗」的下限（ms）：非 ready 读的正间隔中位超过它才算 `SocketEmpty`
/// （单条 146s 空窗毛刺不会把整窗翻面，中位数稳健）。
const STALL_GAP_MS: i64 = 2_000;
/// 轨迹样本环大小（分类只吃最近这么多条）。
const TRACE_SAMPLES: usize = 200;
/// 每读满这么多条，诊断行输出一次分层统计（`FRT_STATS`）。
const TRACE_STATS_EVERY: u64 = TRACE_SAMPLES as u64;

/// 读侧轨迹的判别结论（离线分类；不影响任何读行为）。
///
/// 三层证据分开看（卡 `openmir2-fetch-read-pacing-followups`）：
/// * `SchedulerPaced` 只认 **ready 读**（`wait_ms <= READY_WAIT_MS`）的大间隔 ——
///   数据早就在 socket 里、却隔了很久才被取走，这才是「调度节流」；
/// * `ProducerPaced` 认 **非 ready 读** 的**有界**间隔（`[PACED_GAP_MS, STALL_GAP_MS)`）——
///   读任务一直停在 await 上，数据按生产端节拍一块块到达（G 窗实测形态）；
/// * `SocketEmpty` 认 **非 ready 读** 的**超长**间隔（中位 ≥ `STALL_GAP_MS`）——链路真停。
///
/// 不能用「ready 占比」做硬判据：G 窗尾部 200 读 ready 占比 45%，但非 ready 正间隔中位
/// 88ms（唯一大值是 146.7s 空窗）⇒ 生产端节流，而不是 socket 空。
#[allow(dead_code)] // 只被离线/单测分类使用（生产日志出原始 FRT_* 行）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadPacing {
    /// ready 读出现大间隔（数据在 socket 里等读任务）⇒ **调度节流**。
    SchedulerPaced,
    /// 非 ready 读的正间隔中位有界（≥ [`PACED_GAP_MS`]、< [`STALL_GAP_MS`]）⇒ **生产端节拍**。
    ProducerPaced,
    /// 非 ready 读的正间隔中位 ≥ [`STALL_GAP_MS`] ⇒ **socket 没数据（真停/空窗）**。
    SocketEmpty,
    /// 无大间隔（同 tick 一口气排空）。
    DrainedInBurst,
    /// 样本不足（< 8 条）判不了。
    Inconclusive,
}

impl ReadPacing {
    /// 诊断行里的稳定拼写（离线解析用；改名即破坏判据，需同步改脚本）。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SchedulerPaced => "SchedulerPaced",
            Self::ProducerPaced => "ProducerPaced",
            Self::SocketEmpty => "SocketEmpty",
            Self::DrainedInBurst => "DrainedInBurst",
            Self::Inconclusive => "Inconclusive",
        }
    }
}

/// 正数的中位（空 ⇒ `None`；偶数长度取下标 `len/2`，与旧实现口径一致）。
fn median_of(mut values: Vec<i64>) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    Some(values[values.len() / 2])
}

/// 用 `(gap_ms, wait_ms)` 样本序列判别读侧节流来源（纯函数；离线与单测共用）。
///
/// 生产日志只出 `FRT_*` 原始行，分类在离线/单测侧做 ⇒ 本函数在非测试构建里无人调用。
#[allow(dead_code)]
#[must_use]
pub fn classify_read_pacing(samples: &[(i64, i64)]) -> ReadPacing {
    if samples.len() < 8 {
        return ReadPacing::Inconclusive;
    }
    // ① 调度节流：ready 读里存在大间隔。要求「迟到的 ready 读」占 ready 样本 ≥1/10，
    //    避免个别毛刺把生产端节拍窗误判成调度节流。
    let ready_n = samples
        .iter()
        .filter(|(_, wait)| *wait <= READY_WAIT_MS)
        .count();
    let ready_late = samples
        .iter()
        .filter(|(gap, wait)| *wait <= READY_WAIT_MS && *gap >= PACED_GAP_MS)
        .count();
    if ready_late > 0 && ready_late * 10 >= ready_n {
        return ReadPacing::SchedulerPaced;
    }
    // ② 生产端节拍 vs 真空窗：只看非 ready 读的正间隔中位（对单条长空窗稳健）。
    let gaps: Vec<i64> = samples
        .iter()
        .filter(|(_, wait)| *wait > READY_WAIT_MS)
        .map(|(gap, _)| *gap)
        .filter(|gap| *gap > 0)
        .collect();
    match median_of(gaps) {
        Some(m) if m >= STALL_GAP_MS => ReadPacing::SocketEmpty,
        Some(m) if m >= PACED_GAP_MS => ReadPacing::ProducerPaced,
        _ => ReadPacing::DrainedInBurst,
    }
}

/// 读侧轨迹的分层统计（`FRT_STATS` 诊断行与单测共用；纯函数）。
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadTraceStats {
    pub samples: usize,
    pub ready_n: usize,
    pub nonready_n: usize,
    pub ready_gap_p50: i64,
    pub ready_gap_max: i64,
    pub nonready_gap_p50: i64,
    pub nonready_gap_max: i64,
    pub verdict: ReadPacing,
}

/// 计算分层统计（正间隔口径；`p50` 用与判别一致的中位，空层为 0）。
#[allow(dead_code)]
#[must_use]
pub fn read_trace_stats(samples: &[(i64, i64)]) -> ReadTraceStats {
    let stratum = |ready: bool| -> (i64, i64) {
        let gaps: Vec<i64> = samples
            .iter()
            .filter(|(_, wait)| (*wait <= READY_WAIT_MS) == ready)
            .map(|(gap, _)| *gap)
            .filter(|gap| *gap > 0)
            .collect();
        let max = gaps.iter().copied().max().unwrap_or(0);
        (median_of(gaps).unwrap_or(0), max)
    };
    let (ready_gap_p50, ready_gap_max) = stratum(true);
    let (nonready_gap_p50, nonready_gap_max) = stratum(false);
    ReadTraceStats {
        samples: samples.len(),
        ready_n: samples
            .iter()
            .filter(|(_, wait)| *wait <= READY_WAIT_MS)
            .count(),
        nonready_n: samples
            .iter()
            .filter(|(_, wait)| *wait > READY_WAIT_MS)
            .count(),
        ready_gap_p50,
        ready_gap_max,
        nonready_gap_p50,
        nonready_gap_max,
        verdict: classify_read_pacing(samples),
    }
}

/// 一条 DB 链路（`conn` = 重连序号）的读侧轨迹状态机。
///
/// 只在 [`fetch_read_trace_enabled`] 时由 `run_db_link` 的 drain 任务驱动；
/// 关闭时 [`Self::on_read`] / [`Self::on_wait`] 恒返回 `None`（零日志、零副作用）。
pub struct FetchReadTrace {
    on: bool,
    conn: u64,
    seq: u64,
    idle_waits: u64,
    last_data_ms: i64,
    samples: Vec<(i64, i64)>,
    /// 下一次输出 `FRT_STATS` 的 seq（每 [`TRACE_STATS_EVERY`] 条一次）。
    next_stats_seq: u64,
    /// `on_read` 算出的待输出统计行（由调用方 `take_stats` 取走）。
    pending_stats: Option<String>,
}

impl FetchReadTrace {
    /// 按 env 开关构造（进程内开关只解析一次）。
    #[must_use]
    pub fn from_env(conn: u64) -> Self {
        Self::with_enabled(conn, fetch_read_trace_enabled())
    }

    /// 显式开关构造（单测用；生产走 [`Self::from_env`]）。
    #[must_use]
    pub(crate) fn with_enabled(conn: u64, on: bool) -> Self {
        Self {
            on,
            conn,
            seq: 0,
            idle_waits: 0,
            last_data_ms: 0,
            samples: Vec::new(),
            next_stats_seq: TRACE_STATS_EVERY,
            pending_stats: None,
        }
    }

    /// 开关状态（drain 任务据此决定是否走 `try_read` 观测路径；关 ⇒ 旧路径逐调用不变）。
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.on
    }

    /// 读到 `bytes` 字节并喂出 `qids`：记一行 `FRT_READ`。
    ///
    /// `wait_ms` = 本次「尝试读 → 实际返回」的间隔：`try_read` 直接命中 ⇒ 0（数据已就绪）；
    /// `await` 后才拿到 ⇒ 等待时长（数据当时不在）。
    pub fn on_read(
        &mut self,
        now_ms: i64,
        tick: u64,
        bytes: usize,
        qids: &[i32],
        wait_ms: i64,
    ) -> Option<String> {
        if !self.on {
            return None;
        }
        self.seq += 1;
        let gap = if self.last_data_ms == 0 {
            0
        } else {
            now_ms.saturating_sub(self.last_data_ms)
        };
        self.last_data_ms = now_ms;
        self.samples.push((gap, wait_ms));
        if self.samples.len() > TRACE_SAMPLES {
            self.samples.remove(0);
        }
        if self.seq == self.next_stats_seq {
            self.next_stats_seq = self.next_stats_seq.saturating_add(TRACE_STATS_EVERY);
            let st = read_trace_stats(&self.samples);
            self.pending_stats = Some(format!(
                "FRT_STATS conn={} seq={} n={} ready_n={} nonready_n={} \
                 ready_gap_p50={} ready_gap_max={} nonready_gap_p50={} nonready_gap_max={} \
                 verdict={}",
                self.conn,
                self.seq,
                st.samples,
                st.ready_n,
                st.nonready_n,
                st.ready_gap_p50,
                st.ready_gap_max,
                st.nonready_gap_p50,
                st.nonready_gap_max,
                st.verdict.as_str()
            ));
        }
        let qids = if qids.is_empty() {
            "-".to_string()
        } else {
            qids.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        Some(format!(
            "FRT_READ conn={} seq={} t={now_ms} tick={tick} bytes={bytes} qids={qids} \
             wait_ms={wait_ms} gap_ms={gap} ready={} idle_waits={}",
            self.conn,
            self.seq,
            u8::from(wait_ms <= READY_WAIT_MS),
            self.idle_waits
        ))
    }

    /// 本次尝试发现 socket 无就绪数据、即将 `await`：空转计数 +1，记一行 `FRT_WAIT`。
    pub fn on_wait(&mut self, now_ms: i64, tick: u64) -> Option<String> {
        if !self.on {
            return None;
        }
        self.idle_waits += 1;
        Some(format!(
            "FRT_WAIT conn={} t={now_ms} tick={tick} idle_waits={}",
            self.conn, self.idle_waits
        ))
    }

    /// 取走待输出的 `FRT_STATS` 行（无则 `None`；取走即清）。
    pub fn take_stats(&mut self) -> Option<String> {
        self.pending_stats.take()
    }

    /// 当前样本的判别结论（离线/单测用；生产日志由 `FRT_READ` 行离线分类）。
    #[allow(dead_code)]
    #[must_use]
    pub fn diagnosis(&self) -> ReadPacing {
        classify_read_pacing(&self.samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// 卡 `openmir2-db-write-stall`：`db_write_pending` 只数「已排队未写出」，
    /// 年龄取**队首**（最老）而不是最新；空队列年龄为 0（不是 now−0 的巨值）；
    /// 没有入队的「写出」不得下溢。（本测试独占这两个静态量，不与其他用例并发冲突。）
    #[test]
    fn db_write_pending_tracks_oldest_unwritten() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        record_db_pending_reset();
        assert_eq!(db_write_pending(), 0);
        assert_eq!(db_flush_age_ms(1_000), 0, "空队列的年龄必须是 0");

        record_db_enqueued(1_000);
        assert_eq!(db_write_pending(), 1);
        assert_eq!(db_flush_age_ms(1_010), 10);

        record_db_enqueued(2_000);
        assert_eq!(db_write_pending(), 2);
        assert_eq!(db_flush_age_ms(2_500), 1_500, "年龄必须取队首（最老）时刻");

        record_db_written();
        assert_eq!(db_write_pending(), 1);
        assert_eq!(db_flush_age_ms(2_500), 1_500);

        record_db_written();
        assert_eq!(db_write_pending(), 0);
        assert_eq!(db_flush_age_ms(2_500), 0, "队列清空后年龄归零");

        // 牙：没有入队时的写出不得把计数减到下溢。
        record_db_written();
        assert_eq!(db_write_pending(), 0);

        // 卡 `openmir2-db-write-pending-counter-mismatch`：同源计数。
        // 负例（G 窗 219s 挂 1 的成因）：旧顺序「先写后记」—先对 0 递减被钳回 0，
        // 随后入队留下永不配对的 +1。
        record_db_pending_reset();
        record_db_written();
        record_db_enqueued(5_000);
        assert_eq!(
            db_write_pending(),
            1,
            "负例：先写后记的旧顺序必然挂 1；新实现不再产生该顺序（由 lib.rs 静态牙钉住）"
        );
        record_db_pending_reset();

        // 新顺序：先计数后 send ⇒ 计数→写出严格配对（取档帧与存档帧同一计数域）。
        record_db_enqueued(6_000); // 取档帧
        record_db_enqueued(6_100); // 存档帧
        record_db_written();
        assert_eq!(db_write_pending(), 1);
        record_db_written();
        assert_eq!(db_write_pending(), 0, "取档+存档两帧两写必须归零");

        // send 失败回滚：占位计数被 record_db_written 撤销，不得留在队列里。
        record_db_enqueued(7_000);
        record_db_written(); // 回滚
        assert_eq!(db_write_pending(), 0, "send 失败回滚后不得留占位");
        assert_eq!(db_flush_age_ms(8_000), 0, "回滚后队首时刻必须清空");
    }

    fn telemetry_field_u64(line: &str, key: &str) -> u64 {
        let needle = format!("{key}=");
        let start = line
            .find(&needle)
            .unwrap_or_else(|| panic!("missing field {key} in {line}"));
        let rest = &line[start + needle.len()..];
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        rest[..end]
            .parse()
            .unwrap_or_else(|e| panic!("bad numeric field {key} in {line}: {e}"))
    }

    fn pending_line_matches_sum(line: &str) -> (u64, u64) {
        let total = telemetry_field_u64(line, "db_write_pending");
        let sum: u64 = (0..MULTICONN_MAX_LINKS)
            .map(|i| telemetry_field_u64(line, &format!("db_pending_link_{i}")))
            .sum();
        (total, sum)
    }

    /// 卡 `openmir2-db-pending-counter-atomicity`：on N>=2 时每次 ENTRY_TELEMETRY / [DBMULTI]
    /// 快照的 `db_write_pending` 必须等于 `Σ db_pending_link_0..7`；off/N=1 行不出现阶段 4 字段，
    /// Q15 字段顺序不变。逐操作覆盖 enqueue / written / rollback / write_fail / discard。
    #[test]
    fn pending_snapshot_consistent_across_transitions_and_off_line_stable() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_configured = multiconn_links_configured();
        record_db_pending_reset();
        set_multiconn_links_configured(2);

        let check = |tag: &str| {
            let line = summary_line();
            let (total, sum) = pending_line_matches_sum(&line);
            assert_eq!(total, sum, "{tag}: db_write_pending != Σ link: {line}");
            let stats = multiconn_stats_line("periodic");
            let mut last = 0usize;
            for i in 0..MULTICONN_MAX_LINKS {
                let key = format!("db_pending_link_{i}=");
                let pos = stats
                    .find(&key)
                    .unwrap_or_else(|| panic!("{tag}: [DBMULTI] missing {key}: {stats}"));
                assert!(pos >= last, "{tag}: db_pending_link_{i} 顺序错: {stats}");
                last = pos;
            }
        };

        check("initial");
        record_db_enqueued_for_link(0, true, 1_000);
        check("enqueue link0");
        record_db_enqueued_for_link(1, true, 1_001);
        check("enqueue link1");
        record_db_written_for_link(0, true, false);
        check("written link0");
        record_db_enqueued_for_link(0, true, 1_002);
        record_db_enqueued_for_link(0, true, 1_003);
        check("enqueue link0 x2");
        record_db_link_write_fail(1);
        check("write_fail link1");
        record_db_link_discard(0, 1);
        check("discard link0 x1");
        record_db_written_for_link(0, true, true);
        check("rollback link0");
        assert_eq!(db_write_pending(), 0);
        assert_eq!(multiconn_link_pending(0), 0);
        assert_eq!(multiconn_link_pending(1), 0);

        // off/N=1：无阶段 4 尾字段；旧行字段顺序保持不变；off enqueue 不动 per-link。
        for configured in [0u64, 1] {
            record_db_pending_reset();
            set_multiconn_links_configured(configured);
            record_db_enqueued_for_link(0, false, 2_000);
            let off = summary_line();
            assert!(
                !off.contains("multiconn_links_configured"),
                "configured={configured}: {off}"
            );
            assert!(
                !off.contains("db_pending_link_"),
                "configured={configured}: {off}"
            );
            assert_eq!(telemetry_field_u64(&off, "db_write_pending"), 1);
            let p_write = off.find("db_write_pending=").expect("db_write_pending");
            let p_flush = off.find("db_flush_age_ms=").expect("db_flush_age_ms");
            let p_read = off.find("db_read_age_ms=").expect("db_read_age_ms");
            assert!(
                p_write < p_flush && p_flush < p_read,
                "configured={configured} 行 db pending 字段顺序必须不变: {off}"
            );
            assert_eq!(
                multiconn_link_pending(0),
                0,
                "configured={configured} off enqueue 不得写 per-link"
            );
        }
        record_db_pending_reset();
        set_multiconn_links_configured(prev_configured);
    }

    /// 卡 `openmir2-db-pending-counter-atomicity`：并发 enqueue/dequeue（含 rollback/fail/discard）
    /// 与 ENTRY_TELEMETRY / [DBMULTI] 快照交错。旧实现分时读 global 与 links 会违背恒等式（变异红）；
    /// 新实现同一受保护结构快照恒满足 `db_write_pending == Σ link`。
    #[test]
    fn pending_telemetry_snapshot_stays_consistent_under_concurrent_updates() {
        use std::sync::atomic::AtomicBool;
        use std::sync::{Arc, Barrier};

        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // t344 pacing 测试走 off 路径 enqueue（只加 global、不加 per-link）且用独立锁：
        // 串行化它们，避免把 off 路径的 total 增量误当成 N>=2 快照撕裂。
        let _t344 = crate::save_pacing::T344_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let prev_configured = multiconn_links_configured();
        record_db_pending_reset();
        set_multiconn_links_configured(2);

        let stop = Arc::new(AtomicBool::new(false));
        let bad = Arc::new(AtomicU64::new(0));
        let checked = Arc::new(AtomicU64::new(0));
        let start = Arc::new(Barrier::new(3));
        let iters: u64 = 120_000;

        let mut writers = Vec::new();
        for link in 0..2usize {
            let start = Arc::clone(&start);
            writers.push(std::thread::spawn(move || {
                start.wait();
                for i in 0..iters {
                    // 每轮入队 2/3 帧、同数回冲（覆盖 written / rollback / fail / discard），
                    // 每对操作之间都有非零在途量，放大旧实现分时更新/读取的窗口。
                    let now = 1_000 + i as i64;
                    let frames = if i % 7 == 0 { 3u64 } else { 2u64 };
                    for k in 0..frames {
                        record_db_enqueued_for_link(link, true, now + k as i64);
                    }
                    for seq in i..i + frames {
                        match seq % 4 {
                            0 => record_db_written_for_link(link, true, false),
                            1 => record_db_written_for_link(link, true, true),
                            2 => record_db_link_write_fail(link),
                            _ => record_db_link_discard(link, 1),
                        }
                    }
                }
            }));
        }

        let stop_r = Arc::clone(&stop);
        let bad_r = Arc::clone(&bad);
        let checked_r = Arc::clone(&checked);
        let reader = std::thread::spawn(move || {
            start.wait();
            while !stop_r.load(Ordering::Relaxed) {
                let snap = db_pending_snapshot();
                let sum: u64 = snap.links.iter().sum();
                checked_r.fetch_add(1, Ordering::Relaxed);
                if snap.total != sum {
                    bad_r.fetch_add(1, Ordering::Relaxed);
                }
                let line = summary_line();
                let (total, line_sum) = pending_line_matches_sum(&line);
                checked_r.fetch_add(1, Ordering::Relaxed);
                if total != line_sum {
                    bad_r.fetch_add(1, Ordering::Relaxed);
                }
            }
        });

        for w in writers {
            w.join().expect("writer thread");
        }
        stop.store(true, Ordering::Relaxed);
        reader.join().expect("reader thread");

        let checked_n = checked.load(Ordering::Relaxed);
        let bad_n = bad.load(Ordering::Relaxed);
        assert!(
            checked_n > 0,
            "reader 必须在写线程运行期间至少采样一次（否则测试假绿）"
        );
        assert_eq!(
            bad_n, 0,
            "并发更新期间出现 {bad_n}/{checked_n} 次 db_write_pending != Σ db_pending_link"
        );
        // 回到全 0：两线程各自配对完毕。
        assert_eq!(db_write_pending(), 0, "写线程结束后队列应清空");
        assert!(multiconn_link_pending(0) == 0 && multiconn_link_pending(1) == 0);
        record_db_pending_reset();
        set_multiconn_links_configured(prev_configured);
    }

    /// 卡 `openmir2-db-write-stall`：`db_read_age_ms` 取**最后一次**读到字节的时刻；
    /// 从未读到 ⇒ 0（不伪造「很久没读」）。
    #[test]
    fn db_read_age_tracks_last_read() {
        // 全局 DB_LAST_READ_MS 会被并行 reader 测试写真实时钟；这里对纯函数做确定性断言，
        // 与生产 getter 同一分支（0 哨兵 ⇒ 0；非 0 ⇒ now−last）。
        assert_eq!(
            db_read_age_from(0, 9_999),
            0,
            "从未读到 ⇒ 0，而不是 now−0 的巨值"
        );
        assert_eq!(db_read_age_from(3_000, 3_500), 500);
        assert_eq!(
            db_read_age_from(4_000, 4_250),
            250,
            "必须取最后一次读的时刻"
        );
    }

    /// 整百才打印：0 / 半档不打印，第 100 次触达返回 Summary；计数器本身每次 +1。
    #[test]
    fn print_only_on_exact_multiples() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 计数器是进程级全局量：用「差值」而不是绝对值（其它用例/并行测试也会动它们）。
        let before = LOGON_FRAMES_SEEN.load(Ordering::Relaxed);
        let mut printed = 0;
        for i in 0..PRINT_EVERY {
            if record_logon(1_000 + i as i64).is_some() {
                printed += 1;
            }
        }
        let after = LOGON_FRAMES_SEEN.load(Ordering::Relaxed);
        assert_eq!(after, before + PRINT_EVERY, "每次调用必须 +1");
        assert_eq!(
            printed, 1,
            "PRINT_EVERY 次里只该在第 {PRINT_EVERY} 次打印一行（打印判档必须用 fetch_add 的返回值）"
        );
    }

    /// 汇总行把三个字段名都写出来（缺字段 = 读数时看不出是 0 还是没接）。
    #[test]
    fn summary_line_carries_every_field() {
        let line = summary_line();
        assert!(line.starts_with("ENTRY_TELEMETRY svc=game-svr "), "{line}");
        for key in [
            "logon_frames_seen=",
            "enter_attempt=",
            "enter_ok=",
            "load_reply_other=",
            "first_enter_ms=",
            "last_enter_ms=",
            "loaddb_request_sent=",
            "loaddb_reply_seen=",
            "loaddb_write_error=",
            "db_link_reconnect=",
            "logon_handler_enter=",
            "logon_handler_exit_total=",
            "logon_exit_uncounted=",
            "logon_disconnect_drop=",
            "logon_pending_lists_max=",
            "logon_in_flight=",
            "logon_in_flight_max=",
            "reply_in_flight=",
            "reply_dropped_at_shutdown=",
            "logon_no_request[",
            "no_db_link=",
            "admission_timeout=",
            "reply_ident_other=",
            "reply_duplicate_qid=",
            "reply_stored=",
            "reply_consumed=",
            "reply_matched=",
            "reply_verify_fail=",
            "reply_pending_max=",
            "drain_events_drained=",
            "drain_budget_hit=",
            "reply_table_max=",
            "downlink_dead_socket_total=",
            "downlink_skipped_by_tombstone_total=",
            "drain_stopped_ms=",
            "pacing_enqueued_total=",
            "pacing_new_total=",
            "pacing_coalesced_total=",
            "pacing_sends_total=",
            "pacing_bypass_sends_total=",
            "pacing_send_fail_total=",
            "pacing_disconnected_total=",
            "pacing_discarded_no_db_total=",
            "pacing_superseded_total=",
            "pacing_deferred_to_waiting_total=",
            "pacing_shutdown_drained_total=",
            "pacing_pending_current=",
            "pacing_pending_bytes_current=",
            "pacing_pending_tokens_current=",
            "pacing_dispatch_delay_ms_max=",
            "pacing_warn_30s_total=",
        ] {
            assert!(line.contains(key), "汇总行缺字段 {key}: {line}");
        }
    }

    /// T-342 R2：admission 超时对 `logon_no_request[admission_timeout]` **只 bump 一次**
    /// （7c 评审：曾 record_load_admission_timeout + record_logon_no_request 各 bump 一次 ⇒ +2），
    /// 且该计数器进 summary_line 的 `logon_no_request[...]` 括号。
    #[test]
    fn admission_timeout_bumps_logon_no_request_exactly_once() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let before = LOGON_NO_REQUEST_ADMISSION_TIMEOUT.load(Relaxed);
        let before_failed = LOAD_ADMISSION_FAILED_TOTAL.load(Relaxed);
        let before_to = LOAD_ADMISSION_TIMEOUT_TOTAL.load(Relaxed);
        let _ = record_load_admission_timeout();
        let after = LOGON_NO_REQUEST_ADMISSION_TIMEOUT.load(Relaxed);
        assert_eq!(
            after,
            before + 1,
            "admission_timeout 必须恰好 +1（不得双计）"
        );
        assert_eq!(LOAD_ADMISSION_FAILED_TOTAL.load(Relaxed), before_failed + 1);
        assert_eq!(LOAD_ADMISSION_TIMEOUT_TOTAL.load(Relaxed), before_to + 1);
        let line = summary_line();
        let tag = format!("admission_timeout={after}]");
        assert!(
            line.contains("logon_no_request[") && line.contains(&tag),
            "summary_line 的 logon_no_request[...] 括号必须含 admission_timeout={after}: {line}"
        );
    }

    /// 墓碑跳过计数必须落进 `ENTRY_TELEMETRY` 汇总行（窗口对账读最后一条该行）。
    /// 变异：把 `downlink_skipped_by_tombstone_total={}` 从 `summary_line` 的格式串删掉 ⇒ 本用例红。
    #[test]
    fn skipped_by_tombstone_counter_lands_in_summary_line() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let before = downlink_skipped_by_tombstone_total();
        let after = record_downlink_skipped_by_tombstone();
        assert!(
            after > before,
            "墓碑命中必须逐次 +1（before={before} after={after}）"
        );
        let line = summary_line();
        let needle = format!(
            "downlink_skipped_by_tombstone_total={}",
            downlink_skipped_by_tombstone_total()
        );
        assert!(line.contains(&needle), "汇总行缺/错值：{needle} @ {line}");
    }

    /// 样本只打前 `SAMPLE_LIMIT` 条：第 1..=N 条为真、之后的都是假（空集形态：第一次调用必须为真）。
    #[test]
    fn sample_cap_is_exactly_first_n() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let before = SAMPLE_LOG_REPLY_OTHER.load(Ordering::Relaxed);
        assert!(sample_load_reply_other(), "第一条必须打样本");
        for _ in 1..SAMPLE_LIMIT {
            assert!(sample_load_reply_other(), "前 {SAMPLE_LIMIT} 条都要打");
        }
        assert!(
            !sample_load_reply_other(),
            "第 {} 条及以后不得再打（截断牙）",
            SAMPLE_LIMIT + 1
        );
        assert_eq!(
            SAMPLE_LOG_REPLY_OTHER.load(Ordering::Relaxed),
            before + SAMPLE_LIMIT + 1,
            "采样计数器必须逐次 +1（与业务计数分开）"
        );
    }

    /// 首时间戳只记**第一次** logon：后续 logon 不得改写（删 `compare_exchange` ⇒ 本用例红）。
    #[test]
    fn first_enter_ms_records_only_first_logon() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_timestamps_for_tests();
        let _ = record_logon(1_000);
        let _ = record_logon(2_500);
        assert_eq!(
            FIRST_ENTER_MS.load(Ordering::Relaxed),
            1_000,
            "首个时间戳必须是第一次 logon 的时钟值"
        );
    }

    /// 末时间戳**末次覆盖**：两次 enter_ok 之后必须等于后一次（删 `store` 或改成只写一次 ⇒ 红）。
    #[test]
    fn last_enter_ms_takes_last_enter_ok() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_timestamps_for_tests();
        let _ = record_ok(5_000);
        let _ = record_ok(9_000);
        assert_eq!(
            LAST_ENTER_MS.load(Ordering::Relaxed),
            9_000,
            "末时间戳必须跟随最后一次进世界成功"
        );
        assert_eq!(
            FIRST_ENTER_MS.load(Ordering::Relaxed),
            -1,
            "enter_ok 不得写首时间戳（两者基准不同）"
        );
    }

    /// 滞留应答取**历史最大值**：5 之后来 3 不回落；0 不打印。
    #[test]
    fn reply_pending_tracks_max_and_prints_only_when_positive() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        REPLY_PENDING_MAX.store(0, Ordering::Relaxed);
        assert!(record_reply_pending(0).is_none(), "0 不应打印");
        assert!(record_reply_pending(5).is_some(), ">0 应打印");
        assert!(record_reply_pending(3).is_some(), ">0 应打印");
        assert_eq!(
            REPLY_PENDING_MAX.load(Ordering::Relaxed),
            5,
            "必须保留历史最大值，不得回落"
        );
    }

    /// 顶部积压读数 `reply_table_max`：与 `reply_pending_max` 同构（历史最大值、>0 才打印），
    /// 但**两个计数器互不串**——更新 table 不碰 pending，反之亦然。
    /// 退化形态：0 不打印且不清零历史峰值。
    #[test]
    fn reply_table_tracks_its_own_max_and_does_not_alias_pending() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        REPLY_TABLE_MAX.store(0, Ordering::Relaxed);
        REPLY_PENDING_MAX.store(0, Ordering::Relaxed);
        assert!(record_reply_table(0).is_none(), "0 不应打印");
        assert!(record_reply_table(5).is_some(), ">0 应打印");
        assert!(record_reply_table(3).is_some(), ">0 应打印");
        assert_eq!(
            REPLY_TABLE_MAX.load(Ordering::Relaxed),
            5,
            "必须保留历史最大值，不得回落"
        );
        assert_eq!(
            REPLY_PENDING_MAX.load(Ordering::Relaxed),
            0,
            "更新 table 不得碰 pending（串源 ⇒ 本用例红）"
        );
        assert!(record_reply_pending(9).is_some(), ">0 应打印");
        assert_eq!(REPLY_PENDING_MAX.load(Ordering::Relaxed), 9);
        assert_eq!(
            REPLY_TABLE_MAX.load(Ordering::Relaxed),
            5,
            "更新 pending 不得碰 table（串源 ⇒ 本用例红）"
        );
    }

    /// **事件排水两个计数**（卡 `openmir2-tick-starvation`）：
    /// - 退化形态「空集」（0 次调用）：两个计数都不变、不打印；
    /// - `drain_events_drained` 每次调用严格 +1，且从不打印（打印由汇总行承担）；
    /// - `drain_budget_hit` 按 [`PRINT_EVERY`] 节流：任意连续 `PRINT_EVERY` 次里恰好一行
    ///   （与起始相位无关），即预算每轮触达也不会逐轮刷屏。
    #[test]
    fn drain_counters_count_and_throttle() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 退化形态：不调用 ⇒ 读数不变（任何「初始化即非零」的接线都会在这里露馅）。
        let before_drained = DRAIN_EVENTS_DRAINED.load(Ordering::Relaxed);
        let before_hit = DRAIN_BUDGET_HIT.load(Ordering::Relaxed);
        assert_eq!(DRAIN_EVENTS_DRAINED.load(Ordering::Relaxed), before_drained);
        assert_eq!(DRAIN_BUDGET_HIT.load(Ordering::Relaxed), before_hit);

        // 单条 +1（不打印：函数返回 ()，没有日志出口）。
        record_drain_event_drained();
        assert_eq!(
            DRAIN_EVENTS_DRAINED.load(Ordering::Relaxed),
            before_drained + 1,
            "每取走一条必须 +1"
        );

        // 节流：连续 PRINT_EVERY 次里恰好一次返回汇总行。
        let mut printed = 0;
        for _ in 0..PRINT_EVERY {
            if record_drain_budget_hit().is_some() {
                printed += 1;
            }
        }
        assert_eq!(printed, 1, "每 {PRINT_EVERY} 次截断只许一行");
        assert_eq!(
            DRAIN_BUDGET_HIT.load(Ordering::Relaxed),
            before_hit + PRINT_EVERY,
            "每次截断都必须计数（打印可以节流，计数不能）"
        );
    }

    /// **停止排水时刻回填**（卡 `openmir2-drain-stopped-event`）：未记录时是 -1；记录后
    /// `summary_line()` 带同一 ms 值；再记录覆盖为最新一次（后到者覆盖）。
    /// 变异：把 setter 改成空实现 ⇒ 第一段仍绿、第二段红。
    #[test]
    fn drain_stopped_ms_is_backfilled_into_summary() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(
            summary_line().contains("drain_stopped_ms=-1"),
            "默认必须是 -1"
        );
        record_drain_stopped_ms(1_791_000_000_123);
        assert!(
            summary_line().contains("drain_stopped_ms=1791000000123"),
            "必须回填记录值"
        );
        record_drain_stopped_ms(1_791_000_000_456);
        assert!(
            summary_line().contains("drain_stopped_ms=1791000000456"),
            "后到者覆盖"
        );
    }

    /// **RAII 守卫**：没 `set` 就 Drop ⇒ `exit_total` 与 `Uncounted` 各 +1；`set` 过 ⇒ 只 +total。
    /// 这保证「漏标路径」一定可见（删掉 Drop 里的计数 ⇒ 本用例红）。
    #[test]
    fn exit_guard_counts_and_flags_unlabelled() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let before_total = LOGON_HANDLER_EXIT_TOTAL.load(Ordering::Relaxed);
        let before_unc = LOGON_EXIT_UNCOUNTED.load(Ordering::Relaxed);
        {
            let _guard = LogonExitGuard::new();
        }
        assert_eq!(
            LOGON_HANDLER_EXIT_TOTAL.load(Ordering::Relaxed),
            before_total + 1
        );
        assert_eq!(
            LOGON_EXIT_UNCOUNTED.load(Ordering::Relaxed),
            before_unc + 1,
            "未标注必须计入 Uncounted"
        );
        {
            let mut guard = LogonExitGuard::new();
            guard.set(LogonExitReason::Success);
        }
        assert_eq!(
            LOGON_HANDLER_EXIT_TOTAL.load(Ordering::Relaxed),
            before_total + 2
        );
        assert_eq!(
            LOGON_EXIT_UNCOUNTED.load(Ordering::Relaxed),
            before_unc + 1,
            "标注过的出口不得计入 Uncounted"
        );
    }

    /// **在飞量 = enter − exit_total / stored − consumed**：直接是差值（删掉减法或写死 0 ⇒ 红）。
    #[test]
    fn in_flight_is_derived_from_counters() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        LOGON_HANDLER_ENTER.store(10, Ordering::Relaxed);
        LOGON_HANDLER_EXIT_TOTAL.store(7, Ordering::Relaxed);
        assert_eq!(
            logon_in_flight(),
            3,
            "logon_in_flight 必须是 enter − exit_total"
        );
        REPLY_STORED.store(5, Ordering::Relaxed);
        REPLY_CONSUMED.store(2, Ordering::Relaxed);
        REPLY_DROPPED_ABANDONED_SWEPT.store(0, Ordering::Relaxed);
        assert_eq!(
            reply_in_flight(),
            3,
            "reply_in_flight 必须是 stored − consumed − dropped_abandoned_swept"
        );
        REPLY_DROPPED_ABANDONED_SWEPT.store(1, Ordering::Relaxed);
        assert_eq!(
            reply_in_flight(),
            2,
            "扫表丢弃的条目不算在飞（stored − consumed − swept）"
        );
        // 复位，别污染其它用例
        LOGON_HANDLER_ENTER.store(0, Ordering::Relaxed);
        LOGON_HANDLER_EXIT_TOTAL.store(0, Ordering::Relaxed);
        REPLY_STORED.store(0, Ordering::Relaxed);
        REPLY_CONSUMED.store(0, Ordering::Relaxed);
        REPLY_DROPPED_ABANDONED_SWEPT.store(0, Ordering::Relaxed);
    }

    /// **终值行只打一次**：第一次 `Some`、第二次 `None`（改成恒返回 ⇒ 红）。
    #[test]
    fn final_line_once_emits_exactly_once() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_final_line_once_for_tests();
        let first = final_line_once();
        assert!(first.is_some(), "首次调用必须返回终值行");
        assert!(first.unwrap().starts_with("ENTRY_TELEMETRY svc=game-svr "));
        assert!(
            final_line_once().is_none(),
            "第二次及以后必须为 None（只打一条）"
        );
    }

    /// **峰值在增量处采样**：enter 之后 `logon_in_flight_max` 必须跟上（只在排水后采样会漏 ⇒ 红）。
    #[test]
    fn in_flight_max_updates_on_enter() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        LOGON_HANDLER_ENTER.store(0, Ordering::Relaxed);
        LOGON_HANDLER_EXIT_TOTAL.store(0, Ordering::Relaxed);
        LOGON_IN_FLIGHT_MAX.store(0, Ordering::Relaxed);
        let _ = record_logon_handler_enter();
        let _ = record_logon_handler_enter();
        LOGON_HANDLER_EXIT_TOTAL.fetch_add(1, Ordering::Relaxed);
        assert!(
            LOGON_IN_FLIGHT_MAX.load(Ordering::Relaxed) >= 2,
            "峰值必须 ≥ 增量处观测到的在飞数"
        );
        LOGON_HANDLER_ENTER.store(0, Ordering::Relaxed);
        LOGON_HANDLER_EXIT_TOTAL.store(0, Ordering::Relaxed);
        LOGON_IN_FLIGHT_MAX.store(0, Ordering::Relaxed);
    }

    /// 关服残留记账：`record_reply_dropped_at_shutdown(n)` 写入后汇总行必须带该值。
    #[test]
    fn reply_dropped_at_shutdown_is_recorded() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        record_reply_dropped_at_shutdown(48);
        let line = summary_line();
        assert!(line.contains("reply_dropped_at_shutdown=48"), "{line}");
        record_reply_dropped_at_shutdown(0);
    }

    /// **唯一记账出口**：终值行生成时若仍有残留，必须把快照写进 `reply_dropped_at_shutdown`，
    /// 且终值行带该字段（删记账 ⇒ 红；把记账移到某一条路径上 ⇒ 其它路径的用例红）。
    #[test]
    fn final_line_accounts_leftover_replies() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_final_line_once_for_tests();
        REPLY_STORED.store(3, Ordering::Relaxed);
        REPLY_CONSUMED.store(0, Ordering::Relaxed);
        REPLY_DROPPED_ABANDONED_SWEPT.store(0, Ordering::Relaxed);
        REPLY_DROPPED_AT_SHUTDOWN.store(0, Ordering::Relaxed);
        let line = final_line_once().expect("终值行");
        assert!(
            line.contains("reply_dropped_at_shutdown=3"),
            "终值行必须带残留记账字段: {line}"
        );
        REPLY_STORED.store(0, Ordering::Relaxed);
        REPLY_CONSUMED.store(0, Ordering::Relaxed);
        REPLY_DROPPED_ABANDONED_SWEPT.store(0, Ordering::Relaxed);
        REPLY_DROPPED_AT_SHUTDOWN.store(0, Ordering::Relaxed);
        reset_final_line_once_for_tests();
    }

    /// 三个计数器互相独立：动一个不许动另一个（同族「删任一计数 ⇒ 对应断言红」的前提）。
    #[test]
    fn counters_are_independent() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let a = LOGON_FRAMES_SEEN.load(Ordering::Relaxed);
        let b = ENTER_ATTEMPT.load(Ordering::Relaxed);
        let c = ENTER_OK.load(Ordering::Relaxed);
        let _ = record_attempt();
        assert_eq!(
            LOGON_FRAMES_SEEN.load(Ordering::Relaxed),
            a,
            "attempt 不得动 logon"
        );
        assert_eq!(ENTER_ATTEMPT.load(Ordering::Relaxed), b + 1);
        assert_eq!(ENTER_OK.load(Ordering::Relaxed), c, "attempt 不得动 ok");
    }

    /// 卡 `openmir2-missing-socket-warn-storm` 牙①：**同一死槽连发 10,000 帧** ⇒
    /// 生产路径只在该函数返回 `true` 时打 WRN ⇒ **恰 1 条 WRN**；
    /// 计数**恰好 +10,000**（节流只压日志，不能压计数）。
    ///
    /// 退化形态（空输入）：先断言 0 次调用不改计数，再开始循环（本用例内也覆盖「空集」）。
    /// 变异：删掉 `HashSet::insert` 的返回值判断（恒 `true`）⇒ `firsts == 1` 红；
    /// 把计数改成只在 `true` 时 +1 ⇒ `before + 10_000` 红。
    #[test]
    fn dead_socket_warns_once_but_counts_every_drop() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_dead_socket_state_for_tests();
        let before = DOWNLINK_DEAD_SOCKET_TOTAL.load(Ordering::Relaxed);
        // 空集形态：一次落空都没有 ⇒ 读数不变。
        assert_eq!(DOWNLINK_DEAD_SOCKET_TOTAL.load(Ordering::Relaxed), before);
        let mut firsts = 0u64;
        for _ in 0..10_000 {
            if record_downlink_dead_socket(3, 77) {
                firsts += 1;
            }
        }
        assert_eq!(
            firsts, 1,
            "同一 (网关线号, socket) 只许首告警一次（10,000 帧必须仍是 1 条 WRN）"
        );
        assert_eq!(
            DOWNLINK_DEAD_SOCKET_TOTAL.load(Ordering::Relaxed),
            before + 10_000,
            "计数必须逐帧 +1，不受告警节流影响"
        );
    }

    /// 牙②：**10 个不同死槽各 1 帧** ⇒ 10 条 WRN、计数 +10（不是全局只告警一次）；
    /// 且键含**网关线号**——另一条网关线上的同号 socket 是新会话，必须各自告警。
    #[test]
    fn distinct_dead_sockets_each_warn_once_and_key_includes_gate_line() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_dead_socket_state_for_tests();
        let before = DOWNLINK_DEAD_SOCKET_TOTAL.load(Ordering::Relaxed);
        let mut firsts = 0u64;
        for socket in 0..10 {
            if record_downlink_dead_socket(0, 1_000 + socket) {
                firsts += 1;
            }
        }
        assert_eq!(firsts, 10, "10 个不同死槽必须各告警一次");
        assert_eq!(
            DOWNLINK_DEAD_SOCKET_TOTAL.load(Ordering::Relaxed),
            before + 10
        );
        assert!(
            record_downlink_dead_socket(1, 1_000),
            "键必须含网关线号：另一条线的同号 socket 是新会话，仍须首告警"
        );
        assert_eq!(
            DOWNLINK_DEAD_SOCKET_TOTAL.load(Ordering::Relaxed),
            before + 11
        );
    }

    /// 后续落空**按秒聚合**：1s 内只出 1 行（行内带被抑制条数），满 1s 再出 1 行；
    /// 聚合行是独立 `ENTRY_TELEMETRY` 行，不冒充 WRN（牙①的「恰 1 条 WRN」不受影响）。
    #[test]
    fn suppressed_dead_sockets_aggregate_at_most_once_per_second() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_dead_socket_state_for_tests();
        // 首次告警不计入抑制量。
        assert!(record_downlink_dead_socket(0, 5));
        let first = aggregate_downlink_dead_socket(10_000).expect("首次聚合行");
        assert!(
            first.contains("suppressed=1"),
            "首行带本窗口被抑制条数: {first}"
        );
        for i in 1..1_000 {
            assert!(
                aggregate_downlink_dead_socket(10_000 + i).is_none(),
                "1s 窗口内不得再出行（i={i}）"
            );
        }
        // 窗口内共 1 + 999 次抑制调用；满 1s 的这一次触发第二行，swap 前已含本次。
        let next = aggregate_downlink_dead_socket(11_001).expect("满 1s 必须出行");
        assert!(
            next.contains("suppressed=1000"),
            "第二行必须带整秒窗口的抑制条数: {next}"
        );
    }

    /// 卡 `openmir2-missing-socket-warn-storm` P1 返工牙：**聚合行不得顶掉终值行**。
    ///
    /// 项目口径「日志里最后一条 `ENTRY_TELEMETRY` 行 = 终值」（舰队归档/停止脚本与窗口复核
    /// 都取它）。构造「先打汇总行、再触发一次聚合行」的日志序列，按同一口径取最后一条
    /// `ENTRY_TELEMETRY` 行：必须仍是汇总行（带 `logon_frames_seen=`），聚合行只能有自己的
    /// 独立前缀。
    ///
    /// 变异：把聚合行前缀改回 `ENTRY_TELEMETRY` ⇒ 最后一条 `ENTRY_TELEMETRY` 行变成聚合行，
    /// `logon_frames_seen=` 缺失 ⇒ 本用例红。
    #[test]
    fn aggregate_line_does_not_shadow_last_entry_telemetry_line() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_dead_socket_state_for_tests();
        let summary = summary_line();
        assert!(
            summary.starts_with("ENTRY_TELEMETRY svc=game-svr "),
            "前提：汇总行必须以 ENTRY_TELEMETRY 开头: {summary}"
        );
        // 风暴发生在窗口末段：汇总行之后紧跟聚合行是常态。
        let agg = aggregate_downlink_dead_socket(10_000).expect("首次聚合行");
        assert!(
            !agg.starts_with("ENTRY_TELEMETRY"),
            "聚合行不得复用 ENTRY_TELEMETRY 前缀（会顶掉终值行）: {agg}"
        );
        assert!(
            agg.starts_with("DOWNLINK_DEAD_SOCKET_AGG "),
            "聚合行必须用独立前缀: {agg}"
        );
        // 按舰队口径取「最后一条 ENTRY_TELEMETRY 行」。
        let lines = [summary, agg];
        let last_entry_line = lines
            .iter()
            .rev()
            .find(|l| l.starts_with("ENTRY_TELEMETRY"))
            .expect("日志里必须有 ENTRY_TELEMETRY 终值行");
        assert!(
            last_entry_line.contains("logon_frames_seen="),
            "最后一条 ENTRY_TELEMETRY 行必须仍是汇总终值（聚合行顶掉 ⇒ 缺 logon_frames_seen=）: {last_entry_line}"
        );
    }
}

#[cfg(test)]
mod close_attr_tests {
    //! 卡 `openmir2-session-close-attribution`：svr 侧计数与汇总行牙。
    use super::*;

    /// 五类各一次 ⇒ 各桶 +1、Σ == 总数；unknown 不被顺带 bump。
    ///
    /// 变异：把 `record_close` 的 `reason.slot()` 写死 ⇒ 分类或合计对不上 ⇒ 红。
    #[test]
    fn five_reasons_each_count_once_and_sum_to_total() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let before = close_snapshot();
        for reason in [
            CloseReason::ClientFin,
            CloseReason::ServerKick,
            CloseReason::Tombstone,
            CloseReason::Timeout,
            CloseReason::Error,
        ] {
            let _ = record_close(reason, None);
        }
        let after = close_snapshot();
        assert_eq!(after.total - before.total, 5);
        for reason in [
            CloseReason::ClientFin,
            CloseReason::ServerKick,
            CloseReason::Tombstone,
            CloseReason::Timeout,
            CloseReason::Error,
        ] {
            assert_eq!(
                after.count(reason) - before.count(reason),
                1,
                "{} 必须恰 +1",
                reason.name()
            );
        }
        assert_eq!(
            after.sum_reasons() - before.sum_reasons(),
            after.total - before.total,
            "Σ各原因 != 拆除总数"
        );
        assert_eq!(
            after.count(CloseReason::Unknown),
            before.count(CloseReason::Unknown)
        );
    }

    /// 汇总行必须带拆除归因字段（缺字段 = 窗口读数时看不出是 0 还是没接）。
    #[test]
    fn summary_line_carries_close_attribution_fields() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let line = summary_line();
        for key in [
            "close_total=",
            "close_breakdown[client_fin=",
            "server_kick=",
            "tombstone=",
            "timeout=",
            "error=",
            "unknown=",
            "reject_login=",
            "close_identity=",
            "close_errno=[",
        ] {
            assert!(line.contains(key), "汇总行缺字段 {key}: {line}");
        }
        assert!(
            line.contains("close_identity=ok"),
            "恒等式正常时必须显式写 ok: {line}"
        );
        assert!(line.starts_with("ENTRY_TELEMETRY svc=game-svr "), "{line}");
    }

    /// 每会话行字段固定；`sid` 未知时写 `-`（与 gate 侧同字段名）。
    #[test]
    fn session_line_fields_are_unified() {
        let line = session_close_line(
            1_700_000_000_000,
            3,
            4242,
            None,
            "chr1",
            CloseReason::Unknown,
            None,
        );
        for key in [
            "SESSION_CLOSE ",
            "svc=game-svr",
            "gate_line=3",
            "socket=4242",
            "sid=-",
            "cause=unknown",
            "errno=-",
        ] {
            assert!(line.contains(key), "拆除行缺字段 {key}: {line}");
        }
        let with_sid = session_close_line(1, 0, 1, Some(7), "", CloseReason::ServerKick, Some(9));
        assert!(with_sid.contains("sid=7"), "{with_sid}");
        assert!(with_sid.contains("errno=9"), "{with_sid}");
    }

    /// errno 桶必须带数值（本侧虽不产生 error，但共享契约要成立）。
    #[test]
    fn errno_bucket_carries_value() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let before = close_snapshot();
        let _ = record_close(CloseReason::Error, Some(10054));
        let after = close_snapshot();
        let got = |s: &CloseSnapshot| {
            s.errno
                .iter()
                .find(|(c, _)| *c == 10054)
                .map_or(0, |(_, n)| *n)
        };
        assert_eq!(got(&after) - got(&before), 1);
        assert!(close_summary_fragment().contains("10054:"));
    }

    // ---- 卡 `openmir2-fetch-read-trace`：读侧轨迹的牙（合成队列驱动，不依赖网络/真机） ----

    /// 默认关：开关关闭时 `on_read/on_wait` 恒 `None`，一条日志都不出。
    #[test]
    fn fetch_read_trace_disabled_emits_nothing() {
        let mut t = FetchReadTrace::with_enabled(1, false);
        assert!(!t.enabled());
        assert_eq!(t.on_read(1_000, 7, 512, &[1], 0), None);
        assert_eq!(t.on_wait(1_000, 7), None);
        assert_eq!(t.take_stats(), None);
        assert_eq!(t.diagnosis(), ReadPacing::Inconclusive);
    }

    /// 牙①：合成队列一次性注入 10 帧（无 sleep）⇒ 10 行全落**同一 tick**、
    /// `ready=1`/`gap_ms=0`，判别 = `DrainedInBurst`。
    #[test]
    fn fetch_read_trace_ten_frames_same_tick_all_drained() {
        let mut t = FetchReadTrace::with_enabled(9, true);
        let mut lines = Vec::new();
        for k in 0..10_i32 {
            let qid: i32 = k + 1;
            let line = t
                .on_read(5_000, 42, 128, &[qid], 0)
                .expect("开关打开必须出轨迹行");
            lines.push(line);
        }
        assert_eq!(lines.len(), 10);
        for line in &lines {
            assert!(line.starts_with("FRT_READ conn=9 "), "{line}");
            assert!(line.contains("tick=42"), "必须全部落在同一 tick: {line}");
            assert!(line.contains("ready=1"), "{line}");
            assert!(line.contains("gap_ms=0"), "{line}");
            assert!(line.contains("wait_ms=0"), "{line}");
        }
        assert!(lines[0].contains("qids=1"), "{}", lines[0]);
        assert!(lines[9].contains("qids=10"), "{}", lines[9]);
        assert_eq!(t.diagnosis(), ReadPacing::DrainedInBurst);
    }

    /// 牙②：合成「隔 94ms 才取一帧、但取时数据已就绪（wait=0）」⇒ 判别 = `SchedulerPaced`
    /// （= G 窗待验证的假设形态：数据在 socket 里等读任务，而不是网络慢）。
    #[test]
    fn fetch_read_trace_94ms_ready_frames_classify_scheduler_paced() {
        let mut t = FetchReadTrace::with_enabled(3, true);
        for (k, tick) in (0..10_i32).zip(0..10_u64) {
            let now = 10_000_i64 + i64::from(k) * 94;
            let qid: i32 = 100 + k;
            t.on_read(now, tick, 256, &[qid], 0)
                .expect("开关打开必须出轨迹行");
        }
        assert_eq!(t.diagnosis(), ReadPacing::SchedulerPaced);
    }

    /// 牙③：合成「每次都要等 5s（wait_ms>0）」+ 空转 ⇒ 判别 = `SocketEmpty`
    /// （= 链路真停/超长空窗；判定用非 ready 正间隔**中位**，单条 146s 毛刺不翻面）。
    /// 空转行计数必须逐次递增。
    #[test]
    fn fetch_read_trace_blocked_reads_classify_socket_empty() {
        let mut t = FetchReadTrace::with_enabled(4, true);
        for k in 0..10 {
            let now = 20_000 + k * 5_000;
            let wait = t.on_wait(now, 1).expect("开关打开必须出空转行");
            assert!(wait.contains("FRT_WAIT conn=4 "), "{wait}");
            assert!(
                wait.contains(&format!("idle_waits={}", k + 1)),
                "空转计数必须逐次递增: {wait}"
            );
            t.on_read(now + 5_000, 1, 64, &[1], 5_000)
                .expect("开关打开必须出轨迹行");
        }
        assert_eq!(t.diagnosis(), ReadPacing::SocketEmpty);
    }

    /// 牙④（G 窗画像）：一条取档应答 = 3 块（首块 wait≈90ms、后两块 ready）⇒
    /// 判别 = `ProducerPaced`（生产端节拍），**不是** `SchedulerPaced` 也不是 `SocketEmpty`。
    /// 旧实现（对全部正间隔取中位 ⇒ 90 ≥ 20）会给 `SchedulerPaced`；本牙钉住新口径。
    #[test]
    fn fetch_read_trace_producer_paced_three_chunk_replies() {
        let mut t = FetchReadTrace::with_enabled(5, true);
        for k in 0..10_i64 {
            let now = 1_000 + k * 90;
            t.on_read(now, u64::try_from(k).expect("k>=0"), 4_096, &[], 90)
                .expect("开关打开必须出轨迹行");
            t.on_read(now, u64::try_from(k).expect("k>=0"), 4_096, &[], 0)
                .expect("开关打开必须出轨迹行");
            t.on_read(now, u64::try_from(k).expect("k>=0"), 2_122, &[1], 0)
                .expect("开关打开必须出轨迹行");
        }
        assert_eq!(t.diagnosis(), ReadPacing::ProducerPaced);
    }

    /// 牙⑤（1d 指出的三态缺口）：尾部 200 读 ready 占比 45%（90 ready / 110 非 ready）、
    /// 非 ready 正间隔中位 88ms、含一条 146743ms 空窗极值 ⇒ `ProducerPaced`。
    /// 旧实现按 ready 占比 <50% 会给 `SocketEmpty`；本牙钉住「中位数不被单条极值带跑」。
    #[test]
    fn fetch_read_trace_tail_window_nonready_majority_is_producer_paced() {
        let mut samples: Vec<(i64, i64)> = Vec::new();
        for _ in 0..90 {
            samples.push((1, 0));
        }
        for _ in 0..109 {
            samples.push((88, 88));
        }
        samples.push((146_743, 146_742));
        assert_eq!(samples.len(), 200);
        assert_eq!(classify_read_pacing(&samples), ReadPacing::ProducerPaced);
        let st = read_trace_stats(&samples);
        assert_eq!(st.ready_n, 90);
        assert_eq!(st.nonready_n, 110);
        assert_eq!(st.ready_gap_max, 1);
        assert_eq!(st.nonready_gap_p50, 88);
        assert_eq!(st.nonready_gap_max, 146_743);
        assert_eq!(st.verdict, ReadPacing::ProducerPaced);
    }

    /// 牙⑥a：ready 大间隔**占比居中**（10/20 = 50%）也要判 `SchedulerPaced`：
    /// 把 1/10 阈值向上变异（如 ≥9/10）时本牙必须变红（阈值收紧的变异臂）。
    #[test]
    fn fetch_read_trace_scheduler_paced_ratio_between_thresholds() {
        let mut samples: Vec<(i64, i64)> = Vec::new();
        for _ in 0..10 {
            samples.push((90, 0));
        }
        for _ in 0..10 {
            samples.push((0, 0));
        }
        assert_eq!(classify_read_pacing(&samples), ReadPacing::SchedulerPaced);
    }

    /// 牙⑥：三态两两可分 —— 同一「非 ready 有节拍」样本注入 ready 大间隔 ⇒ `SchedulerPaced`；
    /// 非 ready 中位拉长到 5s ⇒ `SocketEmpty`；间隔全 0 ⇒ `DrainedInBurst`。
    #[test]
    fn fetch_read_trace_three_states_mutually_exclusive() {
        let paced: Vec<(i64, i64)> = (0..30).map(|_| (88, 88)).collect();
        assert_eq!(classify_read_pacing(&paced), ReadPacing::ProducerPaced);

        let scheduled: Vec<(i64, i64)> = (0..30).map(|_| (90, 0)).collect();
        assert_eq!(classify_read_pacing(&scheduled), ReadPacing::SchedulerPaced);

        let stalled: Vec<(i64, i64)> = (0..30).map(|_| (5_000, 5_000)).collect();
        assert_eq!(classify_read_pacing(&stalled), ReadPacing::SocketEmpty);

        let burst: Vec<(i64, i64)> = (0..30).map(|_| (0, 0)).collect();
        assert_eq!(classify_read_pacing(&burst), ReadPacing::DrainedInBurst);

        let states = [
            classify_read_pacing(&paced),
            classify_read_pacing(&scheduled),
            classify_read_pacing(&stalled),
            classify_read_pacing(&burst),
        ];
        for (i, a) in states.iter().enumerate() {
            for b in &states[(i + 1)..] {
                assert_ne!(*a, *b, "四态必须两两可分");
            }
        }
    }

    /// 牙⑦：`FRT_STATS` 每 200 条输出一次（分层统计 + 结论拼写稳定），取走即清。
    #[test]
    fn fetch_read_trace_stats_line_periodic() {
        let mut t = FetchReadTrace::with_enabled(6, true);
        for k in 0..200_i64 {
            t.on_read(5_000 + k, 9, 128, &[], 0)
                .expect("开关打开必须出轨迹行");
            let stats = t.take_stats();
            if k < 199 {
                assert_eq!(stats, None, "未满 200 条不得出统计行");
            } else {
                let line = stats.expect("第 200 条必须出 FRT_STATS");
                assert!(line.starts_with("FRT_STATS conn=6 seq=200 "), "{line}");
                assert!(line.contains("n=200 ready_n=200 nonready_n=0"), "{line}");
                assert!(line.contains("ready_gap_p50=1 ready_gap_max=1"), "{line}");
                assert!(line.contains("verdict=DrainedInBurst"), "{line}");
            }
        }
        assert_eq!(t.take_stats(), None, "取走即清");
        assert_eq!(t.diagnosis(), ReadPacing::DrainedInBurst);
    }

    /// 判别的边界：样本不足（<8）⇒ `Inconclusive`，不硬判。
    #[test]
    fn fetch_read_trace_too_few_samples_inconclusive() {
        let samples: Vec<(i64, i64)> = (0..7).map(|_| (0, 0)).collect();
        assert_eq!(classify_read_pacing(&samples), ReadPacing::Inconclusive);
        let eight: Vec<(i64, i64)> = (0..8).map(|_| (0, 0)).collect();
        assert_eq!(classify_read_pacing(&eight), ReadPacing::DrainedInBurst);
    }

    /// T-342 LR-6（关服口径）：`reply_dropped_at_shutdown` 只计表内活跃残留
    /// （`stored − consumed − swept`）；abandoned late 已单独计数，不得混入 shutdown 值。
    #[test]
    fn t342_lr6_shutdown_counts_only_active_table_residue() {
        use std::sync::atomic::Ordering;
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_final_line_once_for_tests();
        REPLY_STORED.store(1, Ordering::Relaxed); // 1 条活跃在表
        REPLY_CONSUMED.store(0, Ordering::Relaxed);
        REPLY_DROPPED_ABANDONED_SWEPT.store(0, Ordering::Relaxed);
        REPLY_DROPPED_ABANDONED_LATE.store(1, Ordering::Relaxed); // 1 条 abandoned late（不在表）
        REPLY_DROPPED_AT_SHUTDOWN.store(0, Ordering::Relaxed);
        let line = final_line_once().expect("终值行");
        assert!(line.contains("reply_in_flight=1"), "{line}");
        assert!(
            line.contains("reply_dropped_at_shutdown=1"),
            "abandoned late 不得计入 shutdown 值: {line}"
        );
        assert!(
            line.contains("reply_dropped_abandoned_late=1"),
            "终值行必须带 abandoned late 列: {line}"
        );
        REPLY_STORED.store(0, Ordering::Relaxed);
        REPLY_DROPPED_ABANDONED_LATE.store(0, Ordering::Relaxed);
        REPLY_DROPPED_AT_SHUTDOWN.store(0, Ordering::Relaxed);
        reset_final_line_once_for_tests();
    }
}
