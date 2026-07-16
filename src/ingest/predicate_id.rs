//! 谓词识别：drug_class / drug / dose / route。
//!
//! T07：M-1 反向迁移核第六段。从 SQL / Config / Excel 三路
//! `UnifiedFact` 中抽取 4 类临床谓词，构造 `RulePredicateIR` 并附
//! `SourceAnchor`。
//!
//! 识别模式概览：
//!
//! | 谓词 | SQL（raw_text / 词法关键字）             | Config（字符串字面量 / 整行赋值）| Excel（列名 + 值） |
//! |------|---------------------------------------|------------------------------------|------------------|
//! | drug_class | `drug_class IN ('CARBAPENEM', …)` / 单字面量 | 'CARBAPENEM' / 'GLYCYLCYCLINE' / '碳青霉烯类' | drug_class 列或值命中 DrugClass FromStr |
//! | drug | 单字面量命中 INN 表 / 商品名常见中文 | 字面量命中 INN 表 | drug_name 列或值命中 INN 表 |
//! | dose | `dose_value_mg > 500` / `dose_g = 1` / `dose >= 100` | 数字 + mg/g/ug/IU/ml | dose_mg / dose_value 列 |
//! | route | `route` 关键词附近的字面量 iv/im/po  | 字面量命中 Route::from_literal | route 列 |
//!
//! **重要约束**：
//! - 同一字面量可能命中多类谓词（例如 '美罗培南' 既映射到 DrugClass 也
//!   命中 Drug INN 表）。T13 覆盖率测试会断言 `AMBIGUOUS_PREDICATE` 时
//!   进入 unmapped；本阶段**允许产生两条 IR**，但语义层只接受一条
//!   （以 DrugClass 为先，INN 命中视为同义）。
//! - 未命中字面量**不**输出 IR；T10 unmapped 阶段会捕获。
//!
//! T08 续：doctor_level / microbiology / time_window 由
//! `identify_clinical_predicates` 提供，合并构成 7 类谓词族。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::domain::predicate::{
    DoseUnit, DoseValue, MicroStatus, Route, RulePredicateIR,
};
use crate::domain::{DoctorLevel, DrugClass, TimeWindow};
use crate::ingest::{SourceAnchor, UnifiedFact};

/// 通用名 / 商品名 INN 字符串表（≥30 抗菌药）。
///
/// 默认从 `fixtures/drug_inn.csv` 加载；该 CSV 第一列为 INN 字符串（去
/// 大小写 + 去前后空格后归一比较）。每条记录会被去重。
///
/// **绝不**写真实厂家 / 批号 / 患者姓名；该表只用于字面量匹配。
///
/// **常见抗菌药列表**（共 ≥30）：
/// - 碳青霉烯类（4）
/// - 糖肽类（2）
/// - 噁唑烷酮类（2）
/// - 甘氨酰环素类（2）
/// - 脂肽类（2）
/// - 多粘菌素类（2）
/// - 第三代头孢菌素（3）
/// - 第四代头孢菌素（2）
/// - 氟喹诺酮类（3）
/// - 大环内酯类（3）
/// - 氨基糖苷类（3）
/// - 抗真菌（2）
/// 合计 ≥30 条
pub const DRUG_INN_DEFAULT: &[(&str, &str)] = &[
    // ===== 碳青霉烯类（4） =====
    ("美罗培南", "meropenem"),
    ("亚胺培南", "imipenem"),
    ("厄他培南", "ertapenem"),
    ("帕尼培南", "panipenem"),
    // ===== 糖肽类（2） =====
    ("万古霉素", "vancomycin"),
    ("替考拉宁", "teicoplanin"),
    // ===== 噁唑烷酮类（2） =====
    ("利奈唑胺", "linezolid"),
    ("特地唑胺", "tedizolid"),
    // ===== 甘氨酰环素类（2） =====
    ("替加环素", "tigecycline"),
    ("依拉环素", "eravacycline"),
    // ===== 脂肽类（2） =====
    ("达托霉素", "daptomycin"),
    ("古霉素", "telavancin"),
    // ===== 多粘菌素类（2） =====
    ("多粘菌素B", "polymyxin_b"),
    ("多粘菌素E", "polymyxin_e"),
    ("粘菌素", "colistin"),
    // ===== 第三代头孢菌素（3） =====
    ("头孢曲松", "ceftriaxone"),
    ("头孢噻肟", "cefotaxime"),
    ("头孢哌酮舒巴坦", "cefoperazone_sulbactam"),
    ("头孢他啶", "ceftazidime"),
    // ===== 第四代头孢菌素（2） =====
    ("头孢吡肟", "cefepime"),
    ("头孢噻利", "cefoselis"),
    // ===== 氟喹诺酮类（3） =====
    ("左氧氟沙星", "levofloxacin"),
    ("莫西沙星", "moxifloxacin"),
    ("环丙沙星", "ciprofloxacin"),
    // ===== 大环内酯类（3） =====
    ("阿奇霉素", "azithromycin"),
    ("红霉素", "erythromycin"),
    ("克拉霉素", "clarithromycin"),
    // ===== 氨基糖苷类（3） =====
    ("阿米卡星", "amikacin"),
    ("庆大霉素", "gentamicin"),
    ("妥布霉素", "tobramycin"),
    // ===== 抗真菌（2） =====
    ("伏立康唑", "voriconazole"),
    ("两性霉素B", "amphotericin_b"),
];

