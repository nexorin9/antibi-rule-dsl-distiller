//! JSON 输出格式化器（T28）。
//!
//! 为三类核心报告提供统一的 serde Serialize + JSON Schema（`schema_name()` 与
//! `schema_version()` 便于人工 / 工具核对）：
//!
//! | 报告类型 | 来源 | JSON Schema 名 |
//! |----------|------|----------------|
//! | [`SkeletonReport`]    | `cli::emit_skeletons::run` 产物 | `antibi.skeleton_report.v1` |
//! | [`DslErrorReport`]    | `dsl::validate_file` 产物    | `antibi.dsl_error_report.v1` |
//! | [`BenchmarkReport`]   | `replay::benchmark::run_benchmark` 产物 | `antibi.benchmark_report.v1` |
//!
//! **设计原则**（T28 step 1）：
//! 1. 三类报告都自带 `schema` / `schema_version` 字段，便于在 T38 接入 JSON
//!    Schema 校验时直接命中；
//! 2. 统一序列化入口 [`to_pretty_json`]：所有阶段报告统一走该函数输出，避
//!    免手动拼 JSON；
//! 3. stdout 大小守门 [`should_print_to_stdout`]：单条 > 1 KiB 的 JSON 自动
//!    转 `--out-dir/<file>`，避免占满终端（呼应 T28 step 6）。
//!
//! 本模块**不**重新定义业务结构；它包装已有报告 + 增加 schema 字段，不
//! 破坏现有调用方。`SkeletonReport` 字段来自 `cli::emit_skeletons`；
//! `BenchmarkReport` 字段来自 `replay::benchmark`；`DslErrorReport` 字段
//! 来自 `dsl::ValidationReport`。三处字段已是 serde-friendly，包装层仅
//! 透传。

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::cli::emit_skeletons::{ReportMeta as EmitMeta, ReportSummary as EmitSummary, SkeletonReport as EmitSkeletonReport};
use crate::dsl::{ValidationMeta, ValidationReport};
use crate::replay::benchmark::BenchmarkReport as ReplayBenchmarkReport;

// =============================================================================
// 公共常量：stdout 大小守门（1 KiB 阈值，T28 step 6）
// =============================================================================

/// stdout 大小守门阈值：单条 JSON 大于此值时不打印 stdout，改为落盘。
///
/// 1 KiB = 1024 字节；超出的报告（如带大段自然语言 evidence 的 skeleton
/// 列表）应一律走 `--out-dir/<file>`，避免终端被占满。
pub const STDOUT_JSON_LIMIT_BYTES: usize = 1024;

// =============================================================================
// 公共 Schema 元信息（统一 schema_name / schema_version 字段）
// =============================================================================

/// 报告 schema 名空间（与 `schema_version()` 配合）。
pub mod schema_name {
    pub const SKELETON: &str = "antibi.skeleton_report.v1";
    pub const DSL_ERROR: &str = "antibi.dsl_error_report.v1";
    pub const BENCHMARK: &str = "antibi.benchmark_report.v1";
}

/// 报告 schema 版本号（v1）。
pub const SCHEMA_VERSION: &str = "v1";

// =============================================================================
// 三类报告的统一包装
// =============================================================================

/// `distill` 子命令产物的 JSON 包装（含 schema 元信息）。
///
/// 与 `cli::emit_skeletons::SkeletonReport` 字段一一对应，**仅追加**
/// `schema` / `schema_version` 两个字段，便于 T38 校验。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkeletonReport {
    pub schema: String,
    pub schema_version: String,
    pub meta: EmitMeta,
    pub skeletons: Vec<crate::domain::RuleSkeleton>,
    pub unmapped_notes: Vec<crate::domain::UnmappedNote>,
    pub summary: EmitSummary,
}

impl SkeletonReport {
    pub fn from_emit(report: EmitSkeletonReport) -> Self {
        Self {
            schema: schema_name::SKELETON.to_owned(),
            schema_version: SCHEMA_VERSION.to_owned(),
            meta: report.meta,
            skeletons: report.skeletons,
            unmapped_notes: report.unmapped_notes,
            summary: report.summary,
        }
    }
}

/// `validate` 子命令产物的 JSON 包装。
///
/// 与 `dsl::ValidationReport` 字段一一对应；同样仅追加 schema 字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DslErrorReport {
    pub schema: String,
    pub schema_version: String,
    pub passed: bool,
    pub rule_id: Option<String>,
    pub errors: Vec<crate::dsl::DslError>,
    pub meta: ValidationMeta,
}

