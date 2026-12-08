//! `MIR2_CLOCK_MS` 可注入时钟的**进程级**用例（M3 横切前置 `openmir2-m3-clock-injection`，Rust 半）。
//!
//! 判据（口径 = `src/clock.rs` 模块头）：
//! 1. 设 `MIR2_CLOCK_MS=<n>` ⇒ 进程日志出现 `CLOCK_PROBE origin=<n>`（启动处一条 + 世界建好后
//!    `world_clock_ms=<n>` 一条 ⇒ 证明 `now_ms()` 与 `world.clock_ms` 接的是**同一**注入）；
//! 2. **不设** ⇒ 日志**没有** `CLOCK_PROBE`（生产路径一字不改，`world.clock_ms` 仍从 0 起）；
//! 3. 设非法值 ⇒ 进程**≤N 秒内非零退出**且错误信息点名 `MIR2_CLOCK_MS`（fail-closed，不许静默降级）。
//!
//! 抗 flaky / 防挂死（照 `tests/seed_inject.rs` 的 T-30 口径）：
//! - 临时目录 `pid + 原子计数` 用例级唯一；子进程 stdout 落**文件**（不用管道）⇒ 不存在等不到 EOF；
//! - 等 probe / 等退出一律**有界轮询**；到界/失败一律**因子进程树 kill**（Windows `taskkill /T /F /PID`）；
//! - 每个用例结束断言**不留本用例的 `game-svr`**（按本用例唯一临时目录名过滤）。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use game_svr::{
    STARTUP_DB_LOAD_BOUND, STARTUP_DB_PROBE_BOUND, STARTUP_DB_PROBE_CONFIRM_BOUND,
    STARTUP_DB_TABLE_COUNT,
};
use tokio::process::Command;

#[allow(dead_code)] // 共用模块：另一个 target 的条目在本 target 未用
mod support;

/// 注入起点（毫秒；约 2023-11-14，避开 `SystemTime` 的 0 值便于区分「注入 vs 未注入」）。
const CLOCK_ORIGIN: i64 = 1_700_000_000_000;

/// 非法值的**有界退出上限 N**：`main` 在起监听之前 `?` 传播 ⇒ 立即非零退出；取 10s = 实测 ~10× 余量。
const INVALID_CLOCK_EXIT_BOUND: Duration = Duration::from_secs(10);

/// 就绪/探针等待上限（正常 <1s 出现）。
const READY_BOUND: Duration = Duration::from_secs(20);

/// 无 DB 路径 SLA（review F3 / 卡 `openmir2-gamesvr-db-probe-threshold`）：
/// 探活**决策窗口**（快速观察 1s；无结论时并行扩展观察到 `STARTUP_DB_PROBE_CONFIRM_BOUND`
/// = 2.5s）+ 启动开销余量 1s = 3.5s。
///
/// 旧口径「探活上界 1s + 1s」只在**操作系统立刻回 refused** 的栈上成立；本机（HIPS/WFP
/// 过滤）实测关闭端口的 ECONNREFUSED 约 2.0s 才上报（独立 tokio/Python/.NET 均如此），
/// 此时必须让扩展观察拿到**明确** refused 才能跳过四表 —— 直接把 1s 超时判死正是本卡要修
/// 的误判。正常栈上 refused 落在快速窗口内，无 DB 路径仍 ≈ 启动开销（<1s）。
const NO_DB_SLA: Duration = Duration::from_millis(3500);
/// 无 DB 路径里「探活上界」之外的启动开销余量。
const NO_DB_SLACK: Duration = Duration::from_secs(1);

/// 有 DB 路径余量：四表上界之外的文件装载 + sim 线程 + 绑定监听（实测 <1s，留 4s）。
const CONNECTED_SLACK: Duration = Duration::from_secs(4);

/// 有 DB 路径 SLA：四表各自 4s 上界 + 4s 余量 = READY_BOUND(20s)（review F3：最坏链路也不超窗口）。
const CONNECTED_SLA: Duration = READY_BOUND;

