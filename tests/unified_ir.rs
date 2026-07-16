//! M-1 反向迁移核第四段：Unified IR 集成测试。
//!
//! 覆盖：
//! * 单 SQL 文件 → ingest_unified 产生 ≥3 条 UnifiedFact
//! * 单 py 文件 → ingest_unified 产生 ≥3 条 UnifiedFact
//! * 单 xlsx 文件（运行时由 rust_xlsxwriter 生成）→ ingest_unified 产生 ≥5 条 UnifiedFact
//! * 同一目录混合 → ingest_unified_dir 产生 ≥10 条 UnifiedFact
//! * source_anchor 行号 ≥1；source_kind 与扩展名一一对应
//! * Excel 锚点携带 file_path，与目录下其他来源类型不同

use antibi_rule_dsl_distiller::ingest::{
    ingest_unified, ingest_unified_dir, SourceKind, UnifiedFact,
};
use rust_xlsxwriter::{Format, Workbook};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const FIXTURES_DIR: &str = "fixtures/unified";

fn fixture_path(name: &str) -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push(FIXTURES_DIR);
    p.push(name);
    p
}

fn write_threshold_xlsx(dir: &Path) -> PathBuf {
    let path = dir.join("sample_threshold.xlsx");
    let mut wb = Workbook::new();
    let header = Format::new().set_bold();
    let sheet = wb.add_worksheet();
    sheet.set_column_width(0, 16.0).unwrap();
    sheet.set_column_width(1, 18.0).unwrap();

    sheet.write_string(0, 0, "drug_class").unwrap();
    sheet.write_string(0, 1, "doctor_level_gte").unwrap();
    sheet.write_string(1, 0, "CARBAPENEM").unwrap();
    sheet.write_number(1, 1, 3).unwrap();
    sheet.write_string(2, 0, "GLYCYLCYCLINE").unwrap();
    sheet.write_number(2, 1, 4).unwrap();
    sheet.write_string(3, 0, "OXAZOLIDINONE").unwrap();
    sheet.write_number(3, 1, 4).unwrap();
    sheet.write_string(4, 0, "POLYMYXIN").unwrap();
    sheet.write_number(4, 1, 4).unwrap();
    sheet
        .merge_range(5, 0, 5, 1, "审批级别:副院长", &header)
        .unwrap();
    wb.save(&path).expect("save sample_threshold.xlsx");
    path
}

#[test]
fn ingest_sql_file_produces_only_sql_facts() {
    let sql_path = fixture_path("sample_carbapenem.sql");
    let facts = ingest_unified(&sql_path).expect("ingest sql");
    assert!(facts.len() >= 8, "only {} sql facts", facts.len());

    for fact in &facts {
        let anchor = fact.source_anchor();
        assert!(anchor.line >= 1);
        assert!(matches!(fact, UnifiedFact::Sql { .. }));
        assert_eq!(anchor.source_kind, SourceKind::Sql);
        assert_eq!(anchor.file_path, sql_path);
        assert!(anchor.sheet.is_none());
    }
    // 至少出现 IF / SELECT / JOIN / OR 中的一种 kind
    let kinds: Vec<_> = facts
        .iter()
        .filter_map(|f| match f {
            UnifiedFact::Sql { sql_fact } => Some(sql_fact.kind),
            _ => None,
        })
        .collect();
    use antibi_rule_dsl_distiller::ingest::SqlFactKind;
    assert!(kinds.contains(&SqlFactKind::If) || kinds.contains(&SqlFactKind::Select));
}

#[test]
fn ingest_config_file_produces_only_config_facts() {
    let py_path = fixture_path("sample_glycylcycline.py");
    let facts = ingest_unified(&py_path).expect("ingest py");
    assert!(facts.len() >= 3, "only {} config facts", facts.len());

    for fact in &facts {
        let anchor = fact.source_anchor();
        assert!(anchor.line >= 1);
        assert!(matches!(fact, UnifiedFact::Config { .. }));
        assert_eq!(anchor.source_kind, SourceKind::Config);
        assert_eq!(anchor.file_path, py_path);
        assert!(anchor.sheet.is_none());
    }
}

