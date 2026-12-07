//! SelGate 的遗留 INI 配置读取（`config.conf`），键名照现网，**缺失即报错**（M1 验收④）。
//!
//! 现网样件（`E:\MirServer\SelGate\config.conf`）：
//! ```ini
//! [SelGate]
//! ServerAddr0=127.0.0.1
//! ServerPort0=5500     ; 下游 DBSrv
//! GateAddr0=127.0.0.1
//! GatePort0=7000       ; 对外监听
//! ```

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::idle_timeout::{DEFAULT_TIMEOUT_MS, MIN_TIMEOUT_MS};

/// 网关配置（只取 M1 必需项 + 会话超时；其余键留给后续按需补）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateConfig {
    /// 下游 DBSrv 地址。
    pub srv_addr: String,
    /// 下游 DBSrv 端口（现网 5500）。
    pub srv_port: u16,
    /// 对外监听地址。
    pub gate_addr: String,
    /// 对外监听端口（现网 7000）。
    pub gate_port: u16,
    /// 会话空闲超时（ms）。C# `[Integer] ClientTimeOutTime`：缺省 60s、`<10s` 夹到 10s。
    pub client_timeout_ms: u64,
    /// SELCHR 遥测汇总间隔（每 N 条 SELCHR 相关事件一行）。可选键
    /// `[SelGate] SelchrSummaryEvery`：缺省 100，非法/0 ⇒ 100（卡 `openmir2-selchr-observability`）。
    pub selchr_summary_every: u64,
}

/// 默认配置文件：可执行文件同目录的 `config.conf`（与 C# `AppContext.BaseDirectory` 一致）。
#[must_use]
pub fn default_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("config.conf")
}

/// 读取并校验配置。
///
/// # Errors
/// 文件不存在、缺 `[SelGate]` 段、缺任一必需键、端口非法 —— 都返回错误（调用方据此非零退出）。
pub fn load(path: &Path) -> Result<GateConfig> {
    // 照 oracle（`ConfigFile.cs:263`）读原始字节 + **GB2312** 解码：现网 `SelGate\config.conf`
    // 含中文（如 `Title=热血传奇`），严格 UTF-8 会在这种配置上失败。
    let bytes = std::fs::read(path).with_context(|| {
        format!(
            "读取配置文件失败：{}（M1④：缺配置必须明确报错退出）",
            path.display()
        )
    })?;
    let text = mir2_script::cp936::decode_config_text(&bytes);
    let section = parse_section(&text, "SelGate");
    let get = |key: &str| -> Result<String> {
        section
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
            .ok_or_else(|| anyhow::anyhow!("配置缺少 [SelGate] {key}（M1④）"))
    };
    let port = |key: &str| -> Result<u16> {
        let raw = get(key)?;
        raw.parse::<u16>()
            .map_err(|_| anyhow::anyhow!("配置 {key} 端口非法：{raw:?}"))
    };
    // 与 C# SelGate 对齐：它监听 `IPAddress.Any`，现网 config.conf **没有 GateAddr0** ⇒ 该项可选，缺省 0.0.0.0。
    let gate_addr = section
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("GateAddr0"))
        .map_or_else(|| "0.0.0.0".to_string(), |(_, v)| v.clone());
    let cfg = GateConfig {
        srv_addr: get("ServerAddr0")?,
        srv_port: port("ServerPort0")?,
        gate_addr,
        gate_port: port("GatePort0")?,
        client_timeout_ms: client_timeout_ms(&text),
        selchr_summary_every: selchr_summary_every(&section),
    };
    if cfg.srv_port == 0 || cfg.gate_port == 0 {
        bail!("端口为 0 非法：{cfg:?}");
    }
    Ok(cfg)
}

/// `[SelGate] SelchrSummaryEvery`（本仓新增的可选观测键，不影响 oracle 行为）：
/// 缺省 100；非数字 / 0 ⇒ 100。上限夹到 1_000_000，防止误配出「每帧一行」。
fn selchr_summary_every(section: &[(String, String)]) -> u64 {
    const DEFAULT: u64 = 100;
    const MAX: u64 = 1_000_000;
    let parsed = section
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("SelchrSummaryEvery"))
        .and_then(|(_, v)| v.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT);
    parsed.min(MAX)
}

