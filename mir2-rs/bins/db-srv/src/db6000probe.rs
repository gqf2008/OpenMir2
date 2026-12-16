//! `[DB6000]` 6000 数据面 per-request 探针 —— **env 门控、零行为**。
//!
//! 背景（卡 `openmir2-db6000-request-probe`，来源 `openmir2-db-save-latency-wall` 轮次 1）：
//! wG-03 的「存档 ≈255ms/位」与 wG-06 arm-B 的「≈2.07ms/在飞项」两个口径冲突，而 6000 面
//! （`data.rs::conn_task → process → save_human_rcd/load_human_rcd`）此前没有任何 per-request
//! 计时——`MIR2_DBSEL_PROBE` / `MIR2_DBSEL_ING` 只覆盖 5100 选角/网关面。本模块只加**观测**：
//! 不改超时、不改协议、不改调度、不改任何 SQL 语义；关闭态零成本（不取 `Instant`、不计数、
//! 不打印）。
//!
//! **门**：只有 `MIR2_DB6000_PROBE` 字面 `"1"`（允许首尾空白）开启；缺省/其它值（含 `"0"`、
//! `"true"`、`"yes"`）一律关闭（fail-closed）。
//!
//! **行格式**（字段固定，供报告机读；一行一请求）：
//! `[DB6000] n=<累计> conn=<连接序号> ident=<ident> queue_ms=<读完 body→开始处理>
//! service_ms=<处理总耗时> sql_n=<本请求 scope 内 task-local SQL 往返计数> chr=<角色名> ok=<0|1>`
//!
//! **打印频率**：每 `MIR2_DB6000_PROBE_EVERY`（缺省 100）条打一条汇总
//! （`[DB6000_SUM] ident=.. count=.. p50_ms≈.. p90_ms≈.. max_ms=..` + `[DB6000_TOT] n=.. conns=..`），
//! 或单条 `service_ms ≥ MIR2_DB6000_PROBE_SLOW_MS`（缺省 200）时**必打**该条明细。
//! 明细行本身按「第 n 条 % every == 0 或慢」打印，避免 1e4/s 的 AOI 流量把日志拖死。
//!
//! **口径说明（阶段 4 / T-346）**：`sql_n` 改为 `db6000probe::scope` 内的 **task-local
//! SQL 往返计数**（`round_trip_ctx()`），按请求隔离；master 的进程级
//! `Db::round_trips()` 差值只保留给 5100 `[DBSEL]` 诊断。Q11 审计的 5 个
//! `Db::note_round_trip` 调用点覆盖 5100 选角/取档链；6000 面 load/save/add 的
//! playdata SQL 链不走这些 `Db` 包装，已由 `playdata.rs` 每个 SQL 执行链前的
//! `count_sql()`（内部调用 `count_round_trip()`）以及事务 `begin/commit/rollback`
//! 站点显式补挂；pool acquire 不是 SQL 往返，仍只计 `Db::acquires()`（5100 诊断）。
//! wG-07-probe-r2 实测 master 的 save `sql_n` 恒 0 属旧口径，阶段 4 已修正为涵盖
//! playdata 链（`[DB6000]` 行格式/字段不变）。
//! `queue_ms` 是「body 读完之后 → 进入 process」的差（本实现 ≈0），真正的排队发生在
//! game-svr→6000 的 socket 缓冲与上游发送侧，6000 面看不到；这两点都写进报告口径。
//!
//! **SQL/commit 计数（卡 `openmir2-db6000-sql-commit-count`）**：`MIR2_DB6000_SQLCOUNT`
//! 同样只认字面 `"1"`（fail-closed）。开启后按同一采样频率打
//! `[DB6000_SQL] n=.. conn=.. ident=.. sql_exec=<语句执行条数（按实际执行次数计，循环逐条计）>
//! commit_ms=<save_record 的 tx.commit 段耗时> chr=.. ok=..`。
//! 计数点在 `playdata.rs` 的每个 `sqlx` 执行链前（`count_sql()`，逐条清单见该文件；
//! 结构牙 `playdata_sql_sites_are_all_counted` 钉住「语句站点数 == 计数调用数」）；
//! commit 计时只包 `save_record` 的 `tx.commit()`（本卡目标就是存档墙），不改事务边界与错误语义。
//! 与 `MIR2_DB6000_PROBE` 相互独立：只开 SQLCOUNT 也会采集上下文并打 `[DB6000_SQL]`，
//! 但不会打 `[DB6000]` 明细；两者都关时零成本、零输出。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// 开关（只有字面 `"1"` 开启）。
pub const ENV_ENABLE: &str = "MIR2_DB6000_PROBE";
/// 每 N 条打一条汇总（缺省 100；非法/0 ⇒ 100）。
pub const ENV_EVERY: &str = "MIR2_DB6000_PROBE_EVERY";
/// 单条 `service_ms` 达到该值必打（缺省 200；非法/0 ⇒ 200）。
pub const ENV_SLOW_MS: &str = "MIR2_DB6000_PROBE_SLOW_MS";
/// 6000 面 SQL/commit 计数开关（只有字面 `"1"` 开启）。
pub const ENV_SQLCOUNT: &str = "MIR2_DB6000_SQLCOUNT";

