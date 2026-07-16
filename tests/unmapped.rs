//! M-1 反向迁移核第九段：unmapped 节点显式化（T10 集成测试）
//!
//! 准备 4 段脱敏 fixture（动态 SQL / 黑盒 dll / Excel 公式 / 同字符串歧义），
//! 断言 4 类 `UnmappedReason` 各命中至少 1 例。所有 hint_zh 必须 ≥ 8 汉字。
//!
//! 验证原则（与 T10 契约一致）：
//! - **禁止 silently skip**：4 类 fixture 必须全部进入 `unmapped_notes`，
//!   不得被悄悄丢弃；
//! - **hint_zh ≥ 8 汉字**：便于临床药师 / 信息科阅读；
//! - **anchor 守卫**：行号 ≥ 1、file_path 非空；
//! - **确定性**：同一输入重复跑结果字节级一致。
//!
//! 不依赖任何外网 / 真实生产接口；纯脱敏样本 + in-memory mock。

use antibi_rule_dsl_distiller::domain::rule_skeleton::SkeletonGrouping;
use antibi_rule_dsl_distiller::domain::{DrugClass, RulePredicateIR, UnmappedNote, UnmappedReason};
use antibi_rule_dsl_distiller::ingest::{
    group_into_skeletons_with, ConfigToken, ConfigTokenKind, ExcelCell, ExcelValueKind,
    SourceAnchor, SourceKind, SqlFact, SqlFactKind, UnifiedFact,
};

fn sql_anchor(line: u32, col: u32, file: &str) -> SourceAnchor {
    SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: std::path::PathBuf::from(file),
        line,
        col,
        sheet: None,
        raw_text: "x".to_owned(),
    }
}

#[allow(dead_code)]
fn excel_anchor(line: u32, col: u32, sheet: &str, file: &str) -> SourceAnchor {
    SourceAnchor {
        source_kind: SourceKind::Excel,
        file_path: std::path::PathBuf::from(file),
        line,
        col,
        sheet: Some(sheet.to_owned()),
        raw_text: "x".to_owned(),
    }
}

// --------------------------------------------------------------------
// Fixture 1：动态 SQL
// --------------------------------------------------------------------
fn fixture_dynamic_sql() -> Vec<UnifiedFact> {
    vec![UnifiedFact::Sql {
        sql_fact: SqlFact {
            kind: SqlFactKind::FunctionCall,
            file_path: std::path::PathBuf::from("fixtures/unmapped/dyn.sql"),
            start_line: 1,
            start_col: 1,
            end_line: 1,
            end_col: 24,
            raw_text: "EXEC sp_executesql @sql".to_owned(),
        },
    }]
}

// --------------------------------------------------------------------
// Fixture 2：黑盒 dll 字面量
// --------------------------------------------------------------------
fn fixture_blackbox_dll() -> Vec<UnifiedFact> {
    vec![UnifiedFact::Sql {
        sql_fact: SqlFact {
            kind: SqlFactKind::FunctionCall,
            file_path: std::path::PathBuf::from("fixtures/unmapped/dll.sql"),
            start_line: 2,
            start_col: 1,
            end_line: 2,
            end_col: 22,
            raw_text: "EXEC xp_cmdshell 'whoami'".to_owned(),
        },
    }]
}

// --------------------------------------------------------------------
// Fixture 3：Excel 公式
// --------------------------------------------------------------------
fn fixture_excel_formula() -> Vec<UnifiedFact> {
    vec![UnifiedFact::Excel {
        excel_cell: ExcelCell {
            sheet: "Rules".to_owned(),
            row_1based: 5,
            col_0based: 1,
            col_letter: "B".to_owned(),
            value: "=IF(AND(B2>=1000, C2>=3), \"special\", \"normal\")".to_owned(),
            value_kind: ExcelValueKind::String,
            is_formula: true,
            merged: false,
        },
        file_path: std::path::PathBuf::from("fixtures/unmapped/formula.xlsx"),
    }]
}