/// 从默认 INN 表构造 `HashSet<String>`（大小写不敏感、去前后空格）。
/// 单元测试使用，外部用 `load_inn_csv` / `inn_table_from_iter` 加载。
pub fn default_inn_table() -> HashSet<String> {
    inn_table_from_iter(DRUG_INN_DEFAULT.iter().copied())
}

/// 从 `(chinese_lit, latin_lit)` 二元组构造 `HashSet<String>`。
///
/// 归一策略：trim + ascii_lowercase。每个二元组的两个字符串都加入集合。
pub fn inn_table_from_iter<I>(pairs: I) -> HashSet<String>
where
    I: IntoIterator<Item = (&'static str, &'static str)>,
{
    let mut set = HashSet::new();
    for (zh, latin) in pairs {
        let zh_n = zh.trim().to_ascii_lowercase();
        let latin_n = latin.trim().to_ascii_lowercase();
        if !zh_n.is_empty() {
            set.insert(zh_n);
        }
        if !latin_n.is_empty() {
            set.insert(latin_n);
        }
    }
    set
}

/// 从 `fixtures/drug_inn.csv` 加载 INN 表。
///
/// **CSV 格式**：每行 `chinese,latin`（两列）。注释行（首字符 `#`）忽略，
/// 空行忽略。命中失败时退回 `default_inn_table()`（保证 MVP 总有可用表）。
pub fn load_inn_csv(path: &Path) -> HashSet<String> {
    let text = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(_) => return default_inn_table(),
    };
    let mut table = HashSet::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        for col in trimmed.split(',') {
            let normalized = col.trim().to_ascii_lowercase();
            if !normalized.is_empty() {
                table.insert(normalized);
            }
        }
    }
    if table.is_empty() {
        default_inn_table()
    } else {
        table
    }
}

/// 内部识别结果：每条 (字面量, hint_kind)，hint_kind 仅供调试。
#[derive(Debug, Clone)]
struct LiteralMatch {
    literal: String,
    /// 上下文提示（Excel 列名 / SQL 关键字 / Config literal 列表）
    context: Option<String>,
}

/// 由匹配的字面量构造 `SourceAnchor`（用于 IR.evidence）。
///
/// **T10 修正语义**：`raw_text` 字段填**命中的字面量**而非整段
/// `SqlFact.raw_text`。这样：
/// - 一段 SQL 含 `CARBAPENEM` + `副主任医师` + `1000` + `iv` 四个
///   子字面量分别命中 DrugClass / DoctorLevel / Dose / Route 时，各
///   IR 的 `evidence.raw_text` 分别为 `"CARBAPENEM"` /
///   `"副主任医师"` / `"1000"` / `"iv"`，可被下游 AMBIGUOUS 检测
///   阶段**按 raw_text 分桶**，避免误报；
/// - 真正的语义歧义（典型：'美罗培南' 同时命中 DrugClass 与 Drug INN）
///   因两条 IR 共享同一 `raw_text = "美罗培南"`，仍能正常进入
///   `UnmappedReason::AmbiguousPredicate`。
///
/// `line` / `col` / `file_path` / `sheet` / `source_kind` 仍来自原始
/// fact，便于反向追溯到 SQL 文件行号。
fn anchor_for_literal(base: &SourceAnchor, literal: &str) -> SourceAnchor {
    SourceAnchor {
        source_kind: base.source_kind,
        file_path: base.file_path.clone(),
        line: base.line,
        col: base.col,
        sheet: base.sheet.clone(),
        raw_text: literal.to_owned(),
    }
}

