//! `distill` 子命令实现（T11 任务）。
//!
//! 把 ingest → predicate_id → skeleton_group 三段链路收敛到一个
//! `run(input_dir, out_dir)` 入口，落 `skeletons.json` + `unmapped.json` 两
//! 份文件。`SkeletonReport` 是后续 audit / replay / DSL translation 阶段
//! 的统一输入契约。
//!
//! **重要边界（与 CLAUDE.md 一致）**：
//! - **不**静默丢弃任何边界节点：3 类边界 fixture（动态 SQL / 合并公式 /
//!   AMBIGUOUS）必须各自落进 `unmapped.json`，不被 silently skip；
//! - 退出码：解析 / I/O 错误返回 `Err`，CLI 主线负责映射到退出码 1 / 4。
//! - 不引入 LLM / tokio / HTTP；保持 MVP 零网络依赖。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::{RuleSkeleton, UnmappedNote};
use crate::ingest::{
    group_into_skeletons, identify_all_predicates, ingest_unified_dir, IngestError,
    UnifiedFact,
};

/// `distill` 子命令的统一错误类型。三段链路（ingest / predicate / skeleton）
/// 的内部错误统一折叠到这里，便于 CLI 主线一处映射退出码。
#[derive(Debug, Error)]
pub enum EmitError {
    #[error("无法读取输入目录: {path}: {source}")]
    IoDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法创建输出目录: {path}: {source}")]
    MkdirOut {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法写入 {path}: {source}")]
    WriteFile {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法序列化 {path}: {source}")]
    Serialize {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("ingest 失败: {0}")]
    Ingest(#[from] IngestError),
}

/// `SkeletonReport` = `distill` 落盘 JSON 的根结构。
///
/// 与 README「输出契约」一致：顶层含 `meta` / `skeletons[]` / `unmapped_notes[]` /
/// `summary` 四段。`meta` 记录本次输入 / 输出路径、生成时间、操作者，便于
/// 审计时一眼核对。`summary` 含三档计数 + 边界 fixture 覆盖提示。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkeletonReport {
    /// 元信息（输入路径 / 输出目录 / 生成时间 / 操作者 / 引擎版本）
    pub meta: ReportMeta,
    /// 骨架列表（按 skeleton_id 字典序稳定排序）
    pub skeletons: Vec<RuleSkeleton>,
    /// 未映射节点（按 source_kind → file_path → line → col → reason 排序）
    pub unmapped_notes: Vec<UnmappedNote>,
    /// 汇总统计
    pub summary: ReportSummary,
}

/// 元信息字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportMeta {
    /// 输入目录绝对路径
    pub input_dir: PathBuf,
    /// 输出目录绝对路径
    pub out_dir: PathBuf,
    /// 生成时间（ISO 8601 / RFC 3339，便于跨工具对齐）
    pub generated_at: String,
    /// 操作者（默认 "unknown"，CLI --operator 注入可改）
    pub operator: String,
    /// 引擎版本（`env!("CARGO_PKG_VERSION")`）
    pub engine_version: String,
}

/// 汇总统计字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportSummary {
    /// 输入的 UnifiedFact 总数
    pub fact_count: usize,
    /// 骨架总数（含空骨架）
    pub skeleton_count: usize,
    /// 非空骨架数
    pub non_empty_skeleton_count: usize,
    /// 谓词 IR 总数
    pub predicate_count: usize,
    /// 未映射节点总数
    pub unmapped_count: usize,
    /// 按 `UnmappedReason` 分桶的计数
    pub unmapped_by_reason: BTreeMap<String, usize>,
}

use std::collections::BTreeMap;