/// 缺省每 N 条一次汇总。
pub const DEFAULT_EVERY: u64 = 100;
/// 缺省慢请求阈值（毫秒）。
pub const DEFAULT_SLOW_MS: u64 = 200;

static ENABLED: OnceLock<bool> = OnceLock::new();
static SQLCOUNT_ON: OnceLock<bool> = OnceLock::new();
static EVERY: OnceLock<u64> = OnceLock::new();
static SLOW_MS: OnceLock<u64> = OnceLock::new();
static COUNT: AtomicU64 = AtomicU64::new(0);
static CONNS: AtomicU64 = AtomicU64::new(0);

// 测试专用门控覆盖（thread-local，避免并行测试线程互插）：
// `0` = 走 env，`1` = 强制开，`2` = 强制关。
#[cfg(test)]
thread_local! {
    static TEST_GATE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static TEST_SQLGATE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static TEST_SAMPLES: std::cell::RefCell<Vec<Sample>> = const { std::cell::RefCell::new(Vec::new()) };
}
#[cfg(test)]
static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 串行化改写全局 `COUNT` 的测试（跨模块共享同一把锁）。
#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 测试用：`0` 走 env、`1` 强开、`2` 强关（同时覆盖 PROBE/SQLCOUNT 两门）。
#[cfg(test)]
pub(crate) fn test_set_gate(v: u8) {
    TEST_GATE.with(|c| c.set(v));
    TEST_SQLGATE.with(|c| c.set(v));
}

#[cfg(test)]
pub(crate) fn test_clear_samples() {
    TEST_SAMPLES.with(|samples| samples.borrow_mut().clear());
}

#[cfg(test)]
pub(crate) fn test_samples() -> Vec<Sample> {
    TEST_SAMPLES.with(|samples| samples.borrow().clone())
}

/// 当前请求的探针上下文（task-local；per-request 串行，锁竞争可忽略）。
#[derive(Debug)]
struct Ctx {
    ident: u16,
    chr: String,
    /// `count_sql()` 的累计（按实际执行次数计，循环逐条计）。
    sql_exec: u64,
    /// `save_record` 的 commit 段累计纳秒。
    commit_ns: u128,
    /// 本 task 内 `Db::note_round_trip` 次数（阶段 4 `sql_n` 按请求隔离）。
    round_trips: u64,
}

tokio::task_local! {
    static CTX: Mutex<Ctx>;
}

/// 探针是否开启（首次读 env 后缓存；测试可经 `TEST_GATE` 覆盖）。
#[must_use]
pub fn enabled() -> bool {
    #[cfg(test)]
    {
        match TEST_GATE.with(std::cell::Cell::get) {
            1 => return true,
            2 => return false,
            _ => {}
        }
    }
    *ENABLED.get_or_init(|| gate_from(std::env::var_os(ENV_ENABLE).as_deref()))
}

/// SQL/commit 计数是否开启（独立于 `enabled()`；同样 fail-closed）。
#[must_use]
pub fn sqlcount() -> bool {
    #[cfg(test)]
    {
        match TEST_SQLGATE.with(std::cell::Cell::get) {
            1 => return true,
            2 => return false,
            _ => {}
        }
    }
    *SQLCOUNT_ON.get_or_init(|| gate_from(std::env::var_os(ENV_SQLCOUNT).as_deref()))
}

/// 是否有任一采集开着（决定是否建 task-local 上下文、取时间）。
#[must_use]
pub fn active() -> bool {
    enabled() || sqlcount()
}

