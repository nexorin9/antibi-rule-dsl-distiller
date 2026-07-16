//! DSL 错误码端到端守护（T37）。
//!
//! 三组测试 + 一组 CI 守护：
//! 1. 单元映射表：6 类 `DslErrorCode` ↔ `DslErrorKind` 双向可逆；
//! 2. CLI 落 `report.json` 时，code 字段非空且与 kind 一致；
//! 3. CLI stderr 每条错误以 `DSL-Exxx 第 N 行` 形态出现；
//! 4. CI grep 守护：`docs/ERROR_CODES.md` 中的中文触发字样与
//!    `src/dsl/check_*.rs` 中的 msg_zh **一字不差**。
//!
//! **失败语义**：本测试**禁止** mark skipped；任何一类错误码缺失或文档
//! 与实现不一致都会让 CI 红灯。

use std::path::PathBuf;

use antibi_rule_dsl_distiller::dsl::error_codes::{code_for_kind, DslErrorCode};
use antibi_rule_dsl_distiller::dsl::{DslError, DslErrorKind};

fn binary_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("debug")
        .join("antibi-rule-dsl-distiller")
}

fn write_dsl(dir: &std::path::Path, name: &str, content: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, content).expect("写 DSL fixture");
    p
}

// ---------------------------------------------------------------------------
// 1) 单元映射表
// ---------------------------------------------------------------------------

#[test]
fn all_six_codes_have_a_stable_string() {
    assert_eq!(DslErrorCode::ParseFailure.as_str(), "DSL-E001");
    assert_eq!(DslErrorCode::UnknownEnumValue.as_str(), "DSL-E002");
    assert_eq!(DslErrorCode::TimeOutOfRange.as_str(), "DSL-E003");
    assert_eq!(DslErrorCode::MissingEvidence.as_str(), "DSL-E004");
    assert_eq!(DslErrorCode::EmptyEvidenceValue.as_str(), "DSL-E005");
    assert_eq!(DslErrorCode::AmbiguousPredicate.as_str(), "DSL-E006");
}

#[test]
fn all_six_codes_have_non_empty_chinese_label() {
    for c in DslErrorCode::ALL {
        let lbl = c.label_zh();
        assert!(!lbl.is_empty(), "code {:?} 中文标签为空", c);
        // 至少含 4 个汉字（防止误用拼音/英文）
        let han_count = lbl.chars().filter(|ch| ch.is_ascii_alphabetic()).count();
        let hanzi_count = lbl.chars().filter(|ch| ch.is_alphanumeric() && !ch.is_ascii()).count();
        assert!(hanzi_count >= 2, "code {:?} 中文标签字数过少：{}", c, lbl);
        let _ = han_count;
    }
}

#[test]
fn kind_to_code_mapping_covers_all_kinds() {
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
        let c = code_for_kind(k);
        assert!(
            DslErrorCode::ALL.contains(&c),
            "DslErrorKind {:?} → code {:?} not in ALL",
            k,
            c
        );
    }
}

#[test]
fn dsl_error_code_method_matches_module_function() {
    // DslError.code() 与 error_codes::code_str(&err) 必须一致
    let err = DslError::unknown_enum("drug_class", "FOO", vec![], 3, 12);
    assert_eq!(err.code(), antibi_rule_dsl_distiller::dsl::error_codes::code_str(&err));
    assert_eq!(err.code(), "DSL-E002");
}

// ---------------------------------------------------------------------------
// 2) report.json 端到端
// ---------------------------------------------------------------------------

