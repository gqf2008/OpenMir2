//! GameGate 的遗留 INI 配置读取（`config.conf`），键名与现网 `E:\MirServer\RunGate\config.conf` 一致，
//! **缺失即报错**（照 M1 验收④的"失败要响"口径）。
//!
//! **编码按 oracle 走 GB2312**：C# `src/OpenMir2/Common/ConfigFile.cs:263` 是
//! `new StreamReader(File.Open(...), Encoding.GetEncoding("GB2312"))`（写也用 GB2312）。
//! 现网 `E:\MirServer\RunGate\config.conf` 含中文（`[Strings]`/`[MagicInterval]`），
//! **不是合法 UTF-8**，旧实现用 `std::fs::read_to_string`（严格 UTF-8）会直接失败
//! （M3-Rust 首验 7200 起不来）；`from_utf8_lossy` 同样不是 oracle 语义。
//! 这里走 `mir2_script::cp936::decode_config_text`（`ConfigFile.Load` 的 `StreamReader(..., GB2312)`
//! 口径：带 BOM 探测；无 BOM 按 cp936——见 E-6）。
//!
//! 现网样件（前 13 行）：
//! ```ini
//! [GameGate]
//! Count=3
//! ServerAddr1=127.0.0.1
//! ServerPort1=5000
//! GatePort1=7200
//! ... ServerAddr2/ServerPort2/GatePort2=7201、ServerAddr3/ServerPort3/GatePort3=7202 同形
//! GateAddress1=127.0.0.1
//! ```
//! 注意两点（照现网事实，不照直觉）：
//! 1. 监听地址键是 **`GateAddressN`**（不是 `GateAddrN`），且现网**只写了 `GateAddress1`**
//!    ⇒ 其余下标回退到 `GateAddress1`，再回退到 `0.0.0.0`；
//! 2. `Count` 决定有几组 (ServerAddrN/ServerPortN/GatePortN)，与 `ClientThread.SessionArray` 无关。

use std::path::{Path, PathBuf};

/// `[Integer] NomClientPacketSize` 的缺省值（照 C# `ConfigManager.cs:99` 的 `ReadWriteInt` 带默认口径）。
pub const DEFAULT_NOM_CLIENT_PACKET_SIZE: usize = 400;

use anyhow::{bail, Context, Result};

use crate::rules::{PunishMethod, SpeedRules, MAGIC_NAMES};

/// 一组"网关→GameSvr 连接 + 对客户端监听"的端点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// 下游 GameSvr 地址（`ServerAddrN`）。
    pub srv_addr: String,
    /// 下游 GameSvr 端口（`ServerPortN`，现网 5000）。
    pub srv_port: u16,
    /// 对外监听地址（`GateAddressN`，缺省回退 `GateAddress1`，再回退 `0.0.0.0`）。
    pub gate_addr: String,
    /// 对外监听端口（`GatePortN`，现网 7200/7201/7202）。
    pub gate_port: u16,
}