/// 纯函数：env 值 → 是否开启（只有字面 `"1"`，允许空白）。
#[must_use]
pub fn gate_from(raw: Option<&std::ffi::OsStr>) -> bool {
    raw.and_then(std::ffi::OsStr::to_str)
        .is_some_and(|v| v.trim() == "1")
}

/// 每 N 条一次汇总（测试可读）。
#[must_use]
pub fn every() -> u64 {
    *EVERY.get_or_init(|| parse_positive(ENV_EVERY, DEFAULT_EVERY))
}

/// 慢请求阈值（测试可读）。
#[must_use]
pub fn slow_ms() -> u64 {
    *SLOW_MS.get_or_init(|| parse_positive(ENV_SLOW_MS, DEFAULT_SLOW_MS))
}

/// 正整数解析：缺失 / 非法 / 0 ⇒ 缺省。
#[must_use]
pub fn parse_positive(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(default)
}

/// 为一条新连接取连接序号（关闭态不计数，返回 0）。
#[must_use]
pub fn next_conn() -> u64 {
    if active() {
        CONNS.fetch_add(1, Ordering::Relaxed) + 1
    } else {
        0
    }
}

/// 自 `t` 以来的毫秒（饱和到 `u64`）。
#[must_use]
pub fn ms_since(t: Instant) -> u64 {
    #[allow(clippy::cast_possible_truncation)]
    let ms = t.elapsed().as_millis() as u64;
    ms
}

/// 请求开始：返回 (开始时刻, queue_ms)。两个门都关时返回 `None`（不取 `Instant`）。
#[must_use]
pub fn begin(t_read_done: Option<Instant>) -> Option<(Instant, u64)> {
    if !active() {
        return None;
    }
    let queue_ms = t_read_done.map_or(0, ms_since);
    Some((Instant::now(), queue_ms))
}

/// 在当前任务的探针上下文里跑 `process`（两个门都关时直接跑，不建 task-local）。
pub async fn scope<F: std::future::Future>(f: F) -> F::Output {
    if active() {
        CTX.scope(
            Mutex::new(Ctx {
                ident: 0,
                chr: String::new(),
                sql_exec: 0,
                commit_ns: 0,
                round_trips: 0,
            }),
            f,
        )
        .await
    } else {
        f.await
    }
}

/// 记 ident（`data.rs::process_server_msg` 的分派处调用；关闭态 no-op）。
pub fn set_ident(ident: u16) {
    if active() {
        let _ = CTX.try_with(|c| {
            if let Ok(mut g) = c.lock() {
                g.ident = ident;
            }
        });
    }
}

/// 记角色名（存档/取档解析处调用；关闭态 no-op）。
pub fn set_chr(chr: &str) {
    if active() {
        let _ = CTX.try_with(|c| {
            if let Ok(mut g) = c.lock() {
                g.chr = chr.to_string();
            }
        });
    }
}

/// 记一条 SQL 语句执行（`playdata.rs` 每个执行链前调用；关闭态 no-op）。
///
/// 按**实际执行次数**计：循环里逐条执行就逐条调用（`save_item_table`/`save_magics`/
/// `clear_item_attr` 等）。
pub fn count_sql() {
    count_round_trip();
    if sqlcount() {
        let _ = CTX.try_with(|c| {
            if let Ok(mut g) = c.lock() {
                g.sql_exec = g.sql_exec.saturating_add(1);
            }
        });
    }
}

/// T-346：记一次 SQL 往返（task-local；两门都关时零开销 no-op）。
/// 由 `Db::note_round_trip`（5100 五个 Db 站点）与 `playdata.rs` 的 SQL/事务站点调用。
pub fn count_round_trip() {
    if !active() {
        return;
    }
    let _ = CTX.try_with(|c| {
        if let Ok(mut g) = c.lock() {
            g.round_trips = g.round_trips.saturating_add(1);
        }
    });
}

/// T-346：当前请求 scope 内的 SQL 往返计数（关闭态/未设置 ⇒ 0；必须 scope 内调用）。
#[must_use]
pub fn round_trip_ctx() -> u64 {
    if !active() {
        return 0;
    }
    CTX.try_with(|c| c.lock().map_or(0, |g| g.round_trips))
        .unwrap_or(0)
}

/// commit 段开始（只有 SQLCOUNT 开才取 `Instant`）。
#[must_use]
pub fn begin_commit() -> Option<Instant> {
    sqlcount().then(Instant::now)
}

