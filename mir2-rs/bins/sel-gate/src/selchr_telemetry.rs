//! CM_SELCHR(103) 在网关侧的旁路计数（卡 `openmir2-selchr-observability`，只读观测）。
//!
//! 目的：把「DBSrv 收到 SELCHR 却没回 525」与「回了、但回包丢在网关/链路」分开。
//! - 上行：客户端 `CM_SELCHR` 帧**已实际以 `Data` 透传给 DBSrv** 的数量
//!   （调用点在 `lib.rs` 的转发分支里，未就绪/未登记/被丢弃的帧不计）；
//! - 下行：DBSrv 发给客户端的原始帧里 `SM_STARTPLAY(525)` / `SM_STARTFAIL(526)` 的数量。
//!
//! 汇总：每 N 条「SELCHR 相关事件」（上行 1 条 + 下行 525/526 各 1 条）打一行；
//! N 来自 conf `SelchrSummaryEvery`（缺省 100）。**不改协议/回包/业务分支**。
//!
//! 判读口径（报告里写死）：
//!   `DBSrv selchr_seen − (525 + 526)` = 服务端无回（含双发/会话失效两支）；
//!   `gate selchr_uplink − DBSrv selchr_seen` = 上行没到 DBSrv；
//!   `DBSrv (525 + 526) − gate (downlink_525 + downlink_526)` = 下行没到客户端。

use std::sync::atomic::{AtomicU64, Ordering};

use mir2_protocol::frame::decode_server_frame;
use mir2_protocol::messages::{SM_STARTFAIL, SM_STARTPLAY};

/// 缺省汇总间隔：每 N 条 SELCHR 事件一行（conf `SelchrSummaryEvery` 可覆盖）。
pub const DEFAULT_SUMMARY_EVERY: u64 = 100;

static SUMMARY_EVERY: AtomicU64 = AtomicU64::new(DEFAULT_SUMMARY_EVERY);
static EVENTS: AtomicU64 = AtomicU64::new(0);
static UPLINK_SELCHR: AtomicU64 = AtomicU64::new(0);
static DOWNLINK_525: AtomicU64 = AtomicU64::new(0);
static DOWNLINK_526: AtomicU64 = AtomicU64::new(0);

/// 进程启动时按配置设置汇总间隔（0 视为缺省，防止 `% 0`）。
pub fn init(summary_every: u64) {
    let every = if summary_every == 0 {
        DEFAULT_SUMMARY_EVERY
    } else {
        summary_every
    };
    SUMMARY_EVERY.store(every, Ordering::Relaxed);
}

fn note_event() -> Option<String> {
    let every = SUMMARY_EVERY.load(Ordering::Relaxed).max(1);
    let n = EVENTS.fetch_add(1, Ordering::Relaxed) + 1;
    if n.is_multiple_of(every) {
        Some(summary_line())
    } else {
        None
    }
}

/// 上行 `CM_SELCHR` 已透传：+1；到汇总点时返回一行（调用方打印）。
///
/// 调用方必须已经确认该帧**真的转发**（`downstream.send` 之前），而不是被未就绪/非法攻击分支丢弃。
pub fn observe_uplink_selchr() -> Option<String> {
    UPLINK_SELCHR.fetch_add(1, Ordering::Relaxed);
    note_event()
}

/// 下行原始帧：只对 `SM_STARTPLAY(525)` / `SM_STARTFAIL(526)` 计数；到汇总点时返回一行。
pub fn observe_downlink_frame(frame: &[u8]) -> Option<String> {
    let Ok(msg) = decode_server_frame(frame) else {
        return None;
    };
    match msg.head.ident {
        SM_STARTPLAY => {
            DOWNLINK_525.fetch_add(1, Ordering::Relaxed);
            note_event()
        }
        SM_STARTFAIL => {
            DOWNLINK_526.fetch_add(1, Ordering::Relaxed);
            note_event()
        }
        _ => None,
    }
}

