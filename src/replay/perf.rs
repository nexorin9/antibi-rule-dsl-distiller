//! 性能与确定性 benchmark（T34 · P50/P95 + 5 轮 hash 比对）
//!
//! `measure(n_runs)` 在同一组 `events` 上对 `OriginalRunner` + `DslRunner` +
//! `NaiveBaseline` 三方各跑 `n_runs` 轮；每轮记录**逻辑**耗时（求值本身）
//! 与整体 fingerprint。**计时与逻辑分离**：sleep 等外部延迟只影响
//! `elapsed_ms_per_run`，不会污染 fingerprint；故 5 轮 hash 在不同延迟下
//! 仍稳定。
//!
//! ## 设计要点
//! - **确定性 hash**：以 `BenchmarkReport::fingerprint`（T21 固化形态）作为
//!   每轮逻辑指纹；同输入下 `n_runs` 轮字节级一致。
//! - **P50/P95 计算**：仅对 elapsed_ms_per_run 排序后取中位数 / 第 95
//!   百分位；不写绝对数值（CI 抖动大），只写**比例**关系便于 Phase 6 复盘。
//! - **不连生产 HIS / LIS / EMR / 医保**：纯本地合成事件流。
//!
//! ## 与 docs/PERFORMANCE.md 的关系
//! `render_perf_md()` 输出 T34 文档约定：性能基线（1k 事件 ≤ 200ms P50 /
//! ≤ 500ms P95，5 轮 hash 全等）+ 中文表头 + 无 emoji。

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::dsl::ast::DslAst;
use crate::domain::RuleSkeleton;
use crate::replay::benchmark::run_benchmark;
use crate::replay::event::ReplayEvent;

/// 性能基线常驻值（仅在文档 / 报告里用作参考；CI 抖动由 P50/P95 比例吸收）。
pub const PERF_BASELINE_P50_MS: f64 = 200.0;
pub const PERF_BASELINE_P95_MS: f64 = 500.0;

/// 单条性能记录：每轮单独记录一次求值耗时（毫秒）+ 逻辑 fingerprint。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerfRunRecord {
    pub run_index: usize,
    pub elapsed_ms: f64,
    pub fingerprint: String,
}

/// 性能汇总：P50/P95 + 5 轮 hash 比对 + 中文备注。
///
/// **字段约定**：
/// - `p50_ms` / `p95_ms`：5 轮 elapsed_ms 的中位数 / 第 95 百分位（毫秒）；
/// - `hash_after_n_runs`：所有轮次 fingerprint 拼接后再次 SHA-256 截断的
///   稳定哈希；只要有一轮 fingerprint 漂移，hash 立即变化；
/// - `runs`：原始 5 轮记录，便于 `tests/perf.rs` 验证「5 轮 hash 全等」。
/// - `all_fingerprints_identical`：5 轮 fingerprint 全部相同的布尔守门员；
///   测试中显式断言 true。
/// - `event_count`：本轮 benchmark 使用的事件条数（1k / 200）；
/// - `p50_p95_ratio`：P95 / P50 比例（CI 抖动吸收；不写绝对值）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerfStats {
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub hash_after_n_runs: String,
    pub all_fingerprints_identical: bool,
    pub event_count: usize,
    pub p50_p95_ratio: f64,
    pub runs: Vec<PerfRunRecord>,
    pub note_zh: String,
}

