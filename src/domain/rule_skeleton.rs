//! 规则骨架（`RuleSkeleton`）
//!
//! 反迁移核（M-1）第八段（T09）。把分散的 `RulePredicateIR` 按启发式
//! 聚合成候选规则骨架：同 `source_kind` + 文件 + 谓词行号差 ≤5 行 →
//! 同一骨架；Excel 同 sheet 内行号差 ≤3 行 → 同一骨架；其余各自独立
//! 成骨架。
//!
//! **骨架 ID**：确定性格式 `skel-{source_kind}-{first_line:04}-{predicate_count:02}`
//! （行号 / 谓词数都用 zero-padded 十进制），保证跨运行字节级一致。
//!
//! **空骨架保留**：predicates 为空时仍产出 `RuleSkeleton`，`is_empty=true`
//! 标记，不静默丢弃——这是与 T10 unmapped 联合兜底的关键。
//!
//! **Anchor 集合**：一个骨架的所有谓词共享一组 source_anchor；
//! `source_anchors` 与 `predicates` 行号集合保持一致，便于 audit / diff
//! 阶段直接按锚点比对。

use serde::{Deserialize, Serialize};

use crate::ingest::SourceAnchor;
use crate::domain::predicate::RulePredicateIR;
use crate::domain::unmapped::UnmappedNote;

/// 一条候选规则骨架：聚合一组语义相关的 RulePredicateIR。
///
/// **serde 形态**：predicates / source_anchors / unmapped_notes 各自独立
/// 数组；下游 audit / replay / DSL translation 直接消费。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleSkeleton {
    /// 骨架 ID（确定性格式）
    pub skeleton_id: String,
    /// 该骨架下所有谓词（≥1 项时正常；0 项见 `is_empty`）
    pub predicates: Vec<RulePredicateIR>,
    /// 该骨架下所有事实锚点（含 predicates 之外的 raw 锚点）
    pub source_anchors: Vec<SourceAnchor>,
    /// 该骨架下未映射节点（动态 SQL / 合并公式 / 歧义谓词等）
    pub unmapped_notes: Vec<UnmappedNote>,
    /// predicates 为空时为 true；保留骨架不静默丢弃
    #[serde(default)]
    pub is_empty: bool,
}

impl RuleSkeleton {
    /// 构造一个空骨架（无 predicates）。
    pub fn empty(
        skeleton_id: impl Into<String>,
        anchors: Vec<SourceAnchor>,
        unmapped_notes: Vec<UnmappedNote>,
    ) -> Self {
        Self {
            skeleton_id: skeleton_id.into(),
            predicates: Vec::new(),
            source_anchors: anchors,
            unmapped_notes,
            is_empty: true,
        }
    }

    /// 构造一个非空骨架（至少 1 条 predicate）。
    pub fn with_predicates(
        skeleton_id: impl Into<String>,
        predicates: Vec<RulePredicateIR>,
        unmapped_notes: Vec<UnmappedNote>,
    ) -> Self {
        let source_anchors = predicates
            .iter()
            .map(|p| p.evidence.clone())
            .collect::<Vec<_>>();
        let is_empty = predicates.is_empty();
        Self {
            skeleton_id: skeleton_id.into(),
            predicates,
            source_anchors,
            unmapped_notes,
            is_empty,
        }
    }

    /// `predicate_count`（不含 anchors-only 的空骨架时为 0，正常 >0）
    pub fn predicate_count(&self) -> usize {
        self.predicates.len()
    }
}

/// 骨架分组启发式参数。
///
/// `sql_pixels` / `excel_pixels`（默认 5 / 3）来自 T09 step 3 启发式约束：
/// - SQL / Config：同行 ±5 行内归为同一骨架；
/// - Excel 同 sheet 内：±3 行内归为同一骨架。
///
/// 邻接阈值独立可变，便于 T11 / T13 调用方按场景调整。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkeletonGrouping {
    /// SQL / Config 行邻接阈值（默认 5）
    pub sql_pixels: u32,
    /// Excel 行邻接阈值（默认 3）
    pub excel_pixels: u32,
}

impl Default for SkeletonGrouping {
    fn default() -> Self {
        Self {
            sql_pixels: 5,
            excel_pixels: 3,
        }
    }
}

impl SkeletonGrouping {
    /// 默认分组启发式（SQL 5 / Excel 3）
    pub fn heuristic() -> Self {
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::predicate::RulePredicateIR;
    use crate::domain::DrugClass;
    use crate::ingest::{SourceKind, SourceAnchor};
    use std::path::PathBuf;

    fn anchor(line: u32, col: u32) -> SourceAnchor {
        SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("x.sql"),
            line,
            col,
            sheet: None,
            raw_text: "x".to_owned(),
        }
    }

    #[test]
    fn empty_skeleton_sets_is_empty_true() {
        let s = RuleSkeleton::empty("skel-sql-0001-00", vec![anchor(1, 1)], vec![]);
        assert!(s.is_empty);
        assert_eq!(s.predicate_count(), 0);
        assert_eq!(s.source_anchors.len(), 1);
    }

    #[test]
    fn with_predicates_collects_anchors() {
        let p1 = RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(3, 1));
        let p2 = RulePredicateIR::drug_class(DrugClass::Glycylcycline, anchor(5, 1));
        let s = RuleSkeleton::with_predicates(
            "skel-sql-0003-02",
            vec![p1.clone(), p2.clone()],
            vec![],
        );
        assert!(!s.is_empty);
        assert_eq!(s.predicate_count(), 2);
        assert_eq!(s.source_anchors.len(), 2);
        assert_eq!(s.source_anchors[0].line, 3);
        assert_eq!(s.source_anchors[1].line, 5);
    }

    #[test]
    fn skeleton_id_is_deterministic_format() {
        assert_eq!(
            "skel-sql-0007-03".to_owned(),
            format!("skel-{}-{:04}-{:02}", "sql", 7u32, 3u32)
        );
        assert_eq!(
            "skel-excel-0010-02".to_owned(),
            format!("skel-{}-{:04}-{:02}", "excel", 10u32, 2u32)
        );
    }

    #[test]
    fn grouping_default_is_5_and_3() {
        let g = SkeletonGrouping::default();
        assert_eq!(g.sql_pixels, 5);
        assert_eq!(g.excel_pixels, 3);
    }
}
