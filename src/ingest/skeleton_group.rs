//! 骨架聚合启发式（T09 入口 + T10 unmapped 显式化）
//!
//! M-1 反向迁移核第八段。把分散的 `RulePredicateIR` 按邻接启发式聚合成
//! 候选规则骨架：
//!
//! 1. **同 `source_kind` 文件 + 谓词行号差 ≤5 行** → 同一骨架；
//! 2. **Excel 同 sheet 内行号差 ≤3 行** → 同一骨架；
//! 3. **其余各自独立成骨架**；
//! 4. **空 predicates 的骨架仍保留**（`is_empty=true`）+ 对应
//!    `unmapped_notes`，不静默丢弃。
//!
//! **骨架 ID**：确定性格式 `skel-{source_kind}-{first_line:04}-{predicate_count:02}`，
//! 与 `RuleSkeleton::with_predicates` / `RuleSkeleton::empty` 契约对齐。
//!
//! **未映射检测（T10 完整 6 类）**：
//! - `DYNAMIC_SQL`：`EXEC(@sql)` / `sp_executesql` / `${...}` 模板字符串
//! - `BLACKBOX_DLL`：`xp_cmdshell` / `sp_OACreate` / `LoadLibrary` / `.dll` 字面量
//! - `EXCEL_FORMULA`：`=...` 公式 / 合并单元格表达式
//! - `AMBIGUOUS_PREDICATE`：同锚点（file_path + line + col）出现 ≥2 种
//!   `PredicateKind`（典型：'美罗培南' 既命中 `DrugClass::Carbapenem` 又命中
//!   INN 表的 `Drug`）
//! - `UNRESOLVED_IDENTIFIER`：未命中任何 predicate 的 Config / SQL 字面量
//!   含无法解析的标识符（`???` / `legacy_*` / `TODO` / 含未识别变量等）
//! - `EMPTY_PAYER_DOC`：Excel evidence 列（含 payer_doc / guideline_id 等）
//!   出现空值（`ExcelValueKind::Empty`）
//!
//! **确定性**：先按 `source_kind → file_path → first_line` 三键稳定排序
//! 谓词集合，再按邻接分组；保证跨运行 / 跨平台字节级一致。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::domain::predicate::{PredicateKind, RulePredicateIR};
use crate::domain::rule_skeleton::{RuleSkeleton, SkeletonGrouping};
use crate::domain::unmapped::{UnmappedNote, UnmappedReason};
use crate::ingest::{SourceAnchor, SourceKind, UnifiedFact};

/// 由 `predicates` + 原始 `facts` 聚合为候选规则骨架列表。
///
/// 返回的骨架按 skeleton_id 字典序排序（T11 emit_skeletons 落 JSON 时
/// 天然稳定）。
///
/// `facts` 同时作为 unmapped 检测的输入：未被任何谓词命中但属于
/// 「动态 SQL / 合并公式 / 黑盒 dll / 未解析标识符 / 空 payer_doc」的事实
/// 被打成 `UnmappedNote`，并归入对应骨架（若无现成骨架则新建 empty 骨架）。
pub fn group_into_skeletons(
    predicates: Vec<RulePredicateIR>,
    facts: &[UnifiedFact],
) -> Vec<RuleSkeleton> {
    group_into_skeletons_with(predicates, facts, SkeletonGrouping::heuristic())
}

/// SourceKind → snake_case 字符串（与 serde rename_all 一致）。
fn kind_snake(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Sql => "sql",
        SourceKind::Config => "config",
        SourceKind::Excel => "excel",
    }
}

/// SourceKind 数值序（与 `SourceKind as u8` 等价）。
fn kind_ord(a: SourceKind, b: SourceKind) -> std::cmp::Ordering {
    (a as u8).cmp(&(b as u8))
}

