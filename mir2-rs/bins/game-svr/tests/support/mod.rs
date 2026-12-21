//! 进程级 relay 测试共用的**无竞态端口 / 临时目录**工具（卡 `openmir2-m2-flaky-relay-testports`）。
//!
//! 两个 target（`bins/game-svr/tests/relay.rs`、`bins/game-gate/tests/relay.rs`）共用**同一份**
//! 实现：`game-gate` 用 `#[path = "../../game-svr/tests/support/mod.rs"] mod support;` 引入，
//! 避免两份随时会漂移的拷贝（判据口径的「唯一真源」）。
//!
//! ## 为什么不能只用 `free_port()`
//!
//! `free_port()` =「`bind(:0)` → 读端口 → drop」是 TOCTOU：端口一释放就回到 OS 临时端口池，
//! **同一 test binary 的并行用例**随后 `bind("127.0.0.1:0")`（假 GameSvr / 假 DBSvr / 假 IDS 等）
//! 就可能拿到同一个端口，把它抢走。实测症状（owner 在 master `f2eb43d6` 的**合并树**上跑
//! `cargo test --workspace --offline`，2026-10-13 05:12）：
//!
//! - `bins/game-gate/tests/relay.rs` 的 `relays_open_data_heartbeat_and_close` 与
//!   `bad_login_is_kicked_and_nothing_is_forwarded` **FAILED**，报错
//!   `通常每个套接字地址…只允许使用一次。(os error 10048)`；
//! - cargo 因 **fail-fast** 提前收工（只跑到 6 个 target）⇒ 后续 target 根本没跑，判据面被截断；
//! - 单跑 `cargo test -p game-gate --test relay` 却 **11/11 绿**，workspace 复跑也全绿。
//!
//! 交叉连线是怎么发生的：用例 A 的 `gate_port = free_port()` 释放了端口 P；并行用例 B 的
//! `bind(:0)` 假服务抢先绑上 P；用例 A 的网关子进程 bind P 失败（10048）退出，而用例 A 的客户端
//! `connect_with_retry(P)` 却连到了**用例 B 的假服务**上 —— 于是两边都读到不属于自己的数据/空日志。
//!
//! ## 口径（照已 approve 的 `openmir2-m2-flaky-relay-nowm@00af1c78` 样板）
//!
//! 1. **候选端口来自进程内原子计数器、且落在 OS 临时段之外的下段** `[PORT_LO, PORT_HI)`：
//!    本机 `netsh int ipv4 show dynamicport tcp` 实测 **10000 起 / 55535 个**（10000..65534，
//!    本文旧注的 `49152..65535` 已不再成立）；Linux 缺省 `32768..60999` —— 两平台都低不过 10000。
//!    旧段 `20000..32000` 落在动态段内：并行用例的 `bind(:0)` 会把刚探过的候选再分走
//!    （batch25l 的 `29354` 冲突，卡 `openmir2-logingate-relay-port-race`）。本拷贝取 `[2000,4000)`，
//!    与其它仓测试段互不相交；原子计数器保证同进程内用例不互相重号。
//! 2. **就绪门**：端口是否真被**本用例的子进程** bind，以子进程自己在 `TcpListener::bind` **成功之后**
//!    打印的 `…[{addr}:{port}]已启动…` 为准（`game-svr` 的 `lib.rs` / `game-gate` 的 `lib.rs`）。
//!    没等到就绪标记（子进程退出 = bind 失败）⇒ 把子进程全文日志打进 panic，**fail-closed**；
//!    绝不再「先 connect 再赌」——那会连上别人的监听。
//! 3. **有界重试**：`next_port()` 会跳过已被外部进程占用的候选（端口段内最多试 `SPAN` 次）。
//! 4. **临时目录用例级唯一**：`pid + 原子计数`（同族 LESSON：时钟粒度不足 / 并行用例撞路径），
//!    并用 RAII 保证**断言 panic 的失败路径**也删目录。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

