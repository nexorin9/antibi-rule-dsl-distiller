//! T15 DSL 类型 / 枚举白名单校验测试。
//!
//! 覆盖：
//!   1. 4 类枚举错误 fixture（drug_class / drug_subtype / doctor_level / approval_level）
//!   2. msg_zh 非空、行号 ≥ 1
//!   3. DslError 结构稳定（kind / line / col / field / msg_zh）
//!   4. 错误码稳定（DSL-E002）
//!
//! 与 `CLAUDE.md` T15 步骤 5–6 一致。

use antibi_rule_dsl_distiller::dsl::{
    check_type, parse_dsl, DslError, DslErrorKind, DslParseError,
};

/// 解析一段 DSL 文本并返回校验错误列表。
fn check(dsl: &str) -> Vec<DslError> {
    let ast = parse_dsl(dsl).expect("DSL fixture 应成功解析语法");
    check_type(&ast)
}

/// 通用断言：单条错误必须满足 `msg_zh` 非空、行号 ≥ 1。
fn assert_error_shape(e: &DslError) {
    assert!(
        !e.msg_zh.is_empty(),
        "msg_zh 不能为空：{:?}",
        e
    );
    assert!(e.line >= 1, "行号必须 ≥ 1（实际 {}）", e.line);
    // msg_zh 必须含「字段」或「第 N 行」字样之一
    let has_field = e.msg_zh.contains("字段") || e.msg_zh.contains("field");
    let has_line = e.msg_zh.contains("第") && e.msg_zh.contains("行");
    assert!(
        has_field || has_line,
        "msg_zh 必须含「字段 X」或「第 N 行」字样：{}",
        e.msg_zh
    );
    assert!(!e.field.is_empty(), "field 不能为空");
}

// ---------- 1) drug_class 枚举错误 ----------
#[test]
fn error_unknown_drug_class() {
    let dsl = r#"rule "bad-class" {
        when in_class NOT_A_REAL_CLASS
        then recommend "无效分类"
    }"#;
    let errs = check(dsl);
    assert_eq!(errs.len(), 1, "应命中 1 条 drug_class 错误");
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "drug_class");
    assert!(e.msg_zh.contains("drug_class"));
    assert!(e.msg_zh.contains("NOT_A_REAL_CLASS"));
    assert!(e.msg_zh.contains("白名单"), "msg_zh 应含「白名单」字样");
    assert_eq!(e.code(), "DSL-E002");
    // kind 必须是 UnknownEnumValue
    match &e.kind {
        DslErrorKind::UnknownEnumValue {
            field,
            value,
            allowed,
        } => {
            assert_eq!(field, "drug_class");
            assert_eq!(value, "NOT_A_REAL_CLASS");
            assert!(!allowed.is_empty(), "白名单不能为空");
            // 白名单必须含真实有效 drug_class
            assert!(allowed.iter().any(|a| a == "carbapenem" || a == "glycopeptide"));
        }
        _ => panic!("kind 应为 UnknownEnumValue，实际 {:?}", e.kind),
    }
}

// ---------- 2) drug_subtype 枚举错误 ----------
#[test]
fn error_unknown_drug_subtype() {
    let dsl = r#"rule "bad-subtype" {
        when in_subtype MAGIC_MUSHROOM
        then recommend "无效子类型"
    }"#;
    let errs = check(dsl);
    assert_eq!(errs.len(), 1);
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "drug_subtype");
    assert!(e.msg_zh.contains("drug_subtype"));
    assert!(e.msg_zh.contains("MAGIC_MUSHROOM"));
    assert_eq!(e.code(), "DSL-E002");
}

// ---------- 3) doctor_level 枚举错误 ----------
#[test]
fn error_unknown_doctor_level_in_when() {
    let dsl = r#"rule "bad-level-when" {
        when level >= Wizard
        then recommend "无效医师职级"
    }"#;
    let errs = check(dsl);
    assert_eq!(errs.len(), 1);
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "doctor_level");
    assert!(e.msg_zh.contains("doctor_level"));
    assert!(e.msg_zh.contains("Wizard"));
    assert_eq!(e.code(), "DSL-E002");
}

