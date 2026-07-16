//! DSL 错误码参考手册（T37）。
//!
//! 6 类稳定错误码（DSL-E001..DSL-E006）映射 [`crate::dsl::errors::DslErrorKind`]；
//! CLI 输出与 `docs/ERROR_CODES.md` 中文错误信息**必须一字不差**（CI 用
//! `tests/error_codes.rs` 的 grep 守护）。
//!
//! ## 版本同步
//!
//! 错误码变更规则：新增变体 → 追加新码（如 DSL-E007），**不重用**旧码；
//! 删除变体 → 旧码保留为「保留（reserved）」，**禁止**复用给其它错误。
//! 重大变化（语义 / 触发条件）通过 major.minor 版本号区分。
//!
//! ## CLI 输出格式
//!
//! `validate` 子命令输出形态：`<CODE> 第 N 行 [字段 X]: <msg_zh>`
//! 例：`DSL-E003 第 3 行 time_window 字段: 时间窗 999 天超出 1..=365 范围`

use crate::dsl::errors::{DslError, DslErrorKind};

/// DSL 错误码枚举（T37：稳定错误码 DSL-E001..DSL-E006）。
///
/// 与 [`DslErrorKind`] 一一对应；新增 [`DslErrorKind`] 变体时**必须**同步
/// 在此处追加变体并在 `code()` 中给出新码（DSL-E00N 顺延）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DslErrorCode {
    /// 语法解析失败（peg parser 失败 → `DslErrorKind::ParseFailure`）
    ParseFailure,
    /// 枚举值不在白名单（`DslErrorKind::UnknownEnumValue`）
    UnknownEnumValue,
    /// 时间窗超出 1..=365（`DslErrorKind::TimeOutOfRange`）
    TimeOutOfRange,
    /// evidence 段缺失 guideline_id 或 payer_doc（`DslErrorKind::MissingEvidence`）
    MissingEvidence,
    /// evidence 字段值为空（`DslErrorKind::EmptyEvidenceValue`）
    EmptyEvidenceValue,
    /// 同一字符串命中多个 predicate_kind（`DslErrorKind::AmbiguousPredicate`）
    AmbiguousPredicate,
}

impl DslErrorCode {
    /// 稳定错误码字符串（与 `docs/ERROR_CODES.md` 一一对应）。
    pub const fn as_str(self) -> &'static str {
        match self {
            DslErrorCode::ParseFailure => "DSL-E001",
            DslErrorCode::UnknownEnumValue => "DSL-E002",
            DslErrorCode::TimeOutOfRange => "DSL-E003",
            DslErrorCode::MissingEvidence => "DSL-E004",
            DslErrorCode::EmptyEvidenceValue => "DSL-E005",
            DslErrorCode::AmbiguousPredicate => "DSL-E006",
        }
    }

    /// 错误码中文短标签（用于 CLI 输出与文档章节名）。
    pub const fn label_zh(self) -> &'static str {
        match self {
            DslErrorCode::ParseFailure => "语法解析失败",
            DslErrorCode::UnknownEnumValue => "枚举值不在白名单",
            DslErrorCode::TimeOutOfRange => "时间窗越界",
            DslErrorCode::MissingEvidence => "证据字段缺失",
            DslErrorCode::EmptyEvidenceValue => "证据字段值为空",
            DslErrorCode::AmbiguousPredicate => "谓词语义歧义",
        }
    }

    /// 所有错误码（按码号升序），用于 `tests/error_codes.rs` 守护完整性。
    pub const ALL: &'static [DslErrorCode] = &[
        DslErrorCode::ParseFailure,
        DslErrorCode::UnknownEnumValue,
        DslErrorCode::TimeOutOfRange,
        DslErrorCode::MissingEvidence,
        DslErrorCode::EmptyEvidenceValue,
        DslErrorCode::AmbiguousPredicate,
    ];
}

