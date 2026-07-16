//! 三档分类（T19：Agree / Differ / Unmapped）
//!
//! 把 T18 的 `OriginalVerdict`、T19 的 `DslVerdict` 与 T09 的
//! `RuleSkeleton.unmapped_notes` 收敛到 `Classification ∈ {Agree, Differ,
//! Unmapped}`。
//!
//! ## 优先级
//! 1. `OriginalVerdict::BlackBox` 或 `skeleton.unmapped_notes` 非空 → **Unmapped**
//! 2. 否则按 Hit/Miss 是否一致分类：
//!    - (Hit, Hit) / (Miss, Miss) → **Agree**
//!    - (Hit, Miss) / (Miss, Hit) → **Differ**
//!
//! ## 与回放主入口的关系
//! `replay::run(...)` 把 OriginalRunner / DslRunner / events 串起来，
//! 逐条调用 `classify()` 并汇总到 `ClassificationCounts` + 差异样本 ID
//! 列表，作为 T21 benchmark 与 T22 SM3 manifest 的上游输入。

use serde::{Deserialize, Serialize};

use crate::domain::rule_skeleton::RuleSkeleton;
use crate::replay::dsl_runner::{CompileError, DslRunner, DslVerdict};
use crate::replay::event::ReplayEvent;
use crate::replay::original_runner::{OriginalRunner, OriginalVerdict};
use std::sync::Arc;

/// 三档分类结果。
///
/// - **Agree**：原实现与 DSL 求值一致（皆 Hit 或皆 Miss）；
/// - **Differ**：原实现与 DSL 求值不一致（一边 Hit、另一边 Miss）；
/// - **Unmapped**：黑盒节点或 unmapped_notes 非空，无法做语义等价比较。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    Agree,
    Differ,
    Unmapped,
}

impl std::fmt::Display for Classification {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Classification::Agree => "agree",
            Classification::Differ => "differ",
            Classification::Unmapped => "unmapped",
        })
    }
}

/// 三档计数 + 差异样本列表。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClassificationCounts {
    pub agree: usize,
    pub differ: usize,
    pub unmapped: usize,
}

impl ClassificationCounts {
    pub fn total(&self) -> usize {
        self.agree + self.differ + self.unmapped
    }
}

/// 回放运行的完整输出。
///
/// - `counts`：三档计数；
/// - `agree_event_ids` / `differ_event_ids` / `unmapped_event_ids`：按分类
///   归类的 event_id 列表（用于 T21 benchmark 报告与差异溯源）；
/// - 三类 ID 列表拼接后长度等于 `events.len()`。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayRunOutput {
    pub counts: ClassificationCounts,
    pub agree_event_ids: Vec<String>,
    pub differ_event_ids: Vec<String>,
    pub unmapped_event_ids: Vec<String>,
    /// 各分类的事件 ID 拼接串（确定性，便于 golden file 比对）
    pub fingerprint: String,
}

/// 三档分类主入口。
///
/// - 任一 `OriginalVerdict::BlackBox` → `Unmapped`；
/// - `skeleton.unmapped_notes` 非空 → `Unmapped`；
/// - 否则按 (Orig Hit?, Dsl Hit?) 矩阵判定 `Agree` / `Differ`。
pub fn classify(
    orig: &OriginalVerdict,
    dsl: DslVerdict,
    skeleton: &RuleSkeleton,
) -> Classification {
    if matches!(orig, OriginalVerdict::BlackBox { .. }) {
        return Classification::Unmapped;
    }
    if !skeleton.unmapped_notes.is_empty() {
        return Classification::Unmapped;
    }

    let orig_hit = matches!(orig, OriginalVerdict::Hit { .. });
    let dsl_hit = matches!(dsl, DslVerdict::Hit);
    match (orig_hit, dsl_hit) {
        (true, true) | (false, false) => Classification::Agree,
        (true, false) | (false, true) => Classification::Differ,
    }
}

