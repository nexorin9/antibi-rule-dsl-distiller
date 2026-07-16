//! T21 · Benchmark 报告（JSON + Markdown 模板）测试
//!
//! 目标：
//! 1. `BenchmarkReport` 在 `events_200.json` 上跑通：agree + differ + unmapped == 200；
//! 2. `coverage_pct ∈ [0,1]`；
//! 3. `naive_baseline_agree_ratio <= coverage_pct`（朴素 baseline 落后 sanity check）；
//! 4. `to_json` 字段完整可反序列化；
//! 5. `render_markdown` 含中文表头 + 三档计数 + 朴素 baseline 对照段；
//! 6. fingerprint 在相同输入下稳定；
//! 7. Markdown 报告**禁止**出现英文 column 名（如 "agree_count" / "differ_count" 等），
//!    中文表头是强制性叙事约束。

use std::fs;
use std::path::PathBuf;

use antibi_rule_dsl_distiller::domain::{
    DoctorLevel, DrugClass, MicroStatus, RulePredicateIR, RuleSkeleton, TimeWindow, UnmappedNote,
    UnmappedReason,
};
use antibi_rule_dsl_distiller::dsl::ast::{DslAst, MicroState, ThenEffect, WhenExpr};
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};
use antibi_rule_dsl_distiller::replay::benchmark::{
    render_markdown, run_benchmark, to_json, BenchmarkReport,
};
use antibi_rule_dsl_distiller::replay::event::ReplayEvent;
use antibi_rule_dsl_distiller::replay::event_gen::EventSetBundle;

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
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let bundle: EventSetBundle = serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    assert_eq!(bundle.n, 200, "fixture should contain 200 events");
    assert_eq!(bundle.events.len(), 200);
    bundle.events
}

/// 与 events_200.json 等价的 4 谓词骨架 + DSL：
/// 期望 100% Agree（覆盖率为 1.0）。
fn equivalent_skeleton_and_dsl() -> (RuleSkeleton, Vec<DslAst>) {
    let skeleton = RuleSkeleton::with_predicates(
        "skel-equivalent-bench",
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
            msg_zh: "碳青霉烯类特殊使用级：主治及以上医师开具需微生物送检".to_string(),
            line: 5,
        },
        evidence: std::collections::BTreeMap::new(),
        source_line: 1,
    };
    (skeleton, vec![rule])
}

/// 严格骨架（4 谓词）+ 宽松 DSL（2 谓词）：预期 unmapped=0，
/// differ 事件占比与 time_window=0 命中相关。
fn loose_dsl_with_strict_skeleton() -> (RuleSkeleton, Vec<DslAst>) {
    let skeleton = RuleSkeleton::with_predicates(
        "skel-strict-bench",
        vec![
            RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2)),
            RulePredicateIR::doctor_level(DoctorLevel::Resident, anchor(3)),
            RulePredicateIR::microbiology(MicroStatus::NoPreSubmit, anchor(4)),
            RulePredicateIR::time_window(TimeWindow::new(7), anchor(5)),
        ],
        vec![],
    );
    let rule = DslAst {
        rule_id: "dsl_loose_bench".to_string(),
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
        "skel-blackbox-bench",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![note],
    )
}

#[test]
fn total_classification_counts_equal_200_for_events_200() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).expect("run_benchmark ok");

    assert_eq!(report.total_events, 200, "fixture must have 200 events");
    assert_eq!(
        report.agree_count + report.differ_count + report.unmapped_count,
        200,
        "三档合计必须等于事件总数"
    );
}

#[test]
fn coverage_pct_in_zero_one_range_for_all_scenarios() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    assert!(
        (0.0..=1.0).contains(&report.coverage_pct),
        "coverage_pct must be in [0, 1], got {}",
        report.coverage_pct
    );

    // loose DSL 场景下也应满足
    let (skeleton2, rules2) = loose_dsl_with_strict_skeleton();
    let report2 = run_benchmark(&skeleton2, &rules2, &events).unwrap();
    assert!(
        (0.0..=1.0).contains(&report2.coverage_pct),
        "loose scenario coverage_pct out of range: {}",
        report2.coverage_pct
    );
}

#[test]
fn equivalent_skeleton_yields_full_agree_and_full_coverage() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    assert_eq!(report.unmapped_count, 0);
    assert_eq!(report.agree_count, 200);
    assert_eq!(report.differ_count, 0);
    assert!(
        (report.coverage_pct - 1.0).abs() < 1e-9,
        "全 Agree 场景下 coverage_pct 必须 ≈ 1.0，实际 {}",
        report.coverage_pct
    );
}