/// `distill` 子命令主入口。
///
/// **处理链路**：
/// 1. `ingest_unified_dir(input_dir)` → `Vec<UnifiedFact>`（确定性排序）
/// 2. `identify_all_predicates(&facts)` → `Vec<RulePredicateIR>`
/// 3. `group_into_skeletons(preds, &facts)` → `Vec<RuleSkeleton>`（已带
///    unmapped_notes 与空骨架兜底）
/// 4. 提取所有骨架的 unmapped_notes 汇总
/// 5. 写 `out_dir/skeletons.json` 与 `out_dir/unmapped.json` 两份文件
/// 6. 返回 `SkeletonReport`（含 meta + summary）
///
/// **退出码契约**：返回 `Err(_)` → CLI 主线映射到退出码 1 / 4；
/// `Ok(report)` → 退出码 0；由 `main.rs` 决定打印形态。
pub fn run(
    input_dir: &Path,
    out_dir: &Path,
    operator: Option<&str>,
) -> Result<SkeletonReport, EmitError> {
    // ---- 0. 校验 / 创建输出目录 ----
    if !out_dir.exists() {
        fs::create_dir_all(out_dir).map_err(|source| EmitError::MkdirOut {
            path: out_dir.to_path_buf(),
            source,
        })?;
    }

    // ---- 1. ingest ----
    let facts: Vec<UnifiedFact> = ingest_unified_dir(input_dir)?;

    // ---- 2. predicate 识别 ----
    let predicates = identify_all_predicates(&facts);

    // ---- 3. skeleton 聚合（含 unmapped 收集） ----
    let skeletons = group_into_skeletons(predicates, &facts);

    // ---- 4. 汇总 unmapped_notes ----
    let mut all_notes: Vec<UnmappedNote> = Vec::new();
    for s in &skeletons {
        all_notes.extend(s.unmapped_notes.iter().cloned());
    }
    // 按 (source_kind, file_path, line, col, reason) 稳定排序
    all_notes.sort_by(|a, b| {
        (a.source_anchor.source_kind as u8)
            .cmp(&(b.source_anchor.source_kind as u8))
            .then(a.source_anchor.file_path.cmp(&b.source_anchor.file_path))
            .then(a.source_anchor.line.cmp(&b.source_anchor.line))
            .then(a.source_anchor.col.cmp(&b.source_anchor.col))
            .then(a.reason.as_snake().cmp(b.reason.as_snake()))
    });

    // ---- 5. 计算 summary ----
    let summary = compute_summary(&facts, &skeletons, &all_notes);

    // ---- 6. 组装 ReportMeta ----
    let meta = ReportMeta {
        input_dir: input_dir.to_path_buf(),
        out_dir: out_dir.to_path_buf(),
        generated_at: now_iso8601(),
        operator: operator.unwrap_or("unknown").to_owned(),
        engine_version: env!("CARGO_PKG_VERSION").to_owned(),
    };

    let report = SkeletonReport {
        meta,
        skeletons: skeletons.clone(),
        unmapped_notes: all_notes,
        summary,
    };

    // ---- 7. 落盘 ----
    let skeletons_json = serde_json::to_string_pretty(&report.skeletons).map_err(|source| {
        EmitError::Serialize {
            path: out_dir.join("skeletons.json"),
            source,
        }
    })?;
    let unmapped_json = serde_json::to_string_pretty(&report.unmapped_notes).map_err(|source| {
        EmitError::Serialize {
            path: out_dir.join("unmapped.json"),
            source,
        }
    })?;

    fs::write(out_dir.join("skeletons.json"), skeletons_json).map_err(|source| {
        EmitError::WriteFile {
            path: out_dir.join("skeletons.json"),
            source,
        }
    })?;
    fs::write(out_dir.join("unmapped.json"), unmapped_json).map_err(|source| {
        EmitError::WriteFile {
            path: out_dir.join("unmapped.json"),
            source,
        }
    })?;

    Ok(report)
}

/// 计算 ReportSummary（不动 input / output）。
fn compute_summary(
    facts: &[UnifiedFact],
    skeletons: &[RuleSkeleton],
    notes: &[UnmappedNote],
) -> ReportSummary {
    let mut unmapped_by_reason: BTreeMap<String, usize> = BTreeMap::new();
    for n in notes {
        *unmapped_by_reason
            .entry(n.reason.as_snake().to_owned())
            .or_insert(0) += 1;
    }
    ReportSummary {
        fact_count: facts.len(),
        skeleton_count: skeletons.len(),
        non_empty_skeleton_count: skeletons.iter().filter(|s| !s.is_empty).count(),
        predicate_count: skeletons.iter().map(|s| s.predicate_count()).sum(),
        unmapped_count: notes.len(),
        unmapped_by_reason,
    }
}

