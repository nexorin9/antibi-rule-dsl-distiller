//! T09 集成测试：Rule skeleton 聚合启发式。
//!
//! 3 段 fixture：
//! - `fixtures/skeleton_group/normal.sql` —— 1 段规则片段正常；
//!   期望产出 1 个 RuleSkeleton。
//! - `fixtures/skeleton_group/dynamic.sql` —— 1 段含动态 SQL；
//!   期望 unmapped_notes 非空（含 `DynamicSql`）。
//! - `fixtures/skeleton_group/formula.xlsx`（运行时由 rust_xlsxwriter
//!   生成）—— 含合并公式；期望 unmapped_notes 非空（含 `ExcelFormula`）。
//!
//! 与 lib 单测互补：单测覆盖启发式参数；集成测试覆盖真实 fixture。

use std::path::PathBuf;

use antibi_rule_dsl_distiller::domain::{
    DrugClass, PredicateKind, UnmappedNote, UnmappedReason,
};
use antibi_rule_dsl_distiller::ingest::{
    group_into_skeletons, identify_all_predicates, ingest_unified, SourceKind, UnifiedFact,
};

fn normal_sql_path() -> PathBuf {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    PathBuf::from(manifest_dir)
        .join("fixtures")
        .join("skeleton_group")
        .join("normal.sql")
}

fn dynamic_sql_path() -> PathBuf {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    PathBuf::from(manifest_dir)
        .join("fixtures")
        .join("skeleton_group")
        .join("dynamic.sql")
}

#[test]
fn normal_sql_fixture_produces_one_skeleton_with_multiple_predicates() {
    let facts = ingest_unified(&normal_sql_path()).expect("ingest normal.sql");
    assert!(!facts.is_empty(), "expected facts from normal.sql");

    let predicates = identify_all_predicates(&facts);
    let groups = group_into_skeletons(predicates.clone(), &facts);

    assert_eq!(
        groups.len(),
        1,
        "normal.sql 行号差 ≤5：应产出 1 个骨架，实际 {} 个",
        groups.len()
    );

    // 至少识别出 4 类谓词族中的几种（drug_class + doctor + dose + route）
    let kinds: std::collections::HashSet<PredicateKind> =
        groups[0].predicates.iter().map(|p| p.kind).collect();
    assert!(kinds.contains(&PredicateKind::DrugClass));
    assert!(
        kinds.contains(&PredicateKind::DoctorLevel)
            || kinds.contains(&PredicateKind::Dose)
            || kinds.contains(&PredicateKind::Route),
        "normal.sql 至少识别 doctor/dose/route 之一"
    );

    // 正常 fixture 不应有 unmapped note
    assert!(
        groups.iter().all(|s| s.unmapped_notes.is_empty()),
        "normal.sql 不应触发 unmapped"
    );

    // 骨架 ID 格式校验
    let id = &groups[0].skeleton_id;
    assert!(id.starts_with("skel-sql-"));
    // 末段必须是 2 位十进制 predicate_count
    let parts: Vec<&str> = id.rsplitn(2, '-').collect();
    assert_eq!(parts.len(), 2, "skeleton_id 必须含 ≥1 个 '-'");
    let count_str = parts[0];
    assert_eq!(
        count_str.len(),
        2,
        "skeleton_id 末段必须是 2 位 zero-padded"
    );
    let count_num: usize = count_str.parse().expect("count parse");
    assert_eq!(count_num, groups[0].predicate_count());
}

#[test]
fn dynamic_sql_fixture_produces_unmapped_notes() {
    let facts = ingest_unified(&dynamic_sql_path()).expect("ingest dynamic.sql");
    assert!(!facts.is_empty(), "expected facts from dynamic.sql");

    let predicates = identify_all_predicates(&facts);
    let groups = group_into_skeletons(predicates.clone(), &facts);

    let has_dynamic_note = groups.iter().any(|s| {
        s.unmapped_notes
            .iter()
            .any(|n: &UnmappedNote| matches!(n.reason, UnmappedReason::DynamicSql))
    });
    assert!(
        has_dynamic_note,
        "dynamic.sql 应触发至少 1 条 DynamicSql unmapped note"
    );

    // hint_zh 应为非空中文
    let hints: Vec<String> = groups
        .iter()
        .flat_map(|s| s.unmapped_notes.iter().map(|n| n.hint_zh.clone()))
        .collect();
    assert!(!hints.is_empty());
    for h in &hints {
        assert!(h.chars().count() >= 8, "hint_zh 应 ≥ 8 汉字，实际 '{}'", h);
        assert!(
            h.contains("动态") || h.contains("EXEC") || h.contains("模板"),
            "hint_zh 应含中文术语，实际 '{}'",
            h
        );
    }
}

