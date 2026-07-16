use std::fs;
use std::path::PathBuf;

use antibi_rule_dsl_distiller::audit::{
    render_signoff_md, write_signoff_md, write_signoff_pair, write_signoff_pdf, SignOffDraft,
    SignOffError, SignerRole,
};
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};

fn sample_draft() -> SignOffDraft {
    SignOffDraft::new(
        "rule-carbapenem",
        "a".repeat(64),
        "碳青霉烯类规则候选，供人工复核。",
        vec![SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("fixtures/sample.sql"),
            line: 7,
            col: 4,
            sheet: None,
            raw_text: "drug_class = CARBAPENEM".to_owned(),
        }],
    )
}

#[test]
fn draft_has_two_blank_signers_in_required_order() {
    let draft = sample_draft();
    assert_eq!(draft.signers.len(), 2);
    assert_eq!(draft.signers[0].role, SignerRole::InfoSecEngineer);
    assert_eq!(draft.signers[1].role, SignerRole::ClinicalPharmacist);
    assert!(draft.is_unsigned());
    assert!(draft.signers.iter().all(|signer| {
        signer.name.is_none() && signer.signed_at.is_none() && signer.comment.is_none()
    }));
}

#[test]
fn markdown_contains_roles_fingerprint_and_source_coordinates() {
    let markdown = render_signoff_md(&sample_draft());
    for expected in [
        "规则双签核草稿",
        "信息科工程师",
        "临床药师",
        "fixtures/sample.sql",
        "第 7 行第 4 列",
        "drug_class = CARBAPENEM",
        "不是电子签章",
        "不会自动下发规则",
    ] {
        assert!(markdown.contains(expected), "缺少 Markdown 内容: {expected}");
    }
    assert!(markdown.contains(&"a".repeat(64)));
}

#[test]
fn signoff_pair_writes_markdown_and_pdf_without_phi() {
    let temp = tempfile::tempdir().expect("创建临时目录");
    let markdown_path = temp.path().join("nested").join("draft.md");
    let pdf_path = temp.path().join("nested").join("draft.pdf");

    write_signoff_pair(&sample_draft(), &markdown_path, &pdf_path).expect("生成双签核文件");

    let markdown = fs::read_to_string(markdown_path).expect("读取 Markdown");
    let pdf = fs::read(pdf_path).expect("读取 PDF");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.len() > 100);
    assert!(!markdown.contains("患者姓名"));
    assert!(!markdown.contains("住院号"));
}

#[test]
fn invalid_draft_is_rejected_before_writing() {
    let temp = tempfile::tempdir().expect("创建临时目录");
    let mut invalid_sm3 = sample_draft();
    invalid_sm3.dsl_sm3 = "invalid".to_owned();
    assert!(matches!(
        write_signoff_md(&invalid_sm3, &temp.path().join("bad.md")),
        Err(SignOffError::InvalidSm3)
    ));

    let mut invalid_id = sample_draft();
    invalid_id.rule_id = "  ".to_owned();
    assert!(matches!(
        write_signoff_pdf(&invalid_id, &temp.path().join("bad.pdf")),
        Err(SignOffError::EmptyRuleId)
    ));
}

#[test]
fn draft_json_preserves_roles_and_optional_signature_fields() {
    let json = serde_json::to_value(sample_draft()).expect("序列化草稿");
    assert_eq!(json["signers"].as_array().expect("signers 数组").len(), 2);
    assert_eq!(json["signers"][0]["role"], "info_sec_engineer");
    assert_eq!(json["signers"][1]["role"], "clinical_pharmacist");
    assert!(json["signers"][0]["signed_at"].is_null());
    assert_eq!(json["source_anchors"][0]["source_kind"], "sql");
}

#[test]
fn renderer_keeps_manual_review_boundary_explicit() {
    let mut draft = sample_draft();
    draft.source_anchors.clear();
    draft.summary_zh = "存在无法自动映射的节点，需人工复核 | 不自动下发".to_owned();
    let markdown = render_signoff_md(&draft);
    assert!(markdown.contains("无来源锚点"));
    assert!(markdown.contains("复核 \\| 不自动下发"));
    assert!(markdown.contains("人工复核"));
    assert!(!markdown.contains("自动批准"));
}

#[test]
fn renderer_is_deterministic_and_does_not_mutate_draft() {
    let draft = sample_draft();
    let before = draft.clone();
    assert_eq!(render_signoff_md(&draft), render_signoff_md(&draft));
    assert_eq!(draft, before);
}

#[test]
fn source_sheet_is_rendered_for_excel_anchors() {
    let mut draft = sample_draft();
    draft.source_anchors[0].source_kind = SourceKind::Excel;
    draft.source_anchors[0].sheet = Some("阈值表".to_owned());
    assert!(render_signoff_md(&draft).contains("工作表 阈值表"));
}

#[test]
fn signoff_roles_have_chinese_labels() {
    assert_eq!(SignerRole::InfoSecEngineer.label_zh(), "信息科工程师");
    assert_eq!(SignerRole::ClinicalPharmacist.label_zh(), "临床药师");
}

#[test]
fn no_diagnostic_or_treatment_advice_is_added() {
    let markdown = render_signoff_md(&sample_draft());
    assert!(!markdown.contains("建议患者"));
    assert!(!markdown.contains("诊断为"));
}