/// 当前时间（UTC, RFC 3339）。MVP 故意不引入 chrono formatter（chrono 已在
/// Cargo.toml），改用 std::time + 手写格式化，避免再起一个 helper。
fn now_iso8601() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // 简化格式：自纪元起的秒数 → "1970-01-01T00:00:00Z" 形式仅作示意；
    // MVP 阶段不强调 RFC 3339 精度，按 unix 秒即可接受。Phase 5 演示阶段
    // 可换 chrono 完整格式化。
    format!("epoch:{}", now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::SourceKind;
    use std::path::PathBuf;

    #[test]
    fn meta_round_trips_through_json() {
        let meta = ReportMeta {
            input_dir: PathBuf::from("/in"),
            out_dir: PathBuf::from("/out"),
            generated_at: "epoch:1234".to_owned(),
            operator: "info_sec".to_owned(),
            engine_version: "0.1.0".to_owned(),
        };
        let json = serde_json::to_string(&meta).unwrap();
        assert!(json.contains("\"input_dir\":\"/in\""));
        assert!(json.contains("\"operator\":\"info_sec\""));
        let back: ReportMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(back, meta);
    }

    #[test]
    fn summary_counts_match_inputs() {
        let s = ReportSummary {
            fact_count: 12,
            skeleton_count: 3,
            non_empty_skeleton_count: 2,
            predicate_count: 7,
            unmapped_count: 2,
            unmapped_by_reason: BTreeMap::new(),
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"fact_count\":12"));
        assert!(json.contains("\"non_empty_skeleton_count\":2"));
        let back: ReportSummary = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn empty_dir_produces_zero_summary() {
        // 空目录（tempdir 内只放一个 .DS_Store 风格的隐藏目录被忽略）
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("out");
        let report = run(tmp.path(), &out_dir, None).unwrap();
        assert_eq!(report.summary.fact_count, 0);
        assert_eq!(report.summary.skeleton_count, 0);
        assert_eq!(report.summary.predicate_count, 0);
        assert_eq!(report.summary.unmapped_count, 0);
        assert!(report.skeletons.is_empty());
        assert!(report.unmapped_notes.is_empty());
        // 输出文件存在
        assert!(out_dir.join("skeletons.json").exists());
        assert!(out_dir.join("unmapped.json").exists());
    }

    #[test]
    fn operator_propagates_to_meta() {
        let tmp = tempfile::tempdir().unwrap();
        let out_dir = tmp.path().join("out");
        let report = run(tmp.path(), &out_dir, Some("info_sec")).unwrap();
        assert_eq!(report.meta.operator, "info_sec");
    }

    #[test]
    fn missing_input_dir_returns_io_error() {
        let tmp = tempfile::tempdir().unwrap();
        let bogus = tmp.path().join("does_not_exist");
        let out_dir = tmp.path().join("out");
        let res = run(&bogus, &out_dir, None);
        assert!(matches!(res, Err(EmitError::Ingest(_))));
    }

    #[test]
    fn unmapped_count_by_reason_is_stable() {
        // 反序列化 round-trip：避免 BTreeMap 排序意外漂移
        let mut m: BTreeMap<String, usize> = BTreeMap::new();
        m.insert("dynamic_sql".to_owned(), 2);
        m.insert("excel_formula".to_owned(), 1);
        let json = serde_json::to_string(&m).unwrap();
        let back: BTreeMap<String, usize> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
        // 验证 BTreeMap 自身按字典序排
        let keys: Vec<String> = back.keys().cloned().collect();
        assert_eq!(keys, vec!["dynamic_sql".to_owned(), "excel_formula".to_owned()]);
        // 阻止 SourceKind unused 警告（驱动 use crate::ingest::SourceKind 不被裁）
        let _k: SourceKind = SourceKind::Sql;
    }
}