/// 同上，但允许自定义分组阈值（便于 T13 覆盖率 / T11 boundary 测试）。
pub fn group_into_skeletons_with(
    predicates: Vec<RulePredicateIR>,
    facts: &[UnifiedFact],
    grouping: SkeletonGrouping,
) -> Vec<RuleSkeleton> {
    let mut skeletons: Vec<RuleSkeleton> = Vec::new();

    // ---- 1. 先对 predicates 做确定性排序 ----
    let mut sorted_preds = predicates;
    sorted_preds.sort_by(|a, b| {
        kind_ord(a.evidence.source_kind, b.evidence.source_kind)
            .then(a.evidence.file_path.cmp(&b.evidence.file_path))
            .then(a.evidence.line.cmp(&b.evidence.line))
            .then(a.evidence.col.cmp(&b.evidence.col))
            .then(a.kind.as_snake().cmp(b.kind.as_snake()))
    });

    // ---- 2. 按邻接阈值聚合 ----
    for pred in sorted_preds.iter().cloned() {
        let anchor = &pred.evidence;
        let threshold = pixels_for(anchor.source_kind, &grouping);

        let mut attached = false;
        for skeleton in skeletons.iter_mut() {
            if !skeleton.is_empty
                && skeleton.source_anchors.iter().any(|a| {
                    a.source_kind == anchor.source_kind
                        && a.file_path == anchor.file_path
                        && sheets_match(a, anchor)
                        && line_diff(a.line, anchor.line) <= threshold
                })
            {
                skeleton.predicates.push(pred.clone());
                // 同步把 evidence 推到 source_anchors（去重）
                let dup = skeleton.source_anchors.iter().any(|a| {
                    a.source_kind == anchor.source_kind
                        && a.file_path == anchor.file_path
                        && a.line == anchor.line
                        && a.col == anchor.col
                });
                if !dup {
                    skeleton.source_anchors.push(anchor.clone());
                }
                attached = true;
                break;
            }
        }

        if !attached {
            // 新骨架：从当前 predicate 起
            let s = RuleSkeleton::with_predicates(
                skeleton_id(anchor.source_kind, anchor.line, 1),
                vec![pred],
                Vec::new(),
            );
            skeletons.push(s);
        }
    }

    // ---- 3. 收集 unmapped notes（T10 完整 6 类）并归入对应骨架 ----
    let notes = collect_unmapped(facts, &sorted_preds);
    for note in notes {
        let note_kind = note.source_anchor.source_kind;
        let note_line = note.source_anchor.line;
        let note_path = note.source_anchor.file_path.clone();
        let note_col = note.source_anchor.col;
        let note_sheet = note.source_anchor.sheet.clone();
        let note_raw = note.source_anchor.raw_text.clone();

        let mut attached = false;
        for skeleton in skeletons.iter_mut() {
            let has_near_anchor = skeleton.source_anchors.iter().any(|a| {
                a.source_kind == note_kind
                    && a.file_path == note_path
                    && line_diff(a.line, note_line) <= grouping.sql_pixels
            });
            if has_near_anchor {
                skeleton.unmapped_notes.push(note.clone());
                attached = true;
                break;
            }
        }

        if !attached {
            // 附近没有骨架 → 建一个 empty 骨架，把 note 收下；不静默丢弃
            let sid = skeleton_id(note_kind, note_line, 0);
            let anchor = SourceAnchor {
                source_kind: note_kind,
                file_path: note_path,
                line: note_line,
                col: note_col,
                sheet: note_sheet,
                raw_text: note_raw,
            };
            let s = RuleSkeleton::empty(sid, vec![anchor], vec![note]);
            skeletons.push(s);
        }
    }

    // ---- 4. 末排序保证确定性 ----
    // 先按 source_anchors.first_line 与 source_kind 重生成 ID（保证
    // `{predicate_count:02}` 反映最终结果），再按 ID 字典序排。
    for skeleton in skeletons.iter_mut() {
        let (kind, first_line) = skeleton_first_anchor(skeleton);
        let count = if skeleton.is_empty {
            0
        } else {
            skeleton.predicate_count()
        };
        skeleton.skeleton_id = skeleton_id(kind, first_line, count);
    }
    skeletons.sort_by(|a, b| a.skeleton_id.cmp(&b.skeleton_id));
    skeletons
}

/// 取骨架的「代表 source_kind + 第一行行号」。空骨架也允许。
fn skeleton_first_anchor(skeleton: &RuleSkeleton) -> (SourceKind, u32) {
    if let Some(a) = skeleton.source_anchors.first() {
        (a.source_kind, a.line)
    } else {
        // 兜底：不期望走到这里（空骨架会有 anchor）；返回 (Sql, 0)
        (SourceKind::Sql, 0)
    }
}

/// 邻接阈值：按 source_kind 决定。
fn pixels_for(kind: SourceKind, grouping: &SkeletonGrouping) -> u32 {
    match kind {
        SourceKind::Excel => grouping.excel_pixels,
        SourceKind::Sql | SourceKind::Config => grouping.sql_pixels,
    }
}

/// 行列邻接差（始终为非负数）。
fn line_diff(a: u32, b: u32) -> u32 {
    if a > b {
        a - b
    } else {
        b - a
    }
}

/// Excel sheet 匹配：双 Excel 时检查 sheet 一致；其它 source_kind
/// 一律按 file_path 相等判断（由上层 source_kind + file_path 过滤）。
fn sheets_match(a: &SourceAnchor, b: &SourceAnchor) -> bool {
    match (&a.sheet, &b.sheet) {
        (Some(x), Some(y)) => x == y,
        (None, None) => true,
        _ => false,
    }
}

/// 骨架 ID：确定性格式。
fn skeleton_id(kind: SourceKind, first_line: u32, count: usize) -> String {
    format!("skel-{}-{:04}-{:02}", kind_snake(kind), first_line, count)
}

// ============================================================================
// T10：unmapped 收集（完整 6 类）
// ============================================================================

/// 谓词 IR 的「锚点键」（用于 AMBIGUOUS_PREDICATE 检测）。
///
/// 注意：`source_kind + file_path + line + col` 共同作为唯一定位；如果
/// `predicate_id` 阶段产出多条 IR 共享同一锚点（典型 '美罗培南' 同时
/// 命中 `DrugClass` 与 `Drug`），该锚点被视为 AMBIGUOUS。
fn anchor_key(a: &SourceAnchor) -> (SourceKind, PathBuf, u32, u32) {
    (a.source_kind, a.file_path.clone(), a.line, a.col)
}

