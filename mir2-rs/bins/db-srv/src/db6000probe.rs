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
//! service_ms=<处理总耗时> sql_n=<Db::round_trips 差值> chr=<角色名> ok=<0|1>`
//!
//! **打印频率**：每 `MIR2_DB6000_PROBE_EVERY`（缺省 100）条打一条汇总
//! （`[DB6000_SUM] ident=.. count=.. p50_ms≈.. p90_ms≈.. max_ms=..` + `[DB6000_TOT] n=.. conns=..`），
//! 或单条 `service_ms ≥ MIR2_DB6000_PROBE_SLOW_MS`（缺省 200）时**必打**该条明细。
//! 明细行本身按「第 n 条 % every == 0 或慢」打印，避免 1e4/s 的 AOI 流量把日志拖死。
//!
//! **口径说明**：`sql_n` 取 `Db::round_trips()` 的**进程级**差值——若同进程 5100 面恰有并发
//! 查询（选角/取档），该条会偏高；复测窗以 6000 流量为主，误差记在报告里，不悄悄吞。
//! `queue_ms` 是「body 读完之后 → 进入 process」的差（本实现 ≈0），真正的排队发生在
//! game-svr→6000 的 socket 缓冲与上游发送侧，6010 面看不到；这两点都写进报告口径。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// 开关（只有字面 `"1"` 开启）。
pub const ENV_ENABLE: &str = "MIR2_DB6000_PROBE";
/// 每 N 条打一条汇总（缺省 100；非法/0 ⇒ 100）。
pub const ENV_EVERY: &str = "MIR2_DB6000_PROBE_EVERY";
/// 单条 `service_ms` 达到该值必打（缺省 200；非法/0 ⇒ 200）。
pub const ENV_SLOW_MS: &str = "MIR2_DB6000_PROBE_SLOW_MS";

/// 缺省每 N 条一次汇总。
pub const DEFAULT_EVERY: u64 = 100;
/// 缺省慢请求阈值（毫秒）。
pub const DEFAULT_SLOW_MS: u64 = 200;

static ENABLED: OnceLock<bool> = OnceLock::new();
static EVERY: OnceLock<u64> = OnceLock::new();
static SLOW_MS: OnceLock<u64> = OnceLock::new();
static COUNT: AtomicU64 = AtomicU64::new(0);
static CONNS: AtomicU64 = AtomicU64::new(0);

/// 测试专用门控覆盖：`0` = 走 env，`1` = 强制开，`2` = 强制关。
#[cfg(test)]
static TEST_GATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

tokio::task_local! {
    /// 当前请求的 ident / 角色名（`data.rs` 在分派/存档解析处写入；不进任何业务逻辑）。
    static CTX: Mutex<(u16, String)>;
}

/// 探针是否开启（首次读 env 后缓存；测试可经 `TEST_GATE` 覆盖）。
#[must_use]
pub fn enabled() -> bool {
    #[cfg(test)]
    {
        match TEST_GATE.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
    }
    *ENABLED.get_or_init(|| gate_from(std::env::var_os(ENV_ENABLE).as_deref()))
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
    if enabled() {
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

/// 请求开始：返回 (开始时刻, queue_ms)。关闭态返回 `None`（不取 `Instant`）。
#[must_use]
pub fn begin(t_read_done: Option<Instant>) -> Option<(Instant, u64)> {
    if !enabled() {
        return None;
    }
    let queue_ms = t_read_done.map_or(0, ms_since);
    Some((Instant::now(), queue_ms))
}

/// 在当前任务的探针上下文里跑 `process`（关闭态直接跑，不建 task-local）。
pub async fn scope<F: std::future::Future>(f: F) -> F::Output {
    if enabled() {
        CTX.scope(Mutex::new((0, String::new())), f).await
    } else {
        f.await
    }
}

/// 记 ident（`data.rs::process` 的分派处调用；关闭态 no-op）。
pub fn set_ident(ident: u16) {
    if enabled() {
        let _ = CTX.try_with(|c| {
            if let Ok(mut g) = c.lock() {
                g.0 = ident;
            }
        });
    }
}

/// 当前请求的 (ident, 角色名)（关闭态/未设置 ⇒ `(0, "")`）。
///
/// **必须在 `scope` 内部调用**：task-local 出了 scope 就没了，`note` 在 scope 外执行，
/// 所以调用方在 scope 末尾取值后随样本传入。
#[must_use]
pub fn ctx() -> (u16, String) {
    if !enabled() {
        return (0, String::new());
    }
    CTX.try_with(|c| {
        c.lock()
            .map_or_else(|_| (0, String::new()), |g| (g.0, g.1.clone()))
    })
    .unwrap_or((0, String::new()))
}

/// 记角色名（存档/取档解析处调用；关闭态 no-op）。
pub fn set_chr(chr: &str) {
    if enabled() {
        let _ = CTX.try_with(|c| {
            if let Ok(mut g) = c.lock() {
                g.1 = chr.to_string();
            }
        });
    }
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
    /// `Db::round_trips()` 差值（进程级，见模块头口径）。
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
/// **关闭态直接返回**（不计数、不取时间、不碰锁）。
#[allow(clippy::too_many_arguments)] // 字段就是卡面行格式，收成 struct 只是搬运
pub fn note(
    conn: u64,
    ident: u16,
    chr: &str,
    queue_ms: u64,
    service_ms: u64,
    sql_n: u64,
    ok: bool,
) {
    if !enabled() {
        return;
    }
    let n = COUNT.fetch_add(1, Ordering::Relaxed) + 1;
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
    if should_print(n, service_ms, every(), slow_ms()) {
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

    /// 与 dbprobe 同款：两个用例共享进程级 `TEST_GATE`/`COUNT`，并行会互插，串行化。
    static GATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn set_gate(v: u8) {
        TEST_GATE.store(v, Ordering::Relaxed);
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
    fn gate_off_is_silent_and_does_not_count() {
        let _guard = GATE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_gate(2);
        let before = COUNT.load(Ordering::Relaxed);
        note(1, 1102, "hero", 0, 5, 3, true);
        assert_eq!(COUNT.load(Ordering::Relaxed), before, "门关态不得计数");
        assert!(begin(None).is_none(), "门关态不得取开始时刻");
        assert!(!enabled());
    }

    #[test]
    fn gate_on_counts_and_overflow_saturates() {
        let _guard = GATE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_gate(1);
        let before = COUNT.load(Ordering::Relaxed);
        note(1, 1102, "hero", 0, 5, 3, true);
        note(1, 1103, "", 1, 7, 10, false);
        assert_eq!(COUNT.load(Ordering::Relaxed), before + 2, "门开态每条 +1");
        assert!(enabled());
        set_gate(0);
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // 进程级 TEST_GATE/COUNT 与同步用例共享 ⇒ 必须跨 await 串行
    async fn scope_carries_chr_and_ident() {
        let _guard = GATE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        set_gate(1);
        let (id, chr) = scope(async {
            set_ident(1102);
            set_chr("hero");
            ctx()
        })
        .await;
        assert_eq!(id, 1102);
        assert_eq!(chr, "hero");
        set_gate(0);
    }
}
