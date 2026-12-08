//! `conf_set` 跨进程锁的端到端自测（卡 `openmir2-mcp-conf-set-lock`）。
//!
//! 真的起多个 `mir2-mcp` 子进程（stdio JSON-RPC），对同一个 `<root>/M2GameSvr/Server.conf`
//! 并发执行 `conf_set`。覆盖卡面 A1（并发互斥）、A2（锁冲突有界 + 结构化错误）、
//! A4（残留锁自愈 / 活锁不得被抢）。
//!
//! 用例只依赖公开行为（工具回包 + 盘上文件），不读 `conf.rs` 内部状态；并发窗口用生产代码里
//! 文档化的测试接缝 `MIR2_MCP_CONF_TEST_HOLD_AFTER_RENAME_MS` 放大（未设置时为空操作）。
//!
//! 依赖 `MIR2_MCP_CONF_TEST_*` 注入接缝的用例标了 `#[cfg(debug_assertions)]`：A9 要求这些
//! 接缝在 release 里完全无效，因此同一批用例在 release profile 下按设计不编译；release 的
//! 对应覆盖是 `conf.rs` 单测 `test_seams_are_inert_in_release` 与不依赖注入的 e2e（活锁超时 /
//! 死 pid 回收 / 宽限边界 / 拒绝路径零写）。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const PROTOCOL_VERSION: &str = "2025-11-25";

/// 每个进程的写入轮数（卡面要求 ≥50）。
const ROUNDS_PER_PROCESS: usize = 50;
/// 测试接缝：rename 与回读之间停住多久（毫秒），放大互滚窗口。
const HOLD_AFTER_RENAME_MS: u64 = 60;

// ---------------------------------------------------------------------------
// MCP 子进程（与 mcp_e2e.rs 同形态的最小副本）
// ---------------------------------------------------------------------------

struct McpProc {
    child: Child,
    stdin: Option<ChildStdin>,
    rx: Receiver<String>,
    next_id: u64,
    reader: Option<std::thread::JoinHandle<()>>,
    stderr_rx: Option<Receiver<String>>,
    stderr_reader: Option<std::thread::JoinHandle<()>>,
}

impl McpProc {
    fn start(root: &Path, extra_env: &[(&str, String)]) -> Self {
        Self::start_impl(root, extra_env, false)
    }

    /// 同 [`McpProc::start`]，但把子进程 stderr 逐行接进通道（供断言结构化诊断行）。
    fn start_capture_stderr(root: &Path, extra_env: &[(&str, String)]) -> Self {
        Self::start_impl(root, extra_env, true)
    }

    fn start_impl(root: &Path, extra_env: &[(&str, String)], capture_stderr: bool) -> Self {
        let exe = env!("CARGO_BIN_EXE_mir2-mcp");
        let mut command = Command::new(exe);
        command.arg("--root").arg(root);
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if capture_stderr {
                Stdio::piped()
            } else {
                Stdio::inherit()
            })
            .spawn()
            .expect("spawn mir2-mcp");
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let (stderr_rx, stderr_reader) = if capture_stderr {
            let stderr = child.stderr.take().expect("stderr");
            let (tx, rx) = mpsc::channel();
            let reader = std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines() {
                    let Ok(line) = line else { break };
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
            (Some(rx), Some(reader))
        } else {
            (None, None)
        };
        Self {
            child,
            stdin,
            rx,
            next_id: 1,
            reader: Some(reader),
            stderr_rx,
            stderr_reader,
        }
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin 未关闭");
        writeln!(stdin, "{message}").expect("写 JSON-RPC");
        stdin.flush().expect("flush");
    }

    fn notify(&mut self, method: &str) {
        self.send(&json!({"jsonrpc": "2.0", "method": method}));
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.wait_for_id(id)
    }

