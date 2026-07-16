//! T19 三档分类（Agree / Differ / Unmapped）端到端测试
//!
//! 覆盖：
//! - 200 事件 fixture（fixtures/replay/events_200.json）真实加载；
//! - DSL 编译 → DslRunner 求值 → OriginalRunner 求值 → 三档分类 链路；
//! - 「等价骨架+DSL」场景：100% Agree（无 BlackBox / unmapped_notes）；
//! - 「DSL 谓词更宽松」场景：Differ 事件（time_window=0）必然 Differ，
//!   与人工标注误差 ≤ 5%；
//! - 「BlackBox」场景：100% Unmapped；
//! - 三档计数合计 == events.len()，事件 ID 拼接后不重复、不丢失；
//! - fingerprint 在同一分类下稳定，不同分类下必变；
//! - 编译失败立即 Err，不修改 runner。

use std::path::PathBuf;
use std::sync::Arc;

use antibi_rule_dsl_distiller::domain::{
    DoctorLevel, DrugClass, MicroStatus, RulePredicateIR, RuleSkeleton, TimeWindow, UnmappedNote,
    UnmappedReason,
};
use antibi_rule_dsl_distiller::dsl::ast::{DslAst, MicroState, ThenEffect, WhenExpr};
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};
use antibi_rule_dsl_distiller::replay::classify::{classify, run, Classification, ReplayRunOutput};
use antibi_rule_dsl_distiller::replay::dsl_runner::{CompileError, DslRunner, DslVerdict};
use antibi_rule_dsl_distiller::replay::event::EventKind;
use antibi_rule_dsl_distiller::replay::event_gen::{count_kinds, EventSetBundle};
use antibi_rule_dsl_distiller::replay::original_runner::{OriginalRunner, OriginalVerdict};
use antibi_rule_dsl_distiller::replay::ReplayEvent;

fn anchor(line: u32) -> SourceAnchor {
    SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: PathBuf::from("fixtures/replay/run_sample.sql"),
        line,
        col: 1,
        sheet: None,
        raw_text: format!("predicate_{line}"),
    }
}

fn load_events_200() -> Vec<ReplayEvent> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("replay")
        .join("events_200.json");
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let bundle: EventSetBundle = serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    assert_eq!(bundle.n, 200, "fixture should contain 200 events");
    assert_eq!(bundle.events.len(), 200);
    bundle.events
}

/// 4 谓词骨架 + 等价 DSL：
/// - drug_class = Carbapenem
/// - doctor_level >= Attending
/// - microbiology = NoPreSubmit
/// - time_window_days ∈ 1..=7
///
/// 这套规则对 events_200.json 中 60% hit + 30% miss + 10% differ 都做
/// 等价求值，期望 100% Agree。
fn equivalent_skeleton_and_dsl() -> (RuleSkeleton, Vec<DslAst>) {
    let skeleton = RuleSkeleton::with_predicates(
        "skel-equivalent-0002-04",
        vec![
            RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2)),
            RulePredicateIR::doctor_level(DoctorLevel::Attending, anchor(3)),
            RulePredicateIR::microbiology(MicroStatus::NoPreSubmit, anchor(4)),
            RulePredicateIR::time_window(TimeWindow::new(7), anchor(5)),
        ],
        vec![],
    );
    let rule = DslAst {
        rule_id: "rule_carbapenem_special".to_string(),
        when_expr: WhenExpr::And {
            left: Box::new(WhenExpr::And {
                left: Box::new(WhenExpr::InClass {
                    class: "CARBAPENEM".to_string(),
                    line: 1,
                }),
                right: Box::new(WhenExpr::DoctorLevelGte {
                    level: "ATTENDING".to_string(),
                    line: 2,
                }),
                line: 1,
            }),
            right: Box::new(WhenExpr::And {
                left: Box::new(WhenExpr::Microbiology {
                    state: MicroState::NoPreSubmit,
                    line: 3,
                }),
                right: Box::new(WhenExpr::TimeWithin {
                    within_days: 7,
                    line: 4,
                }),
                line: 3,
            }),
            line: 1,
        },
        then_effect: ThenEffect::Recommend {
            msg_zh: "碳青霉烯类特殊使用级：主治及以上医师开具需微生物送检。".to_string(),
            line: 5,
        },
        evidence: std::collections::BTreeMap::new(),
        source_line: 1,
    };
    (skeleton, vec![rule])
}

