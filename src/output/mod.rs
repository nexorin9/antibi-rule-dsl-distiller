//! 输出与产物格式化模块（M-5 第二段 / T27 起）。
//!
//! 包含：
//! - [`natural`]：把 DslAst 渲染为对临床药师 / 信息科可读的「一句话规则说明」，
//!   纯模板确定性，**不**调用 LLM。
//! - [`json_format`]：T28 统一 JSON 序列化 + schema 字段 + stdout 大小守门
//!   + `--json` / `--quiet` 模式；
//! - [`markdown_format`]：T28 三类报告（skeleton / benchmark / verify）的
//!   中文化 Markdown 模板。
//!
//! 所有模块保持 `pub mod` 单一入口；`pub use` 暴露常用 API。

pub mod evidence_matrix;
pub mod json_format;
pub mod markdown_format;
pub mod natural;
pub mod schema_check;

pub use evidence_matrix::{
    render_matrix, write_evidence_md, write_skeleton_evidence_mds, ConflictDimension,
    EvidenceConflict, EvidenceMatrix,
};

pub use json_format::{
    schema_name, should_print_to_stdout, to_pretty_json, write_pretty_json,
    BenchmarkReport as BenchmarkReportJson, DslErrorReport, FormatError as JsonFormatError,
    SCHEMA_VERSION, SkeletonReport, StdoutMode, WrittenJson, STDOUT_JSON_LIMIT_BYTES,
};
pub use markdown_format::{
    render_benchmark_report_md, render_skeleton_report_md, render_verify_report_md,
    write_benchmark_report_md, write_skeleton_report_md, write_verify_report_md,
    EXIT_CODE_TABLE_MD, FormatError as MarkdownFormatError,
};
pub use natural::{
    render_natural, render_natural_md, write_natural_md, write_skeleton_natural_mds,
    skeleton_to_dsl_ast, NaturalError, NaturalLanguage, TemplateBranch,
};
pub use schema_check::{
    check_benchmark_file, check_manifest_file, check_payload, check_payload_file,
    check_payload_with_text, check_skeleton_file, CheckOutcome, ReportKind, SchemaError,
    BENCHMARK_REPORT_SCHEMA_FILE, MANIFEST_SCHEMA_FILE, SKELETON_REPORT_SCHEMA_FILE,
};