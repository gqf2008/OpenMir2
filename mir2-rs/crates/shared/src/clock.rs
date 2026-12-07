//! **唯一时钟源**（卡 `openmir2-clock-source-single`，P0 时间基座）。
//!
//! 两个语义明确的入口：
//!
//! - [`boot_millis_i32`]：`HUtil32.GetTickCount()` / `Environment.TickCount` 的等价物——
//!   开机毫秒的 **int32 位模式**（`GetTickCount` 在 2^32 ms≈49.7 天回绕；.NET `int` 在
//!   2^31 ms≈24.85 天后为负）。负值与回绕都是**线上形态**，必须按位复刻。
//!   **本机事实（2026-12-07）**：机器自 2026-11-07 08:09 起机，uptime≈30 天 ⇒ 开机毫秒已过
//!   2^31 ⇒ oracle `GetTickCount()` 现在就是负 int32（见 `boot_region_*` 用例）。
//! - [`unix_millis`]：Unix 纪元毫秒（`DateTimeOffset.Now.ToUnixTimeMilliseconds` 语义），
//!   只用于确需外部纪元对齐处（日志/落库时间戳）。
//!
//! **`MIR2_CLOCK_MS` 注入规则**（M3 横切前置 `openmir2-m3-clock-injection`，口径照
//! `MIR2_RNG_SEED`/T-30）：
//!
//! - 设合法十进制 `i64` 毫秒 ⇒ [`now_ms`] = `origin + 自本进程首次取钟起的单调经过`，
//!   [`boot_millis_i32`] 取该值的 int32 位模式（`origin` 即「虚拟开机毫秒」，与
//!   `world.clock_ms`/所有时间门同源；夹具/对拍可判）。
//! - 未设/空串 ⇒ 墙钟 / 系统开机毫秒（生产默认，**逐字节不变**）。
//! - 非法值（非十进制 i64/溢出/含非 UTF-8 字节）⇒ [`ClockError`]，`main` 在起监听之前
//!   `?` 传播 ⇒ **显式非零退出**（不许静默降级）。
//!
//! 本模块是全 workspace 的**唯一实现**；`bins/game-svr/src/clock.rs` 只做薄代理
//! （`boot_millis_i32` = [`boot_millis_i32`]，供 `+GD` 线上帧使用）。
//!
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 可注入时钟起点的环境变数名（形如既有 `MIR2_RNG_SEED`）。
pub const CLOCK_ENV: &str = "MIR2_CLOCK_MS";

/// `MIR2_CLOCK_MS` 解析失败（对应 `main` 的 fail-closed 退出）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockError {
    message: String,
}

impl ClockError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ClockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ClockError {}

/// 解析 `MIR2_CLOCK_MS` 的文本（口径照 `seed::parse_seed`）。
///
/// - `None`（变数未设）或 `Some("")`（空串）⇒ `Ok(None)`：**不启用**；
/// - 十进制 `i64`（允许前后空白与 `+`/`-`）⇒ `Ok(Some(origin))`；
/// - 其余（非数字/十六进制/小数/溢出）⇒ `Err`。
///
/// 注意空白串（`"   "`）：空串分支不认它，会走到 `parse` 并失败 ⇒ `Err`（**不是**「空串」）。
pub fn parse_clock(raw: Option<&str>) -> Result<Option<i64>, ClockError> {
    let Some(text) = raw else {
        return Ok(None);
    };
    if text.is_empty() {
        return Ok(None);
    }
    text.trim()
        .parse::<i64>()
        .map(Some)
        .map_err(|_| ClockError::new(format!("{CLOCK_ENV} 不是合法 i64 毫秒: {text}")))
}

/// 从进程环境读 `MIR2_CLOCK_MS`（生产路径入口；`main` 在起监听之前调用 ⇒ fail-closed）。
pub fn env_clock() -> Result<Option<i64>, ClockError> {
    match std::env::var_os(CLOCK_ENV) {
        None => Ok(None),
        Some(os) => match os.to_str() {
            Some(text) => parse_clock(Some(text)),
            // 变数是 .NET string（Windows 上 UTF-16）⇒ 非 UTF-8 是异常形态；不当成「没设」静默放行。
            None => Err(ClockError::new(format!(
                "{CLOCK_ENV} 含非 UTF-8 字节: {os:?}"
            ))),
        },
    }
}

/// 启用后的注入时钟：固定起点 + 首次取钟起的单调经过。
#[derive(Debug)]
struct Injected {
    origin: i64,
    start: Instant,
}

impl Injected {
    fn new(origin: i64) -> Self {
        Self {
            origin,
            start: Instant::now(),
        }
    }

