//! DSL 解析入口（T15：完整 DslAst）。
//!
//! 把 peg grammar 包装成 [`parse_dsl`]。错误统一为中文「第 N 行 when 子句」
//! 格式，符合 `CLAUDE.md` T14 步骤 5；T16 会把 parse error 折成
//! [`crate::dsl::errors::DslError`] 的 [`crate::dsl::errors::DslErrorKind::ParseFailure`] 变体。

use super::ast::DslAst;
use super::errors::DslParseError;
use super::grammar::{convert_error, program_rule};

/// 解析一段 DSL 文本为 [`DslAst`]。
///
/// - 成功：`Ok(DslAst { rule_id, when_expr, then_effect, evidence, source_line })`。
/// - 失败：`Err(Vec<DslParseError>)`；msg_zh 必含「`第 N 行 when 子句`」
///   字样，便于临床药师定位（详见 `CLAUDE.md` T14 步骤 5）。
pub fn parse_dsl(input: &str) -> Result<DslAst, Vec<DslParseError>> {
    program_rule(input)
        .map_err(|e| vec![convert_error(input, e)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsl::ast::{ThenEffect, WhenExpr};

    #[test]
    fn parses_basic_carbapenem_rule() {
        let dsl = r#"rule "carbapenem-special" {
            when in_class CARBAPENEM
            then recommend "碳青霉烯类须副主任及以上医师审批"
            evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
        }"#;
        let ast = parse_dsl(dsl).expect("正向 fixture 应解析成功");
        assert_eq!(ast.rule_id, "carbapenem-special");
        assert!(matches!(ast.when_expr, WhenExpr::InClass { ref class, .. } if class == "CARBAPENEM"));
        assert!(matches!(ast.then_effect, ThenEffect::Recommend { .. }));
        assert_eq!(ast.evidence.get("guideline_id").map(String::as_str), Some("GUIDE-001"));
        assert_eq!(ast.evidence.get("payer_doc").map(String::as_str), Some("PAYER-A1"));
    }

    #[test]
    fn parses_doctor_level_with_gte() {
        let dsl = r#"rule "doc-lvl" {
            when level >= AssociateChief
            then require_approval Chief
        }"#;
        let ast = parse_dsl(dsl).expect("level 谓词应解析");
        assert!(matches!(ast.when_expr, WhenExpr::DoctorLevelGte { ref level, .. } if level == "AssociateChief"));
        assert!(matches!(ast.then_effect, ThenEffect::RequireApproval { ref level, .. } if level == "Chief"));
    }

    #[test]
    fn parses_and_chain() {
        let dsl = r#"rule "and-chain" {
            when in_class CARBAPENEM and within_days 3
            then recommend "须 3 天内微生物送检"
        }"#;
        let ast = parse_dsl(dsl).expect("and 链应解析");
        assert!(matches!(ast.when_expr, WhenExpr::And { .. }));
    }

    #[test]
    fn parses_block_with_reason() {
        let dsl = r#"rule "block-allergy" {
            when drug "PENICILLIN"
            then block_with_reason "BLOCK-ALLERGY-001"
        }"#;
        let ast = parse_dsl(dsl).expect("block_with_reason 应解析");
        match ast.then_effect {
            ThenEffect::BlockWithReason { ref code, .. } => assert_eq!(code, "BLOCK-ALLERGY-001"),
            _ => panic!("应为 BlockWithReason"),
        }
    }
}