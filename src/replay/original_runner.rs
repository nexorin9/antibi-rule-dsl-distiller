//! Original runner（mock 原 SQL / if-else 执行器）
//!
//! T18 把 `RuleSkeleton` 中已经抽取的谓词按原实现的「逐条判断、任一
//! 不满足即退出」语义回放到合成 `ReplayEvent`。这里只执行可由事件字段
//! 表达的判定；未映射黑盒节点永远不会被猜测为命中。

use crate::domain::predicate::{PredicateKind, RulePredicateIR};
use crate::domain::rule_skeleton::RuleSkeleton;
use crate::domain::unmapped::UnmappedReason;
use crate::replay::event::ReplayEvent;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::Arc;

/// 原实现回放结果。
///
/// `evidence_chain` 是稳定、可读的锚点串，包含每条已满足谓词的
/// `source_anchor`（文件、行列和原文），便于后续审计 / diff 阶段直接引用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "verdict")]
pub enum OriginalVerdict {
    Hit { evidence_chain: String },
    Miss { reason: String },
    BlackBox { source_anchor: String },
}

/// 对一条规则骨架执行原 SQL / if-else 语义的内存回放器。
#[derive(Debug, Clone)]
pub struct OriginalRunner {
    pub skeleton: Arc<RuleSkeleton>,
}

impl OriginalRunner {
    pub fn new(skeleton: Arc<RuleSkeleton>) -> Self {
        Self { skeleton }
    }

    /// 按谓词声明顺序求值。
    ///
    /// 规则实现采用短路语义：第一个不满足的谓词直接返回 `Miss`，因此
    /// `evidence_chain` 只包含已经实际通过的来源锚点。黑盒节点在任何
    /// 普通求值之前返回 `BlackBox`，避免对不可静态分析的逻辑作出猜测。
    pub fn run(&self, event: &ReplayEvent) -> OriginalVerdict {
        if let Some(note) = self
            .skeleton
            .unmapped_notes
            .iter()
            .find(|note| note.reason == UnmappedReason::BlackboxDll)
        {
            return OriginalVerdict::BlackBox {
                source_anchor: format_anchor(&note.source_anchor),
            };
        }

        if self.skeleton.predicates.is_empty() {
            return OriginalVerdict::Miss {
                reason: "规则骨架没有可执行谓词".to_owned(),
            };
        }

        let mut evidence_chain = String::new();
        for predicate in &self.skeleton.predicates {
            if let Some(reason) = evaluate_predicate(predicate, event) {
                return OriginalVerdict::Miss { reason };
            }
            if !evidence_chain.is_empty() {
                evidence_chain.push_str(" -> ");
            }
            evidence_chain.push_str(&format_anchor(&predicate.evidence));
        }

        OriginalVerdict::Hit { evidence_chain }
    }
}

/// 返回 `Some(reason)` 表示该谓词未满足，`None` 表示已满足。
fn evaluate_predicate(predicate: &RulePredicateIR, event: &ReplayEvent) -> Option<String> {
    match predicate.kind {
        PredicateKind::DrugClass => {
            let expected = match predicate.drug_class {
                Some(value) => value,
                None => return Some("规则缺少 drug_class 值，无法执行原实现谓词".to_owned()),
            };
            if event.drug_class == expected {
                None
            } else {
                Some(format!(
                    "药物分类不匹配：事件为 {}，规则要求 {}",
                    event.drug_class, expected
                ))
            }
        }
        PredicateKind::DoctorLevel => {
            let required = match predicate.doctor_level {
                Some(value) => value,
                None => return Some("规则缺少 doctor_level 值，无法执行原实现谓词".to_owned()),
            };
            if event.doctor_level.ge(required) {
                None
            } else {
                Some(format!(
                    "医师职级不满足：事件为 {}，规则要求 {} 及以上",
                    event.doctor_level, required
                ))
            }
        }
        PredicateKind::Microbiology => {
            let expected = match predicate.microbiology {
                Some(value) => value,
                None => return Some("规则缺少 microbiology 值，无法执行原实现谓词".to_owned()),
            };
            if event.microbiology == Some(expected) {
                None
            } else {
                Some(format!(
                    "微生物送检状态不满足：事件为 {}，规则要求 {}",
                    display_optional(event.microbiology),
                    expected
                ))
            }
        }
        PredicateKind::TimeWindow => {
            let required = match predicate.time_window {
                Some(value) => value,
                None => return Some("规则缺少 time_window 值，无法执行原实现谓词".to_owned()),
            };
            let actual = event.time_window_days;
            if required.is_valid()
                && actual.is_some_and(|days| days > 0 && days <= required.within_days)
            {
                None
            } else {
                Some(format!(
                    "时间窗不满足：事件为 {} 天，规则要求 1..={} 天",
                    actual
                        .map(|days| days.to_string())
                        .unwrap_or_else(|| "缺失".to_owned()),
                    required.within_days
                ))
            }
        }
        PredicateKind::Drug => Some("事件缺少 drug 字段，无法执行原实现谓词".to_owned()),
        PredicateKind::Dose => Some("事件缺少 dose 字段，无法执行原实现谓词".to_owned()),
        PredicateKind::Route => Some("事件缺少 route 字段，无法执行原实现谓词".to_owned()),
    }
}

