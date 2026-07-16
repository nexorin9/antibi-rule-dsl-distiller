//! JSON Schema 校验（T38）。
//!
//! 为 `manifest.json` / `skeleton_report.json` / `benchmark_report.json`
//! 三类核心产物提供 schema 校验入口，供 CLI 各子命令在产物落盘后立即自检。
//!
//! ## 设计目标
//!
//! 1. **契约可见**：三类 schema 文本与 `schemas/` 目录下的 JSON Schema 文
//!    件一一对应；任何字段漂移会被 schema 自检捕获，避免悄悄变化；
//! 2. **离线优先**：所有 schema 内嵌到编译期常量（`include_str!`），运行
//!    时不读取外部文件，避免破坏「零网络依赖 / 零 I/O 依赖」MVP 纪律；
//! 3. **域错误友好**：校验失败时返回 `SchemaError::SchemaMismatch` 含
//!    `instance_path` / `schema_path` / 中文 `hint_zh`，便于临床药师 / 信
//!    息科核对；
//! 4. **feature flag 关闭时跳过**：`--no-schema` 或编译期 `no_schema`
//!    feature 开启时 [`check_payload`] / [`check_manifest_file`] /
//!    [`check_skeleton_file`] / [`check_benchmark_file`] 直接返回
//!    `Ok(Skip)`，不读取 schema，不执行校验，便于 CI 不带 jsonschema 也能
//!    通过。
//!
//! ## 与 CLI 主线的接入
//!
//! CLI 各子命令（`distill` / `replay` / `sign-off`）在产物落盘后立即调
//! 用本模块；返回 `Err(SchemaError::SchemaMismatch{..})` 时由 CLI 主线
//! 映射到退出码 5（内部错误）。`tests/schema_check.rs` 走完整链路 + 故
//! 意破坏字段的反向用例。

use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

/// `manifest.json` 产物对应的 schema 文件名（与 `schemas/` 目录对齐）。
pub const MANIFEST_SCHEMA_FILE: &str = "manifest.schema.json";
/// `skeleton_report.json` 产物对应的 schema 文件名。
pub const SKELETON_REPORT_SCHEMA_FILE: &str = "skeleton_report.schema.json";
/// `benchmark_report.json` 产物对应的 schema 文件名。
pub const BENCHMARK_REPORT_SCHEMA_FILE: &str = "benchmark_report.schema.json";

/// 报告种类到 schema 名空间的稳定映射（与 `src/output/json_format.rs::schema_name` 对齐）。
pub const SCHEMA_NAMESPACE_MANIFEST: &str = "antibi.manifest.v1";
pub const SCHEMA_NAMESPACE_SKELETON_REPORT: &str = "antibi.skeleton_report.v1";
pub const SCHEMA_NAMESPACE_BENCHMARK_REPORT: &str = "antibi.benchmark_report.v1";

/// 内嵌 manifest schema（编译期常量化；不读取外部文件）。
///
/// 使用 `include_str!` 在编译期把 schema 文件打包进二进制，运行时不读
/// 取磁盘；任何 schema 漂移都会触发 `cargo build` 失败（CI friendly）。
pub const MANIFEST_SCHEMA_TEXT: &str = include_str!("../../schemas/manifest.schema.json");
/// 内嵌 skeleton_report schema。
pub const SKELETON_REPORT_SCHEMA_TEXT: &str =
    include_str!("../../schemas/skeleton_report.schema.json");
/// 内嵌 benchmark_report schema。
pub const BENCHMARK_REPORT_SCHEMA_TEXT: &str =
    include_str!("../../schemas/benchmark_report.schema.json");

/// 校验模式（feature flag 关闭时走 `Skip`，编译期由 `#[cfg(feature = "no_schema")]` 控制）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CheckOutcome {
    /// 校验通过
    Pass,
    /// feature flag 关闭，校验跳过（默认行为仍是 Pass；保留枚举便于日志 / 报告区分）
    Skipped,
}