/// 网关配置：`Count` 组端点。
#[derive(Debug, Clone)]
pub struct GateConfig {
    pub endpoints: Vec<Endpoint>,
    /// `[Switch] ChatInterval`（C# `Config.IsChatInterval`；现网 `=1` ⇒ 开）。缺省按现网/默认 `true`。
    pub chat_interval_enabled: bool,
    /// `[Integer] ChatInterval`（C# `Config.ChatInterval`；现网 `=800`）。缺省 800。
    pub chat_interval_ms: i64,
    /// `[Integer] NomClientPacketSize`（C# `src/GameGate/Conf/ConfigManager.cs:99` 的 `ReadWriteInteger(..., 默认)`；
    /// 现网 `=400`）：登录后超过它的帧按 `ClientSession.cs:196-199` **只丢帧、不关会话**。
    /// 缺省 400 —— 照 oracle 的"读配置带默认"口径，**不**硬编码。
    pub nom_client_packet_size: usize,
    /// `[Integer] MaxItemSpeed`（`HUtil32._MIN(MaxItemSpeed, ItemSpeed)` 的上限，
    /// `ClientSession.cs:971`）。
    ///
    /// 2026-12-20 续卡已接下行 `SM_CHARSTATUSCHANGED`（`apply_server_command` 用本值夹取
    /// `ItemSpeed`）。缺省 6（`GateConfig.cs:292`）。
    pub max_item_speed: i64,
    /// move/attack/spell 三条速度规则的完整配置（键名与缺省见 `rules::SpeedRules`）。
    pub speed: SpeedRules,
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
/// 文件不存在、缺 `[GameGate]` 段、`Count` 非法/为 0、缺任一 `ServerAddrN`/`ServerPortN`/`GatePortN`、
/// 端口非法 —— 都返回错误（调用方据此非零退出）。
pub fn load(path: &Path) -> Result<GateConfig> {
    // 照 oracle 先读**原始字节**再按 **GB2312** 解码（`ConfigFile.cs:263` 的 StreamReader 口径）。
    // 严格 UTF-8 会在现网配置上失败；lossy UTF-8 会把 GBK 中文吃成替换符，都不是 oracle 语义。
    let bytes = std::fs::read(path).with_context(|| {
        format!(
            "读取配置文件失败：{}（M1④：缺配置必须明确报错退出）",
            path.display()
        )
    })?;
    let text = mir2_script::cp936::decode_config_text(&bytes);
    let section = parse_section(&text, "GameGate");
    let get = |key: &str| -> Option<String> {
        section
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
    };
    let count: usize = get("Count").map_or(1, |v| v.parse::<usize>().unwrap_or(0));
    if count == 0 {
        bail!("配置 Count 非法（必须 ≥ 1）");
    }
    let gate_addr_default = get("GateAddress1").unwrap_or_else(|| "0.0.0.0".to_string());
    let mut endpoints = Vec::with_capacity(count);
    for n in 1..=count {
        let srv_addr = get(&format!("ServerAddr{n}"))
            .with_context(|| format!("配置缺少 [GameGate] ServerAddr{n}（M1④）"))?;
        let port = |key: String| -> Result<u16> {
            let raw = get(&key).with_context(|| format!("配置缺少 [GameGate] {key}（M1④）"))?;
            let p = raw
                .parse::<u16>()
                .map_err(|_| anyhow::anyhow!("配置 {key} 端口非法：{raw:?}"))?;
            if p == 0 {
                bail!("配置 {key} 端口为 0 非法");
            }
            Ok(p)
        };
        endpoints.push(Endpoint {
            srv_addr,
            srv_port: port(format!("ServerPort{n}"))?,
            gate_addr: get(&format!("GateAddress{n}")).unwrap_or_else(|| gate_addr_default.clone()),
            gate_port: port(format!("GatePort{n}"))?,
        });
    }
    // `[Switch]` / `[Integer]`：键名照 `ConfigManager.cs:140` 与 `:118` 的读法（同一把键名出现在两个段里）。
    let switch = parse_section(&text, "Switch");
    let integer = parse_section(&text, "Integer");
    let get_in = |sec: &[(String, String)], key: &str| -> Option<String> {
        sec.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
    };
    let chat_interval_enabled = get_in(&switch, "ChatInterval").is_none_or(|v| v != "0");
    let chat_interval_ms = get_in(&integer, "ChatInterval")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(800);
    // oracle 是 `ReadWriteInt("Integer","NomClientPacketSize", config.NomClientPacketSize)` ⇒ 缺键取默认
    let nom_client_packet_size = get_in(&integer, "NomClientPacketSize")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(DEFAULT_NOM_CLIENT_PACKET_SIZE);
    // 速度/间隔规则（`ClientSession.cs:221-388`）：键名照 `ConfigManager.cs:85-153`。
    let method = parse_section(&text, "Method");
    let float = parse_section(&text, "Float");
    let magic = parse_section(&text, "MagicInterval");
    let speed = build_speed_rules(&switch, &integer, &method, &float, &magic)?;
    let max_item_speed = oracle_int(&integer, "MaxItemSpeed", 6);
    Ok(GateConfig {
        endpoints,
        chat_interval_enabled,
        chat_interval_ms,
        nom_client_packet_size,
        max_item_speed,
        speed,
    })
}

/// `ReadWriteInteger` 的等价读法（`ConfigFile.cs:170-186`）：
/// 缺键/空值/`int.TryParse` 失败 ⇒ 默认值（**不报错**）。
fn oracle_int(pairs: &[(String, String)], key: &str, default: i64) -> i64 {
    match pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        Some((_, v)) if !v.is_empty() => v.parse::<i32>().map_or(default, i64::from),
        _ => default,
    }
}

