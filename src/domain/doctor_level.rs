//! 医师职级枚举（DoctorLevel）
//!
//! 反迁移核 `predicate_id.rs` 在识别 `'副主任医师' / '主任医师'` 等字符串字面量时，
//! 须经此枚举归一为同一内部值；DSL 编译核 `check_type.rs` 须把 DoctorLevel
//! 作为白名单校验项，禁止未注册字符串进入 DSL。
//!
//! **serde rename_all = "snake_case"**：与 JSON 互通稳定，便于
//! `manifest.json` / `evidence_matrix.json` 等下游 JSON 结构使用
//! `associate_chief` / `chief` 等易读键名。

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// 处方 / 审批医师职级（4 档，自下而上）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorLevel {
    /// 住院医师（含规培）
    Resident,
    /// 主治医师
    Attending,
    /// 副主任医师
    AssociateChief,
    /// 主任医师
    Chief,
}

impl DoctorLevel {
    pub const ALL: &'static [DoctorLevel] = &[
        DoctorLevel::Resident,
        DoctorLevel::Attending,
        DoctorLevel::AssociateChief,
        DoctorLevel::Chief,
    ];

    pub fn as_snake(&self) -> &'static str {
        match self {
            DoctorLevel::Resident => "resident",
            DoctorLevel::Attending => "attending",
            DoctorLevel::AssociateChief => "associate_chief",
            DoctorLevel::Chief => "chief",
        }
    }

    /// 权重：住院=1 / 主治=2 / 副主任=3 / 主任=4；
    /// 用于 `level >= 副主任` 这类阈值比对。
    pub fn rank(&self) -> u8 {
        match self {
            DoctorLevel::Resident => 1,
            DoctorLevel::Attending => 2,
            DoctorLevel::AssociateChief => 3,
            DoctorLevel::Chief => 4,
        }
    }

    /// 比较两个职级：`>=` 比较的语义。
    pub fn ge(&self, other: DoctorLevel) -> bool {
        self.rank() >= other.rank()
    }
}

impl fmt::Display for DoctorLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_snake())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownDoctorLevel(pub String);

impl fmt::Display for UnknownDoctorLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "未知医师职级：{}", self.0)
    }
}

impl std::error::Error for UnknownDoctorLevel {}

impl FromStr for DoctorLevel {
    type Err = UnknownDoctorLevel;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let key = s.trim().to_ascii_uppercase().replace(['-', ' '], "_");
        // 1) 直接命中蛇形名（attending / chief 等）
        for lvl in Self::ALL {
            if lvl.as_snake().to_ascii_uppercase() == key {
                return Ok(*lvl);
            }
        }
        // 2) 命中别名表
        for (lvl, alias) in FROM_STR_ALIASES {
            if alias.eq_ignore_ascii_case(&key) || alias.eq_ignore_ascii_case(s.trim()) {
                return Ok(*lvl);
            }
        }
        Err(UnknownDoctorLevel(s.to_string()))
    }
}

/// 别名表：覆盖中文职称 + 英文职称 + 常用缩写（每成员 ≥3 个）。
pub const FROM_STR_ALIASES: &[(DoctorLevel, &str)] = &[
    // ===== Resident =====
    (DoctorLevel::Resident, "RESIDENT"),
    (DoctorLevel::Resident, "住院医师"),
    (DoctorLevel::Resident, "住培医师"),
    (DoctorLevel::Resident, "RESIDENT_PHYSICIAN"),
    // ===== Attending =====
    (DoctorLevel::Attending, "ATTENDING"),
    (DoctorLevel::Attending, "主治医师"),
    (DoctorLevel::Attending, "ATTPHYSICIAN"),
    (DoctorLevel::Attending, "ATTENDING_PHYSICIAN"),
    // ===== Associate Chief =====
    (DoctorLevel::AssociateChief, "ASSOCIATE_CHIEF"),
    (DoctorLevel::AssociateChief, "副主任医师"),
    (DoctorLevel::AssociateChief, "副主任"),
    (DoctorLevel::AssociateChief, "ASSOCIATE_CHIEF_PHYSICIAN"),
    // ===== Chief =====
    (DoctorLevel::Chief, "CHIEF"),
    (DoctorLevel::Chief, "主任医师"),
    (DoctorLevel::Chief, "主任"),
    (DoctorLevel::Chief, "CHIEF_PHYSICIAN"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_matches_snake() {
        for lvl in DoctorLevel::ALL {
            assert_eq!(format!("{}", lvl), lvl.as_snake());
        }
    }

    #[test]
    fn every_level_has_at_least_three_aliases() {
        for lvl in DoctorLevel::ALL {
            let count = FROM_STR_ALIASES
                .iter()
                .filter(|(c, _)| c == lvl)
                .count();
            assert!(
                count >= 3,
                "DoctorLevel::{:?} 别名不足 3 个（当前 {}）",
                lvl,
                count
            );
        }
    }

    #[test]
    fn parse_snake_works() {
        let cases = [
            ("resident", DoctorLevel::Resident),
            ("attending", DoctorLevel::Attending),
            ("associate_chief", DoctorLevel::AssociateChief),
            ("chief", DoctorLevel::Chief),
        ];
        for (input, expected) in cases {
            let parsed: DoctorLevel = input.parse().expect(input);
            assert_eq!(parsed, expected);
        }
    }

    #[test]
    fn parse_alias_resolves_canonical() {
        let cases = [
            ("住院医师", DoctorLevel::Resident),
            ("Resident", DoctorLevel::Resident),
            ("主治医师", DoctorLevel::Attending),
            ("副主任医师", DoctorLevel::AssociateChief),
            ("Attending", DoctorLevel::Attending),
            ("ASSOCIATE_CHIEF", DoctorLevel::AssociateChief),
            ("主任医师", DoctorLevel::Chief),
            ("副主任", DoctorLevel::AssociateChief),
            ("CHIEF", DoctorLevel::Chief),
        ];
        for (input, expected) in cases {
            let parsed: DoctorLevel = input.parse().expect(input);
            assert_eq!(parsed, expected, "alias {} should resolve to {:?}", input, expected);
        }
    }

    #[test]
    fn parse_unknown_returns_err() {
        let err = "no-such-level".parse::<DoctorLevel>().unwrap_err();
        assert_eq!(err.0, "no-such-level");
        assert!(format!("{}", err).contains("未知医师职级"));
    }

    #[test]
    fn rank_orders_correctly() {
        assert!(DoctorLevel::Resident.rank() < DoctorLevel::Attending.rank());
        assert!(DoctorLevel::Attending.rank() < DoctorLevel::AssociateChief.rank());
        assert!(DoctorLevel::AssociateChief.rank() < DoctorLevel::Chief.rank());
        assert!(DoctorLevel::Chief.ge(DoctorLevel::AssociateChief));
        assert!(!DoctorLevel::Resident.ge(DoctorLevel::Attending));
    }
}
