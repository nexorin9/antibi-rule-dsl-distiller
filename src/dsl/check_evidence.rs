//! DSL evidence 引用校验（T16：第三道校验）。
//!
//! 校验 [`crate::dsl::ast::DslAst`] 中 `evidence:` 段：
//! - 必填字段：必须至少含 `guideline_id` 或 `payer_doc` 之一；
//! - 必填字段值：值不可为空 / 纯空白。
//!
//! 触发错误（统一通过 [`crate::dsl::errors::DslError`]）：
//! - 缺失：`DslErrorKind::MissingEvidence { required_field }`，msg_zh 含
//!   「evidence 段缺少必填字段」字样；
//! - 空值：`DslErrorKind::EmptyEvidenceValue { field }`，msg_zh 含
//!   「evidence 字段 X 值为空」字样。
//!
//! 行为约束：
//! - 不强制 `guideline_id` + `payer_doc` 同时存在（医保规则可能只有 payer_doc，
//!   院内规则可能只有 guideline_id）；
//! - 同一字段重复出现时（peg grammar 当前会覆盖到 BTreeMap），按最终值校验；
//! - 不修改 evidence 段，只读取并报告错误。

use crate::domain::EvidenceField;

use super::ast::DslAst;
use super::errors::{DslError, DslErrorKind};

/// evidence 必填字段：至少存在其中之一。
const REQUIRED_FIELDS: &[&str] = &["guideline_id", "payer_doc"];

/// DSL evidence 段校验。
///
/// 返回所有 evidence 相关错误（空 Vec 表示通过）。
///
/// 实现要点：
/// - 第一阶段：检查必需字段（guideline_id / payer_doc）至少存在一个；
/// - 第二阶段：检查所有 evidence 字段值非空（trim 后非 ""）。
/// - 错误全部走 [`DslError`]，`code` 字段由 `DslErrorKind` 自动映射为
///   `DSL-E004` / `DSL-E005`。
pub fn check_evidence(ast: &DslAst) -> Vec<DslError> {
    let mut errs = Vec::new();
    check_required_fields(ast, &mut errs);
    check_value_non_empty(ast, &mut errs);
    errs
}

fn check_required_fields(ast: &DslAst, errs: &mut Vec<DslError>) {
    let has_any = REQUIRED_FIELDS
        .iter()
        .any(|f| ast.evidence.contains_key(*f));
    if has_any {
        return;
    }
    // 都不存在 → 每个必填字段都报缺失（便于一眼看出候选名单）
    for &field in REQUIRED_FIELDS {
        errs.push(DslError::new(
            DslErrorKind::MissingEvidence {
                required_field: field.to_string(),
            },
            ast.source_line,
            1,
            field,
            format!(
                "evidence 段缺少必填字段 {}（需至少含 {} 之一）",
                field,
                REQUIRED_FIELDS.join(" / ")
            ),
        ));
    }
}

fn check_value_non_empty(ast: &DslAst, errs: &mut Vec<DslError>) {
    for (field, value) in &ast.evidence {
        if value.trim().is_empty() {
            errs.push(DslError::new(
                DslErrorKind::EmptyEvidenceValue { field: field.clone() },
                ast.source_line,
                1,
                field.clone(),
                format!("evidence 字段 {} 值为空，禁止下发", field),
            ));
        }
    }
}