    fn wait_for_id(&mut self, id: u64) -> Value {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "等 JSON-RPC 响应 id={id} 超时");
            let line = self
                .rx
                .recv_timeout(remaining)
                .unwrap_or_else(|_| panic!("等 JSON-RPC 响应 id={id} 超时"));
            let value: Value = serde_json::from_str(&line)
                .unwrap_or_else(|e| panic!("服务端输出不是 JSON：{e}；原文：{line}"));
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return value;
            }
        }
    }

    /// 等一条 `mir2-mcp conf_lock_diagnostic {json}` stderr 行；按 `event` 过滤。
    ///
    /// 只用于 `start_capture_stderr` 启动的子进程；非诊断行直接丢弃。
    fn wait_for_diagnostic(&self, event: &str, timeout: Duration) -> Value {
        let rx = self
            .stderr_rx
            .as_ref()
            .expect("需 start_capture_stderr 才能读子进程 stderr");
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "等 stderr 诊断 event={event} 超时");
            let line = rx.recv_timeout(remaining).expect("stderr 通道提前关闭");
            let Some(rest) = line.strip_prefix("mir2-mcp conf_lock_diagnostic ") else {
                continue;
            };
            let value: Value = serde_json::from_str(rest)
                .unwrap_or_else(|e| panic!("诊断行不是 JSON：{e}；原文：{line}"));
            if value.get("event").and_then(Value::as_str) == Some(event) {
                return value;
            }
        }
    }

    fn call_tool(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }

    fn initialize(&mut self) {
        self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "mir2-mcp-conf-lock-e2e", "version": "0"},
            }),
        );
        self.notify("notifications/initialized");
    }

    fn shutdown(mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match self.child.try_wait().expect("try_wait") {
                Some(status) => {
                    assert!(status.success(), "子进程非零退出：{status}");
                    break;
                }
                None => {
                    if Instant::now() >= deadline {
                        let _ = self.child.kill();
                        let _ = self.child.wait();
                        panic!("关闭 stdin 后子进程 30s 内未退出");
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        if let Some(reader) = self.stderr_reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for McpProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------
// 夹具
// ---------------------------------------------------------------------------

const FIXTURE: &[u8] = b"\xEF\xBB\xBF[DataBase]\r\nDbType=MySQL\r\n\r\n[Setup]\r\nMonsterPowerRate=10\r\nGenMonRate=10\r\n";

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "mir2-mcp-conf-lock-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("M2GameSvr")).expect("mkdir");
        std::fs::write(path.join("M2GameSvr").join("Server.conf"), FIXTURE).expect("写夹具");
        Self { path }
    }

    fn conf_path(&self) -> PathBuf {
        self.path.join("M2GameSvr").join("Server.conf")
    }

    fn lock_path(&self) -> PathBuf {
        self.path.join("M2GameSvr").join("Server.conf.lock")
    }

    fn dir_entries(&self) -> Vec<String> {
        std::fs::read_dir(self.path.join("M2GameSvr"))
            .expect("read_dir")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn residue(&self) -> Vec<String> {
        self.dir_entries()
            .into_iter()
            .filter(|n| n.contains(".lock") || n.ends_with(".tmp") || n.contains(".stale"))
            .collect()
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn structured(response: &Value) -> &Value {
    response
        .get("result")
        .and_then(|r| r.get("structuredContent"))
        .unwrap_or_else(|| panic!("响应缺 result.structuredContent：{response}"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn lock_body(pid: u32, acquired_ms: u64) -> String {
    format!("pid={pid}\nacq_ms={acquired_ms}\nnonce=test-{pid}-{acquired_ms}\n")
}

/// 从文件字节里取 `GenMonRate=` 的值（夹具格式固定）。
fn genmonrate(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .find_map(|line| line.trim().strip_prefix("GenMonRate="))
        .map(|v| v.trim().to_string())
        .expect("夹具里必须有 GenMonRate")
}

/// 按夹具把 `GenMonRate` 替换成 `value` 后的完整文件字节（A1 断言「完整结果」）。
fn fixture_with_rate(value: &str) -> Vec<u8> {
    String::from_utf8_lossy(FIXTURE)
        .replace("GenMonRate=10", &format!("GenMonRate={value}"))
        .into_bytes()
}

fn write_rounds(proc: &mut McpProc, start: u32) -> Vec<Value> {
    let mut out = Vec::with_capacity(ROUNDS_PER_PROCESS);
    for i in 0..ROUNDS_PER_PROCESS {
        let value = (start + u32::try_from(i).expect("轮数适合 u32")).to_string();
        let response = proc.call_tool(
            "conf_set",
            json!({"section": "Setup", "key": "GenMonRate", "value": value}),
        );
        out.push(response);
    }
    out
}

// ---------------------------------------------------------------------------
// A1：并发互斥
// ---------------------------------------------------------------------------

/// 两个进程各写 50 轮同一个键；锁必须让「读 → 备份 → rename → 回读 → 回滚」整段串行。
///
/// 断言：所有回包 ok/wrote=true 且 readback 等于请求值（无互滚错误）；最终文件逐字节等于
/// 某一轮完整结果；目录里没有 `.tmp` / `.lock` / `.stale` 残留。
#[test]
fn concurrent_conf_set_is_serialized_across_processes() {
    let root = TempRoot::new("concurrent");
    let env = [
        (
            "MIR2_MCP_CONF_LOCK_TIMEOUT_MS",
            (ROUNDS_PER_PROCESS as u64 * HOLD_AFTER_RENAME_MS * 4 + 10_000).to_string(),
        ),
        (
            "MIR2_MCP_CONF_TEST_HOLD_AFTER_RENAME_MS",
            HOLD_AFTER_RENAME_MS.to_string(),
        ),
    ];

    let mut first = McpProc::start(&root.path, &env);
    let mut second = McpProc::start(&root.path, &env);
    first.initialize();
    second.initialize();

    // 两段互不重叠的值域（白名单上界 1000）：最终值可以唯一指认「最后一个写者」。
    let a = std::thread::spawn(move || {
        let responses = write_rounds(&mut first, 101);
        first.shutdown();
        responses
    });
    let b = std::thread::spawn(move || {
        let responses = write_rounds(&mut second, 201);
        second.shutdown();
        responses
    });
    let mut responses = a.join().expect("A 进程线程");
    responses.extend(b.join().expect("B 进程线程"));

    assert_eq!(responses.len(), ROUNDS_PER_PROCESS * 2);
    for response in &responses {
        let body = structured(response);
        assert_eq!(body["ok"], true, "并发写不得失败：{response}");
        assert_eq!(body["wrote"], true, "{response}");
        assert_eq!(body["changed"], true, "{response}");
        let value = body["new_value"].as_str().expect("new_value");
        assert_eq!(
            body["readback_value"], value,
            "回读必须是自己写的值：{response}"
        );
    }

    let final_bytes = std::fs::read(root.conf_path()).expect("读最终文件");
    let final_value = genmonrate(&final_bytes);
    let final_num: u32 = final_value.parse().expect("值必须是整数");
    assert!(
        (101..=150).contains(&final_num) || (201..=250).contains(&final_num),
        "最终值必须来自某一轮的完整结果：{final_value}"
    );
    assert_eq!(
        final_bytes,
        fixture_with_rate(&final_value),
        "最终文件必须逐字节等于「夹具 + 某一个完整值」，不得交错"
    );

    let residue = root.residue();
    assert!(
        residue.is_empty(),
        "结束时不得有锁/临时文件残留：{residue:?}"
    );
}

// ---------------------------------------------------------------------------
// A2：锁冲突有界 + 结构化错误
// ---------------------------------------------------------------------------

/// 另一进程持有**活锁**（pid = 本测试进程，仍在运行）时，`conf_set` 必须在有界时间内返回
/// `conf_lock_timeout`，且不改文件、不删/改写他人的锁、不 panic（进程随后仍能正常服务）。
#[test]
fn held_lock_times_out_with_structured_error() {
    let root = TempRoot::new("held");
    let before = std::fs::read(root.conf_path()).expect("读写前");
    let lock = root.lock_path();
    let body = lock_body(std::process::id(), now_ms());
    std::fs::write(&lock, &body).expect("写活锁");
    let lock_before = std::fs::read(&lock).expect("读锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "400".to_string()),
            // 阈值远大于锁年龄 ⇒ 纯「抢不到」，与残留接管路径无关。
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "30000".to_string()),
        ],
    );
    proc.initialize();

    let started = Instant::now();
    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "77"}),
    );
    let elapsed = started.elapsed();

    assert_eq!(response["result"]["isError"], true, "{response}");
    let body = structured(&response);
    assert_eq!(body["code"], "conf_lock_timeout", "{response}");
    assert_eq!(body["ok"], false, "{response}");
    assert_eq!(body["wrote"], false, "{response}");
    assert_eq!(body["timeout_ms"], 400, "{response}");
    assert!(
        elapsed >= Duration::from_millis(300),
        "必须有界等待而不是立即失败：{elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "超时必须有界：{elapsed:?}"
    );

    assert_eq!(
        std::fs::read(root.conf_path()).expect("读文件"),
        before,
        "锁冲突路径不得改文件"
    );
    assert_eq!(
        std::fs::read(&lock).expect("读锁"),
        lock_before,
        "不得删除/改写他人持有的活锁"
    );

    // 进程仍存活且服务正常（没有 panic/退出）。
    let got = proc.call_tool("conf_get", json!({"section": "Setup", "key": "GenMonRate"}));
    assert_eq!(structured(&got)["value"], "10", "{got}");
    proc.shutdown();
}

// ---------------------------------------------------------------------------
// A4：残留锁自愈 / 活锁不得被抢
// ---------------------------------------------------------------------------

/// 模拟「持有者被强杀留下锁文件」：pid 已死 + 时间戳超过 stale 阈值 ⇒ 后续 `conf_set`
/// 接管旧锁并成功写入，结束后锁文件被正常释放。
#[test]
fn dead_holder_lock_is_reclaimed_after_timeout() {
    let root = TempRoot::new("dead-holder");
    let dead = dead_pid();
    let lock = root.lock_path();
    std::fs::write(&lock, lock_body(dead, now_ms().saturating_sub(10_000))).expect("写残留锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "4000".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "500".to_string()),
        ],
    );
    proc.initialize();

    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "55"}),
    );
    let body = structured(&response);
    assert_eq!(body["ok"], true, "死锁必须可自愈：{response}");
    assert_eq!(body["wrote"], true, "{response}");
    assert_eq!(body["readback_value"], "55", "{response}");
    assert_eq!(
        genmonrate(&std::fs::read(root.conf_path()).expect("读")),
        "55"
    );
    assert!(!lock.exists(), "接管成功并写完后锁文件应被释放");
    assert!(root.residue().is_empty(), "残留：{:?}", root.residue());

    proc.shutdown();
}

