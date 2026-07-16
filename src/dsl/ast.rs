//! DSL AST（T15：完整 DslAst + WhenExpr + ThenEffect）。
//!
//! 字段语义：
//! - `rule_id`：规则唯一标识符（snake_case 字符串）。
//! - `when_expr`：规则触发条件；支持 `and` 链（`And { left, right }`）。
//! - `then_effect`：规则触发后的动作。
//! - `evidence`：证据引用（指南版本 / 医保文件 / SM3 指纹等），key=snake_case 字段名，value=字符串。
//! - `source_line`：`rule "<id>"` 关键字所在行（1-based），便于错误信息定位。
//!
//! `WhenExpr::DoctorLevelGte.level` 与 `ThenEffect::RequireApproval.level`
//! 均以字符串形态承载（peg grammar 解析时不强制类型），T15 `check_type`
//! 阶段再归一到 [`crate::domain::DoctorLevel`] 枚举并报错。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::domain::MicroStatus;

/// DSL 完整 AST。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DslAst {
    pub rule_id: String,
    pub when_expr: WhenExpr,
    pub then_effect: ThenEffect,
    /// 证据引用（key = 字段名 snake_case，value = 字符串）。
    /// 用 `BTreeMap` 而非 `HashMap` 保证序列化顺序稳定，便于 diff / 黄金文件对比。
    pub evidence: BTreeMap<String, String>,
    /// `rule "<id>"` 关键字所在行（1-based）
    pub source_line: u32,
}

/// `when` 子句表达式（递归：And 链 + 叶子谓词）。
///
/// 叶子节点对应 peg grammar 的 5 类原语：`InClass` / `InSubtype` /
/// `DoctorLevelGte` / `Microbiology` / `TimeWithin`；`And` 把左右表达式
/// 用合取连起来（peg grammar 中以 `and` 关键字）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WhenExpr {
    /// 药物分类命中：`in_class CARBAPENEM`
    InClass {
        class: String,
        line: u32,
    },
    /// 药物子类型命中：`in_subtype GLYCYLCYCLINE`
    InSubtype {
        subtype: String,
        line: u32,
    },
    /// 医师职级阈值：`level >= AssociateChief`
    DoctorLevelGte {
        level: String,
        line: u32,
    },
    /// 微生物送检前置：`microbiology pre_submitted`
    Microbiology {
        state: MicroState,
        line: u32,
    },
    /// 时间窗约束：`within_days 3`
    TimeWithin {
        within_days: u32,
        line: u32,
    },
    /// 通用名命中：`drug "LINEZOLID"`
    Drug {
        name: String,
        line: u32,
    },
    /// 合取：`expr and expr`
    And {
        left: Box<WhenExpr>,
        right: Box<WhenExpr>,
        line: u32,
    },
}

impl WhenExpr {
    /// 表达式所在行（1-based；`And` 取左侧行号便于 msg_zh 定位）。
    pub fn line(&self) -> u32 {
        match self {
            WhenExpr::InClass { line, .. }
            | WhenExpr::InSubtype { line, .. }
            | WhenExpr::DoctorLevelGte { line, .. }
            | WhenExpr::Microbiology { line, .. }
            | WhenExpr::TimeWithin { line, .. }
            | WhenExpr::Drug { line, .. }
            | WhenExpr::And { line, .. } => *line,
        }
    }

    /// 表达式主字段名（用于 `DslError.field`）。
    pub fn field_name(&self) -> &'static str {
        match self {
            WhenExpr::InClass { .. } => "drug_class",
            WhenExpr::InSubtype { .. } => "drug_subtype",
            WhenExpr::DoctorLevelGte { .. } => "doctor_level",
            WhenExpr::Microbiology { .. } => "microbiology",
            WhenExpr::TimeWithin { .. } => "time_window",
            WhenExpr::Drug { .. } => "drug",
            WhenExpr::And { .. } => "when_expr",
        }
    }

    /// 递归访问子表达式（含 self）。
    pub fn walk(&self, visit: &mut impl FnMut(&WhenExpr)) {
        visit(self);
        if let WhenExpr::And { left, right, .. } = self {
            left.walk(visit);
            right.walk(visit);
        }
    }
}

/// `Microbiology { state }` 字段的子枚举。
///
/// 与 [`crate::domain::MicroStatus`] 一一对应；保留独立 enum 以便 peg grammar
/// 直接 parse，不依赖 `FromStr` 的别名归一（在 type check 阶段再做强校验）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicroState {
    /// 已送检
    PreSubmit,
    /// 未送检
    NoPreSubmit,
}

impl MicroState {
    /// 与 [`MicroStatus`] 一一对应（DSL parser 输出 → domain 枚举）。
    pub fn to_micro_status(self) -> MicroStatus {
        match self {
            MicroState::PreSubmit => MicroStatus::PreSubmit,
            MicroState::NoPreSubmit => MicroStatus::NoPreSubmit,
        }
    }