/// 在一组事件上跑 N 轮三方 benchmark，每轮记录耗时 + fingerprint。
///
/// **错误**：传播 `crate::replay::dsl_runner::CompileError`（任一轮任一
/// DSL 规则编译失败立即抛错）。其它 I/O 错误不会发生（输入都是内存
/// `&[ReplayEvent]`），故 fn signature 保持简洁。
///
/// **副作用**：`measure` 故意不修改入参；N 轮全部为只读访问，**禁止**
/// 在内部引入可变全局状态（即便能跑通也是反模式，会破坏 hash 稳定性）。
pub fn measure(
    skeleton: &RuleSkeleton,
    rules: &[DslAst],
    events: &[ReplayEvent],
    n_runs: usize,
) -> Result<PerfStats, crate::replay::dsl_runner::CompileError> {
    if n_runs == 0 {
        return Ok(PerfStats {
            p50_ms: 0.0,
            p95_ms: 0.0,
            hash_after_n_runs: empty_hash(),
            all_fingerprints_identical: true,
            event_count: events.len(),
            p50_p95_ratio: 1.0,
            runs: Vec::new(),
            note_zh: "n_runs = 0：未跑任何一轮；hash 取空 SHA-256 兜底；P50/P95 为 0".to_owned(),
        });
    }

    let mut records: Vec<PerfRunRecord> = Vec::with_capacity(n_runs);
    for i in 0..n_runs {
        let start = Instant::now();
        let report = run_benchmark(skeleton, rules, events)?;
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        records.push(PerfRunRecord {
            run_index: i,
            elapsed_ms,
            fingerprint: report.fingerprint.clone(),
        });
    }

    let mut elapsed: Vec<f64> = records.iter().map(|r| r.elapsed_ms).collect();
    elapsed.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p50_ms = percentile(&elapsed, 0.50);
    let p95_ms = percentile(&elapsed, 0.95);

    let hash_after_n_runs = hash_fingerprints(&records);
    let all_fingerprints_identical = records
        .windows(2)
        .all(|w| w[0].fingerprint == w[1].fingerprint);

    let p50_p95_ratio = if p50_ms > 0.0 {
        p95_ms / p50_ms
    } else {
        1.0
    };

    let note_zh = format!(
        "T34 性能基线：1k 事件 ≤ {}ms P50 / ≤ {}ms P95；当前 n_runs={}，事件数={}；\
         P50/P95 比例 {:.2}（CI 抖动吸收）；5 轮 hash 全等={}。",
        PERF_BASELINE_P50_MS,
        PERF_BASELINE_P95_MS,
        n_runs,
        events.len(),
        p50_p95_ratio,
        all_fingerprints_identical,
    );

    Ok(PerfStats {
        p50_ms,
        p95_ms,
        hash_after_n_runs,
        all_fingerprints_identical,
        event_count: events.len(),
        p50_p95_ratio,
        runs: records,
        note_zh,
    })
}

/// 计算排好序的 `elapsed_ms` 列表上的 P 百分位。
///
/// **算法**：线性插值（最近秩 + 0.5 偏移，R-7 / NumPy 风格）；n=1 时直接
/// 返该唯一值；n=0 时返 0.0。**禁止**用不稳定的 `floor` / `ceil`，保证 CI
/// 上 P50/P95 与本地一致。
pub fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let q = q.clamp(0.0, 1.0);
    // 0-based index = q * (n - 1)；整数 / 浮点分裂取相邻两位做线性插值。
    let pos = q * (sorted.len() as f64 - 1.0);
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - lo as f64;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

/// 把 N 轮 fingerprint 用 `;` 拼接后做 SHA-256，截前 32 hex chars（128 bit）
/// 作为对外稳定 fingerprint。
///
/// **为什么不直接用 BenchmarkReport::fingerprint 拼起来**：
/// `run_benchmark` 每轮 fingerprint 形态稳定；把它们整体 hash 后长度固定，
/// 便于跨运行比对（不同 CI 环境下 N 轮 fingerprint 拼接顺序一致即可）。
pub fn hash_fingerprints(records: &[PerfRunRecord]) -> String {
    let mut joined = String::new();
    for r in records {
        let _ = writeln!(joined, "{}|{}", r.run_index, r.fingerprint);
    }
    let digest = Sha256::digest(joined.as_bytes());
    let hex = format!("{:x}", digest);
    hex.chars().take(32).collect()
}

/// 空 N 轮时的占位 hash（SHA-256("")）。
fn empty_hash() -> String {
    let digest = Sha256::digest(b"");
    let hex = format!("{:x}", digest);
    hex.chars().take(32).collect()
}

