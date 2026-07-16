//! `replay` 子命令实现（T26 任务）。
//!
//! 串接 `replay::benchmark::run_benchmark`：在合成事件上跑
//! OriginalRunner + DslRunner + NaiveBaseline 三方对比，落 `report.json`
//! + `report.md` 两份文件到 `--out-dir`。
//!
//! **参数**：
//! - `--events <PATH>` （必填）—— 合成事件 JSON 文件（`events_200.json` 等）
//! - `--skeletons <PATH>` （必填）—— distill 阶段产出的 `skeletons.json`
//! - `--rules <DIR>` （必填）—— 含若干 `.dsl` 文件的目录
//! - `--out-dir <DIR>` （必填）—— 落盘 `report.json` + `report.md`
//! - `--config <PATH>` （可选）—— 仅记录到日志
//! - `--log-dir <DIR>` （可选）—— CLI 日志落 `log.txt`
//!
//! **退出码**：0 完成 / 3 解析失败（skeletons / events / DSL 任一解析错）
//! / 4 I/O / 1 输入。

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

use crate::cli::exit;
use crate::cli::validate_cmd::CliLog;
use crate::dsl::{parse_dsl, DslAst};
use crate::domain::RuleSkeleton;
use crate::replay::benchmark::{run_benchmark, render_markdown, to_json, BenchmarkReport};
use crate::replay::event::ReplayEvent;

/// `replay` 子命令错误类型。
#[derive(Debug, Error)]
pub enum ReplayCmdError {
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
    #[error("无法读取 events {path}: {source}")]
    ReadEvents {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法解析 events JSON {path}: {source}")]
    ParseEvents {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("无法读取 rules 目录 {path}: {source}")]
    ReadRulesDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法读取 DSL 文件 {path}: {source}")]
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
    #[error("replay benchmark 编译失败: {0}")]
    Compile(String),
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
}

/// `replay --bench --events ... --skeletons ... --rules ... --out-dir ...` 主入口。
pub fn run(
    events_path: &Path,
    skeletons_path: &Path,
    rules_dir: &Path,
    out_dir: &Path,
    log: &mut CliLog,
) -> Result<(u8, PathBuf), ReplayCmdError> {
    // 0. 准备 out_dir
    if !out_dir.as_os_str().is_empty() && !out_dir.exists() {
        fs::create_dir_all(out_dir).map_err(|source| ReplayCmdError::MkdirOut {
            path: out_dir.to_path_buf(),
            source,
        })?;
    }

    log.info(&format!(
        "replay 开始：events={} skeletons={} rules_dir={} out_dir={}",
        events_path.display(),
        skeletons_path.display(),
        rules_dir.display(),
        out_dir.display()
    ));

    // 1. 读 skeletons.json（Vec<RuleSkeleton>）
    let skel_text = fs::read_to_string(skeletons_path).map_err(|source| {
        ReplayCmdError::ReadSkeletons {
            path: skeletons_path.to_path_buf(),
            source,
        }
    })?;
    // SkeletonReport.skeletons 字段与 Vec<RuleSkeleton> 不直接互通：先尝试裸 Vec 解析，
    // 失败时尝试 SkeletonReport 包装。
    let skeletons: Vec<RuleSkeleton> = match serde_json::from_str::<Vec<RuleSkeleton>>(&skel_text) {
        Ok(v) => v,
        Err(_) => {
            // 退路：尝试 SkeletonReport 包装
            #[derive(Deserialize)]
            struct Wrapper {
                skeletons: Vec<RuleSkeleton>,
            }
            serde_json::from_str::<Wrapper>(&skel_text)
                .map_err(|source| ReplayCmdError::ParseSkeletons {
                    path: skeletons_path.to_path_buf(),
                    source,
                })?
                .skeletons
        }
    };
    log.info(&format!("已加载 {} 条骨架", skeletons.len()));

    // 2. 读 events.json（Vec<ReplayEvent>）
    let events_text = fs::read_to_string(events_path).map_err(|source| ReplayCmdError::ReadEvents {
        path: events_path.to_path_buf(),
        source,
    })?;
    // 同时支持裸 Vec 与 { "events": [...] } 包裹（T17 产物形态）。
    let events: Vec<ReplayEvent> = match serde_json::from_str::<Vec<ReplayEvent>>(&events_text) {
        Ok(v) => v,
        Err(_) => {
            #[derive(Deserialize)]
            struct Wrapper {
                events: Vec<ReplayEvent>,
            }
            serde_json::from_str::<Wrapper>(&events_text)
                .map_err(|source| ReplayCmdError::ParseEvents {
                    path: events_path.to_path_buf(),
                    source,
                })?
                .events
        }
    };
    log.info(&format!("已加载 {} 条合成事件", events.len()));

    // 3. 读 rules_dir 下所有 .dsl → Vec<DslAst>
    let rules = load_dsl_dir(rules_dir)?;
    log.info(&format!("已加载 {} 条 DSL 规则", rules.len()));

    // 4. 选定第一个非空骨架作为 benchmark 的"原实现"输入
    let skeleton = pick_first_nonempty(&skeletons).ok_or_else(|| {
        ReplayCmdError::Compile("skeletons 中无可用骨架（全部为空或列表为空）".to_owned())
    })?;
    log.info(&format!(
        "选定骨架 {} (predicate_count={})",
        skeleton.skeleton_id,
        skeleton.predicate_count()
    ));

    // 5. 跑 benchmark
    let report: BenchmarkReport = run_benchmark(&skeleton, &rules, &events)
        .map_err(|e| ReplayCmdError::Compile(format!("{e:?}")))?;

    // 6. 落 report.json + report.md
    let json_path = out_dir.join("report.json");
    let md_path = out_dir.join("report.md");
    fs::write(&json_path, to_json(&report)).map_err(|source| ReplayCmdError::Write {
        path: json_path.clone(),
        source,
    })?;
    fs::write(&md_path, render_markdown(&report)).map_err(|source| ReplayCmdError::Write {
        path: md_path.clone(),
        source,
    })?;
    log.info(&format!(
        "report 落盘：{} + {}（agree={} differ={} unmapped={}）",
        json_path.display(),
        md_path.display(),
        report.agree_count,
        report.differ_count,
        report.unmapped_count
    ));

    Ok((exit::EXIT_OK, json_path))
}

fn load_dsl_dir(rules_dir: &Path) -> Result<Vec<DslAst>, ReplayCmdError> {
    let entries = fs::read_dir(rules_dir).map_err(|source| ReplayCmdError::ReadRulesDir {
        path: rules_dir.to_path_buf(),
        source,
    })?;
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("dsl") {
            paths.push(p);
        }
    }
    paths.sort();