/// 负例（证明「进程是否还活着」真的参与判定）：锁文件很老（远超 stale 阈值），但持有者
/// **仍存活** ⇒ 接管方必须超时失败，绝不能抢走活锁。
#[test]
fn live_holder_lock_is_never_stolen_even_if_old() {
    let root = TempRoot::new("live-holder");
    let before = std::fs::read(root.conf_path()).expect("读写前");
    let lock = root.lock_path();
    let body = lock_body(std::process::id(), now_ms().saturating_sub(60_000));
    std::fs::write(&lock, &body).expect("写老但活的锁");
    let lock_before = std::fs::read(&lock).expect("读锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "400".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "200".to_string()),
        ],
    );
    proc.initialize();

    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "66"}),
    );
    let body = structured(&response);
    assert_eq!(body["code"], "conf_lock_timeout", "{response}");
    assert_eq!(body["wrote"], false, "{response}");
    assert_eq!(
        std::fs::read(root.conf_path()).expect("读"),
        before,
        "活锁场景不得改文件"
    );
    assert_eq!(
        std::fs::read(&lock).expect("读锁"),
        lock_before,
        "活锁不得被接管/改写"
    );

    proc.shutdown();
}

// ---------------------------------------------------------------------------
// 跟进卡 `openmir2-mcp-conf-lock-edge-cases`：探测不可用 / pid 复用 / 残留清理
// ---------------------------------------------------------------------------

/// 在目录里按「名字含 `contains` 且以 `suffix` 结尾」找第一个文件。
#[cfg(debug_assertions)]
fn find_residue(dir: &Path, contains: &str, suffix: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            let name = p
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            name.contains(contains) && name.ends_with(suffix)
        })
}

/// A1：进程探测不可用（`Unknown`）⇒ 保守视为「活」，**不得**接管超龄残留锁。
///
/// 锁里的 pid 已死、年龄远超阈值；唯一让接管失效的是「探测不可用」。把 Unknown 改判成
/// Dead 会让本用例变红（变异自证见 patch body）。
#[cfg(debug_assertions)]
#[test]
fn unknown_process_probe_never_takes_over_stale_lock() {
    let root = TempRoot::new("probe-unknown");
    let before = std::fs::read(root.conf_path()).expect("读写前");
    let lock = root.lock_path();
    let body = lock_body(dead_pid(), now_ms().saturating_sub(60_000));
    std::fs::write(&lock, &body).expect("写残留锁");
    let lock_before = std::fs::read(&lock).expect("读锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "400".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "100".to_string()),
            ("MIR2_MCP_CONF_TEST_PROCESS_PROBE", "unknown".to_string()),
        ],
    );
    proc.initialize();

    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "71"}),
    );
    assert_eq!(
        structured(&response)["code"],
        "conf_lock_timeout",
        "探测不可用时必须保守放行不了（不得接管）：{response}"
    );
    assert_eq!(
        std::fs::read(&lock).expect("读锁"),
        lock_before,
        "探测不可用时不得接管/改写残留锁"
    );
    assert_eq!(
        std::fs::read(root.conf_path()).expect("读文件"),
        before,
        "探测不可用时不得改文件"
    );

    proc.shutdown();
}

/// A2：pid 仍活但**启动时刻与锁里记录的不一致** ⇒ 判定 pid 复用（死痕迹），必须可回收。
#[cfg(debug_assertions)]
#[test]
fn reused_pid_lock_is_reclaimed_when_start_time_differs() {
    let root = TempRoot::new("pid-reuse");
    let lock = root.lock_path();
    // 探测固定返回 `alive:999`；锁里记录的是另一时刻 `1` ⇒ 不是同一个进程。
    std::fs::write(
        &lock,
        format!(
            "pid={}\nacq_ms={}\nstart=1\nnonce=x\n",
            std::process::id(),
            now_ms().saturating_sub(10_000)
        ),
    )
    .expect("写复用 pid 的残留锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "4000".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "500".to_string()),
            ("MIR2_MCP_CONF_TEST_PROCESS_PROBE", "alive:999".to_string()),
        ],
    );
    proc.initialize();

    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "72"}),
    );
    let body = structured(&response);
    assert_eq!(body["ok"], true, "pid 复用的死痕迹必须可回收：{response}");
    assert_eq!(body["wrote"], true, "{response}");
    assert_eq!(body["readback_value"], "72", "{response}");
    assert!(!lock.exists(), "接管成功并写完后锁文件应被释放");

    proc.shutdown();
}

/// A2 负例：pid + 启动时刻都匹配 = 原持有者仍活 ⇒ 即使超龄也不得抢。
#[cfg(debug_assertions)]
#[test]
fn live_holder_with_matching_start_time_is_not_stolen() {
    let root = TempRoot::new("pid-live-match");
    let before = std::fs::read(root.conf_path()).expect("读写前");
    let lock = root.lock_path();
    std::fs::write(
        &lock,
        format!(
            "pid={}\nacq_ms={}\nstart=999\nnonce=x\n",
            std::process::id(),
            now_ms().saturating_sub(60_000)
        ),
    )
    .expect("写活锁");
    let lock_before = std::fs::read(&lock).expect("读锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "400".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "100".to_string()),
            ("MIR2_MCP_CONF_TEST_PROCESS_PROBE", "alive:999".to_string()),
        ],
    );
    proc.initialize();

    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "73"}),
    );
    assert_eq!(
        structured(&response)["code"],
        "conf_lock_timeout",
        "启动时刻一致 ⇒ 是原持有者，不得接管：{response}"
    );
    assert_eq!(
        std::fs::read(&lock).expect("读锁"),
        lock_before,
        "活锁不得被接管/改写"
    );
    assert_eq!(std::fs::read(root.conf_path()).expect("读文件"), before);

    proc.shutdown();
}