fn display_optional<T: std::fmt::Display>(value: Option<T>) -> String {
    value
        .map(|v| v.to_string())
        .unwrap_or_else(|| "缺失".to_owned())
}

/// 将 `SourceAnchor` 压成稳定单行文本，便于 JSON / Markdown 审计输出。
fn format_anchor(anchor: &crate::ingest::SourceAnchor) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "{}:{}:{} [{}]",
        anchor.file_path.display(), anchor.line, anchor.col, anchor.raw_text
    );
    if let Some(sheet) = &anchor.sheet {
        let _ = write!(out, " sheet={sheet}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{DoctorLevel, DrugClass, MicroStatus, RulePredicateIR, TimeWindow};
    use crate::ingest::{SourceAnchor, SourceKind};
    use chrono::NaiveDate;
    use std::path::PathBuf;

    fn anchor(line: u32) -> SourceAnchor {
        SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("fixtures/rule.sql"),
            line,
            col: 1,
            sheet: None,
            raw_text: format!("predicate_{line}"),
        }
    }

    fn event() -> ReplayEvent {
        ReplayEvent::new(
            "evt-1",
            DrugClass::Carbapenem,
            DoctorLevel::AssociateChief,
            NaiveDate::from_ymd_opt(2026, 7, 16)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap(),
        )
        .with_microbiology(MicroStatus::NoPreSubmit)
        .with_time_window(3)
    }

    fn runner(predicates: Vec<RulePredicateIR>) -> OriginalRunner {
        OriginalRunner::new(Arc::new(RuleSkeleton::with_predicates(
            "skel-sql-0001-04",
            predicates,
            vec![],
        )))
    }

    #[test]
    fn all_supported_predicates_hit_and_preserve_anchor_chain() {
        let runner = runner(vec![
            RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2)),
            RulePredicateIR::doctor_level(DoctorLevel::Attending, anchor(3)),
            RulePredicateIR::microbiology(MicroStatus::NoPreSubmit, anchor(4)),
            RulePredicateIR::time_window(TimeWindow::new(7), anchor(5)),
        ]);

        let verdict = runner.run(&event());
        match verdict {
            OriginalVerdict::Hit { evidence_chain } => {
                assert!(evidence_chain.contains("rule.sql:2:1"));
                assert!(evidence_chain.contains("rule.sql:5:1"));
                assert_eq!(evidence_chain.matches("rule.sql:").count(), 4);
            }
            other => panic!("expected hit, got {other:?}"),
        }
    }

    #[test]
    fn first_failed_predicate_short_circuits_with_chinese_reason() {
        let runner = runner(vec![
            RulePredicateIR::drug_class(DrugClass::Glycopeptide, anchor(2)),
            RulePredicateIR::doctor_level(DoctorLevel::Resident, anchor(3)),
        ]);

        match runner.run(&event()) {
            OriginalVerdict::Miss { reason } => {
                assert!(reason.contains("药物分类不匹配"));
            }
            other => panic!("expected miss, got {other:?}"),
        }
    }

    #[test]
    fn zero_time_window_is_outside_rule_window() {
        let runner = runner(vec![RulePredicateIR::time_window(TimeWindow::new(3), anchor(2))]);
        let event = event().with_time_window(0);
        match runner.run(&event) {
            OriginalVerdict::Miss { reason } => assert!(reason.contains("时间窗不满足")),
            other => panic!("expected miss, got {other:?}"),
        }
    }

    #[test]
    fn blackbox_takes_precedence_and_keeps_anchor() {
        let note = crate::domain::UnmappedNote::new(
            anchor(9),
            UnmappedReason::BlackboxDll,
            "黑盒DLL无法静态分析，需要人工核对",
        );
        let skeleton = RuleSkeleton::with_predicates(
            "skel-sql-0009-01",
            vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(2))],
            vec![note],
        );
        let runner = OriginalRunner::new(Arc::new(skeleton));

        match runner.run(&event()) {
            OriginalVerdict::BlackBox { source_anchor } => {
                assert!(source_anchor.contains("rule.sql:9:1"));
            }
            other => panic!("expected blackbox, got {other:?}"),
        }
    }

    #[test]
    fn verdict_serialization_contains_anchor_for_audit() {
        let runner = runner(vec![RulePredicateIR::drug_class(
            DrugClass::Carbapenem,
            anchor(2),
        )]);
        let json = serde_json::to_string(&runner.run(&event())).unwrap();
        assert!(json.contains("evidence_chain"));
        assert!(json.contains("rule.sql:2:1"));
    }
}