/// 收集未映射说明（**T10 完整 6 类 + 兜底 OTHER**）。
///
/// **两类检测层**：
///
/// 1. **节点级**：逐条 UnifiedFact 检测
///    - SQL / Config：`raw_text` 是否含 `EXEC(...)` / `sp_executesql` /
///      `${...}` → `DYNAMIC_SQL`
///    - SQL / Config：`raw_text` 是否含 `xp_*` / `sp_OACreate` / `LoadLibrary` /
///      `.dll` 字面量 → `BLACKBOX_DLL`
///    - SQL / Config：`raw_text` 是否含未解析标识符（`???` / `legacy_*` /
///      `TODO`）且未被 predicate 命中 → `UNRESOLVED_IDENTIFIER`
///    - Excel：`is_formula=true` → `EXCEL_FORMULA`
///    - Excel：evidence 列（含 payer_doc / guideline_id 等）空值 →
///      `EMPTY_PAYER_DOC`
///
/// 2. **谓词级**：对 predicates 做锚点分组，若同锚点 ≥2 种 PredicateKind
///    → `AMBIGUOUS_PREDICATE`
///
/// 3. **文件级**：每个 SQL / Config 文件只读一次，若全文含动态 SQL
///    则给该文件**第一条 fact** 打 DynamicSql note（防止 SQL parser 将
///    `EXEC sp_executesql @sql` 切成多个节点而漏掉整段）。
///
/// **禁止 silently skip**：所有未命中 / 冲突节点必须产生 UnmappedNote
/// 或被关联到骨架。
pub fn collect_unmapped(facts: &[UnifiedFact], predicates: &[RulePredicateIR]) -> Vec<UnmappedNote> {
    let mut notes = Vec::new();

    // ---- 谓词级：AMBIGUOUS_PREDICATE 检测 ----
    //
    // 仅当**同一 raw_text** 同时命中 ≥2 种 PredicateKind 时，才视为
    // 真正的语义歧义（典型：'美罗培南' 既命中 DrugClass::Carbapenem 又
    // 命中 INN 表的 Drug）。
    //
    // 不使用「同锚点（file + line + col）」作为唯一键，因为：
    //   - SQL loader 通常把整个 WHERE 子句作为一个 SqlFact，raw_text
    //     含多个子字面量（如 CARBAPENEM + 副主任医师 + 1000 + iv）；
    //   - 这些子字面量分别命中 DrugClass / DoctorLevel / Dose / Route，
    //     但它们是规则的不同维度，**不属于歧义**；
    //   - 只有当同一**字面量**（即同一 raw_text 子串）同时触发多种语义时
    //     才进入 unmapped。
    let mut rawtext_to_kinds: HashMap<(SourceKind, PathBuf, u32, u32, String), HashSet<PredicateKind>> =
        HashMap::new();
    for pred in predicates {
        let key = (
            pred.evidence.source_kind,
            pred.evidence.file_path.clone(),
            pred.evidence.line,
            pred.evidence.col,
            pred.evidence.raw_text.clone(),
        );
        rawtext_to_kinds.entry(key).or_default().insert(pred.kind);
    }
    for (key, kinds) in rawtext_to_kinds {
        if kinds.len() >= 2 {
            // 同一 raw_text 同时命中多种 PredicateKind → 真正的语义歧义
            let (sk, fp, line, col, raw) = key;
            let kinds_list: Vec<String> = {
                let mut v: Vec<String> = kinds.iter().map(|k| k.as_snake().to_owned()).collect();
                v.sort();
                v
            };
            let hint = format!(
                "同一字面量同时命中多种谓词语义（{}），需语义层人工去重",
                kinds_list.join("+")
            );
            // hint ≥ 8 汉字：包含「同一字面量同时命中多种谓词语义」整段（已 ≥ 8 汉字）
            let anchor = SourceAnchor {
                source_kind: sk,
                file_path: fp,
                line,
                col,
                sheet: None,
                raw_text: raw,
            };
            notes.push(UnmappedNote::new(
                anchor,
                UnmappedReason::AmbiguousPredicate,
                hint,
            ));
        }
    }

    // ---- 节点级：逐条 UnifiedFact 检测 ----
    for fact in facts {
        let anchor = fact.source_anchor();

        match fact {
            UnifiedFact::Sql { sql_fact } => {
                if let Some(hint) = hint_if_dynamic_sql(&sql_fact.raw_text) {
                    notes.push(UnmappedNote::new(
                        anchor.clone(),
                        UnmappedReason::DynamicSql,
                        hint,
                    ));
                } else if let Some(hint) = hint_if_blackbox_dll(&sql_fact.raw_text) {
                    notes.push(UnmappedNote::new(
                        anchor.clone(),
                        UnmappedReason::BlackboxDll,
                        hint,
                    ));
                } else if let Some(hint) = hint_if_unresolved_identifier(&sql_fact.raw_text) {
                    notes.push(UnmappedNote::new(
                        anchor.clone(),
                        UnmappedReason::UnresolvedIdentifier,
                        hint,
                    ));
                }
            }
            UnifiedFact::Config { config_token } => {
                if let Some(hint) = hint_if_dynamic_sql(&config_token.raw_text) {
                    notes.push(UnmappedNote::new(
                        anchor.clone(),
                        UnmappedReason::DynamicSql,
                        hint,
                    ));
                } else if let Some(hint) = hint_if_blackbox_dll(&config_token.raw_text) {
                    notes.push(UnmappedNote::new(
                        anchor.clone(),
                        UnmappedReason::BlackboxDll,
                        hint,
                    ));
                } else if let Some(hint) = hint_if_unresolved_identifier(&config_token.raw_text) {
                    notes.push(UnmappedNote::new(
                        anchor.clone(),
                        UnmappedReason::UnresolvedIdentifier,
                        hint,
                    ));
                }
            }
            UnifiedFact::Excel {
                excel_cell,
                file_path: _,
            } => {
                if excel_cell.is_formula {
                    notes.push(UnmappedNote::new(
                        anchor.clone(),
                        UnmappedReason::ExcelFormula,
                        "Excel公式单元格无法静态解析为临床谓词".to_owned(),
                    ));
                } else if is_evidence_column(excel_cell.col_0based)
                    && is_empty_value(&excel_cell.value_kind, &excel_cell.value)
                {
                    notes.push(UnmappedNote::new(
                        anchor.clone(),
                        UnmappedReason::EmptyPayerDoc,
                        "医保支付文档列为空，需信息科或医保办人工补充".to_owned(),
                    ));
                }
            }
        }
    }

    // ---- 文件级动态 SQL 检测：对每个 SQL/Config 文件只读一次，给第一条
    // fact 打 DynamicSql note（若节点级没产生）。
    let mut seen_files: HashSet<PathBuf> = HashSet::new();
    let mut already_marked: HashSet<PathBuf> = notes
        .iter()
        .filter(|n| matches!(n.reason, UnmappedReason::DynamicSql))
        .map(|n| n.source_anchor.file_path.clone())
        .collect();
    for fact in facts {
        let anchor = fact.source_anchor();
        let kind = anchor.source_kind;
        if !matches!(kind, SourceKind::Sql | SourceKind::Config) {
            continue;
        }
        let path = anchor.file_path.clone();
        if already_marked.contains(&path) || !seen_files.insert(path.clone()) {
            continue;
        }
        if let Some(text) = read_file_lossy(&path) {
            if let Some(hint) = hint_if_dynamic_sql(&text) {
                notes.push(UnmappedNote::new(anchor.clone(), UnmappedReason::DynamicSql, hint));
                already_marked.insert(path);
            }
        }
    }

    // ---- 末排序：按 (source_kind, file_path, line, col, reason) 保证确定性 ----
    notes.sort_by(|a, b| {
        kind_ord(a.source_anchor.source_kind, b.source_anchor.source_kind)
            .then(a.source_anchor.file_path.cmp(&b.source_anchor.file_path))
            .then(a.source_anchor.line.cmp(&b.source_anchor.line))
            .then(a.source_anchor.col.cmp(&b.source_anchor.col))
            .then(a.reason.as_snake().cmp(b.reason.as_snake()))
    });
    notes
}

