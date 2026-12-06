//! **原版缺陷修复单开关**（卡 `openmir2-oracle-defect-gm-script`，白名单 T-317/T-318）：
//! `MIR2_ORACLE_DEFECTS=literal` ⇒ oracle 字面臂；未设 ⇒ 修复臂（默认）。
//!
//! 背景：Owner 2026-12-05 裁定（总监 opc-fb 转达）修两处 oracle 自身缺陷——
//! **A12** GM 权限登录回填（oracle `PlayObject.cs:1188-1195` 的 `GetHumPermission` 调用被注释）
//! 与 **A20** 脚本 `DELAYCALL` 注册（oracle 只把 `DelayGoto` 注册给 `ActionOfDelayCall`，
//! `ExecutionCode.cs:732/737` + `ExecutionProcessingSys.cs:124`）。修复后 Rust 与 oracle
//! **字面不同**，按白名单 T-317/T-318 反向登记；对拍若需要 oracle 字面行为，设本开关。
//!
//! 取值口径（照 `MIR2_NAME_TEMPLATE_FORMAT` 的既有先例，`bins/game-svr/src/strings.rs`）：
//! **恰等于** `literal` ⇒ [`OracleDefects::Literal`]；未设 / 空串 / 其它值（含 `Literal`
//! 大写）⇒ [`OracleDefects::Fixed`]（修复臂，默认）。生产启动路径读一次
//! （[`install_from_env`]，与 `MIR2_TEST_PERMISSION` 同形），消费面是纯函数（模式随参数
//! 传入），测试直接构造枚举、不依赖进程环境。

use std::sync::OnceLock;

/// 「原版缺陷修复」开关的两臂。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OracleDefects {
    /// 修复臂（默认）：Rust 修掉 oracle 缺陷。
    #[default]
    Fixed,
    /// 字面臂：与 oracle 字面行为一致（对拍/回归用）。
    Literal,
}

impl OracleDefects {
    /// 部署开关的环境变量名。
    pub const ENV_KEY: &'static str = "MIR2_ORACLE_DEFECTS";

    /// 环境变量取值 ⇒ 模式（纯函数）：**恰等于** `literal` ⇒ 字面臂；其余 ⇒ 修复臂。
    #[must_use]
    pub fn from_env_value(value: Option<&str>) -> Self {
        if value == Some("literal") {
            Self::Literal
        } else {
            Self::Fixed
        }
    }

    /// 日志/文档用标签（与开关取值同名）。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Literal => "literal",
        }
    }
}

static INSTALLED: OnceLock<OracleDefects> = OnceLock::new();

/// 启动时从进程环境读取并安装（`run_inner` 的唯一入口；进程内只认第一次）。
///
/// 用 `var_os` 而不是 `var(...).ok()`：**非 UTF-8 的值必须判错**，不能与「未设」混同——
/// 那正是 fail-closed 要消灭的「以为设了字面臂、其实跑了修复臂」。同族 `MIR2_TEST_PERMISSION`
/// / `MIR2_RNG_SEED` / `MIR2_CLOCK_MS` 都是这个口径。
///
/// # Errors
/// 值含非 UTF-8 字节，或已被安装过。
pub fn install_from_env() -> Result<OracleDefects, String> {
    let mode = match std::env::var_os(OracleDefects::ENV_KEY) {
        None => OracleDefects::Fixed,
        Some(os) => match os.to_str() {
            Some(s) => OracleDefects::from_env_value(Some(s)),
            None => {
                return Err(format!(
                    "{} 含非 UTF-8 字节（拒绝静默当未设）",
                    OracleDefects::ENV_KEY
                ))
            }
        },
    };
    INSTALLED
        .set(mode)
        .map_err(|_| format!("{} 只能安装一次", OracleDefects::ENV_KEY))?;
    Ok(mode)
}

/// 当前进程的臂。未安装 ⇒ [`OracleDefects::Fixed`]（生产默认；测试进程可直接构造枚举）。
#[must_use]
pub fn current() -> OracleDefects {
    INSTALLED.get().copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_env_value_exact_literal_only() {
        assert_eq!(
            OracleDefects::from_env_value(Some("literal")),
            OracleDefects::Literal
        );
        for v in [
            None,
            Some(""),
            Some("Literal"),
            Some("LITERAL"),
            Some("literal "),
            Some("fixed"),
            Some("0"),
            Some("true"),
        ] {
            assert_eq!(
                OracleDefects::from_env_value(v),
                OracleDefects::Fixed,
                "{v:?} 必须回落修复臂"
            );
        }
    }

    #[test]
    fn as_str_round_trips_env_spelling() {
        assert_eq!(OracleDefects::Literal.as_str(), "literal");
        assert_eq!(OracleDefects::Fixed.as_str(), "fixed");
        assert_eq!(
            OracleDefects::from_env_value(Some(OracleDefects::Literal.as_str())),
            OracleDefects::Literal
        );
    }

    #[test]
    fn default_arm_is_fixed() {
        assert_eq!(OracleDefects::default(), OracleDefects::Fixed);
    }
}
