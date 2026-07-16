//! 药物分类枚举（DrugClass）
//!
//! 反向迁移核 + DSL 编译核共用的临床域白名单。
//! 每种分类至少 3 个汉字 / 拉丁别名，便于错误信息本地化与
//! predicate_id 阶段的多语言字面量匹配（CARBAPENEM / 碳青霉烯 / 厄他培南 等同属一类）。
//!
//! 反迁移核（src/ingest/predicate_id.rs）通过 drug_class.rs::from_str_or_alias
//! 把不同来源（SQL 存储过程 / Python / JS 配置 / Excel 阈值列）的字面量归一为
//! 同一枚举值；DSL 编译核（src/dsl/check_type.rs）依赖此枚举做白名单校验。
//!
//! **禁止** 扩展未在反迁移核 fixture 中出现过的分类；新增时须同时：
//!   - 在 FROM_STR_ALIASES 中登记所有大小写变体与拉丁别名；
//!   - 在 src/ingest/predicate_id.rs 的字符串识别表中登记；
//!   - 在 tests/domain_dict.rs 增加对应 display 名字断言。

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// 抗菌药物分类（共 ≥12 种）。
///
/// 顺序按临床权重 + 反向迁移 fixture 频率稳定排序；
/// Display / Serialize / FromStr 三种语义必须保持一致（hash 稳定）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrugClass {
    /// 碳青霉烯类（亚胺培南 / 美罗培南 / 厄他培南 等）
    Carbapenem,
    /// 糖肽类（万古霉素 / 替考拉宁）
    Glycopeptide,
    /// 噁唑烷酮类（利奈唑胺 / 特地唑胺）
    Oxazolidinone,
    /// 甘氨酰环素类（替加环素）
    Glycylcycline,
    /// 脂肽类（达托霉素）
    Lipopeptide,
    /// 多粘菌素类（多粘菌素 B / 多粘菌素 E / 粘菌素）
    Polymyxin,
    /// 第四代头孢菌素（头孢吡肟 / 头孢噻利）
    Cephalosporin4th,
    /// 第三代头孢菌素（头孢曲松 / 头孢噻肟 / 头孢哌酮舒巴坦）
    Cephalosporin3rd,
    /// 氟喹诺酮类（左氧氟沙星 / 莫西沙星 / 环丙沙星）
    Quinolone,
    /// 大环内酯类（阿奇霉素 / 红霉素）
    Macrolide,
    /// 氨基糖苷类（阿米卡星 / 庆大霉素）
    Aminoglycoside,
    /// 抗真菌药伏立康唑等（保留未来扩展，避免主枚举扩张失控）
    AntifungalVoriconazole,
    /// 经验性广谱覆盖（四代头孢之外的「其它」兜底箱）
    Other,
}

impl DrugClass {
    /// 全部成员的稳定列表（顺序与当前枚举声明一致）。
    pub const ALL: &'static [DrugClass] = &[
        DrugClass::Carbapenem,
        DrugClass::Glycopeptide,
        DrugClass::Oxazolidinone,
        DrugClass::Glycylcycline,
        DrugClass::Lipopeptide,
        DrugClass::Polymyxin,
        DrugClass::Cephalosporin4th,
        DrugClass::Cephalosporin3rd,
        DrugClass::Quinolone,
        DrugClass::Macrolide,
        DrugClass::Aminoglycoside,
        DrugClass::AntifungalVoriconazole,
        DrugClass::Other,
    ];

    /// 蛇形名字符串（snake_case），与 serde 表示一致，便于 JSON 互通。
    pub fn as_snake(&self) -> &'static str {
        match self {
            DrugClass::Carbapenem => "carbapenem",
            DrugClass::Glycopeptide => "glycopeptide",
            DrugClass::Oxazolidinone => "oxazolidinone",
            DrugClass::Glycylcycline => "glycylcycline",
            DrugClass::Lipopeptide => "lipopeptide",
            DrugClass::Polymyxin => "polymyxin",
            DrugClass::Cephalosporin4th => "cephalosporin_4th",
            DrugClass::Cephalosporin3rd => "cephalosporin_3rd",
            DrugClass::Quinolone => "quinolone",
            DrugClass::Macrolide => "macrolide",
            DrugClass::Aminoglycoside => "aminoglycoside",
            DrugClass::AntifungalVoriconazole => "antifungal_voriconazole",
            DrugClass::Other => "other",
        }
    }
}