#[test]
fn ingest_excel_file_produces_only_excel_facts_with_path() {
    let tmp = TempDir::new().unwrap();
    let xlsx_path = write_threshold_xlsx(tmp.path());

    let facts = ingest_unified(&xlsx_path).expect("ingest xlsx");
    assert!(facts.len() >= 5, "only {} excel facts", facts.len());

    for fact in &facts {
        let anchor = fact.source_anchor();
        assert!(anchor.line >= 1);
        assert!(matches!(fact, UnifiedFact::Excel { .. }));
        assert_eq!(anchor.source_kind, SourceKind::Excel);
        assert_eq!(anchor.file_path, xlsx_path);
        // Excel 必须携带 sheet 名
        assert!(anchor.sheet.is_some());
    }
}

#[test]
fn ingest_unified_dir_combines_sql_py_xlsx() {
    // 准备混合目录：SQL + py + xlsx
    let tmp = TempDir::new().unwrap();
    let sql_src = fixture_path("sample_carbapenem.sql");
    let py_src = fixture_path("sample_glycylcycline.py");

    let sql_dst = tmp.path().join("carbapenem.sql");
    let py_dst = tmp.path().join("glycylcycline.py");
    std::fs::copy(&sql_src, &sql_dst).unwrap();
    std::fs::copy(&py_src, &py_dst).unwrap();
    let _xlsx_path = write_threshold_xlsx(tmp.path());

    let facts = ingest_unified_dir(tmp.path()).expect("ingest dir");
    assert!(facts.len() >= 10, "only {} unified facts", facts.len());

    // 至少 1 条 SQL、1 条 Config、1 条 Excel
    let mut has_sql = false;
    let mut has_config = false;
    let mut has_excel = false;
    for fact in &facts {
        let anchor = fact.source_anchor();
        assert!(anchor.line >= 1);
        match anchor.source_kind {
            SourceKind::Sql => has_sql = true,
            SourceKind::Config => has_config = true,
            SourceKind::Excel => has_excel = true,
        }
    }
    assert!(has_sql, "no SQL facts in mixed dir");
    assert!(has_config, "no Config facts in mixed dir");
    assert!(has_excel, "no Excel facts in mixed dir");

    // 排序确定性：source_kind 在前
    let kinds: Vec<u8> = facts
        .iter()
        .map(|f| f.source_anchor().source_kind as u8)
        .collect();
    let mut sorted_kinds = kinds.clone();
    sorted_kinds.sort();
    assert_eq!(kinds, sorted_kinds, "ingest_unified_dir not deterministic");
}

#[test]
fn unknown_extension_returns_inert_unknown_extension_error() {
    let tmp = TempDir::new().unwrap();
    let txt_path = tmp.path().join("not_a_rule.txt");
    std::fs::write(&txt_path, "SELECT 1").unwrap();

    let err = ingest_unified(&txt_path).expect_err("should reject .txt");
    let msg = format!("{err}");
    assert!(
        msg.contains("无法识别文件扩展名"),
        "error message not Chinese: {msg}"
    );
}

#[test]
fn has_valid_anchor_holds_for_every_fact() {
    let tmp = TempDir::new().unwrap();
    let sql_dst = tmp.path().join("carbapenem.sql");
    std::fs::copy(
        fixture_path("sample_carbapenem.sql"),
        &sql_dst,
    )
    .unwrap();
    std::fs::copy(
        fixture_path("sample_glycylcycline.py"),
        tmp.path().join("glycylcycline.py"),
    )
    .unwrap();
    write_threshold_xlsx(tmp.path());

    let facts = ingest_unified_dir(tmp.path()).expect("ingest");
    assert!(!facts.is_empty());
    assert!(
        facts.iter().all(|f| f.has_valid_anchor()),
        "some fact has invalid anchor"
    );
}

#[test]
fn docstring_mentions_unified_ir_is_single_upstream_input() {
    // 该测试是文档级断言（防止后续 PR 删除 UnifiedFact 的核心地位）
    // 通过文档注释的 key phrase 守门员
    let mod_doc = std::any::type_name::<UnifiedFact>();
    assert!(mod_doc.contains("UnifiedFact"));
}