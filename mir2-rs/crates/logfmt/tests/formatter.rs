//! `mir2_logfmt` 的换算牙（集成测试）：精度、跨日、DST 边界、生产入口同源、极端输入哨兵。
//!
//! DST 用注入时区 `EasternDst`（复刻 IANA `America/New_York`）证明换算**委托给时区在瞬时的
//! 偏移**，而非写死 UTC/+8——在本 +08 机上也能区分。生产入口 `prefix` 必须等价于 `chrono::Local`。

use chrono::{Datelike, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Weekday};
use mir2_logfmt::{prefix, prefix_in};

/// UTC 瞬时（年月日时分秒毫）→ 纪元毫秒。用 chrono 自己的（可信）换算构造输入。
fn utc_ms(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32, milli: u32) -> i64 {
    NaiveDate::from_ymd_opt(y, mo, d)
        .unwrap()
        .and_hms_milli_opt(h, mi, s, milli)
        .unwrap()
        .and_utc()
        .timestamp_millis()
}

#[test]
fn preserves_millisecond_precision_and_pads() {
    // +08:00：UTC 05:00:01.123 → 本地 13:00:01.123
    let tz = FixedOffset::east_opt(8 * 3600).unwrap();
    assert_eq!(
        prefix_in(utc_ms(2026, 6, 1, 5, 0, 1, 123), &tz),
        "13:00:01.123"
    );
}

#[test]
fn applies_offset_and_crosses_day_at_midnight() {
    // +02:00：UTC 23:00 同日 → 次日 01:00
    let plus2 = FixedOffset::east_opt(2 * 3600).unwrap();
    assert_eq!(
        prefix_in(utc_ms(2026, 1, 1, 23, 0, 0, 0), &plus2),
        "01:00:00.000"
    );
    // -05:00：UTC 02:00 → 前一日 21:00（跨日回退）
    let minus5 = FixedOffset::east_opt(-5 * 3600).unwrap();
    assert_eq!(
        prefix_in(utc_ms(2026, 1, 1, 2, 0, 0, 0), &minus5),
        "21:00:00.000"
    );
    // +14:00：UTC 23:30 → 次日 13:30
    let plus14 = FixedOffset::east_opt(14 * 3600).unwrap();
    assert_eq!(
        prefix_in(utc_ms(2026, 1, 1, 23, 30, 0, 0), &plus14),
        "13:30:00.000"
    );
}

/// 第 `nth` 个 `weekday`（1 起）在 `month` 月的 `hour:00`（UTC 解释）。
fn nth_weekday_utc(year: i32, month: u32, weekday: Weekday, nth: u32, hour: u32) -> NaiveDateTime {
    let first = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
    // Sunday=0..Saturday=6；把「本月首个目标星期几」的日号算出来，再加 n-1 周。
    let first_from_sun = first.weekday().num_days_from_sunday();
    let target_from_sun = weekday.num_days_from_sunday();
    let day = 1 + (target_from_sun + 7 - first_from_sun) % 7 + 7 * (nth - 1);
    NaiveDate::from_ymd_opt(year, month, day)
        .unwrap()
        .and_hms_opt(hour, 0, 0)
        .unwrap()
}

/// 测试用 DST 时区，复刻 IANA `America/New_York`（2007+ 规则）：
/// 标准 UTC-5，夏令 UTC-4；DST 起于 3 月第二个周日 02:00 本地（=07:00Z），
/// 止于 11 月第一个周日 02:00 本地夏令（=06:00Z）。
///
/// 它只用于**证明 `prefix_in` 把偏移委托给时区在瞬时的取值**（不是固定 +8/UTC）——
/// 生产路径 [`prefix`] 用的是真实 [`chrono::Local`]。
#[derive(Clone, Copy, Debug)]
struct EasternDst;

fn std_off() -> FixedOffset {
    FixedOffset::east_opt(-5 * 3600).unwrap()
}
fn dst_off() -> FixedOffset {
    FixedOffset::east_opt(-4 * 3600).unwrap()
}
fn is_dst_utc(utc: &NaiveDateTime) -> bool {
    let year = utc.year();
    let start = nth_weekday_utc(year, 3, Weekday::Sun, 2, 7); // 07:00Z
    let end = nth_weekday_utc(year, 11, Weekday::Sun, 1, 6); // 06:00Z
    *utc >= start && *utc < end
}

