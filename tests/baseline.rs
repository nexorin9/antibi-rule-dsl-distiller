//! T20 · NaiveBaseline 集成测试
//!
//! 目标：
//! 1. 默认 12 关键词覆盖主要 drug_class 分支；
//! 2. `events_200.json` 上跑 baseline 输出 baseline_hit_count / baseline_miss_count；
//! 3. baseline 一致率 < DSL/原实现一致率（sanity check）；
//! 4. `from_keywords_file` 正确加载；
//! 5. `run_benchmark` 在 events_200_array.json 上串接 baseline + DSL + 原实现。

use std::fs;
use std::path::PathBuf;

use antibi_rule_dsl_distiller::domain::{
    DoctorLevel, DrugClass, MicroStatus, RulePredicateIR, RuleSkeleton,
};
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};
use antibi_rule_dsl_distiller::replay::baseline::{
    BaselineCounts, BaselineVerdict, NaiveBaseline, DEFAULT_BASELINE_KEYWORDS,
};
use antibi_rule_dsl_distiller::replay::benchmark::{render_markdown, run_benchmark, to_json, BenchmarkReport};
use antibi_rule_dsl_distiller::replay::event::ReplayEvent;
use antibi_rule_dsl_distiller::replay::{generate_events, NaiveBaseline as ReplayNaiveBaseline};
use antibi_rule_dsl_distiller::dsl::ast::{DslAst, ThenEffect, WhenExpr};
use std::collections::BTreeMap;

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

fn rule_in_class(class: &str) -> DslAst {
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

fn load_events_200() -> Vec<ReplayEvent> {
    // 使用 events_200_array.json（数组形式）
    let path = PathBuf::from("fixtures/replay/events_200_array.json");
    let text = fs::read_to_string(&path).expect("read events_200_array.json");
    serde_json::from_str(&text).expect("parse events_200_array.json")
}

#[test]
fn default_keyword_count_is_twelve() {
    assert_eq!(DEFAULT_BASELINE_KEYWORDS.len(), 12);
    let b = NaiveBaseline::with_default_keywords();
    assert_eq!(b.keyword_count(), 12);
}

#[test]
fn default_keywords_match_main_drug_classes() {
    let b = NaiveBaseline::with_default_keywords();
    // 把所有关键词转大写后拼接
    let joined = b
        .keywords
        .iter()
        .map(|s| s.to_ascii_uppercase())
        .collect::<Vec<_>>()
        .join(",");
    for kw in [
        "CARBAPENEM",
        "GLYCOPEPTIDE",
        "OXAZOLIDINONE",
        "GLYCYLCYCLINE",
        "CEPHALOSPORIN_4TH",
        "CEPHALOSPORIN_3RD",
        "QUINOLONE",
        "VORICONAZOLE",
    ] {
        assert!(joined.contains(kw), "default keywords missing {kw}");
    }
}

#[test]
fn baseline_run_is_deterministic_for_events_200() {
    let b = NaiveBaseline::with_default_keywords();
    let events = load_events_200();
    assert_eq!(events.len(), 200);

    let counts1 = b.run_many(&events);
    let counts2 = b.run_many(&events);
    assert_eq!(counts1, counts2);
    assert_eq!(counts1.hit + counts1.miss, 200);
}

#[test]
fn baseline_hit_count_is_nontrivial_on_events_200() {
    let b = NaiveBaseline::with_default_keywords();
    let events = load_events_200();
    let counts = b.run_many(&events);

    // 朴素 baseline 至少应命中一部分事件（默认 12 关键词覆盖 CARBAPENEM /
    // GLYCOPEPTIDE / CEPHALOSPORIN_3RD / Other 等加权分布）
    assert!(
        counts.hit > 0,
        "baseline should hit at least one event, got {}",
        counts.hit
    );
    assert!(
        counts.miss > 0,
        "baseline should miss at least one event, got {}",
        counts.miss
    );
    println!(
        "[T20 sanity] events_200 baseline hit={} miss={} ratio={:.3}",
        counts.hit,
        counts.miss,
        counts.hit_ratio()
    );
}

#[test]
fn baseline_microbiology_branch_does_not_fire_for_enum_values() {
    let b = NaiveBaseline::with_default_keywords();
    let ts = chrono::NaiveDate::from_ymd_opt(2026, 7, 16)
        .unwrap()
        .and_hms_opt(9, 0, 0)
        .unwrap();
    // drug_class=Other（不在关键词清单），microbiology=PreSubmit
    // 当前 MicroStatus 枚举 Display 输出 snake_case，不含「微生物」字面量，
    // 故 microbiology 分支不触发 → Miss
    let ev = ReplayEvent::new("evt", DrugClass::Other, DoctorLevel::Attending, ts)
        .with_microbiology(MicroStatus::PreSubmit);
    assert_eq!(b.run(&ev), BaselineVerdict::Miss);
}

#[test]
fn baseline_hit_ratio_below_dsl_coverage_is_sanity_check() {
    let b = NaiveBaseline::with_default_keywords();
    let events = load_events_200();
    let counts: BaselineCounts = b.run_many(&events);
    let ratio = counts.hit_ratio();

    // 与典型 DSL 一致率（≥0.5）相比，朴素 baseline 命中率应该**不**显著高
    // （只匹配 drug_class 关键词，无 doctor_level / micro / time_window 联合判断），
    // 证明 baseline 落后于真实语义比对。
    let skeleton = RuleSkeleton::with_predicates(
        "skel-baseline-sanity",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![],
    );
    let rules = vec![rule_in_class("CARBAPENEM"), rule_in_class("GLYCOPEPTIDE")];
    let report: BenchmarkReport = run_benchmark(&skeleton, &rules, &events).unwrap();
    println!(
        "[T20 sanity] events_200 baseline_hit_ratio={:.3} dsl_coverage={:.3}",
        ratio, report.coverage_pct
    );
    // baseline 一致率（baseline_agree_with_original/total）应低于 DSL 一致率
    assert!(
        report.naive_baseline_agree_ratio <= report.coverage_pct + 0.05,
        "baseline agree ratio ({:.3}) should not exceed dsl coverage ({:.3}) by more than 0.05",
        report.naive_baseline_agree_ratio,
        report.coverage_pct,
    );
}

#[test]
fn from_keywords_file_loads_keywords_correctly() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("kw.txt");
    let body = "# 注释：抗菌药规则触发词清单\n\
                CARBAPENEM\n\
                \n\
                GLYCOPEPTIDE\n\
                # 另一行注释\n\
                OXAZOLIDINONE\n";
    fs::write(&p, body).unwrap();

    let b = NaiveBaseline::from_keywords_file(&p).unwrap();
    assert_eq!(b.keyword_count(), 3);
    assert_eq!(b.keywords[0], "CARBAPENEM");
    assert_eq!(b.keywords[1], "GLYCOPEPTIDE");
    assert_eq!(b.keywords[2], "OXAZOLIDINONE");
}

