//! 谓词中间表示（`RulePredicateIR`）
//!
//! 反迁移核（M-1）第六段。从 `UnifiedFact` 序列中抽取 4 类临床谓词：
//! drug_class / drug / dose / route，构造 `RulePredicateIR` 并附
//! `SourceAnchor`，作为 T09 骨架聚合与 T15 DSL 校验的上游 IR。
//!
//! 谓词语义边界：
//! - `DrugClass`：归一到 `domain::drug_class::DrugClass` 枚举；不命中
//!   则保留 `None`，由 T10 路径转 `UnmappedReason::AMBIGUOUS_PREDICATE`。
//! - `Drug`：通用名（INN）字符串。来源 `fixtures/drug_inn.csv`，
//!   增补见 `csv_path = ../fixtures/drug_inn.csv`；命中后作为字符串留存
//!   供后续 DSL evidence 字段引用。
//! - `Dose`：剂量（数值 + 单位）。单位按 `DoseUnit` 枚举吸收（mg / g /
//!   ug / IU / mL），不可识别的单位进入 unmapped。
//! - `Route`：给药路径（Iv / Im / Po / Ih / Inh / Sc）；命中即归一。
//!
//! 所有 `RulePredicateIR` 的 `evidence` 字段都非空、行号 ≥1、file_path
//! 非空。T13 谓词覆盖率测试断言：7 类谓词族（含 T08 的 doctor_level /
//! microbiology / time_window）至少命中 5 类才算该骨架识别成功。
//!
//! **不**实现「5 类全部命中」裁决；该裁决由 T11 emit_skeletons 配合
//! T10 unmapped 收敛统一输出。

use serde::{Deserialize, Serialize};

use super::doctor_level::DoctorLevel;
use super::drug_class::DrugClass;
use super::time_window::TimeWindow;
use crate::ingest::SourceAnchor;

/// 微生物送检状态（Microbiology）
///
/// 反迁移核在 SQL `micro_result_within_3d` / `micro_submitted=TRUE` 等位置
/// 识别，命中产出 PreSubmit / NoPreSubmit 标记；DSL 编译核 `check_type.rs`
/// 把它作为枚举白名单项校验，禁止未注册字符串进入 DSL。
///
/// **serde rename_all = "snake_case"**：与 JSON 互通稳定，
/// `manifest.json` 等下游 JSON 结构使用 `pre_submit` / `no_pre_submit`
/// 等易读键名。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicroStatus {
    /// 已送检（微生物送检前置已满足）
    PreSubmit,
    /// 未送检（微生物送检前置不满足）
    NoPreSubmit,
}

impl MicroStatus {
    pub const ALL: &'static [MicroStatus] = &[MicroStatus::PreSubmit, MicroStatus::NoPreSubmit];

    pub fn as_snake(&self) -> &'static str {
        match self {
            MicroStatus::PreSubmit => "pre_submit",
            MicroStatus::NoPreSubmit => "no_pre_submit",
        }
    }
}

impl std::fmt::Display for MicroStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_snake())
    }
}

/// 给药路径（route）。覆盖常见抗菌药物 IV / IM / PO / IH / INH / SC。
///
/// 顺序按临床权重稳定排序，便于 hash 稳定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// 静脉注射（intravenous）
    Iv,
    /// 肌肉注射（intramuscular）
    Im,
    /// 口服（per os）
    Po,
    /// 吸入（inhalation）
    Ih,
    /// 皮下注射（subcutaneous）
    Sc,
    /// 局部 / 表面（topical）
    Topical,
    /// 鞘内（intrathecal；非常规路径，临床少用）
    Intrathecal,
}