impl TimeZone for EasternDst {
    type Offset = FixedOffset;

    fn from_offset(_offset: &Self::Offset) -> Self {
        EasternDst
    }

    fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<Self::Offset> {
        self.offset_from_local_datetime(&local.and_hms_opt(0, 0, 0).unwrap())
    }

    fn offset_from_utc_date(&self, utc: &NaiveDate) -> Self::Offset {
        self.offset_from_utc_datetime(&utc.and_hms_opt(0, 0, 0).unwrap())
    }

    fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<Self::Offset> {
        let mut hits = Vec::new();
        for off in [std_off(), dst_off()] {
            let utc = local
                .checked_sub_signed(chrono::TimeDelta::seconds(i64::from(off.local_minus_utc())))
                .unwrap();
            if self.offset_from_utc_datetime(&utc) == off {
                hits.push(off);
            }
        }
        if hits.is_empty() {
            return LocalResult::None;
        }
        if let [a, b] = hits.as_slice() {
            return LocalResult::Ambiguous(*a, *b);
        }
        LocalResult::Single(hits[0])
    }

    fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> Self::Offset {
        if is_dst_utc(utc) {
            dst_off()
        } else {
            std_off()
        }
    }
}

#[test]
fn delegates_offset_to_timezone_not_hardcoded() {
    // 同一 UTC 12:00 在两个季节落到不同本地小时——若写死 +8 会得 20:00，写死 UTC 会得 12:00。
    assert_eq!(
        prefix_in(utc_ms(2026, 1, 15, 12, 0, 0, 0), &EasternDst),
        "07:00:00.000"
    ); // EST -5
    assert_eq!(
        prefix_in(utc_ms(2026, 7, 15, 12, 0, 0, 0), &EasternDst),
        "08:00:00.000"
    ); // EDT -4
}

#[test]
fn spring_forward_boundary_flips_at_exact_utc_instant() {
    // 2026-03-08：07:00Z 由 EST(-5) 跳 EDT(-4)，本地 01:59:59.999 → 03:00:00.000（跳过 02 时）。
    assert_eq!(
        prefix_in(utc_ms(2026, 3, 8, 6, 59, 59, 999), &EasternDst),
        "01:59:59.999"
    );
    assert_eq!(
        prefix_in(utc_ms(2026, 3, 8, 7, 0, 0, 0), &EasternDst),
        "03:00:00.000"
    );
}

#[test]
fn fall_back_boundary_flips_at_exact_utc_instant() {
    // 2026-11-01：06:00Z 由 EDT(-4) 回 EST(-5)，本地 01:59:59.999 → 01:00:00.000（回拨）。
    assert_eq!(
        prefix_in(utc_ms(2026, 11, 1, 5, 59, 59, 999), &EasternDst),
        "01:59:59.999"
    );
    assert_eq!(
        prefix_in(utc_ms(2026, 11, 1, 6, 0, 0, 0), &EasternDst),
        "01:00:00.000"
    );
}

#[test]
fn production_prefix_uses_local_timezone() {
    // 生产入口必须与显式 `chrono::Local` 渲染完全一致（同源，避免两套换算）。
    let ms = utc_ms(2026, 1, 15, 12, 34, 56, 789);
    assert_eq!(prefix(ms), prefix_in(ms, &chrono::Local));
    // 且该毫秒在本地时区可表示（不 panic），形状恒为 `HH:MM:SS.mmm`。
    assert!(chrono::Local.timestamp_millis_opt(ms).single().is_some());
    let out = prefix(ms);
    assert_eq!(
        out.len(),
        12,
        "shape `HH:MM:SS.mmm` => 12 chars, got {out:?}"
    );
    assert_eq!(&out[2..3], ":");
    assert_eq!(&out[5..6], ":");
    assert_eq!(&out[8..9], ".");
}

#[test]
fn unrepresentable_instant_returns_sentinel_without_panic() {
    assert_eq!(prefix_in(i64::MAX, &EasternDst), "??:??:??.???");
}
