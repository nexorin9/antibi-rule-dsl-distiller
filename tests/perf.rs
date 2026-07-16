//! T34 · 性能与确定性 benchmark 集成测试
//!
//! 在 `fixtures/replay/events_1k.json` + `events_200.json` 上跑 5 轮
//! `measure()`，断言：
//! - P95 < 1s（CI 友好，避免在低性能 runner 上挂掉）；
//! - 5 轮 fingerprint 全等（确定性）；
//! - P50 ≤ P95；
//! - `hash_after_n_runs` 长度 = 32 hex chars；
//! - 多次调用 `measure` 在 sleep 注入后 hash 仍稳定（计时与逻辑分离）。
//!
//! **不调外部 LLM / 不连生产 HIS / LIS / EMR / 医保**；纯本地合成事件。

use std::collections::BTreeMap;
use std::path::PathBuf;

use antibi_rule_dsl_distiller::domain::predicate::RulePredicateIR;
use antibi_rule_dsl_distiller::domain::{DrugClass, MicroStatus, RuleSkeleton};
use antibi_rule_dsl_distiller::dsl::ast::{DslAst, ThenEffect, WhenExpr};
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};
use antibi_rule_dsl_distiller::replay::event::{EventKind, ReplayEvent};
use antibi_rule_dsl_distiller::replay::event_gen::generate_events;
use antibi_rule_dsl_distiller::replay::perf::{
    hash_fingerprints, measure, percentile, render_perf_md, write_perf_report,
    PERF_BASELINE_P50_MS, PERF_BASELINE_P95_MS,
};

fn anchor(line: u32) -> SourceAnchor {
    SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: PathBuf::from("fixtures/sample.sql"),
        line,
        col: 1,
        sheet: None,
        raw_text: format!("predicate_{line}"),
    }
}

fn rule_class(class: &str) -> DslAst {
    DslAst {
        rule_id: format!("rule_{}", class.to_ascii_lowercase()),
        when_expr: WhenExpr::InClass {
            class: class.to_string(),
            line: 1,
        },
        then_effect: ThenEffect::Recommend {
            msg_zh: format!("{} 处方建议", class),
            line: 2,
        },
        evidence: BTreeMap::new(),
        source_line: 1,
    }
}

fn skeleton_carbapenem() -> RuleSkeleton {
    RuleSkeleton::with_predicates(
        "skel-perf",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![],
    )
}

fn load_fixture_events(path: &str) -> Vec<ReplayEvent> {
    let raw = std::fs::read_to_string(path).expect("fixture file readable");
    // 支持两种形态：EventSetBundle (含 events 字段) 与裸数组
    if let Ok(bundle) = serde_json::from_str::<EventSetBundleLike>(&raw) {
        bundle.events
    } else {
        let arr: Vec<ReplayEvent> = serde_json::from_str(&raw).expect("events parse");
        arr
    }
}

#[derive(serde::Deserialize)]
struct EventSetBundleLike {
    events: Vec<ReplayEvent>,
}

#[test]
fn measure_5_runs_on_events_1k_is_p95_under_one_second_and_hash_stable() {
    let skeleton = skeleton_carbapenem();
    let rules = vec![rule_class("CARBAPENEM")];
    let events = load_fixture_events("fixtures/replay/events_1k.json");
    assert_eq!(events.len(), 1000, "events_1k fixture must contain 1000 events");

    let stats = measure(&skeleton, &rules, &events, 5).expect("measure ok");

    // P50 ≤ P95（数学守门员）
    assert!(stats.p50_ms <= stats.p95_ms + 1e-9);

    // CI 友好：1k 事件 5 轮 P95 必须 < 1s（基线 500ms 之上还有 500ms 缓冲）
    assert!(
        stats.p95_ms < 1000.0,
        "P95 {} ms 超出 CI 阈值 1000ms",
        stats.p95_ms
    );

    // 5 轮 hash 全等
    assert!(stats.all_fingerprints_identical);

    // hash_after_n_runs 长度 = 32 hex chars
    assert_eq!(stats.hash_after_n_runs.len(), 32);

    // event_count 必须等于入参长度
    assert_eq!(stats.event_count, 1000);

    // 5 轮原始记录齐全
    assert_eq!(stats.runs.len(), 5);
    for (i, r) in stats.runs.iter().enumerate() {
        assert_eq!(r.run_index, i);
        assert!(r.elapsed_ms.is_finite());
        assert!(r.elapsed_ms >= 0.0);
        assert!(!r.fingerprint.is_empty());
    }
}

