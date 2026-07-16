//! DSL 关键字白名单（T14 编译期断言）。
//!
//! 关键字严格 ≤ 20；新增 / 改名时**必须**同步更新三处：
//!   - 本文件 `KEYWORDS` 数组
//!   - `src/dsl/grammar.rs` 的关键字字面量规则
//!   - `tests/dsl_grammar.rs` 的关键字字面量对照测试
//!
//! 详见 `CLAUDE.md` T14 步骤 6。

/// DSL 受限语法关键字白名单（20 条，与 NEWS_SEED 机制「受限语法剥离变体」对齐）。
pub static KEYWORDS: [&str; 20] = [
    "rule",
    "when",
    "and",
    "or",
    "not",
    "in",
    "in_class",
    "in_subtype",
    "level",
    "doctor",
    "drug",
    "microbiology",
    "pre_submitted",
    "within_days",
    "then",
    "recommend",
    "evidence",
    "guideline_id",
    "payer_doc",
    "hash",
];

// 编译期断言：DSL 关键字数 ≤ 20，阻断超限提交。
const _: () = assert!(KEYWORDS.len() <= 20, "DSL 关键字白名单已超 20 上限");

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn keywords_count_within_budget() {
        assert_eq!(KEYWORDS.len(), 20);
    }

    #[test]
    fn keywords_are_unique() {
        let mut seen = HashSet::new();
        for k in KEYWORDS.iter() {
            assert!(seen.insert(*k), "DSL 关键字重复：{k}");
        }
    }

    #[test]
    fn no_keyword_collides_with_quote() {
        for k in KEYWORDS.iter() {
            assert_ne!(*k, "\"", "DSL 关键字不应等于引号字符");
        }
    }
}
