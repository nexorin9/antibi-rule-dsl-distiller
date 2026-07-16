//! 未映射节点（`UnmappedNote`）
//!
//! 反迁移核（M-1）第九段：当 predicate_id 阶段未命中、或原始事实含
//! 动态 SQL / 黑盒 dll / 合并公式 / 同字符串歧义 / 未解析标识符 / 空
//! payer_doc 时，把这条事实显式化为 `UnmappedNote`，**禁止** silently skip。
//!
//! **枚举覆盖（T10 完整契约）**：
//! 6 类枚举按以下顺序排列，serde `rename_all = "snake_case"`：
//!
//! 1. `DYNAMIC_SQL`（`EXEC(@sql)` / `sp_executesql` / `${...}` 模板字符串）
//! 2. `BLACKBOX_DLL`（`xp_cmdshell` / `sp_OACreate` / `LoadLibrary` / `.dll` 字面量）
//! 3. `EXCEL_FORMULA`（`=...` 公式 / 合并单元格表达式）
//! 4. `AMBIGUOUS_PREDICATE`（同一字面量命中多 predicate_kind）
//! 5. `UNRESOLVED_IDENTIFIER`（SQL/Config 中不可解析的标识符 / 字面量）
//! 6. `EMPTY_PAYER_DOC`（Excel evidence 列空值）
//!
//! 加上兜底 `OTHER`（未命中以上 6 类的、被并入 unmapped 兜底集）。

use serde::{Deserialize, Serialize};

use crate::ingest::SourceAnchor;

/// 未映射原因。T9 给出最小 4 类；T10 扩为完整 6 类 + 1 个兜底。
///
/// **serde rename_all = "snake_case"**，便于 downstream JSON diff 稳定。
///
/// 顺序固定（hash 稳定）：`dynamic_sql / blackbox_dll / excel_formula /
/// ambiguous_predicate / unresolved_identifier / empty_payer_doc / other`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnmappedReason {
    /// 动态 SQL（`EXEC(@sql)` / `sp_executesql` / `${...}` 模板字符串）
    DynamicSql,
    /// 黑盒 dll / 不可静态分析的扩展存储过程
    /// （`xp_cmdshell` / `sp_OACreate` / `LoadLibrary` / `.dll` 字面量）
    BlackboxDll,
    /// Excel 公式（`=...` 开头被 `ExcelCell.is_formula = true` 标记）
    ExcelFormula,
    /// 同一字符串字面量命中多个 `predicate_kind`，需语义层去重
    AmbiguousPredicate,
    /// 未解析标识符（SQL / Config 中不可静态分析的变量 / 函数 / 字面量）
    UnresolvedIdentifier,
    /// 空的医保支付文档（Excel evidence 列出现空字符串 / 缺值）
    EmptyPayerDoc,
    /// 兜底（未命中以上 6 类的、被并入 unmapped 兜底集）
    Other,
}

impl UnmappedReason {
    pub fn as_snake(&self) -> &'static str {
        match self {
            UnmappedReason::DynamicSql => "dynamic_sql",
            UnmappedReason::BlackboxDll => "blackbox_dll",
            UnmappedReason::ExcelFormula => "excel_formula",
            UnmappedReason::AmbiguousPredicate => "ambiguous_predicate",
            UnmappedReason::UnresolvedIdentifier => "unresolved_identifier",
            UnmappedReason::EmptyPayerDoc => "empty_payer_doc",
            UnmappedReason::Other => "other",
        }
    }

    /// 返回中文原因（≥ 4 汉字），供人工审计 grep。
    pub fn hint_kind_zh(&self) -> &'static str {
        match self {
            UnmappedReason::DynamicSql => "动态SQL拼接",
            UnmappedReason::BlackboxDll => "黑盒DLL无法静态分析",
            UnmappedReason::ExcelFormula => "Excel公式无法解析",
            UnmappedReason::AmbiguousPredicate => "同一字符串命中多个谓词语义",
            UnmappedReason::UnresolvedIdentifier => "未解析标识符或未知字面量",
            UnmappedReason::EmptyPayerDoc => "医保支付文档列为空",
            UnmappedReason::Other => "未识别原因",
        }
    }

    /// 6 类 T10 枚举 + 1 兜底，便于测试时循环断言。
    pub const ALL: &'static [UnmappedReason] = &[
        UnmappedReason::DynamicSql,
        UnmappedReason::BlackboxDll,
        UnmappedReason::ExcelFormula,
        UnmappedReason::AmbiguousPredicate,
        UnmappedReason::UnresolvedIdentifier,
        UnmappedReason::EmptyPayerDoc,
        UnmappedReason::Other,
    ];
}

impl std::fmt::Display for UnmappedReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_snake())
    }
}