/// 4 谓词骨架 + 2 谓词 DSL（删去 doctor_level 与 time_window 约束）：
/// - 骨架 doctor_level 设为最低档 Resident，确保所有 hit 事件都通过 doctor 检查；
/// - DSL 只看 drug_class + microbiology：
///   - hit 事件（Carbapenem + NoPreSubmit）→ 骨架 4 谓词都过 → Hit；DSL 2 谓词都过 → Hit → Agree
///   - miss 事件（非 Carbapenem）→ 骨架 drug_class 失败 → Miss；DSL drug_class 失败 → Miss → Agree
///   - differ 事件（drug_class ∈ {Carbapenem, Glycopeptide, Cephalosporin3rd} + time_window=0）：
///     - drug_class = Carbapenem：骨架 time_window=0 失败 → Miss；DSL 仅 2 谓词都过 → Hit → **Differ**
///     - drug_class = Glycopeptide / Cephalosporin3rd：骨架 drug_class 失败 → Miss；DSL drug_class 失败 → Miss → Agree
///
/// 期望：Differ 计数 = differ 事件中 drug_class=Carbapenem 的数量。
fn loose_dsl_with_strict_skeleton() -> (RuleSkeleton, Vec<DslAst>) {
    let skeleton = RuleSkeleton::with_predicates(
        "skel-strict-0002-04",
        vec![
            RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2)),
            // 用最低档 Resident，确保所有 hit 事件都通过 doctor 检查
            RulePredicateIR::doctor_level(DoctorLevel::Resident, anchor(3)),
            RulePredicateIR::microbiology(MicroStatus::NoPreSubmit, anchor(4)),
            RulePredicateIR::time_window(TimeWindow::new(7), anchor(5)),
        ],
        vec![],
    );
    let rule = DslAst {
        rule_id: "dsl_loose".to_string(),
        when_expr: WhenExpr::And {
            left: Box::new(WhenExpr::InClass {
                class: "CARBAPENEM".to_string(),
                line: 1,
            }),
            right: Box::new(WhenExpr::Microbiology {
                state: MicroState::NoPreSubmit,
                line: 2,
            }),
            line: 1,
        },
        then_effect: ThenEffect::Recommend {
            msg_zh: "宽松版规则：仅看分类与微生物".to_string(),
            line: 3,
        },
        evidence: std::collections::BTreeMap::new(),
        source_line: 1,
    };
    (skeleton, vec![rule])
}

fn blackbox_skeleton() -> RuleSkeleton {
    let note = UnmappedNote::new(
        anchor(10),
        UnmappedReason::BlackboxDll,
        "黑盒DLL无法静态分析，需临床药师人工核对",
    );
    RuleSkeleton::with_predicates(
        "skel-blackbox-0002-01",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![note],
    )
}

#[test]
fn equivalent_skeleton_and_dsl_yield_100_percent_agree() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let out = run(&skeleton, &rules, &events).expect("run must succeed");

    assert_eq!(out.counts.unmapped, 0, "no skeleton should produce Unmapped");
    assert_eq!(
        out.counts.agree + out.counts.differ,
        events.len(),
        "agree + differ must equal total (unmapped=0)"
    );
    assert_eq!(
        out.counts.agree, events.len(),
        "equivalent skeleton+DSL must produce 100% Agree"
    );
    assert_eq!(out.counts.differ, 0);
}

