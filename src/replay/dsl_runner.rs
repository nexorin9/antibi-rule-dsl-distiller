//! DSL runner（T19：DSL → 可执行谓词 + 三档分类输入）
//!
//! 把 T15 的 `DslAst.when_expr` 编译为可执行 `Predicate`，对 T17 的
//! `ReplayEvent` 逐条求值。`DslRunner` 同时持有多个编译后的谓词（每条
//! DSL 规则对应一个），任一命中即返回 `Hit`，否则 `Miss`。
//!
//! ## 设计要点
//! - **trait 化**：`Predicate` trait 把 6 类叶子谓词 + `And` 合成谓词抽象
//!   到同一接口，未来新增 `Or` / `Not` 只需新增 Box<dyn Predicate>；
//! - **保守求值**：未在 `ReplayEvent` 上表达的字段（如 drug 通用名）一律
//!   返回 false，避免在没有字段证据时假阳性；
//! - **错误诊断**：`CompileError` 把 drug_class / doctor_level / time_window
//!   错误归一为「行号 + 字段 + 中文一句话」三段式，与 T16 DslError 同风格。
//!
//! ## 与三档分类的关系
//! `DslRunner` 仅产出 `DslVerdict::{Hit, Miss}`；`Classification::{Agree,
//! Differ, Unmapped}` 在 `classify.rs` 收敛。

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::domain::{DoctorLevel, DrugClass, MicroStatus};
use crate::dsl::ast::{DslAst, WhenExpr};
use crate::replay::event::ReplayEvent;

/// DSL runner 求值结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DslVerdict {
    Hit,
    Miss,
}

impl fmt::Display for DslVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DslVerdict::Hit => "hit",
            DslVerdict::Miss => "miss",
        })
    }
}

/// Predicate trait：所有 DSL 编译出来的谓词都实现此 trait。
///
/// `Send + Sync` 让 `DslRunner` 可以在并发 benchmark 中跨线程共享；
/// `description()` 提供稳定的字符串指纹供 golden file / hash 计算。
pub trait Predicate: fmt::Debug + Send + Sync {
    fn evaluate(&self, event: &ReplayEvent) -> bool;
    fn description(&self) -> String;
}

// ============ 叶子谓词 ============

/// `in_class <DrugClass>`：事件 drug_class == 规则 class
#[derive(Debug, Clone)]
pub struct InClassPredicate {
    pub class: DrugClass,
}

impl Predicate for InClassPredicate {
    fn evaluate(&self, event: &ReplayEvent) -> bool {
        event.drug_class == self.class
    }
    fn description(&self) -> String {
        format!("in_class({})", self.class)
    }
}

/// `in_subtype <DrugClass>`：与 InClass 同语义（保留独立类型便于未来扩展）
#[derive(Debug, Clone)]
pub struct InSubtypePredicate {
    pub class: DrugClass,
}

impl Predicate for InSubtypePredicate {
    fn evaluate(&self, event: &ReplayEvent) -> bool {
        event.drug_class == self.class
    }
    fn description(&self) -> String {
        format!("in_subtype({})", self.class)
    }
}

/// `level >= <DoctorLevel>`：事件 doctor_level rank ≥ 规则 level rank
#[derive(Debug, Clone)]
pub struct DoctorLevelGtePredicate {
    pub level: DoctorLevel,
}

impl Predicate for DoctorLevelGtePredicate {
    fn evaluate(&self, event: &ReplayEvent) -> bool {
        event.doctor_level.ge(self.level)
    }
    fn description(&self) -> String {
        format!("doctor_level >= {}", self.level)
    }
}

/// `microbiology <MicroState>`：事件 microbiology == 规则 state
#[derive(Debug, Clone)]
pub struct MicrobiologyPredicate {
    pub state: MicroStatus,
}

impl Predicate for MicrobiologyPredicate {
    fn evaluate(&self, event: &ReplayEvent) -> bool {
        event.microbiology == Some(self.state)
    }
    fn description(&self) -> String {
        format!("microbiology = {}", self.state)
    }
}

/// `within_days <N>`：事件 time_window_days ∈ 1..=N（0 与 None 均判 miss）
#[derive(Debug, Clone)]
pub struct TimeWithinPredicate {
    pub within_days: u32,
}

impl Predicate for TimeWithinPredicate {
    fn evaluate(&self, event: &ReplayEvent) -> bool {
        match event.time_window_days {
            Some(days) if days > 0 && days <= self.within_days => true,
            _ => false,
        }
    }
    fn description(&self) -> String {
        format!("within_days({})", self.within_days)
    }
}