/// 一行汇总（字段名固定，供日志侧机判）。
#[must_use]
pub fn summary_line() -> String {
    format!(
        "[SelchrTelemetry] selchr_uplink={} downlink_525={} downlink_526={}",
        UPLINK_SELCHR.load(Ordering::Relaxed),
        DOWNLINK_525.load(Ordering::Relaxed),
        DOWNLINK_526.load(Ordering::Relaxed)
    )
}

#[cfg(test)]
static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 测试串行锁：模块单测与 `forward_tests` 共用同一组全局计数。
#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
pub(crate) fn reset_for_tests() {
    EVENTS.store(0, Ordering::Relaxed);
    UPLINK_SELCHR.store(0, Ordering::Relaxed);
    DOWNLINK_525.store(0, Ordering::Relaxed);
    DOWNLINK_526.store(0, Ordering::Relaxed);
    init(DEFAULT_SUMMARY_EVERY);
}

#[cfg(test)]
pub(crate) fn uplink_count() -> u64 {
    UPLINK_SELCHR.load(Ordering::Relaxed)
}

#[cfg(test)]
pub(crate) fn downlink_525_count() -> u64 {
    DOWNLINK_525.load(Ordering::Relaxed)
}

#[cfg(test)]
pub(crate) fn downlink_526_count() -> u64 {
    DOWNLINK_526.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mir2_protocol::frame::{encode_client_frame, encode_server_frame, CommandMessage};
    use mir2_protocol::messages::CM_SELCHR;

    fn head(ident: u16) -> CommandMessage {
        CommandMessage {
            recog: 0,
            ident,
            param: 0,
            tag: 0,
            series: 0,
        }
    }

    #[test]
    fn uplink_counts_only_when_called() {
        let _g = test_lock();
        reset_for_tests();
        assert!(
            observe_uplink_selchr().is_none(),
            "缺省 N=100，第 1 条不打汇总"
        );
        observe_uplink_selchr();
        assert_eq!(uplink_count(), 2);
        assert_eq!(downlink_525_count(), 0);
        assert_eq!(downlink_526_count(), 0);
        let line = summary_line();
        assert!(line.contains("selchr_uplink=2"), "{line}");
        assert!(line.contains("downlink_525=0"), "{line}");
        assert!(line.contains("downlink_526=0"), "{line}");
    }

    #[test]
    fn summary_prints_every_configured_interval() {
        let _g = test_lock();
        reset_for_tests();
        init(2);
        assert!(observe_uplink_selchr().is_none());
        let second = observe_uplink_selchr().expect("第 2 条必须打汇总");
        assert!(second.contains("selchr_uplink=2"), "{second}");
        assert!(observe_uplink_selchr().is_none(), "第 3 条不应对齐到间隔");
        init(DEFAULT_SUMMARY_EVERY);
    }

    #[test]
    fn downlink_counts_525_and_526_separately() {
        let _g = test_lock();
        reset_for_tests();
        let f525 = encode_server_frame(&head(SM_STARTPLAY), b"");
        let f526 = encode_server_frame(&head(SM_STARTFAIL), b"");
        assert!(observe_downlink_frame(&f525).is_none());
        assert!(observe_downlink_frame(&f526).is_none());
        assert_eq!(downlink_525_count(), 1);
        assert_eq!(downlink_526_count(), 1);
        assert_eq!(uplink_count(), 0);
    }

    #[test]
    fn non_selchr_frames_are_ignored() {
        let _g = test_lock();
        reset_for_tests();
        // 下行非 525/526（取 521 作为代表）：不计数。
        let other = encode_server_frame(&head(521), b"");
        assert!(observe_downlink_frame(&other).is_none());
        assert_eq!(
            downlink_525_count() + downlink_526_count() + uplink_count(),
            0
        );
    }

    #[test]
    fn cm_selchr_frame_ident_is_103() {
        assert_eq!(CM_SELCHR, 103);
        let f = encode_client_frame(&head(CM_SELCHR), b"");
        assert_eq!(
            mir2_protocol::frame::decode_client_frame(&f)
                .unwrap()
                .head
                .ident,
            CM_SELCHR
        );
    }
}
