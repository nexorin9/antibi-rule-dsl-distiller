//! DSL 编译 / 校验错误统一表示（T15）。
//!
//! 两层错误：
//! - [`DslParseError`]：peg parser 层错误（T14 起；保持原字段便于 T14 测试不回退）。
//! - [`DslError`]：四道校验（parse / type / time / evidence）的统一结构；
//!   当前 T15 已引入 `kind` 字段与 `DslErrorKind::UnknownEnumValue`；T16
//!   会扩展为 `ParseFailure` / `UnknownEnumValue` / `TimeOutOfRange` /
//!   `MissingEvidence` / `EmptyEvidenceValue` / `AmbiguousPredicate` 六档。
//!
//! **域语言错误纪律**：msg_zh 必须含「`第 N 行 ... 子句`」或「`字段 X ...`」
//! 字样之一，便于临床药师 / 信息科一眼定位。

use serde::{Deserialize, Serialize};

/// Parser 层错误（T14 起）。
///
/// 字段最小（line / col / msg_zh），peg 解析失败时返回；T16 会把它映射为
/// [`DslError`] 的 [`DslErrorKind::ParseFailure`] 变体。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DslParseError {
    pub line: u32,
    pub col: u32,
    pub msg_zh: String,
}

impl DslParseError {
    pub fn new(line: u32, col: u32, msg_zh: impl Into<String>) -> Self {
        Self {
            line,
            col,
            msg_zh: msg_zh.into(),
        }
    }
}

/// 错误种类（T15 引入 `UnknownEnumValue`；T16 扩展 5 档）。
///
/// 顺序按「错误触发阶段」排列：parser → type → time → evidence；保持
/// `Display` 与 serde 标签一致，便于 `docs/ERROR_CODES.md` 维护。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DslErrorKind {
    /// 语法解析失败（T16 引入；T15 不使用但保留变体便于向上兼容）
    ParseFailure {
        expected: Vec<String>,
    },
    /// 枚举值不在白名单（T15 起；如 drug_class = "FOO" / doctor_level = "Bar"）
    UnknownEnumValue {
        field: String,
        value: String,
        allowed: Vec<String>,
    },
    /// 时间窗超出 1..=365（T16 引入）
    TimeOutOfRange {
        days: u32,
    },
    /// evidence 段缺失 guideline_id 或 payer_doc（T16 引入）
    MissingEvidence {
        required_field: String,
    },
    /// evidence 字段值为空（T16 引入）
    EmptyEvidenceValue {
        field: String,
    },
    /// 同一字符串命中多个 predicate_kind 产生歧义（T16 引入）
    AmbiguousPredicate {
        field: String,
        candidates: Vec<String>,
    },
}

impl DslErrorKind {
    /// 错误种类稳定码（DSL-E001..DSL-E006），与 `docs/ERROR_CODES.md` 对齐。
    pub fn code(&self) -> &'static str {
        match self {
            DslErrorKind::ParseFailure { .. } => "DSL-E001",
            DslErrorKind::UnknownEnumValue { .. } => "DSL-E002",
            DslErrorKind::TimeOutOfRange { .. } => "DSL-E003",
            DslErrorKind::MissingEvidence { .. } => "DSL-E004",
            DslErrorKind::EmptyEvidenceValue { .. } => "DSL-E005",
            DslErrorKind::AmbiguousPredicate { .. } => "DSL-E006",
        }
    }

    /// 错误种类中文名（用于 msg_zh 头部）。
    pub fn label_zh(&self) -> &'static str {
        match self {
            DslErrorKind::ParseFailure { .. } => "语法解析失败",
            DslErrorKind::UnknownEnumValue { .. } => "枚举值不在白名单",
            DslErrorKind::TimeOutOfRange { .. } => "时间窗越界",
            DslErrorKind::MissingEvidence { .. } => "证据字段缺失",
            DslErrorKind::EmptyEvidenceValue { .. } => "证据字段值为空",
            DslErrorKind::AmbiguousPredicate { .. } => "谓词语义歧义",
        }
    }
}