/// 回放运行主入口（T19 步骤 6）。
///
/// 把 OriginalRunner（基于 `skeleton`）+ DslRunner（基于多条 `rules`）串到
/// 同一事件流上逐条分类；返回三档计数 + 差异样本 ID 列表。
///
/// **签名约定**：`replay::classify::run(skeleton, rules, events)`。
/// CLI（T26）会再加一层 `run_from_paths` 把 rules/events 从 JSON 文件读入。
pub fn run(
    skeleton: &RuleSkeleton,
    rules: &[crate::dsl::ast::DslAst],
    events: &[ReplayEvent],
) -> Result<ReplayRunOutput, CompileError> {
    let original = OriginalRunner::new(Arc::new(skeleton.clone()));
    let mut dsl_runner = DslRunner::new();
    for ast in rules {
        dsl_runner.add(ast)?;
    }

    let mut counts = ClassificationCounts::default();
    let mut agree_ids = Vec::new();
    let mut differ_ids = Vec::new();
    let mut unmapped_ids = Vec::new();

    for event in events {
        let orig = original.run(event);
        let dsl = dsl_runner.run(event);
        let c = classify(&orig, dsl, skeleton);
        match c {
            Classification::Agree => {
                counts.agree += 1;
                agree_ids.push(event.event_id.clone());
            }
            Classification::Differ => {
                counts.differ += 1;
                differ_ids.push(event.event_id.clone());
            }
            Classification::Unmapped => {
                counts.unmapped += 1;
                unmapped_ids.push(event.event_id.clone());
            }
        }
    }

    let fingerprint = build_fingerprint(&counts, &agree_ids, &differ_ids, &unmapped_ids);

    Ok(ReplayRunOutput {
        counts,
        agree_event_ids: agree_ids,
        differ_event_ids: differ_ids,
        unmapped_event_ids: unmapped_ids,
        fingerprint,
    })
}