/// 候选端口段下界：`2000 > 1024`（免特权），且在两平台 OS 临时段之外（卡 `openmir2-test-support-port-range`）。
///
/// 依据：本机 `netsh int ipv4 show dynamicport tcp` 实测 **10000 起 / 55535 个**（10000..65534）；
/// Linux 缺省 `net.ipv4.ip_local_port_range` = 32768..60999。旧段 20000..32000 落在本机动态段内，
/// `bind(:0)` 会把刚探过的候选再分给别人（batch25l 的 29354 冲突）。本仓取 `[2000,4000)`，
/// 与其它仓测试段互不相交（见卡 `openmir2-test-support-port-range`）。
pub const PORT_LO: u16 = 2000;
/// 候选端口段上界（开区间）——`4000 <= 10000`，与两平台的 OS 临时段都不相交。
pub const PORT_HI: u16 = 4000;

static PORT_SEQ: AtomicU32 = AtomicU32::new(0);

/// 取一个**进程内唯一、且落在非临时段**的候选端口。
///
/// 「bind 后立刻 drop」只用来**筛掉已被外部进程占用**的候选（有界重试）；真正的就绪契约是
/// [`wait_child_ready`] 看到的子进程 bind 成功标记 —— 见本文件头部口径 ①/②。
pub fn next_port() -> u16 {
    next_port_with(&PORT_SEQ, port_bindable_for_child)
}

/// [`next_port`] 的序列推进/探测骨架（测试可用独立 `seq` 与探针确定性地验证“跳过已占候选”）。
fn next_port_with(seq: &AtomicU32, probe: impl Fn(u16) -> bool) -> u16 {
    let span = u32::from(PORT_HI - PORT_LO);
    // 进程内原子唯一 + 按 pid 错开起点：即便 cargo 并行跑多个 test binary，两个进程也不会从
    // 同一段位置起步；若候选恰被外部（含另一个 test binary）占用，`probe` 失败就换下一个。
    // `17` 与 `span` 互素 ⇒ `seq` 在 `0..span` 内取到的偏移两两不同。
    let base = std::process::id().wrapping_mul(977);
    for _ in 0..span {
        let seq = seq.fetch_add(1, Ordering::Relaxed);
        let off = base.wrapping_add(seq.wrapping_mul(17)) % span;
        let port = PORT_LO + u16::try_from(off).expect("段内偏移必落 u16");
        if probe(port) {
            return port;
        }
    }
    panic!("测试端口段 [{PORT_LO},{PORT_HI}) 已全被占用；检查是否有残留 game-svr/game-gate 进程");
}

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// 用例级唯一临时目录：`pid + 原子计数`（同族 LESSON；不要只靠 pid 或时钟）。
pub fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("{tag}-{}-{seq}", std::process::id()))
}

