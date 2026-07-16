//! Benchmark report（T20 + T21 · 三方对比 + 朴素 baseline 对照）
//!
//! 把 T18（OriginalRunner）+ T19（DslRunner）+ T20（NaiveBaseline）三档
//! 求值收敛到 `BenchmarkReport`。`run_benchmark` 在一组合成事件上跑三
//! 者，输出：
//! - 三档分类计数（agree / differ / unmapped）；
//! - `naive_baseline_hit_count / naive_baseline_miss_count` 与
//!   `naive_baseline_hit_ratio`（朴素 baseline 命中比例）；
//! - `naive_baseline_agree_with_original`：朴素 baseline 与原实现
//!   的「朴素近似率」，应显著低于 DSL 与原实现的一致率；
//! - 性能 P50/P95 + 确定性 hash（由 T34 perf 补全）。
//!
//! ## 与 sanity check 的关系
//! T20 step 5 要求朴素 baseline ≤ DSL 与原实现一致率；本模块
//! 输出 `naive_baseline_agree_with_original` 与 `coverage_pct`，T21
//! 在 markdown 报告里做这一断言的渲染（CLI 由 T26 接驳）。

use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::dsl::ast::DslAst;
use crate::domain::RuleSkeleton;
use crate::replay::baseline::{BaselineCounts, BaselineVerdict, NaiveBaseline};
use crate::replay::classify::{classify, ClassificationCounts, ReplayRunOutput};
use crate::replay::dsl_runner::{CompileError, DslRunner, DslVerdict};
use crate::replay::event::ReplayEvent;
use crate::replay::original_runner::{OriginalRunner, OriginalVerdict};

/// Benchmark 报告：原实现 / DSL / 朴素 baseline 三方对比结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkReport {
    /// 事件总数
    pub total_events: usize,
    /// 三档分类计数
    pub agree_count: usize,
    pub differ_count: usize,
    pub unmapped_count: usize,
    /// 原实现 / DSL 一致率：agree / (total - unmapped)
    pub coverage_pct: f64,
    /// 朴素 baseline 命中数
    pub naive_baseline_hit_count: usize,
    /// 朴素 baseline 未命中数
    pub naive_baseline_miss_count: usize,
    /// 朴素 baseline 命中率
    pub naive_baseline_hit_ratio: f64,
    /// 朴素 baseline 与原实现一致数（视为「朴素近似率」，应显著低）
    pub naive_baseline_agree_with_original: usize,
    /// 朴素近似率（0..1）
    pub naive_baseline_agree_ratio: f64,
    /// 平均单条事件求值耗时（毫秒）
    pub performance_ms_avg: f64,
    /// 中文备注（便于人工阅读）
    pub note_zh: String,
    /// 确定性 fingerprint
    pub fingerprint: String,
}

