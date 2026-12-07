//! 时钟模块薄代理（卡 `openmir2-clock-source-single`）：
//! 唯一实现在 [`mir2_shared::clock`]，本文件只保留 game-svr 协议面命名与再导出。
//!
//! - [`good_tick_i32`]：oracle `M2Share.GetGoodTick` 的线上取值（`+GD/<t>` 的 `t`），就是共享
//!   模块的 [`mir2_shared::clock::boot_millis_i32`]——`Environment.TickCount` 的 int32 位模式
//!   （2^31 ms 后为负、2^32 ms 回绕，均是线上形态）。
//! - [`now_ms`] / [`injected_origin`] / [`env_clock`] / [`probe_line`]：`MIR2_CLOCK_MS` 注入契约的
//!   再导出（`main` 与 `sim_loop` 继续按原口径使用；注入默认关闭时取值与迁移前逐字节相同）。
//!   `parse_clock` / `ClockError` / `unix_millis` 的权威入口在 `mir2_shared::clock`。
//!
//! **自证行**：[`probe_line`] 产出 `CLOCK_PROBE origin=<n>`，由 `main` 与 `sim_loop` 各打一条。

pub use mir2_shared::clock::{boot_millis_i32, env_clock, injected_origin, now_ms, probe_line};

/// oracle `M2Share.GetGoodTick` 的线上取值（`+GD/<t>` 的 `t`，int32）。
///
/// 与共享模块 [`mir2_shared::clock::boot_millis_i32`] 同义（迁移只换入口不换值）：
/// 未注入 `MIR2_CLOCK_MS` ⇒ 系统开机毫秒（`GetTickCount64`）的 int32 位模式；注入 ⇒
/// `now_ms()` 的 int32 位模式（origin 即「虚拟开机毫秒」）。
#[must_use]
pub fn good_tick_i32() -> i32 {
    boot_millis_i32()
}

#[cfg(test)]
mod tests {
    /// 迁移等价：`good_tick_i32` 必须就是共享模块的 `boot_millis_i32`（同一实现）。
    #[test]
    fn good_tick_is_shared_boot_millis() {
        assert_eq!(
            super::good_tick_i32(),
            mir2_shared::clock::boot_millis_i32()
        );
    }
}