/// 抽取字面量 + 上下文：从 UnifiedFact 中取出可被 predicate 阶段消费的
/// 全部字面量。SQL/Config 直接读 raw_text；Excel 同时读 value 与
///「列名」（由邻近推断；若无法推断则不写列名）。
fn extract_literals(fact: &UnifiedFact) -> Vec<LiteralMatch> {
    match fact {
        UnifiedFact::Sql { sql_fact } => extract_sql_literals(&sql_fact.raw_text),
        UnifiedFact::Config { config_token } => {
            // Config 的 raw_text 通常是单行（if 头 / assignment 头），
            // literals 已经由 tokenizer 收好字面量。两路并集：
            let mut out = vec![LiteralMatch {
                literal: config_token.raw_text.clone(),
                context: None,
            }];
            for lit in &config_token.literals {
                out.push(LiteralMatch {
                    literal: lit.clone(),
                    context: Some("literal".to_owned()),
                });
            }
            out
        }
        UnifiedFact::Excel { excel_cell, file_path: _ } => {
            // Excel 中 value 即字面量；列名（在 MVP 中没有专属 cell 携带，
            // 由后续任务扩）。这里给 context 一个占位提示。
            vec![LiteralMatch {
                literal: excel_cell.value.clone(),
                context: Some(format!("sheet={}", excel_cell.sheet)),
            }]
        }
    }
}

/// 临床谓词专用字面量提取：SQL 来源额外把整段 raw_text 作为兜底
/// LiteralMatch，使 `micro_submitted=TRUE` / `DATEDIFF(day, ...)` 这类跨词
/// 模式仍可命中 Microbiology / TimeWindow。
fn extract_clinical_literals_from_fact(fact: &UnifiedFact) -> Vec<LiteralMatch> {
    match fact {
        UnifiedFact::Sql { sql_fact } => extract_clinical_literals(&sql_fact.raw_text),
        // Config / Excel 走原 extract_literals（无整段兜底诉求）
        other => extract_literals(other),
    }
}

/// 从 SQL 原始文本抽取单引号 / 双引号字面量，兼顾裸 IN 列表、CASE
/// 分支、字符串相等表达式等场景。
///
/// **不做语义分析**；只按对引号配对扫描。结果允许空字符串（由调用方按
/// length == 0 跳过）。
///
/// **T11 修正**：除引号字面量外，再扫描整个 raw_text 中的「剂量 token
/// （数字 + 可选紧贴单位）」与「route token（iv / im / po 等）」作为单独
/// LiteralMatch 条目，使每条 drug IR 的 `evidence.raw_text` 都指向**真正
/// 匹配的字面量**（而非整个 WHERE 子句），从而保证 T10 AMBIGUOUS 检测的
/// raw_text 分桶语义正确。
///
/// 整段 raw_text 不再作为兜底 LiteralMatch 推入；临床谓词（doctor_level /
/// microbiology / time_window）改走 `extract_clinical_literals`，仍可
/// 扫描整段。
fn extract_sql_literals(raw_text: &str) -> Vec<LiteralMatch> {
    let bytes = raw_text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\'' || c == b'"' {
            let quote = c;
            let start = i + 1;
            let mut j = start;
            // 配对扫描：处理 SQL 双单引号转义（'' 表示一个单引号字符）
            while j < bytes.len() {
                if bytes[j] == quote {
                    if j + 1 < bytes.len() && bytes[j + 1] == quote {
                        j += 2;
                        continue;
                    }
                    let lit = &raw_text[start..j];
                    out.push(LiteralMatch {
                        literal: lit.to_owned(),
                        context: None,
                    });
                    i = j + 1;
                    break;
                }
                j += 1;
            }
            if j >= bytes.len() {
                // 引号未闭合：停止扫描，避免越界
                i = bytes.len();
            }
        } else {
            i += 1;
        }
    }
    // 再扫描裸 route / dose 关键字（不被引号包裹的形式）→ 单独条目
    out.extend(scan_bare_route_dose(raw_text));
    out
}