/// 确定性 fingerprint：拼接三档计数 + 各自 event_id 列表，便于跨进程比对。
fn build_fingerprint(
    counts: &ClassificationCounts,
    agree_ids: &[String],
    differ_ids: &[String],
    unmapped_ids: &[String],
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = write!(
        out,
        "agree={};differ={};unmapped={}|a={}|d={}|u={}",
        counts.agree,
        counts.differ,
        counts.unmapped,
        agree_ids.join(","),
        differ_ids.join(","),
        unmapped_ids.join(","),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::predicate::RulePredicateIR;
    use crate::domain::{DoctorLevel, DrugClass, MicroStatus, RuleSkeleton, UnmappedNote, UnmappedReason};
    use crate::ingest::{SourceAnchor, SourceKind};
    use std::path::PathBuf;

    fn anchor(line: u32) -> SourceAnchor {
        SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("fixtures/run_sample.sql"),
            line,
            col: 1,
            sheet: None,
            raw_text: format!("predicate_{line}"),
        }
    }

    fn clean_skeleton() -> RuleSkeleton {
        RuleSkeleton::with_predicates(
            "skel-clean",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![],
        )
    }

    #[test]
    fn blackbox_routes_to_unmapped() {
        let skeleton = RuleSkeleton::with_predicates(
            "skel-bb",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![UnmappedNote::new(
                anchor(10),
                UnmappedReason::BlackboxDll,
                "黑盒DLL无法静态分析",
            )],
        );
        let orig = OriginalVerdict::BlackBox {
            source_anchor: "x.sql:10:1".to_string(),
        };
        assert_eq!(classify(&orig, DslVerdict::Hit, &skeleton), Classification::Unmapped);
    }

    #[test]
    fn non_blackbox_with_unmapped_notes_routes_to_unmapped() {
        // 即使 orig 是 Hit，只要骨架有任意 unmapped_note，就视为不可等价比较 → Unmapped
        let skeleton = RuleSkeleton::with_predicates(
            "skel-unmapped",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![UnmappedNote::new(
                anchor(5),
                UnmappedReason::AmbiguousPredicate,
                "歧义字面量",
            )],
        );
        let orig_hit = OriginalVerdict::Hit {
            evidence_chain: "x.sql:2:1".to_string(),
        };
        assert_eq!(
            classify(&orig_hit, DslVerdict::Hit, &skeleton),
            Classification::Unmapped
        );
    }

    #[test]
    fn clean_skeleton_both_hit_means_agree() {
        let skeleton = clean_skeleton();
        let orig_hit = OriginalVerdict::Hit {
            evidence_chain: "x.sql:2:1".to_string(),
        };
        assert_eq!(
            classify(&orig_hit, DslVerdict::Hit, &skeleton),
            Classification::Agree
        );
    }

    #[test]
    fn clean_skeleton_both_miss_means_agree() {
        let skeleton = clean_skeleton();
        let orig_miss = OriginalVerdict::Miss {
            reason: "药物分类不匹配".to_string(),
        };
        assert_eq!(
            classify(&orig_miss, DslVerdict::Miss, &skeleton),
            Classification::Agree
        );
    }

    #[test]
    fn orig_hit_dsl_miss_means_differ() {
        let skeleton = clean_skeleton();
        let orig_hit = OriginalVerdict::Hit {
            evidence_chain: "x.sql:2:1".to_string(),
        };
        assert_eq!(
            classify(&orig_hit, DslVerdict::Miss, &skeleton),
            Classification::Differ
        );
    }

    #[test]
    fn orig_miss_dsl_hit_means_differ() {
        let skeleton = clean_skeleton();
        let orig_miss = OriginalVerdict::Miss {
            reason: "药物分类不匹配".to_string(),
        };
        assert_eq!(
            classify(&orig_miss, DslVerdict::Hit, &skeleton),
            Classification::Differ
        );
    }

    #[test]
    fn classification_counts_total_matches_sum() {
        let c = ClassificationCounts {
            agree: 60,
            differ: 10,
            unmapped: 30,
        };
        assert_eq!(c.total(), 100);
    }

    #[test]
    fn fingerprint_is_deterministic_for_same_classification() {
        let counts = ClassificationCounts {
            agree: 5,
            differ: 2,
            unmapped: 1,
        };
        let agree = vec!["a".to_string(), "b".to_string(), "c".to_string(), "d".to_string(), "e".to_string()];
        let differ = vec!["f".to_string(), "g".to_string()];
        let unmapped = vec!["h".to_string()];

        let fp1 = build_fingerprint(&counts, &agree, &differ, &unmapped);
        let fp2 = build_fingerprint(&counts, &agree, &differ, &unmapped);
        assert_eq!(fp1, fp2);
        assert!(fp1.starts_with("agree=5;differ=2;unmapped=1"));
        assert!(fp1.contains("a,b,c,d,e"));
    }

    #[test]
    fn fingerprint_changes_when_classification_changes() {
        let counts = ClassificationCounts {
            agree: 5,
            differ: 2,
            unmapped: 1,
        };
        let agree = vec!["a".to_string(), "b".to_string(), "c".to_string(), "d".to_string(), "e".to_string()];
        let differ = vec!["f".to_string(), "g".to_string()];
        let unmapped = vec!["h".to_string()];

        let fp1 = build_fingerprint(&counts, &agree, &differ, &unmapped);
        let mut counts2 = counts.clone();
        counts2.agree = 4;
        counts2.differ = 3;
        let fp2 = build_fingerprint(&counts2, &agree, &differ, &unmapped);
        assert_ne!(fp1, fp2);
    }

    #[test]
    fn classification_display_snake_case() {
        assert_eq!(Classification::Agree.to_string(), "agree");
        assert_eq!(Classification::Differ.to_string(), "differ");
        assert_eq!(Classification::Unmapped.to_string(), "unmapped");
    }

    #[test]
    fn run_returns_err_when_dsl_fails_to_compile() {
        use crate::dsl::ast::{DslAst, ThenEffect, WhenExpr};
        use std::collections::BTreeMap;
        let skeleton = clean_skeleton();
        let bad_rule = DslAst {
            rule_id: "bad".to_string(),
            when_expr: WhenExpr::InClass {
                class: "BOGUS".to_string(),
                line: 1,
            },
            then_effect: ThenEffect::Recommend {
                msg_zh: "x".to_string(),
                line: 99,
            },
            evidence: BTreeMap::new(),
            source_line: 1,
        };
        let err = run(&skeleton, &[bad_rule], &[]).unwrap_err();
        assert!(err.msg_zh().contains("未知药物分类"));
    }

    #[test]
    fn run_with_empty_events_returns_zero_counts() {
        use crate::dsl::ast::{DslAst, ThenEffect, WhenExpr};
        use std::collections::BTreeMap;
        let skeleton = clean_skeleton();
        let rule = DslAst {
            rule_id: "rule".to_string(),
            when_expr: WhenExpr::InClass {
                class: "CARBAPENEM".to_string(),
                line: 1,
            },
            then_effect: ThenEffect::Recommend {
                msg_zh: "x".to_string(),
                line: 99,
            },
            evidence: BTreeMap::new(),
            source_line: 1,
        };
        let out = run(&skeleton, &[rule], &[]).unwrap();
        assert_eq!(out.counts.total(), 0);
        assert_eq!(out.agree_event_ids.len(), 0);
        assert_eq!(out.differ_event_ids.len(), 0);
        assert_eq!(out.unmapped_event_ids.len(), 0);
    }
}