//! T13 覆盖率测试：四类输入表达 × 七类规则谓词。
//!
//! 每个脱敏样本都同时包含一条完整的药物规则，四个 SQL 与四个
//! Excel 文件只改变主表达方式（drug / doctor_level / microbiology /
//! time_window）。这样覆盖率断言既验证跨格式一致性，也不会把一个
//! 单一格式的 happy path 当成反迁移核的完成证明。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use antibi_rule_dsl_distiller::domain::predicate::PredicateKind;
use antibi_rule_dsl_distiller::domain::unmapped::UnmappedReason;
use antibi_rule_dsl_distiller::ingest::predicate_id::{
    identify_all_predicates, identify_clinical_predicates, identify_drug_predicates,
};
use antibi_rule_dsl_distiller::ingest::skeleton_group::collect_unmapped;
use antibi_rule_dsl_distiller::ingest::{ingest_sql, ingest_unified, UnifiedFact};

const ALL_KINDS: [PredicateKind; 7] = [
    PredicateKind::DrugClass,
    PredicateKind::Drug,
    PredicateKind::Dose,
    PredicateKind::Route,
    PredicateKind::DoctorLevel,
    PredicateKind::Microbiology,
    PredicateKind::TimeWindow,
];

const FIXTURES: [&str; 8] = [
    "sql_drug.sql",
    "sql_doctor.sql",
    "sql_micro.sql",
    "sql_time.sql",
    "excel_drug.xlsx",
    "excel_doctor.xlsx",
    "excel_micro.xlsx",
    "excel_time.xlsx",
];

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/predicates")
}

fn kinds_of(predicates: &[antibi_rule_dsl_distiller::domain::predicate::RulePredicateIR]) -> HashSet<PredicateKind> {
    predicates.iter().map(|predicate| predicate.kind).collect()
}

#[test]
fn eight_samples_cover_all_seven_predicate_families() {
    let mut aggregate = HashSet::new();
    let mut successful_fixtures = 0usize;

    for file_name in FIXTURES {
        let path = fixture_dir().join(file_name);
        assert!(path.is_file(), "缺少谓词覆盖 fixture: {}", path.display());

        let facts = ingest_unified(&path).unwrap_or_else(|error| {
            panic!("{} 读取失败: {error}", path.display());
        });
        assert!(!facts.is_empty(), "{} 不应为空", path.display());

        let mut predicates = identify_drug_predicates(&facts);
        predicates.extend(identify_clinical_predicates(&facts));
        assert!(!predicates.is_empty(), "{} 未识别出任何谓词", path.display());
        let kinds = kinds_of(&predicates);

        for expected in ALL_KINDS {
            assert!(
                kinds.contains(&expected),
                "{} 缺少 {:?}；实际识别 {:?}",
                path.display(),
                expected,
                kinds
            );
        }
        assert!(
            predicates.iter().all(|predicate| predicate.has_valid_anchor()),
            "{} 存在行号为 0 或空文件路径的 IR",
            path.display()
        );

        successful_fixtures += 1;
        aggregate.extend(kinds);
    }

    assert_eq!(aggregate.len(), ALL_KINDS.len(), "七类谓词族未全部覆盖");
    assert!(
        successful_fixtures >= 6,
        "至少 6/8 个样本应完整命中七类谓词，实际 {successful_fixtures}/8"
    );
}

#[test]
fn sql_and_excel_sources_preserve_source_kinds_and_anchors() {
    for file_name in FIXTURES {
        let path = fixture_dir().join(file_name);
        let facts = ingest_unified(&path).expect("fixture should load");
        let expected_kind = if file_name.starts_with("sql_") {
            antibi_rule_dsl_distiller::ingest::SourceKind::Sql
        } else {
            antibi_rule_dsl_distiller::ingest::SourceKind::Excel
        };

        assert!(facts.iter().all(|fact| fact.source_anchor().source_kind == expected_kind));
        assert!(facts.iter().all(|fact| fact.has_valid_anchor()));
        assert!(
            facts.iter().all(|fact| fact.source_anchor().line >= 1),
            "{} 含 0 行锚点",
            path.display()
        );
    }
}

#[test]
fn unrecognised_sample_is_serialisable_as_unmapped_json() {
    let path = Path::new("fixtures/predicates/unresolved.sql");
    let facts = ingest_sql(
        "SELECT legacy_rule_key FROM rules WHERE legacy_rule_key = '???';",
        path,
    )
    .expect("unresolved SQL should still be tokenised");
    let unified: Vec<UnifiedFact> = facts
        .into_iter()
        .map(|sql_fact| UnifiedFact::Sql { sql_fact })
        .collect();
    let predicates = identify_all_predicates(&unified);
    let notes = collect_unmapped(&unified, &predicates);

    assert!(
        notes.iter().any(|note| note.reason == UnmappedReason::UnresolvedIdentifier),
        "未解析标识符必须显式进入 unmapped notes: {notes:?}"
    );
    assert!(notes.iter().all(|note| note.has_valid_anchor()));
    assert!(notes.iter().all(|note| note.has_sufficient_hint()));

    let json = serde_json::to_string(&notes).expect("unmapped notes should be JSON");
    assert!(json.contains("unresolved_identifier"));
    assert!(json.contains("hint_zh"));
}

#[test]
fn drug_class_case_variants_are_the_same_predicate() {
    let variants = ["CARBAPENEM", "carbapenem", "CarbapenEM"];
    for (index, literal) in variants.iter().enumerate() {
        let raw = format!("SELECT drug_class = '{literal}'");
        let facts = ingest_sql(&raw, Path::new("fixtures/predicates/case.sql")).expect("SQL");
        let unified: Vec<_> = facts
            .into_iter()
            .map(|sql_fact| UnifiedFact::Sql { sql_fact })
            .collect();
        let predicates = identify_all_predicates(&unified);
        assert!(
            predicates.iter().any(|predicate| {
                predicate.kind == PredicateKind::DrugClass
                    && predicate.drug_class
                        == Some(antibi_rule_dsl_distiller::domain::DrugClass::Carbapenem)
            }),
            "第 {} 个大小写变体未归一: {literal}",
            index + 1
        );
    }
}