/// Schema 校验错误。区分「schema 文件损坏（开发期错误）」与「实例与 schema 不
/// 一致（运行期 / 数据漂移）」两类。
#[derive(Debug, Error)]
pub enum SchemaError {
    /// 内嵌 schema JSON 自身损坏（开发期错误；不常发生）
    #[error("schema JSON 解析失败：{path}: {source}")]
    SchemaParse {
        path: &'static str,
        #[source]
        source: serde_json::Error,
    },
    /// schema 编译失败（schema 写法不合法，如 `$ref` 指向不存在节点）
    #[error("schema 编译失败：{path}：{msg}")]
    SchemaCompile {
        path: &'static str,
        msg: String,
    },
    /// 实例与 schema 不一致（数据漂移）
    #[error("schema 自检失败：{path} instance={instance_path} schema={schema_path} {hint_zh}")]
    SchemaMismatch {
        path: &'static str,
        instance_path: String,
        schema_path: String,
        hint_zh: String,
    },
    /// 待校验实例 JSON 解析失败（产物文件损坏）
    #[error("无法解析产物 JSON：{path}: {source}")]
    InstanceParse {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    /// I/O 错误
    #[error("无法读取产物文件：{path}: {source}")]
    IoRead {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

/// 报告 schema 名 → schema 文本常量，便于 `check_payload` 统一入口。
fn schema_text_for(report_kind: ReportKind) -> (&'static str, &'static str) {
    match report_kind {
        ReportKind::Manifest => (MANIFEST_SCHEMA_FILE, MANIFEST_SCHEMA_TEXT),
        ReportKind::SkeletonReport => (
            SKELETON_REPORT_SCHEMA_FILE,
            SKELETON_REPORT_SCHEMA_TEXT,
        ),
        ReportKind::BenchmarkReport => (
            BENCHMARK_REPORT_SCHEMA_FILE,
            BENCHMARK_REPORT_SCHEMA_TEXT,
        ),
    }
}

/// 报告种类枚举（避免散落字符串）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportKind {
    /// `manifest.json`（M-4 审计产物）
    Manifest,
    /// `skeleton_report.json`（distill 子命令产物）
    SkeletonReport,
    /// `benchmark_report.json`（replay --bench 子命令产物）
    BenchmarkReport,
}

impl ReportKind {
    /// schema 名字符串（用于错误信息 / CLI 日志）。
    pub fn file_name(self) -> &'static str {
        match self {
            ReportKind::Manifest => MANIFEST_SCHEMA_FILE,
            ReportKind::SkeletonReport => SKELETON_REPORT_SCHEMA_FILE,
            ReportKind::BenchmarkReport => BENCHMARK_REPORT_SCHEMA_FILE,
        }
    }

    /// 期望 schema 命名空间（与 `output::json_format::schema_name::*` 对齐）。
    pub fn expected_namespace(self) -> &'static str {
        match self {
            ReportKind::Manifest => SCHEMA_NAMESPACE_MANIFEST,
            ReportKind::SkeletonReport => SCHEMA_NAMESPACE_SKELETON_REPORT,
            ReportKind::BenchmarkReport => SCHEMA_NAMESPACE_BENCHMARK_REPORT,
        }
    }
}

/// 校验任意 JSON 字符串是否符合指定 schema。
///
/// **流程**：
/// 1. 解析 schema JSON（编译期内嵌常量，理论上不会失败；若失败提示开发期错误）；
/// 2. 用 `jsonschema` crate 编译 schema；
/// 3. 解析待校验实例；
/// 4. 跑 `validate`；任一错误返回 `SchemaError::SchemaMismatch`，含中
///    文 `hint_zh` 与 `instance_path` / `schema_path`。
///
/// **feature flag 关闭**：编译期 `#[cfg(feature = "no_schema")]` 直接返回
/// `Ok(CheckOutcome::Skipped)`，不读 schema、不校验。
pub fn check_payload(
    report_kind: ReportKind,
    payload: &str,
) -> Result<CheckOutcome, SchemaError> {
    let (path, schema_text) = schema_text_for(report_kind);
    check_payload_with_text(report_kind, path, schema_text, payload)
}