/// A3：崩溃残留清理——死痕迹（pid 死 / pid 复用）的 `.tmp`、`.stale.*` 在下次写成功时
/// 被清掉；**活进程持有**的 `.tmp` 不得删（持有者退出后下一轮再清）。
#[cfg(debug_assertions)]
#[test]
fn crash_residue_is_cleaned_but_live_holder_residue_is_kept() {
    let root = TempRoot::new("residue");
    let conf_dir = root.path.join("M2GameSvr");
    let conf_name = "Server.conf";
    let old = now_ms().saturating_sub(10_000);

    // 1) 活进程持有的 `.tmp`：崩溃接缝让子进程写完 tmp 后失败，子进程继续存活。
    let mut owner = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_TEST_FAIL_AFTER_TMP_WRITE", "1".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "300".to_string()),
        ],
    );
    owner.initialize();
    let response = owner.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "81"}),
    );
    assert_eq!(response["result"]["isError"], true, "{response}");
    let live_tmp =
        find_residue(&conf_dir, ".mir2-mcp.", ".tmp").expect("崩溃接缝必须留下 .tmp 残留");

    // 2) 伪造两类「确证已死」的残留：死 pid；以及 pid 活（本测试进程）但启动时刻不匹配。
    let dead = dead_pid();
    let dead_tmp = conf_dir.join(format!(".{conf_name}.mir2-mcp.{dead}.1.{old}.0.tmp"));
    std::fs::write(&dead_tmp, b"junk").expect("伪造死 pid .tmp");
    let reused_tmp = conf_dir.join(format!(
        ".{conf_name}.mir2-mcp.{}.1.{old}.0.tmp",
        std::process::id()
    ));
    std::fs::write(&reused_tmp, b"junk").expect("伪造 pid 复用 .tmp");
    let dead_stale = conf_dir.join(format!(".{conf_name}.lock.stale.{dead}.1.{old}.0"));
    // 内容也写 `start=1`：即使 pid 被后续进程复用，启动时刻不匹配仍判死痕迹。
    std::fs::write(
        &dead_stale,
        format!("pid={dead}\nacq_ms={old}\nstart=1\nnonce=x\n"),
    )
    .expect("伪造死 pid .stale");

    // 让活进程那份残留超过 stale 阈值（否则「保留」可能只是因为年龄不够）。
    std::thread::sleep(Duration::from_millis(500));

    // 3) 另一个进程写一次：清理死痕迹，但活进程持有的 tmp 保留。
    let mut cleaner = McpProc::start(
        &root.path,
        &[("MIR2_MCP_CONF_LOCK_STALE_MS", "300".to_string())],
    );
    cleaner.initialize();
    let response = cleaner.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "82"}),
    );
    assert_eq!(
        structured(&response)["ok"],
        true,
        "清理轮写成功：{response}"
    );
    assert!(!dead_tmp.exists(), "死 pid 的 .tmp 必须被清理");
    assert!(!reused_tmp.exists(), "pid 复用的 .tmp 必须被清理");
    assert!(!dead_stale.exists(), "死 pid 的 .stale 必须被清理");
    assert!(live_tmp.exists(), "活进程持有的 .tmp 不得删除");

    // 4) 持有者退出 ⇒ 变成死痕迹 ⇒ 下一轮写清掉。
    owner.shutdown();
    std::thread::sleep(Duration::from_millis(500));
    let response = cleaner.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "83"}),
    );
    assert_eq!(
        structured(&response)["ok"],
        true,
        "第二轮写成功：{response}"
    );
    assert!(!live_tmp.exists(), "持有者退出后 .tmp 必须被清理");
    cleaner.shutdown();

    let leftovers = root.residue();
    assert!(
        leftovers.is_empty(),
        "目录里只剩目标文件，残留：{leftovers:?}"
    );
}

/// ④ 并发接管：每轮留一个「死持有者 + 超龄」的锁，再让多个进程并发抢；N 轮后目录里
/// 只剩 `Server.conf`（没有 `.stale.*` / `.tmp` / `.lock` 残留）。
#[test]
fn concurrent_stale_takeover_leaves_only_target_file() {
    let root = TempRoot::new("takeover-rounds");
    const ROUNDS: usize = 5;
    const WRITERS: usize = 3;
    // F7：预算按「timeout + 探测上界 × 轮数」推导，不再写死 8s。
    // 每个 writer 的 acquire 最坏 = timeout + 一次探测上界；3 个 writer 可能各探测一次，
    // 外加 2 个探测上界给「winner 释放后重新接管」，再留 20s 满载余量：
    // 默认探测上界 2000ms ⇒ 2000 × (WRITERS + 2) + 20000 = 30000ms。
    // （reviewer 在 12 个 CPU burner 下曾见 waited_ms=8421，旧 8000ms 预算被正常满载
    // 探测/排队打破；30s ≈ 3.5× 该观测值，仍能在真实死锁时于一个有界时间内失败。）
    const PROBE_TIMEOUT_MS: u64 = 2_000;
    const LOCK_TIMEOUT_MS: u64 = PROBE_TIMEOUT_MS * (WRITERS as u64 + 2) + 20_000;
    let env = [
        ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", LOCK_TIMEOUT_MS.to_string()),
        ("MIR2_MCP_CONF_LOCK_STALE_MS", "100".to_string()),
        (
            "MIR2_MCP_CONF_PROBE_TIMEOUT_MS",
            PROBE_TIMEOUT_MS.to_string(),
        ),
    ];

    for round in 0..ROUNDS {
        // 死持有者 + 超龄；`start=1` 保证即使 pid 被新进程复用也判成死痕迹。
        let dead = dead_pid();
        let old = now_ms().saturating_sub(5_000);
        std::fs::write(
            root.lock_path(),
            format!("pid={dead}\nacq_ms={old}\nstart=1\nnonce=dead-{round}\n"),
        )
        .expect("写死锁");
        std::thread::sleep(Duration::from_millis(150));

        let writers: Vec<McpProc> = (0..WRITERS)
            .map(|_| {
                let mut proc = McpProc::start(&root.path, &env);
                proc.initialize();
                proc
            })
            .collect();
        let handles: Vec<_> = writers
            .into_iter()
            .enumerate()
            .map(|(idx, mut proc)| {
                let value = (101 + round * WRITERS + idx).to_string();
                std::thread::spawn(move || {
                    let response = proc.call_tool(
                        "conf_set",
                        json!({"section": "Setup", "key": "GenMonRate", "value": value}),
                    );
                    proc.shutdown();
                    response
                })
            })
            .collect();
        for handle in handles {
            let response = handle.join().expect("writer thread");
            let body = structured(&response);
            assert_eq!(body["ok"], true, "第 {round} 轮接管写必须成功：{response}");
        }

        let residue = root.residue();
        assert!(
            residue.is_empty(),
            "第 {round} 轮并发接管后不得有残留：{residue:?}"
        );
    }

    let mut entries = root.dir_entries();
    entries.sort();
    assert_eq!(
        entries,
        vec!["Server.conf".to_string()],
        "目录里只剩目标文件"
    );
}