    let mut asts: Vec<DslAst> = Vec::new();
    for p in paths {
        let text = fs::read_to_string(&p).map_err(|source| ReplayCmdError::ReadDsl {
            path: p.clone(),
            source,
        })?;
        match parse_dsl(&text) {
            Ok(ast) => asts.push(ast),
            Err(errs) => {
                let summary = errs
                    .iter()
                    .map(|e| format!("第 {} 行: {}", e.line, e.msg_zh))
                    .collect::<Vec<_>>()
                    .join("; ");
                return Err(ReplayCmdError::DslParse {
                    path: p,
                    message: summary,
                });
            }
        }
    }
    Ok(asts)
}

fn pick_first_nonempty(skeletons: &[RuleSkeleton]) -> Option<RuleSkeleton> {
    skeletons.iter().find(|s| !s.is_empty).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::predicate::RulePredicateIR;
    use crate::ingest::{SourceAnchor, SourceKind};
    use std::path::PathBuf;

    fn dummy_predicate() -> RulePredicateIR {
        RulePredicateIR::drug_class(
            crate::domain::DrugClass::Carbapenem,
            SourceAnchor {
                source_kind: SourceKind::Sql,
                file_path: PathBuf::from("test.sql"),
                line: 1,
                col: 1,
                sheet: None,
                raw_text: "drug_class = 'CARBAPENEM'".to_owned(),
            },
        )
    }

    #[test]
    fn pick_first_nonempty_returns_first_match() {
        let empty = RuleSkeleton::empty("skel-empty", vec![], vec![]);
        let a = RuleSkeleton::with_predicates("skel-a", vec![dummy_predicate()], vec![]);
        let s = vec![empty, a.clone()];
        assert_eq!(pick_first_nonempty(&s).unwrap().skeleton_id, a.skeleton_id);
    }

    #[test]
    fn pick_first_nonempty_returns_none_for_all_empty() {
        let s = vec![RuleSkeleton::empty("skel-1", vec![], vec![])];
        assert!(pick_first_nonempty(&s).is_none());
    }
}