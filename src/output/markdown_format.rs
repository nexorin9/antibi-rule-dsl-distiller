//! Markdown 输出格式化器（T28）。
//!
//! 为三类核心报告各写一份中文 Markdown 模板，所有模板严格遵守
//! 「中文表头 + 中文列名 + 中文段落」三段式，禁止英文 column name，便于
//! 临床药师 / 信息科阅读。
//!
//! | 模板函数 | 报告类型 | 输出文件名 |
//! |----------|----------|------------|
//! | [`render_skeleton_report_md`] | `SkeletonReport`    | `skeleton_report.md` |
//! | [`render_benchmark_report_md`] | `BenchmarkReport`   | `benchmark_report.md` |
//! | [`render_verify_report_md`]    | `verify` 子命令结论 | `verify_report.md` |
//!
//! **设计原则**（T28 step 2）：
//! 1. 模板字符串用 `writeln!` 拼装，避免宏嵌套混乱；
//! 2. 表格列名固定中文（`计数 / 占比 / 指标 / 数值 / 规则 ID / 分类 / 中文
//!    说明`），与 README / docs 风格一致；
//! 3. 任何阶段错误在 Markdown 末尾以「附录：错误列表」段呈现，便于人工
//!    对照；
//! 4. 不调用 LLM；纯模板确定性。
//!
//! stdout 大小守门与 json_format.rs 一致：Markdown 落 `--out-dir/<file>`，
//! stdout 仅打印关键路径。

use std::fmt::Write as _;
use std::path::Path;

use crate::audit::verify::VerifyOutcome;
use crate::output::json_format::{BenchmarkReport, SkeletonReport};

// =============================================================================
// T28 step 2 — 三类报告的 Markdown 模板
// =============================================================================

/// 把 `SkeletonReport` 渲染为 `skeleton_report.md` 中文内容。
///
/// 形态：
/// ```markdown
/// # 反迁移核骨架报告
///
/// ## 元信息
/// - 输入目录: ...
/// - 输出目录: ...
/// - 生成时间: ...
/// - 操作者: ...
/// - 引擎版本: ...
///
/// ## 汇总
/// | 指标 | 数值 |
/// | ... | ... |
///
/// ## 骨架列表（按 skeleton_id 字典序）
/// | skeleton_id | 谓词数 | 非空 | 文件来源 | 行范围 |
/// | ... | ... | ... | ... | ... |
///
/// ## 未映射节点
/// | reason | file_path | line | col | 中文提示 |
/// | ... | ... | ... | ... | ... |
/// ```
pub fn render_skeleton_report_md(report: &SkeletonReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# 反迁移核骨架报告\n");
    let _ = writeln!(out, "## 元信息\n");
    let _ = writeln!(out, "- 输入目录: `{}`", report.meta.input_dir.display());
    let _ = writeln!(out, "- 输出目录: `{}`", report.meta.out_dir.display());
    let _ = writeln!(out, "- 生成时间: `{}`", report.meta.generated_at);
    let _ = writeln!(out, "- 操作者: `{}`", report.meta.operator);
    let _ = writeln!(out, "- 引擎版本: `{}`", report.meta.engine_version);
    let _ = writeln!(out, "- schema: `{}`（版本 `{}`）\n", report.schema, report.schema_version);

    let _ = writeln!(out, "## 汇总\n");
    let _ = writeln!(out, "| 指标 | 数值 |");
    let _ = writeln!(out, "|------|------|");
    let _ = writeln!(out, "| 事实数 | {} |", report.summary.fact_count);
    let _ = writeln!(out, "| 骨架总数 | {} |", report.summary.skeleton_count);
    let _ = writeln!(out, "| 非空骨架数 | {} |", report.summary.non_empty_skeleton_count);
    let _ = writeln!(out, "| 谓词总数 | {} |", report.summary.predicate_count);
    let _ = writeln!(out, "| 未映射节点数 | {} |", report.summary.unmapped_count);
    let _ = writeln!(out, "\n### 按 UnmappedReason 分桶\n");
    let _ = writeln!(out, "| reason | 计数 |");
    let _ = writeln!(out, "|--------|------|");
    for (reason, count) in &report.summary.unmapped_by_reason {
        let _ = writeln!(out, "| `{reason}` | {count} |");
    }
    if report.summary.unmapped_by_reason.is_empty() {
        let _ = writeln!(out, "| （无） | 0 |");
    }

    let _ = writeln!(out, "\n## 骨架列表（按 skeleton_id 字典序）\n");
    let _ = writeln!(
        out,
        "| skeleton_id | 谓词数 | 非空 | 文件来源 | 行范围 |"
    );
    let _ = writeln!(out, "|-------------|--------|------|----------|--------|");
    for s in &report.skeletons {
        let (file_summary, line_summary) = summarise_anchors(&s.source_anchors);
        let _ = writeln!(
            out,
            "| `{}` | {} | {} | {} | {} |",
            s.skeleton_id,
            s.predicate_count(),
            if s.is_empty { "否" } else { "是" },
            file_summary,
            line_summary,
        );
    }

    let _ = writeln!(out, "\n## 未映射节点\n");
    let _ = writeln!(out, "| reason | file_path | line | col | 中文提示 |");
    let _ = writeln!(out, "|--------|-----------|------|-----|----------|");
    for n in &report.unmapped_notes {
        let _ = writeln!(
            out,
            "| `{}` | `{}` | {} | {} | {} |",
            n.reason.as_snake(),
            n.source_anchor.file_path.display(),
            n.source_anchor.line,
            n.source_anchor.col,
            n.hint_zh,
        );
    }

    out
}