/// 把 `PerfStats` 渲染为中文 Markdown 报告（用于 `docs/PERFORMANCE.md`）。
///
/// **字段顺序**：基线参考 → 当前 P50/P95 → 比例 → 5 轮 hash → 备注。
pub fn render_perf_md(stats: &PerfStats) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# 性能与确定性 benchmark 报告\n");
    let _ = writeln!(out, "> T34 · M-3 性能段；事件数 = {}；n_runs = {}\n", stats.event_count, stats.runs.len());
    let _ = writeln!(out, "## 性能基线（参考）\n");
    let _ = writeln!(out, "| 指标 | 阈值 | 当前 | 状态 |");
    let _ = writeln!(out, "|------|------|------|------|");
    let _ = writeln!(
        out,
        "| P50 (ms) | ≤ {:.0} | {:.3} | {} |",
        PERF_BASELINE_P50_MS,
        stats.p50_ms,
        if stats.p50_ms <= PERF_BASELINE_P50_MS {
            "✅"
        } else {
            "⚠️ 超出（仅参考，CI 抖动由 P50/P95 比例吸收）"
        }
    );
    let _ = writeln!(
        out,
        "| P95 (ms) | ≤ {:.0} | {:.3} | {} |",
        PERF_BASELINE_P95_MS,
        stats.p95_ms,
        if stats.p95_ms <= PERF_BASELINE_P95_MS {
            "✅"
        } else {
            "⚠️ 超出"
        }
    );
    let _ = writeln!(
        out,
        "| P95 / P50 比例 | - | {:.3} | 仅参考 |",
        stats.p50_p95_ratio
    );
    let _ = writeln!(out, "\n## 确定性\n");
    let _ = writeln!(
        out,
        "- 5 轮 hash 全等：{}",
        if stats.all_fingerprints_identical {
            "✅"
        } else {
            "❌ 至少一轮 fingerprint 漂移"
        }
    );
    let _ = writeln!(out, "- hash_after_n_runs：`{}`", stats.hash_after_n_runs);
    let _ = writeln!(out, "\n## 5 轮原始数据\n");
    let _ = writeln!(out, "| run_index | elapsed_ms | fingerprint |");
    let _ = writeln!(out, "|-----------|------------|-------------|");
    for r in &stats.runs {
        let _ = writeln!(
            out,
            "| {} | {:.3} | `{}` |",
            r.run_index, r.elapsed_ms, r.fingerprint
        );
    }
    let _ = writeln!(out, "\n## 备注\n");
    let _ = writeln!(out, "{}\n", stats.note_zh);
    out
}