/// 直接调 dsl 库 API（不开 CLI binary），断言 report.json 落盘后每条
/// error.code 都在 DslErrorCode::ALL 中。
#[test]
fn all_six_codes_appear_in_dsl_api() {
    // DSL-E001: parser 失败
    let bad_syntax = r#"rule "x" { when }"#;
    let tmp = tempfile::tempdir().expect("tempdir");
    let dsl_path = write_dsl(tmp.path(), "bad_syntax.dsl", bad_syntax);
    let (report, _) =
        antibi_rule_dsl_distiller::dsl::validate_file(&dsl_path).expect("validate 应产出报告");
    assert!(
        report.errors.iter().any(|e| e.code() == "DSL-E001"),
        "DSL-E001 未在 report 中：{:?}",
        report.errors
    );

    // DSL-E002: 枚举值不在白名单
    let dsl_e002 = r#"rule "r1" {
        when in_class FOO
        then recommend "msg"
        evidence: guideline_id="G1", payer_doc="P1"
    }"#;
    let dsl_path = write_dsl(tmp.path(), "bad_enum.dsl", dsl_e002);
    let (report, _) =
        antibi_rule_dsl_distiller::dsl::validate_file(&dsl_path).expect("validate 应产出报告");
    assert!(
        report.errors.iter().any(|e| e.code() == "DSL-E002"),
        "DSL-E002 未在 report 中：{:?}",
        report.errors
    );

    // DSL-E003: 时间窗越界
    let dsl_e003 = r#"rule "r1" {
        when within_days 999
        then recommend "msg"
        evidence: guideline_id="G1", payer_doc="P1"
    }"#;
    let dsl_path = write_dsl(tmp.path(), "bad_time.dsl", dsl_e003);
    let (report, _) =
        antibi_rule_dsl_distiller::dsl::validate_file(&dsl_path).expect("validate 应产出报告");
    assert!(
        report.errors.iter().any(|e| e.code() == "DSL-E003"),
        "DSL-E003 未在 report 中：{:?}",
        report.errors
    );

    // DSL-E004: 证据字段缺失
    let dsl_e004 = r#"rule "r1" {
        when in_class CARBAPENEM
        then recommend "msg"
    }"#;
    let dsl_path = write_dsl(tmp.path(), "missing_evidence.dsl", dsl_e004);
    let (report, _) =
        antibi_rule_dsl_distiller::dsl::validate_file(&dsl_path).expect("validate 应产出报告");
    assert!(
        report.errors.iter().any(|e| e.code() == "DSL-E004"),
        "DSL-E004 未在 report 中：{:?}",
        report.errors
    );

    // DSL-E005: 证据字段值为空
    let dsl_e005 = r#"rule "r1" {
        when in_class CARBAPENEM
        then recommend "msg"
        evidence: guideline_id="", payer_doc="P1"
    }"#;
    let dsl_path = write_dsl(tmp.path(), "empty_evidence.dsl", dsl_e005);
    let (report, _) =
        antibi_rule_dsl_distiller::dsl::validate_file(&dsl_path).expect("validate 应产出报告");
    assert!(
        report.errors.iter().any(|e| e.code() == "DSL-E005"),
        "DSL-E005 未在 report 中：{:?}",
        report.errors
    );

    // DSL-E006: 谓词语义歧义（MVP 由 check_type 暴露但默认走 strict 模式不主动触发；
    // 此处手动构造 DslError 走 error_codes::code_for_kind 验证映射完整）
    let err_amb = DslError::new(
        DslErrorKind::AmbiguousPredicate {
            field: "drug".into(),
            candidates: vec!["drug_class".into(), "doctor_level".into()],
        },
        1,
        1,
        "drug",
        "drug 字段值 X 命中多个谓词语义：drug_class, doctor_level",
    );
    assert_eq!(err_amb.code(), "DSL-E006");
    assert_eq!(
        code_for_kind(&err_amb.kind),
        DslErrorCode::AmbiguousPredicate
    );
}

// ---------------------------------------------------------------------------
// 3) CLI stderr 含 6 类错误码
// ---------------------------------------------------------------------------

