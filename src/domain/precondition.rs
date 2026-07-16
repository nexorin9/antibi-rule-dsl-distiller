//! 前置条件枚举（PreconditionKind）
//!
//! 抗菌药物处方常见前置条件：微生物送检、肾功能调整、联合用药禁忌、TDM 等。
//! 反迁移核在 Excel `precondition` 列或 SQL `pre_submitted = TRUE` 处识别，
//! DSL 编译核在 evidence 段校验前置条件是否被正确引用。

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// 抗菌药物处方常见前置条件（≥6 种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreconditionKind {
    /// 微生物送检前置（special 级抗菌药物必查）
    MicroPreSubmit,
    /// 肾功能调整（基于 eGFR / CrCl 调整剂量）
    RenalAdjust,
    /// 联合用药禁忌（与某类药物 / 食物不可合用）
    CombinationBanned,
    /// TDM（治疗药物浓度监测）
    TdmRequired,
    /// 过敏史校验
    AllergyCheck,
    /// 特殊使用级审批（须主任 / 院感 / 医技备案）
    SpecialApproval,
    /// 医保支付限制前置
    PayerLimit,
}

impl PreconditionKind {
    pub const ALL: &'static [PreconditionKind] = &[
        PreconditionKind::MicroPreSubmit,
        PreconditionKind::RenalAdjust,
        PreconditionKind::CombinationBanned,
        PreconditionKind::TdmRequired,
        PreconditionKind::AllergyCheck,
        PreconditionKind::SpecialApproval,
        PreconditionKind::PayerLimit,
    ];

    pub fn as_snake(&self) -> &'static str {
        match self {
            PreconditionKind::MicroPreSubmit => "micro_pre_submit",
            PreconditionKind::RenalAdjust => "renal_adjust",
            PreconditionKind::CombinationBanned => "combination_banned",
            PreconditionKind::TdmRequired => "tdm_required",
            PreconditionKind::AllergyCheck => "allergy_check",
            PreconditionKind::SpecialApproval => "special_approval",
            PreconditionKind::PayerLimit => "payer_limit",
        }
    }
}

impl fmt::Display for PreconditionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_snake())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownPrecondition(pub String);

impl fmt::Display for UnknownPrecondition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "未知前置条件：{}", self.0)
    }
}

impl std::error::Error for UnknownPrecondition {}

impl FromStr for PreconditionKind {
    type Err = UnknownPrecondition;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let key = s.trim().to_ascii_uppercase().replace(['-', ' '], "_");
        for kind in Self::ALL {
            if kind.as_snake().to_ascii_uppercase() == key {
                return Ok(*kind);
            }
        }
        for (k, alias) in FROM_STR_ALIASES {
            if alias.eq_ignore_ascii_case(&key) || alias.eq_ignore_ascii_case(s.trim()) {
                return Ok(*k);
            }
        }
        Err(UnknownPrecondition(s.to_string()))
    }
}

/// 别名表（每成员 ≥3 个 / 中文别名 / 缩写字面量 / 拼音缩写）。
pub const FROM_STR_ALIASES: &[(PreconditionKind, &str)] = &[
    // ===== MicroPreSubmit =====
    (PreconditionKind::MicroPreSubmit, "MICRO_PRE_SUBMIT"),
    (PreconditionKind::MicroPreSubmit, "微生物送检前置"),
    (PreconditionKind::MicroPreSubmit, "微生物送检"),
    (PreconditionKind::MicroPreSubmit, "MICRO_SUBMITTED"),
    // ===== RenalAdjust =====
    (PreconditionKind::RenalAdjust, "RENAL_ADJUST"),
    (PreconditionKind::RenalAdjust, "肾功能调整"),
    (PreconditionKind::RenalAdjust, "肾功调整"),
    (PreconditionKind::RenalAdjust, "EGFR_ADJUST"),
    // ===== CombinationBanned =====
    (PreconditionKind::CombinationBanned, "COMBINATION_BANNED"),
    (PreconditionKind::CombinationBanned, "联合用药禁忌"),
    (PreconditionKind::CombinationBanned, "配伍禁忌"),
    (PreconditionKind::CombinationBanned, "DRUG_INTERACTION_BLOCK"),
    // ===== TdmRequired =====
    (PreconditionKind::TdmRequired, "TDM_REQUIRED"),
    (PreconditionKind::TdmRequired, "血药浓度监测"),
    (PreconditionKind::TdmRequired, "TDM监测"),
    (PreconditionKind::TdmRequired, "THERAPEUTIC_DRUG_MONITORING"),
    // ===== AllergyCheck =====
    (PreconditionKind::AllergyCheck, "ALLERGY_CHECK"),
    (PreconditionKind::AllergyCheck, "过敏史校验"),
    (PreconditionKind::AllergyCheck, "过敏史"),
    (PreconditionKind::AllergyCheck, "ALLERGY_VERIFY"),
    // ===== SpecialApproval =====
    (PreconditionKind::SpecialApproval, "SPECIAL_APPROVAL"),
    (PreconditionKind::SpecialApproval, "特殊使用级审批"),
    (PreconditionKind::SpecialApproval, "特殊级审批"),
    (PreconditionKind::SpecialApproval, "SPECIAL_LEVEL_APPROVAL"),
    // ===== PayerLimit =====
    (PreconditionKind::PayerLimit, "PAYER_LIMIT"),
    (PreconditionKind::PayerLimit, "医保支付限制"),
    (PreconditionKind::PayerLimit, "医保限制"),
    (PreconditionKind::PayerLimit, "PAYER_PAYMENT_LIMIT"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_matches_snake() {
        for kind in PreconditionKind::ALL {
            assert_eq!(format!("{}", kind), kind.as_snake());
        }
    }

    #[test]
    fn every_kind_has_at_least_three_aliases() {
        for kind in PreconditionKind::ALL {
            let count = FROM_STR_ALIASES
                .iter()
                .filter(|(c, _)| c == kind)
                .count();
            assert!(
                count >= 3,
                "PreconditionKind::{:?} 别名不足 3 个（当前 {}）",
                kind,
                count
            );
        }
    }

    #[test]
    fn parse_alias_resolves_canonical() {
        let cases = [
            ("微生物送检前置", PreconditionKind::MicroPreSubmit),
            ("微生物送检", PreconditionKind::MicroPreSubmit),
            ("MICRO_PRE_SUBMIT", PreconditionKind::MicroPreSubmit),
            ("肾功能调整", PreconditionKind::RenalAdjust),
            ("肾功调整", PreconditionKind::RenalAdjust),
            ("联合用药禁忌", PreconditionKind::CombinationBanned),
            ("配伍禁忌", PreconditionKind::CombinationBanned),
            ("血药浓度监测", PreconditionKind::TdmRequired),
            ("过敏史校验", PreconditionKind::AllergyCheck),
            ("特殊使用级审批", PreconditionKind::SpecialApproval),
            ("医保支付限制", PreconditionKind::PayerLimit),
        ];
        for (input, expected) in cases {
            let parsed: PreconditionKind = input.parse().expect(input);
            assert_eq!(parsed, expected, "alias {} should resolve to {:?}", input, expected);
        }
    }

    #[test]
    fn parse_unknown_returns_err() {
        let err = "no-such-pre".parse::<PreconditionKind>().unwrap_err();
        assert_eq!(err.0, "no-such-pre");
        assert!(format!("{}", err).contains("未知前置条件"));
    }
}
