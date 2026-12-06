//! **行会战宣战意图臂单开关**（卡 `openmir2-guild-war-intent`，T-334；设计件 `e925b0afc`
//! §4.2 B1–B3 / §5.2 S4）：`MIR2_GUILD_WAR_INTENT=intent` ⇒ 意图臂（修 N2 反置 + 读档
//! `WarTime` + N6 先判掌门再扣钱 + type=1 NPC 派发可达）；未设 / 空串 / 其它值（含
//! `Intent` 大写）⇒ **字面臂**（T-39/T-54/T-140 的字面复刻，默认，逐字节不变）。
//!
//! 与 [`crate::guild_intent`] / [`crate::oracle_defects`] 同族：启动期读一次
//! （[`install_from_env`]），消费面只读 [`current`]；**开关解析只在本模块**。

use std::sync::OnceLock;

/// 「行会战宣战意图臂」开关的两臂。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GuildWarIntent {
    /// 字面臂（默认）：N2 反置 / 读档 `WarTime=0` / N6 先扣钱 / type=1 零帧全照搬。
    #[default]
    Literal,
    /// 意图臂：按原意修 A06 的玩法面（B1–B3 + type=1 派发）。
    Intent,
}

impl GuildWarIntent {
    /// 部署开关的环境变量名。
    pub const ENV_KEY: &'static str = "MIR2_GUILD_WAR_INTENT";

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

static INSTALLED: OnceLock<GuildWarIntent> = OnceLock::new();

/// 启动时从进程环境读取并安装（进程内只认第一次）。
///
/// 与 `oracle_defects::install_from_env` 同法：用 `var_os`，**非 UTF-8 的值必须判错**，
/// 不能与「未设」混同（fail-closed）。
///
/// # Errors
/// 值含非 UTF-8 字节，或已被安装过。
pub fn install_from_env() -> Result<GuildWarIntent, String> {
    let mode = match std::env::var_os(GuildWarIntent::ENV_KEY) {
        None => GuildWarIntent::Literal,
        Some(os) => match os.to_str() {
            Some(s) => GuildWarIntent::from_env_value(Some(s)),
            None => {
                return Err(format!(
                    "{} 含非 UTF-8 字节（拒绝静默当未设）",
                    GuildWarIntent::ENV_KEY
                ))
            }
        },
    };
    INSTALLED
        .set(mode)
        .map_err(|_| format!("{} 只能安装一次", GuildWarIntent::ENV_KEY))?;
    Ok(mode)
}

/// 当前进程的臂。未安装 ⇒ [`GuildWarIntent::Literal`]（生产默认；测试可直接构造枚举）。
#[must_use]
pub fn current() -> GuildWarIntent {
    INSTALLED.get().copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_env_value_exact_intent_only() {
        assert_eq!(
            GuildWarIntent::from_env_value(Some("intent")),
            GuildWarIntent::Intent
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
                GuildWarIntent::from_env_value(v),
                GuildWarIntent::Literal,
                "{v:?} 必须回落字面臂"
            );
        }
    }

    #[test]
    fn env_key_spelling_is_uppercase() {
        assert_eq!(GuildWarIntent::ENV_KEY, "MIR2_GUILD_WAR_INTENT");
    }

    #[test]
    fn as_str_round_trips_env_spelling() {
        assert_eq!(GuildWarIntent::Intent.as_str(), "intent");
        assert_eq!(GuildWarIntent::Literal.as_str(), "literal");
        assert_eq!(
            GuildWarIntent::from_env_value(Some(GuildWarIntent::Intent.as_str())),
            GuildWarIntent::Intent
        );
    }

    #[test]
    fn default_arm_is_literal() {
        assert_eq!(GuildWarIntent::default(), GuildWarIntent::Literal);
        assert!(!GuildWarIntent::default().is_intent());
        assert!(GuildWarIntent::Intent.is_intent());
    }
}