    /// 从 peg 字符串解析（`pre_submitted` / `no_pre_submitted`）。
    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_ascii_lowercase().as_str() {
            "pre_submitted" | "pre_submit" | "submitted" | "pre_sub" => Some(MicroState::PreSubmit),
            "no_pre_submitted" | "no_pre_submit" | "not_submitted" | "no_sub" => {
                Some(MicroState::NoPreSubmit)
            }
            _ => None,
        }
    }
}

impl std::fmt::Display for MicroState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_snake())
    }
}

impl MicroState {
    pub fn as_snake(&self) -> &'static str {
        match self {
            MicroState::PreSubmit => "pre_submit",
            MicroState::NoPreSubmit => "no_pre_submit",
        }
    }
}

/// `then` 子句动作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ThenEffect {
    /// 推荐 / 解释（最常见）
    Recommend {
        msg_zh: String,
        line: u32,
    },
    /// 强制要求某职级审批
    RequireApproval {
        /// 字符串形态；check_type 阶段归一到 [`crate::domain::DoctorLevel`]。
        level: String,
        line: u32,
    },
    /// 阻断 + 阻断码（用于联合禁忌 / 严重过敏 等硬规则）
    BlockWithReason {
        code: String,
        line: u32,
    },
}

impl ThenEffect {
    pub fn line(&self) -> u32 {
        match self {
            ThenEffect::Recommend { line, .. }
            | ThenEffect::RequireApproval { line, .. }
            | ThenEffect::BlockWithReason { line, .. } => *line,
        }
    }

    pub fn field_name(&self) -> &'static str {
        match self {
            ThenEffect::Recommend { .. } => "recommend_msg",
            ThenEffect::RequireApproval { .. } => "approval_level",
            ThenEffect::BlockWithReason { .. } => "block_code",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap_in_class(s: &str) -> WhenExpr {
        WhenExpr::InClass {
            class: s.to_string(),
            line: 3,
        }
    }

    #[test]
    fn when_expr_line_returns_inner() {
        assert_eq!(wrap_in_class("CARBAPENEM").line(), 3);
    }

    #[test]
    fn when_expr_field_name_covers_all_variants() {
        assert_eq!(WhenExpr::InClass { class: "X".into(), line: 1 }.field_name(), "drug_class");
        assert_eq!(WhenExpr::InSubtype { subtype: "X".into(), line: 1 }.field_name(), "drug_subtype");
        assert_eq!(
            WhenExpr::DoctorLevelGte { level: "X".into(), line: 1 }.field_name(),
            "doctor_level"
        );
        assert_eq!(
            WhenExpr::Microbiology {
                state: MicroState::PreSubmit,
                line: 1,
            }
            .field_name(),
            "microbiology"
        );
        assert_eq!(
            WhenExpr::TimeWithin { within_days: 3, line: 1 }.field_name(),
            "time_window"
        );
        assert_eq!(
            WhenExpr::Drug { name: "X".into(), line: 1 }.field_name(),
            "drug"
        );
        assert_eq!(
            WhenExpr::And {
                left: Box::new(wrap_in_class("X")),
                right: Box::new(wrap_in_class("Y")),
                line: 1,
            }
            .field_name(),
            "when_expr"
        );
    }

    #[test]
    fn walk_visits_and_left_right() {
        let expr = WhenExpr::And {
            left: Box::new(WhenExpr::InClass {
                class: "CARBAPENEM".into(),
                line: 1,
            }),
            right: Box::new(WhenExpr::TimeWithin {
                within_days: 3,
                line: 2,
            }),
            line: 1,
        };
        let mut count = 0usize;
        expr.walk(&mut |_| count += 1);
        assert_eq!(count, 3, "And 应访问自身 + 左 + 右");
    }

    #[test]
    fn micro_state_parse_handles_aliases() {
        assert_eq!(MicroState::parse("pre_submitted"), Some(MicroState::PreSubmit));
        assert_eq!(MicroState::parse("PRE_SUBMITTED"), Some(MicroState::PreSubmit));
        assert_eq!(MicroState::parse("pre_submit"), Some(MicroState::PreSubmit));
        assert_eq!(MicroState::parse("no_pre_submitted"), Some(MicroState::NoPreSubmit));
        assert_eq!(MicroState::parse("NOT_SUBMITTED"), Some(MicroState::NoPreSubmit));
        assert_eq!(MicroState::parse("garbage"), None);
    }

    #[test]
    fn micro_state_to_micro_status_round_trip() {
        for st in [MicroState::PreSubmit, MicroState::NoPreSubmit] {
            assert_eq!(st.to_micro_status().as_snake(), st.as_snake());
        }
    }

    #[test]
    fn then_effect_line_returns_inner() {
        let r = ThenEffect::Recommend {
            msg_zh: "msg".into(),
            line: 4,
        };
        assert_eq!(r.line(), 4);
    }
}