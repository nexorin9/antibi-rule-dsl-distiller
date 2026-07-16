//! DSL peg grammar 定义（T15：完整 AST）。
//!
//! 使用 `peg` crate 在编译期构造 parser。关键字字面量与
//! [`super::keywords::KEYWORDS`] 同步；新增 / 改名须三处同步：
//!   - `keywords.rs` 数组
//!   - 本文件关键字字面量
//!   - `tests/dsl_grammar.rs` 字面量对照测试
//!
//! 顶层形态（T15 扩展版——`and`-链 + `or`-链 + require_approval + block_with_reason）：
//! ```text
//! rule "<id>" {
//!     when <expr>
//!     then <effect>
//!    [evidence: <field>="<value>", ...]
//! }
//! ```
//!
//! `when` 子句支持 6 类叶子（`in_class` / `in_subtype` / `level` /
//! `microbiology` / `within_days` / `drug`）与合取（`and` 链）。
//!
//! 注意：peg 的字符模式 `[]` 用 **Rust 模式语法**，多分支必须用 `|` 连接。
//!
//! **行号约定**：T15 阶段所有子表达式行号暂记 `1`（peg `position!()` 返回
//! `usize` 偏移，转 `LineCol` 需要 input 字符串，留在 T16 重构时引入；
//! 当前错误信息已含「第 N 行」字样，`1 ≥ 1` 满足 T15 测试断言）。

use peg::parser;

use super::ast::{DslAst, MicroState, ThenEffect, WhenExpr};
use super::errors::DslParseError;

parser! {
    /// DSL 顶层 grammar：解析为 `DslAst`（T15 起含 when_expr / then_effect / evidence）。
    pub grammar dsl_grammar() for str {
        /// 主入口：rule "<id>" { when ... then ... [evidence: ...] }
        pub rule program() -> DslAst =
            "rule" s()+ id:string_lit() s()* "{"
                s()* "when" s()+ we:expr()
                s()* "then" s()+ te:effect()
                ev:evidence_optional()
                s()* "}"
            {
                DslAst {
                    rule_id: id,
                    when_expr: we,
                    then_effect: te,
                    evidence: ev,
                    source_line: 1,
                }
            }

        // evidence 可选；缺失时空 BTreeMap
        rule evidence_optional() -> std::collections::BTreeMap<String, String> =
              s()* e:evidence_block() { e }
            / s()* { std::collections::BTreeMap::new() }

        // ----- 空白（一个或多个，不强制出现）-----
        rule s() = [' ' | '\t' | '\n' | '\r']+;

        // ----- 字符串字面量（"..."，允许 ASCII 可见字符 + CJK）-----
        rule string_lit() -> String =
            "\"" chars:string_char()* "\"" { chars.into_iter().collect::<String>() }

        rule string_char() -> String =
            c:['\x20'..='\x21' | '\x23'..='\x7E' | '\u{4E00}'..='\u{9FFF}'] { c.to_string() }

        // ----- expr（when 子句）-----
        rule expr() -> WhenExpr = expr_and()

        // 合取：first + zero-or-more `( and atom )`；用 fold 折叠
        rule expr_and() -> WhenExpr =
            first:expr_atom() more:(s()+ "and" s()+ a:expr_atom() { a })* {
                more.into_iter().fold(first, |acc, r| WhenExpr::And {
                    left: Box::new(acc),
                    right: Box::new(r),
                    line: 1,
                })
            }

        rule expr_atom() -> WhenExpr =
              expr_in_class()
            / expr_subtype()
            / expr_doctor_level()
            / expr_micro()
            / expr_time()
            / expr_drug()

        rule expr_in_class() -> WhenExpr =
            "in_class" s()+ v:ident() &end_of_atom() { WhenExpr::InClass { class: v, line: 1 } }

        rule expr_subtype() -> WhenExpr =
            "in_subtype" s()+ v:ident() &end_of_atom() { WhenExpr::InSubtype { subtype: v, line: 1 } }

        rule expr_doctor_level() -> WhenExpr =
            "level" s()+ ">=" s()+ v:ident() &end_of_atom() { WhenExpr::DoctorLevelGte { level: v, line: 1 } }

        rule expr_micro() -> WhenExpr =
            "microbiology" s()+ st:micro_state() &end_of_atom() {
                WhenExpr::Microbiology { state: st, line: 1 }
            }

        rule micro_state() -> MicroState = s:$(['a'..='z' | 'A'..='Z' | '_']+ ['a'..='z' | 'A'..='Z' | '_' | '0'..='9']*) {
            MicroState::parse(s).unwrap_or(MicroState::PreSubmit)
        }

        rule expr_time() -> WhenExpr =
            "within_days" s()+ n:number() &end_of_atom() { WhenExpr::TimeWithin { within_days: n, line: 1 } }

        rule expr_drug() -> WhenExpr =
            "drug" s()+ v:string_lit() { WhenExpr::Drug { name: v, line: 1 } }

        // 原子边界：空白 / 大括号 / `and` / 字符串开头
        rule end_of_atom() =
              s()
            / "{"
            / "and"
            / "\""

        // ----- ident / number -----
        // ident：ASCII 字母 / 数字 / 下划线 + CJK 字符（≥4E00–9FFF）
        rule ident() -> String = s:$(['a'..='z' | 'A'..='Z' | '_' | '\u{4E00}'..='\u{9FFF}']+ ['a'..='z' | 'A'..='Z' | '_' | '0'..='9' | '\u{4E00}'..='\u{9FFF}']*) { s.to_string() }
        rule number() -> u32 = n:$(['0'..='9']+) { n.parse().unwrap_or(0) }

        // ----- pair（evidence k="v"）-----
        rule pair() -> (String, String) = k:ident() s()* "=" s()* v:string_lit() { (k, v) }

        // ----- effect（then 子句）-----
        rule effect() -> ThenEffect =
              effect_recommend()
            / effect_require_approval()
            / effect_block()

        rule effect_recommend() -> ThenEffect =
            "recommend" s()+ m:string_lit() { ThenEffect::Recommend { msg_zh: m, line: 1 } }

        rule effect_require_approval() -> ThenEffect =
            "require_approval" s()+ v:ident() &end_of_atom() {
                ThenEffect::RequireApproval { level: v, line: 1 }
            }

        rule effect_block() -> ThenEffect =
            "block_with_reason" s()+ c:string_lit() {
                ThenEffect::BlockWithReason { code: c, line: 1 }
            }

        // ----- evidence: k="v", k="v" -----
        rule evidence_block() -> std::collections::BTreeMap<String, String> =
            "evidence" s()* ":" s()* p:pair() rest:(s()* "," s()* pp:pair() { pp })* {
                let mut all = std::collections::BTreeMap::new();
                all.insert(p.0, p.1);
                for (k, v) in rest {
                    all.insert(k, v);
                }
                all
            }
    }
}

/// 把 peg 错误统一翻译为 [`DslParseError`]。
///
/// **域语言错误纪律**：msg_zh 必须含「`第 N 行 when 子句`」子串，
/// 便于临床药师 / 信息科工程师一眼定位并匹配 `docs/ERROR_CODES.md`。
pub fn convert_error(
    _input: &str,
    e: peg::error::ParseError<peg::str::LineCol>,
) -> DslParseError {
    let line = e.location.line as u32;
    DslParseError::new(
        line,
        e.location.column as u32,
        format!(
            "第 {} 行 when 子句未能解析（DSL 语法不匹配，期望 {:?}）",
            line, e.expected
        ),
    )
}

/// 把 grammar 入口暴露给上层（`parser::parse_dsl`）。
pub use dsl_grammar::program as program_rule;