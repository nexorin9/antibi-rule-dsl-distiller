//! 证据引用枚举（EvidenceField）
//!
//! 一条 DSL 规则可同时引用指南版本、医保文件号、审批级别、证据等级
//! 4 维证据。反迁移核 `evidence.rs` 与 DSL 编译核 `check_evidence.rs` 共用此枚举。
//!
//! **FromStr 实现**：snake_case ↔ 中文别名，与 drug_class / doctor_level / precondition
//! 风格一致，便于临床药师 / 信息科查证时直接键入任意语言字面量。

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// DSL 规则的 4 维证据字段（共 4 种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceField {
    /// 临床指南编号（如《抗菌药物临床应用指导原则 2015》）。
    GuidelineId,
    /// 医保文件号（如「医保办函〔2023〕45 号」）。
    PayerDoc,
    /// 审批级别（special / limited / non-restricted）。
    ApprovalLevel,
    /// 证据等级（A/B/C/D 或 GRADE 推荐强度）。
    EvidenceLevel,
}

impl EvidenceField {
    pub const ALL: &'static [EvidenceField] = &[
        EvidenceField::GuidelineId,
        EvidenceField::PayerDoc,
        EvidenceField::ApprovalLevel,
        EvidenceField::EvidenceLevel,
    ];

    pub fn as_snake(&self) -> &'static str {
        match self {
            EvidenceField::GuidelineId => "guideline_id",
            EvidenceField::PayerDoc => "payer_doc",
            EvidenceField::ApprovalLevel => "approval_level",
            EvidenceField::EvidenceLevel => "evidence_level",
        }
    }
}

impl fmt::Display for EvidenceField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_snake())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownEvidenceField(pub String);

impl fmt::Display for UnknownEvidenceField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "未知证据字段：{}", self.0)
    }
}

impl std::error::Error for UnknownEvidenceField {}

impl FromStr for EvidenceField {
    type Err = UnknownEvidenceField;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let key = s.trim().to_ascii_uppercase().replace(['-', ' '], "_");
        for fld in Self::ALL {
            if fld.as_snake().to_ascii_uppercase() == key {
                return Ok(*fld);
            }
        }
        for (fld, alias) in FROM_STR_ALIASES {
            if alias.eq_ignore_ascii_case(&key) || alias.eq_ignore_ascii_case(s.trim()) {
                return Ok(*fld);
            }
        }
        Err(UnknownEvidenceField(s.to_string()))
    }
}

/// 证据字段别名表（每成员 ≥3 个 / 中文 / 英文全称 / 缩写）。
pub const FROM_STR_ALIASES: &[(EvidenceField, &str)] = &[
    // ===== GuidelineId =====
    (EvidenceField::GuidelineId, "GUIDELINE_ID"),
    (EvidenceField::GuidelineId, "临床指南"),
    (EvidenceField::GuidelineId, "指南编号"),
    (EvidenceField::GuidelineId, "GUIDELINE"),
    // ===== PayerDoc =====
    (EvidenceField::PayerDoc, "PAYER_DOC"),
    (EvidenceField::PayerDoc, "医保文件"),
    (EvidenceField::PayerDoc, "医保文件号"),
    (EvidenceField::PayerDoc, "PAYER_DOCUMENT"),
    // ===== ApprovalLevel =====
    (EvidenceField::ApprovalLevel, "APPROVAL_LEVEL"),
    (EvidenceField::ApprovalLevel, "审批级别"),
    (EvidenceField::ApprovalLevel, "审批等级"),
    (EvidenceField::ApprovalLevel, "APPROVAL"),
    // ===== EvidenceLevel =====
    (EvidenceField::EvidenceLevel, "EVIDENCE_LEVEL"),
    (EvidenceField::EvidenceLevel, "证据等级"),
    (EvidenceField::EvidenceLevel, "证据强度"),
    (EvidenceField::EvidenceLevel, "EVIDENCE_GRADE"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_matches_snake() {
        for fld in EvidenceField::ALL {
            assert_eq!(format!("{}", fld), fld.as_snake());
        }
    }

    #[test]
    fn every_field_has_at_least_three_aliases() {
        for fld in EvidenceField::ALL {
            let count = FROM_STR_ALIASES
                .iter()
                .filter(|(c, _)| c == fld)
                .count();
            assert!(
                count >= 3,
                "EvidenceField::{:?} 别名不足 3 个（当前 {}）",
                fld,
                count
            );
        }
    }

    #[test]
    fn parse_alias_resolves_canonical() {
        let cases = [
            ("临床指南", EvidenceField::GuidelineId),
            ("指南编号", EvidenceField::GuidelineId),
            ("GUIDELINE_ID", EvidenceField::GuidelineId),
            ("医保文件", EvidenceField::PayerDoc),
            ("医保文件号", EvidenceField::PayerDoc),
            ("审批级别", EvidenceField::ApprovalLevel),
            ("APPROVAL_LEVEL", EvidenceField::ApprovalLevel),
            ("证据等级", EvidenceField::EvidenceLevel),
            ("证据强度", EvidenceField::EvidenceLevel),
            ("EVIDENCE_LEVEL", EvidenceField::EvidenceLevel),
        ];
        for (input, expected) in cases {
            let parsed: EvidenceField = input.parse().expect(input);
            assert_eq!(parsed, expected, "alias {} should resolve to {:?}", input, expected);
        }
    }

    #[test]
    fn parse_unknown_returns_err() {
        let err = "no-such-field".parse::<EvidenceField>().unwrap_err();
        assert_eq!(err.0, "no-such-field");
        assert!(format!("{}", err).contains("未知证据字段"));
    }
}