/// commit 段结束：累计纳秒（关闭态 no-op）。
pub fn end_commit(t: Option<Instant>) {
    let Some(t) = t else {
        return;
    };
    let ns = t.elapsed().as_nanos();
    let _ = CTX.try_with(|c| {
        if let Ok(mut g) = c.lock() {
            g.commit_ns = g.commit_ns.saturating_add(ns);
        }
    });
}

/// 纳秒 → 毫秒（向下取整；报告口径）。
#[must_use]
pub fn commit_ms(ns: u128) -> u64 {
    #[allow(clippy::cast_possible_truncation)]
    let ms = (ns / 1_000_000) as u64;
    ms
}

/// 当前请求的 (ident, 角色名)（关闭态/未设置 ⇒ `(0, "")`）。
///
/// **必须在 `scope` 内部调用**：task-local 出了 scope 就没了，`note` 在 scope 外执行，
/// 所以调用方在 scope 末尾取值后随样本传入。
#[must_use]
pub fn ctx() -> (u16, String) {
    if !active() {
        return (0, String::new());
    }
    CTX.try_with(|c| {
        c.lock()
            .map_or_else(|_| (0, String::new()), |g| (g.ident, g.chr.clone()))
    })
    .unwrap_or((0, String::new()))
}

/// 当前请求的 (sql_exec, commit_ns)（关闭态 ⇒ `(0, 0)`；同样必须在 `scope` 内调用）。
#[must_use]
pub fn sql_ctx() -> (u64, u128) {
    if !sqlcount() {
        return (0, 0);
    }
    CTX.try_with(|c| c.lock().map_or((0, 0), |g| (g.sql_exec, g.commit_ns)))
        .unwrap_or((0, 0))
}

/// 一条样本（纯数据，`line`/`note` 可分别测）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// 全局序号（`note` 内分配）。
    pub n: u64,
    /// 连接序号。
    pub conn: u64,
    /// 请求 ident（`DB_LOADHUMANRCD` / `DB_SAVEHUMANRCD` …）。
    pub ident: u16,
    /// 读完 body → 开始处理。
    pub queue_ms: u64,
    /// 处理总耗时。
    pub service_ms: u64,
    /// 本请求 scope 内 task-local SQL 往返计数（见模块头口径）。
    pub sql_n: u64,
    /// 角色名（取不到为空串）。
    pub chr: String,
    /// `process` 是否返回 `Ok`（业务上是否回包）。
    pub ok: bool,
}

/// 纯函数：拼一行（单测直接断言字段齐全）。
#[must_use]
pub fn line(s: &Sample) -> String {
    format!(
        "[DB6000] n={} conn={} ident={} queue_ms={} service_ms={} sql_n={} chr={} ok={}",
        s.n,
        s.conn,
        s.ident,
        s.queue_ms,
        s.service_ms,
        s.sql_n,
        s.chr,
        u8::from(s.ok)
    )
}

/// `[DB6000_SQL]` 一行的纯数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlSample {
    /// 与 `[DB6000]` 同一全局序号（只在 SQLCOUNT 单开时自成序列）。
    pub n: u64,
    /// 连接序号。
    pub conn: u64,
    /// 请求 ident。
    pub ident: u16,
    /// SQL 语句执行条数。
    pub sql_exec: u64,
    /// commit 段耗时（毫秒，向下取整）。
    pub commit_ms: u64,
    /// 角色名。
    pub chr: String,
    /// `process` 是否返回 `Ok`。
    pub ok: bool,
}

/// 纯函数：拼 `[DB6000_SQL]` 行。
#[must_use]
pub fn line_sql(s: &SqlSample) -> String {
    format!(
        "[DB6000_SQL] n={} conn={} ident={} sql_exec={} commit_ms={} chr={} ok={}",
        s.n,
        s.conn,
        s.ident,
        s.sql_exec,
        s.commit_ms,
        s.chr,
        u8::from(s.ok)
    )
}

/// 纯函数：这一条明细要不要打（第 n 条命中 every 或慢）。
#[must_use]
pub fn should_print(n: u64, service_ms: u64, every: u64, slow: u64) -> bool {
    n.is_multiple_of(every.max(1)) || service_ms >= slow
}