    /// `origin + 单调经过毫秒`（单调 ⇒ 不受墙钟回拨影响）。
    fn now_ms(&self) -> i64 {
        let elapsed = i64::try_from(self.start.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.origin.saturating_add(elapsed)
    }
}

/// 进程内唯一注入源（`OnceLock` ⇒ 环境只读一次，且与 `main` 的校验同源）。
static SOURCE: OnceLock<Option<Injected>> = OnceLock::new();

fn source() -> &'static Option<Injected> {
    SOURCE.get_or_init(|| match env_clock() {
        Ok(Some(origin)) => Some(Injected::new(origin)),
        // 非法值已由 `main::env_clock()?` 在起监听之前拦下并非零退出；此处防御性退回「不启用」。
        Ok(None) | Err(_) => None,
    })
}

/// 未注入时的墙钟毫秒（**与改动前 `main::now_ms()` 逐字节相同**）。
fn wall_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Unix 纪元毫秒（`DateTimeOffset.Now.ToUnixTimeMilliseconds`）。
///
/// 与 [`crate::hutil32::get_timestamp`] 同义（后者委托到这里、API 不变）；系统时钟早于纪元时
/// 返回负值（与 .NET `ToUnixTimeMilliseconds` 的位语义一致）。**不要**用它冒充 oracle tick
/// （`GetTickCount` 是开机毫秒 int32 ⇒ 用 [`boot_millis_i32`]）。
#[must_use]
pub fn unix_millis() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// 当前毫秒：注入启用 ⇒ `origin + 单调经过`；未启用 ⇒ 墙钟（行为一字不改）。
#[must_use]
pub fn now_ms() -> i64 {
    match source() {
        Some(injected) => injected.now_ms(),
        None => wall_now_ms(),
    }
}

/// 注入启用的起点；未启用 ⇒ `None`（调用方据此决定是否覆盖 `world.clock_ms`）。
#[must_use]
pub fn injected_origin() -> Option<i64> {
    source().as_ref().map(|s| s.origin)
}