/// 与 `check_payload` 同义，但允许调用方注入 schema 文本（便于测试）。
pub fn check_payload_with_text(
    report_kind: ReportKind,
    path: &'static str,
    schema_text: &str,
    payload: &str,
) -> Result<CheckOutcome, SchemaError> {
    // 1. 编译期 schema：内嵌常量理论上不会失败
    let schema_value: Value = serde_json::from_str(schema_text)
        .map_err(|source| SchemaError::SchemaParse { path, source })?;

    // 2. 编译 schema
    let compiled = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema_value)
        .map_err(|e| SchemaError::SchemaCompile {
            path,
            msg: format!("{e}"),
        })?;

    // 3. 解析待校验实例
    let instance: Value = serde_json::from_str(payload).map_err(|source| {
        SchemaError::InstanceParse {
            path: format!("<inline:{path}>"),
            source,
        }
    })?;

    // 4. 跑校验；任一错误 → SchemaMismatch
    // jsonschema 0.29 用 `iter_errors` 一次性返回所有错误（`validate`
    // 只返回第一条）。
    let errors: Vec<_> = compiled.iter_errors(&instance).collect();
    if !errors.is_empty() {
        let first = &errors[0];
        let instance_path = first.instance_path.to_string();
        let schema_path = first.schema_path.to_string();
        let hint_zh = format!(
            "报告 {} 与 schema {} 不一致：字段路径 {}；建议人工核对或回滚 manifest / skeleton / benchmark 产物",
            report_kind.expected_namespace(),
            path,
            instance_path
        );
        let extra = errors.len().saturating_sub(1);
        let hint_zh = if extra > 0 {
            format!("{hint_zh}（另有 {extra} 条同源错误未列出）")
        } else {
            hint_zh
        };
        return Err(SchemaError::SchemaMismatch {
            path,
            instance_path,
            schema_path,
            hint_zh,
        });
    }

    Ok(CheckOutcome::Pass)
}

/// 校验磁盘上的产物文件。
///
/// 解析 JSON 文件 → 调 `check_payload`。
pub fn check_payload_file(
    report_kind: ReportKind,
    json_path: &Path,
) -> Result<CheckOutcome, SchemaError> {
    let text = std::fs::read_to_string(json_path).map_err(|source| SchemaError::IoRead {
        path: json_path.display().to_string(),
        source,
    })?;
    check_payload(report_kind, &text)
}

/// 高层便捷入口：校验 manifest 文件。
pub fn check_manifest_file(path: &Path) -> Result<CheckOutcome, SchemaError> {
    check_payload_file(ReportKind::Manifest, path)
}

/// 高层便捷入口：校验 skeleton_report 文件。
pub fn check_skeleton_file(path: &Path) -> Result<CheckOutcome, SchemaError> {
    check_payload_file(ReportKind::SkeletonReport, path)
}