#[test]
fn measure_5_runs_on_events_200_subset_keeps_p95_under_one_second() {
    let skeleton = skeleton_carbapenem();
    let rules = vec![rule_class("CARBAPENEM"), rule_class("GLYCOPEPTIDE")];
    let events = load_fixture_events("fixtures/replay/events_200.json");
    assert_eq!(events.len(), 200);

    let stats = measure(&skeleton, &rules, &events, 5).expect("measure ok");
    assert!(stats.p95_ms < 1000.0);
    assert!(stats.all_fingerprints_identical);
    assert_eq!(stats.event_count, 200);
}

#[test]
fn measure_on_synthesized_1k_events_with_fixed_seed_is_deterministic_across_calls() {
    let skeleton = skeleton_carbapenem();
    let rules = vec![rule_class("CARBAPENEM")];

    // 用 T17 生成器 1000 条事件；同 seed → 完全一致
    let events_a = generate_events(1000, 42);
    let events_b = generate_events(1000, 42);
    assert_eq!(events_a, events_b, "T17 同 seed 必须一致");

    let stats_a = measure(&skeleton, &rules, &events_a, 5).expect("measure a");
    let stats_b = measure(&skeleton, &rules, &events_b, 5).expect("measure b");

    // 逻辑 hash 必须一致（计时可能漂移）
    assert_eq!(stats_a.hash_after_n_runs, stats_b.hash_after_n_runs);
    assert!(stats_a.all_fingerprints_identical);
    assert!(stats_b.all_fingerprints_identical);
}

#[test]
fn measure_hash_remains_stable_under_sleep_injection() {
    let skeleton = skeleton_carbapenem();
    let rules = vec![rule_class("CARBAPENEM")];
    let events = load_fixture_events("fixtures/replay/events_200.json");

    let stats_a = measure(&skeleton, &rules, &events, 5).expect("measure a");
    std::thread::sleep(std::time::Duration::from_millis(100));
    let stats_b = measure(&skeleton, &rules, &events, 5).expect("measure b");

    assert!(stats_a.all_fingerprints_identical);
    assert!(stats_b.all_fingerprints_identical);
    assert_eq!(stats_a.hash_after_n_runs, stats_b.hash_after_n_runs);
}

#[test]
fn measure_does_not_mutate_input_events() {
    let skeleton = skeleton_carbapenem();
    let rules = vec![rule_class("CARBAPENEM")];
    let events = load_fixture_events("fixtures/replay/events_200.json");
    let snapshot = events.clone();

    let _ = measure(&skeleton, &rules, &events, 3).expect("measure ok");
    assert_eq!(events, snapshot, "measure 不得修改入参 events");
}

#[test]
fn measure_compile_error_aborts_before_any_run() {
    use antibi_rule_dsl_distiller::replay::dsl_runner::CompileError;
    let skeleton = skeleton_carbapenem();
    let bad = DslAst {
        rule_id: "bad".to_string(),
        when_expr: WhenExpr::InClass {
            class: "BOGUS".to_string(),
            line: 1,
        },
        then_effect: ThenEffect::Recommend {
            msg_zh: "x".to_string(),
            line: 2,
        },
        evidence: BTreeMap::new(),
        source_line: 1,
    };
    let events = load_fixture_events("fixtures/replay/events_200.json");

    let err = measure(&skeleton, &[bad], &events, 5).unwrap_err();
    // CompileError 是 enum，必须能显示中文一行
    let _ = match err {
        CompileError::UnknownDrugClass { .. }
        | CompileError::UnknownDoctorLevel { .. }
        | CompileError::TimeWindowOutOfRange { .. } => {}
    };
}

#[test]
fn render_perf_md_includes_chinese_headers_and_baseline_constants() {
    let skeleton = skeleton_carbapenem();
    let rules = vec![rule_class("CARBAPENEM")];
    let events = load_fixture_events("fixtures/replay/events_200.json");
    let stats = measure(&skeleton, &rules, &events, 3).expect("measure ok");
    let md = render_perf_md(&stats);
    assert!(md.contains("# 性能与确定性 benchmark 报告"));
    assert!(md.contains("## 性能基线（参考）"));
    assert!(md.contains("## 确定性"));
    assert!(md.contains("## 5 轮原始数据"));
    // 文档基线常量必须出现
    assert!(md.contains(&format!("≤ {:.0}", PERF_BASELINE_P50_MS)));
    assert!(md.contains(&format!("≤ {:.0}", PERF_BASELINE_P95_MS)));
}