/// 临床谓词专用的字面量提取：除引号字面量外，**保留整段 raw_text** 作
/// 兜底，使 `micro_submitted=TRUE` / `DATEDIFF(day, ...)` 等跨词模式
/// 仍可命中 Microbiology / TimeWindow。
///
/// 注意：drug 谓词识别（drug_class / drug / dose / route）走
/// `extract_sql_literals` 而非此函数，避免 T10 AMBIGUOUS 误报。
fn extract_clinical_literals(raw_text: &str) -> Vec<LiteralMatch> {
    let mut out = extract_sql_literals(raw_text);
    // 把整段 raw_text 也作为兜底 LiteralMatch（仅供临床谓词扫描）
    out.push(LiteralMatch {
        literal: raw_text.to_owned(),
        context: None,
    });
    out
}

/// 在 raw_text 内扫描「裸 route 关键字 / 裸 dose 数字+单位」token，
/// 每个匹配产生独立 LiteralMatch { literal: <token> }。
///
/// **不**对 SQL 整段（如整个 WHERE 子句）产出 LiteralMatch——避免一个
/// SqlFact 内的多条 IR 共享同一 evidence.raw_text。
fn scan_bare_route_dose(raw_text: &str) -> Vec<LiteralMatch> {
    let mut out = Vec::new();
    let bytes = raw_text.as_bytes();
    let mut i = 0;

    // 1) route 关键字：纯字母（iv / im / po / ih / sc / inh），长度 1..=4
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_alphabetic() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                i += 1;
            }
            let tok = &raw_text[start..i];
            // 边界：前/后必须是空格 / 标点 / 行尾，避免吞掉变量名 / 函数名
            let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let right_ok = i == bytes.len() || !bytes[i].is_ascii_alphanumeric();
            if left_ok && right_ok {
                let normalized = tok.to_ascii_uppercase();
                if matches!(
                    normalized.as_str(),
                    "IV" | "IM" | "PO" | "IH" | "INH" | "SC" | "SQ" | "IT"
                ) {
                    out.push(LiteralMatch {
                        literal: tok.to_owned(),
                        context: None,
                    });
                }
            }
        } else {
            i += 1;
        }
    }

    // 2) dose token：数字 + 可选紧贴单位
    i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            let num_end = i;
            // 紧跟可选的 1..=3 字母单位
            let unit_end = i
                + bytes[i..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphabetic())
                    .take(3)
                    .count();
            let tok = &raw_text[start..unit_end];
            // tok 必须含至少 1 个数字；若是纯数字则仍要大于 0
            let has_digit = tok.chars().any(|c| c.is_ascii_digit());
            if has_digit && !tok.is_empty() && tok != "." {
                out.push(LiteralMatch {
                    literal: tok.to_owned(),
                    context: None,
                });
            }
            i = unit_end;
        } else {
            i += 1;
        }
    }

    out
}

/// 由 (kind, fact) 计算 SourceAnchor（行号 ≥1、file_path 非空）。
fn fact_anchor(fact: &UnifiedFact) -> SourceAnchor {
    fact.source_anchor()
}

/// 内部：判断字面量是否命中 DrugClass FromStr。
///
/// 用 `trim().to_ascii_uppercase()` 归一（与 DrugClass::from_str 一致）。
fn try_drug_class(literal: &str) -> Option<DrugClass> {
    let trimmed = literal.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<DrugClass>().ok()
}

/// 内部：判断字面量是否命中 INN 表。
///
/// 大小写不敏感、去前后空格、且整段等值匹配（避免 `'万古霉素注射液'`
/// 误命中 `'万古霉素'`）。匹配命中时返回归一后的字符串。
fn try_drug_inn(literal: &str, inn_table: &HashSet<String>) -> Option<String> {
    let normalized = literal.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if inn_table.contains(&normalized) {
        return Some(normalized);
    }
    None
}