/// `drug "<INN>"`：通用名匹配。
///
/// **保守语义**：`ReplayEvent` 不携带 drug 通用名字段；为避免在没有字段
/// 证据时假阳性命中，evaluate 始终返回 false，仅在 evidence / natural
/// language 输出层面被引用。T35 evidence 矩阵 / T27 自然语言模板可读取
/// `DrugPredicate.name` 字段。
#[derive(Debug, Clone)]
pub struct DrugPredicate {
    pub name: String,
}

impl Predicate for DrugPredicate {
    fn evaluate(&self, _event: &ReplayEvent) -> bool {
        false
    }
    fn description(&self) -> String {
        format!("drug(\"{}\")", self.name)
    }
}

// ============ 复合谓词 ============

/// `expr and expr`：左右子谓词都满足时返回 true。
///
/// 短路语义：左侧不满足时直接返回 false，避免无谓的右侧求值；
/// `description()` 用括号包裹便于阅读。
#[derive(Debug)]
pub struct AndPredicate {
    pub left: Box<dyn Predicate>,
    pub right: Box<dyn Predicate>,
}

impl Predicate for AndPredicate {
    fn evaluate(&self, event: &ReplayEvent) -> bool {
        self.left.evaluate(event) && self.right.evaluate(event)
    }
    fn description(&self) -> String {
        format!("({} and {})", self.left.description(), self.right.description())
    }
}

// ============ 编译错误 ============

/// DSL 编译错误。
///
/// 与 T16 的 `DslError { kind, line, col, field, msg_zh }` 同风格：保留
/// `line` / `field` / 中文 msg_zh，便于临床药师 / 信息科统一阅读。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    /// 未知 drug_class / drug_subtype 字面量
    UnknownDrugClass { line: u32, field: String, value: String },
    /// 未知 doctor_level 字面量
    UnknownDoctorLevel { line: u32, field: String, value: String },
    /// 时间窗越界（须 ∈ 1..=365）
    TimeWindowOutOfRange { line: u32, value: u32 },
}

impl CompileError {
    pub fn line(&self) -> u32 {
        match self {
            CompileError::UnknownDrugClass { line, .. }
            | CompileError::UnknownDoctorLevel { line, .. }
            | CompileError::TimeWindowOutOfRange { line, .. } => *line,
        }
    }

    pub fn field(&self) -> &str {
        match self {
            CompileError::UnknownDrugClass { field, .. } => field,
            CompileError::UnknownDoctorLevel { field, .. } => field,
            CompileError::TimeWindowOutOfRange { .. } => "time_window",
        }
    }

    pub fn msg_zh(&self) -> String {
        match self {
            CompileError::UnknownDrugClass { value, .. } => {
                format!("未知药物分类：{}", value)
            }
            CompileError::UnknownDoctorLevel { value, .. } => {
                format!("未知医师职级：{}", value)
            }
            CompileError::TimeWindowOutOfRange { value, .. } => {
                format!("时间窗 {} 天超出 1..=365 范围", value)
            }
        }
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "第 {} 行 {}：{}",
            self.line(),
            self.field(),
            self.msg_zh()
        )
    }
}

impl std::error::Error for CompileError {}

// ============ 编译入口 ============

/// 把 `DslAst.when_expr` 编译为可执行 `Predicate`。
///
/// 返回 `Box<dyn Predicate>`；调用方负责存入 `DslRunner`。
/// 错误：`CompileError`，统一中文一句话。
pub fn build_predicate(ast: &DslAst) -> Result<Box<dyn Predicate>, CompileError> {
    build_predicate_from_expr(&ast.when_expr)
}