/// `ReadWriteBool` 的等价读法（`ConfigFile.cs:188-203`）：`是/YES/1/TRUE`（大小写不敏感）为真。
///
/// 注意 `[Switch] ChatInterval` 的旧读法（`v != "0"`）**保持不变**；这里只给新键用。
fn oracle_bool(pairs: &[(String, String)], key: &str, default: bool) -> bool {
    match pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        Some((_, v)) if !v.is_empty() => {
            let upper = v.to_uppercase();
            upper == "是" || upper == "YES" || upper == "1" || upper == "TRUE"
        }
        _ => default,
    }
}

/// `ReadWriteFloat` 的等价读法（`ConfigFile.cs:140-153`）。
///
/// oracle 的 `ReadFloat` 是 `double.Parse(str)`，**没有** try/catch ⇒ 非法值在启动时抛
/// `FormatException`；这里同样返回错误（调用方非零退出），**不**静默回落默认。
/// 空值走默认（`string.IsNullOrEmpty(str) ⇒ defValue`），缺键走 `ReadWriteFloat` 的
/// 「写默认并返回默认」。
///
/// # Errors
/// `[Float]` 段里该键存在且非空，但不是合法浮点数。
fn oracle_float(pairs: &[(String, String)], key: &str, default: f64) -> Result<f64> {
    match pairs.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        Some((_, v)) => {
            if v.is_empty() {
                return Ok(default);
            }
            v.parse::<f64>().map_err(|_| {
                anyhow::anyhow!(
                    "配置 [Float] {key} 非法：{v:?}（oracle 的 double.Parse 会抛 FormatException）"
                )
            })
        }
        None => Ok(default),
    }
}

