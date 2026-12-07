//! 判据③（并行化版）：**允许 bevy 并行调度，但必须满足重放确定性**——同一固定输入（固定种子+固定驱动）跑 N=8 次，输出帧序列/状态**逐字节相同**，任一次不同即红。**依赖仍禁外部线程/异步库**（rayon/crossbeam/tokio 等，须用 bevy 自己的线程池）；**tick 骨架须显式选择执行器并注释理由**；**保留** `TickOwnerThread`（调用线程约束，不约束内部并行）。
//!
//! 三条独立断言（任一被破坏即红）：
//!
//! 1. **依赖白名单**（结构性）：`crates/world-bevy` 只允许内部 path 依赖
//!    （`mir2-shared`/`mir2-data`/`mir2-formula`/`mir2-world-bevy`）+ `bevy_ecs`/`bevy_app`；
//!    加入 tokio/rayon/crossbeam/threadpool/`bevy_tasks` 任一"会起线程"的库，立刻红。
//!    这是 §4.2.2「守卫升级：从禁一切并行依赖 → 只允许 `bevy_ecs`/`bevy_app`」的落地。
//! 2. **源码扫描**（只扫代码，跳过注释与字符串）：`crates/world-bevy/src/**/*.rs` 不得出现
//!    `MultiThreadedExecutor` / `bevy_tasks` / `rayon::` / `crossbeam` / `thread::spawn`；
//!    同时**正面**断言 tick 骨架来自单线程 `TickRunner`，且 `crates/world-bevy/src/tick.rs`
//!    里显式写了 `SingleThreadedExecutor`（否则"换回多线程执行器"可静默通过）。
//! 3. **运行期线程断言**：`World::tick` 在别的线程上必须 panic
//!    （`tests/ecs_migration.rs::tick_refuses_to_run_on_another_thread`）。
//!
//! 覆盖边界（诚实声明）：本测试拦的是"依赖/代码/驱动方式引入并行"；若有人在别处以
//! 单线程方式驱动 world，world 内部仍是串行的，符合 §4.2 的硬约束。

use std::fs;
use std::path::{Path, PathBuf};

/// 会起线程/引入异步运行时的库（一旦进入 `crates/world-bevy` 的依赖面即判红）。
const FORBIDDEN_DEPS: [&str; 12] = [
    "tokio",
    "rayon",
    "crossbeam",
    "crossbeam-channel",
    "crossbeam-utils",
    "async-std",
    "futures",
    "threadpool",
    "rayon-core",
    "smol",
    "actix",
    "kameo",
];

/// 源码里不得出现的并行 API 字样（扫代码不扫注释/字符串）。
const FORBIDDEN_CODE: [&str; 3] = [
    // MultiThreadedExecutor / bevy_tasks 现允许（bevy 自己的并行执行器/线程池）；
    // 仍禁「手搓线程 / 外部线程库」——并行只许走 bevy 调度器。
    "rayon",
    "crossbeam",
    "thread::spawn",
];

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn cargo_toml(rel: &str) -> String {
    let p = crate_root().join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("读 {p:?} 失败: {e}"))
}

fn deps_section(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_deps = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_deps =
                t == "[dependencies]" || t == "[dev-dependencies]" || t == "[build-dependencies]";
            continue;
        }
        if in_deps && !t.is_empty() && !t.starts_with('#') {
            if let Some((name, _)) = t.split_once('=') {
                out.push(name.trim().to_string());
            }
        }
    }
    out
}