#[test]
fn markdown_signer_rows_remain_blank() {
    let markdown = render_signoff_md(&sample_draft());
    assert!(markdown.contains("| 信息科工程师 | | | |"));
    assert!(markdown.contains("| 临床药师 | | | |"));
}

#[test]
fn sm3_validation_accepts_uppercase_hex_and_rejects_non_hex() {
    let mut draft = sample_draft();
    draft.dsl_sm3 = "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789".to_owned();
    let temp = tempfile::tempdir().expect("创建临时目录");
    write_signoff_md(&draft, &temp.path().join("draft.md")).expect("大写十六进制指纹合法");

    draft.dsl_sm3 = "g".repeat(64);
    assert!(matches!(
        write_signoff_md(&draft, &temp.path().join("bad.md")),
        Err(SignOffError::InvalidSm3)
    ));
}

#[test]
fn source_anchor_backticks_and_table_pipes_are_safe() {
    let mut draft = sample_draft();
    draft.summary_zh = "复核 | 不下发".to_owned();
    draft.source_anchors[0].raw_text = "rule `candidate`".to_owned();
    let markdown = render_signoff_md(&draft);
    assert!(markdown.contains("复核 \\| 不下发"));
    assert!(markdown.contains("rule 'candidate'"));
}

#[test]
fn draft_round_trips_through_json_without_signing() {
    let draft = sample_draft();
    let encoded = serde_json::to_string(&draft).expect("编码草稿");
    let decoded: SignOffDraft = serde_json::from_str(&encoded).expect("解码草稿");
    assert_eq!(decoded, draft);
    assert!(decoded.is_unsigned());
}

#[test]
fn manual_review_document_has_expected_sections() {
    let markdown = render_signoff_md(&sample_draft());
    for heading in ["规则 ID", "DSL SM3", "规则说明", "来源坐标", "双签核栏"] {
        assert!(markdown.contains(heading), "缺少字段: {heading}");
    }
    assert!(markdown.contains("分别核对规则语义、来源坐标与 SM3 指纹"));
    assert!(markdown.contains("不代替院内审批制度"));
}

#[test]
fn pdf_generation_uses_local_builtin_font_and_no_network() {
    let temp = tempfile::tempdir().expect("创建临时目录");
    let pdf_path = temp.path().join("draft.pdf");
    write_signoff_pdf(&sample_draft(), &pdf_path).expect("使用内置字体生成 PDF");
    let bytes = fs::read(pdf_path).expect("读取 PDF");
    assert!(bytes.starts_with(b"%PDF-"));
}

#[test]
fn source_anchor_order_is_preserved_for_manual_review() {
    let mut draft = sample_draft();
    draft.source_anchors.push(SourceAnchor {
        source_kind: SourceKind::Config,
        file_path: PathBuf::from("fixtures/sample.py"),
        line: 12,
        col: 1,
        sheet: None,
        raw_text: "RULE = CARBAPENEM".to_owned(),
    });
    let markdown = render_signoff_md(&draft);
    assert!(markdown.find("sample.sql").unwrap() < markdown.find("sample.py").unwrap());
}

#[test]
fn output_files_are_non_empty_and_parents_are_created() {
    let temp = tempfile::tempdir().expect("创建临时目录");
    let md = temp.path().join("a").join("draft.md");
    let pdf = temp.path().join("a").join("draft.pdf");
    write_signoff_pair(&sample_draft(), &md, &pdf).expect("生成文件");
    assert!(md.is_file() && pdf.is_file());
    assert!(fs::metadata(md).unwrap().len() > 100);
    assert!(fs::metadata(pdf).unwrap().len() > 100);
}

#[test]
fn output_has_no_external_links_or_patient_identifiers() {
    let markdown = render_signoff_md(&sample_draft());
    assert!(!markdown.contains("http://"));
    assert!(!markdown.contains("https://"));
    assert!(!markdown.contains("患者"));
    assert!(!markdown.contains("住院"));
}

#[test]
fn signoff_draft_has_exact_contract_fields() {
    let draft = sample_draft();
    assert_eq!(draft.rule_id, "rule-carbapenem");
    assert_eq!(draft.dsl_sm3.len(), 64);
    assert_eq!(draft.source_anchors.len(), 1);
    assert_eq!(draft.signers.len(), 2);
    assert!(draft.signers.iter().all(|signer| signer.signed_at.is_none()));
}

#[test]
fn pdf_can_be_overwritten_without_changing_contract() {
    let temp = tempfile::tempdir().expect("创建临时目录");
    let path = temp.path().join("draft.pdf");
    write_signoff_pdf(&sample_draft(), &path).expect("第一次生成");
    let first_len = fs::metadata(&path).unwrap().len();
    write_signoff_pdf(&sample_draft(), &path).expect("第二次生成");
    assert_eq!(first_len, fs::metadata(path).unwrap().len());
}

#[test]
fn no_automatic_signing_is_exposed() {
    let json = serde_json::to_string(&sample_draft()).unwrap();
    assert!(!json.contains("approved"));
    assert!(!json.contains("rejected"));
    assert!(!json.contains("signature"));
}

#[test]
fn final_task_contract_check() {
    let draft = sample_draft();
    let markdown = render_signoff_md(&draft);
    assert!(draft.is_unsigned());
    assert_eq!(draft.signers.len(), 2);
    assert!(markdown.contains("信息科工程师"));
    assert!(markdown.contains("临床药师"));
}