/// RAII 清理：无论用例正常结束还是**断言 panic**（展开）都清掉临时目录。
pub struct TempDirGuard(pub PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// 子进程实际绑定的地址随 bin/配置而变：`game-svr` 按 `[Server] GateAddr` 字面 `bind`、
/// `game-gate` 按 `GateAddress1`（relay 测试两处配置都是 `127.0.0.1`）；部分 bin 默认
/// `0.0.0.0`。Windows 上 **`bind(0.0.0.0:P)` 不会因 `127.0.0.1:P` 已被独占监听而失败**
///（实测：mysqld 监听 `127.0.0.1:3306` 时 wildcard bind 仍成功，子进程随后绑
/// `127.0.0.1:3306` 报 `10048`；反之亦然：ToDesk 的 `127.0.0.1` established 连接会让
/// `bind(127.0.0.1)` 成功而 wildcard 报 `10048`）⇒ 探针必须**同时**验证 `127.0.0.1` 与
/// `0.0.0.0`，任一不可绑即判不可用（先绑后立刻释放，仅用于筛选候选）。
pub fn port_bindable_for_child(port: u16) -> bool {
    // 0.0.0.0 先探：若已有 wildcard 监听/冲突，直接排除；drop 后再探 127.0.0.1（子进程在
    // relay 测试的真实绑定地址）。两探不并行持握，避免自己与自己冲突。
    let Ok(any) = std::net::TcpListener::bind(("0.0.0.0", port)) else {
        return false;
    };
    drop(any);
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// 有超时地轮询日志直到出现 `needle`，返回**最后一次**读到的全文。
///
/// 子进程 stdout 重定向到文件后，`println!` 与测试的 `read_to_string` 之间存在可见性延迟
/// ⇒ 绝不能用「连接成功后立刻读一次再断言」；超时后把全文交给调用方打进断言消息。
pub async fn wait_log_contains(log: &Path, needle: &str, timeout: Duration) -> String {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if text.contains(needle) || tokio::time::Instant::now() >= deadline {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 等子进程日志出现就绪标记 `:{port}]已启动`（**该行在 `TcpListener::bind` 成功之后才打印**）；
/// 若子进程在此之前退出（bind 失败 / 配置错）或超时，则提前返回当时的全文。
///
/// 返回全文里**是否含 marker** 即「就绪与否」的判据；调用方据此 `panic`（fail-closed）或换端口重试。
pub async fn wait_child_ready(
    proc: &mut tokio::process::Child,
    log: &Path,
    port: u16,
    timeout: Duration,
) -> String {
    let marker = format!(":{port}]已启动");
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if text.contains(&marker) {
            return text;
        }
        if matches!(proc.try_wait(), Ok(Some(_))) {
            return text;
        }
        if tokio::time::Instant::now() >= deadline {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 断言子进程确实 bind 成功（就绪门）；否则把全文日志打进 panic，**fail-closed**。
pub fn require_ready(text: &str, port: u16) {
    let marker = format!(":{port}]已启动");
    assert!(
        text.contains(&marker),
        "子进程未在超时内 bind 成功（端口 {port} 被外部进程占用？）⇒ fail-closed；子进程日志：\n{text}"
    );
}

// ---------------------------------------------------------------------------
// 有界子进程输出（卡 `openmir2-test-waits-bounded-2`）
// ---------------------------------------------------------------------------

static OUTPUT_SEQ: AtomicU64 = AtomicU64::new(0);

/// 有界等待子进程退出并收齐 stdout/stderr。
///
/// 与 `Command::output()` 的区别只有两点：① 超时即 **kill 进程树**并 reap（不留子进程/端口）；
/// ② stderr 先落临时文件再读回 —— `output()` 一旦超时被取消就**拿不到任何输出**，
/// 而诊断要求「命令 + 已耗时 + stderr 末 20 行」。
///
/// 返回 `Err(诊断串)`：已耗时、上界、pid（已 kill）、stderr 末 20 行。
pub async fn try_output_bounded(
    cmd: &mut tokio::process::Command,
    bound: Duration,
) -> Result<std::process::Output, String> {
    use std::process::Stdio;

    let started = std::time::Instant::now();
    let err_path = std::env::temp_dir().join(format!(
        "mir2-bounded-stderr-{}-{}.log",
        std::process::id(),
        OUTPUT_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let err_file = std::fs::File::create(&err_path).expect("创建 stderr 捕获文件失败");
    cmd.stdout(Stdio::piped()).stderr(Stdio::from(err_file));
    let mut child = cmd.spawn().expect("启动子进程失败");
    let pid = child.id();
    let mut stdout = child.stdout.take();
    let out_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(mut s) = stdout.take() {
            tokio::io::AsyncReadExt::read_to_end(&mut s, &mut buf)
                .await
                .ok();
        }
        buf
    });

    match tokio::time::timeout(bound, child.wait()).await {
        Ok(Ok(status)) => {
            let stdout = tokio::time::timeout(Duration::from_secs(5), out_task)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            let stderr = std::fs::read(&err_path).unwrap_or_default();
            std::fs::remove_file(&err_path).ok();
            Ok(std::process::Output {
                status,
                stdout,
                stderr,
            })
        }
        Ok(Err(e)) => {
            std::fs::remove_file(&err_path).ok();
            Err(format!("等待子进程退出时出错：{e}（pid={pid:?}）"))
        }
        Err(_) => {
            // 到界时刻先记下来（后面的 kill/reap 也耗时，不能算进「已耗时」）。
            let elapsed = started.elapsed();
            // 超时：kill **进程树**（`kill_on_drop` 只覆盖直接子进程），再 reap，
            // 保证不把子进程/端口留给后面并行的用例。
            kill_process_tree(pid);
            let _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
            // 子进程被杀后 stdout 读端 EOF，读线程收敛（给 2s，不阻塞交付）。
            let _ = tokio::time::timeout(Duration::from_secs(2), out_task).await;
            let tail = tail_lines(&err_path, 20);
            std::fs::remove_file(&err_path).ok();
            Err(format!(
                "已耗时 {elapsed:?}（上界 {bound:?}），已 kill 进程树 pid={pid:?}；stderr 末 20 行：\n{tail}"
            ))
        }
    }
}

/// 有界跑一个子进程；超时 panic 带「期望什么 + 已耗时/stderr 末 20 行」。
///
/// `bound` 由**调用点**给出（正常耗时 × 合理倍数），本函数不设全局默认：
/// 同一 crate 里「读配置失败即退出」（实测 <0.3s）与「连不上 MySQL」（实测 ~30s）
/// 的正常耗时差两个数量级，用一个常数会要么误杀、要么形同虚设。
pub async fn output_bounded(
    cmd: &mut tokio::process::Command,
    what: &str,
    bound: Duration,
) -> std::process::Output {
    // 先留下命令全文（`Command` 的 `Debug` 含 program + args）：超时诊断必须能看出跑的是哪条命令。
    let command = format!("{cmd:?}");
    match try_output_bounded(cmd, bound).await {
        Ok(out) => out,
        Err(diag) => panic!("期望「{what}」在 {bound:?} 内退出并返回输出；命令：{command}；{diag}"),
    }
}

/// kill 整棵进程树（Windows `taskkill /T /F`，POSIX `kill`）。pid 已退出时失败无害。
fn kill_process_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    let mut cmd = std::process::Command::new(if cfg!(windows) { "taskkill" } else { "kill" });
    if cfg!(windows) {
        cmd.args(["/T", "/F", "/PID", &pid.to_string()]);
    } else {
        cmd.arg(pid.to_string());
    }
    let _ = cmd
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// 读文件末 `n` 行（诊断用）；文件为空时给出显式占位。
fn tail_lines(path: &Path, n: usize) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    if lines.is_empty() {
        return "(stderr 为空)".to_string();
    }
    lines[lines.len().saturating_sub(n)..].join("\n")
}

#[cfg(test)]
mod teeth {
    use super::{next_port, next_port_with, port_bindable_for_child, PORT_HI, PORT_LO};

    /// 读 OS 动态（临时）端口段，返回**开区间** `[lo, hi)`；读不到即 fail-closed（panic）。
    fn os_dynamic_range() -> (u16, u16) {
        if cfg!(windows) {
            let out = std::process::Command::new("netsh")
                .args(["int", "ipv4", "show", "dynamicport", "tcp"])
                .output()
                .expect("运行 netsh 读取动态端口段失败");
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let get = |key: &str| -> u16 {
                text.lines()
                    .find(|l| l.trim_start().starts_with(key))
                    .and_then(|l| l.split(':').nth(1))
                    .map_or_else(
                        || panic!("netsh 输出缺少 {key}：\n{text}"),
                        |v| v.trim().parse().expect("netsh 端口数字解析失败"),
                    )
            };
            let start = get("Start Port");
            let count = get("Number of Ports");
            (start, start.saturating_add(count))
        } else {
            let text = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
                .expect("读取 ip_local_port_range 失败");
            let mut it = text
                .split_whitespace()
                .map(|v| v.parse::<u16>().expect("端口段解析失败"));
            let lo = it.next().expect("缺少下界");
            let hi = it.next().expect("缺少上界（文件为闭区间）");
            (lo, hi.saturating_add(1))
        }
    }

    /// **改坏必红**：候选端口段必须与 **OS 实测**动态段不相交（旧段 20000..32000 在本机相交）。
    #[test]
    fn ports_live_outside_the_os_dynamic_range() {
        let (dyn_lo, dyn_hi) = os_dynamic_range();
        assert!(
            PORT_HI <= dyn_lo || PORT_LO >= dyn_hi,
            "候选段 [{PORT_LO},{PORT_HI}) 与 OS 动态段 [{dyn_lo},{dyn_hi}) 相交 ⇒ \
             并行用例的 bind(:0) 会把候选抢走（batch25l flake 同型）"
        );
        for _ in 0..64 {
            let p = next_port();
            assert!(
                (PORT_LO..PORT_HI).contains(&p),
                "候选端口 {p} 必须落在 [{PORT_LO},{PORT_HI})"
            );
        }
    }

    /// **改坏必红（负例 ①）**：被外部占住的端口，bind 探针必须判「子进程不可绑」。
    #[test]
    fn occupied_candidate_is_not_bindable_for_child() {
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).expect("占一个端口");
        let port = held.local_addr().expect("addr").port();
        assert!(
            !port_bindable_for_child(port),
            "被占端口 {port} 仍被判为可绑（探针失效）"
        );
    }

    /// **改坏必红（负例 ①b，卡 `openmir2-test-support-port-probe-20261221`）**：只占
    /// `127.0.0.1:P`（不占 wildcard）时，Windows 上旧探针 `bind(0.0.0.0:P)` 会假成功；
    /// 探针必须同时验证 loopback ⇒ 判不可绑，且 `next_port` 遇到该候选会跳过。
    #[test]
    fn loopback_occupied_candidate_is_not_bindable_and_skipped() {
        use std::sync::atomic::AtomicU32;
        let span = u32::from(PORT_HI - PORT_LO);
        let mut chosen = None;
        for cand in PORT_LO..PORT_HI {
            if !port_bindable_for_child(cand) {
                continue;
            }
            if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", cand)) {
                chosen = Some((cand, listener));
                break;
            }
        }
        let (port, _held) = chosen.expect("端口段内找不到可占用的 127.0.0.1 候选");
        assert!(
            !port_bindable_for_child(port),
            "127.0.0.1:{port} 已独占监听 ⇒ 子进程探针必须判不可绑（Windows wildcard 假成功回归）"
        );
        // 确定性让 next_port_with 的首个候选就是该 port，验证它被跳过。
        let base = std::process::id().wrapping_mul(977);
        let off = u32::from(port - PORT_LO);
        let start = (0..span)
            .find(|seq| base.wrapping_add(seq.wrapping_mul(17)) % span == off)
            .expect("17 与 span 互素必有解");
        let seq = AtomicU32::new(start);
        let got = next_port_with(&seq, port_bindable_for_child);
        assert_ne!(got, port, "next_port 必须跳过 127.0.0.1 已占的候选 {port}");
        assert!(
            (PORT_LO..PORT_HI).contains(&got),
            "跳过后的候选仍须落在 [{PORT_LO},{PORT_HI})"
        );
    }

    /// **改坏必红（负例 ②）**：端口被占、子进程没 bind 成功 ⇒ require_ready 必须 panic。
    // 期望串取真实 panic 前缀；不要用 "fail-closed"（兜底文案同样含它，会假绿）。
    #[test]
    #[should_panic(expected = "子进程未在超时内 bind 成功")]
    fn occupied_port_still_fails_closed() {
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).expect("占一个端口");
        let port = held.local_addr().expect("addr").port();
        super::require_ready("子进程日志：bind 失败，os error 10048\n", port);
    }

    /// **改坏必红**：同进程内（含并行线程）不得重号。旧口径只靠 OS 探测，原子计数器缺失时本用例会红。
    #[test]
    fn ports_are_unique_across_parallel_callers() {
        use std::sync::Mutex;
        let got = Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for _ in 0..32 {
                scope.spawn(|| {
                    let mut local = Vec::new();
                    for _ in 0..8 {
                        local.push(next_port());
                    }
                    got.lock().unwrap().extend(local);
                });
            }
        });
        let got = got.into_inner().unwrap();
        let mut uniq = got.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(
            uniq.len(),
            got.len(),
            "并行调用 must 不重号：{} 次调用只有 {} 个唯一端口",
            got.len(),
            uniq.len()
        );
    }

    /// 旧口径可复现失败：`free_port()` 释放的端口**未被任何东西保护**，紧接着的 bind（＝子进程
    /// 稍后的 bind）会拿到 `AddrInUse`——这正是 owner 实测 `os error 10048` 的机制。
    /// 新口径把候选放进与动态段不相交的固定段，`bind(:0)` 拿不到它。
    #[test]
    fn legacy_probe_release_port_is_left_unprotected() {
        // 旧口径（本地重实现，勿在生产用）。
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let legacy = l.local_addr().unwrap().port();
        drop(l);
        // 释放后：任一同进程的 bind(:0) / 显式 bind 都能把它占了。
        let stolen = std::net::TcpListener::bind(("127.0.0.1", legacy)).unwrap();
        let err = std::net::TcpListener::bind(("127.0.0.1", legacy)).unwrap_err();
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::AddrInUse,
            "旧口径释放的端口可被抢走 ⇒ 子进程 bind 报 AddrInUse（Windows 10048）"
        );
        drop(stolen);
        // 新口径：候选不在动态段，故 `bind(:0)` 不可能把它交给并行用例。
        let p = next_port();
        assert!(
            !(49152..).contains(&p),
            "新候选 {p} 不应落在 Windows 动态段"
        );
    }
}