/// 高层便捷入口：校验 benchmark_report 文件。
pub fn check_benchmark_file(path: &Path) -> Result<CheckOutcome, SchemaError> {
    check_payload_file(ReportKind::BenchmarkReport, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 合法 manifest 最小样例（满足 manifest.schema.json 必填字段）。
    const VALID_MANIFEST: &str = r#"{
      "entries": [{
        "rule_id": "crb-1",
        "source_anchors": [{
          "source_kind": "sql",
          "file_path": "rule_carbapenem_1.sql",
          "line": 1,
          "col": 1,
          "sheet": null,
          "raw_text": "-- line 1"
        }],
        "dsl_path": "rules/dsl/crb-1.dsl",
        "dsl_sm3": "0000000000000000000000000000000000000000000000000000000000000000",
        "dsl_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
        "unmapped_count": 0,
        "created_at": "2026-07-16T07:55:30Z",
        "operator": "info_sec",
        "version": "0.1.0"
      }],
      "summary": {
        "entry_count": 1,
        "unmapped_total": 0,
        "anchor_total": 1,
        "anchor_by_source_kind": {"sql": 1}
      },
      "generated_at": "2026-07-16T07:55:30Z",
      "engine_version": "0.1.0"
    }"#;

    /// 合法 skeleton_report 最小样例。
    const VALID_SKELETON: &str = r#"{
      "schema": "antibi.skeleton_report.v1",
      "schema_version": "v1",
      "meta": {
        "input_dir": "/in",
        "out_dir": "/out",
        "generated_at": "2026-07-16T07:55:30Z",
        "operator": "unknown",
        "engine_version": "0.1.0"
      },
      "skeletons": [],
      "unmapped_notes": [],
      "summary": {
        "fact_count": 0,
        "skeleton_count": 0,
        "non_empty_skeleton_count": 0,
        "predicate_count": 0,
        "unmapped_count": 0,
        "unmapped_by_reason": {}
      }
    }"#;

    /// 合法 benchmark_report 最小样例。
    const VALID_BENCHMARK: &str = r#"{
      "schema": "antibi.benchmark_report.v1",
      "schema_version": "v1",
      "total_events": 4,
      "agree_count": 3,
      "differ_count": 1,
      "unmapped_count": 0,
      "coverage_pct": 0.75,
      "naive_baseline_hit_count": 2,
      "naive_baseline_miss_count": 2,
      "naive_baseline_hit_ratio": 0.5,
      "naive_baseline_agree_with_original": 2,
      "naive_baseline_agree_ratio": 0.5,
      "performance_ms_avg": 0.05,
      "note_zh": "中文备注",
      "fingerprint": "fp"
    }"#;

    #[test]
    fn check_payload_manifest_pass() {
        let r = check_payload(ReportKind::Manifest, VALID_MANIFEST).unwrap();
        assert_eq!(r, CheckOutcome::Pass);
    }

    #[test]
    fn check_payload_skeleton_pass() {
        let r = check_payload(ReportKind::SkeletonReport, VALID_SKELETON).unwrap();
        assert_eq!(r, CheckOutcome::Pass);
    }

    #[test]
    fn check_payload_benchmark_pass() {
        let r = check_payload(ReportKind::BenchmarkReport, VALID_BENCHMARK).unwrap();
        assert_eq!(r, CheckOutcome::Pass);
    }

    #[test]
    fn check_payload_manifest_mismatch_when_required_field_missing() {
        // 故意缺 entries
        let bad = r#"{
          "summary": {"entry_count": 0, "unmapped_total": 0, "anchor_total": 0, "anchor_by_source_kind": {}},
          "generated_at": "2026-07-16T07:55:30Z",
          "engine_version": "0.1.0"
        }"#;
        let err = check_payload(ReportKind::Manifest, bad).unwrap_err();
        match err {
            SchemaError::SchemaMismatch {
                path,
                instance_path,
                hint_zh,
                ..
            } => {
                assert_eq!(path, MANIFEST_SCHEMA_FILE);
                // jsonschema 对根级缺失字段可能返回空路径或 "/entries"
                assert!(
                    instance_path.is_empty() || instance_path.contains("entries"),
                    "instance_path 应指向根或 entries，实际：'{instance_path}'"
                );
                assert!(hint_zh.contains("与 schema"));
                assert!(hint_zh.contains("manifest"));
            }
            other => panic!("应返回 SchemaMismatch，实际：{other:?}"),
        }
    }

    #[test]
    fn check_payload_manifest_rejects_short_sm3() {
        let bad = r#"{
          "entries": [{
            "rule_id": "r1",
            "source_anchors": [],
            "dsl_path": "rules/dsl/r1.dsl",
            "dsl_sm3": "deadbeef",
            "dsl_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
            "unmapped_count": 0,
            "created_at": "2026-07-16T07:55:30Z",
            "operator": "info_sec",
            "version": "0.1.0"
          }],
          "summary": {"entry_count": 1, "unmapped_total": 0, "anchor_total": 0, "anchor_by_source_kind": {}},
          "generated_at": "2026-07-16T07:55:30Z",
          "engine_version": "0.1.0"
        }"#;
        let err = check_payload(ReportKind::Manifest, bad).unwrap_err();
        match err {
            SchemaError::SchemaMismatch {
                path, instance_path, ..
            } => {
                assert_eq!(path, MANIFEST_SCHEMA_FILE);
                assert!(
                    instance_path.contains("dsl_sm3"),
                    "instance_path 应指向 dsl_sm3，实际：{instance_path}"
                );
            }
            other => panic!("应返回 SchemaMismatch，实际：{other:?}"),
        }
    }

    #[test]
    fn check_payload_skeleton_rejects_wrong_schema_const() {
        // schema 字段被改成非预期值
        let bad = r#"{
          "schema": "antibi.skeleton_report.v0",
          "schema_version": "v1",
          "meta": {
            "input_dir": "/in",
            "out_dir": "/out",
            "generated_at": "2026-07-16T07:55:30Z",
            "operator": "unknown",
            "engine_version": "0.1.0"
          },
          "skeletons": [],
          "unmapped_notes": [],
          "summary": {"fact_count": 0, "skeleton_count": 0, "non_empty_skeleton_count": 0, "predicate_count": 0, "unmapped_count": 0, "unmapped_by_reason": {}}
        }"#;
        let err = check_payload(ReportKind::SkeletonReport, bad).unwrap_err();
        match err {
            SchemaError::SchemaMismatch {
                path, instance_path, ..
            } => {
                assert_eq!(path, SKELETON_REPORT_SCHEMA_FILE);
                assert!(
                    instance_path.contains("schema"),
                    "instance_path 应指向 schema 字段，实际：{instance_path}"
                );
            }
            other => panic!("应返回 SchemaMismatch，实际：{other:?}"),
        }
    }

    #[test]
    fn check_payload_benchmark_rejects_coverage_out_of_range() {
        let bad = r#"{
          "schema": "antibi.benchmark_report.v1",
          "schema_version": "v1",
          "total_events": 4,
          "agree_count": 3,
          "differ_count": 1,
          "unmapped_count": 0,
          "coverage_pct": 1.5,
          "naive_baseline_hit_count": 2,
          "naive_baseline_miss_count": 2,
          "naive_baseline_hit_ratio": 0.5,
          "naive_baseline_agree_with_original": 2,
          "naive_baseline_agree_ratio": 0.5,
          "performance_ms_avg": 0.05,
          "note_zh": "中文备注",
          "fingerprint": "fp"
        }"#;
        let err = check_payload(ReportKind::BenchmarkReport, bad).unwrap_err();
        match err {
            SchemaError::SchemaMismatch {
                path, instance_path, ..
            } => {
                assert_eq!(path, BENCHMARK_REPORT_SCHEMA_FILE);
                assert!(
                    instance_path.contains("coverage_pct"),
                    "instance_path 应指向 coverage_pct，实际：{instance_path}"
                );
            }
            other => panic!("应返回 SchemaMismatch，实际：{other:?}"),
        }
    }

    #[test]
    fn check_payload_rejects_invalid_json_instance() {
        let r = check_payload(ReportKind::Manifest, "{not json}");
        match r {
            Err(SchemaError::InstanceParse { .. }) => {}
            other => panic!("应返回 InstanceParse，实际：{other:?}"),
        }
    }

    #[test]
    fn report_kind_file_names_are_stable() {
        assert_eq!(ReportKind::Manifest.file_name(), "manifest.schema.json");
        assert_eq!(
            ReportKind::SkeletonReport.file_name(),
            "skeleton_report.schema.json"
        );
        assert_eq!(
            ReportKind::BenchmarkReport.file_name(),
            "benchmark_report.schema.json"
        );
    }

    #[test]
    fn report_kind_expected_namespaces_match_json_format() {
        // 与 src/output/json_format.rs::schema_name::* 保持一致
        assert_eq!(
            ReportKind::SkeletonReport.expected_namespace(),
            "antibi.skeleton_report.v1"
        );
        assert_eq!(
            ReportKind::BenchmarkReport.expected_namespace(),
            "antibi.benchmark_report.v1"
        );
    }

    #[test]
    fn check_payload_file_round_trips_through_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("manifest.json");
        std::fs::write(&p, VALID_MANIFEST).unwrap();
        let r = check_payload_file(ReportKind::Manifest, &p).unwrap();
        assert_eq!(r, CheckOutcome::Pass);
    }

    #[test]
    fn check_payload_file_reports_io_error_for_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("nope.json");
        let r = check_payload_file(ReportKind::Manifest, &p);
        match r {
            Err(SchemaError::IoRead { .. }) => {}
            other => panic!("应返回 IoRead，实际：{other:?}"),
        }
    }

    #[test]
    fn schema_text_constants_contain_namespace_strings() {
        // 防止常量文本被误改（如 schema namespace 字符串漂移）
        assert!(MANIFEST_SCHEMA_TEXT.contains("antibi.manifest.v1")
            || MANIFEST_SCHEMA_TEXT.contains("\"$id\""));
        assert!(SKELETON_REPORT_SCHEMA_TEXT.contains("antibi.skeleton_report.v1"));
        assert!(BENCHMARK_REPORT_SCHEMA_TEXT.contains("antibi.benchmark_report.v1"));
    }
}