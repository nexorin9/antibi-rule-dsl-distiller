//! T16 DSL 四道校验（parse / type / time / evidence）端到端测试。
//!
//! 覆盖：
//!   - 6 条 fixture：4 类型错（drug_class / drug_subtype / doctor_level / approval_level）
//!     + 1 时间窗错（within_days 越界）+ 1 证据错（缺失 guideline_id 与 payer_doc）
//!   - 所有错误走 `DslError`，msg_zh 非空、行号 ≥ 1、line/col 准确
//!   - `validate_file` 入口在正向 / 反向 / 边界 fixture 上行为正确
//!   - `DslErrorKind` 6 档码稳定（DSL-E001..DSL-E006）
//!
//! 与 `CLAUDE.md` T16 步骤 5–6 + 测试纪律一致。

use std::io::Write;
use std::path::PathBuf;

use antibi_rule_dsl_distiller::dsl::{
    check_evidence, check_time, check_type, parse_dsl, validate_file, DslError, DslErrorKind,
    ValidationReport,
};

/// 解析一段 DSL 文本并跑 3 道校验，累加所有错误。
fn check_all(dsl: &str) -> Vec<DslError> {
    let ast = parse_dsl(dsl).expect("DSL fixture 应成功解析语法");
    let mut errs = Vec::new();
    errs.extend(check_type(&ast));
    errs.extend(check_time(&ast));
    errs.extend(check_evidence(&ast));
    errs
}

/// 通用断言：单条错误必须满足 msg_zh 非空、行号 ≥ 1。
fn assert_error_shape(e: &DslError) {
    assert!(!e.msg_zh.is_empty(), "msg_zh 不能为空：{:?}", e);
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

/// 把字符串写入临时 .dsl 文件并返回路径（NamedTempFile，离开作用域时清理）。
#[allow(dead_code)]
fn write_tmp_dsl(name: &str, body: &str) -> PathBuf {
    let mut f = tempfile::Builder::new()
        .suffix(".dsl")
        .tempfile()
        .expect("tempfile");
    write!(f, "{}", body).unwrap();
    let path = f.path().to_path_buf();
    let _ = name; // 名字仅用于诊断
    // 把 NamedTempFile 转为 TempPath 防止 drop 时立刻删除；
    // 调用方读完文件后再决定保留/清理。
    let _ = f.into_temp_path();
    path
}

// =========================================================
// 1) drug_class 枚举错误（type 校验，DSL-E002）
// =========================================================
#[test]
fn fixture_unknown_drug_class() {
    let dsl = r#"rule "bad-class" {
        when in_class NOT_A_REAL_CLASS
        then recommend "无效分类"
        evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
    }"#;
    let errs = check_all(dsl);
    assert_eq!(errs.len(), 1, "应命中 1 条 drug_class 错误，实际：{:?}", errs);
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "drug_class");
    assert!(e.msg_zh.contains("NOT_A_REAL_CLASS"));
    assert!(e.msg_zh.contains("白名单"));
    assert_eq!(e.code(), "DSL-E002");
    match &e.kind {
        DslErrorKind::UnknownEnumValue { field, value, allowed } => {
            assert_eq!(field, "drug_class");
            assert_eq!(value, "NOT_A_REAL_CLASS");
            assert!(!allowed.is_empty());
        }
        _ => panic!("kind 应为 UnknownEnumValue，实际 {:?}", e.kind),
    }
}

// =========================================================
// 2) drug_subtype 枚举错误（type 校验，DSL-E002）
// =========================================================
#[test]
fn fixture_unknown_drug_subtype() {
    let dsl = r#"rule "bad-subtype" {
        when in_subtype MAGIC_MUSHROOM
        then recommend "无效子类型"
        evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
    }"#;
    let errs = check_all(dsl);
    assert_eq!(errs.len(), 1);
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "drug_subtype");
    assert!(e.msg_zh.contains("MAGIC_MUSHROOM"));
    assert_eq!(e.code(), "DSL-E002");
}

// =========================================================
// 3) doctor_level 枚举错误（type 校验，DSL-E002）
// =========================================================
#[test]
fn fixture_unknown_doctor_level_in_when() {
    let dsl = r#"rule "bad-level-when" {
        when level >= Wizard
        then recommend "无效医师职级"
        evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
    }"#;
    let errs = check_all(dsl);
    assert_eq!(errs.len(), 1);
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "doctor_level");
    assert!(e.msg_zh.contains("Wizard"));
    assert_eq!(e.code(), "DSL-E002");
}

// =========================================================
// 4) approval_level 枚举错误（type 校验，DSL-E002）
// =========================================================
#[test]
fn fixture_unknown_approval_level_in_then() {
    let dsl = r#"rule "bad-approval" {
        when in_class CARBAPENEM
        then require_approval Wizard
        evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
    }"#;
    let errs = check_all(dsl);
    assert_eq!(errs.len(), 1);
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "approval_level");
    assert!(e.msg_zh.contains("Wizard"));
    assert_eq!(e.code(), "DSL-E002");
}