/// 一条未映射说明。`hint_zh` 提供给临床药师 / 信息科工程师的中文解读。
///
/// **T10 约束**：`hint_zh` 至少 8 个汉字，便于临床药师 / 信息科阅读；
/// `has_valid_anchor` 守卫行号 ≥1、file_path 非空。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnmappedNote {
    /// 事实原始来源锚点
    pub source_anchor: SourceAnchor,
    /// 归类原因
    pub reason: UnmappedReason,
    /// 中文提示（≥ 8 汉字，便于临床药师 / 信息科阅读）
    pub hint_zh: String,
}

impl UnmappedNote {
    pub fn new(source_anchor: SourceAnchor, reason: UnmappedReason, hint_zh: impl Into<String>) -> Self {
        Self {
            source_anchor,
            reason,
            hint_zh: hint_zh.into(),
        }
    }

    /// 行号 ≥1、file_path 非空守卫。
    pub fn has_valid_anchor(&self) -> bool {
        self.source_anchor.line >= 1 && !self.source_anchor.file_path.as_os_str().is_empty()
    }

    /// 强约束：hint_zh 必须 ≥ 8 汉字（T10 contract）。
    /// 返回 `false` 表示 hint 长度不足，需调用方修正。
    pub fn has_sufficient_hint(&self) -> bool {
        self.hint_zh.chars().count() >= 8
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::{SourceKind, SqlFact, SqlFactKind};
    use std::path::PathBuf;

    fn anchor(line: u32) -> SourceAnchor {
        SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("x.sql"),
            line,
            col: 1,
            sheet: None,
            raw_text: "IF".to_owned(),
        }
    }

    #[test]
    fn reason_snake_matches_reason_kind_zh_pair() {
        for r in UnmappedReason::ALL {
            assert_eq!(r.as_snake().to_ascii_uppercase(), format!("{}", r).to_ascii_uppercase());
            // 中文人读 ≥4 汉字
            assert!(r.hint_kind_zh().chars().count() >= 4);
        }
    }

    #[test]
    fn note_validates_anchor() {
        let note = UnmappedNote::new(anchor(3), UnmappedReason::DynamicSql, "动态SQL无法静态分析");
        assert!(note.has_valid_anchor());
        let bad_anchor = anchor(0);
        let bad = UnmappedNote::new(bad_anchor, UnmappedReason::ExcelFormula, "公式暂不解析");
        assert!(!bad.has_valid_anchor());
    }

    #[test]
    fn note_has_sufficient_hint_zh() {
        // ≥ 8 汉字：通过
        let ok = UnmappedNote::new(
            anchor(2),
            UnmappedReason::BlackboxDll,
            "黑盒DLL无法静态分析，需要信息科额外审计",
        );
        assert!(ok.has_sufficient_hint());

        // < 8 汉字：不通过
        let short = UnmappedNote::new(anchor(2), UnmappedReason::Other, "兜底");
        assert!(!short.has_sufficient_hint());
    }

    #[test]
    fn serde_uses_snake_case_tag() {
        let note = UnmappedNote::new(
            anchor(2),
            UnmappedReason::AmbiguousPredicate,
            "同一字面量同时命中drug_class与drug",
        );
        let json = serde_json::to_string(&note).unwrap();
        assert!(json.contains("\"reason\":\"ambiguous_predicate\""));
        assert!(json.contains("\"hint_zh\":\"同一字面量同时命中drug_class与drug\""));

        let note2 = UnmappedNote::new(
            anchor(5),
            UnmappedReason::EmptyPayerDoc,
            "医保支付文档列为空，需人工补充",
        );
        let json2 = serde_json::to_string(&note2).unwrap();
        assert!(json2.contains("\"reason\":\"empty_payer_doc\""));
    }

    #[test]
    fn t10_required_six_reasons_present() {
        // T10 任务契约要求 6 类枚举必须存在
        let required = [
            UnmappedReason::DynamicSql,
            UnmappedReason::BlackboxDll,
            UnmappedReason::ExcelFormula,
            UnmappedReason::AmbiguousPredicate,
            UnmappedReason::UnresolvedIdentifier,
            UnmappedReason::EmptyPayerDoc,
        ];
        for r in required {
            assert!(UnmappedReason::ALL.contains(&r), "missing required {:?}", r);
        }
    }

    // 阻止 SqlFact 漂移：miri / cargo check 不能把它当 unused import 而
    // 删掉；T10 扩黑盒检测时会复用该类型。
    #[allow(dead_code)]
    fn _anchor_uses_sql_fact() -> SqlFact {
        SqlFact {
            kind: SqlFactKind::If,
            file_path: PathBuf::from("x.sql"),
            start_line: 1,
            start_col: 1,
            end_line: 1,
            end_col: 2,
            raw_text: "IF".to_owned(),
        }
    }
}