//! T35 — 证据引用四维矩阵与 `distill --explain` 集成测试。

use std::path::PathBuf;

use antibi_rule_dsl_distiller::dsl::parse_dsl;
use antibi_rule_dsl_distiller::output::{
    render_matrix, write_evidence_md, ConflictDimension, EvidenceMatrix,
};
use assert_cmd::Command;

fn parse_matrix(dsl: &str) -> EvidenceMatrix {
    let ast = parse_dsl(dsl).expect("证据 fixture 应能解析");
    EvidenceMatrix::from_ast(&ast)
}

#[test]
fn five_dsl_fixtures_render_four_dimension_matrix_and_conflicts() {
    let fixtures = [
        r#"rule "rule-complete" {
            when in_class CARBAPENEM
            then require_approval AssociateChief
            evidence: guideline_id="GUIDE-A", guideline_version="2026-v1", payer_doc="PAYER-A", approval_level="associate_chief", evidence_level="A"
        }"#,
        r#"rule "rule-time-conflict" {
            when in_class GLYCOPEPTIDE
            then recommend "仅供人工复核"
            evidence: guideline_id="GUIDE-B", guideline_version="2025-v2", payer_doc="PAYER-B", effective_date="2025-01", payer_effective_date="2026-01", approval_level="chief", evidence_level="B"
        }"#,
        r#"rule "rule-approval-conflict" {
            when in_class POLYMYXIN
            then require_approval Chief
            evidence: guideline_id="GUIDE-C", guideline_version="2026-v1", payer_doc="PAYER-C", approval_level="associate_chief", payer_approval_level="chief", evidence_level="A"
        }"#,
        r#"rule "rule-evidence-conflict" {
            when in_class OXAZOLIDINONE
            then recommend "仅供人工复核"
            evidence: guideline_id="GUIDE-D", guideline_version="2026-v3", payer_doc="PAYER-D", approval_level="attending", evidence_level="A", payer_evidence_level="C"
        }"#,
        r#"rule "rule-payer-only" {
            when in_class QUINOLONE
            then recommend "仅供人工复核"
            evidence: payer_doc="PAYER-E", payer_approval_level="attending"
        }"#,
    ];

    let matrices: Vec<_> = fixtures.iter().map(|dsl| parse_matrix(dsl)).collect();
    assert_eq!(matrices.len(), 5);
    assert_eq!(matrices[0].approval_level, "associate_chief");
    assert_eq!(matrices[0].guideline_version, "2026-v1");
    assert_eq!(matrices[1].conflicts[0].dimension, ConflictDimension::Time);
    assert_eq!(
        matrices[2].conflicts[0].dimension,
        ConflictDimension::ApprovalLevel
    );
    assert_eq!(
        matrices[3].conflicts[0].dimension,
        ConflictDimension::EvidenceLevel
    );
    assert!(matrices[4].guideline_id.contains("待人工补录"));

    let conflicts: Vec<_> = matrices
        .iter()
        .flat_map(|matrix| matrix.conflicts.iter())
        .collect();
    assert_eq!(conflicts.len(), 3);
    for conflict in conflicts {
        assert!(conflict.hint_zh.chars().count() >= 8);
    }

    let markdown = render_matrix(&matrices);
    for heading in ["规则编号", "指南", "医保", "审批", "等级", "冲突"] {
        assert!(markdown.contains(heading));
    }
    assert!(markdown.contains("系统不自动裁定"));
    assert!(markdown.contains("rule-time-conflict"));
}

#[test]
fn write_evidence_md_uses_rule_id_and_preserves_manual_review_boundary() {
    let matrix = parse_matrix(
        r#"rule "rule-write" {
            when in_class CARBAPENEM
            then require_approval AssociateChief
            evidence: guideline_id="GUIDE-W", payer_doc="PAYER-W", approval_level="associate_chief", payer_approval_level="chief"
        }"#,
    );
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = write_evidence_md(&matrix, tmp.path()).expect("证据矩阵应落盘");
    assert!(path.ends_with("rule-write.evidence.md"));
    let body = std::fs::read_to_string(path).expect("证据矩阵应可读");
    assert!(body.contains("临床药师与医保办人工签核"));
    assert!(body.contains("审批级别"));
}

#[test]
fn distill_explain_writes_natural_and_evidence_outputs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let tmp = tempfile::tempdir().expect("tempdir");
    Command::cargo_bin("antibi-rule-dsl-distiller")
        .expect("binary")
        .args([
            "distill",
            "--input-dir",
            root.join("fixtures/sample").to_str().unwrap(),
            "--out-dir",
            tmp.path().to_str().unwrap(),
            "--explain",
        ])
        .assert()
        .success();

    let names: Vec<_> = std::fs::read_dir(tmp.path())
        .expect("输出目录应可读")
        .map(|entry| entry.expect("dir entry").file_name().to_string_lossy().into_owned())
        .collect();
    let natural_count = names
        .iter()
        .filter(|name| name.ends_with(".natural.md"))
        .count();
    let evidence_count = names
        .iter()
        .filter(|name| name.ends_with(".evidence.md"))
        .count();
    assert!(natural_count >= 1, "--explain 应生成自然语言说明");
    assert_eq!(evidence_count, natural_count, "每条说明应有一份证据矩阵");
}