/// 等待 marker 文件里出现某一行（按事件同步，而不是固定 sleep 对齐）。
#[cfg(debug_assertions)]
fn wait_for_marker(path: &Path, needle: &str, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(text) = std::fs::read_to_string(path) {
            if text.lines().any(|line| line.trim() == needle) {
                return;
            }
        }
        if Instant::now() >= deadline {
            let seen = std::fs::read_to_string(path).unwrap_or_default();
            panic!(
                "marker {} 未在 {timeout:?} 内出现 {needle:?}；已见：{seen:?}",
                path.display()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(debug_assertions)]
fn marker_text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// ④ 三路竞态（放回成功路径）：判定「死锁」之后、rename 之前，原位置被**新锁**替换 ⇒
/// 搬走的是新锁，必须放回原处：不得删活锁，也不得留下 `.stale.*`。
///
/// A10 哨兵：必须看到 `hold-start`（接管者进入 rename 前窗口）与 `putback-restored`
/// （确实走到了「搬走替换锁 → 放回」分支）；任一个没出现，用例直接失败。
#[cfg(debug_assertions)]
#[test]
fn takeover_race_restores_replacement_lock_without_residue() {
    let root = TempRoot::new("takeover-race");
    let marker = root.path.join("race-marker.log");
    let marker_arg = marker.display().to_string();
    let dead = dead_pid();
    let old = now_ms().saturating_sub(10_000);
    std::fs::write(
        root.lock_path(),
        format!("pid={dead}\nacq_ms={old}\nstart=1\nnonce=dead-race\n"),
    )
    .expect("写死锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "3000".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "100".to_string()),
            (
                "MIR2_MCP_CONF_TEST_HOLD_BEFORE_TAKEOVER_RENAME_MS",
                "500".to_string(),
            ),
            (
                "MIR2_MCP_CONF_TEST_TAKEOVER_RACE_MARKER",
                marker_arg.clone(),
            ),
        ],
    );
    proc.initialize();

    let handle = std::thread::spawn(move || {
        let response = proc.call_tool(
            "conf_set",
            json!({"section": "Setup", "key": "GenMonRate", "value": "74"}),
        );
        proc.shutdown();
        response
    });

    // 哨兵①：子进程已读完死锁、进入接缝睡眠；此刻把原位置的锁换成「活锁」。
    wait_for_marker(&marker, "hold-start", Duration::from_secs(15));
    let live_bytes = format!(
        "pid={}\nacq_ms={}\nnonce=live-replacement\n",
        std::process::id(),
        now_ms()
    )
    .into_bytes();
    std::fs::write(root.lock_path(), &live_bytes).expect("写活锁");

    // 哨兵②：确实走到了「搬走替换锁 → 放回」分支（没走到就失败）。
    wait_for_marker(&marker, "putback-restored", Duration::from_secs(15));

    let response = handle.join().expect("conf_set thread");
    assert_eq!(
        structured(&response)["code"],
        "conf_lock_timeout",
        "替换进来的活锁不得被接管：{response}"
    );
    assert_eq!(
        std::fs::read(root.lock_path()).expect("读锁"),
        live_bytes,
        "三路竞态搬走的新锁必须放回原处"
    );
    let stale: Vec<String> = root
        .dir_entries()
        .into_iter()
        .filter(|name| name.contains(".stale"))
        .collect();
    assert!(stale.is_empty(), "三路竞态不得留下 .stale.*：{stale:?}");
}

/// A1/A10：放回时 canonical 已被第三方活锁占用 ⇒ **必须放弃放回**，绝不 rename 覆盖。
/// 哨兵 `putback-abandoned` 证明走的是「canonical 被占」分支。
#[cfg(debug_assertions)]
#[test]
fn takeover_race_never_overwrites_third_party_lock_on_putback() {
    let root = TempRoot::new("takeover-race-abandon");
    let marker = root.path.join("race-marker.log");
    let marker_arg = marker.display().to_string();
    let dead = dead_pid();
    let old = now_ms().saturating_sub(10_000);
    std::fs::write(
        root.lock_path(),
        format!("pid={dead}\nacq_ms={old}\nstart=1\nnonce=dead-race2\n"),
    )
    .expect("写死锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "3000".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "100".to_string()),
            (
                "MIR2_MCP_CONF_TEST_HOLD_BEFORE_TAKEOVER_RENAME_MS",
                "400".to_string(),
            ),
            (
                "MIR2_MCP_CONF_TEST_HOLD_BEFORE_PUTBACK_MS",
                "1200".to_string(),
            ),
            (
                "MIR2_MCP_CONF_TEST_TAKEOVER_RACE_MARKER",
                marker_arg.clone(),
            ),
        ],
    );
    proc.initialize();

    let handle = std::thread::spawn(move || {
        let response = proc.call_tool(
            "conf_set",
            json!({"section": "Setup", "key": "GenMonRate", "value": "75"}),
        );
        proc.shutdown();
        response
    });

    wait_for_marker(&marker, "hold-start", Duration::from_secs(15));
    let replacement = format!(
        "pid={}\nacq_ms={}\nnonce=replacement-live\n",
        std::process::id(),
        now_ms()
    )
    .into_bytes();
    std::fs::write(root.lock_path(), &replacement).expect("写替换活锁");

    // 接管者搬走替换锁后进入 putback 窗口；此时第三人抢占 canonical。
    wait_for_marker(&marker, "putback", Duration::from_secs(15));
    let third = format!(
        "pid={}\nacq_ms={}\nnonce=third-party-live\n",
        std::process::id(),
        now_ms()
    )
    .into_bytes();
    std::fs::write(root.lock_path(), &third).expect("写第三方活锁");
    wait_for_marker(&marker, "putback-abandoned", Duration::from_secs(15));

    let response = handle.join().expect("conf_set thread");
    assert_eq!(
        structured(&response)["code"],
        "conf_lock_timeout",
        "canonical 被占时不得覆盖，最终超时：{response}"
    );
    assert_eq!(
        std::fs::read(root.lock_path()).expect("读锁"),
        third,
        "放回绝不得覆盖 canonical 上的第三方活锁"
    );
    let text = marker_text(&marker);
    assert!(
        text.lines().any(|line| line.trim() == "putback-abandoned"),
        "必须走到「canonical 被占 ⇒ 放弃放回」分支：{text:?}"
    );
}