impl DslErrorReport {
    pub fn from_validation(report: ValidationReport) -> Self {
        Self {
            schema: schema_name::DSL_ERROR.to_owned(),
            schema_version: SCHEMA_VERSION.to_owned(),
            passed: report.passed,
            rule_id: report.rule_id,
            errors: report.errors,
            meta: report.meta,
        }
    }
}

/// `replay --bench` 子命令产物的 JSON 包装。
///
/// 直接借用 `BenchmarkReport`（已含三档计数 + baseline 对照 + 性能均
/// 值 + fingerprint），本包装仅追加 schema 字段。
///
/// **命名说明**：本类型与 `crate::replay::benchmark::BenchmarkReport` 同名
/// 冲突，因此本结构体命名为 `BenchmarkReport`，**模块**名为
/// `json_format`，调用方用 `json_format::BenchmarkReport` 引用；外部使用
/// 推荐通过 `pub use json_format::BenchmarkReport as BenchmarkReportJson`
/// 别名引用，避免与 replay 模块同名。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkReport {
    pub schema: String,
    pub schema_version: String,
    pub total_events: usize,
    pub agree_count: usize,
    pub differ_count: usize,
    pub unmapped_count: usize,
    pub coverage_pct: f64,
    pub naive_baseline_hit_count: usize,
    pub naive_baseline_miss_count: usize,
    pub naive_baseline_hit_ratio: f64,
    pub naive_baseline_agree_with_original: usize,
    pub naive_baseline_agree_ratio: f64,
    pub performance_ms_avg: f64,
    pub note_zh: String,
    pub fingerprint: String,
}

impl BenchmarkReport {
    pub fn from_replay(report: ReplayBenchmarkReport) -> Self {
        Self {
            schema: schema_name::BENCHMARK.to_owned(),
            schema_version: SCHEMA_VERSION.to_owned(),
            total_events: report.total_events,
            agree_count: report.agree_count,
            differ_count: report.differ_count,
            unmapped_count: report.unmapped_count,
            coverage_pct: report.coverage_pct,
            naive_baseline_hit_count: report.naive_baseline_hit_count,
            naive_baseline_miss_count: report.naive_baseline_miss_count,
            naive_baseline_hit_ratio: report.naive_baseline_hit_ratio,
            naive_baseline_agree_with_original: report.naive_baseline_agree_with_original,
            naive_baseline_agree_ratio: report.naive_baseline_agree_ratio,
            performance_ms_avg: report.performance_ms_avg,
            note_zh: report.note_zh,
            fingerprint: report.fingerprint,
        }
    }
}

// =============================================================================
// 统一序列化 + 落盘
// =============================================================================

/// 把任意 `Serialize` 类型序列化为 pretty JSON 字符串（UTF-8）。
///
/// **错误**：理论上 `serde_json::to_string_pretty` 不会失败（除非出现
/// 不可序列化字段），失败时返回 `FormatError::Serialize`。
pub fn to_pretty_json<T: Serialize>(value: &T) -> Result<String, FormatError> {
    serde_json::to_string_pretty(value).map_err(|source| FormatError::Serialize { source })
}

/// 把 pretty JSON 落盘到 `<out_dir>/<filename>`；自动创建父目录。
///
/// 返回写入的字节数与绝对路径。
pub fn write_pretty_json<T: Serialize>(
    value: &T,
    out_dir: &Path,
    filename: &str,
) -> Result<WrittenJson, FormatError> {
    if !out_dir.as_os_str().is_empty() && !out_dir.exists() {
        std::fs::create_dir_all(out_dir).map_err(|source| FormatError::IoMkdir {
            path: out_dir.to_path_buf(),
            source,
        })?;
    }
    let body = to_pretty_json(value)?;
    let path = out_dir.join(filename);
    let bytes = body.as_bytes();
    std::fs::write(&path, bytes).map_err(|source| FormatError::IoWrite {
        path: path.clone(),
        source,
    })?;
    Ok(WrittenJson {
        path,
        bytes: bytes.len(),
    })
}

/// 落盘结果（便于 CLI 主线回报）。
#[derive(Debug, Clone)]
pub struct WrittenJson {
    pub path: std::path::PathBuf,
    pub bytes: usize,
}

/// JSON 格式化错误（T28 step 1 收口）。
#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error("序列化 JSON 失败: {source}")]
    Serialize {
        #[source]
        source: serde_json::Error,
    },
    #[error("创建输出目录失败: {path}: {source}")]
    IoMkdir {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("写入 JSON 文件失败: {path}: {source}")]
    IoWrite {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
}

