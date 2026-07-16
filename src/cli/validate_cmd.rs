//! `validate` 子命令实现（T26 任务）。
//!
//! 串接 `dsl::validate_file` 入口；CLI 仅做参数解析 + 落盘 + 退出码
//! 映射，不引入新校验逻辑（DSL 校验全部在 `dsl::` 模块）。
//!
//! **参数**：
//! - `--dsl <PATH>` （必填）—— 待校验 DSL 文件
//! - `--out-dir <DIR>` （必填）—— 落盘 `report.json` 的目录
//! - `--config <PATH>` （可选）—— 仅记录到日志；MVP 不读 config.toml
//! - `--log-dir <DIR>` （可选）—— CLI 日志落 `log.txt`
//!
//! **退出码**：0 通过 / 2 校验失败（含 DSL-E001..E006 任何一类）/ 3 解析失败 / 4 I/O / 1 输入。

use std::fs;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::cli::config::Strictness;
use crate::cli::exit;
use crate::dsl;
use crate::dsl::error_codes::format_cli_line;

/// `validate` 子命令的统一错误类型。CLI 主线按变体映射退出码。
#[derive(Debug, Error)]
pub enum ValidateCmdError {
    #[error("无法创建输出目录 {path}: {source}")]
    MkdirOut {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法写入 {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("序列化 report.json 失败: {0}")]
    Serialize(#[from] serde_json::Error),
    #[error("DSL 校验失败：{0}")]
    Validate(#[from] dsl::ValidateError),
}

/// `validate --dsl <P> --out-dir <DIR>` 主入口。
///
/// 返回 `(exit_code_u8, report_path)`：CLI 主线用退出码决定进程退出码。
///
/// `strictness` 来自 `Config::load(--config)`；MVP 阶段三档严格度通过
/// `enforce_type_check` / `enforce_evidence_non_empty` 控制 `dsl::validate_file`
/// 是否追加 evidence 非空 / 枚举白名单校验；详见 T29 step 4。
pub fn run(
    dsl_path: &Path,
    out_dir: &Path,
    log: &mut CliLog,
    strictness: Strictness,
) -> Result<(u8, PathBuf), ValidateCmdError> {
    // 1. 准备 out_dir
    if !out_dir.as_os_str().is_empty() && !out_dir.exists() {
        fs::create_dir_all(out_dir).map_err(|source| ValidateCmdError::MkdirOut {
            path: out_dir.to_path_buf(),
            source,
        })?;
    }

    log.info(&format!(
        "validate 开始：dsl={} out_dir={} strictness={}",
        dsl_path.display(),
        out_dir.display(),
        strictness
    ));

    // 2. 走 dsl::validate_file_with_strictness 三档严格度（T29）
    let (report, passed) = dsl::validate_file_with_strictness(dsl_path, strictness)?;

    log.info(&format!(
        "validate 完成：passed={} errors={} rule_id={}",
        passed,
        report.errors.len(),
        report.rule_id.as_deref().unwrap_or("(none)")
    ));

    // 2.5 T37：把每条 DslError 以「DSL-Exxx 第 N 行 [字段 X]: msg_zh」形态打到 stderr；
    //     一字不差地复用 docs/ERROR_CODES.md 的中文消息，便于临床药师/信息科按错误码查证。
    if !report.errors.is_empty() {
        eprintln!("[validate] 共 {} 条错误：", report.errors.len());
        for err in &report.errors {
            let line = format_cli_line(err);
            eprintln!("  {line}");
            log.info(&format!("  {line}"));
        }
    }

    // 3. 落 report.json
    let report_path = out_dir.join("report.json");
    let body = serde_json::to_string_pretty(&report)?;
    fs::write(&report_path, body).map_err(|source| ValidateCmdError::Write {
        path: report_path.clone(),
        source,
    })?;
    log.info(&format!("report 落盘：{}", report_path.display()));

    // 4. 退出码：0 通过 / 2 校验失败
    let code = if passed {
        exit::EXIT_OK
    } else {
        exit::EXIT_VALIDATION_FAILED
    };
    Ok((code, report_path))
}

/// 极简 CLI 日志（与 T26 step 4 一致）：
/// - 默认写到 stderr；
/// - 若构造时给了 log_dir，则把每条 `[info]` 追加到 `<log_dir>/log.txt`。
///
/// 不引入 env_logger / log crate；保持 MVP 零额外日志依赖。
pub struct CliLog {
    log_path: Option<PathBuf>,
}

impl CliLog {
    pub fn new(log_dir: Option<&Path>) -> Self {
        let log_path = log_dir.map(|d| d.join("log.txt"));
        if let Some(dir) = log_dir {
            if !dir.as_os_str().is_empty() && !dir.exists() {
                let _ = fs::create_dir_all(dir);
            }
        }
        Self { log_path }
    }

    pub fn info(&mut self, msg: &str) {
        eprintln!("[info] {msg}");
        if let Some(path) = &self.log_path {
            let line = format!("[info] {msg}\n");
            // 简化：append 失败不返回错误（仅 stderr 一行警告）
            use std::io::Write;
            if let Ok(mut f) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_tmp_dsl(content: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::Builder::new()
            .suffix(".dsl")
            .tempfile()
            .expect("tempfile");
        f.write_all(content.as_bytes()).unwrap();
        f
    }

    #[test]
    fn validate_passes_clean_dsl_returns_exit_zero() {
        let dsl = write_tmp_dsl(
            r#"rule "ok" {
                when in_class CARBAPENEM and within_days 3
                then require_approval Chief
                evidence: guideline_id="GUIDE-1", payer_doc="PAYER-A1"
            }"#,
        );
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("out");
        let mut log = CliLog::new(None);
        let (code, report_path) =
            run(dsl.path(), &out_dir, &mut log, Strictness::Strict)
                .expect("validate 应成功");
        assert_eq!(code, exit::EXIT_OK);
        assert!(report_path.exists());
        let body = fs::read_to_string(&report_path).unwrap();
        // serde_json::to_string_pretty 输出 "passed": true（含空格）
        assert!(body.contains("\"passed\": true"));
    }

    #[test]
    fn validate_fails_on_missing_evidence_returns_exit_two() {
        let dsl = write_tmp_dsl(
            r#"rule "bad" {
                when in_class CARBAPENEM
                then recommend "no evidence"
            }"#,
        );
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("out");
        let mut log = CliLog::new(None);
        let (code, _report_path) =
            run(dsl.path(), &out_dir, &mut log, Strictness::Strict)
                .expect("validate 应产出 report");
        assert_eq!(code, exit::EXIT_VALIDATION_FAILED);
    }

    #[test]
    fn validate_parse_failure_returns_report_with_error_kind() {
        let dsl = write_tmp_dsl(r#"rule "x" { when }"#);
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("out");
        let mut log = CliLog::new(None);
        let (code, report_path) =
            run(dsl.path(), &out_dir, &mut log, Strictness::Strict)
                .expect("validate 报告应写出");
        assert_eq!(code, exit::EXIT_VALIDATION_FAILED);
        let body = fs::read_to_string(&report_path).unwrap();
        assert!(body.contains("parse_failure") || body.contains("DSL-E001"));
    }

    #[test]
    fn validate_missing_file_returns_io_error() {
        let bogus = PathBuf::from("/tmp/does-not-exist-cli-validate-999.dsl");
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("out");
        let mut log = CliLog::new(None);
        let res = run(&bogus, &out_dir, &mut log, Strictness::Strict);
        assert!(matches!(res, Err(ValidateCmdError::Validate(_))));
    }

    #[test]
    fn cli_log_writes_to_log_dir_when_provided() {
        let tmp = tempfile::tempdir().unwrap();
        let log_dir = tmp.path().join("logs");
        let mut log = CliLog::new(Some(&log_dir));
        log.info("hello world");
        let log_path = log_dir.join("log.txt");
        assert!(log_path.exists(), "log.txt 应存在");
        let body = fs::read_to_string(&log_path).unwrap();
        assert!(body.contains("hello world"));
    }
}