// ---------------------------------------------------------------------------
// A2：空锁宽限 / A5：探测缓存 / A7：拒绝路径零写 / A8：delete-pending 重试
// ---------------------------------------------------------------------------

/// A2：0 字节锁在宽限内不得被抢（可能是正在写元数据的活锁）。
#[test]
fn empty_lock_is_not_stolen_within_grace() {
    let root = TempRoot::new("empty-grace");
    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "400".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "50".to_string()),
            // F6：宽限必须远大于「进程启动 + handler 排队」延迟。本用例只断言「宽限内不抢」，
            // 不让满载下的启动抖动把空锁年龄推过宽限（reviewer 曾在 release 满载下看到
            // 启动 >2000ms ⇒ 空锁按设计被回收 ⇒ ok=true，而非 conf_lock_timeout）。
            ("MIR2_MCP_CONF_LOCK_EMPTY_GRACE_MS", "600000".to_string()),
        ],
    );
    proc.initialize();
    // F6：initialize 之后再写 0 字节锁，保证被测时 age≈0（即使 handler 排队，也远小于
    // 600000ms 宽限）；400ms timeout 断言不受宽限值影响。
    let lock = root.lock_path();
    std::fs::write(&lock, b"").expect("写空锁");
    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "91"}),
    );
    assert_eq!(
        structured(&response)["code"],
        "conf_lock_timeout",
        "宽限内不得接管空锁：{response}"
    );
    assert_eq!(
        std::fs::read(&lock).expect("读锁"),
        b"",
        "宽限内空锁必须原样保留"
    );
    proc.shutdown();
}

/// A2：0 字节锁超过短宽限 ⇒ 判为崩溃残留，后续 conf_set 必须能恢复。
#[test]
fn empty_lock_is_reclaimed_after_grace() {
    let root = TempRoot::new("empty-reclaim");
    let lock = root.lock_path();
    std::fs::write(&lock, b"").expect("写空锁");
    std::thread::sleep(Duration::from_millis(400));

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "4000".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "50".to_string()),
            ("MIR2_MCP_CONF_LOCK_EMPTY_GRACE_MS", "150".to_string()),
        ],
    );
    proc.initialize();
    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "92"}),
    );
    let body = structured(&response);
    assert_eq!(body["ok"], true, "超龄空锁必须可回收：{response}");
    assert_eq!(body["wrote"], true, "{response}");
    assert_eq!(body["readback_value"], "92", "{response}");
    assert!(!lock.exists(), "回收后锁文件应被正常释放");
    proc.shutdown();
}

/// A5：等待循环里同一 pid 只探测一次（缓存）；`waited_ms` 的「有界」按探测**链**的结构上界判定。
///
/// 探测链（Windows）：`tasklist` 判活 → 失败后 `wmic` 取启动时刻 → `PowerShell` 回退
/// （`probe_process_impl` / `windows_process_start`），每条命令各自受
/// `MIR2_MCP_CONF_PROBE_TIMEOUT_MS` 硬约束（`run_probe_command` 到点 kill 并按 `Unknown`
/// 保守处理）。因此**一次探测**的最坏耗时是「命令数 × (探测上界 + 收尾余量)」，而不是单条
/// 命令的上界。旧断言 `waited <= 600 + 1500` 只按一条命令估，把链上第 2/3 条命令与 kill
/// 轮询的调度余量都算进了噪声：并发构建负载下会假红——2026-12-07 两次实测
/// `waited_ms=2153/2164`（≈ 600 + 一条 1500ms 超时命令 + 其 53/64ms kill 收尾），单跑复跑绿。
/// 判据改为结构上界：600 + 3 × (1500 + 500) = 7200ms，500ms 是单条命令「加载 + kill 轮询
/// （5ms 粒度）+ 终止回收」在并发负载下的调度余量（≈ 观测超出量的 8 倍；实战里 spawn 本身
/// 也可能滞留数百 ms）。缓存牙不动：probe 计数必须 == 1。
#[cfg(debug_assertions)]
#[test]
fn probe_results_are_cached_during_lock_wait() {
    const LOCK_TIMEOUT_MS: u64 = 600;
    const PROBE_TIMEOUT_MS: u64 = 1500;
    // 一次探测最多串行的有界命令数：Windows 3（tasklist / wmic / PowerShell），
    // Unix 只有 /proc 读取或 1 条 ps；取 Windows 上界，对两类平台都成立。
    const PROBE_CHAIN_COMMANDS: u64 = 3;
    // 单命令 kill 轮询（5ms 粒度）与满载调度延迟的收尾余量（见函数注释的两次实测）。
    const PROBE_COMMAND_CLOSE_MS: u64 = 500;
    let wait_cap_ms =
        LOCK_TIMEOUT_MS + PROBE_CHAIN_COMMANDS * (PROBE_TIMEOUT_MS + PROBE_COMMAND_CLOSE_MS);

    let root = TempRoot::new("probe-cache");
    let log = root.path.join("probe.log");
    let lock = root.lock_path();
    // 活持有者 + 超龄：每轮都会进入残留判定，但探测应只发生一次。
    std::fs::write(
        &lock,
        lock_body(std::process::id(), now_ms().saturating_sub(60_000)),
    )
    .expect("写活锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", LOCK_TIMEOUT_MS.to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "100".to_string()),
            (
                "MIR2_MCP_CONF_PROBE_TIMEOUT_MS",
                PROBE_TIMEOUT_MS.to_string(),
            ),
            ("MIR2_MCP_CONF_TEST_PROBE_LOG", log.display().to_string()),
        ],
    );
    proc.initialize();
    let started = Instant::now();
    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "93"}),
    );
    let elapsed = started.elapsed();

    assert_eq!(
        structured(&response)["code"],
        "conf_lock_timeout",
        "活锁不得被接管：{response}"
    );
    let waited = structured(&response)["waited_ms"]
        .as_u64()
        .expect("waited_ms");
    assert!(
        waited >= LOCK_TIMEOUT_MS,
        "活锁必须等满 timeout 才超时：waited_ms={waited}"
    );
    assert!(
        waited <= wait_cap_ms,
        "等待必须有界（timeout + 一次探测的链路上界 {wait_cap_ms}ms）：waited_ms={waited}"
    );
    // 客户端墙钟只允许比服务端 waited 多出 IPC/进程调度余量；「有界」以服务端 waited 为准。
    assert!(
        elapsed <= Duration::from_millis(waited) + Duration::from_millis(1_000),
        "客户端墙钟相对 waited 的额外开销必须有界：elapsed={elapsed:?} waited_ms={waited}"
    );
    let text = marker_text(&log);
    let probes = text.lines().filter(|l| !l.trim().is_empty()).count();
    // 负载取证/回归排查用：--nocapture 下可见本轮实际 waited 与 probe 数。
    eprintln!(
        "A5 waited_ms={waited} probes={probes} elapsed_ms={}",
        elapsed.as_millis()
    );
    assert_eq!(probes, 1, "同一 pid 的探测必须缓存；日志：{text:?}");
    proc.shutdown();
}