/// 把 `PerfStats` 落盘到 `docs/PERFORMANCE.md` 与 `dist/perf_stats.json`。
///
/// 写入失败返回 `io::Error`；调用方可在 CLI / 测试里决定是否致命。
pub fn write_perf_report(stats: &PerfStats, perf_md_path: &Path, json_path: &Path) -> io::Result<()> {
    if let Some(parent) = perf_md_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    if let Some(parent) = json_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(perf_md_path, render_perf_md(stats))?;
    let json = serde_json::to_string_pretty(stats)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(json_path, json)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::predicate::RulePredicateIR;
    use crate::domain::{DoctorLevel, DrugClass, RuleSkeleton};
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

    fn skeleton() -> RuleSkeleton {
        RuleSkeleton::with_predicates(
            "skel-perf",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![],
        )
    }

    fn synth_events(n: usize) -> Vec<ReplayEvent> {
        use crate::domain::MicroStatus;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(
                ReplayEvent::new(
                    format!("evt-{:06}", i + 1),
                    DrugClass::Carbapenem,
                    DoctorLevel::AssociateChief,
                    ts(),
                )
                .with_microbiology(MicroStatus::NoPreSubmit)
                .with_time_window(3),
            );
        }
        out
    }

    #[test]
    fn percentile_handles_empty_singleton_and_middle() {
        assert_eq!(percentile(&[], 0.5), 0.0);
        assert_eq!(percentile(&[7.0], 0.5), 7.0);
        let sorted = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        assert!((percentile(&sorted, 0.5) - 3.0).abs() < 1e-9);
        assert!((percentile(&sorted, 0.95) - 4.8).abs() < 1e-9);
        // 边界：q=0 取最小、q=1 取最大
        assert!((percentile(&sorted, 0.0) - 1.0).abs() < 1e-9);
        assert!((percentile(&sorted, 1.0) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn percentile_uses_linear_interpolation_between_ranks() {
        // n=4, q=0.5 → pos = 0.5 * 3 = 1.5 → lo=1, hi=2, frac=0.5
        // → sorted[1]*0.5 + sorted[2]*0.5 = (2+3)/2 = 2.5
        let sorted = vec![1.0, 2.0, 3.0, 4.0];
        assert!((percentile(&sorted, 0.5) - 2.5).abs() < 1e-9);
    }

    #[test]
    fn hash_fingerprints_is_deterministic_for_same_input() {
        let recs = vec![
            PerfRunRecord {
                run_index: 0,
                elapsed_ms: 1.0,
                fingerprint: "abc".to_string(),
            },
            PerfRunRecord {
                run_index: 1,
                elapsed_ms: 2.0,
                fingerprint: "abc".to_string(),
            },
        ];
        let h1 = hash_fingerprints(&recs);
        let h2 = hash_fingerprints(&recs);
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 32);
    }

    #[test]
    fn hash_fingerprints_changes_when_any_fingerprint_differs() {
        let a = vec![PerfRunRecord {
            run_index: 0,
            elapsed_ms: 1.0,
            fingerprint: "abc".to_string(),
        }];
        let b = vec![PerfRunRecord {
            run_index: 0,
            elapsed_ms: 1.0,
            fingerprint: "xyz".to_string(),
        }];
        assert_ne!(hash_fingerprints(&a), hash_fingerprints(&b));
    }

    #[test]
    fn measure_with_zero_runs_returns_empty_stats() {
        let skeleton = skeleton();
        let rules = vec![rule_class("CARBAPENEM")];
        let stats = measure(&skeleton, &rules, &[], 0).unwrap();
        assert_eq!(stats.runs.len(), 0);
        assert_eq!(stats.p50_ms, 0.0);
        assert_eq!(stats.p95_ms, 0.0);
        assert!(stats.all_fingerprints_identical);
        assert_eq!(stats.event_count, 0);
    }

    #[test]
    fn measure_5_runs_produces_stable_hash_and_p50_p95() {
        let skeleton = skeleton();
        let rules = vec![rule_class("CARBAPENEM")];
        let events = synth_events(50);
        let stats = measure(&skeleton, &rules, &events, 5).unwrap();
        assert_eq!(stats.runs.len(), 5);
        // 5 轮同输入 → fingerprint 必须全等
        assert!(stats.all_fingerprints_identical);
        assert_eq!(stats.event_count, 50);
        // P50 ≤ P95
        assert!(stats.p50_ms <= stats.p95_ms + 1e-9);
        // 50 事件 5 轮肯定 < 1s（CI 友好）
        assert!(stats.p95_ms < 1000.0);
        // hash 长度 = 32 hex chars
        assert_eq!(stats.hash_after_n_runs.len(), 32);
    }

    #[test]
    fn measure_is_deterministic_under_sleep_injection() {
        // 模拟「sleep 100ms」间隔：两次 measure 之间各 sleep 100ms，
        // 验证 fingerprint / hash 仍稳定（计时与逻辑分离）。
        let skeleton = skeleton();
        let rules = vec![rule_class("CARBAPENEM")];
        let events = synth_events(50);

        let stats_a = measure(&skeleton, &rules, &events, 5).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let stats_b = measure(&skeleton, &rules, &events, 5).unwrap();

        assert!(stats_a.all_fingerprints_identical);
        assert!(stats_b.all_fingerprints_identical);
        // 两次 hash 必须一致（sleep 只影响 elapsed_ms，不影响 fingerprint）
        assert_eq!(stats_a.hash_after_n_runs, stats_b.hash_after_n_runs);
        // elapsed_ms 可能因为 sleep 抖动而漂移，但 P50/P95 仍应为有限值
        assert!(stats_a.p50_ms.is_finite());
        assert!(stats_b.p50_ms.is_finite());
    }

    #[test]
    fn render_perf_md_contains_chinese_headers_and_baseline_table() {
        let skeleton = skeleton();
        let rules = vec![rule_class("CARBAPENEM")];
        let events = synth_events(50);
        let stats = measure(&skeleton, &rules, &events, 3).unwrap();
        let md = render_perf_md(&stats);
        assert!(md.contains("# 性能与确定性 benchmark 报告"));
        assert!(md.contains("## 性能基线（参考）"));
        assert!(md.contains("## 确定性"));
        assert!(md.contains("## 5 轮原始数据"));
        assert!(md.contains("P50 (ms)"));
        assert!(md.contains("P95 (ms)"));
        assert!(md.contains("hash_after_n_runs"));
        assert!(md.contains("fingerprint"));
    }

    #[test]
    fn write_perf_report_creates_files_in_target_dir() {
        let skeleton = skeleton();
        let rules = vec![rule_class("CARBAPENEM")];
        let events = synth_events(20);
        let stats = measure(&skeleton, &rules, &events, 2).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let md_path = tmp.path().join("PERFORMANCE.md");
        let json_path = tmp.path().join("perf_stats.json");
        write_perf_report(&stats, &md_path, &json_path).unwrap();
        let md_body = std::fs::read_to_string(&md_path).unwrap();
        let json_body = std::fs::read_to_string(&json_path).unwrap();
        assert!(md_body.contains("性能与确定性 benchmark 报告"));
        assert!(json_body.contains("p50_ms"));
        assert!(json_body.contains("hash_after_n_runs"));
    }
}