// --------------------------------------------------------------------
// Fixture 4：同字符串歧义（drug_class + drug 同锚点）
// --------------------------------------------------------------------
fn fixture_ambiguous_predicates() -> (Vec<UnifiedFact>, Vec<RulePredicateIR>) {
    let anchor = sql_anchor(7, 1, "fixtures/unmapped/amb.sql");
    // '美罗培南' 既映射到 DrugClass::Carbapenem 又命中 INN 表的 Drug
    let preds = vec![
        RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor.clone()),
        RulePredicateIR::drug("美罗培南", anchor.clone()),
    ];
    let facts = vec![UnifiedFact::Sql {
        sql_fact: SqlFact {
            kind: SqlFactKind::Where,
            file_path: std::path::PathBuf::from("fixtures/unmapped/amb.sql"),
            start_line: 7,
            start_col: 1,
            end_line: 7,
            end_col: 16,
            raw_text: "drug_class = '美罗培南'".to_owned(),
        },
    }];
    (facts, preds)
}

// --------------------------------------------------------------------
// 收集某 fixture 中骨架的 unmapped_notes
// --------------------------------------------------------------------
fn collect_notes(
    facts: &[UnifiedFact],
    preds: &[RulePredicateIR],
) -> Vec<UnmappedNote> {
    let groups = group_into_skeletons_with(
        preds.to_vec(),
        facts,
        SkeletonGrouping::heuristic(),
    );
    groups
        .into_iter()
        .flat_map(|s| s.unmapped_notes)
        .collect()
}

// --------------------------------------------------------------------
// 4 类 UnmappedReason 各命中至少 1 例
// --------------------------------------------------------------------
#[test]
fn dynamic_sql_fixture_emits_dynamic_sql_unmapped() {
    let facts = fixture_dynamic_sql();
    let notes = collect_notes(&facts, &[]);
    assert!(
        notes
            .iter()
            .any(|n| matches!(n.reason, UnmappedReason::DynamicSql)),
        "expected DynamicSql unmapped note, got reasons: {:?}",
        notes.iter().map(|n| n.reason).collect::<Vec<_>>()
    );
    // hint 须含「动态」字样且 ≥ 8 汉字
    let n = notes
        .iter()
        .find(|n| matches!(n.reason, UnmappedReason::DynamicSql))
        .unwrap();
    assert!(n.hint_zh.chars().count() >= 8);
    assert!(n.hint_zh.contains("动态"));
    assert!(n.has_valid_anchor());
}

#[test]
fn blackbox_dll_fixture_emits_blackbox_unmapped() {
    let facts = fixture_blackbox_dll();
    let notes = collect_notes(&facts, &[]);
    assert!(
        notes
            .iter()
            .any(|n| matches!(n.reason, UnmappedReason::BlackboxDll)),
        "expected BlackboxDll unmapped note, got reasons: {:?}",
        notes.iter().map(|n| n.reason).collect::<Vec<_>>()
    );
    let n = notes
        .iter()
        .find(|n| matches!(n.reason, UnmappedReason::BlackboxDll))
        .unwrap();
    assert!(n.hint_zh.chars().count() >= 8);
    assert!(n.has_valid_anchor());
}

#[test]
fn excel_formula_fixture_emits_excel_formula_unmapped() {
    let facts = fixture_excel_formula();
    let notes = collect_notes(&facts, &[]);
    assert!(
        notes
            .iter()
            .any(|n| matches!(n.reason, UnmappedReason::ExcelFormula)),
        "expected ExcelFormula unmapped note, got reasons: {:?}",
        notes.iter().map(|n| n.reason).collect::<Vec<_>>()
    );
    let n = notes
        .iter()
        .find(|n| matches!(n.reason, UnmappedReason::ExcelFormula))
        .unwrap();
    assert!(n.hint_zh.chars().count() >= 8);
    assert!(n.has_valid_anchor());
}

#[test]
fn ambiguous_predicates_fixture_emits_ambiguous_unmapped() {
    let (facts, preds) = fixture_ambiguous_predicates();
    let notes = collect_notes(&facts, &preds);
    assert!(
        notes
            .iter()
            .any(|n| matches!(n.reason, UnmappedReason::AmbiguousPredicate)),
        "expected AmbiguousPredicate unmapped note, got reasons: {:?}",
        notes.iter().map(|n| n.reason).collect::<Vec<_>>()
    );
    let n = notes
        .iter()
        .find(|n| matches!(n.reason, UnmappedReason::AmbiguousPredicate))
        .unwrap();
    assert!(n.hint_zh.chars().count() >= 8);
    // hint 须明示命中多种 predicate
    assert!(n.hint_zh.contains("字面量"));
    assert!(n.has_valid_anchor());
}