/// 把 `BenchmarkReport` 渲染为 `benchmark_report.md` 中文内容。
///
/// 形态：
/// ```markdown
/// # Benchmark 报告
///
/// ## 三档分类
/// | 分类 | 计数 | 占比 |
/// |------|------|------|
/// | agree | ... | ... |
/// | differ | ... | ... |
/// | unmapped | ... | ... |
///
/// ## DSL/原实现 一致率
/// 0.7500
///
/// ## 朴素 baseline 对照
/// | 指标 | 数值 |
/// | ... | ... |
///
/// ## 性能均值（毫秒）
/// 0.123
///
/// ## 备注
/// <中文一句话>
///
/// ## 附录
/// - fingerprint: `xxx`
/// - schema: `antibi.benchmark_report.v1`
/// ```
pub fn render_benchmark_report_md(report: &BenchmarkReport) -> String {
    let mut out = String::new();
    let total = report.total_events.max(1) as f64;
    let _ = writeln!(out, "# Benchmark 报告\n");
    let _ = writeln!(out, "总事件数: {}\n", report.total_events);

    let _ = writeln!(out, "## 三档分类\n");
    let _ = writeln!(out, "| 分类 | 计数 | 占比 |");
    let _ = writeln!(out, "|------|------|------|");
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

    let _ = writeln!(out, "## 附录\n");
    let _ = writeln!(out, "- fingerprint: `{}`", report.fingerprint);
    let _ = writeln!(
        out,
        "- schema: `{}`（版本 `{}`）",
        report.schema, report.schema_version
    );
    out
}