/// Excel evidence 列判定：列号 ≥ D（即 0-based 列 ≥ 3）即视为
/// evidence 列（含 guideline_id / payer_doc / approval_level /
/// evidence_level 等）。
///
/// MVP 阶段不解析真实列头（calamine 接口未保留表头行）；采用位置启发式
/// 减少漏检风险。T38 schema 校验阶段可改为读取表头行。
fn is_evidence_column(col_0based: u32) -> bool {
    col_0based >= 3
}

/// Excel 单元格是否为空（含 `ExcelValueKind::Empty` 或空字符串值）。
fn is_empty_value(kind: &crate::ingest::excel_loader::ExcelValueKind, value: &str) -> bool {
    use crate::ingest::excel_loader::ExcelValueKind;
    matches!(kind, ExcelValueKind::Empty) || value.trim().is_empty()
}

/// 读取文件内容（lossy UTF-8）；失败返回 None。
fn read_file_lossy(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(s) => Some(s),
        Err(_) => None,
    }
}

/// 动态 SQL 启发式：
/// - `EXEC\s*\(` / `EXECUTE\s*\(` / `sp_executesql`
/// - `${...}` 模板字符串（拼接语义）
///
/// 命中即返回 Some(hint_zh)；否则 None。
pub fn hint_if_dynamic_sql(raw: &str) -> Option<String> {
    let upper = raw.to_ascii_uppercase();
    if upper.contains("SP_EXECUTESQL") {
        return Some("使用sp_executesql动态SQL，反向迁移核无法静态分析".to_owned());
    }
    if upper.contains("EXEC(") || upper.contains("EXECUTE(") {
        return Some("使用EXEC()动态执行，反向迁移核无法静态分析".to_owned());
    }
    if raw.contains("${") && raw.contains('}') {
        return Some("使用${...}模板字符串拼接，反向迁移核无法静态分析".to_owned());
    }
    None
}

/// 黑盒 DLL 启发式：
/// - `xp_cmdshell` / `xp_dirtree` / `xp_reg*`（扩展存储过程）
/// - `sp_OACreate` / `sp_OAMethod`（OLE 自动化）
/// - `LoadLibrary` / `GetProcAddress`（Windows DLL 加载）
/// - `.dll` 字面量
///
/// 命中即返回 Some(hint_zh)；否则 None。
pub fn hint_if_blackbox_dll(raw: &str) -> Option<String> {
    let upper = raw.to_ascii_uppercase();
    if upper.contains("XP_CMDSHELL")
        || upper.contains("XP_DIRTREE")
        || upper.contains("XP_REG")
    {
        return Some("使用扩展存储过程xp_*，反向迁移核无法静态分析".to_owned());
    }
    if upper.contains("SP_OACREATE") || upper.contains("SP_OAMETHOD") {
        return Some("使用OLE自动化sp_OA*，反向迁移核无法静态分析".to_owned());
    }
    if upper.contains("LOADLIBRARY") || upper.contains("GETPROCADDRESS") {
        return Some("使用Windows DLL加载接口，反向迁移核无法静态分析".to_owned());
    }
    if upper.contains(".DLL") {
        return Some("含.dll字面量，可能为黑盒DLL调用，需信息科额外审计".to_owned());
    }
    None
}