#[test]
fn excel_formula_fixture_produces_unmapped_notes() {
    // 运行时用 rust_xlsxwriter 写一个含公式的脱敏 xlsx fixture
    let dir = tempfile::tempdir().expect("tempdir");
    let xlsx_path = dir.path().join("formula.xlsx");
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let sheet = wb.add_worksheet();
        sheet.set_name("Rules").expect("set sheet name");
        // 5 行：表头 + 3 行阈值 + 1 行含公式
        sheet
            .write_string(0, 0, "drug_class")
            .expect("write header 0,0");
        sheet.write_string(0, 1, "dose_value").expect("write header 0,1");
        sheet
            .write_string(1, 0, "CARBAPENEM")
            .expect("write A2");
        sheet.write_number(1, 1, 1000.0).expect("write B2");
        sheet
            .write_string(2, 0, "GLYCYLCYCLINE")
            .expect("write A3");
        sheet.write_number(2, 1, 500.0).expect("write B3");
        // 公式行：=IF(AND(B2>=1000), "special", "normal")
        sheet
            .write_formula(3, 1, "=IF(AND(B2>=1000), \"special\", \"normal\")")
            .expect("write formula B4");
        wb.save(&xlsx_path).expect("save xlsx");
    }

    let facts = ingest_unified(&xlsx_path).expect("ingest formula.xlsx");
    assert!(!facts.is_empty());
    // 至少有 1 个 ExcelCell is_formula=true
    assert!(
        facts.iter().any(|f| matches!(
            f,
            UnifiedFact::Excel {
                excel_cell,
                file_path: _,
            } if excel_cell.is_formula
        )),
        "formula.xlsx 至少应有 1 个公式单元格"
    );

    let predicates = identify_all_predicates(&facts);
    let groups = group_into_skeletons(predicates.clone(), &facts);

    let has_formula_note = groups.iter().any(|s| {
        s.unmapped_notes
            .iter()
            .any(|n: &UnmappedNote| matches!(n.reason, UnmappedReason::ExcelFormula))
    });
    assert!(
        has_formula_note,
        "formula.xlsx 应触发至少 1 条 ExcelFormula unmapped note"
    );
}

#[test]
fn skeleton_id_reflects_first_line_and_predicate_count() {
    let facts = ingest_unified(&normal_sql_path()).expect("ingest normal.sql");
    let predicates = identify_all_predicates(&facts);
    let groups = group_into_skeletons(predicates.clone(), &facts);

    for s in &groups {
        // ID 末段 `{predicate_count:02}` 必须等于 skeletons.predicates.len()
        let count_str = s
            .skeleton_id
            .rsplit('-')
            .next()
            .expect("last segment")
            .trim_start_matches('0')
            .to_owned();
        let count_num: usize = if count_str.is_empty() {
            0
        } else {
            count_str.parse().expect("count parse")
        };
        assert_eq!(
            count_num,
            s.predicate_count(),
            "skeleton_id count mismatch: id={}",
            s.skeleton_id
        );
    }
}

#[test]
fn all_skeletons_have_anchors() {
    let facts = ingest_unified(&normal_sql_path()).expect("ingest normal.sql");
    let predicates = identify_all_predicates(&facts);
    let groups = group_into_skeletons(predicates, &facts);

    for s in &groups {
        assert!(!s.source_anchors.is_empty(), "骨架必须有锚点");
        for a in &s.source_anchors {
            assert!(a.line >= 1, "锚点行号必须 ≥1");
            assert!(!a.file_path.as_os_str().is_empty(), "锚点 file_path 非空");
        }
    }
}

#[test]
fn source_kind_separation_holds_across_fixtures() {
    // 同一 group 内所有 anchor 的 source_kind 必须一致
    let facts = ingest_unified(&dynamic_sql_path()).expect("ingest dynamic.sql");
    let predicates = identify_all_predicates(&facts);
    let groups = group_into_skeletons(predicates, &facts);
    for s in &groups {
        let kinds: std::collections::HashSet<SourceKind> =
            s.source_anchors.iter().map(|a| a.source_kind).collect();
        assert!(
            kinds.len() <= 1,
            "骨架内 source_kind 必须单一，实际 {:?}",
            kinds
        );
    }
}

#[test]
fn drug_class_classification_appears_for_carbapenem_normal() {
    let facts = ingest_unified(&normal_sql_path()).expect("ingest normal.sql");
    let predicates = identify_all_predicates(&facts);
    let groups = group_into_skeletons(predicates, &facts);
    assert!(
        groups
            .iter()
            .flat_map(|s| s.predicates.iter())
            .any(|p| p.drug_class == Some(DrugClass::Carbapenem)),
        "normal.sql 应至少识别 1 条 Carbapenem 谓词"
    );
}