impl Route {
    pub const ALL: &'static [Route] = &[
        Route::Iv,
        Route::Im,
        Route::Po,
        Route::Ih,
        Route::Sc,
        Route::Topical,
        Route::Intrathecal,
    ];

    pub fn as_snake(&self) -> &'static str {
        match self {
            Route::Iv => "iv",
            Route::Im => "im",
            Route::Po => "po",
            Route::Ih => "ih",
            Route::Sc => "sc",
            Route::Topical => "topical",
            Route::Intrathecal => "intrathecal",
        }
    }

    /// 由字符串字面量识别（大小写不敏感；常见缩写 + 中文）。
    pub fn from_literal(s: &str) -> Option<Self> {
        let normalized = s.trim().to_ascii_uppercase().replace(['-', ' ', '.'], "");
        match normalized.as_str() {
            "IV" | "INTRAVENOUS" | "静脉" | "静脉注射" | "静滴" => Some(Route::Iv),
            "IM" | "INTRAMUSCULAR" | "肌肉" | "肌注" => Some(Route::Im),
            "PO" | "PERORAL" | "ORAL" | "口服" | "口服用药" => Some(Route::Po),
            "IH" | "INHALATION" | "吸入" | "雾化" => Some(Route::Ih),
            "INH" => Some(Route::Ih),
            "SC" | "SQ" | "SUBCUTANEOUS" | "皮下" => Some(Route::Sc),
            "TOPICAL" | "局部" | "外用" => Some(Route::Topical),
            "IT" | "INTRATHECAL" | "鞘内" => Some(Route::Intrathecal),
            _ => None,
        }
    }
}

impl std::fmt::Display for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_snake())
    }
}

/// 剂量单位。覆盖临床抗菌药常见单位。
///
/// 顺序稳定（按临床权重）：mg / g / ug / IU / mL。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoseUnit {
    Mg,
    G,
    Ug,
    Iu,
    Ml,
}

impl DoseUnit {
    pub const ALL: &'static [DoseUnit] = &[
        DoseUnit::Mg,
        DoseUnit::G,
        DoseUnit::Ug,
        DoseUnit::Iu,
        DoseUnit::Ml,
    ];

    pub fn as_snake(&self) -> &'static str {
        match self {
            DoseUnit::Mg => "mg",
            DoseUnit::G => "g",
            DoseUnit::Ug => "ug",
            DoseUnit::Iu => "iu",
            DoseUnit::Ml => "ml",
        }
    }

    /// 由字符串字面量识别（大小写不敏感）。
    pub fn from_literal(s: &str) -> Option<Self> {
        let normalized = s.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "mg" | "毫克" | "milligram" | "milligrams" => Some(DoseUnit::Mg),
            "g" | "克" | "gram" | "grams" => Some(DoseUnit::G),
            "ug" | "mcg" | "微克" | "microgram" | "micrograms" => Some(DoseUnit::Ug),
            "iu" | "i.u." | "国际单位" | "unit" | "units" => Some(DoseUnit::Iu),
            "ml" | "milliliter" | "milliliters" | "毫升" => Some(DoseUnit::Ml),
            _ => None,
        }
    }
}

impl std::fmt::Display for DoseUnit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_snake())
    }
}

/// 剂量：数值 + 单位。数值按 f64 收录浮点数与整数（≤1.0 表示 mg / ug
/// 量级，由调用方按临床语境二次归一）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DoseValue {
    /// 数值（mg / g / ug / IU / mL 数值）
    pub value: f64,
    /// 单位
    pub unit: DoseUnit,
}

impl DoseValue {
    pub fn new(value: f64, unit: DoseUnit) -> Self {
        Self { value, unit }
    }
}

/// 谓词种类。T08 续 T07 的 doctor_level / microbiology / time_window
/// 合并后总计 7 类；T07 仅覆盖 drug_class / drug / dose / route 4 类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PredicateKind {
    /// 抗菌药分类（DrugClass 枚举）
    DrugClass,
    /// 通用名 / 商品名（字符串，未归一）
    Drug,
    /// 剂量（数值 + 单位）
    Dose,
    /// 给药路径
    Route,
    /// 医师职级（T08 续；T07 不产出）
    DoctorLevel,
    /// 微生物送检（T08 续；T07 不产出）
    Microbiology,
    /// 时间窗（T08 续；T07 不产出）
    TimeWindow,
}

