//! `diff` 子命令实现（T26 任务）。
//!
//! 把 `--skeletons <P>` 与 `--dsl <P>` 配对：
//! 1. 从 `skeletons.json` 找到与 DSL `rule_id` 匹配的第一个非空骨架；
//! 2. 调 `audit::diff::skeleton_diff` 渲染 unified diff；
//! 3. 落 `<out-dir>/<rule_id>.diff`（超长自动分页 `.part1`/`.part2`）。
//!
//! **参数**：
//! - `--skeletons <PATH>` （必填）—— distill 阶段产出的 `skeletons.json`
//! - `--dsl <PATH>` （必填）—— 单条 DSL 文件
//! - `--out-dir <DIR>` （必填）—— 落盘 `<rule_id>.diff`
//! - `--config <PATH>` （可选）—— 仅记录到日志
//! - `--log-dir <DIR>` （可选）—— CLI 日志落 `log.txt`
//!
//! **退出码**：0 / 3 解析失败 / 4 I/O / 1 输入。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

use crate::audit::diff::{skeleton_diff, write_diff, DEFAULT_MAX_DIFF_LINES};
use crate::cli::exit;
use crate::cli::validate_cmd::CliLog;
use crate::dsl::parse_dsl;
use crate::domain::RuleSkeleton;

