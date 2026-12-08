//! 卡 `openmir2-glog-prefix-utc-vs-local` 的**结构牙**：日志前缀必须是单一本地时源。
//!
//! 两道断言（都先剥掉注释，只扫代码，避免文档里描述旧写法的 `% 24`/`8 * 3600` 误红）：
//! 1. 七个调用点（五个 Rust 二进制的宏/函数 + db-srv `stamp()`）**只**经 `mir2_logfmt::prefix`
//!    渲染，任何一处回退到手写 UTC（`% 24` / `(secs / 3600)`）或硬编码 `+8`（`8 * 3600`）即红；
//! 2. `mir2-logfmt` 生产源码本身不含任何硬编码偏移（无 `3600`、无 `% 24`），且明确用
//!    `chrono::Local`——防止把 `prefix()` 改成写死 `+8`（本 +08 机上运行时看不出差别）。
//!
//! 变异可达：把任一调用点改回 UTC 手写、让 db-srv 重写 `+8`、或让 `prefix()` 硬编码时区，均立红。

use std::fs;
use std::path::{Path, PathBuf};

/// `<repo>/mir2-rs/crates/logfmt` → `<repo>/mir2-rs`
fn mir2_rs_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/logfmt 之上是 mir2-rs")
        .to_path_buf()
}

fn read(root: &Path, rel: &str) -> String {
    let path = root.join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("读取 {} 失败: {e}", path.display()))
}

/// 只保留代码：去掉 `//` 行注释与 `/* */` 块注释（按字符处理，不破坏 UTF-8）。
///
/// 说明：不解析字符串字面量——若字符串里出现 `//` 会被当作注释起点；对本判据无害，因为
/// 我们查的是**代码 token**（`mir2_logfmt::prefix(` 的出现、`3600`/`% 24` 的缺席），不会藏在字符串里。
fn strip_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut block = false;
    while let Some(c) = chars.next() {
        if block {
            if c == '*' && matches!(chars.peek(), Some('/')) {
                chars.next();
                block = false;
            }
            continue;
        }
        if c == '/' {
            match chars.peek() {
                Some('/') => {
                    chars.next();
                    while let Some(&nc) = chars.peek() {
                        if nc == '\n' {
                            break;
                        }
                        chars.next();
                    }
                }
                Some('*') => {
                    chars.next();
                    block = true;
                }
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// 七处日志前缀落点（相对 `mir2-rs/`）。
const SITES: &[&str] = &[
    "bins/game-svr/src/lib.rs",  // glog!
    "bins/game-svr/src/ids.rs",  // glog_ids!
    "bins/game-gate/src/lib.rs", // glog!
    "bins/login-gate/src/lib.rs",
    "bins/sel-gate/src/lib.rs",
    "bins/login-srv/src/lib.rs", // log_line()
    "bins/db-srv/src/log.rs",    // stamp()
];

#[test]
fn every_log_prefix_uses_the_single_local_time_source() {
    let root = mir2_rs_root();
    for rel in SITES {
        let code = strip_comments(&read(&root, rel));
        assert!(
            code.contains("mir2_logfmt::prefix("),
            "{rel} 未调用 mir2_logfmt::prefix：日志前缀必须走单一本地时源"
        );
        assert!(
            !code.contains("% 24") && !code.contains("%24"),
            "{rel} 含手写小时取模（回退到 UTC 渲染？）"
        );
        assert!(
            !code.contains("8 * 3600") && !code.contains("8*3600"),
            "{rel} 含硬编码 +8（回退到 UTC+8？）"
        );
    }
}

#[test]
fn production_source_pins_local_zone_without_hardcoded_offset() {
    let root = mir2_rs_root();
    let code = strip_comments(&read(&root, "crates/logfmt/src/lib.rs"));
    assert!(
        code.contains("&chrono::Local"),
        "生产 `prefix` 必须显式使用 chrono::Local（系统本地时区）"
    );
    assert!(
        !code.contains("3600"),
        "生产源码不得出现 3600（硬编码的时区偏移秒数）——写死 +8/-5 等即回退"
    );
    assert!(
        !code.contains("% 24") && !code.contains("%24"),
        "生产源码不得手写小时取模"
    );
}
