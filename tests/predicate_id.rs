//! T13 追加单元断言：谓词 IR 不能失去来源坐标，药物分类大小写需归一。

use std::path::Path;

use antibi_rule_dsl_distiller::domain::{DrugClass, PredicateKind};
use antibi_rule_dsl_distiller::ingest::predicate_id::identify_all_predicates;
use antibi_rule_dsl_distiller::ingest::{ingest_sql, UnifiedFact};

#[test]
fn every_predicate_ir_has_non_empty_anchor() {
    let facts = ingest_sql(
        "SELECT drug_class = 'CARBAPENEM' AND dose_value_mg > 500 AND route = 'iv'",
        Path::new("fixtures/predicates/anchor.sql"),
    )
    .expect("SQL should load");
    let unified: Vec<UnifiedFact> = facts
        .into_iter()
        .map(|sql_fact| UnifiedFact::Sql { sql_fact })
        .collect();
    let predicates = identify_all_predicates(&unified);

    assert!(!predicates.is_empty());
    for predicate in predicates {
        assert!(predicate.has_valid_anchor());
        assert!(predicate.evidence.line >= 1);
        assert!(!predicate.evidence.file_path.as_os_str().is_empty());
        assert!(!predicate.evidence.raw_text.trim().is_empty());
    }
}

#[test]
fn drug_class_case_variants_share_canonical_enum() {
    for literal in ["CARBAPENEM", "carbapenem", "CarbapenEM"] {
        let raw = format!("SELECT drug_class = '{literal}'");
        let facts = ingest_sql(&raw, Path::new("fixtures/predicates/case.sql")).expect("SQL");
        let unified: Vec<_> = facts
            .into_iter()
            .map(|sql_fact| UnifiedFact::Sql { sql_fact })
            .collect();
        let predicates = identify_all_predicates(&unified);
        assert!(predicates.iter().any(|predicate| {
            predicate.kind == PredicateKind::DrugClass
                && predicate.drug_class == Some(DrugClass::Carbapenem)
        }));
    }
}
