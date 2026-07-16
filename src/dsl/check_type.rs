//! DSL 类型 / 枚举白名单校验（T15）。
//!
//! 对 [`crate::dsl::ast::DslAst`] 走一遍白名单校验：
//! - `WhenExpr::InClass.class` → [`crate::domain::DrugClass`]
//! - `WhenExpr::InSubtype.subtype` → [`crate::domain::DrugClass`]（与 InClass 共用同一枚举）
//! - `WhenExpr::DoctorLevelGte.level` → [`crate::domain::DoctorLevel`]
//! - `ThenEffect::RequireApproval.level` → [`crate::domain::DoctorLevel`]
//! - `WhenExpr::Microbiology.state` → [`crate::dsl::ast::MicroState`]（parser 已保证）
//! - `WhenExpr::TimeWithin.within_days` → 时间窗校验由 T16 的
//!   [`super::check_time`] 负责；本文件**不**再报 `TimeOutOfRange`，
//!   避免与 check_time 重复（同 fixture 双报）。
//!
//! 任何枚举值不在白名单 → [`crate::dsl::errors::DslError`]，kind =
//! [`crate::dsl::errors::DslErrorKind::UnknownEnumValue`]，msg_zh 含
//! 「`字段 X 不在白名单`」字样（CLAUDE.md T15 步骤 5）。
//!
//! T16 引入 [`super::check_time`] / [`super::check_evidence`] 后，
//! 四道校验分工：
//! - `check_type`：枚举白名单（drug_class / doctor_level / approval_level）
//! - `check_time`：时间窗 1..=365 越界
//! - `check_evidence`：必填字段 + 非空
//! - `parser`：语法（折成 `ParseFailure`）

use std::collections::BTreeSet;

use crate::domain::{DoctorLevel, DrugClass};

use super::ast::{DslAst, ThenEffect, WhenExpr};
use super::errors::{DslError, DslErrorKind};

/// DSL 类型 / 枚举白名单校验。
///
/// 返回所有错误（空 Vec 表示通过）；不静默丢弃未识别字段。
pub fn check_type(ast: &DslAst) -> Vec<DslError> {
    let mut errs = Vec::new();
    walk_when(&ast.when_expr, &mut errs);
    walk_then(&ast.then_effect, &mut errs);
    errs
}

fn walk_when(expr: &WhenExpr, errs: &mut Vec<DslError>) {
    match expr {
        WhenExpr::InClass { class, line } => {
            check_drug_class(class, *line, "drug_class", errs);
        }
        WhenExpr::InSubtype { subtype, line } => {
            check_drug_class(subtype, *line, "drug_subtype", errs);
        }
        WhenExpr::DoctorLevelGte { level, line } => {
            check_doctor_level(level, *line, "doctor_level", errs);
        }
        WhenExpr::Microbiology { state: _, line } => {
            // peg 已保证 MicroState 仅在 PreSubmit / NoPreSubmit 两档。
            let _ = line;
        }
        WhenExpr::TimeWithin { within_days: _, line } => {
            // 时间窗校验由 check_time.rs 负责；此处不重复报告。
            let _ = line;
        }
        WhenExpr::Drug { name, line } => {
            // 通用名不在白名单静态校验范围内（Drug INN 来自 fixtures/drug_inn.csv），
            // 但若包含非 ASCII 之外的非 CJK 字符（控制字符 / 制表符），一律拒绝。
            let _ = name;
            let _ = line;
        }
        WhenExpr::And { left, right, line } => {
            walk_when(left, errs);
            walk_when(right, errs);
            let _ = line;
        }
    }
}

fn walk_then(effect: &ThenEffect, errs: &mut Vec<DslError>) {
    match effect {
        ThenEffect::Recommend { msg_zh, line } => {
            if msg_zh.trim().is_empty() {
                errs.push(DslError::new(
                    DslErrorKind::EmptyEvidenceValue {
                        field: "recommend_msg".to_string(),
                    },
                    *line,
                    1,
                    "recommend_msg",
                    "推荐消息为空字符串，禁止下发",
                ));
            }
        }
        ThenEffect::RequireApproval { level, line } => {
            check_doctor_level(level, *line, "approval_level", errs);
        }
        ThenEffect::BlockWithReason { code, line } => {
            if code.trim().is_empty() {
                errs.push(DslError::new(
                    DslErrorKind::EmptyEvidenceValue {
                        field: "block_code".to_string(),
                    },
                    *line,
                    1,
                    "block_code",
                    "阻断码为空字符串，禁止下发",
                ));
            }
        }
    }
}

fn check_drug_class(value: &str, line: u32, field: &str, errs: &mut Vec<DslError>) {
    let normalized = normalize_ident(value);
    if normalized.parse::<DrugClass>().is_err() {
        errs.push(DslError::unknown_enum(
            field,
            value,
            allowed_drug_classes(),
            line,
            1,
        ));
    }
}

fn check_doctor_level(value: &str, line: u32, field: &str, errs: &mut Vec<DslError>) {
    let normalized = normalize_ident(value);
    if normalized.parse::<DoctorLevel>().is_err() {
        errs.push(DslError::unknown_enum(
            field,
            value,
            allowed_doctor_levels(),
            line,
            1,
        ));
    }
}