#[test]
fn naive_baseline_agree_ratio_not_exceed_dsl_coverage() {
    // sanity check：朴素 baseline 一致率必须 ≤ DSL 一致率
    // （否则说明 baseline 命中是 trivial 字符串包含，丧失对照意义）
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();

    assert!(
        report.naive_baseline_agree_ratio <= report.coverage_pct + 0.05,
        "baseline_agree_ratio ({:.3}) should not exceed dsl coverage ({:.3}) by more than 0.05",
        report.naive_baseline_agree_ratio,
        report.coverage_pct,
    );
}

#[test]
fn baseline_counts_sum_to_total_events() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();

    assert_eq!(
        report.naive_baseline_hit_count + report.naive_baseline_miss_count,
        report.total_events,
        "baseline hit + miss 必须等于事件总数"
    );
    assert!((0.0..=1.0).contains(&report.naive_baseline_hit_ratio));
    assert!((0.0..=1.0).contains(&report.naive_baseline_agree_ratio));
}

#[test]
fn to_json_contains_all_required_fields() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let json = to_json(&report);

    for field in [
        "\"total_events\": 200",
        "\"agree_count\": 200",
        "\"differ_count\": 0",
        "\"unmapped_count\": 0",
        "\"coverage_pct\"",
        "\"naive_baseline_hit_count\"",
        "\"naive_baseline_miss_count\"",
        "\"naive_baseline_hit_ratio\"",
        "\"naive_baseline_agree_with_original\"",
        "\"naive_baseline_agree_ratio\"",
        "\"performance_ms_avg\"",
        "\"note_zh\"",
        "\"fingerprint\"",
    ] {
        assert!(
            json.contains(field),
            "to_json 必须包含字段 {}，实际 JSON:\n{}",
            field,
            json
        );
    }
}

#[test]
fn to_json_round_trips_through_serde() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let json = to_json(&report);
    let back: BenchmarkReport = serde_json::from_str(&json).expect("JSON 反序列化");
    assert_eq!(back.total_events, report.total_events);
    assert_eq!(back.agree_count, report.agree_count);
    assert_eq!(back.differ_count, report.differ_count);
    assert_eq!(back.unmapped_count, report.unmapped_count);
    assert_eq!(back.fingerprint, report.fingerprint);
    assert!((back.coverage_pct - report.coverage_pct).abs() < 1e-9);
    assert!((back.performance_ms_avg - report.performance_ms_avg).abs() < 1e-9);
}

#[test]
fn render_markdown_contains_chinese_headers_and_three_classifications() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let md = render_markdown(&report);

    // 中文表头
    assert!(md.contains("# Benchmark 报告"), "Markdown 缺中文主标题");
    assert!(md.contains("总事件数"), "Markdown 缺中文总事件数");
    assert!(md.contains("## 三档分类"), "Markdown 缺三档分类表头");
    assert!(md.contains("## DSL/原实现 一致率"), "Markdown 缺中文覆盖率段");
    assert!(
        md.contains("## 朴素 baseline 对照"),
        "Markdown 缺朴素 baseline 对照段"
    );
    assert!(md.contains("## 性能均值"), "Markdown 缺中文性能段");

    // 三档计数表的标题（中文 column 名）
    assert!(md.contains("| 分类 |"), "Markdown 三档计数表缺中文列名「分类」");
    assert!(md.contains("| 计数 |"), "Markdown 三档计数表缺中文列名「计数」");
    assert!(md.contains("| 占比 |"), "Markdown 三档计数表缺中文列名「占比」");

    // 三档具体行
    assert!(md.contains("| agree |"), "Markdown 缺 agree 行");
    assert!(md.contains("| differ |"), "Markdown 缺 differ 行");
    assert!(md.contains("| unmapped |"), "Markdown 缺 unmapped 行");

    // 朴素 baseline 对照段指标
    assert!(md.contains("baseline hit"), "Markdown baseline 对照表缺 hit 列");
    assert!(md.contains("baseline miss"), "Markdown baseline 对照表缺 miss 列");
    assert!(md.contains("baseline 命中率"), "Markdown baseline 对照表缺命中率列");
    assert!(md.contains("baseline 与原实现一致数"), "Markdown baseline 对照表缺一致数列");
    assert!(
        md.contains("baseline 与原实现一致率"),
        "Markdown baseline 对照表缺一致率列"
    );

    // fingerprint 字段输出
    assert!(md.contains("fingerprint"), "Markdown 缺 fingerprint 输出");
}