/// 把 `verify` 子命令的结论渲染为 `verify_report.md` 中文内容。
///
/// 输入是 `VerifyOutcome`（包含 Ok / Sha256Mismatch / FileMissing /
/// ManifestSm3Mismatch 等变体），模板按变体分支展开。
pub fn render_verify_report_md(outcome: &VerifyOutcome) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# ZIP 飞检包验证报告\n");
    match outcome {
        VerifyOutcome::Ok {
            bundle_sha256,
            entry_count,
            dsl_files_in_zip,
        } => {
            let _ = writeln!(out, "## 结果：通过\n");
            let _ = writeln!(out, "| 指标 | 数值 |");
            let _ = writeln!(out, "|------|------|");
            let _ = writeln!(out, "| ZIP 字节级 SHA-256 | `{bundle_sha256}` |");
            let _ = writeln!(out, "| manifest 条目数 | {entry_count} |");
            let _ = writeln!(out, "| ZIP 内 dsl/ 文件数 | {dsl_files_in_zip} |");
        }
        VerifyOutcome::Sha256Mismatch {
            entry_names,
            declared_sha256,
            actual_sha256,
            entry_count,
            ..
        } => {
            let _ = writeln!(out, "## 结果：字节级 SHA-256 不匹配\n");
            let _ = writeln!(out, "| 指标 | 数值 |");
            let _ = writeln!(out, "|------|------|");
            let _ = writeln!(out, "| 参与计算的条目数 | {entry_count} |");
            let _ = writeln!(out, "| bundle.sha256 声明 SHA-256 | `{declared_sha256}` |");
            let _ = writeln!(out, "| ZIP 实际重算 SHA-256 | `{actual_sha256}` |");
            let _ = writeln!(out, "\nZIP 内条目（按字典序）:\n");
            for name in entry_names {
                let _ = writeln!(out, "- `{name}`");
            }
            let _ = writeln!(out, "\n请重新打包后再验证。");
        }
        VerifyOutcome::FileMissing {
            rule_id,
            expected_zip_path,
            declared_dsl_path,
        } => {
            let _ = writeln!(out, "## 结果：DSL 文件缺失\n");
            let _ = writeln!(out, "- 缺失规则: `{rule_id}`");
            let _ = writeln!(out, "- 期望路径: `{expected_zip_path}`");
            let _ = writeln!(out, "- manifest 声明: `{declared_dsl_path}`");
        }
        VerifyOutcome::ManifestSm3Mismatch {
            rule_id,
            actual_sm3,
            declared_sm3,
            declared_dsl_path,
        } => {
            let _ = writeln!(out, "## 结果：SM3 指纹不匹配\n");
            let _ = writeln!(out, "- 规则: `{rule_id}`");
            let _ = writeln!(out, "- DSL 路径: `{declared_dsl_path}`");
            let _ = writeln!(out, "- manifest 声明: `{declared_sm3}`");
            let _ = writeln!(out, "- ZIP 内实际: `{actual_sm3}`");
        }
    }
    out
}

// =============================================================================
// 落盘与序列化
// =============================================================================

/// `render_skeleton_report_md` 写出落盘便捷入口。
pub fn write_skeleton_report_md(
    report: &SkeletonReport,
    out_dir: &Path,
) -> Result<std::path::PathBuf, FormatError> {
    write_markdown(&render_skeleton_report_md(report), out_dir, "skeleton_report.md")
}

/// `render_benchmark_report_md` 写出落盘便捷入口。
pub fn write_benchmark_report_md(
    report: &BenchmarkReport,
    out_dir: &Path,
) -> Result<std::path::PathBuf, FormatError> {
    write_markdown(&render_benchmark_report_md(report), out_dir, "benchmark_report.md")
}

/// `render_verify_report_md` 写出落盘便捷入口。
pub fn write_verify_report_md(
    outcome: &VerifyOutcome,
    out_dir: &Path,
) -> Result<std::path::PathBuf, FormatError> {
    write_markdown(&render_verify_report_md(outcome), out_dir, "verify_report.md")
}

/// 把 Markdown 字符串写到 `<out_dir>/<filename>`，自动创建父目录。
fn write_markdown(
    body: &str,
    out_dir: &Path,
    filename: &str,
) -> Result<std::path::PathBuf, FormatError> {
    if !out_dir.as_os_str().is_empty() && !out_dir.exists() {
        std::fs::create_dir_all(out_dir).map_err(|source| FormatError::MkdirOut {
            path: out_dir.to_path_buf(),
            source,
        })?;
    }
    let path = out_dir.join(filename);
    std::fs::write(&path, body).map_err(|source| FormatError::WriteFile {
        path: path.clone(),
        source,
    })?;
    Ok(path)
}

