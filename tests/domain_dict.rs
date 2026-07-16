//! Domain Dictionary 集成测试
//!
//! 验证 5 个临床域枚举（DrugClass / DoctorLevel / PreconditionKind / TimeWindow /
//! EvidenceField）的「display 名字 ≥3 个汉字 / 拉丁别名」目标。
//!
//! 与单元测试（src/domain/*::tests）差异：单元测试锁定 FromStr / Display /
//! Display 内部一致性；本测试锁定「每个枚举成员的别名数量 / 跨域稳定性 /
//! 与反迁移核命名约定一致」。

use antibi_rule_dsl_distiller::domain::*;

/// **目标1**：每个 DrugClass 成员 display 名 + 中文别名 + 拉丁别称数之和 ≥3。
///   display 名本身始终存在；测试只校验别名表覆盖。
#[test]
fn drug_class_each_member_has_three_or_more_aliases() {
    use std::collections::BTreeMap;
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (cls, _alias) in DRUG_CLASS_ALIASES {
        *counts.entry(cls.as_snake()).or_insert(0) += 1;
    }
    // 对所有声明成员做断言（含未在别名表中出现的成员）
    for cls in DrugClass::ALL {
        let n = counts.get(cls.as_snake()).copied().unwrap_or(0);
        assert!(
            n >= 3,
            "DrugClass::{} 别名不足 3 个（当前 {}）",
            cls.as_snake(),
            n
        );
    }
}

#[test]
fn drug_class_aliases_contain_chinese() {
    for cls in DrugClass::ALL {
        let has_chinese = DRUG_CLASS_ALIASES
            .iter()
            .any(|(c, alias)| c == cls && alias.chars().any(|ch| ch as u32 > 0x4E00));
        assert!(
            has_chinese,
            "DrugClass::{} 缺少中文别名（至少 1 个汉字）",
            cls.as_snake()
        );
    }
}

#[test]
fn drug_class_aliases_contain_latin() {
    for cls in DrugClass::ALL {
        // 拉丁/英文别名：纯 ASCII 且非纯数字
        let has_latin = DRUG_CLASS_ALIASES
            .iter()
            .any(|(c, alias)| {
                c == cls
                    && alias.is_ascii()
                    && alias.chars().any(|ch| ch.is_ascii_alphabetic())
            });
        assert!(
            has_latin,
            "DrugClass::{} 缺少英文/拉丁别名",
            cls.as_snake()
        );
    }
}

#[test]
fn drug_class_total_member_count_at_least_12() {
    assert!(
        DrugClass::ALL.len() >= 12,
        "DrugClass 至少 12 种（当前 {} 种）",
        DrugClass::ALL.len()
    );
}

#[test]
fn drug_class_parse_chinese_round_trip() {
    // 中文 → enum → display 必须在 4 种典型类别上稳定
    let cases = [
        ("碳青霉烯类", DrugClass::Carbapenem),
        ("三代头孢", DrugClass::Cephalosporin3rd),
        ("氟喹诺酮类", DrugClass::Quinolone),
        ("糖肽类", DrugClass::Glycopeptide),
    ];
    for (zh, expected) in cases {
        let parsed: DrugClass = zh.parse().expect(zh);
        assert_eq!(parsed, expected);
        // Display 必须稳定（不依赖别名）
        let displayed = parsed.to_string();
        let re_parsed: DrugClass = displayed.parse().expect(&displayed);
        assert_eq!(re_parsed, expected);
    }
}

/// **目标2**：每个 DoctorLevel 成员别名 ≥3 个，含中文 / 英文。
#[test]
fn doctor_level_each_member_has_three_or_more_aliases() {
    for lvl in DoctorLevel::ALL {
        let n = DOCTOR_LEVEL_ALIASES
            .iter()
            .filter(|(c, _)| c == lvl)
            .count();
        assert!(
            n >= 3,
            "DoctorLevel::{} 别名不足 3 个（当前 {}）",
            lvl.as_snake(),
            n
        );
    }
}

#[test]
fn doctor_level_aliases_contain_chinese() {
    for lvl in DoctorLevel::ALL {
        let has_zh = DOCTOR_LEVEL_ALIASES
            .iter()
            .any(|(c, a)| c == lvl && a.chars().any(|ch| ch as u32 > 0x4E00));
        assert!(has_zh, "DoctorLevel::{} 缺少中文别名", lvl.as_snake());
    }
}

#[test]
fn doctor_level_aliases_contain_english() {
    for lvl in DoctorLevel::ALL {
        let has_en = DOCTOR_LEVEL_ALIASES
            .iter()
            .any(|(c, a)| c == lvl && a.is_ascii() && a.chars().any(|ch| ch.is_ascii_alphabetic()));
        assert!(has_en, "DoctorLevel::{} 缺少英文别名", lvl.as_snake());
    }
}