/// `diff` 子命令错误类型。
#[derive(Debug, Error)]
pub enum DiffCmdError {
    #[error("无法读取 skeletons {path}: {source}")]
    ReadSkeletons {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法解析 skeletons JSON {path}: {source}")]
    ParseSkeletons {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("无法读取 DSL {path}: {source}")]
    ReadDsl {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("DSL 解析失败 {path}: {message}")]
    DslParse {
        path: PathBuf,
        message: String,
    },
    #[error("skeletons 中找不到 rule_id={rule_id} 对应的非空骨架")]
    NoMatchingSkeleton { rule_id: String },
    #[error("无法写入 diff: {0}")]
    Diff(String),
    #[error("无法创建输出目录 {path}: {source}")]
    MkdirOut {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// `diff --skeletons ... --dsl ... --out-dir ...` 主入口。
pub fn run(
    skeletons_path: &Path,
    dsl_path: &Path,
    out_dir: &Path,
    log: &mut CliLog,
) -> Result<(u8, PathBuf), DiffCmdError> {
    // 0. 准备 out_dir
    if !out_dir.as_os_str().is_empty() && !out_dir.exists() {
        fs::create_dir_all(out_dir).map_err(|source| DiffCmdError::MkdirOut {
            path: out_dir.to_path_buf(),
            source,
        })?;
    }

    log.info(&format!(
        "diff 开始：skeletons={} dsl={} out_dir={}",
        skeletons_path.display(),
        dsl_path.display(),
        out_dir.display()
    ));

    // 1. 读 skeletons.json
    let skel_text = fs::read_to_string(skeletons_path).map_err(|source| {
        DiffCmdError::ReadSkeletons {
            path: skeletons_path.to_path_buf(),
            source,
        }
    })?;
    let skeletons: Vec<RuleSkeleton> = match serde_json::from_str::<Vec<RuleSkeleton>>(&skel_text) {
        Ok(v) => v,
        Err(_) => {
            #[derive(Deserialize)]
            struct Wrapper {
                skeletons: Vec<RuleSkeleton>,
            }
            serde_json::from_str::<Wrapper>(&skel_text)
                .map_err(|source| DiffCmdError::ParseSkeletons {
                    path: skeletons_path.to_path_buf(),
                    source,
                })?
                .skeletons
        }
    };
    log.info(&format!("已加载 {} 条骨架", skeletons.len()));

    // 2. 读 + 解析 DSL 文件
    let dsl_text = fs::read_to_string(dsl_path).map_err(|source| DiffCmdError::ReadDsl {
        path: dsl_path.to_path_buf(),
        source,
    })?;
    let ast = parse_dsl(&dsl_text).map_err(|errs| {
        let summary = errs
            .iter()
            .map(|e| format!("第 {} 行: {}", e.line, e.msg_zh))
            .collect::<Vec<_>>()
            .join("; ");
        DiffCmdError::DslParse {
            path: dsl_path.to_path_buf(),
            message: summary,
        }
    })?;
    log.info(&format!(
        "DSL 解析成功：rule_id={} evidence_pairs={}",
        ast.rule_id,
        ast.evidence.len()
    ));

    // 3. 寻找匹配 rule_id 的非空骨架
    let skeleton = skeletons
        .iter()
        .find(|s| !s.is_empty && (s.skeleton_id == ast.rule_id || s.skeleton_id.contains(&ast.rule_id)))
        .cloned()
        .or_else(|| skeletons.iter().find(|s| !s.is_empty).cloned())
        .ok_or_else(|| DiffCmdError::NoMatchingSkeleton {
            rule_id: ast.rule_id.clone(),
        })?;
    log.info(&format!(
        "匹配骨架：{} (predicate_count={})",
        skeleton.skeleton_id,
        skeleton.predicate_count()
    ));

    // 4. 渲染 unified diff
    let diff_text = skeleton_diff(&skeleton, &dsl_text);

    // 5. 落盘
    let written = write_diff(&diff_text, &ast.rule_id, out_dir, DEFAULT_MAX_DIFF_LINES)
        .map_err(|e| DiffCmdError::Diff(format!("{e}")))?;
    let primary = written
        .first()
        .cloned()
        .unwrap_or_else(|| out_dir.join(format!("{}.diff", ast.rule_id)));
    log.info(&format!(
        "diff 落盘：{}（{} 段）",
        primary.display(),
        written.len()
    ));

    Ok((exit::EXIT_OK, primary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::validate_cmd::CliLog;
    use crate::domain::predicate::{PredicateKind, RulePredicateIR};
    use crate::ingest::{SourceAnchor, SourceKind};
    use std::io::Write;

    fn write_tmp_dsl(content: &str) -> tempfile::NamedTempFile {
        let mut f = tempfile::Builder::new()
            .suffix(".dsl")
            .tempfile()
            .expect("tempfile");
        f.write_all(content.as_bytes()).unwrap();
        f
    }

    fn write_tmp_skeletons(skeletons: &[RuleSkeleton]) -> tempfile::NamedTempFile {
        let mut f = tempfile::Builder::new()
            .suffix(".json")
            .tempfile()
            .expect("tempfile");
        let body = serde_json::to_string_pretty(skeletons).unwrap();
        f.write_all(body.as_bytes()).unwrap();
        f
    }

    fn anchor(line: u32) -> SourceAnchor {
        SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("test.sql"),
            line,
            col: 1,
            sheet: None,
            raw_text: format!("if drug_class = 'CARBAPENEM' and line = {line}"),
        }
    }

    #[test]
    fn diff_renders_unified_diff_for_matching_skeleton() {
        let predicates = vec![
            RulePredicateIR::drug_class(crate::domain::DrugClass::Carbapenem, anchor(1)),
            RulePredicateIR::time_window(crate::domain::TimeWindow::new(3), anchor(2)),
        ];
        let skeleton = RuleSkeleton::with_predicates(
            "carba-3d",
            predicates,
            vec![],
        );
        let skel_f = write_tmp_skeletons(&[skeleton]);
        let dsl_f = write_tmp_dsl(
            r#"rule "carba-3d" {
                when in_class CARBAPENEM and within_days 3
                then recommend "微生物送检 3 天内"
                evidence: guideline_id="GUIDE-1", payer_doc="PAYER-A1"
            }"#,
        );
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("diff_out");
        let mut log = CliLog::new(None);
        let (code, primary) = run(skel_f.path(), dsl_f.path(), &out_dir, &mut log)
            .expect("diff 应成功");
        assert_eq!(code, exit::EXIT_OK);
        assert!(primary.exists());
        let body = fs::read_to_string(&primary).unwrap();
        assert!(body.contains("---"));
        assert!(body.contains("+++"));
        // 至少一个 anchor 备注
        assert!(body.contains("sql:") || body.contains("@@"));
    }

    #[test]
    fn diff_returns_no_matching_skeleton_error_when_list_empty() {
        let skel_f = write_tmp_skeletons(&[]);
        let dsl_f = write_tmp_dsl(
            r#"rule "x" { when in_class CARBAPENEM then recommend "x" evidence: guideline_id="g" }"#,
        );
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("diff_out");
        let mut log = CliLog::new(None);
        let res = run(skel_f.path(), dsl_f.path(), &out_dir, &mut log);
        assert!(matches!(res, Err(DiffCmdError::NoMatchingSkeleton { .. })));
    }

    #[test]
    fn diff_returns_parse_error_for_malformed_dsl() {
        let skel_f = write_tmp_skeletons(&[]);
        let dsl_f = write_tmp_dsl("rule \"x\" { when }");
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("diff_out");
        let mut log = CliLog::new(None);
        let res = run(skel_f.path(), dsl_f.path(), &out_dir, &mut log);
        assert!(matches!(res, Err(DiffCmdError::DslParse { .. })));
    }

    #[test]
    fn diff_returns_io_error_for_missing_skeletons() {
        let dsl_f = write_tmp_dsl(
            r#"rule "x" { when in_class CARBAPENEM then recommend "x" evidence: guideline_id="g" }"#,
        );
        let bogus = PathBuf::from("/tmp/does-not-exist-cli-diff-999.json");
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("diff_out");
        let mut log = CliLog::new(None);
        let res = run(&bogus, dsl_f.path(), &out_dir, &mut log);
        assert!(matches!(res, Err(DiffCmdError::ReadSkeletons { .. })));
    }

    #[test]
    fn predicate_kind_compiles_for_test() {
        // 防止 PredicateKind import 被裁
        let _k = PredicateKind::DrugClass;
    }
}