/// 把 `[Switch]`/`[Integer]`/`[Method]`/`[Float]`/`[MagicInterval]` 组装成 `SpeedRules`。
///
/// 缺省值全部取 `GateConfig()` 构造函数；`[MagicInterval]` 照 `ConfigManager.cs:156-163`
/// **按 `TableDef.MaigicNameList` 的名字逐项覆盖**（重名取文件里第一次出现，同 `ConfigFile.Load`
/// 的 `if (!curSec.ContainsKey(...))`）。
fn build_speed_rules(
    switch: &[(String, String)],
    integer: &[(String, String)],
    method: &[(String, String)],
    float: &[(String, String)],
    magic: &[(String, String)],
) -> Result<SpeedRules> {
    let mut s = SpeedRules::oracle_defaults();
    s.move_interval_enabled = oracle_bool(switch, "MoveInterval", s.move_interval_enabled);
    s.attack_interval_enabled = oracle_bool(switch, "AttackInterval", s.attack_interval_enabled);
    s.spell_interval_enabled = oracle_bool(switch, "SpellInterval", s.spell_interval_enabled);
    s.turn_interval_enabled = oracle_bool(switch, "TurnInterval", s.turn_interval_enabled);
    s.item_speed_compensate = oracle_bool(switch, "ItemSpeedCompensate", s.item_speed_compensate);
    s.move_interval = oracle_int(integer, "MoveInterval", s.move_interval);
    s.attack_interval = oracle_int(integer, "AttackInterval", s.attack_interval);
    s.punish_move_interval = oracle_int(integer, "PunishMoveInterval", s.punish_move_interval);
    s.punish_attack_interval =
        oracle_int(integer, "PunishAttackInterval", s.punish_attack_interval);
    s.punish_spell_interval = oracle_int(integer, "PunishSpellInterval", s.punish_spell_interval);
    s.punish_base_interval = oracle_int(integer, "PunishBaseInterval", s.punish_base_interval);
    s.move_next_spell_compensate = oracle_int(
        integer,
        "MoveNextSpellCompensate",
        s.move_next_spell_compensate,
    );
    s.move_next_attack_compensate = oracle_int(
        integer,
        "MoveNextAttackCompensate",
        s.move_next_attack_compensate,
    );
    s.attack_next_move_compensate = oracle_int(
        integer,
        "AttackNextMoveCompensate",
        s.attack_next_move_compensate,
    );
    s.attack_next_spell_compensate = oracle_int(
        integer,
        "AttackNextSpellCompensate",
        s.attack_next_spell_compensate,
    );
    s.spell_next_move_compensate = oracle_int(
        integer,
        "SpellNextMoveCompensate",
        s.spell_next_move_compensate,
    );
    s.spell_next_attack_compensate = oracle_int(
        integer,
        "SpellNextAttackCompensate",
        s.spell_next_attack_compensate,
    );
    s.turn_interval = oracle_int(integer, "TurnInterval", s.turn_interval);
    s.max_item_speed_rate = oracle_int(integer, "MaxItemSpeedRate", s.max_item_speed_rate);
    s.punish_interval_rate = oracle_float(float, "PunishIntervalRate", s.punish_interval_rate)?;
    // `(PunishMethod)ReadWriteInteger("Method", "OverSpeedPunishMethod", (int)DelaySend)`
    let raw_method = oracle_int(method, "OverSpeedPunishMethod", 3);
    s.punish_method = PunishMethod::from_raw(raw_method);

    let mut seen: Vec<&str> = Vec::new();
    for (k, v) in magic {
        if k.is_empty() || seen.contains(&k.as_str()) {
            continue;
        }
        let Some(idx) = MAGIC_NAMES.iter().position(|n| *n == k.as_str()) else {
            continue;
        };
        if idx == 0 {
            continue; // TableDef 里空名字的 Tag 不读配置
        }
        seen.push(k.as_str());
        if let Ok(n) = v.parse::<i32>() {
            s.magic_delay_time_list[idx] = i64::from(n);
        }
    }
    Ok(s)
}