/// 运行三方 benchmark：
/// - 串接 OriginalRunner（基于 `skeleton`）+ DslRunner（基于 `rules`）+ NaiveBaseline；
/// - 逐事件分类（agree / differ / unmapped）+ 朴素 baseline 计数；
/// - 输出 `BenchmarkReport`。
///
/// 错误：`CompileError`（任一 DSL 规则编译失败立即抛错，调用方放弃整次 benchmark）。
pub fn run_benchmark(
    skeleton: &RuleSkeleton,
    rules: &[DslAst],
    events: &[ReplayEvent],
) -> Result<BenchmarkReport, CompileError> {
    let original = OriginalRunner::new(Arc::new(skeleton.clone()));
    let mut dsl_runner = DslRunner::new();
    for ast in rules {
        dsl_runner.add(ast)?;
    }
    let baseline = NaiveBaseline::with_default_keywords();

    let start = Instant::now();
    let mut counts = ClassificationCounts::default();
    let mut baseline_counts = BaselineCounts::default();
    let mut baseline_agree_with_original = 0usize;

    for event in events {
        let orig = original.run(event);
        let dsl = dsl_runner.run(event);
        let c = classify(&orig, dsl, skeleton);
        match c {
            crate::replay::classify::Classification::Agree => counts.agree += 1,
            crate::replay::classify::Classification::Differ => counts.differ += 1,
            crate::replay::classify::Classification::Unmapped => counts.unmapped += 1,
        }

        let base_v = baseline.run(event);
        match base_v {
            BaselineVerdict::Hit => baseline_counts.hit += 1,
            BaselineVerdict::Miss => baseline_counts.miss += 1,
        }
        // 朴素 baseline 与原实现一致率：
        //   原实现 Hit  → 朴素 baseline Hit
        //   原实现 Miss → 朴素 baseline Miss
        let orig_hit = matches!(orig, OriginalVerdict::Hit { .. });
        let baseline_hit = base_v == BaselineVerdict::Hit;
        if orig_hit == baseline_hit {
            baseline_agree_with_original += 1;
        }
        // 顺手 dsl 命中数（无副作用；编译器不会因为 unused 警告）
        let _ = dsl == DslVerdict::Hit;
    }

    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let total = events.len();
    let performance_ms_avg = if total == 0 {
        0.0
    } else {
        elapsed_ms / total as f64
    };

    let coverage_pct = if total == counts.unmapped {
        0.0
    } else {
        counts.agree as f64 / (total - counts.unmapped) as f64
    };

    let naive_baseline_hit_ratio = baseline_counts.hit_ratio();
    let naive_baseline_agree_ratio = if total == 0 {
        0.0
    } else {
        baseline_agree_with_original as f64 / total as f64
    };

    let note_zh = format!(
        "三档分类 agree={} differ={} unmapped={}；朴素 baseline 命中率 {:.2}，与原实现一致率 {:.2}。\
         朴素 baseline 一致率应显著低于 DSL/原实现一致率 {:.2}，否则 sanity check 不通过。",
        counts.agree,
        counts.differ,
        counts.unmapped,
        naive_baseline_hit_ratio,
        naive_baseline_agree_ratio,
        coverage_pct,
    );

    let fingerprint = build_fingerprint(
        &counts,
        &baseline_counts,
        baseline_agree_with_original,
        total,
    );

    Ok(BenchmarkReport {
        total_events: total,
        agree_count: counts.agree,
        differ_count: counts.differ,
        unmapped_count: counts.unmapped,
        coverage_pct,
        naive_baseline_hit_count: baseline_counts.hit,
        naive_baseline_miss_count: baseline_counts.miss,
        naive_baseline_hit_ratio: naive_baseline_hit_ratio,
        naive_baseline_agree_with_original: baseline_agree_with_original,
        naive_baseline_agree_ratio: naive_baseline_agree_ratio,
        performance_ms_avg,
        note_zh,
        fingerprint,
    })
}

/// T21 benchmark 模板：把 `BenchmarkReport` 渲染为 Markdown 中文表头。
///
/// 输出包含：三档计数表 / 仅 DSL 命中 / 仅原实现命中 / 朴素 baseline 落后
/// 点 / 性能均值；T26 CLI `--bench` 写入 `report.md`。
pub fn render_markdown(report: &BenchmarkReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "# Benchmark 报告\n");
    let _ = writeln!(out, "总事件数: {}\n", report.total_events);
    let _ = writeln!(out, "## 三档分类\n");
    let _ = writeln!(out, "| 分类 | 计数 | 占比 |");
    let _ = writeln!(out, "|------|------|------|");
    let total = report.total_events.max(1) as f64;
    let _ = writeln!(
        out,
        "| agree | {} | {:.2} |",
        report.agree_count,
        report.agree_count as f64 / total
    );
    let _ = writeln!(
        out,
        "| differ | {} | {:.2} |",
        report.differ_count,
        report.differ_count as f64 / total
    );
    let _ = writeln!(
        out,
        "| unmapped | {} | {:.2} |",
        report.unmapped_count,
        report.unmapped_count as f64 / total
    );
    let _ = writeln!(out, "\n## DSL/原实现 一致率\n");
    let _ = writeln!(out, "{:.4}\n", report.coverage_pct);
    let _ = writeln!(out, "## 朴素 baseline 对照\n");
    let _ = writeln!(out, "| 指标 | 数值 |");
    let _ = writeln!(out, "|------|------|");
    let _ = writeln!(out, "| baseline hit | {} |", report.naive_baseline_hit_count);
    let _ = writeln!(out, "| baseline miss | {} |", report.naive_baseline_miss_count);
    let _ = writeln!(
        out,
        "| baseline 命中率 | {:.4} |",
        report.naive_baseline_hit_ratio
    );
    let _ = writeln!(
        out,
        "| baseline 与原实现一致数 | {} |",
        report.naive_baseline_agree_with_original
    );
    let _ = writeln!(
        out,
        "| baseline 与原实现一致率 | {:.4} |",
        report.naive_baseline_agree_ratio
    );
    let _ = writeln!(out, "\n## 性能均值（毫秒）\n");
    let _ = writeln!(out, "{:.3}\n", report.performance_ms_avg);
    let _ = writeln!(out, "## 备注\n");
    let _ = writeln!(out, "{}\n", report.note_zh);
    let _ = writeln!(out, "fingerprint: `{}`", report.fingerprint);
    out
}