/// **目标3**：每个 PreconditionKind 成员别名 ≥3 个。
#[test]
fn precondition_kind_each_member_has_three_or_more_aliases() {
    for kind in PreconditionKind::ALL {
        let n = PRECONDITION_ALIASES
            .iter()
            .filter(|(c, _)| c == kind)
            .count();
        assert!(
            n >= 3,
            "PreconditionKind::{} 别名不足 3 个（当前 {}）",
            kind.as_snake(),
            n
        );
    }
}

#[test]
fn precondition_kind_total_member_count_at_least_6() {
    assert!(
        PreconditionKind::ALL.len() >= 6,
        "PreconditionKind 至少 6 种（当前 {} 种）",
        PreconditionKind::ALL.len()
    );
}

/// **目标4**：TimeWindow 1..=365 边界 + is_valid + try_new + Default 行为稳定。
#[test]
fn time_window_lower_boundary_valid() {
    let tw = TimeWindow::new(1);
    assert!(tw.is_valid());
    assert_eq!(TimeWindow::try_new(1), Some(tw));
}

#[test]
fn time_window_upper_boundary_valid() {
    let tw = TimeWindow::new(365);
    assert!(tw.is_valid());
    assert_eq!(TimeWindow::try_new(365), Some(tw));
}

#[test]
fn time_window_below_lower_invalid() {
    let tw = TimeWindow::new(0);
    assert!(!tw.is_valid());
    assert_eq!(TimeWindow::try_new(0), None);
}

#[test]
fn time_window_above_upper_invalid() {
    let tw = TimeWindow::new(366);
    assert!(!tw.is_valid());
    assert_eq!(TimeWindow::try_new(366), None);
}

#[test]
fn time_window_default_is_three_days_and_valid() {
    let tw = TimeWindow::default();
    assert_eq!(tw.within_days, 3);
    assert!(tw.is_valid());
}

/// **目标5**：每个 EvidenceField 成员别名 ≥3 个。
#[test]
fn evidence_field_each_member_has_three_or_more_aliases() {
    for fld in EvidenceField::ALL {
        let n = EVIDENCE_FIELD_ALIASES
            .iter()
            .filter(|(c, _)| c == fld)
            .count();
        assert!(
            n >= 3,
            "EvidenceField::{} 别名不足 3 个（当前 {}）",
            fld.as_snake(),
            n
        );
    }
}

#[test]
fn evidence_field_total_four_dimensions() {
    assert_eq!(
        EvidenceField::ALL.len(),
        4,
        "EvidenceField 须恰好 4 维（指南 / 医保 / 审批 / 证据）"
    );
}

/// **跨域一致性**：所有枚举的 Display 输出与 as_snake() 一致；
/// 便于 `manifest.json` / `dsl_error.json` 等下游结构直接 format。
#[test]
fn display_consistent_across_all_domains() {
    let pairs: Vec<(&str, String)> = [
        (DrugClass::Carbapenem.as_snake(), DrugClass::Carbapenem.to_string()),
        (DrugClass::Glycopeptide.as_snake(), DrugClass::Glycopeptide.to_string()),
        (DoctorLevel::AssociateChief.as_snake(), DoctorLevel::AssociateChief.to_string()),
        (DoctorLevel::Chief.as_snake(), DoctorLevel::Chief.to_string()),
        (PreconditionKind::MicroPreSubmit.as_snake(), PreconditionKind::MicroPreSubmit.to_string()),
        (EvidenceField::GuidelineId.as_snake(), EvidenceField::GuidelineId.to_string()),
    ]
    .into_iter()
    .map(|(a, b)| (a, b))
    .collect();

    for (snake, displayed) in pairs {
        assert_eq!(snake, displayed, "Display 与 as_snake 必须一致");
    }
}

/// **失败语义**：所有 FromStr 错误消息必须含「未知」+ 中文类型词（中文域语言）。
#[test]
fn from_str_errors_are_localized() {
    let bad_drug: Result<DrugClass, _> = "no-such-class".parse();
    let bad_level: Result<DoctorLevel, _> = "no-such-level".parse();
    let bad_pre: Result<PreconditionKind, _> = "no-such-pre".parse();
    let bad_evidence: Result<EvidenceField, _> = "no-such-field".parse();
    let bad_time: Result<TimeWindow, _> = "500".parse();

    assert!(bad_drug.unwrap_err().to_string().contains("未知"));
    assert!(bad_level.unwrap_err().to_string().contains("未知"));
    assert!(bad_pre.unwrap_err().to_string().contains("未知"));
    assert!(bad_evidence.unwrap_err().to_string().contains("未知"));
    assert!(bad_time.unwrap_err().to_string().contains("超出"));
}