/// 取 `[section]` 下的键值对（大小写不敏感；`;`/`#` 起头为注释；去掉行尾注释）。
///
/// 与 `bins/login-gate/src/config.rs` 的同名函数同形（同一份 INI 方言）。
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
        let v = v.split(';').next().unwrap_or("").trim();
        out.push((k.trim().to_string(), v.to_string()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_conf(body: &str) -> PathBuf {
        // 每次调用取独立序号：多个用例并行跑同一 test binary 时不共享目录（C19 夹具键加固；
        // 旧键用 `body.len()` 代身份，等长的两份 body 会撞同一目录）。
        static DIR_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = DIR_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("gg-cfg-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        std::fs::write(&p, body).unwrap();
        p
    }

    /// 现网样件（前 13 行）必须解析出 3 组端点，且 2/3 的监听地址回退到 GateAddress1。
    #[test]
    fn parses_deployed_gamegate_conf() {
        let p = write_conf(
            "[GameGate]\nCount=3\nServerAddr1=127.0.0.1\nServerPort1=5000\nGatePort1=7200\n\
             ServerAddr2=127.0.0.1\nServerPort2=5000\nGatePort2=7201\n\
             ServerAddr3=127.0.0.1\nServerPort3=5000\nGatePort3=7202\nGateAddress1=127.0.0.1\n",
        );
        let cfg = load(&p).unwrap();
        assert_eq!(cfg.endpoints.len(), 3);
        assert_eq!(cfg.endpoints[0].gate_port, 7200);
        assert_eq!(cfg.endpoints[1].gate_port, 7201);
        assert_eq!(cfg.endpoints[2].gate_port, 7202);
        assert_eq!(cfg.endpoints[0].srv_port, 5000);
        for e in &cfg.endpoints {
            assert_eq!(e.gate_addr, "127.0.0.1", "2/3 应回退到 GateAddress1");
        }
    }

    /// 缺键/Count 非法必须报错（"失败要响"）。
    #[test]
    fn missing_or_bad_keys_are_fatal() {
        for body in [
            "[GameGate]\nCount=1\nServerAddr1=127.0.0.1\nServerPort1=5000\n", // 缺 GatePort1
            "[GameGate]\nCount=1\nServerAddr1=127.0.0.1\nServerPort1=abc\nGatePort1=7200\n", // 端口非法
            "[GameGate]\nCount=0\n", // Count 非法
            "[Other]\nCount=1\n",    // 缺段
        ] {
            let p = write_conf(body);
            assert!(load(&p).is_err(), "应在该配置上报错：{body:?}");
        }
    }

    /// `NomClientPacketSize` 照 oracle 的"读配置带默认"口径（`ConfigManager.cs:99` 的 ReadWriteInt）：
    /// 给了就用配置值，缺了取默认 400 —— **不许硬编码**（reviewer-3 在 f46f8b45 的 Minor #2）。
    #[test]
    fn nom_client_packet_size_comes_from_config_with_default() {
        let with_key =
            "[GameGate]\nCount=1\nServerAddr1=127.0.0.1\nServerPort1=5000\nGatePort1=7200\n\
                        [Integer]\nNomClientPacketSize=512\n";
        assert_eq!(
            load(&write_conf(with_key)).unwrap().nom_client_packet_size,
            512
        );
        let without =
            "[GameGate]\nCount=1\nServerAddr1=127.0.0.1\nServerPort1=5000\nGatePort1=7201\n";
        assert_eq!(
            load(&write_conf(without)).unwrap().nom_client_packet_size,
            DEFAULT_NOM_CLIENT_PACKET_SIZE,
            "缺键取默认（oracle 的 ReadWriteInt 带默认），不是报错也不是 0"
        );
    }

    /// **GBK 夹具回归**：现网 `E:\MirServer\RunGate\config.conf` 的逐字节副本
    /// （`tests/fixtures/rungate-config.conf`，含 `[Strings]`/`[MagicInterval]` 中文 ⇒ **非 UTF-8**）。
    /// oracle（`ConfigFile.cs:263` 的 GB2312 StreamReader）能读；旧实现 `read_to_string` 在此红。
    #[test]
    fn parses_deployed_gbk_conf_fixture() {
        const DEPLOYED: &[u8] = include_bytes!("../tests/fixtures/rungate-config.conf");
        let deployed = DEPLOYED.to_vec();
        assert!(
            std::str::from_utf8(&deployed).is_err(),
            "夹具必须含非 UTF-8 字节（否则红检无意义）"
        );
        let dir = std::env::temp_dir().join(format!("gg-gbk-fixture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        std::fs::write(&p, &deployed).unwrap();
        let cfg = load(&p).unwrap();
        // 逐项对齐 C# `ConfigManager.LoadConfig` 在现网 config.conf 上的取值。
        let ep = |gate_port: u16| Endpoint {
            srv_addr: "127.0.0.1".into(),
            srv_port: 5000,
            gate_addr: "127.0.0.1".into(),
            gate_port,
        };
        assert_eq!(cfg.endpoints, vec![ep(7200), ep(7201), ep(7202)]);
        assert!(cfg.chat_interval_enabled, "[Switch] ChatInterval=1");
        assert_eq!(cfg.chat_interval_ms, 800, "[Integer] ChatInterval=800");
        assert_eq!(
            cfg.nom_client_packet_size, 400,
            "[Integer] NomClientPacketSize=400"
        );
        // 速度/间隔规则（现网全开、DelaySend）：
        assert!(cfg.speed.move_interval_enabled, "[Switch] MoveInterval=1");
        assert!(
            cfg.speed.attack_interval_enabled,
            "[Switch] AttackInterval=1"
        );
        assert!(cfg.speed.spell_interval_enabled, "[Switch] SpellInterval=1");
        assert!(cfg.speed.turn_interval_enabled, "[Switch] TurnInterval=1");
        assert!(
            !cfg.speed.item_speed_compensate,
            "[Switch] ItemSpeedCompensate=0"
        );
        assert_eq!(cfg.speed.move_interval, 366, "[Integer] MoveInterval=366");
        assert_eq!(cfg.speed.turn_interval, 350, "[Integer] TurnInterval=350");
        assert_eq!(
            cfg.speed.attack_interval, 500,
            "[Integer] AttackInterval=500"
        );
        assert_eq!(cfg.speed.punish_move_interval, 150);
        assert_eq!(cfg.speed.punish_attack_interval, 150);
        assert_eq!(cfg.speed.punish_spell_interval, 150);
        assert_eq!(cfg.speed.punish_base_interval, 20);
        assert_eq!(cfg.speed.max_item_speed_rate, 60);
        assert!((cfg.speed.punish_interval_rate - 1.0).abs() < f64::EPSILON);
        assert_eq!(
            cfg.speed.punish_method,
            PunishMethod::DelaySend,
            "[Method]=3"
        );
        assert_eq!(cfg.max_item_speed, 6);
        // 现网 [MagicInterval] 的第二块（GBK 名）生效，且值与 TableDef 默认逐项相同。
        assert_eq!(
            cfg.speed.magic_delay_time_list,
            crate::rules::MAGIC_DELAY_TIME_LIST_DEF,
            "现网覆盖值 == 默认值（逐项）"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 中文注释/中文值必须走 GB2312 解码（oracle `ConfigFile.cs:263`）：用真 GBK 字节构造。
    #[test]
    fn decodes_gbk_comments_and_values() {
        let body = crate::gbk::encode(
            "[GameGate]\n; GBK 注释：这一行不是合法 UTF-8\nCount=1\n\
             ServerAddr1=127.0.0.1\nServerPort1=5000\nGatePort1=7200\nGateAddress1=0.0.0.0\n\
             [Integer]\n; 封包上限\nNomClientPacketSize=512\nChatInterval=800\n",
        );
        assert!(
            std::str::from_utf8(&body).is_err(),
            "GBK 中文注释字节不应是合法 UTF-8"
        );
        let dir = std::env::temp_dir().join(format!("gg-gbk-inline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        std::fs::write(&p, &body).unwrap();
        let cfg = load(&p).unwrap();
        assert_eq!(cfg.endpoints.len(), 1);
        assert_eq!(cfg.endpoints[0].gate_port, 7200);
        assert_eq!(cfg.nom_client_packet_size, 512);
        assert_eq!(cfg.chat_interval_ms, 800);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 速度键全缺时取 `GateConfig()` 构造函数的缺省值（`ReadWrite*` 的"带默认"口径）。
    #[test]
    fn speed_rules_fall_back_to_gate_config_defaults() {
        let dir = std::env::temp_dir().join(format!("gg-speed-defaults-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        std::fs::write(
            &p,
            "[GameGate]
Count=1
ServerAddr1=127.0.0.1
ServerPort1=5000
GatePort1=7200
",
        )
        .unwrap();
        let cfg = load(&p).unwrap();
        let expect = SpeedRules::oracle_defaults();
        assert!(cfg.speed.move_interval_enabled);
        assert!(cfg.speed.attack_interval_enabled);
        assert!(cfg.speed.spell_interval_enabled);
        assert_eq!(cfg.speed.move_interval, expect.move_interval);
        assert_eq!(cfg.speed.attack_interval, expect.attack_interval);
        assert_eq!(cfg.speed.punish_method, PunishMethod::DelaySend);
        assert_eq!(
            cfg.speed.magic_delay_time_list,
            expect.magic_delay_time_list
        );
        assert_eq!(cfg.max_item_speed, 6);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 速度键与 `[MagicInterval]` 覆盖：GBK 编码 → 名字能匹配 `TableDef.MaigicNameList`。
    /// 重名取第一次出现；非法值回落默认。
    #[test]
    fn parses_speed_keys_and_magic_overrides() {
        // `[MagicInterval]` 的名字必须是 GBK 字节（oracle 按 GB2312 StreamReader 读）。
        let body = crate::gbk::encode(
            "[GameGate]
Count=1
ServerAddr1=127.0.0.1
ServerPort1=5000
GatePort1=7200
             [Switch]
MoveInterval=0
AttackInterval=1
SpellInterval=TRUE
ItemSpeedCompensate=是
             [Integer]
MoveInterval=500
AttackInterval=700
PunishMoveInterval=11
             PunishAttackInterval=12
PunishSpellInterval=13
PunishBaseInterval=7
             MoveNextSpellCompensate=1
MoveNextAttackCompensate=2
AttackNextMoveCompensate=3
             AttackNextSpellCompensate=4
SpellNextMoveCompensate=5
SpellNextAttackCompensate=6
             MaxItemSpeedRate=50
MaxItemSpeed=9
             [Method]
OverSpeedPunishMethod=1
             [Float]
PunishIntervalRate=1.5
             [MagicInterval]
火球术=500
火球术=999
基本剑术=abc
治愈术=777
",
        );
        let dir = std::env::temp_dir().join(format!("gg-speed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        std::fs::write(&p, &body).unwrap();
        let cfg = load(&p).unwrap();
        assert!(!cfg.speed.move_interval_enabled, "MoveInterval=0");
        assert!(cfg.speed.attack_interval_enabled, "AttackInterval=1");
        assert!(cfg.speed.spell_interval_enabled, "SpellInterval=TRUE");
        assert!(cfg.speed.item_speed_compensate, "ItemSpeedCompensate=是");
        assert_eq!(cfg.speed.move_interval, 500);
        assert_eq!(cfg.speed.attack_interval, 700);
        assert_eq!(cfg.speed.punish_move_interval, 11);
        assert_eq!(cfg.speed.punish_attack_interval, 12);
        assert_eq!(cfg.speed.punish_spell_interval, 13);
        assert_eq!(cfg.speed.punish_base_interval, 7);
        assert_eq!(cfg.speed.move_next_spell_compensate, 1);
        assert_eq!(cfg.speed.attack_next_spell_compensate, 4);
        assert_eq!(cfg.speed.spell_next_attack_compensate, 6);
        assert_eq!(cfg.speed.max_item_speed_rate, 50);
        assert_eq!(cfg.max_item_speed, 9);
        assert_eq!(
            cfg.speed.punish_method,
            PunishMethod::DropPack,
            "[Method]=1"
        );
        assert!((cfg.speed.punish_interval_rate - 1.5).abs() < f64::EPSILON);
        assert_eq!(
            cfg.speed.magic_delay_time_list[1], 500,
            "火球术=500（首次）"
        );
        assert_eq!(cfg.speed.magic_delay_time_list[2], 777, "治愈术=777");
        assert_eq!(
            cfg.speed.magic_delay_time_list[3],
            crate::rules::MAGIC_DELAY_TIME_LIST_DEF[3],
            "非法整数 ⇒ 保留默认（int.TryParse 失败），不报错"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// F3：`[Float] PunishIntervalRate` 非法 ⇒ **启动报错**（oracle `double.Parse` 无 try/catch，
    /// 抛 `FormatException`）；不静默回落默认。
    #[test]
    fn invalid_float_is_fatal_like_oracle() {
        let p = write_conf(
            "[GameGate]
Count=1
ServerAddr1=127.0.0.1
ServerPort1=5000
GatePort1=7200
             [Float]
PunishIntervalRate=abc
",
        );
        let err = load(&p).unwrap_err();
        assert!(
            format!("{err:#}").contains("PunishIntervalRate"),
            "错误必须点名该键：{err:#}"
        );
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    /// **oracle 口径**：`config.conf` 里 UTF-8 写的中文键在 GB2312 流里是乱码 ⇒
    /// 匹配不上 `TableDef.MaigicNameList` ⇒ **覆盖不生效**（现网第一块正是如此）。
    #[test]
    fn utf8_magic_names_do_not_match_gb2312_reading() {
        let body = "[GameGate]
Count=1
ServerAddr1=127.0.0.1
ServerPort1=5000
GatePort1=7200
                    [MagicInterval]
火球术=500
";
        let p = write_conf(body); // write_conf 以 UTF-8 字节落盘
        let cfg = load(&p).unwrap();
        assert_eq!(
            cfg.speed.magic_delay_time_list[1],
            crate::rules::MAGIC_DELAY_TIME_LIST_DEF[1],
            "UTF-8 名字按 GB2312 读成乱码 ⇒ 不覆盖"
        );
        std::fs::remove_dir_all(p.parent().unwrap()).ok();
    }

    /// **E-6 BOM 矩阵**：`ConfigFile.Load` 口径（BOM 探测）⇒ GBK / UTF-8 BOM / UTF-16LE
    /// 三份 `config.conf` 都能读且端点/整数键一致。旧实现裸 GBK 解码会把 UTF-8 BOM
    /// 与 UTF-16 解成乱码 ⇒ 端点读不到 ⇒ 本用例红。
    #[test]
    fn bom_matrix_decodes_config_like_configfile() {
        let text = "[GameGate]\n; 中文注释\nCount=1\nServerAddr1=127.0.0.1\nServerPort1=5000\n\
                    GatePort1=7200\nGateAddress1=0.0.0.0\n\
                    [Integer]\nNomClientPacketSize=512\nChatInterval=800\n";
        let gbk = crate::gbk::encode(text);
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(text.as_bytes());
        let mut utf16le = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            utf16le.extend_from_slice(&u.to_le_bytes());
        }
        let dir = std::env::temp_dir().join(format!("gg-bom-{}", std::process::id()));
        for (name, body) in [
            ("gbk", gbk),
            ("utf8-bom", utf8_bom),
            ("utf16le-bom", utf16le),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
            let p = dir.join("config.conf");
            std::fs::write(&p, &body).unwrap();
            let cfg = load(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(cfg.endpoints.len(), 1, "{name}: 端点");
            assert_eq!(cfg.endpoints[0].gate_port, 7200, "{name}: GatePort1");
            assert_eq!(cfg.endpoints[0].srv_port, 5000, "{name}: ServerPort1");
            assert_eq!(
                cfg.nom_client_packet_size, 512,
                "{name}: NomClientPacketSize"
            );
            assert_eq!(cfg.chat_interval_ms, 800, "{name}: ChatInterval");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// **E-6 真牙（cp936 精确字符集）**：`0xFF → U+F8F5`、`A8 BF → U+E7C8`。
    /// 旧实现 `encoding_rs::GBK.decode`（`crate::gbk::decode` 的旧体）分别给
    /// `U+FFFD` / `U+01F9` ⇒ 回退必红。BOM 矩阵用例**不**具备这个牙（encoding_rs 自带 BOM 嗅探）。
    #[test]
    fn cp936_divergent_bytes_decode_like_dotnet() {
        let dir = std::env::temp_dir().join(format!("gg-cp936-div-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.conf");
        let mut body = b"[GameGate]\nCount=1\nServerAddr1=127.0.0.1\nServerPort1=5000\n\
                         GatePort1=7200\nGateAddress1="
            .to_vec();
        body.extend_from_slice(&[0xFF, 0xA8, 0xBF]);
        body.push(b'\n');
        std::fs::write(&p, &body).unwrap();
        let cfg = load(&p).unwrap();
        assert_eq!(
            cfg.endpoints[0].gate_addr, "\u{F8F5}\u{E7C8}",
            "cp936：0xFF=U+F8F5、A8 BF=U+E7C8（WHATWG 给 U+FFFD / U+01F9）"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