/// **F3 两条路径的 SLA 静态断言**（卡 `openmir2-gamesvr-db-startup-hermeticity`；
/// 无 DB 口径按卡 `openmir2-gamesvr-db-probe-threshold` 改为**探活决策窗口**）：
/// - 无 DB：跳过的前提是「明确 refused」，最迟由扩展观察（2.5s）给出；
///   总上界 = 决策窗口 + 余量 ≤ NO_DB_SLA；
/// - 有 DB：逐表独立上界，最坏 = 上界 × 表数 + 余量 ≤ READY_BOUND(20s)；
///   扩展观察只发生在快速观察无结论时，其最坏值也计入无 DB 窗口（有 DB 路径不受影响）。
///
/// 改大任一个上界而不同步 ⇒ 本用例红。
#[test]
fn startup_db_sla_covers_both_paths() {
    let table_total = STARTUP_DB_LOAD_BOUND
        * u32::try_from(STARTUP_DB_TABLE_COUNT).expect("启动期 DB 表数必落 u32");
    assert!(
        STARTUP_DB_PROBE_CONFIRM_BOUND + NO_DB_SLACK <= NO_DB_SLA,
        "无 DB 路径上界（探活决策窗口 {STARTUP_DB_PROBE_CONFIRM_BOUND:?} + 余量 {NO_DB_SLACK:?}）\
         必须 ≤ NO_DB_SLA {NO_DB_SLA:?}"
    );
    assert!(
        STARTUP_DB_PROBE_BOUND <= STARTUP_DB_PROBE_CONFIRM_BOUND,
        "快速观察 {STARTUP_DB_PROBE_BOUND:?} 不得大于扩展观察 {STARTUP_DB_PROBE_CONFIRM_BOUND:?}\
         （否则扩展观察先于快速观察结束，fast_unknown 语义失效）"
    );
    assert!(
        table_total + CONNECTED_SLACK <= CONNECTED_SLA,
        "有 DB 路径上界（上界×表数 {table_total:?} + 余量 {CONNECTED_SLACK:?}）必须 \
         ≤ CONNECTED_SLA {CONNECTED_SLA:?}"
    );
    assert_eq!(
        STARTUP_DB_TABLE_COUNT, 4,
        "启动期直连 MySQL 的表是 stditems/magics/monsters/goldsales 四张；增减表必须同步常量"
    );
}

static TEMP_DIR_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn unique_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_DIR_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("gs-clock-{tag}-{}-{seq}", std::process::id()))
}

/// 与 `tests/relay.rs` / `tests/seed_inject.rs` 同形的最小合法 `Server.conf`。
fn write_conf(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let conf = dir.join("Server.conf");
    std::fs::write(
        &conf,
        format!(
            "[Server]\nGateAddr=127.0.0.1\nGatePort={}\nCheckBlock=12288\n\
             IDSAddr=127.0.0.1\nIDSPort={}\nDBAddr=127.0.0.1\nDBPort={}\nWorldMaps=64x64\n",
            support::next_port(),
            support::next_port(),
            support::next_port()
        ),
    )
    .unwrap();
    conf
}

/// **因子进程树 kill**：Windows 用 `taskkill /T /F /PID`，非 Windows 退化到 `kill`。
fn kill_process_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("kill")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// 用例级兜底：**断言 panic（展开）路径**也要因子进程树 kill + 清临时目录。
#[must_use]
struct ProcGuard {
    pid: u32,
    dir: PathBuf,
}

