use antibi_rule_dsl_distiller::domain::{
    DoctorLevel, DrugClass, MicroStatus, RulePredicateIR, RuleSkeleton, TimeWindow, UnmappedNote,
    UnmappedReason,
};
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};
use antibi_rule_dsl_distiller::replay::event::{EventKind, ReplayEvent};
use antibi_rule_dsl_distiller::replay::event_gen::generate_events;
use antibi_rule_dsl_distiller::replay::original_runner::{OriginalRunner, OriginalVerdict};
use chrono::NaiveDate;
use std::path::PathBuf;
use std::sync::Arc;

fn anchor(line: u32) -> SourceAnchor {
    SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: PathBuf::from("fixtures/original_rule.sql"),
        line,
        col: 1,
        sheet: None,
        raw_text: format!("IF predicate_{line}"),
    }
}

fn hit_runner() -> OriginalRunner {
    let predicates = vec![
        RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2)),
        RulePredicateIR::doctor_level(DoctorLevel::AssociateChief, anchor(3)),
        RulePredicateIR::microbiology(MicroStatus::NoPreSubmit, anchor(4)),
        RulePredicateIR::time_window(TimeWindow::new(7), anchor(5)),
    ];
    OriginalRunner::new(Arc::new(RuleSkeleton::with_predicates(
        "skel-sql-0002-04",
        predicates,
        vec![],
    )))
}

#[test]
fn fifty_synthetic_events_match_manual_hit_miss_blackbox_annotations() {
    let events = generate_events(50, 0x18_0000_u64);
    let runner = hit_runner();
    let mut hit = 0;
    let mut miss = 0;

    for event in &events {
        match (event.kind, runner.run(event)) {
            (Some(EventKind::Hit), OriginalVerdict::Hit { .. }) => hit += 1,
            (Some(EventKind::Miss), OriginalVerdict::Miss { .. }) => miss += 1,
            // Differ events deliberately carry time_window_days=0, which is
            // a Miss in the original implementation rather than an inference.
            (Some(EventKind::Differ), OriginalVerdict::Miss { .. }) => miss += 1,
            (kind, verdict) => panic!("annotation mismatch: {kind:?} -> {verdict:?}"),
        }
    }

    let expected_hit = events
        .iter()
        .filter(|event| event.kind == Some(EventKind::Hit))
        .count();
    let expected_miss = events.len() - expected_hit;
    assert_eq!(hit, expected_hit, "every hit annotation should replay as Hit");
    assert_eq!(miss, expected_miss, "miss + differ annotations should replay as Miss");
    assert!(expected_hit > 0 && expected_miss > 0, "fixture must cover both paths");
}

#[test]
fn blackbox_event_is_not_silently_classified() {
    let note = UnmappedNote::new(
        anchor(10),
        UnmappedReason::BlackboxDll,
        "黑盒DLL无法静态分析，需要人工核对",
    );
    let skeleton = RuleSkeleton::with_predicates(
        "skel-sql-0010-01",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![note],
    );
    let runner = OriginalRunner::new(Arc::new(skeleton));
    let event = ReplayEvent::new(
        "evt-blackbox",
        DrugClass::Carbapenem,
        DoctorLevel::Chief,
        NaiveDate::from_ymd_opt(2026, 7, 16)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap(),
    );

    match runner.run(&event) {
        OriginalVerdict::BlackBox { source_anchor } => {
            assert!(source_anchor.contains("original_rule.sql:10:1"));
        }
        verdict => panic!("blackbox must remain explicit: {verdict:?}"),
    }
}