/// C# `SelGate/Conf/ConfigManager.cs:33-38` 的 `[Integer] ClientTimeOutTime`。
///
/// 语义：键缺失 / 非法 ⇒ 缺省 `60 * 1000`；解析成功但 `< 10 * 1000` ⇒ 夹到 `10 * 1000`。
/// C# 在夹取后会 `WriteInteger` 回写 config.conf；Rust 只在内存里夹取、**不改写用户配置**
/// （回写属配置持久化副作用，不改变客户端可观测行为；报告已登记）。
fn client_timeout_ms(text: &str) -> u64 {
    let section = parse_section(text, "Integer");
    let raw = section
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("ClientTimeOutTime"))
        .map(|(_, v)| v.trim());
    // C# `ReadInteger` 走 `int.TryParse`（**i32**）：超出 i32 范围（如 2147483648）即失败 ⇒ 缺省。
    let default = i32::try_from(DEFAULT_TIMEOUT_MS).unwrap_or(i32::MAX);
    let parsed = raw.and_then(|v| v.parse::<i32>().ok()).unwrap_or(default);
    // C# `if (m_nClientTimeOutTime < 10 * 1000) m_nClientTimeOutTime = 10 * 1000;`
    let min = i32::try_from(MIN_TIMEOUT_MS).unwrap_or(i32::MAX);
    let clamped = parsed.max(min);
    u64::try_from(clamped).unwrap_or(DEFAULT_TIMEOUT_MS)
}