fn build_predicate_from_expr(expr: &WhenExpr) -> Result<Box<dyn Predicate>, CompileError> {
    match expr {
        WhenExpr::InClass { class, line } => {
            let parsed: DrugClass = class.parse().map_err(|_| CompileError::UnknownDrugClass {
                line: *line,
                field: "drug_class".to_owned(),
                value: class.clone(),
            })?;
            Ok(Box::new(InClassPredicate { class: parsed }))
        }
        WhenExpr::InSubtype { subtype, line } => {
            let parsed: DrugClass = subtype.parse().map_err(|_| CompileError::UnknownDrugClass {
                line: *line,
                field: "drug_subtype".to_owned(),
                value: subtype.clone(),
            })?;
            Ok(Box::new(InSubtypePredicate { class: parsed }))
        }
        WhenExpr::DoctorLevelGte { level, line } => {
            let parsed: DoctorLevel = level.parse().map_err(|_| CompileError::UnknownDoctorLevel {
                line: *line,
                field: "doctor_level".to_owned(),
                value: level.clone(),
            })?;
            Ok(Box::new(DoctorLevelGtePredicate { level: parsed }))
        }
        WhenExpr::Microbiology { state, line: _ } => Ok(Box::new(MicrobiologyPredicate {
            state: state.to_micro_status(),
        })),
        WhenExpr::TimeWithin { within_days, line } => {
            if !(1..=365).contains(within_days) {
                return Err(CompileError::TimeWindowOutOfRange {
                    line: *line,
                    value: *within_days,
                });
            }
            Ok(Box::new(TimeWithinPredicate { within_days: *within_days }))
        }
        WhenExpr::Drug { name, line: _ } => Ok(Box::new(DrugPredicate { name: name.clone() })),
        WhenExpr::And { left, right, line: _ } => {
            let l = build_predicate_from_expr(left)?;
            let r = build_predicate_from_expr(right)?;
            Ok(Box::new(AndPredicate { left: l, right: r }))
        }
    }
}

// ============ DSL runner ============

/// DSL runner：持有 N 条编译后的 `Predicate`，对事件流求值。
///
/// **构造**：
/// - `DslRunner::new()`：空 runner（无任何规则）；
/// - `DslRunner::add(&ast)`：追加一条 DSL 规则（编译失败立即返回 Err 且
///   不修改 runner）；
/// - `DslRunner::from_rules(asts)`：批量构造，任一失败即 Err。
///
/// **求值**：`run(&event)` 对所有谓词做短路求值，任一命中返回 `Hit`，
/// 否则 `Miss`。空 runner 永远返回 `Miss`（与「无规则则不触发」一致）。
#[derive(Debug, Default)]
pub struct DslRunner {
    predicates: Vec<Box<dyn Predicate>>,
}

impl DslRunner {
    pub fn new() -> Self {
        Self::default()
    }

    /// 追加一条 DSL 规则；编译失败返回 Err 且不改 runner。
    pub fn add(&mut self, ast: &DslAst) -> Result<(), CompileError> {
        let p = build_predicate(ast)?;
        self.predicates.push(p);
        Ok(())
    }

    /// 从多条 DSL 规则批量构造；任一编译失败立即返回 Err（已成功的部分
    /// 保留在返回的 Err 之外，但调用方应放弃整个 runner）。
    pub fn from_rules<I>(rules: I) -> Result<Self, CompileError>
    where
        I: IntoIterator<Item = DslAst>,
    {
        let mut runner = Self::new();
        for ast in rules {
            runner.add(&ast)?;
        }
        Ok(runner)
    }

    /// 对一条事件求值：任一谓词命中即 Hit，否则 Miss。
    pub fn run(&self, event: &ReplayEvent) -> DslVerdict {
        for p in &self.predicates {
            if p.evaluate(event) {
                return DslVerdict::Hit;
            }
        }
        DslVerdict::Miss
    }

    pub fn predicate_count(&self) -> usize {
        self.predicates.len()
    }

    /// 所有谓词描述的稳定列表（确定性 hash 输入）。
    pub fn descriptions(&self) -> Vec<String> {
        self.predicates.iter().map(|p| p.description()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsl::ast::{MicroState, ThenEffect};
    use crate::domain::DoctorLevel;
    use chrono::NaiveDate;
    use std::collections::BTreeMap;

    fn ts() -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 7, 16)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    }

    fn event(
        drug_class: DrugClass,
        doctor_level: DoctorLevel,
        micro: Option<MicroStatus>,
        tw: Option<u32>,
    ) -> ReplayEvent {
        let mut e = ReplayEvent::new("evt-1", drug_class, doctor_level, ts())
            .with_microbiology(micro.unwrap_or(MicroStatus::PreSubmit));
        if let Some(days) = tw {
            e = e.with_time_window(days);
        }
        e
    }

    fn build_dsl(when: WhenExpr) -> DslAst {
        DslAst {
            rule_id: "rule_test".to_string(),
            when_expr: when,
            then_effect: ThenEffect::Recommend {
                msg_zh: "test".to_string(),
                line: 99,
            },
            evidence: BTreeMap::new(),
            source_line: 1,
        }
    }