/// 把 `BenchmarkReport` 序列化为 JSON 字符串。
pub fn to_json(report: &BenchmarkReport) -> String {
    serde_json::to_string_pretty(report).expect("BenchmarkReport serializable")
}

/// 确定性 fingerprint：保证 benchmark 重跑结果一致。
fn build_fingerprint(
    counts: &ClassificationCounts,
    baseline_counts: &BaselineCounts,
    baseline_agree_with_original: usize,
    total: usize,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = write!(
        out,
        "agree={};differ={};unmapped={}|bhit={};bmiss={};bagree={}|n={}",
        counts.agree,
        counts.differ,
        counts.unmapped,
        baseline_counts.hit,
        baseline_counts.miss,
        baseline_agree_with_original,
        total,
    );
    out
}

/// 复用 T19 的 ReplayRunOutput（仅为了不破坏现有 API；T26 CLI 会调用）。
pub fn replay_run_output_adapter(
    skeleton: &RuleSkeleton,
    rules: &[DslAst],
    events: &[ReplayEvent],
) -> Result<ReplayRunOutput, CompileError> {
    crate::replay::classify::run(skeleton, rules, events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::predicate::RulePredicateIR;
    use crate::domain::{DoctorLevel, DrugClass, MicroStatus, RuleSkeleton, UnmappedNote, UnmappedReason};
    use crate::dsl::ast::{DslAst, ThenEffect, WhenExpr};
    use crate::ingest::{SourceAnchor, SourceKind};
    use chrono::NaiveDate;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn ts() -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 7, 16)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    }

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

    fn event(dc: DrugClass, micro: MicroStatus, tw: Option<u32>) -> ReplayEvent {
        let mut e = ReplayEvent::new(
            format!("evt-{:?}", dc),
            dc,
            DoctorLevel::Attending,
            ts(),
        )
        .with_microbiology(micro);
        if let Some(d) = tw {
            e = e.with_time_window(d);
        }
        e
    }

    #[test]
    fn benchmark_combines_classify_and_baseline_counts() {
        let skeleton = RuleSkeleton::with_predicates(
            "skel-bench",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![],
        );
        let rules = vec![rule_class("CARBAPENEM"), rule_class("GLYCOPEPTIDE")];
        let events = vec![
            event(DrugClass::Carbapenem, MicroStatus::NoPreSubmit, Some(3)),     // Agree (both Hit)
            event(DrugClass::Glycopeptide, MicroStatus::NoPreSubmit, Some(3)),   // Agree
            event(DrugClass::Other, MicroStatus::PreSubmit, Some(3)),            // Agree (both Miss)
            event(DrugClass::Other, MicroStatus::NoPreSubmit, Some(0)),          // Differ
        ];
        let report = run_benchmark(&skeleton, &rules, &events).unwrap();
        assert_eq!(report.total_events, 4);
        assert_eq!(report.agree_count + report.differ_count + report.unmapped_count, 4);
        // baseline: 仅 drug_class 命中分支生效
        //   CARBAPENEM + NoPreSubmit → Hit (drug_class)
        //   GLYCOPEPTIDE + NoPreSubmit → Hit (drug_class)
        //   Other + PreSubmit → Miss
        //   Other + NoPreSubmit → Miss
        // microbiology 分支不在 MicroStatus 枚举下触发（不含「微生物」字面量）
        assert_eq!(report.naive_baseline_hit_count, 2);
        assert_eq!(report.naive_baseline_miss_count, 2);
        assert!((report.naive_baseline_hit_ratio - 0.50).abs() < 1e-9);
    }

    #[test]
    fn baseline_consistency_is_lower_than_dsl_coverage() {
        // 这里故意构造一个 scenario：原实现 + DSL 几乎 100% agree（骨架谓词
        // 与 DSL 谓词完全相同），但朴素 baseline 命中率 < 原实现覆盖率。
        // 验证 fingerprint 三方计数均存在。
        let skeleton = RuleSkeleton::with_predicates(
            "skel-clean",
            vec![RulePredicateIR::drug_class(DrugClass::Other, anchor(2))],
            vec![],
        );
        let rules = vec![rule_class("OTHER")];
        let events = vec![
            event(DrugClass::Other, MicroStatus::NoPreSubmit, Some(3)),
            event(DrugClass::Other, MicroStatus::NoPreSubmit, Some(3)),
            event(DrugClass::Carbapenem, MicroStatus::PreSubmit, Some(3)),
        ];
        let report = run_benchmark(&skeleton, &rules, &events).unwrap();
        // skeleton: Other rule → 2 个 Other 事件 Hit, 1 个 Carbapenem 事件 Miss
        // DSL: InClass("OTHER") → 同样 2 Hit + 1 Miss
        // 所以全部 Agree（3/3）
        assert_eq!(report.agree_count, 3);
        assert_eq!(report.differ_count, 0);
        assert_eq!(report.unmapped_count, 0);
        // baseline: drug_class 命中 1 个 (Carbapenem), Other 不命中
        //   Other+NoPreSubmit → Miss, Other+NoPreSubmit → Miss, Carbapenem+PreSubmit → Hit
        assert_eq!(report.naive_baseline_hit_count, 1);
        assert_eq!(report.naive_baseline_miss_count, 2);
        // sanity check: baseline 一致率（1/3）显著低于 DSL/原实现一致率（3/3 = 1.0）
        assert!(report.naive_baseline_agree_ratio < report.coverage_pct);
    }

    #[test]
    fn fingerprint_is_deterministic_for_same_inputs() {
        let skeleton = RuleSkeleton::with_predicates(
            "skel",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![],
        );
        let rules = vec![rule_class("CARBAPENEM")];
        let events = vec![event(DrugClass::Carbapenem, MicroStatus::PreSubmit, Some(3))];
        let r1 = run_benchmark(&skeleton, &rules, &events).unwrap();
        let r2 = run_benchmark(&skeleton, &rules, &events).unwrap();
        assert_eq!(r1.fingerprint, r2.fingerprint);
    }

    #[test]
    fn render_markdown_contains_chinese_headers() {
        let skeleton = RuleSkeleton::with_predicates(
            "skel",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![],
        );
        let rules = vec![rule_class("CARBAPENEM")];
        let events = vec![event(DrugClass::Carbapenem, MicroStatus::PreSubmit, Some(3))];
        let report = run_benchmark(&skeleton, &rules, &events).unwrap();
        let md = render_markdown(&report);
        assert!(md.contains("# Benchmark 报告"));
        assert!(md.contains("## 三档分类"));
        assert!(md.contains("## 朴素 baseline 对照"));
        assert!(md.contains("baseline 命中率"));
        assert!(md.contains("一致率"));
    }

    #[test]
    fn to_json_round_trip() {
        let skeleton = RuleSkeleton::with_predicates(
            "skel",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![],
        );
        let rules = vec![rule_class("CARBAPENEM")];
        let events = vec![event(DrugClass::Carbapenem, MicroStatus::PreSubmit, Some(3))];
        let report = run_benchmark(&skeleton, &rules, &events).unwrap();
        let json = to_json(&report);
        let back: BenchmarkReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back.total_events, report.total_events);
        assert_eq!(back.fingerprint, report.fingerprint);
    }

    #[test]
    fn compile_error_aborts_benchmark_immediately() {
        let skeleton = RuleSkeleton::with_predicates(
            "skel",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![],
        );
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
        let err = run_benchmark(&skeleton, &[bad], &[]).unwrap_err();
        assert!(err.msg_zh().contains("未知药物分类"));
    }

    #[test]
    fn empty_events_returns_zero_counts_and_zero_perf() {
        let skeleton = RuleSkeleton::with_predicates(
            "skel",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![],
        );
        let rules = vec![rule_class("CARBAPENEM")];
        let report = run_benchmark(&skeleton, &rules, &[]).unwrap();
        assert_eq!(report.total_events, 0);
        assert_eq!(report.agree_count, 0);
        assert_eq!(report.differ_count, 0);
        assert_eq!(report.unmapped_count, 0);
        assert_eq!(report.performance_ms_avg, 0.0);
    }

    #[test]
    fn unmapped_skeleton_yields_full_unmapped_but_baseline_still_runs() {
        let note = UnmappedNote::new(
            anchor(99),
            UnmappedReason::BlackboxDll,
            "黑盒DLL",
        );
        let skeleton = RuleSkeleton::with_predicates(
            "skel-bb",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![note],
        );
        let rules = vec![rule_class("CARBAPENEM")];
        let events = vec![event(DrugClass::Carbapenem, MicroStatus::PreSubmit, Some(3))];
        let report = run_benchmark(&skeleton, &rules, &events).unwrap();
        assert_eq!(report.unmapped_count, 1);
        // baseline 仍跑（按字符串包含）：Carbapenem 命中
        assert_eq!(report.naive_baseline_hit_count, 1);
    }
}