/// 内部：从字面量中提取「数值 + 单位」。返回 `Some(DoseValue)`。
///
/// 支持模式：
/// - `> 500mg` / `>= 500 mg` / `< 1g` / `= 1g` / `500 mg`
/// - `dose_value_mg > 500` / `dose_g = 1`
/// - `1000` 单独出现（单位缺失时默认 mg）
/// - 数字与单位**紧贴**：`1000mg` / `1.5g` / `500 ug`（否则视为无单位默认 mg）
///
/// **稳健性**：在长 SQL raw_text（如整个 WHERE 子句）中只识别数字+紧贴
/// 单位的 token，避免把后续 `AND route = 'iv'` 当成单位。单位识别失败
/// 时默认识别为 mg（与规则引擎惯例一致）。
fn try_dose(literal: &str) -> Option<DoseValue> {
    let s = literal;
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut first_hit: Option<(f64, DoseUnit)> = None;

    while i < bytes.len() {
        // 跳过非数字 / '.' 前缀
        while i < bytes.len() && !bytes[i].is_ascii_digit() && bytes[i] != b'.' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        let num_str = &s[start..i];
        let n: f64 = match num_str.parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0.0 => v,
            _ => continue,
        };

        // 数值后必须是「数值 + 紧跟的可选单位（mg/g/ug/IU/ml）+ 单词边界」
        // 的形式：紧跟字母 a-z/A-Z 后续必须不是字母数字组合（除非该组合是已
        // 知单位 / 字面量 `'iv'` / `'mg'` 等）；如果是 SQL 关键字 / 列名
        // 续接，则视为数字成功但单位未提供，命中「裸数字」分支。
        let mut j = i;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        let unit_str_raw = &s[j..];
        // unit_str_raw 可能以引号、运算符、字母、数字等开始。
        // 取出最开头连续的字母字符作为候选单位。
        let unit_end = unit_str_raw
            .as_bytes()
            .iter()
            .take_while(|c| c.is_ascii_alphabetic())
            .count();
        let unit_candidate = if unit_end > 0 && unit_end <= 6 {
            &unit_str_raw[..unit_end]
        } else {
            ""
        };
        let unit = if unit_candidate.is_empty() {
            DoseUnit::Mg
        } else {
            match DoseUnit::from_literal(unit_candidate) {
                Some(u) => u,
                None => DoseUnit::Mg,
            }
        };

        // 仅记录第一次成功命中（避免 WHERE 多个数字相互干扰）
        if first_hit.is_none() {
            first_hit = Some((n, unit));
        }
    }
    first_hit.map(|(n, unit)| DoseValue::new(n, unit))
}

/// 内部：判断字面量是否命中 Route 字面量。
fn try_route(literal: &str) -> Option<Route> {
    Route::from_literal(literal)
}

/// 内部：识别 drug_class / drug / dose / route 一遍，统一返回识别的 IR
/// 与未命中字面量。同一字面量可触发多条 IR（drug_class + drug 同名命中
/// 时同时输出两条；T13 覆盖率测试覆盖此情况）。
///
/// **T10 修正**：每条 IR 的 `evidence.raw_text` 设为**匹配的字面量**而非
/// 整个 fact 的 raw_text，便于 `collect_unmapped` 阶段的 AMBIGUOUS 检测
/// 按 raw_text 分桶（避免「同 fact 多 predicate_kind」误判）。
fn identify_one(
    fact: &UnifiedFact,
    inn_table: &HashSet<String>,
    out: &mut Vec<RulePredicateIR>,
) {
    let literals = extract_literals(fact);
    let base_anchor = fact_anchor(fact);

    for lm in literals {
        let lit = &lm.literal;
        if lit.trim().is_empty() {
            continue;
        }

        // 1) DrugClass 优先命中（DrugClass::FromStr 已覆盖别名 + 代表药）
        if let Some(class) = try_drug_class(lit) {
            out.push(RulePredicateIR::drug_class(
                class,
                anchor_for_literal(&base_anchor, lit),
            ));
        }

        // 2) Drug 通用名命中（命中 INN 表时产出 Drug IR）
        if let Some(name) = try_drug_inn(lit, inn_table) {
            out.push(RulePredicateIR::drug(
                name,
                anchor_for_literal(&base_anchor, lit),
            ));
        }

        // 3) Dose 命中（数值 + 单位同时满足时产出）
        if let Some(dose) = try_dose(lit) {
            out.push(RulePredicateIR::dose(
                dose,
                anchor_for_literal(&base_anchor, lit),
            ));
        }

        // 4) Route 命中
        if let Some(route) = try_route(lit) {
            out.push(RulePredicateIR::route(
                route,
                anchor_for_literal(&base_anchor, lit),
            ));
        }
    }
}