/// 取 `[section]` 下的键值对（大小写不敏感；`;`/`#` 起头为整行注释）。
///
/// 行尾注释**只认 `;;`**（C# `ConfigFile.cs:312` `str.IndexOf(";;")`）：单个 `;` 属于值的一部分。
fn parse_section(text: &str, want: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(name) = rest.strip_suffix(']') {
                in_section = name.trim().eq_ignore_ascii_case(want);
            }
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.split_once(";;").map_or(v, |(head, _)| head).trim();
        out.push((k.trim().to_string(), v.to_string()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 现网样件必须能解析出 7000/5500 四元组。
    #[test]
    fn parses_deployed_sel_gate_conf() {
        let dir = std::env::temp_dir().join(format!("lg-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        std::fs::write(
            &p,
            "[SelGate]\nKeepConnectTimeOut=60000\nServerAddr0=127.0.0.1\nServerPort0=5500\nGateAddr0=127.0.0.1\nGatePort0=7000\nShowDebug=0\n",
        )
        .unwrap();
        let cfg = load(&p).unwrap();
        assert_eq!(cfg.srv_addr, "127.0.0.1");
        assert_eq!(cfg.srv_port, 5500);
        assert_eq!(cfg.gate_addr, "127.0.0.1");
        assert_eq!(cfg.gate_port, 7000);
        // `[SelGate] KeepConnectTimeOut` 不是 oracle 读取的键；超时取 `[Integer]` 缺省。
        assert_eq!(cfg.client_timeout_ms, 60_000);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 判据：`[Integer] ClientTimeOutTime` 必须被读出（C# `ConfigManager.cs:33`）。
    /// 牙：把读取改回常量 60000 ⇒ 本用例红。
    #[test]
    fn parses_integer_client_timeout() {
        let dir = std::env::temp_dir().join(format!("sg-timeout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        std::fs::write(
            &p,
            "[Integer]\nClientTimeOutTime=45000\n\n[SelGate]\nServerAddr0=127.0.0.1\n\
             ServerPort0=5500\nGatePort0=7100\n",
        )
        .unwrap();
        assert_eq!(load(&p).unwrap().client_timeout_ms, 45_000);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 判据：缺键/非法值 ⇒ 60s；`<10s`（含负数）⇒ 夹到 10s（C# `ConfigManager.cs:33-38`）。
    /// 牙：去掉夹取、或把非法值当 0 ⇒ 本用例红。
    #[test]
    fn client_timeout_defaults_and_clamps_like_oracle() {
        let dir = std::env::temp_dir().join(format!("sg-timeout-clamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        let base = "[SelGate]\nServerAddr0=127.0.0.1\nServerPort0=5500\nGatePort0=7100\n";
        for (integer, want) in [
            (String::new(), 60_000_u64),                             // 缺键 ⇒ 缺省
            ("[Integer]\nClientTimeOutTime=abc\n".into(), 60_000),   // 非法 ⇒ 缺省
            ("[Integer]\nClientTimeOutTime=5000\n".into(), 10_000),  // 低于 10s ⇒ 夹取
            ("[Integer]\nClientTimeOutTime=-1\n".into(), 10_000),    // 负数 ⇒ 夹取
            ("[Integer]\nClientTimeOutTime=10000\n".into(), 10_000), // 恰好 10s
        ] {
            std::fs::write(&p, format!("{integer}{base}")).unwrap();
            assert_eq!(
                load(&p).unwrap().client_timeout_ms,
                want,
                "[Integer] 段={integer:?} 时必须得到 {want}ms"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 判据（F2）：`ClientTimeOutTime` 按 C# `int.TryParse` 的 **i32** 宽度解析；
    /// 超出 i32 范围 ⇒ 解析失败 ⇒ 缺省 60s（不是 i64 直接接受）。
    /// 牙：改回 `parse::<i64>()` ⇒ `2147483648` 会被接受 ⇒ 本用例红。
    #[test]
    fn client_timeout_parses_i32_like_oracle() {
        let dir = std::env::temp_dir().join(format!("sg-timeout-i32-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        let base = "[SelGate]\nServerAddr0=127.0.0.1\nServerPort0=5500\nGatePort0=7100\n";
        for (raw, want) in [
            ("2147483648", 60_000_u64),    // i32::MAX + 1 ⇒ TryParse 失败 ⇒ 缺省
            ("-2147483649", 60_000),       // i32::MIN - 1 ⇒ TryParse 失败 ⇒ 缺省
            ("2147483647", 2_147_483_647), // i32::MAX 可接受（不再夹到缺省）
        ] {
            std::fs::write(&p, format!("[Integer]\nClientTimeOutTime={raw}\n{base}")).unwrap();
            assert_eq!(
                load(&p).unwrap().client_timeout_ms,
                want,
                "ClientTimeOutTime={raw} 必须得到 {want}ms（C# int.TryParse 口径）"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 判据（F3）：行尾注释**只认 `;;`**（C# `ConfigFile.cs:312` `IndexOf(";;")`）；
    /// 单个 `;` 属于值的一部分，因此 `45000;semi` 解析失败 ⇒ 缺省。
    /// 牙：改回在第一个 `;` 截断 ⇒ 第一条会得到 45_000 ⇒ 本用例红。
    #[test]
    fn tail_comment_only_on_double_semicolon_like_oracle() {
        let dir = std::env::temp_dir().join(format!("sg-timeout-comment-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        let base = "[SelGate]\nServerAddr0=127.0.0.1\nServerPort0=5500\nGatePort0=7100\n";
        for (line, want) in [
            ("ClientTimeOutTime=45000;semi", 60_000_u64), // 单个 ; 仍在值里 ⇒ 非法 ⇒ 缺省
            ("ClientTimeOutTime=45000;;tail", 45_000),    // 双 ;; 才是行尾注释
        ] {
            std::fs::write(&p, format!("[Integer]\n{line}\n{base}")).unwrap();
            assert_eq!(
                load(&p).unwrap().client_timeout_ms,
                want,
                "{line:?} 必须得到 {want}ms（C# 只把 `;;` 当行尾注释）"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 判据：同名键放在 `[SelGate]` 段**不得**被当成超时（oracle 读 `[Integer]`）。
    #[test]
    fn client_timeout_is_read_from_integer_section_only() {
        let dir = std::env::temp_dir().join(format!("sg-timeout-sect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        std::fs::write(
            &p,
            "[SelGate]\nServerAddr0=127.0.0.1\nServerPort0=5500\nGatePort0=7100\n\
             ClientTimeOutTime=12000\n",
        )
        .unwrap();
        assert_eq!(load(&p).unwrap().client_timeout_ms, 60_000);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 缺任一必需键必须报错（M1④ 的"缺配置要响"）。
    #[test]
    fn missing_keys_are_fatal() {
        let dir = std::env::temp_dir().join(format!("lg-cfg-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        for body in [
            "[SelGate]\nServerAddr0=127.0.0.1\nServerPort0=5500\nGateAddr0=127.0.0.1\n", // 缺 GatePort0
            "[SelGate]\nServerAddr0=127.0.0.1\nServerPort0=abc\nGateAddr0=127.0.0.1\nGatePort0=7000\n", // 端口非法
            "[Other]\nServerAddr0=127.0.0.1\n", // 缺段
        ] {
            std::fs::write(&p, body).unwrap();
            assert!(load(&p).is_err(), "应在该配置上报错：{body:?}");
        }
        std::fs::write(&p, "").unwrap();
        assert!(load(&p).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 含中文的 GBK 配置必须按 GB2312 解码（oracle `ConfigFile.cs:263`）；严格 UTF-8 会读失败。
    #[test]
    fn parses_gbk_chinese_conf() {
        let dir = std::env::temp_dir().join(format!("sg-gbk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        let body = crate::gbk::encode(
            "[SelGate]\nTitle=热血传奇\n; 中文注释\nServerAddr0=127.0.0.1\nServerPort0=5500\n\
             GatePort0=7100\n",
        );
        assert!(
            std::str::from_utf8(&body).is_err(),
            "GBK 中文配置不应是合法 UTF-8"
        );
        std::fs::write(&p, &body).unwrap();
        let cfg = load(&p).unwrap();
        assert_eq!(cfg.srv_port, 5500);
        assert_eq!(cfg.gate_port, 7100);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// **E-6 BOM 矩阵**：`ConfigFile.Load` 口径（BOM 探测）⇒ GBK / UTF-8 BOM / UTF-16LE
    /// 三份 `config.conf` 都能读且端口一致。旧实现严格 UTF-8 / 裸 GBK 会红。
    #[test]
    fn bom_matrix_decodes_config_like_configfile() {
        let text = "[SelGate]\nTitle=热血传奇\n; 中文注释\nServerAddr0=127.0.0.1\n\
                    ServerPort0=5500\nGatePort0=7100\n";
        let gbk = crate::gbk::encode(text);
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(text.as_bytes());
        let mut utf16le = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            utf16le.extend_from_slice(&u.to_le_bytes());
        }
        let dir = std::env::temp_dir().join(format!("sg-bom-{}", std::process::id()));
        for (name, body) in [
            ("gbk", gbk),
            ("utf8-bom", utf8_bom),
            ("utf16le-bom", utf16le),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("config.conf");
            std::fs::write(&p, &body).unwrap();
            let cfg = load(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((cfg.srv_port, cfg.gate_port), (5500, 7100), "{name}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// **E-6 真牙（cp936 精确字符集）**：`0xFF → U+F8F5`、`A8 BF → U+E7C8`。
    /// 旧实现 `encoding_rs::GBK.decode`（`crate::gbk::decode` 的旧体）分别给
    /// `U+FFFD` / `U+01F9` ⇒ 回退必红。BOM 矩阵用例**不**具备这个牙（encoding_rs 自带 BOM 嗅探）。
    #[test]
    fn cp936_divergent_bytes_decode_like_dotnet() {
        let dir = std::env::temp_dir().join(format!("sg-cp936-div-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        let mut body = b"[SelGate]\nServerAddr0=".to_vec();
        body.extend_from_slice(&[0xFF, 0xA8, 0xBF]);
        body.extend_from_slice(b"\nServerPort0=5500\nGatePort0=7100\n");
        std::fs::write(&p, &body).unwrap();
        let cfg = load(&p).unwrap();
        assert_eq!(
            cfg.srv_addr, "\u{F8F5}\u{E7C8}",
            "cp936：0xFF=U+F8F5、A8 BF=U+E7C8（WHATWG 给 U+FFFD / U+01F9）"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 判据（卡 `openmir2-selchr-observability`）：`[SelGate] SelchrSummaryEvery` 可选键——
    /// 缺省 100；合法值按字面；0 / 非数字 ⇒ 100；超大值夹到 1_000_000。
    /// 牙：删解析（恒 100）⇒ 7 / 2000000 两例红；删上限夹取 ⇒ 2000000 例红。
    #[test]
    fn selchr_summary_every_defaults_and_clamps() {
        let dir = std::env::temp_dir().join(format!("sg-selchr-every-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        let base = "ServerAddr0=127.0.0.1
ServerPort0=5500
GatePort0=7100
";
        for (key_line, want) in [
            ("", 100_u64), // 缺键 ⇒ 缺省
            (
                "SelchrSummaryEvery=7
",
                7,
            ), // 合法值
            (
                "SelchrSummaryEvery=0
",
                100,
            ), // 0 ⇒ 缺省（防 % 0）
            (
                "SelchrSummaryEvery=abc
",
                100,
            ), // 非数字 ⇒ 缺省
            (
                "SelchrSummaryEvery=2000000
",
                1_000_000,
            ), // 超大 ⇒ 夹取
        ] {
            std::fs::write(
                &p,
                format!(
                    "[SelGate]
{base}{key_line}"
                ),
            )
            .unwrap();
            assert_eq!(
                load(&p).unwrap().selchr_summary_every,
                want,
                "{key_line:?} 必须得到 {want}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