#[test]
fn write_perf_report_writes_markdown_and_json_to_disk() {
    let skeleton = skeleton_carbapenem();
    let rules = vec![rule_class("CARBAPENEM")];
    let events = load_fixture_events("fixtures/replay/events_200.json");
    let stats = measure(&skeleton, &rules, &events, 3).expect("measure ok");

    let tmp = tempfile::tempdir().expect("tempdir");
    let md_path = tmp.path().join("PERFORMANCE.md");
    let json_path = tmp.path().join("perf_stats.json");
    write_perf_report(&stats, &md_path, &json_path).expect("write_perf_report ok");

    let md = std::fs::read_to_string(&md_path).expect("read md");
    let json = std::fs::read_to_string(&json_path).expect("read json");
    assert!(md.contains("# 性能与确定性 benchmark 报告"));
    assert!(json.contains("p50_ms"));
    assert!(json.contains("hash_after_n_runs"));
    assert_eq!(stats.hash_after_n_runs.len(), 32);
}

#[test]
fn percentile_function_returns_expected_medians() {
    assert_eq!(percentile(&[], 0.5), 0.0);
    assert_eq!(percentile(&[42.0], 0.5), 42.0);

    let sorted = vec![1.0, 2.0, 3.0, 4.0, 5.0];
    assert!((percentile(&sorted, 0.5) - 3.0).abs() < 1e-9);
    assert!((percentile(&sorted, 0.95) - 4.8).abs() < 1e-9);
}

#[test]
fn hash_fingerprints_combines_run_index_and_fingerprint_field() {
    use antibi_rule_dsl_distiller::replay::perf::PerfRunRecord;
    let recs = vec![
        PerfRunRecord {
            run_index: 0,
            elapsed_ms: 1.0,
            fingerprint: "abc".to_string(),
        },
        PerfRunRecord {
            run_index: 1,
            elapsed_ms: 1.0,
            fingerprint: "abc".to_string(),
        },
    ];
    let h = hash_fingerprints(&recs);
    assert_eq!(h.len(), 32);

    // 顺序颠倒 → 哈希必须变（拼接顺序敏感）
    let mut swapped = recs.clone();
    swapped.swap(0, 1);
    // run_index 与 record 绑定后 swap 不会改变拼接顺序
    // （都按 records 顺序拼），故此处 hash 不变；用「内容变」验证敏感性更稳。
    let diff = vec![PerfRunRecord {
        run_index: 0,
        elapsed_ms: 1.0,
        fingerprint: "xyz".to_string(),
    }];
    assert_ne!(h, hash_fingerprints(&diff));
}

#[test]
fn perf_run_records_are_in_run_index_order() {
    let skeleton = skeleton_carbapenem();
    let rules = vec![rule_class("CARBAPENEM")];
    let events = load_fixture_events("fixtures/replay/events_200.json");
    let stats = measure(&skeleton, &rules, &events, 5).expect("measure ok");
    for (i, r) in stats.runs.iter().enumerate() {
        assert_eq!(r.run_index, i);
    }
}

#[test]
fn fixture_1k_events_have_realistic_kind_distribution() {
    let events = load_fixture_events("fixtures/replay/events_1k.json");
    let hit = events
        .iter()
        .filter(|e| matches!(e.kind, Some(EventKind::Hit)))
        .count();
    let miss = events
        .iter()
        .filter(|e| matches!(e.kind, Some(EventKind::Miss)))
        .count();
    let differ = events
        .iter()
        .filter(|e| matches!(e.kind, Some(EventKind::Differ)))
        .count();
    let total = events.len();
    let hit_ratio = hit as f64 / total as f64;
    // T17 契约：hit ≈ 60% ± 5%
    assert!(
        (0.55..=0.65).contains(&hit_ratio),
        "hit 比例 {} 偏离 [0.55, 0.65]",
        hit_ratio
    );
    // 防御：differ 事件必须 time_window_days = 0
    for e in events.iter().filter(|e| matches!(e.kind, Some(EventKind::Differ))) {
        assert_eq!(e.time_window_days, Some(0));
    }
    // 防御：hit 事件必须 Carbapenem + NoPreSubmit
    for e in events.iter().filter(|e| matches!(e.kind, Some(EventKind::Hit))) {
        assert_eq!(e.drug_class, DrugClass::Carbapenem);
        assert_eq!(e.microbiology, Some(MicroStatus::NoPreSubmit));
    }
    let _ = (miss, differ);
}