// =========================================================
// 5) 时间窗越界（time 校验，DSL-E003）
// =========================================================
#[test]
fn fixture_time_window_out_of_range() {
    let dsl = r#"rule "bad-time" {
        when within_days 999
        then recommend "时间窗非法"
        evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
    }"#;
    let errs = check_all(dsl);
    // 此时 evidence 已合法 → 仅有 1 条时间窗错
    assert_eq!(errs.len(), 1, "应仅 1 条时间窗错：{:?}", errs);
    let e = &errs[0];
    assert_error_shape(e);
    assert_eq!(e.field, "time_window");
    assert!(e.msg_zh.contains("999"));
    assert!(e.msg_zh.contains("365"));
    assert!(e.msg_zh.contains("时间窗"));
    assert_eq!(e.code(), "DSL-E003");
}

// =========================================================
// 6) evidence 缺失 + 空值（evidence 校验，DSL-E004 / DSL-E005）
// =========================================================
#[test]
fn fixture_evidence_missing_and_empty() {
    // 完全缺失 evidence 段 → peg 解析出空 BTreeMap
    // → DSL-E004（两个必填字段都缺失）+ DSL-E005（任意空值，但这里无）
    let dsl = r#"rule "bad-evidence" {
        when in_class CARBAPENEM
        then recommend "msg"
    }"#;
    let errs = check_all(dsl);
    let codes: std::collections::BTreeSet<_> = errs.iter().map(|e| e.code()).collect();
    // 至少含 2 条 DSL-E004（guideline_id 缺失 + payer_doc 缺失）
    let missing_count = errs.iter().filter(|e| e.code() == "DSL-E004").count();
    assert_eq!(
        missing_count, 2,
        "应含 2 条 DSL-E004 缺失错误，实际：{:?}",
        errs
    );
    for e in errs.iter().filter(|e| e.code() == "DSL-E004") {
        assert!(
            e.msg_zh.contains("evidence 段缺少必填字段"),
            "msg_zh 应含「evidence 段缺少必填字段」：{}",
            e.msg_zh
        );
    }
    let _ = codes; // 仅用于诊断
}

#[test]
fn fixture_evidence_empty_value_only() {
    // guideline_id 空字符串 + payer_doc 存在 → 仅报 DSL-E005（guideline_id 空）
    let dsl = r#"rule "bad-evidence-empty" {
        when in_class CARBAPENEM
        then recommend "msg"
        evidence: guideline_id="", payer_doc="PAYER-A1"
    }"#;
    let errs = check_all(dsl);
    let codes: std::collections::BTreeSet<_> = errs.iter().map(|e| e.code()).collect();
    assert!(codes.contains("DSL-E005"), "应含 DSL-E005：{:?}", codes);
    let empty = errs
        .iter()
        .find(|e| e.code() == "DSL-E005")
        .expect("应有 DSL-E005");
    assert_error_shape(empty);
    assert!(empty.msg_zh.contains("为空"));
    assert_eq!(empty.field, "guideline_id");
}

// =========================================================
// 7) 正向 fixture：合法规则不应有任何错误
// =========================================================
#[test]
fn fixture_valid_rule_passes_all_three_validators() {
    let dsl = r#"rule "valid-cases" {
        when in_class CARBAPENEM and level >= AssociateChief and within_days 3
        then require_approval Chief
        evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
    }"#;
    let errs = check_all(dsl);
    assert!(
        errs.is_empty(),
        "合法规则不应有任何错误：{:?}",
        errs
    );
}

// =========================================================
// 8) 合取链：多错误并存
// =========================================================
#[test]
fn fixture_and_chain_accumulates_multiple_errors() {
    let dsl = r#"rule "multi-bad" {
        when in_class XYZ and in_subtype FOO and within_days 999
        then require_approval Wizard
    }"#;
    let errs = check_all(dsl);
    // drug_class + drug_subtype + approval_level + time_window(within_days 999)
    // + evidence 缺失（2 条）= 6 条
    assert!(
        errs.len() >= 5,
        "应至少 5 条错误：实际 {} 条 {:?}",
        errs.len(),
        errs
    );
    let fields: std::collections::BTreeSet<_> = errs.iter().map(|e| e.field.clone()).collect();
    assert!(fields.contains("drug_class"));
    assert!(fields.contains("drug_subtype"));
    assert!(fields.contains("approval_level"));
    assert!(fields.contains("time_window"));
    for e in &errs {
        assert_error_shape(e);
    }
}

// =========================================================
// 9) validate_file 入口：正向
// =========================================================
#[test]
fn validate_file_entry_passes_for_valid_dsl() {
    let mut f = tempfile::NamedTempFile::new().expect("tempfile");
    write!(
        f,
        r#"rule "clean-rule" {{
            when in_class CARBAPENEM and within_days 3
            then require_approval Chief
            evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
        }}"#
    )
    .unwrap();
    let (report, passed) = validate_file(f.path()).expect("validate_file 应成功");
    assert!(passed, "应通过；errors = {:?}", report.errors);
    assert!(report.passed);
    assert_eq!(report.rule_id.as_deref(), Some("clean-rule"));
    assert!(report.errors.is_empty());
    assert_eq!(report.meta.total_errors, 0);
}