/// Markdown 落盘错误。
#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("无法创建输出目录: {path}: {source}")]
    MkdirOut {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法写入 Markdown 文件: {path}: {source}")]
    WriteFile {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
}

// =============================================================================
// 内部辅助
// =============================================================================

/// 把骨架的 source_anchors 压成「文件 + 行范围」摘要字符串，供 Markdown 表格使用。
fn summarise_anchors(anchors: &[crate::ingest::SourceAnchor]) -> (String, String) {
    if anchors.is_empty() {
        return ("（无）".to_owned(), "（无）".to_owned());
    }
    let mut paths: Vec<String> = anchors
        .iter()
        .map(|a| a.file_path.display().to_string())
        .collect();
    paths.sort();
    paths.dedup();
    let lines: Vec<u32> = anchors.iter().map(|a| a.line).collect();
    let line_summary = if lines.len() == 1 {
        format!("{}", lines[0])
    } else {
        let min = lines.iter().min().copied().unwrap_or(0);
        let max = lines.iter().max().copied().unwrap_or(0);
        format!("{min}..{max}")
    };
    (paths.join("; "), line_summary)
}

// =============================================================================
// 退出码对照表（不直接绑定到 markdown，仅在文档层提供 doc-comments 用）
// =============================================================================

/// 退出码中文对照表（与 `src/cli/exit.rs` 一致）。
///
/// 落 Markdown 时直接复用此表，避免漂移。
pub const EXIT_CODE_TABLE_MD: &str = r#"
## 退出码对照表

| 退出码 | 含义 | 触发场景 |
|--------|------|----------|
| 0 | 成功 | 子命令正常完成；所有阶段成功 |
| 1 | 输入错误 | 命令行参数缺失 / 非法 |
| 2 | 校验失败 | validate / verify 业务失败 |
| 3 | 解析失败 | peg / tree-sitter / Excel 解析阶段失败 |
| 4 | I/O 错误 | 文件读 / 写 / 创建目录失败 |
| 5 | 内部错误 | 编译期未捕捉的 panic 残留 / 未知错误类型 |
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::emit_skeletons::{ReportMeta, ReportSummary};
    use crate::domain::{
        RuleSkeleton, UnmappedNote, UnmappedReason,
    };
    use crate::dsl::{DslError, DslErrorKind, ValidationMeta, ValidationReport};
    use crate::ingest::{SourceAnchor, SourceKind};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    #[test]
    fn render_skeleton_report_md_has_chinese_headers_and_table_columns() {
        let report = SkeletonReport {
            schema: "antibi.skeleton_report.v1".to_owned(),
            schema_version: "v1".to_owned(),
            meta: ReportMeta {
                input_dir: PathBuf::from("/in"),
                out_dir: PathBuf::from("/out"),
                generated_at: "epoch:0".to_owned(),
                operator: "info_sec".to_owned(),
                engine_version: "0.1.0".to_owned(),
            },
            skeletons: vec![RuleSkeleton::with_predicates(
                "skel-test",
                vec![],
                vec![],
            )],
            unmapped_notes: vec![UnmappedNote::new(
                SourceAnchor {
                    source_kind: SourceKind::Sql,
                    file_path: PathBuf::from("a.sql"),
                    line: 5,
                    col: 1,
                    sheet: None,
                    raw_text: "EXEC(@sql)".to_owned(),
                },
                UnmappedReason::DynamicSql,
                "动态 SQL 字符串拼接无法静态抽取",
            )],
            summary: ReportSummary {
                fact_count: 10,
                skeleton_count: 1,
                non_empty_skeleton_count: 0,
                predicate_count: 0,
                unmapped_count: 1,
                unmapped_by_reason: BTreeMap::from([("dynamic_sql".to_owned(), 1)]),
            },
        };
        let md = render_skeleton_report_md(&report);
        assert!(md.contains("# 反迁移核骨架报告"));
        assert!(md.contains("## 元信息"));
        assert!(md.contains("## 汇总"));
        assert!(md.contains("## 骨架列表（按 skeleton_id 字典序）"));
        assert!(md.contains("## 未映射节点"));
        assert!(md.contains("| 指标 | 数值 |"));
        assert!(md.contains("| skeleton_id | 谓词数 | 非空 | 文件来源 | 行范围 |"));
        assert!(md.contains("| reason | file_path | line | col | 中文提示 |"));
        assert!(md.contains("动态 SQL 字符串拼接无法静态抽取"));
        assert!(md.contains("antibi.skeleton_report.v1"));
    }

    #[test]
    fn render_benchmark_report_md_has_chinese_headers_and_note() {
        let report = BenchmarkReport {
            schema: "antibi.benchmark_report.v1".to_owned(),
            schema_version: "v1".to_owned(),
            total_events: 4,
            agree_count: 3,
            differ_count: 1,
            unmapped_count: 0,
            coverage_pct: 0.75,
            naive_baseline_hit_count: 2,
            naive_baseline_miss_count: 2,
            naive_baseline_hit_ratio: 0.5,
            naive_baseline_agree_with_original: 2,
            naive_baseline_agree_ratio: 0.5,
            performance_ms_avg: 0.123,
            note_zh: "中文备注：sanity check 通过".to_owned(),
            fingerprint: "abc123".to_owned(),
        };
        let md = render_benchmark_report_md(&report);
        assert!(md.contains("# Benchmark 报告"));
        assert!(md.contains("## 三档分类"));
        assert!(md.contains("## DSL/原实现 一致率"));
        assert!(md.contains("## 朴素 baseline 对照"));
        assert!(md.contains("## 性能均值（毫秒）"));
        assert!(md.contains("## 备注"));
        assert!(md.contains("中文备注：sanity check 通过"));
        assert!(md.contains("fingerprint: `abc123`"));
        assert!(md.contains("antibi.benchmark_report.v1"));
    }

    #[test]
    fn render_verify_report_md_ok_branch() {
        let outcome = VerifyOutcome::Ok {
            bundle_sha256: "deadbeef".to_owned(),
            entry_count: 4,
            dsl_files_in_zip: 2,
        };
        let md = render_verify_report_md(&outcome);
        assert!(md.contains("# ZIP 飞检包验证报告"));
        assert!(md.contains("## 结果：通过"));
        assert!(md.contains("deadbeef"));
        assert!(md.contains("| manifest 条目数 | 4 |"));
    }

    #[test]
    fn render_verify_report_md_sha256_mismatch_branch() {
        let outcome = VerifyOutcome::Sha256Mismatch {
            entry_names: vec!["dsl/r1.dsl".to_owned(), "manifest.json".to_owned()],
            declared_sha256: "deadbeef".to_owned(),
            actual_sha256: "cafebabe".to_owned(),
            entry_count: 4,
        };
        let md = render_verify_report_md(&outcome);
        assert!(md.contains("## 结果：字节级 SHA-256 不匹配"));
        assert!(md.contains("dsl/r1.dsl"));
        assert!(md.contains("manifest.json"));
        assert!(md.contains("`deadbeef`"));
        assert!(md.contains("`cafebabe`"));
    }

    #[test]
    fn render_verify_report_md_file_missing_branch() {
        let outcome = VerifyOutcome::FileMissing {
            rule_id: "r1".to_owned(),
            expected_zip_path: "dsl/r1.dsl".to_owned(),
            declared_dsl_path: "dsl/r1.dsl".to_owned(),
        };
        let md = render_verify_report_md(&outcome);
        assert!(md.contains("## 结果：DSL 文件缺失"));
        assert!(md.contains("缺失规则: `r1`"));
    }

    #[test]
    fn render_verify_report_md_sm3_mismatch_branch() {
        let outcome = VerifyOutcome::ManifestSm3Mismatch {
            rule_id: "r1".to_owned(),
            actual_sm3: "actual".to_owned(),
            declared_sm3: "declared".to_owned(),
            declared_dsl_path: "dsl/r1.dsl".to_owned(),
        };
        let md = render_verify_report_md(&outcome);
        assert!(md.contains("## 结果：SM3 指纹不匹配"));
        assert!(md.contains("manifest 声明: `declared`"));
        assert!(md.contains("ZIP 内实际: `actual`"));
    }

    #[test]
    fn exit_code_table_md_is_chinese() {
        assert!(EXIT_CODE_TABLE_MD.contains("退出码对照表"));
        assert!(EXIT_CODE_TABLE_MD.contains("| 0 | 成功 |"));
        assert!(EXIT_CODE_TABLE_MD.contains("| 5 | 内部错误 |"));
    }

    #[test]
    fn write_skeleton_report_md_creates_file() {
        let report = SkeletonReport {
            schema: "antibi.skeleton_report.v1".to_owned(),
            schema_version: "v1".to_owned(),
            meta: ReportMeta {
                input_dir: PathBuf::from("/in"),
                out_dir: PathBuf::from("/out"),
                generated_at: "x".to_owned(),
                operator: "x".to_owned(),
                engine_version: "x".to_owned(),
            },
            skeletons: vec![],
            unmapped_notes: vec![],
            summary: ReportSummary {
                fact_count: 0,
                skeleton_count: 0,
                non_empty_skeleton_count: 0,
                predicate_count: 0,
                unmapped_count: 0,
                unmapped_by_reason: BTreeMap::new(),
            },
        };
        let tmp = tempfile::tempdir().unwrap();
        let p = write_skeleton_report_md(&report, tmp.path()).unwrap();
        assert!(p.exists());
        let body = std::fs::read_to_string(&p).unwrap();
        assert!(body.contains("# 反迁移核骨架报告"));
    }

    #[test]
    fn write_benchmark_report_md_creates_file() {
        let report = BenchmarkReport {
            schema: "antibi.benchmark_report.v1".to_owned(),
            schema_version: "v1".to_owned(),
            total_events: 1,
            agree_count: 1,
            differ_count: 0,
            unmapped_count: 0,
            coverage_pct: 1.0,
            naive_baseline_hit_count: 1,
            naive_baseline_miss_count: 0,
            naive_baseline_hit_ratio: 1.0,
            naive_baseline_agree_with_original: 1,
            naive_baseline_agree_ratio: 1.0,
            performance_ms_avg: 0.0,
            note_zh: "ok".to_owned(),
            fingerprint: "fp".to_owned(),
        };
        let tmp = tempfile::tempdir().unwrap();
        let p = write_benchmark_report_md(&report, tmp.path()).unwrap();
        assert!(p.exists());
    }

    #[test]
    fn write_verify_report_md_creates_file() {
        let outcome = VerifyOutcome::Ok {
            bundle_sha256: "x".to_owned(),
            entry_count: 1,
            dsl_files_in_zip: 1,
        };
        let tmp = tempfile::tempdir().unwrap();
        let p = write_verify_report_md(&outcome, tmp.path()).unwrap();
        assert!(p.exists());
    }

    #[test]
    fn summarise_anchors_empty_returns_zh_placeholder() {
        let (file, line) = summarise_anchors(&[]);
        assert_eq!(file, "（无）");
        assert_eq!(line, "（无）");
    }

    #[test]
    fn summarise_anchors_single_returns_one_line() {
        let a = SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("a.sql"),
            line: 7,
            col: 1,
            sheet: None,
            raw_text: "x".to_owned(),
        };
        let (file, line) = summarise_anchors(&[a]);
        assert!(file.contains("a.sql"));
        assert_eq!(line, "7");
    }

    #[test]
    fn summarise_anchors_multi_returns_range() {
        let anchors = vec![
            SourceAnchor {
                source_kind: SourceKind::Sql,
                file_path: PathBuf::from("a.sql"),
                line: 3,
                col: 1,
                sheet: None,
                raw_text: "x".to_owned(),
            },
            SourceAnchor {
                source_kind: SourceKind::Sql,
                file_path: PathBuf::from("a.sql"),
                line: 9,
                col: 1,
                sheet: None,
                raw_text: "y".to_owned(),
            },
        ];
        let (file, line) = summarise_anchors(&anchors);
        assert!(file.contains("a.sql"));
        assert_eq!(line, "3..9");
    }
}