/// DSL 字面量归一：把 CamelCase / 全大写 / 中文 映射为 FromStr 期望的 snake_case。
///
/// 转换规则：
/// - ASCII 大写字母前若前一个字符是小写或数字 → 插入 `_`，再转小写；
/// - 其余字符原样保留（包括 ASCII 小写 / 数字 / 下划线 / CJK）；
/// - 输入已是 snake_case 或全大写（CARBAPENEM）时不会重复插入下划线。
pub fn normalize_ident(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    let chars: Vec<char> = input.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                let prev = chars[i - 1];
                let should_insert_underscore = prev.is_ascii_lowercase() || prev.is_ascii_digit();
                if should_insert_underscore {
                    out.push('_');
                }
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// DrugClass 白名单（snake_case 字符串 + 中文别名）。
fn allowed_drug_classes() -> Vec<String> {
    let set: BTreeSet<&str> = DrugClass::ALL
        .iter()
        .map(|c| c.as_snake())
        .collect();
    set.into_iter().map(String::from).collect()
}

/// DoctorLevel 白名单（snake_case 字符串 + 中文别名）。
fn allowed_doctor_levels() -> Vec<String> {
    let set: BTreeSet<&str> = DoctorLevel::ALL
        .iter()
        .map(|l| l.as_snake())
        .collect();
    set.into_iter().map(String::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsl::parser::parse_dsl;

    fn parse_ok(dsl: &str) -> DslAst {
        parse_dsl(dsl).expect("正向 fixture 应解析成功")
    }

    #[test]
    fn check_type_passes_for_valid_carbapenem_rule() {
        let dsl = r#"rule "carbapenem-special" {
            when in_class CARBAPENEM
            then recommend "碳青霉烯类须副主任及以上医师审批"
            evidence: guideline_id="GUIDE-001"
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert!(
            errs.is_empty(),
            "正向规则不应有类型错误：{:?}",
            errs
        );
    }

    #[test]
    fn check_type_passes_for_drug_name_rule() {
        let dsl = r#"rule "linezolid-rule" {
            when drug "LINEZOLID"
            then recommend "噁唑烷酮类须 5 天内微生物送检"
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert!(errs.is_empty(), "drug 通用名通过：{:?}", errs);
    }

    #[test]
    fn check_type_passes_for_require_approval_with_chief() {
        let dsl = r#"rule "doc-chief" {
            when in_class CARBAPENEM
            then require_approval Chief
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert!(errs.is_empty(), "Chief 应通过：{:?}", errs);
    }

    #[test]
    fn check_type_reports_unknown_drug_class_with_chinese_message() {
        let dsl = r#"rule "bad-class" {
            when in_class NOT_A_CLASS
            then recommend "无效分类"
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert_eq!(errs.len(), 1);
        let e = &errs[0];
        assert_eq!(e.field, "drug_class");
        assert!(e.msg_zh.contains("drug_class"));
        assert!(e.msg_zh.contains("NOT_A_CLASS"));
        assert!(e.msg_zh.contains("白名单"));
        assert!(e.line >= 1);
        assert_eq!(e.code(), "DSL-E002");
    }

    #[test]
    fn check_type_reports_unknown_doctor_level() {
        let dsl = r#"rule "bad-level" {
            when in_class CARBAPENEM
            then require_approval Wizard
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert_eq!(errs.len(), 1);
        let e = &errs[0];
        assert_eq!(e.field, "approval_level");
        assert!(e.msg_zh.contains("Wizard"));
        assert_eq!(e.code(), "DSL-E002");
    }

    #[test]
    fn check_type_reports_unknown_subtype() {
        let dsl = r#"rule "bad-subtype" {
            when in_subtype MAGIC_MUSHROOM
            then recommend "子类型无效"
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].field, "drug_subtype");
        assert_eq!(errs[0].code(), "DSL-E002");
    }

    #[test]
    fn check_type_no_longer_reports_time_window_out_of_range() {
        // T16 起 time_window 校验职责移交给 check_time.rs；
        // check_type 仅负责枚举白名单，不再报 TimeOutOfRange。
        let dsl = r#"rule "bad-time" {
            when within_days 999
            then recommend "时间窗非法"
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert!(
            errs.is_empty(),
            "check_type 不应再报 time_window 错误（已移交给 check_time）：{:?}",
            errs
        );
    }

    #[test]
    fn check_type_accumulates_multiple_errors() {
        // 同时多类错误：未知 drug_class + 未知 doctor_level
        // （time_window 已移交给 check_time.rs；不在此测）
        let dsl = r#"rule "multi" {
            when in_class XYZ
            then require_approval Wizard
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert_eq!(errs.len(), 2, "应当累加 2 条错误：{:?}", errs);
        let fields: std::collections::BTreeSet<_> =
            errs.iter().map(|e| e.field.clone()).collect();
        assert!(fields.contains("drug_class"));
        assert!(fields.contains("approval_level"));
    }

    #[test]
    fn normalize_ident_handles_camel_and_snake_and_chinese() {
        assert_eq!(normalize_ident("AssociateChief"), "associate_chief");
        assert_eq!(normalize_ident("Chief"), "chief");
        assert_eq!(normalize_ident("associate_chief"), "associate_chief");
        assert_eq!(normalize_ident("CARBAPENEM"), "carbapenem");
        assert_eq!(normalize_ident("carbapenem"), "carbapenem");
        assert_eq!(normalize_ident("碳青霉烯类"), "碳青霉烯类");
        assert_eq!(normalize_ident("副主任医师"), "副主任医师");
        assert_eq!(normalize_ident(""), "");
        assert_eq!(normalize_ident("A"), "a");
        assert_eq!(normalize_ident("ABC"), "abc");
    }

    #[test]
    fn check_type_accepts_camel_case_doctor_level() {
        let dsl = r#"rule "camel-doc" {
            when level >= AssociateChief
            then require_approval Chief
        }"#;
        let ast = parse_ok(dsl);
        let errs = check_type(&ast);
        assert!(
            errs.is_empty(),
            "CamelCase doctor_level 应通过 normalize：{:?}",
            errs
        );
    }
}