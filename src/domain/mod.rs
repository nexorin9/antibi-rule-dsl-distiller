//! 临床域白名单：drug_class / doctor_level / precondition / time_window / evidence。
//!
//! 反迁移核（M-1）的 `predicate_id.rs` 在 SQL / Config / Excel 三路事实流上
//! 把字面量归一为这些枚举值；DSL 编译核（M-2）的 `check_type.rs` /
//! `check_time.rs` / `check_evidence.rs` 复用同一枚举做白名单校验。
//!
//! **统一约定**（跨子模块保持一致）：
//! - `serde(rename_all = "snake_case")`：JSON key 与 enum variant 一一对应；
//! - `FromStr` 接受 snake_case + 中文 + 拉丁别名（≥3 个 / 成员）；
//! - `Display` 与 `as_snake()` 一致；
//! - `Ord` 顺序：按临床权重稳定排序（hash 稳定）；
//! - 错误信息中文（含「未知 + 中文类型」），便于临床药师阅读。

pub mod drug_class;
pub mod doctor_level;
pub mod precondition;
pub mod time_window;
pub mod evidence;
pub mod predicate;
pub mod rule_skeleton;
pub mod unmapped;

// 常用 re-export：外层模块可用 `use domain::*` 一行拿到。
pub use drug_class::{DrugClass, UnknownDrugClass};
pub use doctor_level::{DoctorLevel, UnknownDoctorLevel};
pub use precondition::{PreconditionKind, UnknownPrecondition};
pub use time_window::{TimeWindow, InvalidTimeWindow};
pub use evidence::{EvidenceField, UnknownEvidenceField};
pub use predicate::{DoseUnit, DoseValue, MicroStatus, PredicateKind, Route, RulePredicateIR};
pub use rule_skeleton::{RuleSkeleton, SkeletonGrouping};
pub use unmapped::{UnmappedNote, UnmappedReason};

// FROM_STR_ALIASES 也需 re-export，否则 `use domain::*` 无法拿到对外可见常量。
pub use drug_class::FROM_STR_ALIASES as DRUG_CLASS_ALIASES;
pub use doctor_level::FROM_STR_ALIASES as DOCTOR_LEVEL_ALIASES;
pub use precondition::FROM_STR_ALIASES as PRECONDITION_ALIASES;
pub use evidence::FROM_STR_ALIASES as EVIDENCE_FIELD_ALIASES;