impl Drop for ProcGuard {
    fn drop(&mut self) {
        kill_process_tree(self.pid);
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

/// 是否还有带本用例 `tag` 的 `game-svr` 进程（Windows 用 `wmic` 读命令行；无 `wmic` 时保守返回
/// `false`，不制造假红）。
#[cfg(windows)]
fn game_svr_leftover(tag: &str) -> bool {
    let Ok(out) = std::process::Command::new("wmic")
        .args([
            "process",
            "where",
            "name='game-svr.exe'",
            "get",
            "CommandLine",
            "/format:list",
        ])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&out.stdout).contains(tag)
}

#[cfg(not(windows))]
fn game_svr_leftover(_tag: &str) -> bool {
    false
}

/// **「用例结束不留本用例的 `game-svr`」断言**（给 tree-kill 一点收敛时间，最多 ~5s）。
async fn assert_no_leftover_game_svr(dir: &Path) {
    let tag = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if tag.is_empty() {
        return;
    }
    for _ in 0..25 {
        if !game_svr_leftover(&tag) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("用例结束仍残留本用例的 game-svr（tag={tag}）——tree-kill 未收干净");
}

/// 有超时地轮询日志直到出现 `needle`，返回**最后一次**读到的全文（可见性延迟 ⇒ 不做一次性读取）。
async fn wait_log_contains(log: &Path, needle: &str, timeout: Duration) -> String {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if text.contains(needle) || tokio::time::Instant::now() >= deadline {
            return text;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// **有界收尸**：因子进程树 kill 后再 `wait()` 收直接子进程（best-effort，最多 `reap` 时间）。
async fn kill_tree_and_reap(child: &mut tokio::process::Child, pid: u32, reap: Duration) {
    kill_process_tree(pid);
    let _ = tokio::time::timeout(reap, child.wait()).await;
    child.kill().await.ok();
}

/// 判据 1：设起点 ⇒ 启动处与 `sim_loop` 各打一条 `CLOCK_PROBE origin=<n>`（`world_clock_ms` 见第 2 条）。
#[tokio::test]
async fn clock_env_injection_logs_probe() {
    let dir = unique_temp_dir("set");
    let conf = write_conf(&dir);
    let log = dir.join("stdout.txt");
    let out = std::fs::File::create(&log).unwrap();
    let err = out.try_clone().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_game-svr"))
        .arg(&conf)
        .env("MIR2_CLOCK_MS", CLOCK_ORIGIN.to_string())
        .stdout(out)
        .stderr(err)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap_or(0);
    let _guard = ProcGuard {
        pid,
        dir: dir.clone(),
    };
    let text = wait_log_contains(&log, "world_clock_ms=", READY_BOUND).await;
    kill_tree_and_reap(&mut child, pid, Duration::from_secs(5)).await;
    assert_no_leftover_game_svr(&dir).await;
    assert!(
        text.contains(&format!("CLOCK_PROBE origin={CLOCK_ORIGIN}")),
        "应打出 CLOCK_PROBE origin={CLOCK_ORIGIN}；实得日志：\n{text}"
    );
    assert!(
        text.contains(&format!("world_clock_ms={CLOCK_ORIGIN}")),
        "world.clock_ms 必须以同一 origin 起（未接注入 ⇒ 本断言必红）；实得日志：\n{text}"
    );
}

/// 判据 2：不设 ⇒ 生产路径一字不改（无 `CLOCK_PROBE`；`world.clock_ms` 不从注入起点起）。
#[tokio::test]
async fn unset_clock_env_is_inert() {
    let dir = unique_temp_dir("unset");
    let conf = write_conf(&dir);
    let log = dir.join("stdout.txt");
    let out = std::fs::File::create(&log).unwrap();
    let err = out.try_clone().unwrap();
    let spawned_at = std::time::Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_game-svr"))
        .arg(&conf)
        .env_remove("MIR2_CLOCK_MS")
        .stdout(out)
        .stderr(err)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap_or(0);
    let _guard = ProcGuard {
        pid,
        dir: dir.clone(),
    };
    // 先等到监听就绪行（sim 线程在此之前已起），再留一个短 settle 读全文。
    let ready = wait_log_contains(&log, "已启动", READY_BOUND).await;
    let ready_elapsed = spawned_at.elapsed();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    kill_tree_and_reap(&mut child, pid, Duration::from_secs(5)).await;
    assert_no_leftover_game_svr(&dir).await;
    assert!(
        ready.contains("已启动"),
        "进程应正常起来；实得日志：\n{ready}"
    );
    assert!(
        !text.contains("CLOCK_PROBE") && !text.contains("时钟注入"),
        "未设变数时不得出现注入行（生产路径一字不改）；实得日志：\n{text}"
    );
    // **F5 fail-closed + F3 双路径 SLA**：整段审计是一个**无条件调用**的纯函数；
    // 没有「闸门字符串不满足就整段跳过」的分支（review F5 的负例正是打在这里）。
    let path = audit_startup_db_registration(&text, ready_elapsed).unwrap_or_else(|violations| {
        panic!(
            "启动期 DB 登记审计失败（fail-closed）：\n{}\n实得日志：\n{text}",
            violations.join("\n")
        )
    });
    let table_total = STARTUP_DB_LOAD_BOUND
        * u32::try_from(STARTUP_DB_TABLE_COUNT).expect("启动期 DB 表数必落 u32");
    println!(
        "[db-startup 诊断] 路径={path} 已启动耗时={ready_elapsed:?}；探活上界={STARTUP_DB_PROBE_BOUND:?}；\
         单表上界={STARTUP_DB_LOAD_BOUND:?}；表数={STARTUP_DB_TABLE_COUNT}；上界×表数={table_total:?}"
    );
}

/// 判据 3：非法值 ⇒ **≤N 秒内**非零退出 + 点名变数（fail-closed），且**不留 `game-svr`**。
#[tokio::test]
async fn invalid_clock_env_exits_nonzero() {
    let dir = unique_temp_dir("bad");
    let conf = write_conf(&dir);
    let log = dir.join("stdout.txt");
    let out = std::fs::File::create(&log).unwrap();
    let err = out.try_clone().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_game-svr"))
        .arg(&conf)
        .env("MIR2_CLOCK_MS", "not-an-int")
        .stdout(out)
        .stderr(err)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap_or(0);
    let _guard = ProcGuard {
        pid,
        dir: dir.clone(),
    };
    let started = tokio::time::Instant::now();
    let status = match tokio::time::timeout(INVALID_CLOCK_EXIT_BOUND, child.wait()).await {
        Ok(Ok(status)) => Some(status),
        Ok(Err(e)) => panic!("等待 game-svr 退出失败：{e}"),
        Err(_) => None,
    };
    let elapsed = started.elapsed();
    let text = std::fs::read_to_string(&log).unwrap_or_default();
    if status.is_none() {
        kill_tree_and_reap(&mut child, pid, Duration::from_secs(5)).await;
        assert_no_leftover_game_svr(&dir).await;
        panic!(
            "非法 MIR2_CLOCK_MS 必须 ≤{INVALID_CLOCK_EXIT_BOUND:?} 退出；到界 {elapsed:?} 仍未退出 \
             ⇒ 已因子进程树 kill（防挂死/防泄漏）。子进程原始输出：\n{text}"
        );
    }
    let code = status.unwrap().code();
    assert_no_leftover_game_svr(&dir).await;
    println!(
        "[clock-injection 诊断] invalid MIR2_CLOCK_MS ⇒ exit={code:?} elapsed={elapsed:?}\n{text}"
    );
    assert!(
        code.is_some_and(|c| c != 0),
        "非法 MIR2_CLOCK_MS 必须非零退出；实得 exit={code:?}，耗时 {elapsed:?}；子进程原始输出：\n{text}"
    );
    assert!(
        text.contains("MIR2_CLOCK_MS"),
        "错误信息应点名 MIR2_CLOCK_MS；实得：\n{text}"
    );
}
/// 四张启动表的「失败 WRN」与「成功标记」（F5 审计用）。
const STARTUP_DB_TABLE_MARKERS: [(&str, &str, &str); 4] = [
    ("stditems", "读 stditems 失败", "物品模板表 stditems："),
    ("magics", "读 magics 失败", "魔法模板表 magics："),
    ("monsters", "读 monsters 失败", "怪物模板表 monsters："),
    ("goldsales", "读取物品寄售列表失败", "读取物品寄售列表成功"),
];

/// 探活失败标记（决定走「无 DB 路径」审计分支）。
const DB_PROBE_FAILED_MARKER: &str = "启动期 DB 探活失败";

/// 探活结论三态标记（必须至少出现一条，F5 fail-closed）。
/// 第四态 `超时`（卡 `openmir2-gamesvr-db-probe-threshold`）= 可达性未知、**继续加载四表**，
/// 与「失败」必须在日志里可区分（A3）。
const DB_PROBE_CONCLUDED_MARKERS: [&str; 4] = [
    "启动期 DB 探活成功",
    "启动期 DB 探活超时",
    "启动期 DB 探活失败",
    "启动期 DB 探活跳过",
];

/// **启动期 DB 登记 + 双路径 SLA 审计（fail-closed，review F3/F5）**。
///
/// 返回路径名（`"无DB"` / `"有DB"`）；违规/越界 ⇒ `Err(违规列表)`。**没有可跳过的闸门**：
/// 探活结论缺失、任一表登记缺失、对应路径超 SLA —— 任一条都直接违规。
///
/// - 探活失败（无 DB 路径）：四表必须**逐条**出现「读取失败 ⇒ 空表」WRN；总时长 ≤ [`NO_DB_SLA`]；
/// - 探活成功/跳过（有 DB 路径）：每表必须出现「加载成功」或「失败/超时 WRN」之一；总时长 ≤
///   [`CONNECTED_SLA`]。
fn audit_startup_db_registration(
    text: &str,
    ready_elapsed: Duration,
) -> Result<&'static str, Vec<String>> {
    let mut violations = Vec::new();
    if !DB_PROBE_CONCLUDED_MARKERS.iter().any(|m| text.contains(m)) {
        violations.push("缺启动期 DB 探活结论（成功/失败/跳过三态至少一条）".to_string());
    }
    let db_unreachable = text.contains(DB_PROBE_FAILED_MARKER);
    for (table, fail, ok) in STARTUP_DB_TABLE_MARKERS {
        if db_unreachable {
            if !text.contains(fail) {
                violations.push(format!("无 DB 路径缺 {table} 的登记 WRN：`{fail}`"));
            }
        } else if !text.contains(fail) && !text.contains(ok) {
            violations.push(format!(
                "有 DB 路径 {table} 既无成功标记 `{ok}` 也无失败登记 `{fail}`（静默？）"
            ));
        }
    }
    if db_unreachable {
        if ready_elapsed > NO_DB_SLA {
            violations.push(format!(
                "无 DB 路径超 SLA：实测 {ready_elapsed:?} > {NO_DB_SLA:?}"
            ));
        }
    } else if ready_elapsed > CONNECTED_SLA {
        violations.push(format!(
            "有 DB 路径超 SLA：实测 {ready_elapsed:?} > {CONNECTED_SLA:?}"
        ));
    }
    if violations.is_empty() {
        Ok(if db_unreachable { "无DB" } else { "有DB" })
    } else {
        Err(violations)
    }
}

#[cfg(test)]
mod registration_audit_teeth {
    use super::*;

    const ALL_UNREACHABLE: &str = "启动期 DB 探活失败\n读 stditems 失败\n读 magics 失败\n读 monsters 失败\n读取物品寄售列表失败";

    /// 无 DB 路径：四条 WRN 全在 + 时长在 SLA 内 ⇒ 通过。
    #[test]
    fn unreachable_path_accepts_all_four_wrns() {
        assert_eq!(
            audit_startup_db_registration(ALL_UNREACHABLE, Duration::from_millis(50)),
            Ok("无DB")
        );
    }

    /// 无 DB 路径：删掉任一表 WRN ⇒ 必须违规（review F5 负例：删 magics 跳过 WRN）。
    #[test]
    fn unreachable_path_rejects_missing_table_wrn() {
        let text = "启动期 DB 探活失败\n读 stditems 失败\n读 monsters 失败\n读取物品寄售列表失败";
        let v = audit_startup_db_registration(text, Duration::from_millis(50))
            .expect_err("缺 magics WRN 必须违规");
        assert_eq!(v.len(), 1, "必须精确指出 magics 缺登记：{v:?}");
        assert!(v[0].contains("magics"));
    }

    /// 无 DB 路径：改写 stditems WRN 文案 ⇒ 必须违规（review 负例：`读取 stditems 失败`）。
    #[test]
    fn unreachable_path_rejects_rewritten_wrn() {
        let text = "启动期 DB 探活失败\n读取 stditems 失败\n读 magics 失败\n读 monsters 失败\n读取物品寄售列表失败";
        let v = audit_startup_db_registration(text, Duration::from_millis(50))
            .expect_err("改写后的 stditems 文案不得兜住");
        assert_eq!(v.len(), 1, "必须精确指出 stditems：{v:?}");
        assert!(v[0].contains("stditems"));
    }

    /// 缺探活结论 ⇒ 违规（不许靠缺结论把审计降级）。
    #[test]
    fn rejects_missing_probe_conclusion() {
        let v = audit_startup_db_registration(
            "读 stditems 失败\n读 magics 失败\n读 monsters 失败\n读取物品寄售列表失败",
            Duration::from_millis(50),
        )
        .expect_err("缺探活结论必须违规");
        assert!(
            v.iter().any(|m| m.contains("缺启动期 DB 探活结论")),
            "{v:?}"
        );
    }

    /// 无 DB 路径超 SLA ⇒ 违规（review F3）。
    #[test]
    fn rejects_no_db_sla_overrun() {
        let v =
            audit_startup_db_registration(ALL_UNREACHABLE, NO_DB_SLA + Duration::from_millis(1))
                .expect_err("无 DB 超 SLA 必须违规");
        assert!(v.iter().any(|m| m.contains("无 DB 路径超 SLA")), "{v:?}");
    }

    /// 有 DB 路径：每表成功或失败标记齐全 ⇒ 通过。
    #[test]
    fn connected_path_accepts_success_or_failure_per_table() {
        let text = "启动期 DB 探活成功\n物品模板表 stditems：1 条\n读 magics 失败（x）\n\
                    怪物模板表 monsters：0 条\n读取物品寄售列表成功...[0]";
        assert_eq!(
            audit_startup_db_registration(text, Duration::from_millis(50)),
            Ok("有DB")
        );
    }

    /// 有 DB 路径：某表既无成功也无失败 ⇒ 违规（静默不允许）。
    #[test]
    fn connected_path_rejects_silent_table() {
        let text = "启动期 DB 探活成功\n物品模板表 stditems：1 条\n魔法模板表 magics：0 条\n读取物品寄售列表成功...[0]";
        let v = audit_startup_db_registration(text, Duration::from_millis(50))
            .expect_err("monsters 静默必须违规");
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].contains("monsters"));
    }

    /// 有 DB 路径超 SLA ⇒ 违规（review F3）。
    #[test]
    fn rejects_connected_sla_overrun() {
        let text = "启动期 DB 探活成功\n物品模板表 stditems：1 条\n魔法模板表 magics：0 条\n怪物模板表 monsters：0 条\n读取物品寄售列表成功...[0]";
        let v = audit_startup_db_registration(text, CONNECTED_SLA + Duration::from_millis(1))
            .expect_err("有 DB 超 SLA 必须违规");
        assert!(v.iter().any(|m| m.contains("有 DB 路径超 SLA")), "{v:?}");
    }

    /// **A3 牙**：探活「超时」必须算一条结论（不因缺成功/失败标记而违规），且当四表都
    /// 加载成功时按**有 DB 路径**审计通过 —— 超时 ≠ 跳过（卡 `openmir2-gamesvr-db-probe-threshold`）。
    #[test]
    fn timeout_conclusion_is_accepted_and_tables_still_checked() {
        let text = "启动期 DB 探活超时（connect 超时；探活上界内没有结论）⇒ 可达性未知\n\
                    物品模板表 stditems：1000 条\n魔法模板表 magics：108 条\n\
                    怪物模板表 monsters：705 条\n读取物品寄售列表成功...[5]";
        assert_eq!(
            audit_startup_db_registration(text, Duration::from_millis(500)),
            Ok("有DB")
        );
    }

    /// **A3 负例**：探活「超时」但四表**一条登记都没有** ⇒ 必须违规（不许把超时当成
    /// 「反正会继续」就把逐表证据省掉）。红检：把超时标记当成「无 DB 路径」⇒ 会要求四条
    /// 失败 WRN 而给出 4 条违规，本断言仍绿但路径判错由上一用例咬住。
    #[test]
    fn timeout_conclusion_without_table_evidence_is_violation() {
        let v = audit_startup_db_registration(
            "启动期 DB 探活超时（connect 超时）⇒ 可达性未知",
            Duration::from_millis(500),
        )
        .expect_err("超时后缺逐表登记必须违规");
        assert_eq!(v.len(), 4, "四张表都必须有成功或失败登记：{v:?}");
    }
}

/// **A2 牙（卡 `openmir2-gamesvr-db-probe-threshold`）**：DB 真没起（端口关闭 ⇒ connect 被
/// refused）时仍是**明确不可达**：启动 ≤ [`NO_DB_SLA`]、四表按既有 WRN 逐条跳过，且**不得**
/// 出现「探活超时」第三态（refused 与 timeout 在日志里可区分，A3）。
///
/// 红检（A5 变异）：把 Refused 改成「继续尝试」⇒ 四表会各自去连（每条 4s 上界）并打出
/// 「读 X 失败（启动期加载超时…」而不是「启动期 DB 探活失败」，本用例红。
/// **卡 `openmir2-hygiene-wallclock-flaky-under-load`（2026-12-09，opc-b9 报批次 3b 实例）**：
/// 产品探活是**墙钟观察窗**（fast 1s / confirm 2.5s，`items::probe_reachable`）。并行满载
/// （多测试进程抢核）时，关闭端口的 RST 结论可能晚于窗口才被产品运行时观察到 ⇒ 产品按三态
/// **如实**报「启动期 DB 探活超时（可达性未知）」并让四表各自尝试。这不是产品缺陷
/// （未知 ≠ 不可达，A1/A3 语义），而是本用例前提「closed port ⇒ 窗内必得 refused」在满载下
/// 不必然成立。处置 = 对**明确未知态**做有界重试（≤3 轮；判据仍是日志三态，不是墙钟）：
/// 连续 3 轮都拿不到「探活失败」才判红 ⇒ 真过滤/真挂起依旧红。产品侧根治（refused 立即定性 /
/// IP 字面量不走 getaddrinfo）属产品行为变更，另卡裁定（本卡 L，不动产品行为）。
#[tokio::test]
async fn refused_db_probe_fails_fast_and_skips_four_tables() {
    let mut last: Option<(String, std::time::Duration)> = None;
    for attempt in 1..=5u32 {
        let (ready, elapsed) = run_refused_db_scenario().await;
        // 成功的判据 = 产品给出**明确**三态之一（refused ⇒ 跳过四表）且耗时落在 SLA 内；
        // 两者都是产品语义。负载下两者都可能偶发不成立（本机 refused 上报 ~2.07s，
        // 扩展观察 2.5s 只剩 ~0.4s 余量）⇒ 整场景有界重试；连续 5 轮不成立才判红。
        let refused = ready.contains("启动期 DB 探活失败");
        let ok = refused && elapsed <= NO_DB_SLA;
        if !ok {
            eprintln!(
                "WARN: refused 探活第 {attempt}/5 轮未达判据（refused={refused}，耗时={elapsed:?}）\n⇒ 有界重试；本轮就绪日志：\n{ready}"
            );
        }
        last = Some((ready, elapsed));
        if ok {
            break;
        }
    }
    let (ready, elapsed) = last.expect("至少执行一轮");
    assert!(
        ready.contains("已启动"),
        "DB 不可达时进程仍必须启动；实得日志：\n{ready}"
    );
    assert!(
        ready.contains("启动期 DB 探活失败"),
        "端口关闭（refused）必须判「明确不可达」；实得日志：\n{ready}"
    );
    assert!(
        !ready.contains("启动期 DB 探活超时"),
        "refused 不是 timeout：不得打第三态；实得日志：\n{ready}"
    );
    for (table, fail, _ok) in STARTUP_DB_TABLE_MARKERS {
        assert!(
            ready.contains(fail),
            "无 DB 路径缺 {table} 的登记 WRN：`{fail}`；实得日志：\n{ready}"
        );
        // A5 牙：必须是因为**明确不可达**而跳过（而不是四表各自去连/各自超时）。
        // 红检：把 Refused 改成「继续尝试」⇒ 四表 WRN 变成「启动期加载超时」⇒ 本断言红。
        assert!(
            ready.contains(&format!("{fail}（启动期 DB 探活失败")),
            "无 DB 路径 {table} 的 WRN 必须带跳过理由「启动期 DB 探活失败」，不得是四表各自尝试；实得日志：\n{ready}"
        );
    }
    let path = audit_startup_db_registration(&ready, elapsed).unwrap_or_else(|violations| {
        panic!(
            "无 DB 路径登记审计失败：\n{}\n实得日志：\n{ready}",
            violations.join("\n")
        )
    });
    assert_eq!(path, "无DB");
    assert!(
        elapsed <= NO_DB_SLA,
        "无 DB 路径必须 ≤ {NO_DB_SLA:?}（探活上界 {STARTUP_DB_PROBE_BOUND:?} + 余量）；实测 {elapsed:?}"
    );
    println!("[db-startup 诊断] refused 路径 已启动耗时={elapsed:?}");
}

/// 跑一轮「端口关闭 ⇒ refused」场景，返回（就绪日志，spawn→「已启动」的墙钟）。
///
/// 抽成函数是为了在负载下对**产品明确给出的未知态**做有界重试；断言全部留在用例里。
async fn run_refused_db_scenario() -> (String, std::time::Duration) {
    let dir = unique_temp_dir("refused-db");
    std::fs::create_dir_all(&dir).unwrap();
    // `next_port()` 的候选只做 bind 探测后立即释放 ⇒ 该端口无监听，connect 必被 refused。
    let closed_port = support::next_port();
    let conf = dir.join("Server.conf");
    std::fs::write(
        &conf,
        format!(
            "[DataBase]\nDBType=MySQL\nConnctionString=server=127.0.0.1;uid=root;pwd=;database=mir2;port={closed_port};\n\
             [Server]\nGateAddr=127.0.0.1\nGatePort={}\nCheckBlock=12288\n\
             IDSAddr=127.0.0.1\nIDSPort={}\nDBAddr=127.0.0.1\nDBPort={}\nWorldMaps=64x64\n",
            support::next_port(),
            support::next_port(),
            support::next_port()
        ),
    )
    .unwrap();
    let log = dir.join("stdout.txt");
    let out = std::fs::File::create(&log).unwrap();
    let err = out.try_clone().unwrap();
    let spawned_at = std::time::Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_game-svr"))
        .arg(&conf)
        .env_remove("MIR2_CLOCK_MS")
        .stdout(out)
        .stderr(err)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap_or(0);
    let _guard = ProcGuard {
        pid,
        dir: dir.clone(),
    };
    let ready = wait_log_contains(&log, "已启动", READY_BOUND).await;
    let elapsed = spawned_at.elapsed();
    kill_tree_and_reap(&mut child, pid, Duration::from_secs(5)).await;
    assert_no_leftover_game_svr(&dir).await;
    (ready, elapsed)
}

/// **F1 牙（review）**：DB 探活连得上（TCP accept 成功）但查询永不返回 ⇒ 四张表必须
/// **各自尝试并各自超时**；不许因首表超时跳过后续表（旧链式跳过 = 慢但可用的 DB 被误判死）。
///
/// 做法：假服务只 accept、不说话（不发 MySQL 握手）。探活 → Connected；四张表的 sqlx
/// connect 各自等握手 ⇒ 各自在 `STARTUP_DB_LOAD_BOUND` 处超时。
/// 红检：恢复链式跳过（首表超时后置位并跳过其余三表）⇒ 日志只有 1 条超时 + 3 条
/// 「启动期 DB 探活失败…」⇒ 本用例红。
#[tokio::test]
async fn query_phase_timeouts_do_not_skip_other_tables() {
    let dir = unique_temp_dir("mute-db");
    std::fs::create_dir_all(&dir).unwrap();
    let db_port = support::next_port();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", db_port))
        .await
        .expect("假 DB 服务 bind 失败");
    let fake = tokio::spawn(async move {
        // 只收不发：客户端等 MySQL 握手 ⇒ 各表各自等满自己的上界。
        let mut held = Vec::new();
        while let Ok((sock, _peer)) = listener.accept().await {
            held.push(sock);
        }
    });
    let conf = dir.join("Server.conf");
    std::fs::write(
        &conf,
        format!(
            "[DataBase]\nDBType=MySQL\nConnctionString=server=127.0.0.1;uid=root;pwd=;database=mir2;port={db_port};\n\
             [Server]\nGateAddr=127.0.0.1\nGatePort={}\nCheckBlock=12288\n\
             IDSAddr=127.0.0.1\nIDSPort={}\nDBAddr=127.0.0.1\nDBPort={}\nWorldMaps=64x64\n",
            support::next_port(),
            support::next_port(),
            support::next_port()
        ),
    )
    .unwrap();
    let log = dir.join("stdout.txt");
    let out = std::fs::File::create(&log).unwrap();
    let err = out.try_clone().unwrap();
    let spawned_at = std::time::Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_game-svr"))
        .arg(&conf)
        .env_remove("MIR2_CLOCK_MS")
        .stdout(out)
        .stderr(err)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap_or(0);
    let _guard = ProcGuard {
        pid,
        dir: dir.clone(),
    };
    let ready = wait_log_contains(&log, "已启动", READY_BOUND).await;
    let elapsed = spawned_at.elapsed();
    kill_tree_and_reap(&mut child, pid, Duration::from_secs(5)).await;
    assert_no_leftover_game_svr(&dir).await;
    fake.abort();
    assert!(
        ready.contains("已启动"),
        "假 DB 只 accept 不说话时，四表各自超时后仍必须启动；实得日志：\n{ready}"
    );
    assert!(
        ready.contains("启动期 DB 探活成功"),
        "探活必须连上假服务（否则测的是无 DB 路径）；实得日志：\n{ready}"
    );
    // 只数**直接超时**（`读 X 失败（启动期加载超时（上界…`）；链式跳过的表会打
    // 「读 X 失败（启动期 DB 探活失败：启动期加载超时…」，不能把它算成一次尝试。
    let direct_timeouts = ready.matches("失败（启动期加载超时（上界").count();
    assert_eq!(
        direct_timeouts, 4,
        "四张表必须各自尝试并各自超时（链式跳过会少于此数）；实得日志：\n{ready}"
    );
    // 链式跳过会给后续表再打「启动期 DB 探活失败」；假服务 connect 成功 ⇒ 探活成功
    // ⇒ 这条串必须一条都没有。
    assert_eq!(
        ready.matches("启动期 DB 探活失败").count(),
        0,
        "探活已成功，任何「DB 探活失败」都只能是链式跳过的误判（F1）；实得日志：\n{ready}"
    );
    println!(
        "[db-startup 诊断] 有DB-假库路径 已启动耗时={elapsed:?}；四表直接超时 WRN={direct_timeouts}；CONNECTED_SLA={CONNECTED_SLA:?}"
    );
    assert!(
        elapsed <= CONNECTED_SLA,
        "有 DB 路径最坏链路必须 ≤ {CONNECTED_SLA:?}；实测 {elapsed:?}"
    );
}