impl PredicateKind {
    pub fn as_snake(&self) -> &'static str {
        match self {
            PredicateKind::DrugClass => "drug_class",
            PredicateKind::Drug => "drug",
            PredicateKind::Dose => "dose",
            PredicateKind::Route => "route",
            PredicateKind::DoctorLevel => "doctor_level",
            PredicateKind::Microbiology => "microbiology",
            PredicateKind::TimeWindow => "time_window",
        }
    }
}

impl std::fmt::Display for PredicateKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_snake())
    }
}

/// 反迁移核核心 IR：从 UnifiedFact 抽取的临床谓词中间表示。
///
/// **字段语义**：每条 IR 的所有 Option 字段代表「识别阶段可能命中的
/// 字段」。`kind` 决定哪些字段应当被填充：
/// - `DrugClass` → drug_class ≠ None（命中时设置）
/// - `Drug` → drug ≠ None
/// - `Dose` → dose ≠ None
/// - `Route` → route ≠ None
/// - `DoctorLevel` → doctor_level ≠ None（T08 续；T07 不产出）
/// - `Microbiology` → microbiology ≠ None（T08 续；T07 不产出）
/// - `TimeWindow` → time_window ≠ None（T08 续；T07 不产出）
///
/// `evidence` 必填（`SourceAnchor`），含文件路径 + 行号 + 原文片段；
/// `T13` 覆盖率测试断言每条 IR 的 evidence 行号 ≥1、file_path 非空。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RulePredicateIR {
    /// 谓词种类
    pub kind: PredicateKind,
    /// 抗菌药分类（DrugClass 命中时填，否则 None）
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub drug_class: Option<DrugClass>,
    /// 通用名 / 商品名（Drug 命中时填，否则 None）
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub drug: Option<String>,
    /// 剂量（Dose 命中时填，否则 None）
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub dose: Option<DoseValue>,
    /// 给药路径（Route 命中时填，否则 None）
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub route: Option<Route>,
    /// 医师职级（T08 命中时填，否则 None）
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub doctor_level: Option<DoctorLevel>,
    /// 微生物送检状态（T08 命中时填，否则 None）
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub microbiology: Option<MicroStatus>,
    /// 时间窗（T08 命中时填，否则 None）
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub time_window: Option<TimeWindow>,
    /// 来源锚点：文件路径 + 行号 + 原文片段；T13 断言行号 ≥1、file_path 非空
    pub evidence: SourceAnchor,
}

impl RulePredicateIR {
    /// DrugClass 命中时构造谓词。
    pub fn drug_class(class: DrugClass, evidence: SourceAnchor) -> Self {
        Self {
            kind: PredicateKind::DrugClass,
            drug_class: Some(class),
            drug: None,
            dose: None,
            route: None,
            doctor_level: None,
            microbiology: None,
            time_window: None,
            evidence,
        }
    }

    /// Drug 通用名命中时构造。
    pub fn drug(name: impl Into<String>, evidence: SourceAnchor) -> Self {
        Self {
            kind: PredicateKind::Drug,
            drug_class: None,
            drug: Some(name.into()),
            dose: None,
            route: None,
            doctor_level: None,
            microbiology: None,
            time_window: None,
            evidence,
        }
    }

    /// Dose 命中时构造。
    pub fn dose(value: DoseValue, evidence: SourceAnchor) -> Self {
        Self {
            kind: PredicateKind::Dose,
            drug_class: None,
            drug: None,
            dose: Some(value),
            route: None,
            doctor_level: None,
            microbiology: None,
            time_window: None,
            evidence,
        }
    }

    /// Route 命中时构造。
    pub fn route(route: Route, evidence: SourceAnchor) -> Self {
        Self {
            kind: PredicateKind::Route,
            drug_class: None,
            drug: None,
            dose: None,
            route: Some(route),
            doctor_level: None,
            microbiology: None,
            time_window: None,
            evidence,
        }
    }

    /// DoctorLevel 命中时构造（T08）。
    pub fn doctor_level(level: DoctorLevel, evidence: SourceAnchor) -> Self {
        Self {
            kind: PredicateKind::DoctorLevel,
            drug_class: None,
            drug: None,
            dose: None,
            route: None,
            doctor_level: Some(level),
            microbiology: None,
            time_window: None,
            evidence,
        }
    }