    #[test]
    fn in_class_predicate_matches_carbapenem_only() {
        let ast = build_dsl(WhenExpr::InClass {
            class: "CARBAPENEM".to_string(),
            line: 1,
        });
        let p = build_predicate(&ast).unwrap();
        assert!(p.evaluate(&event(DrugClass::Carbapenem, DoctorLevel::Attending, None, None)));
        assert!(!p.evaluate(&event(DrugClass::Glycopeptide, DoctorLevel::Attending, None, None)));
    }

    #[test]
    fn doctor_level_gte_compares_by_rank() {
        let ast = build_dsl(WhenExpr::DoctorLevelGte {
            level: "associate_chief".to_string(),
            line: 1,
        });
        let p = build_predicate(&ast).unwrap();
        assert!(p.evaluate(&event(DrugClass::Other, DoctorLevel::AssociateChief, None, None)));
        assert!(p.evaluate(&event(DrugClass::Other, DoctorLevel::Chief, None, None)));
        assert!(!p.evaluate(&event(DrugClass::Other, DoctorLevel::Attending, None, None)));
        assert!(!p.evaluate(&event(DrugClass::Other, DoctorLevel::Resident, None, None)));
    }

    #[test]
    fn microbiology_predicate_uses_event_field() {
        let ast = build_dsl(WhenExpr::Microbiology {
            state: MicroState::NoPreSubmit,
            line: 1,
        });
        let p = build_predicate(&ast).unwrap();
        assert!(p.evaluate(&event(
            DrugClass::Other,
            DoctorLevel::Resident,
            Some(MicroStatus::NoPreSubmit),
            None
        )));
        assert!(!p.evaluate(&event(
            DrugClass::Other,
            DoctorLevel::Resident,
            Some(MicroStatus::PreSubmit),
            None
        )));
    }

    #[test]
    fn time_within_predicate_handles_zero_and_above_window() {
        let ast = build_dsl(WhenExpr::TimeWithin {
            within_days: 3,
            line: 1,
        });
        let p = build_predicate(&ast).unwrap();
        // within window
        assert!(p.evaluate(&event(DrugClass::Other, DoctorLevel::Resident, None, Some(1))));
        assert!(p.evaluate(&event(DrugClass::Other, DoctorLevel::Resident, None, Some(3))));
        // outside window
        assert!(!p.evaluate(&event(DrugClass::Other, DoctorLevel::Resident, None, Some(0))));
        assert!(!p.evaluate(&event(DrugClass::Other, DoctorLevel::Resident, None, Some(7))));
        // missing field
        assert!(!p.evaluate(&event(DrugClass::Other, DoctorLevel::Resident, None, None)));
    }

    #[test]
    fn time_within_out_of_range_returns_compile_error() {
        let ast = build_dsl(WhenExpr::TimeWithin {
            within_days: 400,
            line: 5,
        });
        let err = build_predicate(&ast).unwrap_err();
        assert_eq!(err.line(), 5);
        assert_eq!(err.field(), "time_window");
        assert!(err.msg_zh().contains("400"));
    }

    #[test]
    fn unknown_drug_class_returns_compile_error_with_zh_msg() {
        let ast = build_dsl(WhenExpr::InClass {
            class: "no-such-class".to_string(),
            line: 3,
        });
        let err = build_predicate(&ast).unwrap_err();
        assert_eq!(err.line(), 3);
        assert_eq!(err.field(), "drug_class");
        assert!(err.msg_zh().contains("未知药物分类"));
    }

    #[test]
    fn unknown_doctor_level_returns_compile_error() {
        let ast = build_dsl(WhenExpr::DoctorLevelGte {
            level: "intern".to_string(),
            line: 7,
        });
        let err = build_predicate(&ast).unwrap_err();
        assert_eq!(err.line(), 7);
        assert_eq!(err.field(), "doctor_level");
        assert!(err.msg_zh().contains("未知医师职级"));
    }

