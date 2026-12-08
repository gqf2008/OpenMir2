//! 日志时间前缀：把 Unix 纪元毫秒渲染成 `HH:MM:SS.mmm`，使用**本地时区**。
//!
//! 语义等价于 C# Serilog 模板 `{Timestamp:HH:mm:ss.fff}`（本地时），见
//! `src/DBSrv/appsettings.json:24`、`src/BotSrv/AppServer.cs:17`。
//!
//! **背景（卡 `openmir2-glog-prefix-utc-vs-local`，time-basis 审计 §6 D3）**：六个 Rust 二进制的
//! 日志前缀此前按 **UTC** 手写渲染（`(secs / 3600) % 24`），而 db-srv 硬编码 `+8h`
//! （`secs + 8 * 3600`）。两者都与 oracle（本地时）不一致：五个二进制比 C# 日志**整体早 8 小时**，
//! db-srv 只在 +08 机碰巧对齐、换时区/DST 机即错。本 crate 把时区换算收敛为**唯一实现**，
//! 六处 + db-srv 共用；生产走 [`chrono::Local`]（系统时区，按 tz 数据含 DST），**不再手写 `%24`/`+8`**。
//!
//! 时区换算委托给 `chrono` 的 tz 数据，本模块不含任何硬编码偏移——改回 UTC 或写死 `+8` 都会被
//! `tests/single_source.rs` 的结构牙判红。

use chrono::{LocalResult, TimeZone, Timelike};

/// 纪元毫秒 → **本地时区** `HH:MM:SS.mmm`（与 C# Serilog 前缀同义）。
#[must_use]
pub fn prefix(clock_ms: i64) -> String {
    prefix_in(clock_ms, &chrono::Local)
}

/// 可测核心：把 `clock_ms` 在给定 `tz` 时区渲染成 `HH:MM:SS.mmm`。
///
/// 偏移由 `tz` 在该**瞬时**给出（`chrono` 按 tz 规则处理 DST），本函数不含硬编码偏移，因此
/// 用非 `+08`、带 DST 的注入时区即可证明换算确实委托给了时区（而非写死 UTC/+8）。
///
/// 超出 `chrono` 可表示范围（|年份| > 262143，仅病态输入）时返回固定哨兵 `"??:??:??.???"`，**绝不 panic**。
#[must_use]
pub fn prefix_in<Tz: TimeZone>(clock_ms: i64, tz: &Tz) -> String {
    let dt = match tz.timestamp_millis_opt(clock_ms) {
        LocalResult::Single(dt) => dt,
        // 时刻→本地是单值的；DST 歧义只出现在本地→时刻方向，这里防御性取首个。
        LocalResult::Ambiguous(first, _second) => first,
        LocalResult::None => return "??:??:??.???".to_owned(),
    };
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        dt.hour(),
        dt.minute(),
        dt.second(),
        dt.timestamp_subsec_millis()
    )
}