impl std::fmt::Display for DslErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 从 [`DslErrorKind`] 映射到 [`DslErrorCode`]（一一对应）。
pub fn code_for_kind(kind: &DslErrorKind) -> DslErrorCode {
    match kind {
        DslErrorKind::ParseFailure { .. } => DslErrorCode::ParseFailure,
        DslErrorKind::UnknownEnumValue { .. } => DslErrorCode::UnknownEnumValue,
        DslErrorKind::TimeOutOfRange { .. } => DslErrorCode::TimeOutOfRange,
        DslErrorKind::MissingEvidence { .. } => DslErrorCode::MissingEvidence,
        DslErrorKind::EmptyEvidenceValue { .. } => DslErrorCode::EmptyEvidenceValue,
        DslErrorKind::AmbiguousPredicate { .. } => DslErrorCode::AmbiguousPredicate,
    }
}

/// CLI / stderr 输出统一格式：
/// `<CODE> 第 N 行 [字段 X]: <msg_zh>`
///
/// 例：
/// - `DSL-E003 第 3 行 time_window 字段: 时间窗 999 天超出 1..=365 范围`
/// - `DSL-E004 第 2 行 guideline_id 字段: evidence 段缺少必填字段 guideline_id`
pub fn format_cli_line(err: &DslError) -> String {
    let code = code_for_kind(&err.kind).as_str();
    // field 段可能为空（如 ParseFailure 缺字段时）—— 退化为空字符串而不省略
    if err.field.is_empty() {
        format!("{} 第 {} 行: {}", code, err.line, err.msg_zh)
    } else {
        format!(
            "{} 第 {} 行 {} 字段: {}",
            code, err.line, err.field, err.msg_zh
        )
    }
}

/// JSON 报告附加字段（CLI validate 子命令落 `report.json` 时同时附 code 字符串）。
///
/// 与 `DslError.code()` 等价；单独导出便于 `tests/error_codes.rs` 直接断言。
pub fn code_str(err: &DslError) -> &'static str {
    code_for_kind(&err.kind).as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_codes_are_stable_strings() {
        // 关键约束：码号必须与 docs/ERROR_CODES.md 章节一致
        assert_eq!(DslErrorCode::ParseFailure.as_str(), "DSL-E001");
        assert_eq!(DslErrorCode::UnknownEnumValue.as_str(), "DSL-E002");
        assert_eq!(DslErrorCode::TimeOutOfRange.as_str(), "DSL-E003");
        assert_eq!(DslErrorCode::MissingEvidence.as_str(), "DSL-E004");
        assert_eq!(DslErrorCode::EmptyEvidenceValue.as_str(), "DSL-E005");
        assert_eq!(DslErrorCode::AmbiguousPredicate.as_str(), "DSL-E006");
    }

    #[test]
    fn all_kinds_have_a_code_mapping() {
        // 防止新增 DslErrorKind 变体但忘了 code_for_kind 分支
        let kinds = [
            DslErrorKind::ParseFailure { expected: vec![] },
            DslErrorKind::UnknownEnumValue {
                field: "x".into(),
                value: "y".into(),
                allowed: vec![],
            },
            DslErrorKind::TimeOutOfRange { days: 0 },
            DslErrorKind::MissingEvidence {
                required_field: "guideline_id".into(),
            },
            DslErrorKind::EmptyEvidenceValue { field: "x".into() },
            DslErrorKind::AmbiguousPredicate {
                field: "x".into(),
                candidates: vec![],
            },
        ];
        assert_eq!(kinds.len(), DslErrorCode::ALL.len());
        for k in &kinds {
            let code = code_for_kind(k);
            // 关键约束：ALL 必须穷举（6 个变体 ↔ 6 个 ALL 条目）
            assert!(
                DslErrorCode::ALL.contains(&code),
                "kind {:?} → code {:?} not in ALL",
                k,
                code
            );
        }
    }

    #[test]
    fn format_cli_line_includes_code_line_and_msg() {
        let err = DslError::unknown_enum(
            "drug_class",
            "FOO",
            vec!["CARBAPENEM".to_string()],
            3,
            12,
        );
        let s = format_cli_line(&err);
        assert!(s.starts_with("DSL-E002 "), "实际: {s}");
        assert!(s.contains("第 3 行"));
        assert!(s.contains("drug_class"));
        assert!(s.contains("FOO"));
    }

    #[test]
    fn display_impl_matches_as_str() {
        assert_eq!(format!("{}", DslErrorCode::TimeOutOfRange), "DSL-E003");
    }
}
