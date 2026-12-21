//! 进程级测试共用的**无竞态端口 / 就绪门**工具（卡 `openmir2-test-port-hygiene-2`）。
//!
//! 口径与 `mir2-rs/bins/game-svr/tests/support/mod.rs`（卡 `openmir2-m2-flaky-relay-testports`）
//! **同构**：`PORT_SEQ`/`next_port()`/就绪门与样板一致。**唯一有意偏离**：候选段取
//! `[6000,9000)` 而非样板的 `[20000,32000)` —— 本机 OS 动态段实测从 10000 起，样板段落在其内，
//! 假 LoginSrv 的 `bind(:0)` 会抢走网关候选（卡 `openmir2-logingate-relay-port-race`，batch25l
//! 的 `29354` 冲突）；偏离点与动态范围断言牙见 §1 与 `teeth::ports_live_outside_the_os_dynamic_range`。
//! 每个 crate 各自复制一份 —— 独立 test target 不跨 crate 引用 tests 模块。
//!
//! ## 为什么不能只用 `free_port()`
//!
//! `free_port()` =「`bind(:0)` → 读端口 → drop」是 TOCTOU：端口一释放就回到 OS 临时端口池，
//! 并行用例随后的 `bind("127.0.0.1:0")` 就可能拿到同一个端口把它抢走 ⇒ 子进程 bind 报
//! `AddrInUse`（Windows `os error 10048`），而客户端的 `connect_with_retry` 却连到了**别人的**
//! 监听上 —— 表现为偶发挂起 / 读到不属于自己的数据。
//!
//! ## 口径
//!
//! 1. **候选端口来自进程内原子计数器、且落在 OS 临时段之外的下段** `[PORT_LO, PORT_HI)`：
//!    本机实测 Windows 动态段是 `netsh int ipv4 show dynamicport tcp` = **10000 起 / 55535 个**
//!    （10000..65534，不是教科书的 49152 起），Linux 缺省 `32768..60999` —— 两平台都低不过 10000。
//!    旧段 `20000..32000` 落在本机动态段内：并行用例/同进程假服务（假 LoginSrv 用 `bind(:0)`）
//!    会把刚探过的候选再分走（2026-12-11 batch25l 的 `29354` 冲突即此型）；改 `6000..9000` 后
//!    `bind(:0)` **不可能**返回我们的候选端口。原子计数器保证同进程内用例不互相重号。
//! 2. **就绪门**：端口是否真被**本用例的子进程** bind，以子进程在 `TcpListener::bind` 成功之后
//!    打印的 `…[{addr}:{port}]已启动…` 为准。没等到 ⇒ 把子进程全文日志打进 panic，**fail-closed**；
//!    绝不再「先 connect 再赌」——那会连上别人的监听。
//! 3. **有界重试**：`next_port()` 会跳过已被外部进程占用的候选（端口段内最多试 `SPAN` 次）。
//!
//! 本拷贝裁掉了样板里的 `unique_temp_dir`/`TempDirGuard`（本 crate 用例不用）与
//! `legacy_probe_release_port_is_left_unprotected` 一条牙（它靠抢 `bind(:0)` 释放的端口，
//! 复制到多个 target 只会放大 flake 面；`next_port` 的两条牙保留）。

use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

/// 候选端口段下界：`6000 > 1024`（免特权），且在两平台 OS 临时段之外。
///
/// 依据：本机 `netsh int ipv4 show dynamicport tcp` 实测 **10000 起 / 55535 个**（10000..65534）；
/// Linux 缺省 `net.ipv4.ip_local_port_range` = 32768..60999。旧段 20000..32000 落在本机动态段内，
/// `bind(:0)` 会把刚探过的候选再分给别人（batch25l 的 29354 冲突）；`[6000,9000)` 与两者都不相交。
/// 牙 `ports_live_outside_the_os_dynamic_range` 会**动态读取** OS 段做相交断言，改宽立即红。
pub const PORT_LO: u16 = 6000;
/// 候选端口段上界（开区间）——`9000 <= 10000`，与两平台的 OS 临时段都不相交。
pub const PORT_HI: u16 = 9000;

static PORT_SEQ: AtomicU32 = AtomicU32::new(0);