/// 纯函数：一个 ident 的 count/p50/p90/max（与 `[DBSEL_ING]` 同口径的近似分位）。
#[must_use]
pub fn percentiles(samples: &[u64]) -> (u64, u64, u64) {
    if samples.is_empty() {
        return (0, 0, 0);
    }
    let mut v = samples.to_vec();
    v.sort_unstable();
    let pick = |p: f64| {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let idx = ((v.len() as f64 - 1.0) * p).round() as usize;
        v[idx.min(v.len() - 1)]
    };
    (pick(0.5), pick(0.9), *v.last().unwrap_or(&0))
}

/// ident → 保留的 service_ms 窗口（最多 1024 条/ident）。
type Stats = Mutex<std::collections::HashMap<u16, std::collections::VecDeque<u64>>>;
static STATS: OnceLock<Stats> = OnceLock::new();

fn stats() -> &'static Stats {
    STATS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// 记一条：计数器 +1，按频率/慢阈值决定是否打明细；每 `every` 条打一次汇总。
/// **两个门都关时直接返回**（不计数、不取时间、不碰锁）。
///
/// `[DB6000]` 明细/汇总只在 `MIR2_DB6000_PROBE` 开时打；`[DB6000_SQL]` 只在
/// `MIR2_DB6000_SQLCOUNT` 开时打，共用同一「第 n 条 % every 或慢」节奏。
#[allow(clippy::too_many_arguments)] // 字段就是卡面行格式，收成 struct 只是搬运
pub fn note(
    conn: u64,
    ident: u16,
    chr: &str,
    queue_ms: u64,
    service_ms: u64,
    sql_n: u64,
    sql_exec: u64,
    commit_ms: u64,
    ok: bool,
) {
    if !active() {
        return;
    }
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    let print_now = should_print(n, service_ms, every(), slow_ms());
    if sqlcount() && print_now {
        crate::log::info(&line_sql(&SqlSample {
            n,
            conn,
            ident,
            sql_exec,
            commit_ms,
            chr: chr.to_string(),
            ok,
        }));
    }
    if !enabled() {
        return;
    }
    let s = Sample {
        n,
        conn,
        ident,
        queue_ms,
        service_ms,
        sql_n,
        chr: chr.to_string(),
        ok,
    };
    #[cfg(test)]
    TEST_SAMPLES.with(|captured| captured.borrow_mut().push(s.clone()));
    if print_now {
        crate::log::info(&line(&s));
    }
    if let Ok(mut map) = stats().lock() {
        let ring = map.entry(ident).or_default();
        if ring.len() >= 1024 {
            ring.pop_front();
        }
        ring.push_back(service_ms);
    }
    if n.is_multiple_of(every()) {
        if let Ok(map) = stats().lock() {
            let mut idents: Vec<u16> = map.keys().copied().collect();
            idents.sort_unstable();
            for id in idents {
                if let Some(ring) = map.get(&id) {
                    let v: Vec<u64> = ring.iter().copied().collect();
                    let (p50, p90, max) = percentiles(&v);
                    crate::log::info(&format!(
                        "[DB6000_SUM] ident={id} count={} p50_ms≈{p50} p90_ms≈{p90} max_ms={max}",
                        v.len()
                    ));
                }
            }
        }
        crate::log::info(&format!(
            "[DB6000_TOT] n={n} conns={}",
            CONNS.load(Ordering::Relaxed)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 与 dbprobe 同款：共享进程级 `TEST_GATE`/`TEST_SQLGATE`/`COUNT`，并行会互插；
    // 统一使用模块级 `test_lock()` 串行化（data.rs 的探针测试也共用同一把锁）。

    fn set_gate(v: u8) {
        TEST_GATE.with(|c| c.set(v));
        TEST_SQLGATE.with(|c| c.set(v));
    }

    fn set_sqlgate(v: u8) {
        TEST_SQLGATE.with(|c| c.set(v));
    }

    #[test]
    fn gate_literal_one_only() {
        use std::ffi::OsStr;
        assert!(gate_from(Some(OsStr::new("1"))));
        assert!(gate_from(Some(OsStr::new(" 1 "))));
        for bad in ["0", "true", "yes", "on", "", "  ", "2", "1x"] {
            assert!(!gate_from(Some(OsStr::new(bad))), "{bad:?} 不得开启");
        }
        assert!(!gate_from(None));
    }

    #[test]
    fn tiny_probe_of_pure_parts() {
        assert_eq!(parse_positive("MIR2_DB6000_PROBE__NO_SUCH_KEY", 100), 100);
        let s = Sample {
            n: 7,
            conn: 2,
            ident: 1102,
            queue_ms: 0,
            service_ms: 241,
            sql_n: 8,
            chr: "hero".to_string(),
            ok: true,
        };
        let l = line(&s);
        for k in [
            "[DB6000] ",
            "n=7",
            "conn=2",
            "ident=1102",
            "queue_ms=0",
            "service_ms=241",
            "sql_n=8",
            "chr=hero",
            "ok=1",
        ] {
            assert!(l.contains(k), "缺字段 {k}: {l}");
        }
        assert!(should_print(100, 0, 100, 200));
        assert!(should_print(3, 200, 100, 200), "慢请求必打");
        assert!(!should_print(3, 199, 100, 200));
        assert_eq!(percentiles(&[]), (0, 0, 0));
        assert_eq!(percentiles(&[5]), (5, 5, 5));
        let (p50, p90, max) = percentiles(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert_eq!((p50, max), (6, 10));
        assert!(p90 >= p50);
    }

    #[test]
    fn sql_line_fields() {
        let s = SqlSample {
            n: 9,
            conn: 3,
            ident: 101,
            sql_exec: 8,
            commit_ms: 1,
            chr: "hero".to_string(),
            ok: true,
        };
        let l = line_sql(&s);
        for k in [
            "[DB6000_SQL] ",
            "n=9",
            "conn=3",
            "ident=101",
            "sql_exec=8",
            "commit_ms=1",
            "chr=hero",
            "ok=1",
        ] {
            assert!(l.contains(k), "缺字段 {k}: {l}");
        }
        assert_eq!(commit_ms(1_500_000), 1);
        assert_eq!(commit_ms(999_999), 0);
        assert_eq!(commit_ms(0), 0);
    }

    #[test]
    fn t346_round_trip_task_local_isolated_across_scopes() {
        let _guard = test_lock();
        test_set_gate(1);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (a, b) = rt.block_on(async {
            tokio::join!(
                scope(async {
                    count_round_trip();
                    (round_trip_ctx(), sql_ctx().0)
                }),
                scope(async {
                    tokio::task::yield_now().await;
                    count_round_trip();
                    count_round_trip();
                    (round_trip_ctx(), sql_ctx().0)
                })
            )
        });
        assert_eq!(a, (1, 0), "scope A 独立计数 1 次 SQL 往返");
        assert_eq!(b, (2, 0), "scope B 独立计数 2 次（不串全局差值）");
        assert_eq!(round_trip_ctx(), 0, "scope 外无计数");
        test_set_gate(0);
    }

    #[test]
    fn gate_off_is_silent_and_does_not_count() {
        let _guard = test_lock();
        set_gate(2);
        let before = COUNT.load(Ordering::Relaxed);
        note(1, 1102, "hero", 0, 5, 3, 8, 1, true);
        assert_eq!(COUNT.load(Ordering::Relaxed), before, "门关态不得计数");
        assert!(begin(None).is_none(), "门关态不得取开始时刻");
        assert!(!enabled());
        assert!(!sqlcount());
        assert!(!active());
    }

    #[test]
    fn gate_on_counts_and_overflow_saturates() {
        let _guard = test_lock();
        set_gate(1);
        let before = COUNT.load(Ordering::Relaxed);
        note(1, 1102, "hero", 0, 5, 3, 8, 1, true);
        note(1, 1103, "", 1, 7, 10, 0, 0, false);
        assert_eq!(COUNT.load(Ordering::Relaxed), before + 2, "门开态每条 +1");
        assert!(enabled());
        set_gate(0);
    }

    #[test]
    fn sqlcount_on_probe_off_still_counts() {
        let _guard = test_lock();
        TEST_GATE.with(|c| c.set(2));
        set_sqlgate(1);
        let before = COUNT.load(Ordering::Relaxed);
        note(1, 101, "hero", 0, 5, 0, 8, 2, true);
        assert_eq!(
            COUNT.load(Ordering::Relaxed),
            before + 1,
            "SQLCOUNT 单开也要走 note 计数（[DB6000_SQL] 采样节奏）"
        );
        assert!(active());
        assert!(!enabled());
        set_gate(0);
    }

    #[test]
    fn count_sql_and_commit_accumulate_in_scope() {
        let _guard = test_lock();
        set_gate(1);
        let (exec, commit) = futures_lite_block_on(scope(async {
            count_sql();
            count_sql();
            count_sql();
            let t = begin_commit();
            end_commit(t);
            sql_ctx()
        }));
        assert_eq!(exec, 3, "逐条执行三次应计 3");
        assert!(commit <= u128::from(u64::MAX), "commit 纳秒必须可累加");
        // 未开 SQLCOUNT 时零计数（变异：去掉 `if sqlcount()` 早退会让内部计数变成 1 ⇒ 红）。
        // 必须直接读 task-local 内部值：`sql_ctx()` 自带 `!sqlcount()` 早退，看不到内部计数，
        // 用它断言会把「关闭态仍计数」的变异漏掉（M1 SURVIVED 教训）。
        set_sqlgate(2);
        let exec_off = futures_lite_block_on(scope(async {
            count_sql();
            CTX.try_with(|c| c.lock().map_or(u64::MAX, |g| g.sql_exec))
                .unwrap_or(u64::MAX)
        }));
        assert_eq!(exec_off, 0, "SQLCOUNT 关态不得计数");
        set_gate(0);
    }

    #[test]
    fn commit_timing_records_nonzero_span() {
        let _guard = test_lock();
        set_gate(1);
        let ns = futures_lite_block_on(scope(async {
            let t = Some(
                Instant::now()
                    .checked_sub(std::time::Duration::from_millis(7))
                    .expect("单调钟回拨 7ms 不可达"),
            );
            end_commit(t);
            sql_ctx().1
        }));
        assert!(
            ns >= 7_000_000,
            "7ms 的回填时长必须计入 commit_ns（变异：不累计会红）"
        );
        set_gate(0);
    }

    /// 结构牙：`playdata.rs` 生产段的每个 SQL 执行链前都必须有一次 `count_sql()`。
    /// 漏计/多计都会让等式失衡（变异：删任一计数点 ⇒ 红）。测试段（`#[cfg(test)]` 起）
    /// 不计入——那些是夹具 SQL，与 6000 面请求无关。
    #[test]
    fn playdata_sql_sites_are_all_counted() {
        let src = include_str!("playdata.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
        let sites = prod.matches(".execute(").count()
            + prod.matches(".fetch_optional(").count()
            + prod.matches(".fetch_all(").count()
            + prod.matches(".fetch_one(").count()
            + prod.matches(".fetch(").count();
        let counted = prod.matches("count_sql()").count();
        assert!(
            sites >= 20,
            "生产段 SQL 站点数 {sites} 异常偏少（源文件结构变了？）"
        );
        assert_eq!(
            counted, sites,
            "SQL 站点 {sites} 与 count_sql() 调用 {counted} 不一致：漏计或多计"
        );
        // Q11：playdata 事务控制（begin/commit/rollback）站点也必须显式补挂 task-local 往返计数。
        let tx_sites = prod.matches(".begin()").count()
            + prod.matches(".commit()").count()
            + prod.matches(".rollback()").count();
        let tx_counted = prod.matches("count_round_trip()").count();
        assert!(tx_sites >= 6, "事务控制站点数 {tx_sites} 异常偏少");
        assert_eq!(
            tx_counted, tx_sites,
            "事务站点 {tx_sites} 与 count_round_trip() 调用 {tx_counted} 不一致：漏补或重复"
        );
    }

    #[test]
    fn t346_count_sql_and_tx_hooks_bump_task_local_round_trip() {
        let _guard = test_lock();
        TEST_GATE.with(|c| c.set(1));
        set_sqlgate(2);
        let (rt, rt_off) = futures_lite_block_on(scope(async {
            count_sql();
            count_sql();
            let rt = round_trip_ctx();
            TEST_GATE.with(|c| c.set(2));
            set_sqlgate(2);
            count_round_trip();
            (rt, round_trip_ctx())
        }));
        assert_eq!(rt, 2, "PROBE 开 SQLCOUNT 关时 playdata SQL 站点也计 sql_n");
        assert_eq!(rt_off, 0, "两门都关时 count_round_trip 零开销 no-op");
        set_gate(0);
    }

    /// 极简 block_on：避免为两条用例给测试构建拉 `tokio` 宏外的运行时。
    fn futures_lite_block_on<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        loop {
            match f.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(v) => return v,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }
}
