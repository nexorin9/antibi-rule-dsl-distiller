//! T14 DSL grammar 测试。
//!
//! 覆盖：
//!   1. 关键字白名单（计数、唯一性、与 grammar 字面量一致）
//!   2. 5 条正向 fixture（`parse_dsl` 返回 `Ok` 且 `rule_id` 正确）
//!   3. 3 条语法错 fixture（`parse_dsl` 返回 `Err` 且 `msg_zh` 含
//!      「`第 N 行 when 子句`」字样）
//!
//! 与 `CLAUDE.md` T14 步骤 5 一致。

use antibi_rule_dsl_distiller::dsl::errors::DslParseError;
use antibi_rule_dsl_distiller::dsl::keywords::KEYWORDS;
use antibi_rule_dsl_distiller::dsl::parser::parse_dsl;

// ---------- 关键字白名单 ----------
#[test]
fn keywords_count_equals_20() {
    assert_eq!(KEYWORDS.len(), 20, "DSL 关键字必须恰好 20 条");
}

#[test]
fn keywords_match_grammar_literals() {
    // 与 `src/dsl/grammar.rs` 关键字字面量三处同步之一；
    // CI 字面量对照 grep 防漂移。
    let expected = [
        "rule",
        "when",
        "and",
        "or",
        "not",
        "in",
        "in_class",
        "in_subtype",
        "level",
        "doctor",
        "drug",
        "microbiology",
        "pre_submitted",
        "within_days",
        "then",
        "recommend",
        "evidence",
        "guideline_id",
        "payer_doc",
        "hash",
    ];
    assert_eq!(KEYWORDS, expected);
}

// ---------- 5 正向（覆盖 in_class / microbiology / within_days / doctor_level / drug）----------
#[test]
fn positive_in_class_carbapenem() {
    let dsl = r#"rule "carbapenem-special" {
        when in_class CARBAPENEM
        then recommend "碳青霉烯类须副主任及以上医师审批"
        evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
    }"#;
    let ast = parse_dsl(dsl).expect("正向 fixture 应解析成功");
    assert_eq!(ast.rule_id, "carbapenem-special");
}

#[test]
fn positive_microbiology_pre_submitted() {
    let dsl = r#"rule "pre-micro" {
        when microbiology pre_submitted
        then recommend "特殊使用级须微生物送检前置"
    }"#;
    let ast = parse_dsl(dsl).expect("正向 fixture 应解析成功");
    assert_eq!(ast.rule_id, "pre-micro");
}

#[test]
fn positive_time_window_3_days() {
    let dsl = r#"rule "time-window-3d" {
        when within_days 3
        then recommend "微生物送检 3 天内可查证"
    }"#;
    let ast = parse_dsl(dsl).expect("正向 fixture 应解析成功");
    assert_eq!(ast.rule_id, "time-window-3d");
}

#[test]
fn positive_doctor_level_and_drug() {
    let dsl = r#"rule "doctor-and-drug" {
        when level >= AssociateChief
        then recommend "万古霉素须副主任及以上审批"
        evidence: payer_doc="PAYER-B7"
    }"#;
    let ast = parse_dsl(dsl).expect("正向 fixture 应解析成功");
    assert_eq!(ast.rule_id, "doctor-and-drug");
}

#[test]
fn positive_drug_with_multi_evidence() {
    let dsl = r#"rule "oxazolidinone-rule" {
        when drug "LINEZOLID"
        then recommend "噁唑烷酮类须 5 天内微生物送检"
        evidence: guideline_id="GUIDE-Z4", payer_doc="PAYER-X9", hash="DEADBEEF"
    }"#;
    let ast = parse_dsl(dsl).expect("正向 fixture 应解析成功");
    assert_eq!(ast.rule_id, "oxazolidinone-rule");
}

// ---------- 3 语法错 ----------
fn assert_chinese_when_message(errs: &[DslParseError]) {
    assert!(
        !errs.is_empty(),
        "语法错 fixture 应至少返回 1 条 DslParseError"
    );
    for e in errs {
        assert!(!e.msg_zh.is_empty(), "msg_zh 不能为空");
        assert!(
            e.msg_zh.contains("when 子句"),
            "msg_zh 必须包含「when 子句」字样：{}",
            e.msg_zh
        );
        assert!(
            e.msg_zh.contains("第") && e.msg_zh.contains("行"),
            "msg_zh 必须包含「第 N 行」字样：{}",
            e.msg_zh
        );
        assert!(e.line >= 1, "line 必须 ≥ 1（实际 {}）", e.line);
    }
}

#[test]
fn negative_missing_when_clause() {
    // 缺 when 子句 → 期望「第 1 行 when 子句未能解析」
    let dsl = r#"rule "bad-missing-when" {
        in_class CARBAPENEM
        then recommend "没有 when 子句"
    }"#;
    let errs = parse_dsl(dsl).expect_err("缺 when 子句应报错");
    assert_chinese_when_message(&errs);
}

#[test]
fn negative_missing_then_clause() {
    // 没有 then 子句
    let dsl = r#"rule "bad-missing-then" {
        when in_class CARBAPENEM
        recommend "缺 then"
    }"#;
    let errs = parse_dsl(dsl).expect_err("缺 then 子句应报错");
    assert_chinese_when_message(&errs);
}

#[test]
fn negative_unbalanced_brace() {
    // 大括号未闭合（尾部缺 `}`）
    let dsl = r#"rule "bad-unbalanced" {
        when in_class CARBAPENEM
        then recommend "缺右大括号""#;
    let errs = parse_dsl(dsl).expect_err("缺右大括号应报错");
    assert_chinese_when_message(&errs);
}
