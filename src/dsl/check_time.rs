//! DSL 时间窗校验（T16：第二道校验 + DslError 统一）。
//!
//! 校验 [`crate::dsl::ast::DslAst`] 中所有 `within_days` 谓词必须落在
//! `1..=365` 范围内；越界返回 [`crate::dsl::errors::DslError`]，
//! `kind = TimeOutOfRange { days }`，msg_zh 含「时间窗 N 天超出 1..=365 范围」
//! 字样（CLAUDE.md T16 步骤 1）。
//!
//! 与 [`crate::dsl::check_type`] 互不重叠：
//! - `check_type` 检查白名单（drug_class / doctor_level / 等）；
//! - `check_time` 专门管 `TimeWindow` 数值合法性。
//! 时间窗被刻意拆为独立函数，便于后续（T26+）扩展如「送检 vs TDM
//! 区分上下界」时不影响类型校验链路。

use crate::domain::TimeWindow;

use super::ast::{DslAst, WhenExpr};
use super::errors::{DslError, DslErrorKind};

/// 时间窗校验（独立函数，可单独调用）。
///
/// 返回所有时间窗越界错误（空 Vec 表示通过）；不静默丢弃越界值。
///
/// 实现要点：
/// - 递归访问 [`WhenExpr`]：叶子节点 `TimeWithin` 直接校验，`And` 继续下钻。
/// - 仅在 `1..=TimeWindow::MAX_DAYS` 之外的 `within_days` 报错（含 `0` 与 `366+`）。
/// - `msg_zh` 含「时间窗 N 天超出 1..365 范围」字样，便于人工核对。
pub fn check_time(ast: &DslAst) -> Vec<DslError> {
    let mut errs = Vec::new();
    walk_when(&ast.when_expr, &mut errs);
    errs
}

fn walk_when(expr: &WhenExpr, errs: &mut Vec<DslError>) {
    match expr {
        WhenExpr::TimeWithin { within_days, line } => {
            if !TimeWindow::new(*within_days).is_valid() {
                errs.push(make_time_out_of_range(*within_days, *line));
            }
        }
        WhenExpr::And { left, right, .. } => {
            walk_when(left, errs);
            walk_when(right, errs);
        }
        // 其他叶子类型不属于时间窗校验范围，跳过。
        _ => {}
    }
}

fn make_time_out_of_range(days: u32, line: u32) -> DslError {
    DslError::new(
        DslErrorKind::TimeOutOfRange { days },
        line,
        1,
        "time_window",
        format!(
            "第 {} 行 time_window 字段：时间窗 {} 天超出 {}.={} 范围",
            line,
            days,
            TimeWindow::MIN_DAYS,
            TimeWindow::MAX_DAYS
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsl::parser::parse_dsl;

    fn check(dsl: &str) -> Vec<DslError> {
        let ast = parse_dsl(dsl).expect("DSL fixture 应成功解析语法");
        check_time(&ast)
    }

    #[test]
    fn check_time_passes_for_boundary_values() {
        // 1 与 365 都是合法边界。
        for d in [1u32, 7, 30, 90, 365] {
            let dsl = format!(
                r#"rule "ok-time" {{
                    when within_days {d}
                    then recommend "时间窗 {d}"
                }}"#
            );
            assert!(check(&dsl).is_empty(), "within_days {d} 应通过");
        }
    }

    #[test]
    fn check_time_reports_zero_days() {
        let dsl = r#"rule "zero-days" {
            when within_days 0
            then recommend "零时间窗"
        }"#;
        let errs = check(dsl);
        assert_eq!(errs.len(), 1, "within_days 0 应报 1 条");
        let e = &errs[0];
        assert_eq!(e.field, "time_window");
        assert!(e.msg_zh.contains("0"));
        assert!(e.msg_zh.contains("365"));
        assert!(e.msg_zh.contains("时间窗"));
        assert_eq!(e.code(), "DSL-E003");
    }

    #[test]
    fn check_time_reports_too_large() {
        let dsl = r#"rule "too-large" {
            when within_days 999
            then recommend "超出 365"
        }"#;
        let errs = check(dsl);
        assert_eq!(errs.len(), 1);
        let e = &errs[0];
        assert_eq!(e.field, "time_window");
        assert!(e.msg_zh.contains("999"));
        assert!(e.msg_zh.contains("365"));
        assert_eq!(e.code(), "DSL-E003");
    }

    #[test]
    fn check_time_walks_and_chain() {
        // 合取链中左右各 1 个越界 → 累加 2 条
        let dsl = r#"rule "and-bad" {
            when within_days 0 and within_days 999
            then recommend "两个都错"
        }"#;
        let errs = check(dsl);
        assert_eq!(errs.len(), 2, "合取链两个叶子都越界应累加");
        for e in &errs {
            assert_eq!(e.code(), "DSL-E003");
        }
    }

    #[test]
    fn check_time_skips_non_time_predicates() {
        // in_class / drug / level 等不在时间窗校验范围
        let dsl = r#"rule "non-time" {
            when in_class CARBAPENEM and drug "LINEZOLID" and level >= Chief
            then recommend "无时间窗"
        }"#;
        assert!(check(dsl).is_empty());
    }
}