/// 取一个**进程内唯一、且落在 OS 临时段之外**的候选端口。
///
/// 「bind 后立刻 drop」只用来**筛掉已被外部进程显式占用**的候选（有界重试）；候选段本身在
/// `bind(:0)` 的分配范围之下，所以不存在「探完就被 OS 分走」的取→用竞态。真正的就绪契约仍是
/// [`gate_ready`] 看到的子进程 bind 成功标记 —— 见本文件头部口径 ①/②。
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
    panic!("测试端口段 [{PORT_LO},{PORT_HI}) 已全被占用；检查是否有残留服务进程");
}

/// 子进程实际绑定的地址随 bin/配置而变：本仓测试子进程既有按配置字面绑 `127.0.0.1` 的
///（如 LoginGate/SelGate relay 的 `GateAddr0`、DBSvr 数据/拍卖面），也有绑 `0.0.0.0` 的
///（如 DBSvr 的 `GateAddr` 面、LoginSrv 的 Gate 监听）；LoginSrv 会话面固定 `127.0.0.1`。
/// Windows 上 **`bind(0.0.0.0:P)` 不会因 `127.0.0.1:P` 已被独占监听而失败**
///（实测：mysqld 监听 `127.0.0.1:3306` 时 wildcard bind 仍成功，子进程随后绑
/// `127.0.0.1:3306` 报 `10048`；反之亦然：ToDesk 的 `127.0.0.1` established 连接会让
/// `bind(127.0.0.1)` 成功而 wildcard 报 `10048`）⇒ 探针必须**同时**验证 `127.0.0.1` 与
/// `0.0.0.0`，任一不可绑即判不可用（先绑后立刻释放，仅用于筛选候选）。
pub fn port_bindable_for_child(port: u16) -> bool {
    // 0.0.0.0 先探：若已有 wildcard 监听/冲突，直接排除；drop 后再探 127.0.0.1（子进程在
    // relay 测试可能绑定的 loopback 地址）。两探不并行持握，避免自己与自己冲突。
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

/// 断言子进程确实 bind 成功（就绪门）；否则把全文日志打进 panic，**fail-closed**。
pub fn require_ready(text: &str, port: u16) {
    let marker = format!(":{port}]已启动");
    assert!(
        text.contains(&marker),
        "子进程未在超时内 bind 成功（端口 {port} 被外部进程占用？）⇒ fail-closed；子进程日志：\n{text}"
    );
}

/// 就绪门（一步到位）：等子进程日志出现 `:{port}]已启动`，超时即 panic 并带全文日志。
///
/// `:{port}]已启动` 是四个二进制共有的 bind-success 标记（`…[addr:port]已启动…`）。
pub async fn gate_ready(log: &Path, port: u16, timeout: Duration) {
    let text = wait_log_contains(log, &format!(":{port}]已启动"), timeout).await;
    require_ready(&text, port);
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
    ///
    /// 口径 ① 的根：动态段内 `bind(:0)` 会把「探过又释放」的候选再分给并行用例/假服务。
    /// 这里动态读取 OS 段，而不是写死 `49152`。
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

    /// **改坏必红（负例 ①b，卡 `openmir2-test-support-port-probe-4bins-20261221`）**：只占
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

    /// **改坏必红（负例 ②）**：端口被占、子进程没 bind 成功 ⇒ 就绪门必须 panic（fail-closed）。
    #[tokio::test]
    // 期望串取 require_ready 的真实 panic 前缀；不要用 "fail-closed"（末尾 unreachable! 的
    // 兜底文案也含它，会让「assert 被删」的变异假绿）。
    #[should_panic(expected = "子进程未在超时内 bind 成功")]
    async fn occupied_port_still_fails_closed() {
        let held = std::net::TcpListener::bind(("0.0.0.0", 0)).expect("占一个端口");
        let port = held.local_addr().expect("addr").port();
        let log =
            std::env::temp_dir().join(format!("mir2-lg-teeth-{}-{port}.log", std::process::id()));
        std::fs::write(&log, "子进程日志：bind 失败，os error 10048\n").expect("写日志");
        super::gate_ready(&log, port, std::time::Duration::from_millis(200)).await;
        unreachable!("被占端口仍通过就绪门（require_ready 的就绪断言失效）");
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
}