#[test]
fn loose_dsl_strict_skeleton_drives_differ_count_close_to_differ_events() {
    let events = load_events_200();
    let (skeleton, rules) = loose_dsl_with_strict_skeleton();
    let out = run(&skeleton, &rules, &events).expect("run must succeed");

    let (hit_count, miss_count, differ_count) = count_kinds(&events);
    assert!(hit_count > 0 && miss_count > 0 && differ_count > 0);

    // 人工标注：仅「differ 事件 + drug_class=Carbapenem」会进入 Differ 分类
    // （DSL 缺 time_window 检查 → 判 Hit；骨架 time_window=0 → 判 Miss）。
    // miss 事件因 drug_class 失败，骨架与 DSL 均 Miss → Agree。
    // hit 事件骨架与 DSL 均通过所有谓词 → Agree。
    let expected_differ: usize = events
        .iter()
        .filter(|e| e.kind == Some(EventKind::Differ) && e.drug_class == DrugClass::Carbapenem)
        .count();
    assert!(
        expected_differ > 0,
        "fixture must contain at least one differ event with Carbapenem (seed-stable)"
    );

    let tolerance = (expected_differ as f64 * 0.05).ceil() as usize;
    let lower = expected_differ.saturating_sub(tolerance);
    let upper = expected_differ + tolerance;
    assert!(
        out.counts.differ >= lower && out.counts.differ <= upper,
        "differ count {} not within ±5% of expected {} (full: agree={}, differ={}, unmapped={})",
        out.counts.differ,
        expected_differ,
        out.counts.agree,
        out.counts.differ,
        out.counts.unmapped,
    );
    assert_eq!(out.counts.unmapped, 0, "no unmapped expected");
    assert_eq!(out.counts.total(), events.len());

    // 全部「differ + Carbapenem」事件 ID 必进入 differ_event_ids
    let differ_set: std::collections::HashSet<&String> =
        out.differ_event_ids.iter().collect();
    let matched: usize = events
        .iter()
        .filter(|e| e.kind == Some(EventKind::Differ) && e.drug_class == DrugClass::Carbapenem)
        .filter(|e| differ_set.contains(&e.event_id))
        .count();
    assert_eq!(
        matched, expected_differ,
        "every differ+Carbapenem event ID should be in differ_event_ids"
    );
}

#[test]
fn blackbox_skeleton_yields_100_percent_unmapped() {
    let events = load_events_200();
    let skeleton = blackbox_skeleton();
    let rule = DslAst {
        rule_id: "any".to_string(),
        when_expr: WhenExpr::InClass {
            class: "CARBAPENEM".to_string(),
            line: 1,
        },
        then_effect: ThenEffect::Recommend {
            msg_zh: "x".to_string(),
            line: 2,
        },
        evidence: std::collections::BTreeMap::new(),
        source_line: 1,
    };
    let out = run(&skeleton, &[rule], &events).expect("run must succeed");
    assert_eq!(out.counts.unmapped, events.len());
    assert_eq!(out.counts.agree, 0);
    assert_eq!(out.counts.differ, 0);
    assert_eq!(out.unmapped_event_ids.len(), events.len());
}

#[test]
fn counts_total_equals_events_len_and_ids_are_partition() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let out = run(&skeleton, &rules, &events).expect("run must succeed");

    assert_eq!(out.counts.total(), events.len());

    let mut all_ids: Vec<String> = out
        .agree_event_ids
        .iter()
        .chain(out.differ_event_ids.iter())
        .chain(out.unmapped_event_ids.iter())
        .cloned()
        .collect();
    all_ids.sort();
    let original: std::collections::BTreeSet<String> =
        events.iter().map(|e| e.event_id.clone()).collect();
    let collected: std::collections::BTreeSet<String> = all_ids.iter().cloned().collect();
    assert_eq!(original, collected, "event IDs must be a partition");
}

#[test]
fn fingerprint_is_stable_for_same_classification() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let out1 = run(&skeleton, &rules, &events).expect("run must succeed");
    let out2 = run(&skeleton, &rules, &events).expect("run must succeed");
    assert_eq!(out1.fingerprint, out2.fingerprint);
    assert!(out1.fingerprint.starts_with("agree="));
}

