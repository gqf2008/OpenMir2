//! **原版缺陷复刻开关** `MIR2_ORACLE_DEFECTS`（卡 `openmir2-oracle-defect-chat-abil`）。
//!
//! 本项目「行为等价优先于修 bug」：oracle 自身的缺陷默认按字面复刻并登记白名单。本开关把
//! **已裁定的两笔修复**（A03 喊话 `!` 零帧、A04 属性点加点无效）整体退回字面复刻，用于：
//!
//! - 字面臂回归（防止修复臂悄悄退化 / 或字面臂被误改）；
//! - 与 C# oracle 做逐字节对拍时的「字面模式」。
//!
//! 取值语义（进程启动读一次，消费面都是纯函数/配置字段，不在热路径读环境）：
//! - 未设 / 空串 / 其它值 ⇒ [`OracleDefects::Fixed`]（默认：两笔修复生效）；
//! - **恰等于** `literal`（大小写敏感、不 trim）⇒ [`OracleDefects::Literal`]（两笔都复刻字面缺陷）。
//!
//! 与 [`crate::strings::NameTemplateFormat`]（`MIR2_NAME_TEMPLATE_FORMAT`）同一套解析口径。

/// 已裁定修复的原版缺陷的复刻模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OracleDefects {
    /// 默认：修复生效。
    #[default]
    Fixed,
    /// `MIR2_ORACLE_DEFECTS=literal`：按 C# oracle 字面复刻（A03 零帧 / A04 加点不生效）。
    Literal,
}

impl OracleDefects {
    /// 部署开关的环境变量名。
    pub const ENV_KEY: &'static str = "MIR2_ORACLE_DEFECTS";

    /// 环境变量取值 ⇒ 模式（纯函数）：**恰等于** `literal` ⇒ [`Self::Literal`]；
    /// 未设 / 空串 / 其它值 ⇒ [`Self::Fixed`]（大小写敏感、不 trim，拼错的取值在启动日志可见）。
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

    /// 是否字面复刻模式。
    #[must_use]
    pub fn is_literal(self) -> bool {
        matches!(self, Self::Literal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 取值口径：只有恰等于 `literal` 才进字面臂；其余（含大小写变体、前后空白）都是修复臂。
    #[test]
    fn env_value_only_literal_is_literal() {
        assert_eq!(
            OracleDefects::from_env_value(Some("literal")),
            OracleDefects::Literal
        );
        for other in [
            None,
            Some(""),
            Some("Literal"),
            Some("LITERAL"),
            Some(" literal"),
            Some("literal "),
            Some("fixed"),
            Some("1"),
        ] {
            assert_eq!(
                OracleDefects::from_env_value(other),
                OracleDefects::Fixed,
                "value={other:?} 必须落修复臂"
            );
        }
    }

    #[test]
    fn labels_match_env_values() {
        assert_eq!(OracleDefects::Fixed.as_str(), "fixed");
        assert_eq!(OracleDefects::Literal.as_str(), "literal");
        assert!(!OracleDefects::Fixed.is_literal());
        assert!(OracleDefects::Literal.is_literal());
        assert_eq!(OracleDefects::default(), OracleDefects::Fixed);
    }
}