    /// Microbiology 命中时构造（T08）。
    pub fn microbiology(status: MicroStatus, evidence: SourceAnchor) -> Self {
        Self {
            kind: PredicateKind::Microbiology,
            drug_class: None,
            drug: None,
            dose: None,
            route: None,
            doctor_level: None,
            microbiology: Some(status),
            time_window: None,
            evidence,
        }
    }

    /// TimeWindow 命中时构造（T08）。
    pub fn time_window(window: TimeWindow, evidence: SourceAnchor) -> Self {
        Self {
            kind: PredicateKind::TimeWindow,
            drug_class: None,
            drug: None,
            dose: None,
            route: None,
            doctor_level: None,
            microbiology: None,
            time_window: Some(window),
            evidence,
        }
    }

    /// IR 类型守卫：evidence 行号 ≥1、file_path 非空。
    pub fn has_valid_anchor(&self) -> bool {
        self.evidence.line >= 1 && !self.evidence.file_path.as_os_str().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn anchor(line: u32) -> SourceAnchor {
        SourceAnchor {
            source_kind: crate::ingest::SourceKind::Sql,
            file_path: PathBuf::from("test.sql"),
            line,
            col: 1,
            sheet: None,
            raw_text: "x".to_owned(),
        }
    }

    #[test]
    fn predicate_kind_display_matches_snake() {
        for k in [
            PredicateKind::DrugClass,
            PredicateKind::Drug,
            PredicateKind::Dose,
            PredicateKind::Route,
            PredicateKind::DoctorLevel,
            PredicateKind::Microbiology,
            PredicateKind::TimeWindow,
        ] {
            assert_eq!(format!("{}", k), k.as_snake());
        }
    }

    #[test]
    fn route_from_literal_handles_zh_and_en() {
        assert_eq!(Route::from_literal("IV"), Some(Route::Iv));
        assert_eq!(Route::from_literal("静脉"), Some(Route::Iv));
        assert_eq!(Route::from_literal("静滴"), Some(Route::Iv));
        assert_eq!(Route::from_literal("PO"), Some(Route::Po));
        assert_eq!(Route::from_literal("口服"), Some(Route::Po));
        assert_eq!(Route::from_literal("Inhalation"), Some(Route::Ih));
        assert_eq!(Route::from_literal("雾化"), Some(Route::Ih));
        assert_eq!(Route::from_literal("SC"), Some(Route::Sc));
        assert_eq!(Route::from_literal("局部"), Some(Route::Topical));
        assert_eq!(Route::from_literal("UNKNOWN"), None);
    }

    #[test]
    fn dose_unit_from_literal_handles_variants() {
        assert_eq!(DoseUnit::from_literal("mg"), Some(DoseUnit::Mg));
        assert_eq!(DoseUnit::from_literal("毫克"), Some(DoseUnit::Mg));
        assert_eq!(DoseUnit::from_literal("g"), Some(DoseUnit::G));
        assert_eq!(DoseUnit::from_literal("ug"), Some(DoseUnit::Ug));
        assert_eq!(DoseUnit::from_literal("mcg"), Some(DoseUnit::Ug));
        assert_eq!(DoseUnit::from_literal("IU"), Some(DoseUnit::Iu));
        assert_eq!(DoseUnit::from_literal("国际单位"), Some(DoseUnit::Iu));
        assert_eq!(DoseUnit::from_literal("ml"), Some(DoseUnit::Ml));
        assert_eq!(DoseUnit::from_literal("毫升"), Some(DoseUnit::Ml));
        assert_eq!(DoseUnit::from_literal(""), None);
    }

    #[test]
    fn ir_constructors_set_only_relevant_field() {
        let a = anchor(3);
        let p1 = RulePredicateIR::drug_class(DrugClass::Carbapenem, a.clone());
        assert_eq!(p1.kind, PredicateKind::DrugClass);
        assert_eq!(p1.drug_class, Some(DrugClass::Carbapenem));
        assert_eq!(p1.drug, None);
        assert_eq!(p1.dose, None);
        assert_eq!(p1.route, None);
        assert_eq!(p1.doctor_level, None);
        assert_eq!(p1.microbiology, None);
        assert_eq!(p1.time_window, None);

        let p2 = RulePredicateIR::dose(DoseValue::new(500.0, DoseUnit::Mg), a.clone());
        assert_eq!(p2.kind, PredicateKind::Dose);
        assert_eq!(p2.dose, Some(DoseValue::new(500.0, DoseUnit::Mg)));
        assert_eq!(p2.doctor_level, None);
        assert_eq!(p2.microbiology, None);
        assert_eq!(p2.time_window, None);

        let p3 = RulePredicateIR::route(Route::Iv, a.clone());
        assert_eq!(p3.kind, PredicateKind::Route);
        assert_eq!(p3.route, Some(Route::Iv));
        assert_eq!(p3.doctor_level, None);
        assert_eq!(p3.microbiology, None);
        assert_eq!(p3.time_window, None);

        let p4 = RulePredicateIR::drug("万古霉素", a.clone());
        assert_eq!(p4.kind, PredicateKind::Drug);
        assert_eq!(p4.drug.as_deref(), Some("万古霉素"));
        assert_eq!(p4.doctor_level, None);
        assert_eq!(p4.microbiology, None);
        assert_eq!(p4.time_window, None);

        // T08 续：doctor_level / microbiology / time_window 构造函数
        let p5 = RulePredicateIR::doctor_level(DoctorLevel::AssociateChief, a.clone());
        assert_eq!(p5.kind, PredicateKind::DoctorLevel);
        assert_eq!(p5.doctor_level, Some(DoctorLevel::AssociateChief));
        assert_eq!(p5.microbiology, None);
        assert_eq!(p5.time_window, None);

        let p6 = RulePredicateIR::microbiology(MicroStatus::PreSubmit, a.clone());
        assert_eq!(p6.kind, PredicateKind::Microbiology);
        assert_eq!(p6.microbiology, Some(MicroStatus::PreSubmit));
        assert_eq!(p6.doctor_level, None);
        assert_eq!(p6.time_window, None);

        let p7 = RulePredicateIR::time_window(TimeWindow::new(3), a.clone());
        assert_eq!(p7.kind, PredicateKind::TimeWindow);
        assert_eq!(p7.time_window, Some(TimeWindow::new(3)));
        assert_eq!(p7.doctor_level, None);
        assert_eq!(p7.microbiology, None);
    }

    #[test]
    fn has_valid_anchor_passes_and_fails() {
        let ok = RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor(1));
        assert!(ok.has_valid_anchor());

        let mut bad_line = anchor(0);
        bad_line.line = 0;
        let bad = RulePredicateIR::drug_class(DrugClass::Carbapenem, bad_line);
        assert!(!bad.has_valid_anchor());
    }

    #[test]
    fn serde_skips_none_fields() {
        let p = RulePredicateIR::drug_class(DrugClass::Glycylcycline, anchor(2));
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"kind\":\"drug_class\""));
        assert!(json.contains("\"drug_class\":\"glycylcycline\""));
        // None 字段在序列化时被 skip_serializing_if 省略（保持 JSON 简洁）
        assert!(!json.contains("\"drug\""));
        assert!(!json.contains("\"dose\""));
        assert!(!json.contains("\"route\""));
        assert!(!json.contains("\"doctor_level\""));
        assert!(!json.contains("\"microbiology\""));
        assert!(!json.contains("\"time_window\""));
    }

    #[test]
    fn micro_status_display_and_round_trip() {
        for st in MicroStatus::ALL {
            assert_eq!(format!("{}", st), st.as_snake());
        }
        assert_eq!(MicroStatus::PreSubmit.as_snake(), "pre_submit");
        assert_eq!(MicroStatus::NoPreSubmit.as_snake(), "no_pre_submit");
    }
}