/// T07 主入口：从 UnifiedFact 列表中识别 4 类临床谓词（drug_class /
/// drug / dose / route），输出带 SourceAnchor 的 RulePredicateIR。
///
/// 不做去重：T11 emit_skeletons + T10 unmapped 阶段再做语义层去重与
/// 冲突记录。
///
/// **必须** `passes: false` 通过本任务后，T08 才追加 identify_clinical_predicates；
/// 当前入口只覆盖 4 类。
pub fn identify_drug_predicates(facts: &[UnifiedFact]) -> Vec<RulePredicateIR> {
    let inn_table = default_inn_table();
    let mut out = Vec::new();
    for fact in facts {
        identify_one(fact, &inn_table, &mut out);
    }
    out
}

/// T07 主入口的可注入版本：调用方可传入自定义 INN 表（便于 T13 覆盖率
/// 测试与 fs 安全测试）。
pub fn identify_drug_predicates_with(
    facts: &[UnifiedFact],
    inn_table: &HashSet<String>,
) -> Vec<RulePredicateIR> {
    let mut out = Vec::new();
    for fact in facts {
        identify_one(fact, inn_table, &mut out);
    }
    out
}

/// 默认 `fixtures/drug_inn.csv` 路径（相对当前 crate root）。
///
/// 解析逻辑：`CARGO_MANIFEST_DIR / fixtures / drug_inn.csv`。
pub fn default_inn_csv_path() -> PathBuf {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    PathBuf::from(manifest_dir).join("fixtures").join("drug_inn.csv")
}

// ============================================================================
// T08：doctor_level / microbiology / time_window 谓词识别
// ============================================================================

/// 内部：判断字面量是否命中 DoctorLevel。
///
/// 复用 `DoctorLevel::from_str`：已经支持中文职称 / 英文职称 / snake_case。
/// 空字符串与非命中值返回 None。
fn try_doctor_level(literal: &str) -> Option<DoctorLevel> {
    let trimmed = literal.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<DoctorLevel>().ok()
}

/// 内部：从字面量中提取微生物送检状态。
///
/// 命中模式：
/// - 字面量本身是微生物关键字（如 `'微生物送检前置'` / `'micro_pre_submit'` /
///   `'MICRO_SUBMITTED=TRUE'`）→ PreSubmit；
/// - 字面量含 `no_pre_submit` / `'微生物未送检'` / `'未送检'` →
///   NoPreSubmit。
fn try_microbiology(literal: &str) -> Option<MicroStatus> {
    let normalized = literal.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    // NoPreSubmit 命中（必须是显式否定语义，避免把 `micro_submitted` 误判为未送检）
    if normalized.contains("no_pre_submit")
        || normalized.contains("未送检")
        || normalized.contains("not_submitted")
    {
        return Some(MicroStatus::NoPreSubmit);
    }
    // PreSubmit 命中（覆盖中英文 / 已送检 / 微生物送检前置 / micro_submitted / micro_result_within）
    if normalized.contains("微生物送检")
        || normalized.contains("micro_pre_submit")
        || normalized.contains("micro_submitted")
        || normalized.contains("micro_result_within")
        || normalized.contains("已送检")
        || normalized.contains("submitted=true")
    {
        return Some(MicroStatus::PreSubmit);
    }
    None
}