impl fmt::Display for DrugClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_snake())
    }
}

/// 解析错误：无法识别为 DrugClass 成员。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownDrugClass(pub String);

impl fmt::Display for UnknownDrugClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "未知药物分类：{}", self.0)
    }
}

impl std::error::Error for UnknownDrugClass {}

impl FromStr for DrugClass {
    type Err = UnknownDrugClass;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let key = s.trim().to_ascii_uppercase().replace(['-', ' '], "_");
        for cls in Self::ALL {
            // 1) 直接命中蛇形名（CARBAPENEM / carbapenem）
            if cls.as_snake().to_ascii_uppercase() == key {
                return Ok(*cls);
            }
            // 2) 命中别名（CARBAPENEM 系 / 碳青霉烯 / 美罗培南 等）
            for alias in FROM_STR_ALIASES {
                if alias.0 == *cls && alias.1.eq_ignore_ascii_case(&key) {
                    return Ok(*cls);
                }
            }
        }
        Err(UnknownDrugClass(s.to_string()))
    }
}

/// DrugClass 字面量归一别名表（≥3 个 / 成员）。
///
/// 覆盖：英文名、缩写、拉丁别称、中文类名、典型代表药；
/// 大小写不敏感、由 from_str 自动归一（UPPER + 替 `-` ` ` 为 `_`）。
///
/// 顺序：先英后中，便于 grep 检索 + 中文错误信息提示。
pub const FROM_STR_ALIASES: &[(DrugClass, &str)] = &[
    // ===== Carbapenem =====
    (DrugClass::Carbapenem, "CARBAPENEM"),
    (DrugClass::Carbapenem, "CARBAPENEMS"),
    (DrugClass::Carbapenem, "碳青霉烯类"),
    (DrugClass::Carbapenem, "美罗培南"),
    // ===== Glycopeptide =====
    (DrugClass::Glycopeptide, "GLYCOPEPTIDE"),
    (DrugClass::Glycopeptide, "GLYCOPEPTIDES"),
    (DrugClass::Glycopeptide, "糖肽类"),
    (DrugClass::Glycopeptide, "万古霉素"),
    // ===== Oxazolidinone =====
    (DrugClass::Oxazolidinone, "OXAZOLIDINONE"),
    (DrugClass::Oxazolidinone, "OXAZOLIDINONES"),
    (DrugClass::Oxazolidinone, "噁唑烷酮类"),
    (DrugClass::Oxazolidinone, "利奈唑胺"),
    // ===== Glycylcycline =====
    (DrugClass::Glycylcycline, "GLYCYLCYCLINE"),
    (DrugClass::Glycylcycline, "GLYCYLCYCLINES"),
    (DrugClass::Glycylcycline, "甘氨酰环素类"),
    (DrugClass::Glycylcycline, "替加环素"),
    // ===== Lipopeptide =====
    (DrugClass::Lipopeptide, "LIPOPEPTIDE"),
    (DrugClass::Lipopeptide, "LIPOPEPTIDES"),
    (DrugClass::Lipopeptide, "脂肽类"),
    (DrugClass::Lipopeptide, "达托霉素"),
    // ===== Polymyxin =====
    (DrugClass::Polymyxin, "POLYMYXIN"),
    (DrugClass::Polymyxin, "POLYMYXINS"),
    (DrugClass::Polymyxin, "多粘菌素"),
    (DrugClass::Polymyxin, "粘菌素"),
    // ===== Cephalosporin 4th gen =====
    (DrugClass::Cephalosporin4th, "CEPHALOSPORIN_4TH"),
    (DrugClass::Cephalosporin4th, "CEPHALOSPORIN_IV"),
    (DrugClass::Cephalosporin4th, "四代头孢"),
    (DrugClass::Cephalosporin4th, "头孢吡肟"),
    // ===== Cephalosporin 3rd gen =====
    (DrugClass::Cephalosporin3rd, "CEPHALOSPORIN_3RD"),
    (DrugClass::Cephalosporin3rd, "CEPHALOSPORIN_III"),
    (DrugClass::Cephalosporin3rd, "三代头孢"),
    (DrugClass::Cephalosporin3rd, "头孢曲松"),
    // ===== Quinolone =====
    (DrugClass::Quinolone, "QUINOLONE"),
    (DrugClass::Quinolone, "QUINOLONES"),
    (DrugClass::Quinolone, "氟喹诺酮类"),
    (DrugClass::Quinolone, "左氧氟沙星"),
    // ===== Macrolide =====
    (DrugClass::Macrolide, "MACROLIDE"),
    (DrugClass::Macrolide, "MACROLIDES"),
    (DrugClass::Macrolide, "大环内酯类"),
    (DrugClass::Macrolide, "阿奇霉素"),
    // ===== Aminoglycoside =====
    (DrugClass::Aminoglycoside, "AMINOGLYCOSIDE"),
    (DrugClass::Aminoglycoside, "AMINOGLYCOSIDES"),
    (DrugClass::Aminoglycoside, "氨基糖苷类"),
    (DrugClass::Aminoglycoside, "阿米卡星"),
    // ===== Antifungal Voriconazole =====
    (DrugClass::AntifungalVoriconazole, "ANTIFUNGAL_VORICONAZOLE"),
    (DrugClass::AntifungalVoriconazole, "VORICONAZOLE"),
    (DrugClass::AntifungalVoriconazole, "伏立康唑"),
    (DrugClass::AntifungalVoriconazole, "三唑类抗真菌"),
    // ===== Other =====
    (DrugClass::Other, "OTHER"),
    (DrugClass::Other, "OTHERS"),
    (DrugClass::Other, "其它"),
    (DrugClass::Other, "其他"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_matches_snake() {
        for cls in DrugClass::ALL {
            assert_eq!(format!("{}", cls), cls.as_snake());
        }
    }

    #[test]
    fn every_class_has_at_least_three_aliases() {
        for cls in DrugClass::ALL {
            let count = FROM_STR_ALIASES
                .iter()
                .filter(|(c, _)| c == cls)
                .count();
            assert!(
                count >= 3,
                "DrugClass::{:?} 别名不足 3 个（当前 {}）",
                cls,
                count
            );
        }
    }

    #[test]
    fn parse_round_trip() {
        for cls in DrugClass::ALL {
            let s = cls.as_snake();
            let parsed: DrugClass = s.parse().expect("snake parse");
            assert_eq!(parsed, *cls);
        }
    }

    #[test]
    fn parse_alias_resolves_canonical() {
        // 测试 4 种典型归一路径：英文大写 / 中文别名 / 代表药 / 缩写
        let cases = [
            ("CARBAPENEM", DrugClass::Carbapenem),
            ("碳青霉烯类", DrugClass::Carbapenem),
            ("美罗培南", DrugClass::Carbapenem),
            ("万古霉素", DrugClass::Glycopeptide),
            ("GLYCOPEPTIDE", DrugClass::Glycopeptide),
            ("利奈唑胺", DrugClass::Oxazolidinone),
            ("四代头孢", DrugClass::Cephalosporin4th),
            ("左氧氟沙星", DrugClass::Quinolone),
        ];
        for (input, expected) in cases {
            let parsed: DrugClass = input.parse().expect(input);
            assert_eq!(parsed, expected, "alias {} should resolve to {:?}", input, expected);
        }
    }

    #[test]
    fn parse_unknown_returns_err_with_msg() {
        let err = "no-such-class".parse::<DrugClass>().unwrap_err();
        assert_eq!(err.0, "no-such-class");
        assert!(format!("{}", err).contains("未知药物分类"));
    }

    #[test]
    fn hash_order_is_deterministic() {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut a = DefaultHasher::new();
        DrugClass::Carbapenem.hash(&mut a);
        let mut b = DefaultHasher::new();
        DrugClass::Carbapenem.hash(&mut b);
        assert_eq!(a.finish(), b.finish());
    }
}