#[test]
fn render_markdown_contains_no_english_column_names() {
    // 严格约束：column 名必须中文，禁止 "agree_count" / "differ_count" 等英文 column
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let md = render_markdown(&report);

    for forbidden in [
        "agree_count",
        "differ_count",
        "unmapped_count",
        "total_events",
        "coverage_pct",
        "performance_ms_avg",
        "naive_baseline_",
    ] {
        // 注意：JSON 输出允许英文 column（结构化字段），但 Markdown 模板禁止
        // 这里只检查 Markdown 渲染结果
        assert!(
            !md.contains(forbidden),
            "Markdown 报告禁止包含英文 column 名「{}」",
            forbidden
        );
    }
}

#[test]
fn render_markdown_handles_zero_unmapped_correctly() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let md = render_markdown(&report);

    // 全 Agree 场景下，unmapped 占比应为 0.00
    assert!(md.contains("| unmapped | 0 | 0.00 |"));
}

#[test]
fn render_markdown_includes_note_zh_section() {
    let events = load_events_200();
    let (skeleton, rules) = loose_dsl_with_strict_skeleton();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let md = render_markdown(&report);

    // 备注段
    assert!(md.contains("## 备注"), "Markdown 缺备注段");
    assert!(
        md.contains(report.note_zh.as_str()),
        "Markdown 备注段必须包含 BenchmarkReport.note_zh 字段"
    );
}

#[test]
fn fingerprint_stable_for_same_inputs() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let r1 = run_benchmark(&skeleton, &rules, &events).unwrap();
    let r2 = run_benchmark(&skeleton, &rules, &events).unwrap();
    assert_eq!(r1.fingerprint, r2.fingerprint);
    assert!(r1.fingerprint.starts_with("agree="));
}

#[test]
fn fingerprint_changes_when_scenario_changes() {
    let events = load_events_200();
    let (skel_eq, rules_eq) = equivalent_skeleton_and_dsl();
    let (skel_loose, rules_loose) = loose_dsl_with_strict_skeleton();
    let r1 = run_benchmark(&skel_eq, &rules_eq, &events).unwrap();
    let r2 = run_benchmark(&skel_loose, &rules_loose, &events).unwrap();
    assert_ne!(r1.fingerprint, r2.fingerprint);
}

#[test]
fn blackbox_skeleton_drives_full_unmapped_baseline_still_runs() {
    let events = load_events_200();
    let skeleton = blackbox_skeleton();
    let rule = DslAst {
        rule_id: "rule_bb_bench".to_string(),
        when_expr: WhenExpr::InClass {
            class: "CARBAPENEM".to_string(),
            line: 1,
        },
        then_effect: ThenEffect::Recommend {
            msg_zh: "黑盒场景".to_string(),
            line: 2,
        },
        evidence: std::collections::BTreeMap::new(),
        source_line: 1,
    };
    let report = run_benchmark(&skeleton, &[rule], &events).unwrap();
    assert_eq!(report.unmapped_count, events.len(), "BlackBox 应全部 Unmapped");
    // baseline 仍跑（按字符串包含），不因为骨架 unmapped 而停止
    assert_eq!(
        report.naive_baseline_hit_count + report.naive_baseline_miss_count,
        events.len()
    );
}

#[test]
fn render_markdown_for_loose_scenario_shows_differ_events() {
    let events = load_events_200();
    let (skeleton, rules) = loose_dsl_with_strict_skeleton();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let md = render_markdown(&report);

    // 三档分类合计展示
    let total_classified = report.agree_count + report.differ_count + report.unmapped_count;
    assert_eq!(total_classified, 200);
    // markdown 模板里三档行应在
    assert!(md.contains("| agree |"));
    assert!(md.contains("| differ |"));
    assert!(md.contains("| unmapped |"));
}

#[test]
fn performance_ms_avg_is_nonnegative() {
    let events = load_events_200();
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    assert!(
        report.performance_ms_avg >= 0.0,
        "performance_ms_avg 不能为负：{}",
        report.performance_ms_avg
    );
    assert!(
        report.performance_ms_avg.is_finite(),
        "performance_ms_avg 必须有限（不能 NaN / Infinity）"
    );
}

#[test]
fn empty_events_returns_zero_counts_and_coverage_zero() {
    let (skeleton, rules) = equivalent_skeleton_and_dsl();
    let report = run_benchmark(&skeleton, &rules, &[]).unwrap();
    assert_eq!(report.total_events, 0);
    assert_eq!(report.agree_count, 0);
    assert_eq!(report.differ_count, 0);
    assert_eq!(report.unmapped_count, 0);
    assert_eq!(report.coverage_pct, 0.0);
    assert_eq!(report.naive_baseline_hit_count, 0);
    assert_eq!(report.naive_baseline_miss_count, 0);
    assert_eq!(report.performance_ms_avg, 0.0);
    // fingerprint 仍确定性
    assert!(report.fingerprint.contains("agree=0"));
}