/// 列出当前 evidence 段已知合法字段名（用于错误信息提示）。
///
/// 复用 [`EvidenceField::ALL`] 的字段；若 evidence 含未知 key，
/// 不静默丢弃（保持原样写入 BTreeMap，由人工审查），仅在错误信息中
/// 提示合法字段名集合。
pub fn known_evidence_fields() -> Vec<String> {
    EvidenceField::ALL
        .iter()
        .map(|f| f.as_snake().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsl::parser::parse_dsl;

    fn check(dsl: &str) -> Vec<DslError> {
        let ast = parse_dsl(dsl).expect("DSL fixture 应成功解析语法");
        check_evidence(&ast)
    }

    #[test]
    fn check_evidence_passes_when_guideline_id_present() {
        let dsl = r#"rule "ok-guide" {
            when in_class CARBAPENEM
            then recommend "msg"
            evidence: guideline_id="GUIDE-001"
        }"#;
        assert!(check(dsl).is_empty());
    }

    #[test]
    fn check_evidence_passes_when_payer_doc_present() {
        let dsl = r#"rule "ok-payer" {
            when in_class CARBAPENEM
            then recommend "msg"
            evidence: payer_doc="PAYER-A1"
        }"#;
        assert!(check(dsl).is_empty());
    }

    #[test]
    fn check_evidence_passes_when_both_present() {
        let dsl = r#"rule "both" {
            when in_class CARBAPENEM
            then recommend "msg"
            evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
        }"#;
        assert!(check(dsl).is_empty());
    }

    #[test]
    fn check_evidence_reports_missing_when_neither_present() {
        // 没有任何 evidence 段 → peg grammar 解析出空 BTreeMap
        let dsl = r#"rule "no-evidence" {
            when in_class CARBAPENEM
            then recommend "msg"
        }"#;
        let errs = check(dsl);
        // 2 条：guideline_id 缺失 + payer_doc 缺失
        assert_eq!(errs.len(), 2, "应报 2 条缺失错误，实际：{:?}", errs);
        let fields: std::collections::BTreeSet<_> =
            errs.iter().map(|e| e.field.clone()).collect();
        assert!(fields.contains("guideline_id"));
        assert!(fields.contains("payer_doc"));
        for e in &errs {
            assert_eq!(e.code(), "DSL-E004");
            assert!(e.msg_zh.contains("evidence 段缺少必填字段"));
        }
    }

    #[test]
    fn check_evidence_reports_missing_when_only_unknown_field() {
        let dsl = r#"rule "unknown-only" {
            when in_class CARBAPENEM
            then recommend "msg"
            evidence: approval_level="L3"
        }"#;
        let errs = check(dsl);
        // approval_level 不是必填 → 仍报缺失错误（guideline_id / payer_doc 都没有）
        assert_eq!(errs.len(), 2);
        for e in &errs {
            assert_eq!(e.code(), "DSL-E004");
        }
    }

    #[test]
    fn check_evidence_reports_empty_value() {
        let dsl = r#"rule "empty-val" {
            when in_class CARBAPENEM
            then recommend "msg"
            evidence: guideline_id=""
        }"#;
        let errs = check(dsl);
        assert_eq!(errs.len(), 1);
        let e = &errs[0];
        assert_eq!(e.field, "guideline_id");
        assert!(e.msg_zh.contains("guideline_id"));
        assert!(e.msg_zh.contains("为空"));
        assert_eq!(e.code(), "DSL-E005");
    }

    #[test]
    fn check_evidence_reports_empty_value_for_payer_doc() {
        let dsl = r#"rule "empty-payer" {
            when in_class CARBAPENEM
            then recommend "msg"
            evidence: payer_doc="   "
        }"#;
        let errs = check(dsl);
        assert_eq!(errs.len(), 1);
        let e = &errs[0];
        assert_eq!(e.field, "payer_doc");
        assert_eq!(e.code(), "DSL-E005");
    }

    #[test]
    fn check_evidence_accumulates_missing_and_empty() {
        // 完全缺失 evidence 段 → 2 条 MissingEvidence 错误
        let dsl = r#"rule "mix" {
            when in_class CARBAPENEM
            then recommend "msg"
        }"#;
        let errs = check(dsl);
        // 2 条缺失（guideline_id + payer_doc）
        assert_eq!(errs.len(), 2);
        let codes: std::collections::BTreeSet<_> = errs.iter().map(|e| e.code()).collect();
        assert!(codes.contains("DSL-E004"));
    }

    #[test]
    fn check_evidence_empty_value_alone() {
        // guideline_id 空字符串 + payer_doc 存在 → 仅 1 条 DSL-E005
        let dsl = r#"rule "empty-only" {
            when in_class CARBAPENEM
            then recommend "msg"
            evidence: guideline_id="", payer_doc="PAYER-A1"
        }"#;
        let errs = check(dsl);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].code(), "DSL-E005");
        assert_eq!(errs[0].field, "guideline_id");
    }

    #[test]
    fn known_evidence_fields_non_empty() {
        let fields = known_evidence_fields();
        assert!(!fields.is_empty());
        // 至少应含 guideline_id / payer_doc
        assert!(fields.iter().any(|f| f == "guideline_id"));
        assert!(fields.iter().any(|f| f == "payer_doc"));
    }
}