// =============================================================================
// stdout 大小守门（T28 step 6：超 1 KiB 不打 stdout）
// =============================================================================

/// 判断某段 JSON 字符串是否可以打到 stdout。
///
/// **规则**：序列化后的字节数 ≤ [`STDOUT_JSON_LIMIT_BYTES`]（1 KiB）返回
/// `true`；否则返回 `false`，调用方应改为落盘到 `--out-dir/<file>`。
pub fn should_print_to_stdout(json: &str) -> bool {
    json.len() <= STDOUT_JSON_LIMIT_BYTES
}

/// stdout 输出模式（T28 step 5）。
///
/// - `HumanReadable`：默认，CLI stdout 短摘要 + 关键路径 + 退出码；详细
///   JSON / Markdown 全部落 `--out-dir/<file>`；
/// - `JsonOnly`：CLI stdout 仅打印 JSON（不超过 1 KiB 时；超过则自动落
///   `--out-dir/stdout.json`）；
/// - `Quiet`：CLI stdout 完全静默，仅返回退出码。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StdoutMode {
    #[default]
    HumanReadable,
    JsonOnly,
    Quiet,
}

impl StdoutMode {
    /// 从 clap 的 `--json` / `--quiet` 标志反查模式。
    ///
    /// - `--quiet` 优先级最高（覆盖 `--json`）；
    /// - `--json` 单独 → `JsonOnly`；
    /// - 都不传 → `HumanReadable`。
    pub fn from_flags(json_flag: bool, quiet_flag: bool) -> Self {
        if quiet_flag {
            StdoutMode::Quiet
        } else if json_flag {
            StdoutMode::JsonOnly
        } else {
            StdoutMode::HumanReadable
        }
    }

    /// 是否应输出到 stdout（short summary / json / 不输出）。
    pub fn allows_stdout(self) -> bool {
        !matches!(self, StdoutMode::Quiet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::emit_skeletons::{ReportMeta, ReportSummary};
    use crate::domain::{RuleSkeleton, UnmappedNote, UnmappedReason};
    use crate::dsl::{DslError, DslErrorKind, ValidationMeta, ValidationReport};
    use crate::ingest::{SourceAnchor, SourceKind};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn dummy_skeleton_report() -> SkeletonReport {
        SkeletonReport {
            schema: schema_name::SKELETON.to_owned(),
            schema_version: SCHEMA_VERSION.to_owned(),
            meta: ReportMeta {
                input_dir: PathBuf::from("/in"),
                out_dir: PathBuf::from("/out"),
                generated_at: "epoch:0".to_owned(),
                operator: "info_sec".to_owned(),
                engine_version: "0.1.0".to_owned(),
            },
            skeletons: vec![],
            unmapped_notes: vec![UnmappedNote::new(
                SourceAnchor {
                    source_kind: SourceKind::Sql,
                    file_path: PathBuf::from("a.sql"),
                    line: 1,
                    col: 1,
                    sheet: None,
                    raw_text: "EXEC(@sql)".to_owned(),
                },
                UnmappedReason::DynamicSql,
                "动态 SQL 字符串拼接无法静态抽取",
            )],
            summary: ReportSummary {
                fact_count: 1,
                skeleton_count: 0,
                non_empty_skeleton_count: 0,
                predicate_count: 0,
                unmapped_count: 1,
                unmapped_by_reason: BTreeMap::new(),
            },
        }
    }

    #[test]
    fn to_pretty_json_round_trip_skeleton_report() {
        let report = dummy_skeleton_report();
        let json = to_pretty_json(&report).unwrap();
        // 至少含 schema 字段 + 中文 unmapped 提示
        assert!(json.contains("\"schema\": \"antibi.skeleton_report.v1\""));
        assert!(json.contains("动态 SQL 字符串拼接无法静态抽取"));
        // 反序列化
        let back: SkeletonReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, report);
    }

    #[test]
    fn to_pretty_json_round_trip_dsl_error_report() {
        let report = DslErrorReport {
            schema: schema_name::DSL_ERROR.to_owned(),
            schema_version: SCHEMA_VERSION.to_owned(),
            passed: false,
            rule_id: Some("r1".to_owned()),
            errors: vec![DslError::new(
                DslErrorKind::TimeOutOfRange { days: 0 },
                3,
                5,
                "when.time_window.within_days",
                "时间窗 0 天超出 1..365 范围",
            )],
            meta: ValidationMeta {
                file: "rules/r1.dsl".to_owned(),
                total_errors: 1,
                elapsed_ms: 12,
            },
        };
        let json = to_pretty_json(&report).unwrap();
        assert!(json.contains("\"schema\": \"antibi.dsl_error_report.v1\""));
        let back: DslErrorReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back, report);
    }