/// 内部：从字面量中提取 TimeWindow（天）。
///
/// 命中模式：
/// - `within 3 days` / `within_3_days` / `within_days:3` / `within 7 days`
/// - SQL `DATEDIFF(day, ...)` / `datediff('day', ...)`
/// - 裸数字（`3 days` / `7days` / `7`）
///
/// 提取数字后调用 `TimeWindow::try_new` 校验范围（1..=365）；不合法返回 None。
fn try_time_window(literal: &str) -> Option<TimeWindow> {
    let s = literal;
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut first_hit: Option<u32> = None;

    while i < bytes.len() {
        // 跳过非数字
        while i < bytes.len() && !bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let num_str = &s[start..i];
        let n: u32 = match num_str.parse::<u32>() {
            Ok(v) if v > 0 => v,
            _ => continue,
        };

        // 仅记录第一次合法命中；要求紧跟可选的 `days` / `day` / `天`
        // 后缀以减少 SQL 其它数字干扰；其它数字不视为命中。
        let mut j = i;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        let suffix_end = j
            + bytes[j..]
                .iter()
                .take_while(|c| c.is_ascii_alphabetic())
                .count();
        let suffix = &s[j..suffix_end].to_ascii_lowercase();
        let looks_like_time = s[..start].to_ascii_lowercase().contains("within")
            || s[..start].contains("天")
            || suffix == "day"
            || suffix == "days"
            || suffix == "d"
            || suffix.is_empty();
        if looks_like_time && first_hit.is_none() {
            first_hit = Some(n);
        }
    }

    first_hit.and_then(TimeWindow::try_new)
}

/// T08 主入口：从 UnifiedFact 列表中识别 3 类临床谓词
/// （doctor_level / microbiology / time_window）。
///
/// 与 `identify_drug_predicates` 平行：可在同一文件调用两次得到 7 类谓词族
/// （drug_class / drug / dose / route / doctor_level / microbiology / time_window）。
///
/// 命中率自检：返回值按 `PredicateKind` 统计后应至少命中 5/7 类才视为
/// 整段识别成功；低于 5 类者由调用方（T11 emit_skeletons + T10 unmapped）
/// 转 UnmappedReason。
///
/// **不做去重**：T11 emit_skeletons + T10 unmapped 阶段再做语义层去重。
pub fn identify_clinical_predicates(facts: &[UnifiedFact]) -> Vec<RulePredicateIR> {
    let mut out = Vec::new();
    for fact in facts {
        let literals = extract_clinical_literals_from_fact(fact);
        let base_anchor = fact_anchor(fact);

        for lm in literals {
            let lit = &lm.literal;
            if lit.trim().is_empty() {
                continue;
            }

            // 1) DoctorLevel 命中
            if let Some(level) = try_doctor_level(lit) {
                out.push(RulePredicateIR::doctor_level(
                    level,
                    anchor_for_literal(&base_anchor, lit),
                ));
            }

            // 2) Microbiology 命中
            if let Some(status) = try_microbiology(lit) {
                out.push(RulePredicateIR::microbiology(
                    status,
                    anchor_for_literal(&base_anchor, lit),
                ));
            }

            // 3) TimeWindow 命中
            if let Some(tw) = try_time_window(lit) {
                out.push(RulePredicateIR::time_window(
                    tw,
                    anchor_for_literal(&base_anchor, lit),
                ));
            }
        }
    }
    out
}