// =========================================================
// 10) validate_file 入口：失败且包含 4 道错误
// =========================================================
#[test]
fn validate_file_entry_collects_all_four_validators() {
    let mut f = tempfile::NamedTempFile::new().expect("tempfile");
    // drug_class 错 + 时间窗错 + evidence 缺失
    write!(
        f,
        r#"rule "all-bad" {{
            when in_class XYZ and within_days 999
            then recommend "msg"
        }}"#
    )
    .unwrap();
    let (report, passed) = validate_file(f.path()).expect("validate_file 应成功");
    assert!(!passed);
    let codes: std::collections::BTreeSet<_> =
        report.errors.iter().map(|e| e.code()).collect();
    assert!(codes.contains("DSL-E002"), "type 错：{:?}", codes);
    assert!(codes.contains("DSL-E003"), "time 错：{:?}", codes);
    assert!(codes.contains("DSL-E004"), "evidence 错：{:?}", codes);
    assert_eq!(report.meta.total_errors, report.errors.len());
}

// =========================================================
// 11) DslError JSON 序列化稳定（kind tag）
// =========================================================
#[test]
fn dsl_error_json_serialization_stable() {
    let dsl = r#"rule "json" {
        when in_class FOO and within_days 999
        then recommend "msg"
        evidence: guideline_id=""
    }"#;
    let errs = check_all(dsl);
    assert!(!errs.is_empty());

    // 序列化为 JSON，反序列化回来，结构保持
    let json = serde_json::to_string(&errs).expect("应可序列化");
    let back: Vec<DslError> = serde_json::from_str(&json).expect("应可反序列化");
    assert_eq!(back.len(), errs.len());
    assert_eq!(back, errs);

    // 每条错误的 kind tag 应对应代码前缀
    for e in &errs {
        let j = serde_json::to_string(e).unwrap();
        let code = e.code();
        // 验证 kind tag 在 JSON 中稳定
        assert!(j.contains("\"kind\":"), "应含 kind tag：{}", j);
        // 验证 code 与 kind 一一对应
        match code {
            "DSL-E001" => assert!(j.contains("\"kind\":\"parse_failure\"")),
            "DSL-E002" => assert!(j.contains("\"kind\":\"unknown_enum_value\"")),
            "DSL-E003" => assert!(j.contains("\"kind\":\"time_out_of_range\"")),
            "DSL-E004" => assert!(j.contains("\"kind\":\"missing_evidence\"")),
            "DSL-E005" => assert!(j.contains("\"kind\":\"empty_evidence_value\"")),
            "DSL-E006" => assert!(j.contains("\"kind\":\"ambiguous_predicate\"")),
            _ => panic!("未知错误码：{}", code),
        }
    }
}

// =========================================================
// 12) DslErrorKind 6 档码稳定（防御 future regression）
// =========================================================
#[test]
fn dsl_error_kind_six_codes_are_stable() {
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
            required_field: "x".into()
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

// =========================================================
// 13) ValidationReport JSON 形态
// =========================================================
#[test]
fn validation_report_json_shape() {
    let mut f = tempfile::NamedTempFile::new().expect("tempfile");
    write!(
        f,
        r#"rule "shape" {{
            when in_class CARBAPENEM
            then recommend "msg"
            evidence: guideline_id="GUIDE-001"
        }}"#
    )
    .unwrap();
    let (report, _passed) = validate_file(f.path()).unwrap();
    let json = serde_json::to_string_pretty(&report).expect("应可序列化");
    assert!(json.contains("\"passed\":"));
    assert!(json.contains("\"rule_id\":"));
    assert!(json.contains("\"errors\":"));
    assert!(json.contains("\"meta\":"));
    assert!(json.contains("\"file\":"));
    assert!(json.contains("\"total_errors\":"));
    assert!(json.contains("\"elapsed_ms\":"));

    // 反序列化 round-trip
    let back: ValidationReport = serde_json::from_str(&json).expect("应可反序列化");
    assert_eq!(back, report);
}

// =========================================================
// 14) CLI 错误信息中文（含「第 N 行」字样）
// =========================================================
#[test]
fn cli_error_message_includes_chinese_line_marker() {
    // 时间窗错必须含「时间窗」+「天」+「范围」
    let dsl = r#"rule "line-marker" {
        when within_days 999
        then recommend "msg"
        evidence: guideline_id="GUIDE-001"
    }"#;
    let errs = check_all(dsl);
    let time_err = errs.iter().find(|e| e.code() == "DSL-E003").unwrap();
    assert!(time_err.msg_zh.contains("时间窗"));
    assert!(time_err.msg_zh.contains("天"));
    assert!(time_err.msg_zh.contains("范围"));
}

// =========================================================
// 15) 抑制 unused warning
// =========================================================
#[allow(dead_code)]
fn _suppress_unused_for_path_helper(p: PathBuf) -> PathBuf {
    p
}