    #[test]
    fn to_pretty_json_round_trip_benchmark_report() {
        let src = crate::replay::benchmark::BenchmarkReport {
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
            performance_ms_avg: 0.05,
            note_zh: "中文备注".to_owned(),
            fingerprint: "fp".to_owned(),
        };
        let report = BenchmarkReport::from_replay(src.clone());
        let json = to_pretty_json(&report).unwrap();
        assert!(json.contains("\"schema\": \"antibi.benchmark_report.v1\""));
        let back: BenchmarkReport = serde_json::from_str(&json).unwrap();
        assert_eq!(back.total_events, src.total_events);
        assert_eq!(back.fingerprint, src.fingerprint);
    }

    #[test]
    fn write_pretty_json_creates_file_and_returns_bytes() {
        let report = dummy_skeleton_report();
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("out");
        let written =
            write_pretty_json(&report, &out_dir, "skeleton_report.json").unwrap();
        assert!(written.path.exists());
        assert!(written.bytes > 0);
        let body = std::fs::read_to_string(&written.path).unwrap();
        assert!(body.contains("\"schema\": \"antibi.skeleton_report.v1\""));
    }

    #[test]
    fn should_print_to_stdout_respects_1kib_threshold() {
        let small = "x".repeat(STDOUT_JSON_LIMIT_BYTES);
        assert!(should_print_to_stdout(&small));
        let big = "x".repeat(STDOUT_JSON_LIMIT_BYTES + 1);
        assert!(!should_print_to_stdout(&big));
    }

    #[test]
    fn stdout_mode_from_flags_prefers_quiet_over_json() {
        assert_eq!(StdoutMode::from_flags(true, true), StdoutMode::Quiet);
        assert_eq!(StdoutMode::from_flags(false, true), StdoutMode::Quiet);
        assert_eq!(StdoutMode::from_flags(true, false), StdoutMode::JsonOnly);
        assert_eq!(StdoutMode::from_flags(false, false), StdoutMode::HumanReadable);
    }

    #[test]
    fn stdout_mode_allows_stdout_respects_quiet() {
        assert!(StdoutMode::HumanReadable.allows_stdout());
        assert!(StdoutMode::JsonOnly.allows_stdout());
        assert!(!StdoutMode::Quiet.allows_stdout());
    }

    #[test]
    fn schema_name_constants_are_stable() {
        assert_eq!(schema_name::SKELETON, "antibi.skeleton_report.v1");
        assert_eq!(schema_name::DSL_ERROR, "antibi.dsl_error_report.v1");
        assert_eq!(schema_name::BENCHMARK, "antibi.benchmark_report.v1");
        assert_eq!(SCHEMA_VERSION, "v1");
    }

    #[test]
    fn from_emit_preserves_inner_fields() {
        let emit = SkeletonReport_for_test();
        let wrapped = SkeletonReport::from_emit(emit.clone());
        assert_eq!(wrapped.meta, emit.meta);
        assert_eq!(wrapped.skeletons, emit.skeletons);
        assert_eq!(wrapped.unmapped_notes, emit.unmapped_notes);
        assert_eq!(wrapped.summary, emit.summary);
    }

    fn SkeletonReport_for_test() -> EmitSkeletonReport {
        EmitSkeletonReport {
            meta: ReportMeta {
                input_dir: PathBuf::from("/in"),
                out_dir: PathBuf::from("/out"),
                generated_at: "epoch:0".to_owned(),
                operator: "info_sec".to_owned(),
                engine_version: "0.1.0".to_owned(),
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
        }
    }

    #[test]
    fn from_validation_preserves_inner_fields() {
        let report = ValidationReport {
            passed: true,
            rule_id: Some("r".to_owned()),
            errors: vec![],
            meta: ValidationMeta {
                file: "x.dsl".to_owned(),
                total_errors: 0,
                elapsed_ms: 0,
            },
        };
        let wrapped = DslErrorReport::from_validation(report.clone());
        assert_eq!(wrapped.passed, report.passed);
        assert_eq!(wrapped.rule_id, report.rule_id);
        assert_eq!(wrapped.errors, report.errors);
        assert_eq!(wrapped.meta, report.meta);
    }
}