/// 系统开机毫秒（u64）。Windows = `GetTickCount64`（经 `uptime_lib` 安全封装，单位毫秒）。
///
/// **为什么是 `uptime_lib` 而不是裸 FFI**：workspace `unsafe_code = "forbid"` 全局生效，
/// `GetTickCount64` 的 `extern` 声明需要 `unsafe` ⇒ 直接写 FFI 编译即红。卡
/// `openmir2-clock-source-single`（2026-12-08 总监裁定）把 shared 的「零依赖」判据改为
/// **显式白名单 `["uptime_lib"]`**（`mir2-world-bevy --test no_parallel` 钉住，其余依赖仍红）：
/// `uptime_lib` 是只读、无线程/无并行的成熟安全封装（MIT），与「零依赖」的初衷（不给 B 线
/// 引入并行/线程面）不冲突。决策记录见 `docs/issues/openmir2-clock-source-single.md`。
///
/// 非 Windows：没有等价的开机毫秒 API ⇒ 返回 `None`，由调用方退回 [`process_start_ms`]
/// （只保证可解析、单调；判据不覆盖非 oracle 平台）。
fn system_boot_ms() -> Option<u64> {
    #[cfg(windows)]
    {
        uptime_lib::get()
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 进程启动以来的毫秒（只在系统开机毫秒取不到时兜底；本机 `GetTickCount64` 不会失败）。
///
/// 目的不是冒充开机毫秒，而是**不让 `+GD` 退回 13 位 Unix 毫秒**：兜底值仍是 9–10 位的
/// 单调毫秒，BotSrv `int.TryParse` 不会再溢出成 0。
fn process_start_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// `Environment.TickCount` 的位模式：低 32 位按 int32 重解释。
///
/// oracle 口径：`HUtil32.GetTickCount()` = `Environment.TickCount`（`src/OpenMir2/HUtil32.cs:36-39`）
/// 是 32 位开机毫秒——`GetTickCount` 在 2^32 ms（≈49.7 天）回绕，.NET 的 `int` 在 2^31 ms
/// （≈24.85 天）后为负；`MessageSettings.sSTATUS_GOOD = "+GD/{0}"` 用 `int` 十进制打印 ⇒
/// 回绕/负值都是**线上形态**，必须逐字节复刻（负值客户端/`BotSrv` 按 `rtime <= 0` 忽略，与 oracle 同）。
fn int32_bits(ms: u64) -> i32 {
    // `& u32::MAX` 后 `u32::try_from` 恒成功；不用 `as` 以免被误读成「饱和/截断」语义。
    let low = u32::try_from(ms & u64::from(u32::MAX)).unwrap_or(0);
    i32::from_ne_bytes(low.to_ne_bytes())
}

/// `+GD/<t>` 的取值规则（纯函数，便于逐支判据）：
/// 注入启用 ⇒ `injected`（`now_ms()` = origin + 单调经过）；未启用 ⇒ 开机毫秒 `boot_ms`。
fn boot_from(injected: Option<i64>, boot_ms: Option<u64>) -> i32 {
    match injected {
        Some(now) => int32_bits(now as u64),
        None => int32_bits(boot_ms.unwrap_or_else(process_start_ms)),
    }
}

/// oracle `M2Share.GetGoodTick` 的线上取值（`+GD/<t>` 的 `t`，int32）。
///
/// - **未注入 `MIR2_CLOCK_MS`**（生产）：系统开机毫秒（`GetTickCount64`）的 int32 位模式
///   ⇒ 与 C# `Environment.TickCount` 同源同量纲（修复前是 Unix 纪元毫秒，13 位 ⇒ BotSrv
///   `int.TryParse` 溢出 ⇒ `rtime=0` ⇒ 动作 ack 样本恒 0）。
/// - **注入 `MIR2_CLOCK_MS`**（夹具/对拍）：`now_ms()` 的 int32 位模式——origin 即「虚拟开机
///   毫秒」，与 `world.clock_ms`/所有时间门同源；测试可判（见 `good_tick_rule_*` 用例）。
#[must_use]
pub fn boot_millis_i32() -> i32 {
    match source() {
        Some(_) => boot_from(Some(now_ms()), None),
        None => boot_from(None, system_boot_ms()),
    }
}

/// 自证行：`CLOCK_PROBE origin=<n>`（进程级判据只读日志即可；未启用 ⇒ 不打）。
#[must_use]
pub fn probe_line(origin: i64) -> String {
    format!("CLOCK_PROBE origin={origin}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_clock_unset_or_empty_is_disabled() {
        assert_eq!(parse_clock(None), Ok(None), "未设变数 ⇒ 不启用");
        assert_eq!(parse_clock(Some("")), Ok(None), "空串 ⇒ 不启用");
    }

    #[test]
    fn parse_clock_accepts_decimal_with_sign_and_whitespace() {
        assert_eq!(parse_clock(Some("0")), Ok(Some(0)));
        assert_eq!(
            parse_clock(Some("1700000000000")),
            Ok(Some(1_700_000_000_000))
        );
        assert_eq!(parse_clock(Some(" +7 ")), Ok(Some(7)), "允许前后空白/正号");
        assert_eq!(parse_clock(Some("-7")), Ok(Some(-7)), "允许负号");
        assert_eq!(parse_clock(Some("9223372036854775807")), Ok(Some(i64::MAX)));
        assert_eq!(
            parse_clock(Some("-9223372036854775808")),
            Ok(Some(i64::MIN))
        );
    }

    #[test]
    fn parse_clock_rejects_non_integer() {
        for text in ["abc", "0x10", "1.5", "9223372036854775808", "   "] {
            assert!(
                parse_clock(Some(text)).is_err(),
                "{text:?} 不是合法 i64 毫秒，必须 Err（fail-closed）"
            );
        }
    }

    /// 构造级判据：注入源从固定 origin 起，且**单调不减**（不是墙钟）。
    #[test]
    fn injected_clock_starts_at_origin_and_is_monotonic() {
        let inj = Injected::new(1_700_000_000_000);
        let first = inj.now_ms();
        assert!(
            first >= 1_700_000_000_000,
            "首个读数必须 >= origin（origin + 经过），实得 {first}"
        );
        assert!(
            first < 1_700_000_000_000 + 60_000,
            "首个读数必须贴近 origin（构造到首读 < 60s），实得 {first}"
        );
        let second = inj.now_ms();
        assert!(second >= first, "单调不减：{first} -> {second}");
        assert!(
            second - first < 60_000,
            "同用例内经过必须很小，实得 {}",
            second - first
        );
    }

    #[test]
    fn probe_line_shape() {
        assert_eq!(probe_line(42), "CLOCK_PROBE origin=42");
    }

    /// **卡 `openmir2-gd-ack-boot-millis` 牙①**：`Environment.TickCount` 的 int32 位模式。
    ///
    /// 位模式错（例如不退化成低 32 位）⇒ 线上 `+GD` 与 oracle 不同字节。
    #[test]
    fn boot_millis_i32_is_environment_tick_count_bits() {
        assert_eq!(int32_bits(0), 0);
        // C# A/B 实测 9 位值（同夹具同 BotSrv，`act_first=+GD/664724750`）原样透出。
        assert_eq!(int32_bits(664_724_750), 664_724_750);
        assert_eq!(int32_bits(0x7FFF_FFFF), i32::MAX);
        assert_eq!(
            int32_bits(0x8000_0000),
            i32::MIN,
            "2^31 ms 后 .NET int 为负"
        );
        assert_eq!(int32_bits(0xFFFF_FFFF), -1);
        assert_eq!(int32_bits(0x1_0000_0000), 0, "2^32 ms 回绕");
        assert_eq!(int32_bits(0x1_0000_0001), 1);

        // 修复前形态的负例：Unix 纪元毫秒（13 位）**不得**原样当 tick 送出
        // （BotSrv `int.TryParse` 溢出 ⇒ rtime=0 ⇒ tick_samples=0）。
        let unix_ms: u64 = 1_794_674_538_681;
        let bits = int32_bits(unix_ms);
        assert_ne!(
            i64::from(bits),
            i64::try_from(unix_ms).expect("13 位在 i64 内"),
            "Unix 毫秒不得原样透出"
        );
        assert_eq!(bits, i32::from_ne_bytes((unix_ms as u32).to_ne_bytes()));
    }

    /// **牙②（注入契约）**：注入优先于开机毫秒；整条规则 = `now_ms()` 的 int32 截断。
    #[test]
    fn boot_rule_prefers_injection_and_uses_boot_ms_otherwise() {
        // 注入：只认注入值，即使同时给了开机毫秒也忽略。
        assert_eq!(boot_from(Some(7_000), Some(664_000_000)), 7_000);
        assert_eq!(
            boot_from(Some(i64::from(i32::MAX) + 1), None),
            i32::MIN,
            "注入值按同一 int32 规则截断"
        );
        // 未注入：开机毫秒的位模式（含回绕侧）。
        assert_eq!(boot_from(None, Some(664_724_750)), 664_724_750);
        assert!(boot_from(None, Some(0x8000_0000)).is_negative());
        assert_eq!(boot_from(None, Some(0x1_0000_0001)), 1);
    }

    /// **牙③（生产口径）**：未注入时 `boot_millis_i32()` 与独立读取的开机毫秒一致。
    ///
    /// 变异「改回 Unix 毫秒」⇒ 与参考值差 ~1.79e12（远超容差）⇒ 红。
    #[test]
    fn boot_uninjected_follows_boot_ms() {
        if source().is_some() {
            // 门禁不设 `MIR2_CLOCK_MS`；若被外部注入，按注入契约判（见牙②）。
            let v = i64::from(boot_millis_i32());
            let want = i64::from(int32_bits(now_ms() as u64));
            assert!(
                (v - want).abs() <= 2_000,
                "注入时 +GD 必须取 now_ms()：v={v} now={want}"
            );
            return;
        }
        let reference = system_boot_ms().expect("Windows GetTickCount64 必须可用");
        let want = i64::from(int32_bits(reference));
        let v = i64::from(boot_millis_i32());
        assert!(
            (v - want).abs() <= 2_000,
            "未注入 +GD 必须等于开机毫秒（int32 位模式）：v={v} boot_ms={reference} want={want}"
        );
    }

    /// **真实区间（本机 2026-12-07，uptime≈30 天）**：开机毫秒已过 2^31 ⇒ `boot_millis_i32()`
    /// 必须是**负 int32**；位模式与独立读到的开机毫秒逐位一致。未到 2^31 的机器只做一致性
    /// 断言（不硬编码本机数值，避免换机即红）。
    #[test]
    fn boot_region_matches_real_uptime_bits() {
        if source().is_some() {
            // 注入臂由 `boot_rule_*` 覆盖；本用例钉生产口径（未注入）。
            return;
        }
        let Some(ms) = system_boot_ms() else {
            return; // 非 Windows：无 GetTickCount64，跳过真实区间证据
        };
        let want = int32_bits(ms);
        let v = boot_millis_i32();
        eprintln!(
            "boot_region: boot_ms={ms} bit_low32={} boot_millis_i32={v}",
            ms & u64::from(u32::MAX)
        );
        assert!(
            (i64::from(v) - i64::from(want)).abs() <= 2_000,
            "boot_millis_i32 必须等于开机毫秒的 int32 位模式：v={v} boot_ms={ms} want={want}"
        );
        if ms > 0x8000_0000 {
            assert!(
                v < 0,
                "本机 uptime={ms} ms 已过 2^31（≈24.85 天）⇒ GetTickCount 必须是负 int32，实测 {v}"
            );
        }
    }

    /// `unix_millis` 是 13 位纪元毫秒（不是开机毫秒）。
    #[test]
    fn unix_millis_is_epoch_scale() {
        let v = unix_millis();
        assert!(v > 1_700_000_000_000, "Unix 毫秒应为 13 位，实得 {v}");
        assert!(v < 4_000_000_000_000, "Unix 毫秒量级异常：{v}");
    }
}