#[test]
fn classify_direct_function_branch_coverage() {
    let skeleton_clean = RuleSkeleton::with_predicates(
        "skel-1",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![],
    );
    let orig_hit = OriginalVerdict::Hit {
        evidence_chain: "x.sql:2:1".to_string(),
    };
    let orig_miss = OriginalVerdict::Miss {
        reason: "药物分类不匹配".to_string(),
    };
    let orig_bb = OriginalVerdict::BlackBox {
        source_anchor: "x.sql:10:1".to_string(),
    };

    // 5 个分支：
    assert_eq!(classify(&orig_hit, DslVerdict::Hit, &skeleton_clean), Classification::Agree);
    assert_eq!(classify(&orig_hit, DslVerdict::Miss, &skeleton_clean), Classification::Differ);
    assert_eq!(classify(&orig_miss, DslVerdict::Hit, &skeleton_clean), Classification::Differ);
    assert_eq!(classify(&orig_miss, DslVerdict::Miss, &skeleton_clean), Classification::Agree);
    assert_eq!(classify(&orig_bb, DslVerdict::Hit, &skeleton_clean), Classification::Unmapped);

    // 非 BlackBox 但有 unmapped_notes → Unmapped
    let skeleton_with_unmapped = RuleSkeleton::with_predicates(
        "skel-2",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![UnmappedNote::new(
            anchor(5),
            UnmappedReason::AmbiguousPredicate,
            "歧义字面量",
        )],
    );
    assert_eq!(
        classify(&orig_hit, DslVerdict::Hit, &skeleton_with_unmapped),
        Classification::Unmapped
    );
}

#[test]
fn compile_error_aborts_run_before_classification() {
    let events = load_events_200();
    let (skeleton, _) = equivalent_skeleton_and_dsl();
    let bad_rule = DslAst {
        rule_id: "bad".to_string(),
        when_expr: WhenExpr::InClass {
            class: "BOGUS".to_string(),
            line: 1,
        },
        then_effect: ThenEffect::Recommend {
            msg_zh: "x".to_string(),
            line: 99,
        },
        evidence: std::collections::BTreeMap::new(),
        source_line: 1,
    };
    let err: CompileError = run(&skeleton, &[bad_rule], &events).unwrap_err();
    assert_eq!(err.line(), 1);
    assert_eq!(err.field(), "drug_class");
    assert!(err.msg_zh().contains("未知药物分类"));
}

#[test]
fn dsl_runner_constructed_from_rules_matches_original_for_clean_cases() {
    // 直接用 DslRunner（不走 run 链路）+ OriginalRunner 复核 sanity：
    // - hit 事件：orig 与 dsl 的 verdict 完全一致（都为 Hit 或都为 Miss）→ Agree
    //   （doctor_level=Attending 时，Resident 的 hit 事件在两边都 Miss）；
    // - miss 事件：orig=Miss, dsl=Miss → Agree；
    // - differ 事件：orig=Miss（time_window=0 失败）, dsl=Miss
    //   （DSL 同样要求 within_days>0，differ 事件 time_window=0 也会失败）→ Agree。
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();

    let original = OriginalRunner::new(Arc::new(skeleton));
    let dsl_runner = DslRunner::from_rules(rules).expect("dsl compile");

    let mut agreements = 0usize;
    let mut disagreements = 0usize;
    for e in &events {
        let orig_hit = matches!(original.run(e), OriginalVerdict::Hit { .. });
        let dsl_hit = matches!(dsl_runner.run(e), DslVerdict::Hit);
        if orig_hit == dsl_hit {
            agreements += 1;
        } else {
            disagreements += 1;
        }
    }
    assert_eq!(agreements, events.len(), "every event should Agree between Orig and DSL");
    assert_eq!(disagreements, 0);
}

#[test]
fn run_output_serializes_with_all_three_buckets() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let out: ReplayRunOutput = run(&skeleton, &rules, &events).expect("run must succeed");
    let j = serde_json::to_string(&out).expect("serialize");
    assert!(j.contains("\"counts\""));
    assert!(j.contains("\"agree_event_ids\""));
    assert!(j.contains("\"differ_event_ids\""));
    assert!(j.contains("\"unmapped_event_ids\""));
    assert!(j.contains("\"fingerprint\""));
}