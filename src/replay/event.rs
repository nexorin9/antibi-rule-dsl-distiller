//! 回放事件 IR（ReplayEvent）
//!
//! T17 定义。回放事件是反迁移核 + DSL 编译核 + 回放 benchmark 的
//! 「原子输入」；原 SQL / if-else 执行器（T18）与 DSL runner（T19）
//! 都按 `ReplayEvent` 形态逐条求值。
//!
//! **重要边界**：
//! - 事件纯合成，**禁止**写入任何真实患者信息（PHI）。
//! - `time_window_days` 为 `Option<u32>`：常规事件落入 1..=365；differ
//!   边界事件可能故意填 0（命中时间窗外）或不填（无时间窗约束）。
//! - `EventKind` 由 T17 生成器按 60% / 30% / 10% 分布写入；T19 分类器
//!   比对 OriginalVerdict / DslVerdict 与本字段的差异，得到
//!   `Classification ∈ {Agree, Differ, Unmapped}`。

use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

use crate::domain::{DoctorLevel, DrugClass, MicroStatus};

/// 回放事件（单条抗菌药处方场景）。
///
/// 字段语义：
/// - `event_id`：稳定唯一 ID（如 `evt-000001`），确定性由生成器负责；
/// - `drug_class`：抗菌药分类；T17 按 CARBAPENEM 25% / GLYCOPEPTIDE 20%
///   / CEPHALOSPORIN_3RD 30% / 其它 25% 加权采样；
/// - `doctor_level`：处方医师职级（Resident / Attending /
///   AssociateChief / Chief）；
/// - `microbiology`：微生物送检状态；`None` 表示「无相关前置条件」，
///   用于 differ 边界事件；
/// - `time_window_days`：时间窗天数（天）；`None` 表示无时间窗约束，
///   `Some(0)` 是 differ 边界（命中时间窗外）；
/// - `ts`：事件时间戳（UTC 偏移无关），便于回放排序；
/// - `kind`：本事件的预期分类（Hit / Miss / Differ），由 T17 生成器
///   按 60% / 30% / 10% 比例写入；T19 分类器用它评估 OriginalVerdict
///   与 DslVerdict 是否与预期一致。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayEvent {
    pub event_id: String,
    pub drug_class: DrugClass,
    pub doctor_level: DoctorLevel,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub microbiology: Option<MicroStatus>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub time_window_days: Option<u32>,
    pub ts: NaiveDateTime,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub kind: Option<EventKind>,
}

/// 事件预期分类（T17 生成器写入；T19 分类器作 ground truth）。
///
/// - `Hit`：典型触发场景（碳青霉烯类 + 副主任以下 + 无微生物送检）；
/// - `Miss`：常规不触发场景（其它组合）；
/// - `Differ`：边界场景（time_window_days = 0 或 microbiology = None），
///   期望原实现 / DSL runner 至少一方判 Hit 或 Miss、另一方不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Hit,
    Miss,
    Differ,
}

impl EventKind {
    pub fn as_snake(&self) -> &'static str {
        match self {
            EventKind::Hit => "hit",
            EventKind::Miss => "miss",
            EventKind::Differ => "differ",
        }
    }
}

impl std::fmt::Display for EventKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_snake())
    }
}

impl ReplayEvent {
    /// 构造一条最小事件（drug_class + doctor_level 必填；其它字段由调用方补足）。
    pub fn new(
        event_id: impl Into<String>,
        drug_class: DrugClass,
        doctor_level: DoctorLevel,
        ts: NaiveDateTime,
    ) -> Self {
        Self {
            event_id: event_id.into(),
            drug_class,
            doctor_level,
            microbiology: None,
            time_window_days: None,
            ts,
            kind: None,
        }
    }

    /// 微生物送检字段（链式）。
    pub fn with_microbiology(mut self, m: MicroStatus) -> Self {
        self.microbiology = Some(m);
        self
    }

    /// 时间窗字段（链式）。
    pub fn with_time_window(mut self, days: u32) -> Self {
        self.time_window_days = Some(days);
        self
    }

    /// 预期分类字段（链式）。
    pub fn with_kind(mut self, k: EventKind) -> Self {
        self.kind = Some(k);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn ts() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 7, 16)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    }

    #[test]
    fn event_kind_display_matches_snake() {
        assert_eq!(format!("{}", EventKind::Hit), "hit");
        assert_eq!(format!("{}", EventKind::Miss), "miss");
        assert_eq!(format!("{}", EventKind::Differ), "differ");
    }

    #[test]
    fn builder_chain_populates_fields() {
        let e = ReplayEvent::new("evt-1", DrugClass::Carbapenem, DoctorLevel::Attending, ts())
            .with_microbiology(MicroStatus::PreSubmit)
            .with_time_window(3)
            .with_kind(EventKind::Hit);
        assert_eq!(e.event_id, "evt-1");
        assert_eq!(e.microbiology, Some(MicroStatus::PreSubmit));
        assert_eq!(e.time_window_days, Some(3));
        assert_eq!(e.kind, Some(EventKind::Hit));
    }

    #[test]
    fn serde_skips_none_optional_fields() {
        let e = ReplayEvent::new("evt-2", DrugClass::Carbapenem, DoctorLevel::Attending, ts());
        let j = serde_json::to_string(&e).unwrap();
        // None 字段不出现
        assert!(!j.contains("microbiology"));
        assert!(!j.contains("time_window_days"));
        assert!(!j.contains("kind"));
    }

    #[test]
    fn serde_round_trip_preserves_fields() {
        let e = ReplayEvent::new(
            "evt-3",
            DrugClass::Cephalosporin3rd,
            DoctorLevel::Resident,
            ts(),
        )
        .with_microbiology(MicroStatus::NoPreSubmit)
        .with_time_window(7)
        .with_kind(EventKind::Differ);
        let j = serde_json::to_string(&e).unwrap();
        let back: ReplayEvent = serde_json::from_str(&j).unwrap();
        assert_eq!(e, back);
    }
}