/// A7：`key_absent` 与同值 no-op 在取锁前判定——持锁者存在时也返回原拒绝码，
/// 且不建/删/改写锁文件、不跑 cleanup。
#[test]
fn rejection_and_noop_paths_never_touch_lock() {
    let root = TempRoot::new("reject-lock");
    // 缺 MonsterPowerRate（白名单活键）用于 key_absent；GenMonRate 用于同值 no-op。
    std::fs::write(
        root.conf_path(),
        b"\xEF\xBB\xBF[Setup]\r\nGenMonRate=10\r\n",
    )
    .expect("写夹具");
    let lock = root.lock_path();
    let lock_bytes = lock_body(std::process::id(), now_ms()).into_bytes();
    std::fs::write(&lock, &lock_bytes).expect("写活锁");

    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "400".to_string()),
            ("MIR2_MCP_CONF_LOCK_STALE_MS", "30000".to_string()),
        ],
    );
    proc.initialize();

    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "MonsterPowerRate", "value": "20"}),
    );
    assert_eq!(
        structured(&response)["code"],
        "key_absent",
        "持锁者存在时 key_absent 也必须原样返回（不得 conf_lock_timeout）：{response}"
    );

    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "10"}),
    );
    let body = structured(&response);
    assert_eq!(body["ok"], true, "{response}");
    assert_eq!(body["wrote"], false, "同值必须 no-op：{response}");
    assert_eq!(body["changed"], false, "{response}");

    assert_eq!(
        std::fs::read(&lock).expect("读锁"),
        lock_bytes,
        "拒绝/只读路径不得创建、删除或改写锁"
    );
    proc.shutdown();
}

/// A8（Windows）：delete-pending 的 `ERROR_ACCESS_DENIED` 必须进入外层重试；
/// 窗口小于 timeout ⇒ 最终成功；窗口大于 timeout ⇒ `conf_lock_timeout`，绝不是 `io_error`。
#[cfg(all(windows, debug_assertions))]
#[test]
fn delete_pending_access_denied_retries_until_success_or_timeout() {
    let root = TempRoot::new("delete-pending-ok");
    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "3000".to_string()),
            ("MIR2_MCP_CONF_TEST_CREATE_NEW_DENIED_MS", "300".to_string()),
        ],
    );
    proc.initialize();
    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "94"}),
    );
    let body = structured(&response);
    assert_eq!(
        body["ok"], true,
        "delete-pending 必须走外层重试最终成功（不得 io_error）：{response}"
    );
    assert_eq!(body["wrote"], true, "{response}");
    assert_eq!(body["readback_value"], "94", "{response}");
    proc.shutdown();

    let root = TempRoot::new("delete-pending-timeout");
    let mut proc = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "200".to_string()),
            (
                "MIR2_MCP_CONF_TEST_CREATE_NEW_DENIED_MS",
                "3000".to_string(),
            ),
        ],
    );
    proc.initialize();
    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "95"}),
    );
    assert_eq!(
        structured(&response)["code"],
        "conf_lock_timeout",
        "delete-pending 持续超过 timeout 必须返回 conf_lock_timeout，而不是 io_error：{response}"
    );
    proc.shutdown();
}

/// F1/A2：慢的「本进程启动时刻」探测（模拟 1.9s 慢 wmic）必须不再把活持有者的锁暴露成
/// 可回收空锁。
///
/// 修复前：`create_new` 与元数据写入之间包含 `own_process_start` 探测，空窗可超过默认
/// 2000ms 宽限 ⇒ B 回收 A 的空锁、写 222 并 ok 返回；A 恢复后写 111 ⇒ 最终 111，B 已确认
/// 的 222 被静默覆盖（双持有者/丢更新）。
/// 修复后：`create_new` 后立刻写 pid/acq_ms/nonce（不含 start），探测慢只影响 start 后补；
/// B 只能等 A 释放后再写 ⇒ 最终 222。
///
/// 哨兵 `own-start-delay` 证明 A 确实进入了慢探测窗口（按事件同步，不靠固定 sleep）。
#[cfg(debug_assertions)]
#[test]
fn slow_own_start_probe_never_exposes_empty_lock() {
    let root = TempRoot::new("slow-own-start");
    let marker = root.path.join("own-start-marker.log");
    let marker_arg = marker.display().to_string();

    let mut first = McpProc::start(
        &root.path,
        &[
            ("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "10000".to_string()),
            // 模拟慢探测：3s（> 默认空锁宽限 2000ms）。修复前这段落在空锁窗口内。
            ("MIR2_MCP_CONF_TEST_OWN_START_DELAY_MS", "3000".to_string()),
            ("MIR2_MCP_CONF_TEST_OWN_START_MARKER", marker_arg),
        ],
    );
    first.initialize();
    let handle = std::thread::spawn(move || {
        let response = first.call_tool(
            "conf_set",
            json!({"section": "Setup", "key": "GenMonRate", "value": "111"}),
        );
        first.shutdown();
        response
    });

    // 哨兵：A 已进入慢探测窗口（修复后在最小身份写盘之后；旧代码在空锁期间）。
    wait_for_marker(&marker, "own-start-delay", Duration::from_secs(15));

    // B 在 A 的窗口内并发写同一个键。
    let mut second = McpProc::start(
        &root.path,
        &[("MIR2_MCP_CONF_LOCK_TIMEOUT_MS", "10000".to_string())],
    );
    second.initialize();
    let b = second.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "222"}),
    );
    let a = handle.join().expect("A thread");

    let b_body = structured(&b);
    assert_eq!(b_body["ok"], true, "B 必须成功（不得超时/io_error）：{b}");
    assert_eq!(b_body["readback_value"], "222", "B 回读必须是自己的值：{b}");
    let a_body = structured(&a);
    assert_eq!(a_body["ok"], true, "A 必须成功：{a}");
    assert_eq!(a_body["readback_value"], "111", "A 回读必须是自己的值：{a}");

    let final_value = genmonrate(&std::fs::read(root.conf_path()).expect("读最终文件"));
    assert_eq!(
        final_value, "222",
        "B 已确认的 222 不得被 A 静默覆盖（慢探测暴露空锁 ⇒ 双持有者/丢更新）"
    );
    assert!(!root.lock_path().exists(), "结束后不得残留锁");
    second.shutdown();
}

