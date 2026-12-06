//! **行会意图臂单开关**（卡 `openmir2-guild-ally-intent`，T-332；设计件 `e925b0afc` D6=A）：
//! `MIR2_GUILD_INTENT=intent` ⇒ 意图臂（联盟同意开关可开、宣战意图链等）；未设 / 空串 /
//! 其它值（含 `Intent` 大写）⇒ **字面臂**（与 oracle 字面逐字节一致，默认）。
//!
//! 口径与 [`crate::oracle_defects`] 同族：启动期读一次（[`install_from_env`]），消费面只读
//! [`current`] 的参数化结果；**开关解析只在本模块**，各业务模块不各自读环境变量。
//!
//! `tier=R` 的意图臂行为面（768/770、104/42、重启）另由窗口判据覆盖；本开关只决定
//! 「走 oracle 字面」还是「走意图链」，两侧各自的判据都在卡面。

use std::sync::OnceLock;

/// 「行会意图臂」开关的两臂。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GuildIntent {
    /// 字面臂（默认）：与 oracle 逐字节一致。
    #[default]
    Literal,
    /// 意图臂：按原意修 A05/A06/A07 的玩法面。
    Intent,
}

impl GuildIntent {
    /// 部署开关的环境变量名。
    pub const ENV_KEY: &'static str = "MIR2_GUILD_INTENT";

    /// 环境变量取值 ⇒ 模式（纯函数）：**恰等于** `intent` ⇒ 意图臂；其余 ⇒ 字面臂。
    #[must_use]
    pub fn from_env_value(value: Option<&str>) -> Self {
        if value == Some("intent") {
            Self::Intent
        } else {
            Self::Literal
        }
    }

    /// 日志/文档用标签（与开关取值同名）。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Literal => "literal",
            Self::Intent => "intent",
        }
    }

    /// 是否意图臂（业务分支点的唯一读法）。
    #[must_use]
    pub fn is_intent(self) -> bool {
        matches!(self, Self::Intent)
    }
}

static INSTALLED: OnceLock<GuildIntent> = OnceLock::new();

/// 启动时从进程环境读取并安装（进程内只认第一次）。
///
/// 与 `oracle_defects::install_from_env` 同法：用 `var_os`，**非 UTF-8 的值必须判错**，
/// 不能与「未设」混同（fail-closed：以为开了意图臂、其实跑了字面臂）。
///
/// # Errors
/// 值含非 UTF-8 字节，或已被安装过。
pub fn install_from_env() -> Result<GuildIntent, String> {
    let mode = match std::env::var_os(GuildIntent::ENV_KEY) {
        None => GuildIntent::Literal,
        Some(os) => match os.to_str() {
            Some(s) => GuildIntent::from_env_value(Some(s)),
            None => {
                return Err(format!(
                    "{} 含非 UTF-8 字节（拒绝静默当未设）",
                    GuildIntent::ENV_KEY
                ))
            }
        },
    };
    INSTALLED
        .set(mode)
        .map_err(|_| format!("{} 只能安装一次", GuildIntent::ENV_KEY))?;
    Ok(mode)
}

/// 当前进程的臂。未安装 ⇒ [`GuildIntent::Literal`]（生产默认；测试可直接构造枚举）。
#[must_use]
pub fn current() -> GuildIntent {
    INSTALLED.get().copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_env_value_exact_intent_only() {
        assert_eq!(
            GuildIntent::from_env_value(Some("intent")),
            GuildIntent::Intent
        );
        for v in [
            None,
            Some(""),
            Some("Intent"),
            Some("INTENT"),
            Some("intent "),
            Some("literal"),
            Some("1"),
            Some("true"),
        ] {
            assert_eq!(
                GuildIntent::from_env_value(v),
                GuildIntent::Literal,
                "{v:?} 必须回落字面臂"
            );
        }
    }

    #[test]
    fn env_key_spelling_is_uppercase() {
        assert_eq!(GuildIntent::ENV_KEY, "MIR2_GUILD_INTENT");
    }

    #[test]
    fn as_str_round_trips_env_spelling() {
        assert_eq!(GuildIntent::Intent.as_str(), "intent");
        assert_eq!(GuildIntent::Literal.as_str(), "literal");
        assert_eq!(
            GuildIntent::from_env_value(Some(GuildIntent::Intent.as_str())),
            GuildIntent::Intent
        );
    }

    #[test]
    fn default_arm_is_literal() {
        assert_eq!(GuildIntent::default(), GuildIntent::Literal);
        assert!(!GuildIntent::default().is_intent());
        assert!(GuildIntent::Intent.is_intent());
    }
}
