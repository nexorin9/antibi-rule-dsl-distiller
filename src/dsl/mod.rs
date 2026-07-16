//! DSL 模块（M-2 反向迁移核第二段 / T14 起）。
//!
//! 子模块分工：
//! - [`keywords`]：20 个关键字白名单 + 编译期 `assert!`。
//! - [`ast`]：完整 `DslAst`（T15 起含 when_expr / then_effect / evidence）。
//! - [`errors`]：parser 级 [`errors::DslParseError`] + 校验级 [`errors::DslError`]
//!   + 错误种类 [`errors::DslErrorKind`] 与稳定错误码 DSL-E001..DSL-E006。
//! - [`grammar`]：基于 `peg` crate 的受限 grammar（T15 起扩展 `and` 链 + 三类 effect）。
//! - [`parser`]：对外暴露 [`parser::parse_dsl`] 入口。
//! - [`check_type`]：T15 引入的枚举白名单校验，输出 [`errors::DslError`] 列表。
//! - [`check_time`]：T16 引入的 `within_days` 时间窗校验（1..=365）。
//! - [`check_evidence`]：T16 引入的 `evidence:` 段必填字段 + 非空校验。
//!
//! 四道校验（parse / type / time / evidence）的统一入口 [`validate_file`]：
//! 先 `parse_dsl` → 若失败映射为 [`DslError`] 列表（`ParseFailure`）；
//! 若成功依次调用 `check_type` / `check_time` / `check_evidence` 累加。

pub mod ast;
pub mod check_evidence;
pub mod check_time;
pub mod check_type;
pub mod error_codes;
pub mod errors;
pub mod grammar;
pub mod keywords;
pub mod parser;

pub use ast::{DslAst, MicroState, ThenEffect, WhenExpr};
pub use check_evidence::{check_evidence, known_evidence_fields};
pub use check_time::check_time;
pub use check_type::check_type;
pub use error_codes::{code_for_kind, code_str, format_cli_line, DslErrorCode};
pub use errors::{DslError, DslErrorKind, DslParseError};
pub use keywords::KEYWORDS;
pub use parser::parse_dsl;

use std::fs;
use std::path::Path;

use thiserror::Error;