// ---------------------------------------------------------------------------
// 辅助：拿一个「确定已死」的 pid
// ---------------------------------------------------------------------------

fn dead_pid() -> u32 {
    for _ in 0..8 {
        let mut child = {
            #[cfg(windows)]
            {
                Command::new("cmd")
                    .args(["/C", "exit", "0"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("spawn 短命子进程")
            }
            #[cfg(unix)]
            {
                Command::new("true")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .expect("spawn true")
            }
        };
        let pid = child.id();
        let _ = child.wait();
        if !pid_is_alive(pid) {
            return pid;
        }
    }
    panic!("找不到确定的死 pid（连续 8 次短命子进程 pid 都被复用）");
}

fn pid_is_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        let output = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .expect("tasklist");
        let wanted = pid.to_string();
        String::from_utf8_lossy(&output.stdout).lines().any(|line| {
            line.split(',')
                .any(|field| field.trim().trim_matches('"') == wanted)
        })
    }
    #[cfg(unix)]
    {
        Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = pid;
        false
    }
}

// ---------------------------------------------------------------------------
// A1/A2/A4：释放失败可观测 + 外部句柄关闭后自愈（真机 Windows 句柄）
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn open_without_share_delete(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ(0x1) | FILE_SHARE_WRITE(0x2)：**不含** FILE_SHARE_DELETE(0x4)。
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x2)
        .open(path)
}

#[cfg(windows)]
fn read_lock_pid(path: &Path) -> u32 {
    let bytes = std::fs::read(path).expect("读锁文件");
    String::from_utf8_lossy(&bytes)
        .lines()
        .find_map(|line| line.trim().strip_prefix("pid="))
        .and_then(|value| value.trim().parse::<u32>().ok())
        .expect("锁文件里必须有 pid")
}

/// A1/A2：真实外部句柄（不含 `FILE_SHARE_DELETE`）占住锁文件 ⇒ 释放失败必须留下结构化
/// 诊断；句柄关闭后下一次 conf_set 自愈自己的残留，耗时远小于 5s timeout。
#[cfg(all(windows, debug_assertions))]
#[test]
fn release_failure_is_observable_and_self_heals_after_foreign_handle_closes() {
    let root = TempRoot::new("release-heal-e2e");
    let mut proc = McpProc::start_capture_stderr(
        &root.path,
        &[("MIR2_MCP_CONF_TEST_HOLD_AFTER_RENAME_MS", "800".to_string())],
    );
    proc.initialize();

    // 先发请求但不等待：子进程在 `rename` 与回读之间停 800ms，锁文件已存在。
    let id = proc.next_id;
    proc.next_id += 1;
    proc.send(&json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": "conf_set", "arguments": {
            "section": "Setup", "key": "GenMonRate", "value": "50"
        }},
    }));

    // 外部句柄：模拟第三方进程以不含 FILE_SHARE_DELETE 的方式打开锁文件。
    let lock_path = root.lock_path();
    // **卡 `openmir2-hygiene-wallclock-flaky-under-load`（2026-12-08）**：等锁文件出现是
    // **兜底等待**（结构化判据 = 锁文件出现且能被独占打开）；并行门禁下子进程启动/调度
    // 抖动会把 10s 吃紧 ⇒ 放宽到 30s（3×，仍能抓住「永真不出现」）。
    let deadline = Instant::now() + Duration::from_secs(30);
    let foreign = loop {
        if lock_path.exists() {
            if let Ok(file) = open_without_share_delete(&lock_path) {
                break file;
            }
        }
        assert!(Instant::now() < deadline, "等锁文件出现超时");
        std::thread::sleep(Duration::from_millis(5));
    };

    let response = proc.wait_for_id(id);
    assert_eq!(
        structured(&response)["ok"],
        json!(true),
        "首次 conf_set 必须成功：{response}"
    );
    assert!(lock_path.exists(), "外部句柄占住时释放必须失败（锁残留）");

    // A1：结构化诊断（路径 / errno / 身份）必须能从 stderr 观察到。
    let diag = proc.wait_for_diagnostic("release_failed", Duration::from_secs(30));
    let path_text = lock_path.display().to_string();
    assert_eq!(diag["lock_path"], json!(path_text));
    assert_eq!(diag["errno"], json!(32), "Windows sharing violation = 32");
    let lock_pid = read_lock_pid(&lock_path);
    assert_eq!(diag["pid"], json!(lock_pid));
    assert!(diag["nonce"]
        .as_str()
        .is_some_and(|nonce| !nonce.is_empty()));

    // A2：关闭外部句柄后立刻写：必须自愈成功，耗时远小于 5s timeout。
    drop(foreign);
    let started = Instant::now();
    let response = proc.call_tool(
        "conf_set",
        json!({"section": "Setup", "key": "GenMonRate", "value": "51"}),
    );
    let elapsed = started.elapsed();
    assert_eq!(
        structured(&response)["ok"],
        json!(true),
        "句柄关闭后下一次 conf_set 必须自愈成功：{response}"
    );
    // **卡 `openmir2-hygiene-wallclock-flaky-under-load`（2026-12-08）**：原 `elapsed < 2500ms`
    // 是**墙钟上界**——并行门禁下进程被抢占时 2.5s 会假红（本机 load 实测抖动可达数秒）。
    // 语义判据是「自愈成功」（上面的 ok==true）与「没有走满 5s 超时错误路径」；耗时只作
    // **诊断告警**（超阈值打印但不算 FAIL）。
    if elapsed >= Duration::from_millis(2500) {
        eprintln!(
            "WARN: 自愈后写入耗时 {elapsed:?} ≥ 2.5s（负载抖动；非判据，判据=ok==true 且无 5s 超时错误路径）"
        );
    }

    // A4：自愈回收留下 `release_recovered` 诊断，且写完后锁已释放。
    let recovered = proc.wait_for_diagnostic("release_recovered", Duration::from_secs(30));
    assert_eq!(recovered["lock_path"], json!(path_text));
    // 兜底等待（结构化判据 = 锁文件消失）；5s→30s 同上（负载敏感紧值）。
    let deadline = Instant::now() + Duration::from_secs(30);
    while lock_path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!lock_path.exists(), "自愈写完后锁必须释放");
}