/// 未解析标识符启发式：
/// - `???` / `TODO` / `FIXME` 等明显的未完成标记
/// - `legacy_*` / `_old_*` 等遗留字段
/// - 含未识别的命名空间前缀（如 `legacy_imp.*`）
///
/// 命中即返回 Some(hint_zh)；否则 None。
pub fn hint_if_unresolved_identifier(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("???") || trimmed.contains("TODO") || trimmed.contains("FIXME") {
        return Some("原文含未完成标记（??? / TODO / FIXME），无法静态解析".to_owned());
    }
    if trimmed.contains("legacy_") || trimmed.contains("_old_") || trimmed.contains("deprecated_") {
        return Some("原文含遗留标识符（legacy_ / _old_ / deprecated_），需信息科确认是否仍生效".to_owned());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::predicate::{DoseUnit, DoseValue, Route};
    use crate::domain::DrugClass;
    use crate::ingest::{
        config_loader::ConfigToken, config_loader::ConfigTokenKind, ExcelCell, ExcelValueKind,
        SqlFact, SqlFactKind,
    };

    fn sql_predicate(line: u32, col: u32) -> RulePredicateIR {
        let anchor = SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("sample.sql"),
            line,
            col,
            sheet: None,
            raw_text: "x".to_owned(),
        };
        RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor)
    }

    fn excel_predicate(line: u32, col: u32, sheet: &str) -> RulePredicateIR {
        let anchor = SourceAnchor {
            source_kind: SourceKind::Excel,
            file_path: PathBuf::from("rules.xlsx"),
            line,
            col,
            sheet: Some(sheet.to_owned()),
            raw_text: "x".to_owned(),
        };
        RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor)
    }

    // ---------------------------------------------------------------------
    // 内部启发式
    // ---------------------------------------------------------------------
    #[test]
    fn hint_if_dynamic_sql_handles_sp_executesql() {
        assert!(hint_if_dynamic_sql("EXEC sp_executesql @sql").is_some());
        assert!(hint_if_dynamic_sql("sp_executeSql N'@id INT'").is_some());
        assert!(hint_if_dynamic_sql("execute(@sql)").is_some());
        assert!(hint_if_dynamic_sql("EXECUTE(@sql)").is_some());
        assert!(hint_if_dynamic_sql("rules += `${col}`").is_some());
        assert!(hint_if_dynamic_sql("drug_class IN ('CARBAPENEM')").is_none());
        assert!(hint_if_dynamic_sql("if doctor_level == '副主任医师'").is_none());
    }

    #[test]
    fn hint_if_blackbox_dll_detects_xp_and_oa() {
        assert!(hint_if_blackbox_dll("EXEC xp_cmdshell 'whoami'").is_some());
        assert!(hint_if_blackbox_dll("EXEC xp_dirtree 'C:\\'").is_some());
        assert!(hint_if_blackbox_dll("EXEC xp_regread").is_some());
        assert!(hint_if_blackbox_dll("DECLARE @o INT; EXEC sp_OACreate").is_some());
        assert!(hint_if_blackbox_dll("LoadLibrary('antibi.dll')").is_some());
        assert!(hint_if_blackbox_dll("rules/lib/legacy_antibi.DLL").is_some());
        assert!(hint_if_blackbox_dll("drug_class IN ('CARBAPENEM')").is_none());
        assert!(hint_if_blackbox_dll("if doctor_level == '副主任医师'").is_none());
    }

    #[test]
    fn hint_if_unresolved_identifier_detects_markers() {
        assert!(hint_if_unresolved_identifier("legacy_imp_id = ???").is_some());
        assert!(hint_if_unresolved_identifier("// TODO: refactor later").is_some());
        assert!(hint_if_unresolved_identifier("# FIXME: legacy code").is_some());
        assert!(hint_if_unresolved_identifier("legacy_field = 'x'").is_some());
        assert!(hint_if_unresolved_identifier("_old_dose_value").is_some());
        assert!(hint_if_unresolved_identifier("deprecated_name").is_some());
        assert!(hint_if_unresolved_identifier("drug_class = 'CARBAPENEM'").is_none());
        assert!(hint_if_unresolved_identifier("").is_none());
    }

    #[test]
    fn hint_returns_chinese_text() {
        let h = hint_if_dynamic_sql("EXEC(@sql)").unwrap();
        assert!(h.chars().count() >= 8);
        assert!(h.contains("动态"));
    }

    #[test]
    fn pixels_for_returns_thresholds() {
        let g = SkeletonGrouping::default();
        assert_eq!(pixels_for(SourceKind::Sql, &g), 5);
        assert_eq!(pixels_for(SourceKind::Config, &g), 5);
        assert_eq!(pixels_for(SourceKind::Excel, &g), 3);
    }

    #[test]
    fn skeleton_id_is_deterministic_format() {
        assert_eq!(skeleton_id(SourceKind::Sql, 3, 2), "skel-sql-0003-02");
        assert_eq!(skeleton_id(SourceKind::Excel, 10, 1), "skel-excel-0010-01");
        assert_eq!(skeleton_id(SourceKind::Config, 99, 4), "skel-config-0099-04");
        assert_eq!(skeleton_id(SourceKind::Sql, 7, 0), "skel-sql-0007-00");
    }

    #[test]
    fn sheets_match_handles_excel_and_others() {
        let mut a = SourceAnchor {
            source_kind: SourceKind::Excel,
            file_path: PathBuf::from("a.xlsx"),
            line: 1,
            col: 1,
            sheet: Some("R".to_owned()),
            raw_text: "x".to_owned(),
        };
        let mut b = a.clone();
        b.sheet = Some("R".to_owned());
        assert!(sheets_match(&a, &b));

        b.sheet = Some("S".to_owned());
        assert!(!sheets_match(&a, &b));

        a.source_kind = SourceKind::Sql;
        a.sheet = None;
        b.source_kind = SourceKind::Sql;
        b.sheet = None;
        assert!(sheets_match(&a, &b));
    }

    // ---------------------------------------------------------------------
    // 聚合启发式
    // ---------------------------------------------------------------------
    #[test]
    fn groups_neighbors_into_one_skeleton() {
        // 3..7 一组（gap 5），13..15 一组（gap 5），gap=11 切分
        let preds = vec![
            sql_predicate(3, 1),
            sql_predicate(5, 1),
            sql_predicate(7, 1),
            sql_predicate(13, 1),
            sql_predicate(15, 1),
        ];
        let facts: Vec<UnifiedFact> = vec![];
        let groups = group_into_skeletons(preds, &facts);
        assert_eq!(groups.len(), 2);
        let sizes: Vec<usize> = groups.iter().map(|s| s.predicate_count()).collect();
        assert_eq!(sizes[0], 3);
        assert_eq!(sizes[1], 2);
        assert_eq!(groups[0].skeleton_id, "skel-sql-0003-03");
        assert_eq!(groups[1].skeleton_id, "skel-sql-0013-02");
    }

    #[test]
    fn gap_above_threshold_splits_skeleton() {
        // 行号 3 与 10 → gap 7 > 5 → 必须拆为两个骨架
        let preds = vec![sql_predicate(3, 1), sql_predicate(10, 1)];
        let groups = group_into_skeletons(preds, &Vec::new());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].predicate_count(), 1);
        assert_eq!(groups[1].predicate_count(), 1);
    }

    #[test]
    fn excel_groups_use_three_pixel_threshold() {
        // 同 sheet 内行号差 ≤3 一组；7..3 仍聚合（gap 4 → 拆）
        let preds = vec![
            excel_predicate(2, 0, "Rules"),
            excel_predicate(4, 0, "Rules"),
            excel_predicate(5, 0, "Rules"), // gap 1 → 仍聚合
            excel_predicate(8, 0, "Rules"), // gap 3 → 仍聚合（threshold = 3）
        ];
        let groups = group_into_skeletons(preds, &Vec::new());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].predicate_count(), 4);
    }

    #[test]
    fn excel_different_sheets_do_not_merge() {
        // 同 file 不同 sheet → 不聚合
        let preds = vec![
            excel_predicate(2, 0, "Rules_A"),
            excel_predicate(3, 0, "Rules_B"),
        ];
        let groups = group_into_skeletons(preds, &Vec::new());
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn different_source_kinds_do_not_merge() {
        let preds = vec![sql_predicate(3, 1), excel_predicate(3, 0, "R")];
        let groups = group_into_skeletons(preds, &Vec::new());
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn different_files_do_not_merge() {
        let mut p1 = sql_predicate(3, 1);
        p1.evidence.file_path = PathBuf::from("a.sql");
        let mut p2 = sql_predicate(4, 1);
        p2.evidence.file_path = PathBuf::from("b.sql");
        let groups = group_into_skeletons(vec![p1, p2], &Vec::new());
        assert_eq!(groups.len(), 2);
    }

    // ---------------------------------------------------------------------
    // unmapped detection
    // ---------------------------------------------------------------------
    #[test]
    fn dynamic_sql_fact_creates_unmapped_note_attached_to_nearby_skeleton() {
        let pred = sql_predicate(3, 1);
        let dynamic_fact = UnifiedFact::Sql {
            sql_fact: SqlFact {
                kind: SqlFactKind::FunctionCall,
                file_path: PathBuf::from("sample.sql"),
                start_line: 5,
                start_col: 1,
                end_line: 5,
                end_col: 26,
                raw_text: "EXEC sp_executesql @sql".to_owned(),
            },
        };
        let groups = group_into_skeletons(vec![pred], &[dynamic_fact]);
        // 应有 1 个骨架带 dynamic_sql unmapped note
        let has_dynamic_note = groups
            .iter()
            .any(|s| s.unmapped_notes.iter().any(|n| matches!(n.reason, UnmappedReason::DynamicSql)));
        assert!(has_dynamic_note);
        assert!(!groups.iter().any(|s| s.is_empty), "no empty skeleton needed when nearby skeleton exists");
    }

    #[test]
    fn excel_formula_fact_creates_unmapped_note() {
        let formula_fact = UnifiedFact::Excel {
            excel_cell: ExcelCell {
                sheet: "Rules".to_owned(),
                row_1based: 5,
                col_0based: 1,
                col_letter: "B".to_owned(),
                value: "=IF(AND(B2>=1000, C2>=3), \"special\", \"normal\")".to_owned(),
                value_kind: ExcelValueKind::String,
                is_formula: true,
                merged: false,
            },
            file_path: PathBuf::from("rules.xlsx"),
        };
        let groups = group_into_skeletons(Vec::new(), &[formula_fact]);
        // 至少 1 个骨架（empty）含 ExcelFormula note
        let any = groups
            .iter()
            .any(|s| s.unmapped_notes.iter().any(|n| matches!(n.reason, UnmappedReason::ExcelFormula)));
        assert!(any);
    }

    #[test]
    fn empty_predicates_can_still_produce_empty_skeleton_for_unmapped() {
        // 无 predicates，仅 Config 含动态 SQL → 应产出 empty 骨架 + note
        let dynamic_fact = UnifiedFact::Config {
            config_token: ConfigToken {
                kind: ConfigTokenKind::Comparison,
                file_path: PathBuf::from("rule.py"),
                start_line: 8,
                start_col: 1,
                end_line: 8,
                end_col: 12,
                raw_text: "EXEC(@sql)".to_owned(),
                literals: Vec::new(),
            },
        };
        let groups = group_into_skeletons(Vec::new(), &[dynamic_fact]);
        // 必有 1 个 empty 骨架 + unmapped_notes 非空
        let empty_with_note = groups
            .iter()
            .any(|s| s.is_empty && !s.unmapped_notes.is_empty());
        assert!(empty_with_note);
        // ID 应是 skel-config-0008-00
        let empty = groups.iter().find(|s| s.is_empty).unwrap();
        assert_eq!(empty.skeleton_id, "skel-config-0008-00");
    }

    // ---------------------------------------------------------------------
    // T10 新增：6 类完整覆盖
    // ---------------------------------------------------------------------
    #[test]
    fn blackbox_dll_fact_creates_unmapped_note() {
        let fact = UnifiedFact::Sql {
            sql_fact: SqlFact {
                kind: SqlFactKind::FunctionCall,
                file_path: PathBuf::from("antibi.sql"),
                start_line: 4,
                start_col: 1,
                end_line: 4,
                end_col: 22,
                raw_text: "EXEC xp_cmdshell 'whoami'".to_owned(),
            },
        };
        let notes = collect_unmapped(&[fact], &[]);
        assert!(
            notes
                .iter()
                .any(|n| matches!(n.reason, UnmappedReason::BlackboxDll)),
            "expected BlackboxDll unmapped note, got reasons: {:?}",
            notes.iter().map(|n| n.reason).collect::<Vec<_>>()
        );
    }

    #[test]
    fn ambiguous_predicate_same_anchor_emits_unmapped() {
        // 同一锚点：drug_class + drug 两条 IR → AMBIGUOUS
        let anchor = SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("carbapenem.sql"),
            line: 5,
            col: 1,
            sheet: None,
            raw_text: "美罗培南".to_owned(),
        };
        let preds = vec![
            RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor.clone()),
            RulePredicateIR::drug("美罗培南", anchor.clone()),
        ];
        let notes = collect_unmapped(&[], &preds);
        assert!(
            notes
                .iter()
                .any(|n| matches!(n.reason, UnmappedReason::AmbiguousPredicate)),
            "expected AmbiguousPredicate, got reasons: {:?}",
            notes.iter().map(|n| n.reason).collect::<Vec<_>>()
        );
        // hint 须含 '字面量'
        let amb = notes
            .iter()
            .find(|n| matches!(n.reason, UnmappedReason::AmbiguousPredicate))
            .unwrap();
        assert!(amb.hint_zh.chars().count() >= 8);
    }

    #[test]
    fn unresolved_identifier_in_config_emits_unmapped() {
        let fact = UnifiedFact::Config {
            config_token: ConfigToken {
                kind: ConfigTokenKind::Assignment,
                file_path: PathBuf::from("legacy_rule.py"),
                start_line: 12,
                start_col: 1,
                end_line: 12,
                end_col: 18,
                raw_text: "legacy_imp_id = ???".to_owned(),
                literals: Vec::new(),
            },
        };
        let notes = collect_unmapped(&[fact], &[]);
        assert!(
            notes
                .iter()
                .any(|n| matches!(n.reason, UnmappedReason::UnresolvedIdentifier)),
            "expected UnresolvedIdentifier, got reasons: {:?}",
            notes.iter().map(|n| n.reason).collect::<Vec<_>>()
        );
    }

    #[test]
    fn empty_payer_doc_in_excel_emits_unmapped() {
        let fact = UnifiedFact::Excel {
            excel_cell: ExcelCell {
                sheet: "Rules".to_owned(),
                row_1based: 7,
                col_0based: 4, // 列 E → evidence 列
                col_letter: "E".to_owned(),
                value: String::new(),
                value_kind: ExcelValueKind::Empty,
                is_formula: false,
                merged: false,
            },
            file_path: PathBuf::from("rules.xlsx"),
        };
        let notes = collect_unmapped(&[fact], &[]);
        assert!(
            notes
                .iter()
                .any(|n| matches!(n.reason, UnmappedReason::EmptyPayerDoc)),
            "expected EmptyPayerDoc, got reasons: {:?}",
            notes.iter().map(|n| n.reason).collect::<Vec<_>>()
        );
    }

    #[test]
    fn collect_unmapped_handles_all_six_categories() {
        // 一次性准备 6 类样本：动态 SQL / 黑盒 DLL / Excel 公式 /
        // AMBIGUOUS / UNRESOLVED / EMPTY_PAYER_DOC
        let dynamic_fact = UnifiedFact::Sql {
            sql_fact: SqlFact {
                kind: SqlFactKind::FunctionCall,
                file_path: PathBuf::from("dyn.sql"),
                start_line: 1,
                start_col: 1,
                end_line: 1,
                end_col: 20,
                raw_text: "EXEC sp_executesql @sql".to_owned(),
            },
        };
        let dll_fact = UnifiedFact::Sql {
            sql_fact: SqlFact {
                kind: SqlFactKind::FunctionCall,
                file_path: PathBuf::from("dll.sql"),
                start_line: 2,
                start_col: 1,
                end_line: 2,
                end_col: 18,
                raw_text: "EXEC xp_cmdshell 'ls'".to_owned(),
            },
        };
        let excel_formula_fact = UnifiedFact::Excel {
            excel_cell: ExcelCell {
                sheet: "Rules".to_owned(),
                row_1based: 3,
                col_0based: 0,
                col_letter: "A".to_owned(),
                value: "=IF(A2=1, 1, 0)".to_owned(),
                value_kind: ExcelValueKind::String,
                is_formula: true,
                merged: false,
            },
            file_path: PathBuf::from("rules.xlsx"),
        };
        let ambiguous_anchor = SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("amb.sql"),
            line: 4,
            col: 1,
            sheet: None,
            raw_text: "美罗培南".to_owned(),
        };
        let unresolved_fact = UnifiedFact::Config {
            config_token: ConfigToken {
                kind: ConfigTokenKind::Assignment,
                file_path: PathBuf::from("legacy.py"),
                start_line: 5,
                start_col: 1,
                end_line: 5,
                end_col: 14,
                raw_text: "legacy_x = ???".to_owned(),
                literals: Vec::new(),
            },
        };
        let empty_payer_fact = UnifiedFact::Excel {
            excel_cell: ExcelCell {
                sheet: "Rules".to_owned(),
                row_1based: 6,
                col_0based: 5, // F 列
                col_letter: "F".to_owned(),
                value: String::new(),
                value_kind: ExcelValueKind::Empty,
                is_formula: false,
                merged: false,
            },
            file_path: PathBuf::from("rules.xlsx"),
        };
        let preds = vec![
            RulePredicateIR::drug_class(DrugClass::Carbapenem, ambiguous_anchor.clone()),
            RulePredicateIR::drug("美罗培南", ambiguous_anchor.clone()),
        ];
        let notes = collect_unmapped(
            &[
                dynamic_fact,
                dll_fact,
                excel_formula_fact,
                unresolved_fact,
                empty_payer_fact,
            ],
            &preds,
        );
        let reasons: HashSet<UnmappedReason> = notes.iter().map(|n| n.reason).collect();
        assert!(reasons.contains(&UnmappedReason::DynamicSql));
        assert!(reasons.contains(&UnmappedReason::BlackboxDll));
        assert!(reasons.contains(&UnmappedReason::ExcelFormula));
        assert!(reasons.contains(&UnmappedReason::AmbiguousPredicate));
        assert!(reasons.contains(&UnmappedReason::UnresolvedIdentifier));
        assert!(reasons.contains(&UnmappedReason::EmptyPayerDoc));
    }

    #[test]
    fn all_unmapped_notes_have_zh_hint_at_least_8_chars() {
        let dynamic_fact = UnifiedFact::Sql {
            sql_fact: SqlFact {
                kind: SqlFactKind::FunctionCall,
                file_path: PathBuf::from("a.sql"),
                start_line: 1,
                start_col: 1,
                end_line: 1,
                end_col: 18,
                raw_text: "EXEC sp_executesql @sql".to_owned(),
            },
        };
        let dll_fact = UnifiedFact::Sql {
            sql_fact: SqlFact {
                kind: SqlFactKind::FunctionCall,
                file_path: PathBuf::from("b.sql"),
                start_line: 2,
                start_col: 1,
                end_line: 2,
                end_col: 14,
                raw_text: "EXEC xp_cmdshell".to_owned(),
            },
        };
        let excel_formula_fact = UnifiedFact::Excel {
            excel_cell: ExcelCell {
                sheet: "Rules".to_owned(),
                row_1based: 1,
                col_0based: 0,
                col_letter: "A".to_owned(),
                value: "=1+1".to_owned(),
                value_kind: ExcelValueKind::String,
                is_formula: true,
                merged: false,
            },
            file_path: PathBuf::from("rules.xlsx"),
        };
        let notes = collect_unmapped(&[dynamic_fact, dll_fact, excel_formula_fact], &[]);
        assert!(!notes.is_empty());
        for n in &notes {
            assert!(n.has_sufficient_hint(), "hint too short: {:?}", n.hint_zh);
            assert!(n.has_valid_anchor());
        }
    }

    // ---------------------------------------------------------------------
    // 确定性 / 边界
    // ---------------------------------------------------------------------
    #[test]
    fn grouping_is_deterministic() {
        let preds = vec![
            sql_predicate(7, 1),
            sql_predicate(3, 1),
            sql_predicate(11, 1),
            sql_predicate(5, 1),
        ];
        let g1 = group_into_skeletons(preds.clone(), &Vec::new());
        let g2 = group_into_skeletons(preds, &Vec::new());
        let ids1: Vec<String> = g1.iter().map(|s| s.skeleton_id.clone()).collect();
        let ids2: Vec<String> = g2.iter().map(|s| s.skeleton_id.clone()).collect();
        assert_eq!(ids1, ids2);
    }

    #[test]
    fn grouping_with_thresholds_uses_thresholds() {
        // 默认 SQL=5；若给出 sql_pixels=10 则 3..11 也合并为同一骨架
        let preds = vec![sql_predicate(3, 1), sql_predicate(11, 1)];
        let tight = group_into_skeletons_with(
            preds.clone(),
            &Vec::new(),
            SkeletonGrouping { sql_pixels: 5, excel_pixels: 3 },
        );
        assert_eq!(tight.len(), 2);
        let loose = group_into_skeletons_with(
            preds,
            &Vec::new(),
            SkeletonGrouping { sql_pixels: 10, excel_pixels: 3 },
        );
        assert_eq!(loose.len(), 1);
    }

    #[test]
    fn predicates_with_different_kinds_but_same_anchor_group() {
        // 多 kind 的 IR 在同一骨架内累积
        let anchor_a = SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("rules.sql"),
            line: 3,
            col: 1,
            sheet: None,
            raw_text: "x".to_owned(),
        };
        let anchor_b = SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("rules.sql"),
            line: 5,
            col: 1,
            sheet: None,
            raw_text: "y".to_owned(),
        };
        let p1 = RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor_a);
        let p2 = RulePredicateIR::dose(DoseValue::new(1000.0, DoseUnit::Mg), anchor_b.clone());
        let p3 = RulePredicateIR::route(Route::Iv, anchor_b);
        let groups = group_into_skeletons(vec![p1, p2, p3], &Vec::new());
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].predicate_count(), 3);
    }
}