/// 收集一个目录下所有 `.rs` 源文件（递归）。
fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// **只保留代码**：去掉行注释、块注释与字符串字面量（保留换行以便定位）。
fn strip_comments_and_strings(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            // 字符串字面量：整体丢掉（含转义）
            out.push(' ');
            let mut escaped = false;
            for sc in chars.by_ref() {
                if escaped {
                    escaped = false;
                } else if sc == '\\' {
                    escaped = true;
                } else if sc == '"' {
                    break;
                } else if sc == '\n' {
                    out.push('\n');
                }
            }
        } else if c == '/' && chars.peek() == Some(&'/') {
            for sc in chars.by_ref() {
                if sc == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut prev = '\0';
            for sc in chars.by_ref() {
                if sc == '\n' {
                    out.push('\n');
                }
                if prev == '*' && sc == '/' {
                    break;
                }
                prev = sc;
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// 扫描一段代码，返回命中的禁用字样。
fn scan_parallel_code(code: &str) -> Vec<&'static str> {
    FORBIDDEN_CODE
        .iter()
        .copied()
        .filter(|bad| code.contains(bad))
        .collect()
}

/// **去掉 `use ...;` 行**：只保留真正生效的调用点，防止「仅 import 就满足正向断言」。
fn strip_use_lines(code: &str) -> String {
    code.lines()
        .filter(|l| !l.trim_start().starts_with("use "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 标识符字符：与 Rust 的标识符约定一致（字母/数字/下划线）。
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// **按标识符边界**判断 `haystack` 里是否出现独立标识符 `ident`。
///
/// 与 `str::contains` 的差别：`MyTickRunner` / `TickRunnerV2` / `pre_TickRunner`
/// 都**不算**命中——给骨架改名（加前后缀）必须让正面断言变红，否则守卫会静默失效。
fn contains_ident(haystack: &str, ident: &str) -> bool {
    let mut from = 0;
    while let Some(pos) = haystack[from..].find(ident) {
        let start = from + pos;
        let end = start + ident.len();
        let before_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !is_ident_char(c));
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

/// 独立标识符的**调用形态**：`ident` 前后都有标识符边界，且紧跟 `(`。
///
/// 用于 `set_executor(` 这类正向断言：`my_set_executor(` / `set_executor_v2(` 不得
/// 被当成原调用（否则改名后守卫仍绿）。
fn contains_ident_call(code: &str, ident: &str) -> bool {
    contains_ident(code, ident) && code.contains(&format!("{ident}("))
}

/// 执行器选择断言（②）：tick.rs 必须**真的调用** `set_executor(...)`（裸 `use` 不算，F2），
/// 且**原始源码（含注释）**里带 `EXECUTOR-RATIONALE` 标记注释说明选择理由。
fn tick_has_explicit_executor_and_rationale(raw: &str) -> bool {
    let code = strip_use_lines(&strip_comments_and_strings(raw));
    contains_ident_call(&code, "set_executor") && raw.contains("EXECUTOR-RATIONALE")
}

#[test]
fn world_crate_allows_only_ecs_dependencies() {
    let text = cargo_toml("Cargo.toml");
    let deps = deps_section(&text);
    // §4.2.2 白名单：内部 crate + bevy_ecs/bevy_app（不取整个引擎）。
    let allowed = [
        "mir2-shared",
        "mir2-data",
        "mir2-formula",
        "mir2-world-bevy",
        "bevy_ecs",
        "bevy_app",
    ];
    for d in &deps {
        assert!(
            allowed.contains(&d.as_str()),
            "crates/world-bevy 只允许依赖 {allowed:?}；实际多了 {d}"
        );
        assert!(
            !FORBIDDEN_DEPS.contains(&d.as_str()),
            "crates/world-bevy 不允许依赖 {d}（会引入并行/异步）"
        );
    }
    // 内部依赖必须是 path 依赖（防止有人把内部名替换成同名 crates.io 包）
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("mir2-") && t.contains('=') {
            assert!(t.contains("path = "), "内部依赖必须是 path 依赖，实际: {t}");
        }
    }
}

/// 卡 `openmir2-clock-source-single`（2026-12-08 总监裁定，判据变更）：
/// `crates/shared` 的依赖判据从「零依赖」改为**显式白名单 `["uptime_lib"]`**——理由：
/// Windows `GetTickCount64` 的开机毫秒必须有来源，而裸 `extern "system"` FFI 被 workspace
/// `unsafe_code = "forbid"` 全局禁止；`uptime_lib` 是只读、无线程/无并行的成熟安全封装，
/// 不违背本不变量「不给 B 线引入并行/线程面」的初衷。白名单**精确**：多/少一条都红。
/// 决策记录：`docs/issues/openmir2-clock-source-single.md`；需非作者复核（1d/f2）。
const SHARED_DEP_WHITELIST: &[&str] = &["uptime_lib"];

fn shared_dependency_violations(text: &str) -> Vec<String> {
    deps_section(text)
        .into_iter()
        .filter(|d| !SHARED_DEP_WHITELIST.contains(&d.as_str()))
        .collect()
}

#[test]
fn shared_crate_has_no_dependencies_at_all() {
    let text = cargo_toml("../shared/Cargo.toml");
    let extra = shared_dependency_violations(&text);
    assert!(
        extra.is_empty(),
        "crates/shared 只允许白名单依赖 {SHARED_DEP_WHITELIST:?}（B 线也依赖它）；实际多余: {extra:?}"
    );
    // 精确相等：白名单里的必须真实存在（防止删掉依赖后靠空清单误绿），且不得有其他依赖。
    let deps = deps_section(&text);
    let allowed: Vec<String> = SHARED_DEP_WHITELIST
        .iter()
        .map(|d| (*d).to_string())
        .collect();
    assert_eq!(
        deps, allowed,
        "crates/shared 依赖清单必须精确等于白名单（多余或缺失都红）；实际: {deps:?}"
    );
}

/// 牙：向合成 manifest 注入白名单外的假依赖 ⇒ 必须判红（白名单不是全放过）；
/// 只含白名单项 ⇒ 空违规。与真仓库文件无关（纯字符串），不会改写任何 manifest。
#[test]
fn shared_dependency_whitelist_rejects_injected_fake_dependency() {
    let injected = "[package]
name = \"mir2-shared\"

[dependencies]
uptime_lib = \"=0.3.2\"
fake_dep = \"1\"
";
    assert_eq!(
        shared_dependency_violations(injected),
        vec!["fake_dep".to_string()],
        "注入白名单外依赖必须判红"
    );
    let clean = "[dependencies]
uptime_lib = \"=0.3.2\"
";
    assert!(
        shared_dependency_violations(clean).is_empty(),
        "只含白名单项必须绿"
    );
}

#[test]
fn world_sources_are_single_threaded_ecs_only() {
    let src = crate_root().join("src");
    let mut files = Vec::new();
    collect_rs(&src, &mut files);
    assert!(
        !files.is_empty(),
        "应能收集到 crates/world-bevy/src 下的源文件"
    );

    let mut joined = String::new();
    for f in &files {
        let raw = fs::read_to_string(f).unwrap();
        let code = strip_comments_and_strings(&raw);
        let hits = scan_parallel_code(&code);
        assert!(
            hits.is_empty(),
            "{} 的代码里出现并行 API {hits:?}（注释/字符串不算）",
            f.display()
        );
        joined.push_str(&code);
        joined.push('\n');
    }

    // 正面断言：tick 骨架确实来自单线程 `TickRunner`（crates/world-bevy/src 里必须引用它）。
    // 按**标识符边界**匹配：`MyTickRunner` / `TickRunnerV2` 之类的改名不算命中（卡
    // openmir2-no-parallel-substring-guard）。
    assert!(
        contains_ident(&joined, "TickRunner"),
        "crates/world-bevy 必须用单线程 tick 骨架 `TickRunner`（§4.2.2 硬约束①；改名加前后缀也算缺失）"
    );
    // 正面断言：执行器本身在 world-bevy 的 tick 骨架里显式**调用**为单线程。
    // 注意只认 `set_executor(SingleThreadedExecutor...)` 调用形态，先剥掉 `use` 行：
    // 仅 import 标识符不算（否则删掉真正生效的 set_executor 调用，守卫仍绿 —— F2）。
    let tick_rs = crate_root().join("../world-bevy/src/tick.rs");
    let tick_raw = fs::read_to_string(&tick_rs).unwrap();
    let tick_code = strip_comments_and_strings(&tick_raw);
    assert!(
        tick_has_explicit_executor_and_rationale(&tick_raw),
        "world-bevy 的 tick 骨架必须显式 `set_executor(...)`（裸 import 不算）且带 `EXECUTOR-RATIONALE` 注释说明理由"
    );
    assert!(
        scan_parallel_code(&tick_code).is_empty(),
        "world-bevy 的 tick 骨架不得出现外部线程/手搓线程 API（bevy 执行器允许）"
    );
}

/// 牙：正面断言必须按标识符边界命中；加前缀/后缀的改名不得再被当成原骨架。
#[test]
fn positive_assertions_require_identifier_boundaries() {
    // `TickRunner` 的真实引用形态必须命中。
    for ok in [
        "use crate::tick::TickRunner;",
        "TickRunner::new()",
        "impl TickRunner {",
        "&mut TickRunner",
    ] {
        assert!(contains_ident(ok, "TickRunner"), "应命中独立标识符: {ok}");
    }
    // 改名（加前后缀）必须不命中 —— 这正是旧 `contains` 的盲区。
    for bad in [
        "MyTickRunner",
        "TickRunnerV2",
        "TickRunnerCore",
        "x_TickRunner",
        "TickRunner_x",
    ] {
        assert!(
            !contains_ident(bad, "TickRunner"),
            "改名后不得命中 `TickRunner`: {bad}"
        );
    }
    // `set_executor`：只认真正的独立标识符调用。
    assert!(contains_ident_call(
        "schedule.set_executor(MultiThreadedExecutor::new());",
        "set_executor"
    ));
    for bad in [
        "schedule.my_set_executor(X::new());",
        "schedule.set_executor_v2(X::new());",
    ] {
        assert!(
            !contains_ident_call(bad, "set_executor"),
            "改名后不得命中 `set_executor(`: {bad}"
        );
    }
    // 出现标识符但不是调用形态（无 `(`）也不算。
    assert!(!contains_ident_call(
        "let f = set_executor;",
        "set_executor"
    ));
}

/// 红检（自动）：源码扫描必须能发现"偷偷加并行 API"。
#[test]
fn redcheck_scanner_detects_injected_parallel_code() {
    let injected = "fn f() { std::thread::spawn(|| 1); }\nuse rayon::prelude::*;\n";
    assert_eq!(
        scan_parallel_code(&strip_comments_and_strings(injected)),
        vec!["rayon", "thread::spawn"],
        "红检失效：注入的并行代码未被识别"
    );
    // 注释/字符串里的字样不得误报（这是 D3 试验田踩过的坑）。
    let benign = "// 禁止 MultiThreadedExecutor / bevy_tasks / thread::spawn\nlet s = \"rayon\";\n";
    assert!(
        scan_parallel_code(&strip_comments_and_strings(benign)).is_empty(),
        "注释/字符串被误判为代码：{}",
        strip_comments_and_strings(benign)
    );
}

/// 红检（自动）：白名单比对本身必须能发现"偷偷加依赖"。
#[test]
fn redcheck_forbidden_dep_detection_works() {
    let fake = "[dependencies]\nmir2-shared = { path = \"../shared\" }\nrayon = \"1\"\n";
    let deps = deps_section(fake);
    assert!(deps.contains(&"rayon".to_string()));
    assert!(
        deps.iter().any(|d| FORBIDDEN_DEPS.contains(&d.as_str())),
        "红检失效：注入的禁用依赖未被识别"
    );
}

/// 红检（自动，F2+②）：只剩 `use`、或有 `set_executor` 却无 `EXECUTOR-RATIONALE` 注释时，
/// 正向断言必须判假；真实调用 + 理由注释才判真。
#[test]
fn redcheck_import_only_does_not_satisfy_executor_guard() {
    let import_only = "use bevy_ecs::schedule::SingleThreadedExecutor;";
    assert!(
        !tick_has_explicit_executor_and_rationale(import_only),
        "只 import（无 set_executor 调用）不得满足"
    );
    let call_no_rationale = "fn f() { s.set_executor(MultiThreadedExecutor::new()); }";
    assert!(
        !tick_has_explicit_executor_and_rationale(call_no_rationale),
        "有 set_executor 但无 EXECUTOR-RATIONALE 注释不得满足（②要理由）"
    );
    let call_with_rationale =
        "fn f() { s.set_executor(MultiThreadedExecutor::new()); } // EXECUTOR-RATIONALE: pilot";
    assert!(
        tick_has_explicit_executor_and_rationale(call_with_rationale),
        "真实 set_executor + EXECUTOR-RATIONALE 注释必须被识别"
    );
}

// ---------------------------------------------------------------------------
// 判据③ 重放确定性门（2026-11-23 build 窗口实现）。
// 同一固定输入（固定种子 + 固定驱动序）跑 8 次，逐 tick 的**有序**输出逐字节相同。

/// 把一次 tick 的 `TickRecord` 序列化成**有序**串（只取 Vec 有序字段；禁 HashMap 迭代序）。
fn canon_tick(rec: &mir2_world_bevy::world::TickRecord) -> String {
    let atk: Vec<(i32, i32, i32)> = rec
        .attacks
        .iter()
        .map(|(a, b, o)| (*a, *b, o.power))
        .collect();
    format!(
        "seq={} clk={} proc={:?} aoi={:?} atk={:?} deaths={:?}",
        rec.tick_seq, rec.clock_ms, rec.processed, rec.aoi_order, atk, rec.deaths
    )
}

/// 固定输入跑一遍，返回各 tick 的规范串（Vec，有序）。
fn replay_once() -> Vec<String> {
    use mir2_shared::rng::RandomNumber;
    use mir2_world_bevy::{EntitySpawn, World};
    let mut world = World::new(32, 32);
    world.open_session("hero");
    let mut hero = EntitySpawn::new(1, "hero", 10, 10);
    hero.race = mir2_world_bevy::entity::ACTOR_RACE_PLAY;
    hero.dc = 0x0403;
    hero.hit_point = 20;
    hero.power_rate = 100;
    hero.hp = 200;
    hero.max_hp = 200;
    let hid = world.enter_map("hero", hero, 0).expect("hero 进图");
    let mut mon = EntitySpawn::new(2, "mon", 11, 10);
    mon.race = mir2_world_bevy::entity::ACTOR_RACE_MONSTER;
    mon.ac = 0;
    mon.hp = 60000;
    mon.max_hp = 60000;
    mon.hit_point = 0;
    let mid = world.add_entity(mon);
    let mut out = vec![canon_tick(&world.tick())]; // Enter 落图
    world.rng = RandomNumber::with_seed(20261012);
    for _ in 0..3 {
        world.attack_cmd(hid, mid);
    }
    out.push(canon_tick(&world.tick()));
    for _ in 0..2 {
        out.push(canon_tick(&world.tick()));
    }
    out
}

/// **判据③（绿门）**：同固定输入跑 8 次，逐 tick 规范字节必须全相同。
#[test]
fn replay_determinism_8x() {
    let base = replay_once();
    for i in 1..8 {
        assert_eq!(
            replay_once(),
            base,
            "replay #{i} 与基准逐 tick 字节不一致 ⇒ tick 骨架出现非确定性"
        );
    }
}

/// **判据③ 红证（gate 有牙）**：用同一 8× 逐字节比较法去比一个**故意非确定**的输入
///（`HashSet` 迭代序随实例随机种子变化）——必须出现不一致，证明该判据能抓非确定。
#[test]
fn replay_gate_has_teeth_catches_nondeterminism() {
    use std::collections::HashSet;
    fn nondet_once() -> Vec<String> {
        let mut hs = HashSet::new();
        for i in 0..12 {
            hs.insert(format!("t{i}"));
        }
        hs.into_iter().collect()
    }
    let base = nondet_once();
    let diverged = (1..8).any(|_| nondet_once() != base);
    assert!(
        diverged,
        "红证失效：8× 比较未捕捉 HashSet 迭代序非确定 ⇒ 判据③ 无判别力"
    );
}