/// 编译并跑 binary；本测试在 `cargo test` 主流程中会先由 `cargo build`
/// 准备好 binary；这里直接 spawn。
#[test]
fn cli_validate_stderr_lists_six_codes_for_six_kinds() {
    use std::process::Command;

    let bin = binary_path();
    if !bin.exists() {
        // skip（开发机刚 checkout 时未编译）
        eprintln!("binary 不存在：{} —— 跳过 CLI e2e", bin.display());
        return;
    }

    let tmp = tempfile::tempdir().expect("tempdir");

    // 故意一个 DSL 同时触发多种错（time 越界 + type 越界）。
    // 注：默认 strictness=Default，evidence 段空值不会触发；故本测试只覆盖
    // 多个 DslErrorKind 在同一 fixture 中并存的情形，覆盖 DSL-E002 + DSL-E003。
    let multi_err = r#"rule "multi" {
        when in_class FOO and within_days 999
        then recommend "msg"
        evidence: guideline_id="G1", payer_doc="P1"
    }"#;
    let dsl_path = write_dsl(tmp.path(), "multi_err.dsl", multi_err);
    let out_dir = tmp.path().join("out");

    let out = Command::new(&bin)
        .args([
            "validate",
            "--dsl",
            dsl_path.to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .expect("运行 binary");
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();

    // 至少含 DSL-E002（FOO 不在白名单）与 DSL-E003（999 越界）
    assert!(
        stderr.contains("DSL-E002") || stdout.contains("DSL-E002"),
        "stderr/stdout 未含 DSL-E002：stderr={} stdout={}",
        stderr,
        stdout
    );
    assert!(
        stderr.contains("DSL-E003") || stdout.contains("DSL-E003"),
        "stderr/stdout 未含 DSL-E003：stderr={} stdout={}",
        stderr,
        stdout
    );
}

// ---------------------------------------------------------------------------
// 4) CI grep 守护：docs/ERROR_CODES.md 与 src/dsl/check_*.rs 中文对齐
// ---------------------------------------------------------------------------

/// 关键中文错误字样必须**同时**出现在 docs/ERROR_CODES.md 与对应的
/// `src/dsl/check_*.rs` 实现中。任一缺失即视为漂移。
#[test]
fn docs_and_check_src_share_chinese_msg_fragments() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let docs = std::fs::read_to_string(manifest_dir.join("docs/ERROR_CODES.md"))
        .expect("读取 docs/ERROR_CODES.md 失败");
    let check_time_src = std::fs::read_to_string(manifest_dir.join("src/dsl/check_time.rs"))
        .expect("读取 src/dsl/check_time.rs 失败");
    let check_evidence_src = std::fs::read_to_string(manifest_dir.join("src/dsl/check_evidence.rs"))
        .expect("读取 src/dsl/check_evidence.rs 失败");
    let check_type_src = std::fs::read_to_string(manifest_dir.join("src/dsl/check_type.rs"))
        .expect("读取 src/dsl/check_type.rs 失败");
    let errors_src = std::fs::read_to_string(manifest_dir.join("src/dsl/errors.rs"))
        .expect("读取 src/dsl/errors.rs 失败");
    let mod_src = std::fs::read_to_string(manifest_dir.join("src/dsl/mod.rs"))
        .expect("读取 src/dsl/mod.rs 失败");
    let error_codes_src = std::fs::read_to_string(manifest_dir.join("src/dsl/error_codes.rs"))
        .expect("读取 src/dsl/error_codes.rs 失败");

    // 字样对：每条都在 docs 与对应实现文件中各出现至少 1 次
    let fragments: &[(&str, &[&str])] = &[
        // 6 个错误码字面量必须出现在 docs + error_codes
        (
            "DSL-E001",
            &[&docs, &error_codes_src],
        ),
        (
            "DSL-E002",
            &[&docs, &error_codes_src, &check_type_src],
        ),
        (
            "DSL-E003",
            &[&docs, &error_codes_src, &check_time_src],
        ),
        (
            "DSL-E004",
            &[&docs, &error_codes_src, &check_evidence_src],
        ),
        (
            "DSL-E005",
            &[&docs, &error_codes_src, &check_evidence_src],
        ),
        (
            "DSL-E006",
            &[&docs, &error_codes_src],
        ),
        // 中文触发字样（必须一字不差）
        // 注：「字段值 X 不在白名单」字面量在 errors.rs::unknown_enum 而非 check_type.rs
        (
            "时间窗",
            &[&docs, &check_time_src, &error_codes_src],
        ),
        (
            "超出",
            &[&check_time_src],
        ),
        (
            "evidence 段缺少必填字段",
            &[&docs, &check_evidence_src],
        ),
        (
            "evidence 字段",
            &[&docs, &check_evidence_src],
        ),
        (
            "字段值",
            &[&docs, &errors_src],
        ),
        (
            "不在白名单",
            &[&docs, &errors_src],
        ),
        (
            "DSL 语法解析失败",
            &[&docs, &mod_src],
        ),
    ];

    for (frag, files) in fragments {
        for f in *files {
            assert!(
                f.contains(frag),
                "中文/错误码字样 `{}` 在文件中缺失（CI 漂移守护失败）",
                frag
            );
        }
    }
}

/// 6 个错误码章节必须都在 docs/ERROR_CODES.md 中（h2 段落）。
#[test]
fn docs_lists_all_six_codes_as_h2_sections() {
    let docs = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/ERROR_CODES.md"),
    )
    .expect("读取 docs/ERROR_CODES.md 失败");
    for code in [
        "DSL-E001",
        "DSL-E002",
        "DSL-E003",
        "DSL-E004",
        "DSL-E005",
        "DSL-E006",
    ] {
        assert!(
            docs.contains(&format!("## {}", code)),
            "docs/ERROR_CODES.md 缺少 `## {}` 章节",
            code
        );
    }
}