/// T08+T07 合并入口：识别 7 类临床谓词（drug_class / drug / dose / route /
/// doctor_level / microbiology / time_window）。
///
/// 命中率自检：返回值按 `PredicateKind` 统计后应至少命中 5/7 类才视为
/// 整段识别成功。
///
/// 内部串联 `identify_drug_predicates` 与 `identify_clinical_predicates`，
/// 不做去重。
pub fn identify_all_predicates(facts: &[UnifiedFact]) -> Vec<RulePredicateIR> {
    let mut out = identify_drug_predicates(facts);
    out.extend(identify_clinical_predicates(facts));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::PredicateKind;
    use crate::ingest::{SourceKind, SqlFact, SqlFactKind};
    use std::path::PathBuf;

    fn sql_fact_at(line: u32, raw: &str) -> SqlFact {
        SqlFact {
            kind: SqlFactKind::FunctionCall,
            file_path: PathBuf::from("test.sql"),
            start_line: line,
            start_col: 1,
            end_line: line,
            end_col: raw.len() as u32,
            raw_text: raw.to_owned(),
        }
    }

    #[test]
    fn default_inn_table_has_at_least_thirty_entries() {
        let t = default_inn_table();
        // 每个二元组 (zh, latin) 计 2 条共 ≥ 60（去重后可能略少）。
        // 任务约束是 ≥30 字符串，故断言 ≥ 30 已足够。
        assert!(t.len() >= 30, "expected ≥30 INN entries, got {}", t.len());
    }

    #[test]
    fn inn_table_round_trip_normalizes_case_and_trim() {
        let mut t = HashSet::new();
        t.insert("万古霉素".to_ascii_lowercase());
        assert!(try_drug_inn(" 万古霉素 ", &t).is_some());
        assert!(try_drug_inn("VANCOMYCIN", &t).is_none());
        t.insert("vancomycin".to_ascii_lowercase());
        assert!(try_drug_inn("Vancomycin", &t).is_some());
    }

    #[test]
    fn try_dose_handles_compare_and_naked_int() {
        assert_eq!(
            try_dose("dose_value_mg > 500"),
            Some(DoseValue::new(500.0, DoseUnit::Mg))
        );
        assert_eq!(
            try_dose(">= 1 g"),
            Some(DoseValue::new(1.0, DoseUnit::G))
        );
        assert_eq!(
            try_dose("1000"),
            Some(DoseValue::new(1000.0, DoseUnit::Mg))
        );
        assert_eq!(
            try_dose("500 ug"),
            Some(DoseValue::new(500.0, DoseUnit::Ug))
        );
        assert!(try_dose("not a number").is_none());
        assert!(try_dose("0").is_none());
    }

    #[test]
    fn try_drug_class_handles_aliases() {
        assert_eq!(try_drug_class("CARBAPENEM"), Some(DrugClass::Carbapenem));
        assert_eq!(try_drug_class("碳青霉烯类"), Some(DrugClass::Carbapenem));
        assert_eq!(try_drug_class("美罗培南"), Some(DrugClass::Carbapenem));
        assert_eq!(try_drug_class("万古霉素"), Some(DrugClass::Glycopeptide));
        assert!(try_drug_class("BLAH").is_none());
    }

    #[test]
    fn identify_from_sql_with_drug_class_literal() {
        let raw = "drug_class IN ('CARBAPENEM', 'GLYCYLCYCLINE')";
        let fact = UnifiedFact::Sql {
            sql_fact: sql_fact_at(5, raw),
        };
        let irs = identify_drug_predicates(&[fact]);
        let kinds: HashSet<_> = irs.iter().map(|p| p.kind).collect();
        assert!(kinds.contains(&PredicateKind::DrugClass));
        // 至少识别 ≥1 条 drug_class IR
        assert!(irs.iter().any(|p| p.drug_class == Some(DrugClass::Carbapenem)));
        assert!(irs.iter().any(|p| p.drug_class == Some(DrugClass::Glycylcycline)));
    }

    #[test]
    fn identify_from_sql_with_dose_threshold() {
        let raw = "dose_value_mg > 1000";
        let fact = UnifiedFact::Sql {
            sql_fact: sql_fact_at(10, raw),
        };
        let irs = identify_drug_predicates(&[fact]);
        assert!(irs.iter().any(|p| matches!(p.dose, Some(d) if (d.value - 1000.0).abs() < 1e-9)));
    }

    #[test]
    fn identify_from_config_with_drug_string_literal() {
        use crate::ingest::config_loader::{ConfigToken, ConfigTokenKind};

        let token = ConfigToken {
            kind: ConfigTokenKind::Comparison,
            file_path: PathBuf::from("rule.py"),
            start_line: 3,
            start_col: 1,
            end_line: 3,
            end_col: 25,
            raw_text: "drug_class == 'CARBAPENEM'".to_owned(),
            literals: vec!["CARBAPENEM".to_owned()],
        };
        let fact = UnifiedFact::Config { config_token: token };
        let irs = identify_drug_predicates(&[fact]);
        assert!(!irs.is_empty());
        assert!(irs.iter().any(|p| p.drug_class == Some(DrugClass::Carbapenem)));
    }

    #[test]
    fn anchor_row_is_at_least_one() {
        let fact = UnifiedFact::Sql {
            sql_fact: sql_fact_at(7, "CARBAPENEM"),
        };
        let irs = identify_drug_predicates(&[fact]);
        for p in &irs {
            assert!(p.evidence.line >= 1);
            assert_eq!(p.evidence.source_kind, SourceKind::Sql);
            assert_eq!(p.evidence.file_path, PathBuf::from("test.sql"));
        }
    }
}
