//! 证据引用四维矩阵（T35）。
//!
//! 把 DSL `evidence` 段整理为「指南版本 × 医保文件号 × 审批级别 × 证据等级」
//! 的中文 Markdown 表格。若指南口径与医保口径在时间、审批级别或证据等级上
//! 不一致，只生成 [`EvidenceConflict`] 供人工签核，绝不在程序内自动裁定。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::domain::RuleSkeleton;
use crate::dsl::{DslAst, ThenEffect};

use super::natural::skeleton_to_dsl_ast;

const MISSING: &str = "未提供（待人工补录）";

/// 一条证据引用在指南、医保、审批和证据等级四个维度上的可核对视图。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceMatrix {
    pub rule_id: String,
    pub guideline_id: String,
    pub guideline_version: String,
    pub payer_doc: String,
    pub approval_level: String,
    pub evidence_level: String,
    #[serde(default)]
    pub conflicts: Vec<EvidenceConflict>,
}

/// 两个来源在同一证据维度上的冲突；仅提示人工复核，不自动裁定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceConflict {
    pub source_a: String,
    pub source_b: String,
    pub dimension: ConflictDimension,
    pub hint_zh: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictDimension {
    Time,
    ApprovalLevel,
    EvidenceLevel,
}

impl ConflictDimension {
    pub fn label_zh(self) -> &'static str {
        match self {
            Self::Time => "时间",
            Self::ApprovalLevel => "审批级别",
            Self::EvidenceLevel => "证据等级",
        }
    }
}

impl EvidenceMatrix {
    /// 从 DSL AST 构建矩阵，并检查三组可比较的双来源字段：
    ///
    /// - `effective_date` / `payer_effective_date` → 时间冲突；
    /// - `approval_level` / `payer_approval_level` → 审批级别冲突；
    /// - `evidence_level` / `payer_evidence_level` → 证据等级冲突。
    ///
    /// 字段缺失时明确显示待人工补录，不伪造引用，也不把缺失本身当作冲突。
    pub fn from_ast(ast: &DslAst) -> Self {
        let evidence = &ast.evidence;
        let approval_from_effect = match &ast.then_effect {
            ThenEffect::RequireApproval { level, .. } => Some(level.as_str()),
            _ => None,
        };
        let approval_level = evidence
            .get("approval_level")
            .map(String::as_str)
            .or(approval_from_effect)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(MISSING)
            .to_owned();

        let mut conflicts = Vec::new();
        push_conflict(
            &mut conflicts,
            evidence.get("effective_date"),
            evidence.get("payer_effective_date"),
            ConflictDimension::Time,
            "指南与医保生效时间不一致，请人工核对适用版本",
        );
        push_conflict(
            &mut conflicts,
            evidence.get("approval_level"),
            evidence.get("payer_approval_level"),
            ConflictDimension::ApprovalLevel,
            "指南与医保审批级别不一致，请临床药师与医保办复核",
        );
        push_conflict(
            &mut conflicts,
            evidence.get("evidence_level"),
            evidence.get("payer_evidence_level"),
            ConflictDimension::EvidenceLevel,
            "指南与医保证据等级不一致，请人工签核后再采用",
        );

        Self {
            rule_id: ast.rule_id.clone(),
            guideline_id: evidence_value(evidence.get("guideline_id")),
            guideline_version: evidence_value(evidence.get("guideline_version")),
            payer_doc: evidence_value(evidence.get("payer_doc")),
            approval_level,
            evidence_level: evidence_value(evidence.get("evidence_level")),
            conflicts,
        }
    }
}

fn evidence_value(value: Option<&String>) -> String {
    value
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(MISSING)
        .to_owned()
}

fn push_conflict(
    conflicts: &mut Vec<EvidenceConflict>,
    source_a: Option<&String>,
    source_b: Option<&String>,
    dimension: ConflictDimension,
    hint_zh: &str,
) {
    let (Some(source_a), Some(source_b)) = (source_a, source_b) else {
        return;
    };
    let source_a = source_a.trim();
    let source_b = source_b.trim();
    if source_a.is_empty() || source_b.is_empty() || source_a.eq_ignore_ascii_case(source_b) {
        return;
    }
    conflicts.push(EvidenceConflict {
        source_a: source_a.to_owned(),
        source_b: source_b.to_owned(),
        dimension,
        hint_zh: hint_zh.to_owned(),
    });
}

/// 渲染供临床药师、医保办共同复核的 Markdown 矩阵。
pub fn render_matrix(matrices: &[EvidenceMatrix]) -> String {
    let mut output = String::from(
        "# 证据引用完整性矩阵\n\n> 冲突仅供临床药师与医保办人工签核，系统不自动裁定。\n\n| 规则编号 | 指南 | 医保 | 审批 | 等级 | 冲突 |\n|---|---|---|---|---|---|\n",
    );

    for matrix in matrices {
        let guideline = format!("{} {}", matrix.guideline_id, matrix.guideline_version);
        let conflicts = if matrix.conflicts.is_empty() {
            "无".to_owned()
        } else {
            matrix
                .conflicts
                .iter()
                .map(|conflict| {
                    format!(
                        "{}：{} ↔ {}（{}）",
                        conflict.dimension.label_zh(),
                        conflict.source_a,
                        conflict.source_b,
                        conflict.hint_zh
                    )
                })
                .collect::<Vec<_>>()
                .join("<br>")
        };

        output.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            escape_cell(&matrix.rule_id),
            escape_cell(guideline.trim()),
            escape_cell(&matrix.payer_doc),
            escape_cell(&matrix.approval_level),
            escape_cell(&matrix.evidence_level),
            escape_cell(&conflicts),
        ));
    }

    output
}

/// 把单条规则矩阵写入 `<out_dir>/<rule_id>.evidence.md`。
pub fn write_evidence_md(matrix: &EvidenceMatrix, out_dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(out_dir)?;
    let path = out_dir.join(format!("{}.evidence.md", safe_file_stem(&matrix.rule_id)));
    std::fs::write(&path, render_matrix(std::slice::from_ref(matrix)))?;
    Ok(path)
}

/// 为所有可转换为 DSL AST 的规则骨架生成 `.evidence.md`。
///
/// 反迁移阶段尚未抽取出的证据字段会明确写为「待人工补录」，不会推测或伪造。
pub fn write_skeleton_evidence_mds(
    skeletons: &[RuleSkeleton],
    out_dir: &Path,
) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for skeleton in skeletons {
        if let Some(ast) = skeleton_to_dsl_ast(skeleton) {
            paths.push(write_evidence_md(&EvidenceMatrix::from_ast(&ast), out_dir)?);
        }
    }
    paths.sort();
    Ok(paths)
}

fn safe_file_stem(rule_id: &str) -> String {
    let stem: String = rule_id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if stem.is_empty() {
        "unnamed-rule".to_owned()
    } else {
        stem
    }
}

fn escape_cell(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', "<br>")
}