/// `validate_file` 入口错误（CLI 退出码映射用）。
#[derive(Debug, Error)]
pub enum ValidateError {
    #[error("无法读取 DSL 文件 {path}: {source}")]
    IoRead {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("序列化报告失败: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// DSL 校验报告（`validate_file` 落盘 JSON 的统一形态）。
///
/// 与 `docs/CONTRACT.md` 中 validate 子命令一致：顶层 `passed: bool`、
/// `rule_id: Option<String>`、`errors: Vec<DslError>`、`meta.total_errors`。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ValidationReport {
    /// 是否通过（errors 为空）
    pub passed: bool,
    /// DSL 中的规则 id（解析失败时为 None）
    pub rule_id: Option<String>,
    /// 累计错误（parse + type + time + evidence）
    pub errors: Vec<DslError>,
    /// 元信息（含文件路径、错误总数、耗时）
    pub meta: ValidationMeta,
}

/// 校验报告元信息。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ValidationMeta {
    /// 输入文件路径（绝对 / 相对原值）
    pub file: String,
    /// 总错误数
    pub total_errors: usize,
    /// 校验阶段累计耗时（毫秒，仅供诊断；非契约字段）
    pub elapsed_ms: u128,
}

/// DSL 四道校验统一入口（T16：CLI `validate` 子命令前置）。
///
/// 流程：
/// 1. 读文件；
/// 2. `parse_dsl` → 解析失败则把每个 [`DslParseError`] 折成
///    [`DslError`] 的 [`DslErrorKind::ParseFailure`] 变体；
/// 3. 解析成功则顺序走 `check_type` → `check_time` → `check_evidence`，
///    所有 [`DslError`] 累加到 `errors`。
///
/// 返回 `(report, passed)`：CLI 据此写 `--report-path` 并决定退出码（0 通过 / 2 失败）。
///
/// **注意**：此函数始终走全部 4 道校验（parse + type + time + evidence），
/// 等价于 `validate_file_with_strictness(path, Strictness::Strict)`；CLI 主线
/// 走 `validate_file_with_strictness` 以便按 T29 严格度档位收紧 / 放松校验范围。
pub fn validate_file(path: &Path) -> Result<(ValidationReport, bool), ValidateError> {
    validate_file_with_strictness(path, crate::cli::config::Strictness::Strict)
}

/// T29 严格度感知版 [`validate_file`]。
///
/// - `Loose`：仅 `parse + time`；跳过 `type` 与 `evidence`；
/// - `Default`：在 `Loose` 基础上加 `type`；跳过 `evidence`；
/// - `Strict`：在 `Default` 基础上加 `evidence`（含 `EmptyEvidenceValue`）。
///
/// 返回 `(report, passed)` 与 `validate_file` 一致。
pub fn validate_file_with_strictness(
    path: &Path,
    strictness: crate::cli::config::Strictness,
) -> Result<(ValidationReport, bool), ValidateError> {
    let started = std::time::Instant::now();
    let source = fs::read_to_string(path).map_err(|source| ValidateError::IoRead {
        path: path.to_path_buf(),
        source,
    })?;

    let mut errors: Vec<DslError> = Vec::new();
    let mut rule_id: Option<String> = None;

    match parse_dsl(&source) {
        Ok(ast) => {
            rule_id = Some(ast.rule_id.clone());
            if strictness.enforce_type_check() {
                errors.extend(check_type(&ast));
            }
            errors.extend(check_time(&ast));
            if strictness.enforce_evidence_non_empty() {
                errors.extend(check_evidence(&ast));
            }
        }
        Err(parse_errs) => {
            for pe in parse_errs {
                errors.push(DslError::new(
                    DslErrorKind::ParseFailure {
                        expected: vec!["rule / when / then / evidence".to_string()],
                    },
                    pe.line,
                    pe.col,
                    "dsl_syntax",
                    format!("第 {} 行：DSL 语法解析失败（{}）", pe.line, pe.msg_zh),
                ));
            }
        }
    }

    let total_errors = errors.len();
    let report = ValidationReport {
        passed: errors.is_empty(),
        rule_id,
        errors,
        meta: ValidationMeta {
            file: path.display().to_string(),
            total_errors,
            elapsed_ms: started.elapsed().as_millis(),
        },
    };
    let passed = report.passed;
    Ok((report, passed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn validate_file_passes_on_clean_dsl() {
        let mut f = tempfile::Builder::new()
            .suffix(".dsl")
            .tempfile()
            .expect("tempfile");
        write!(
            f,
            r#"rule "carbapenem-special" {{
                when in_class CARBAPENEM and within_days 3
                then require_approval Chief
                evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
            }}"#
        )
        .unwrap();
        let (report, passed) = validate_file(f.path()).expect("文件存在，应可读");
        assert!(passed, "正向规则应通过：{:?}", report.errors);
        assert!(report.passed);
        assert_eq!(report.rule_id.as_deref(), Some("carbapenem-special"));
        assert!(report.errors.is_empty());
        assert_eq!(report.meta.total_errors, 0);
    }

    #[test]
    fn validate_file_fails_on_missing_evidence() {
        let mut f = tempfile::Builder::new()
            .suffix(".dsl")
            .tempfile()
            .expect("tempfile");
        write!(
            f,
            r#"rule "no-evidence" {{
                when in_class CARBAPENEM
                then recommend "无 evidence"
            }}"#
        )
        .unwrap();
        let (report, passed) = validate_file(f.path()).unwrap();
        assert!(!passed);
        assert!(report
            .errors
            .iter()
            .any(|e| e.code() == "DSL-E004"), "应至少含一条 DSL-E004");
    }

    #[test]
    fn validate_file_fails_on_time_out_of_range() {
        let mut f = tempfile::Builder::new()
            .suffix(".dsl")
            .tempfile()
            .expect("tempfile");
        write!(
            f,
            r#"rule "bad-time" {{
                when within_days 999
                then recommend "时间窗非法"
                evidence: guideline_id="GUIDE-001", payer_doc="PAYER-A1"
            }}"#
        )
        .unwrap();
        let (report, passed) = validate_file(f.path()).unwrap();
        assert!(!passed);
        assert!(report
            .errors
            .iter()
            .any(|e| e.code() == "DSL-E003"), "应含 DSL-E003");
    }

    #[test]
    fn validate_file_returns_parse_failure() {
        let mut f = tempfile::Builder::new()
            .suffix(".dsl")
            .tempfile()
            .expect("tempfile");
        write!(f, "rule \"x\" {{ when }}").unwrap(); // 故意语法错
        let (report, passed) = validate_file(f.path()).unwrap();
        assert!(!passed);
        assert!(report
            .errors
            .iter()
            .any(|e| e.code() == "DSL-E001"), "应含 DSL-E001");
    }

    #[test]
    fn validate_file_missing_file_returns_io_error() {
        let bogus = std::path::PathBuf::from("/tmp/does-not-exist-9999.dsl");
        let res = validate_file(&bogus);
        assert!(matches!(res, Err(ValidateError::IoRead { .. })));
    }
}