    #[test]
    fn and_predicate_short_circuits_on_left_failure() {
        let ast = build_dsl(WhenExpr::And {
            left: Box::new(WhenExpr::InClass {
                class: "CARBAPENEM".to_string(),
                line: 1,
            }),
            right: Box::new(WhenExpr::DoctorLevelGte {
                level: "associate_chief".to_string(),
                line: 2,
            }),
            line: 1,
        });
        let p = build_predicate(&ast).unwrap();
        // both pass
        assert!(p.evaluate(&event(
            DrugClass::Carbapenem,
            DoctorLevel::AssociateChief,
            None,
            None
        )));
        // left fails (drug_class != Carbapenem)
        assert!(!p.evaluate(&event(
            DrugClass::Glycopeptide,
            DoctorLevel::AssociateChief,
            None,
            None
        )));
        // right fails (doctor_level < AssociateChief)
        assert!(!p.evaluate(&event(
            DrugClass::Carbapenem,
            DoctorLevel::Attending,
            None,
            None
        )));
    }

    #[test]
    fn drug_predicate_always_false_to_avoid_false_positive() {
        let ast = build_dsl(WhenExpr::Drug {
            name: "LINEZOLID".to_string(),
            line: 1,
        });
        let p = build_predicate(&ast).unwrap();
        assert!(!p.evaluate(&event(DrugClass::Oxazolidinone, DoctorLevel::Chief, None, None)));
    }

    #[test]
    fn empty_runner_returns_miss_for_any_event() {
        let runner = DslRunner::new();
        assert_eq!(
            runner.run(&event(DrugClass::Carbapenem, DoctorLevel::Chief, None, Some(3))),
            DslVerdict::Miss
        );
        assert_eq!(runner.predicate_count(), 0);
    }

    #[test]
    fn add_appends_predicate_and_run_returns_hit_when_any_matches() {
        let mut runner = DslRunner::new();
        runner
            .add(&build_dsl(WhenExpr::InClass {
                class: "CARBAPENEM".to_string(),
                line: 1,
            }))
            .unwrap();
        runner
            .add(&build_dsl(WhenExpr::InClass {
                class: "GLYCOPEPTIDE".to_string(),
                line: 2,
            }))
            .unwrap();
        assert_eq!(runner.predicate_count(), 2);

        let carb = event(DrugClass::Carbapenem, DoctorLevel::Resident, None, None);
        let glyco = event(DrugClass::Glycopeptide, DoctorLevel::Resident, None, None);
        let other = event(DrugClass::Quinolone, DoctorLevel::Resident, None, None);
        assert_eq!(runner.run(&carb), DslVerdict::Hit);
        assert_eq!(runner.run(&glyco), DslVerdict::Hit);
        assert_eq!(runner.run(&other), DslVerdict::Miss);
    }

    #[test]
    fn add_returns_err_and_does_not_modify_runner_on_compile_failure() {
        let mut runner = DslRunner::new();
        runner
            .add(&build_dsl(WhenExpr::InClass {
                class: "CARBAPENEM".to_string(),
                line: 1,
            }))
            .unwrap();
        assert_eq!(runner.predicate_count(), 1);

        let err = runner
            .add(&build_dsl(WhenExpr::InClass {
                class: "BOGUS".to_string(),
                line: 2,
            }))
            .unwrap_err();
        assert!(err.msg_zh().contains("未知药物分类"));
        // runner 状态保持：仍只有 1 条成功添加的谓词
        assert_eq!(runner.predicate_count(), 1);
    }

    #[test]
    fn from_rules_succeeds_when_all_compile() {
        let rules = vec![
            build_dsl(WhenExpr::InClass {
                class: "CARBAPENEM".to_string(),
                line: 1,
            }),
            build_dsl(WhenExpr::InClass {
                class: "GLYCOPEPTIDE".to_string(),
                line: 1,
            }),
        ];
        let runner = DslRunner::from_rules(rules).unwrap();
        assert_eq!(runner.predicate_count(), 2);
    }

    #[test]
    fn descriptions_is_stable_for_known_rule() {
        let rules = vec![
            build_dsl(WhenExpr::And {
                left: Box::new(WhenExpr::InClass {
                    class: "CARBAPENEM".to_string(),
                    line: 1,
                }),
                right: Box::new(WhenExpr::DoctorLevelGte {
                    level: "associate_chief".to_string(),
                    line: 2,
                }),
                line: 1,
            }),
            build_dsl(WhenExpr::InClass {
                class: "GLYCOPEPTIDE".to_string(),
                line: 3,
            }),
        ];
        let runner = DslRunner::from_rules(rules).unwrap();
        let descs = runner.descriptions();
        assert_eq!(descs.len(), 2);
        assert!(descs[0].contains("carbapenem"));
        assert!(descs[0].contains("associate_chief"));
        assert!(descs[1].contains("glycopeptide"));
    }
}