// --------------------------------------------------------------------
// 全链路：4 段 fixture 一并跑通，所有 hint_zh ≥ 8 汉字
// --------------------------------------------------------------------
#[test]
fn all_four_categories_present_together() {
    let facts_dyn = fixture_dynamic_sql();
    let facts_dll = fixture_blackbox_dll();
    let facts_excel = fixture_excel_formula();
    let (facts_amb, preds_amb) = fixture_ambiguous_predicates();

    let mut all_facts = Vec::new();
    all_facts.extend(facts_dyn);
    all_facts.extend(facts_dll);
    all_facts.extend(facts_excel);
    all_facts.extend(facts_amb);

    let notes = collect_notes(&all_facts, &preds_amb);
    let reasons: std::collections::HashSet<UnmappedReason> =
        notes.iter().map(|n| n.reason).collect();

    assert!(reasons.contains(&UnmappedReason::DynamicSql));
    assert!(reasons.contains(&UnmappedReason::BlackboxDll));
    assert!(reasons.contains(&UnmappedReason::ExcelFormula));
    assert!(reasons.contains(&UnmappedReason::AmbiguousPredicate));

    // 全部 hint_zh ≥ 8 汉字 + anchor 守卫通过
    for n in &notes {
        assert!(n.has_sufficient_hint(), "hint too short: {:?}", n.hint_zh);
        assert!(n.has_valid_anchor());
    }
}

// --------------------------------------------------------------------
// 确定性：同一输入两次跑结果一致
// --------------------------------------------------------------------
#[test]
fn unmapped_notes_are_deterministic_across_runs() {
    let facts_dyn = fixture_dynamic_sql();
    let facts_dll = fixture_blackbox_dll();
    let facts_excel = fixture_excel_formula();
    let (facts_amb, preds_amb) = fixture_ambiguous_predicates();

    let mut all_facts = Vec::new();
    all_facts.extend(facts_dyn);
    all_facts.extend(facts_dll);
    all_facts.extend(facts_excel);
    all_facts.extend(facts_amb);

    let n1 = collect_notes(&all_facts, &preds_amb);
    let n2 = collect_notes(&all_facts, &preds_amb);

    let s1: Vec<String> = n1
        .iter()
        .map(|n| {
            format!(
                "{:?}@{}:{}:{}",
                n.reason,
                n.source_anchor.line,
                n.source_anchor.col,
                n.hint_zh
            )
        })
        .collect();
    let s2: Vec<String> = n2
        .iter()
        .map(|n| {
            format!(
                "{:?}@{}:{}:{}",
                n.reason,
                n.source_anchor.line,
                n.source_anchor.col,
                n.hint_zh
            )
        })
        .collect();
    assert_eq!(s1, s2);
}

// --------------------------------------------------------------------
// 兜底：正常 fixture 不应产生 unmapped note
// --------------------------------------------------------------------
#[test]
fn clean_predicates_do_not_emit_unmapped() {
    // 正常谓词：drug_class='CARBAPENEM'，无双语义、无动态 SQL、无 dll
    let anchor = sql_anchor(2, 1, "fixtures/unmapped/clean.sql");
    let preds = vec![RulePredicateIR::drug_class(
        DrugClass::Carbapenem,
        anchor.clone(),
    )];
    let facts = vec![UnifiedFact::Sql {
        sql_fact: SqlFact {
            kind: SqlFactKind::Where,
            file_path: std::path::PathBuf::from("fixtures/unmapped/clean.sql"),
            start_line: 2,
            start_col: 1,
            end_line: 2,
            end_col: 26,
            raw_text: "drug_class IN ('CARBAPENEM')".to_owned(),
        },
    }];
    let notes = collect_notes(&facts, &preds);
    // 正常 IR 不应触发 AMBIGUOUS / DynamicSql / BlackboxDll / ExcelFormula
    let unexpected: Vec<_> = notes
        .iter()
        .filter(|n| {
            matches!(
                n.reason,
                UnmappedReason::AmbiguousPredicate
                    | UnmappedReason::DynamicSql
                    | UnmappedReason::BlackboxDll
                    | UnmappedReason::ExcelFormula
            )
        })
        .collect();
    assert!(
        unexpected.is_empty(),
        "clean fixture should not emit unmapped notes, got {:?}",
        unexpected.iter().map(|n| n.reason).collect::<Vec<_>>()
    );
}