// ---------- 4) approval_level 枚举错误（ThenEffect） ----------
#[test]
fn error_unknown_approval_level_in_then() {
    let dsl = r#"rule "bad-approval" {
        when in_class CARBAPENEM
        then require_approval Wizard
    }"#;
    let errs = check(dsl);
    assert_eq!(errs.len(), 1);
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "approval_level");
    assert!(e.msg_zh.contains("approval_level"));
    assert!(e.msg_zh.contains("Wizard"));
    assert_eq!(e.code(), "DSL-E002");
}

// ---------- 5) 正向：合法枚举值不应报错 ----------
#[test]
fn no_error_for_valid_rule() {
    let dsl = r#"rule "valid-cases" {
        when in_class CARBAPENEM and level >= AssociateChief
        then require_approval Chief
        evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
    }"#;
    let errs = check(dsl);
    assert!(
        errs.is_empty(),
        "合法规则不应有类型错误：{:?}",
        errs
    );
}

// ---------- 6) 累加：多错误并存 ----------
#[test]
fn multiple_errors_accumulate() {
    let dsl = r#"rule "multi-bad" {
        when in_class XYZ and in_subtype FOO
        then require_approval Wizard
    }"#;
    let errs = check(dsl);
    // 至少 3 条：drug_class + drug_subtype + approval_level
    assert!(errs.len() >= 3, "应至少 3 条错误：{:?}", errs);
    let fields: std::collections::BTreeSet<_> = errs.iter().map(|e| e.field.clone()).collect();
    assert!(fields.contains("drug_class"));
    assert!(fields.contains("drug_subtype"));
    assert!(fields.contains("approval_level"));
    for e in &errs {
        assert_error_shape(e);
        assert_eq!(e.code(), "DSL-E002");
    }
}

// ---------- 7) 中文别名也能解析（CARBAPENEM / 碳青霉烯类 / 美罗培南 同义）----------
#[test]
fn chinese_alias_drug_class_resolves() {
    let dsl = r#"rule "zh-alias" {
        when in_class 碳青霉烯类
        then recommend "碳青霉烯类须审批"
    }"#;
    let errs = check(dsl);
    assert!(
        errs.is_empty(),
        "中文 drug_class 别名应通过：{:?}",
        errs
    );
}

#[test]
fn chinese_alias_doctor_level_resolves() {
    let dsl = r#"rule "zh-doc" {
        when level >= 副主任医师
        then require_approval 主任医师
    }"#;
    let errs = check(dsl);
    assert!(
        errs.is_empty(),
        "中文 doctor_level 别名应通过：{:?}",
        errs
    );
}

// ---------- 8) 错误 JSON 序列化稳定 ----------
#[test]
fn error_serializes_to_json_with_kind_tag() {
    let dsl = r#"rule "json-shape" {
        when in_class FOO
        then recommend "msg"
    }"#;
    let errs = check(dsl);
    assert_eq!(errs.len(), 1);
    let json = serde_json::to_string(&errs[0]).expect("DslError 应可序列化");
    assert!(json.contains("\"kind\":\"unknown_enum_value\""));
    assert!(json.contains("\"field\":\"drug_class\""));
    assert!(json.contains("\"value\":\"FOO\""));
}

// ---------- 9) DslParseError 与 DslError 共存（向后兼容 T14 测试）----------
#[test]
fn parse_error_still_works_for_grammar_failures() {
    // 缺 when 子句 → DslParseError 仍由 parser 层返回
    let dsl = r#"rule "no-when" {
        in_class CARBAPENEM
        then recommend "缺 when"
    }"#;
    let parse_err: Vec<DslParseError> =
        antibi_rule_dsl_distiller::dsl::parse_dsl(dsl).expect_err("语法错应返回 DslParseError");
    assert!(!parse_err.is_empty());
    for e in &parse_err {
        assert!(e.msg_zh.contains("when 子句"));
        assert!(e.line >= 1);
    }
}