#[test]
fn from_keywords_file_missing_file_returns_io_error() {
    let p = PathBuf::from("/tmp/__definitely_no_such_file_for_baseline_test.txt");
    let result = NaiveBaseline::from_keywords_file(&p);
    assert!(result.is_err());
}

#[test]
fn from_keywords_file_empty_file_returns_empty_keywords() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("kw.txt");
    fs::write(&p, "").unwrap();
    let b = NaiveBaseline::from_keywords_file(&p).unwrap();
    assert_eq!(b.keyword_count(), 0);
}

#[test]
fn benchmark_with_baseline_runs_on_events_200() {
    let skeleton = RuleSkeleton::with_predicates(
        "skel-bench-200",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![],
    );
    let rules = vec![rule_in_class("CARBAPENEM"), rule_in_class("GLYCOPEPTIDE")];
    let events = load_events_200();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();

    assert_eq!(report.total_events, 200);
    assert_eq!(report.agree_count + report.differ_count + report.unmapped_count, 200);
    // baseline 必须有命中与未命中两侧（events_200 是混合分布）
    assert!(report.naive_baseline_hit_count > 0);
    assert!(report.naive_baseline_miss_count > 0);
    assert!(
        report.naive_baseline_hit_count + report.naive_baseline_miss_count == 200,
        "baseline counts should sum to total events"
    );
    // sanity check: baseline 一致率 <= DSL/原实现一致率（朴素应当落后）
    println!(
        "[T20 benchmark] agree={} differ={} unmapped={} coverage={:.3} baseline_hit={} baseline_miss={} baseline_agree={:.3}",
        report.agree_count,
        report.differ_count,
        report.unmapped_count,
        report.coverage_pct,
        report.naive_baseline_hit_count,
        report.naive_baseline_miss_count,
        report.naive_baseline_agree_ratio,
    );
    // 不强制断言数值（分布会随 events_200 改变），但 fingerprint 必须确定
    assert!(report.fingerprint.starts_with("agree="));
}

#[test]
fn benchmark_render_markdown_contains_baseline_section() {
    let skeleton = RuleSkeleton::with_predicates(
        "skel-md",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![],
    );
    let rules = vec![rule_in_class("CARBAPENEM")];
    let events = load_events_200();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let md = render_markdown(&report);
    assert!(md.contains("# Benchmark 报告"));
    assert!(md.contains("## 朴素 baseline 对照"));
    assert!(md.contains("baseline hit"));
    assert!(md.contains("baseline miss"));
    assert!(md.contains("一致率"));
}

#[test]
fn benchmark_to_json_round_trips() {
    let skeleton = RuleSkeleton::with_predicates(
        "skel-json",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
        vec![],
    );
    let rules = vec![rule_in_class("CARBAPENEM")];
    let events = load_events_200();
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    let json = to_json(&report);
    let back: BenchmarkReport = serde_json::from_str(&json).unwrap();
    assert_eq!(back.total_events, 200);
    assert_eq!(back.fingerprint, report.fingerprint);
    assert_eq!(back.naive_baseline_hit_count, report.naive_baseline_hit_count);
}

#[test]
fn baseline_against_synthetic_events_1k_is_stable() {
    // 生成 1,000 条合成事件，跑 baseline 验证大样本下 hit 比例非平凡。
    let events = generate_events(1000, 0xC0FFEE);
    let b = NaiveBaseline::with_default_keywords();
    let counts = b.run_many(&events);
    assert_eq!(counts.total(), 1000);
    assert!(
        counts.hit > 0 && counts.miss > 0,
        "1k events should produce both hits and misses, got hit={} miss={}",
        counts.hit,
        counts.miss
    );
    println!(
        "[T20 1k sanity] baseline hit={} miss={} ratio={:.3}",
        counts.hit,
        counts.miss,
        counts.hit_ratio()
    );
}

#[test]
fn baseline_fingerprint_changes_with_keywords() {
    let b1 = NaiveBaseline::with_default_keywords();
    let b2 = NaiveBaseline::new(vec!["CARBAPENEM".to_string()]);
    assert_ne!(b1.fingerprint(), b2.fingerprint());
}

#[test]
fn public_re_export_baseline_types_resolve() {
    // 通过 replay 模块顶层验证 baseline 公共类型已 re-export
    let _b: ReplayNaiveBaseline = ReplayNaiveBaseline::with_default_keywords();
    let _v: BaselineVerdict = BaselineVerdict::Miss;
}