/// DSL 四道校验统一错误结构（T15 引入）。
///
/// 字段语义：
/// - `kind`：错误种类，决定 msg_zh 头部与错误码；
/// - `line` / `col`：定位到 DSL 文本具体行 / 列（1-based）；
/// - `field`：出错字段名（如 `drug_class` / `level` / `microbiology`）；
/// - `msg_zh`：中文一句话，含「第 N 行」与「字段 X」字样，便于人工核对。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DslError {
    pub kind: DslErrorKind,
    pub line: u32,
    pub col: u32,
    pub field: String,
    pub msg_zh: String,
}

impl DslError {
    pub fn new(kind: DslErrorKind, line: u32, col: u32, field: impl Into<String>, msg_zh: impl Into<String>) -> Self {
        Self {
            kind,
            line,
            col,
            field: field.into(),
            msg_zh: msg_zh.into(),
        }
    }

    /// 构造 [`DslErrorKind::UnknownEnumValue`] 错误的便捷方法。
    pub fn unknown_enum(
        field: impl Into<String>,
        value: impl Into<String>,
        allowed: Vec<String>,
        line: u32,
        col: u32,
    ) -> Self {
        let field = field.into();
        let value = value.into();
        let msg = format!(
            "{} 字段值 {} 不在白名单（允许值：{}）",
            field,
            value,
            allowed.join(", ")
        );
        Self::new(
            DslErrorKind::UnknownEnumValue {
                field: field.clone(),
                value,
                allowed,
            },
            line,
            col,
            field,
            msg,
        )
    }

    /// 错误码（如 `DSL-E002`），与 `docs/ERROR_CODES.md` 对齐。
    pub fn code(&self) -> &'static str {
        self.kind.code()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_enum_value_error_carries_field_and_value() {
        let e = DslError::unknown_enum(
            "drug_class",
            "FOO",
            vec!["CARBAPENEM".to_string(), "GLYCOPEPTIDE".to_string()],
            3,
            12,
        );
        assert_eq!(e.code(), "DSL-E002");
        assert_eq!(e.line, 3);
        assert_eq!(e.col, 12);
        assert_eq!(e.field, "drug_class");
        assert!(e.msg_zh.contains("drug_class"));
        assert!(e.msg_zh.contains("FOO"));
        assert!(e.msg_zh.contains("白名单"));
    }

    #[test]
    fn error_kind_codes_are_stable() {
        assert_eq!(
            DslErrorKind::ParseFailure { expected: vec![] }.code(),
            "DSL-E001"
        );
        assert_eq!(
            DslErrorKind::UnknownEnumValue {
                field: "x".into(),
                value: "y".into(),
                allowed: vec![],
            }
            .code(),
            "DSL-E002"
        );
        assert_eq!(DslErrorKind::TimeOutOfRange { days: 0 }.code(), "DSL-E003");
        assert_eq!(
            DslErrorKind::MissingEvidence {
                required_field: "guideline_id".into()
            }
            .code(),
            "DSL-E004"
        );
        assert_eq!(
            DslErrorKind::EmptyEvidenceValue { field: "x".into() }.code(),
            "DSL-E005"
        );
        assert_eq!(
            DslErrorKind::AmbiguousPredicate {
                field: "x".into(),
                candidates: vec![]
            }
            .code(),
            "DSL-E006"
        );
    }

    #[test]
    fn error_kind_label_zh_contains_field_term() {
        assert_eq!(DslErrorKind::TimeOutOfRange { days: 0 }.label_zh(), "时间窗越界");
        assert_eq!(
            DslErrorKind::MissingEvidence {
                required_field: "x".into()
            }
            .label_zh(),
            "证据字段缺失"
        );
    }

    #[test]
    fn parse_error_keeps_backward_compat_fields() {
        let e = DslParseError::new(2, 5, "第 2 行 when 子句未能解析");
        assert_eq!(e.line, 2);
        assert_eq!(e.col, 5);
        assert!(e.msg_zh.contains("when 子句"));
    }
}