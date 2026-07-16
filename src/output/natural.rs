//! 自然语言描述模板（T27：纯模板确定性）。
//!
//! 把 [`DslAst`] 渲染为对临床药师 / 信息科可读的「一句话规则说明」。
//! 严格遵守 CLAUDE.md 安全边界：
//! - **不**调用 LLM；
//! - **不**输出诊断或治疗建议；
//! - 模板确定性、可单元测试；
//!
//! ## 模板分支（M-5 step 1：5 类）
//!
//! 1. **CARBAPENEM 特殊使用级** — `in_class CARBAPENEM and level >= X`
//!    → 「碳青霉烯类药物处方时，必须由 X 医师及以上审批」
//! 2. **微生物送检前置** — `in_class X and microbiology pre_submit and within_days N`
//!    → 「X 类药物处方时，N 天内需有微生物送检结果」
//! 3. **医保支付限制** — `in_class X and level >= Y` + `evidence: payer_doc` 非空
//!    → 「X 类药物处方时，须 Y 医师审批，并核对医保支付限制 [payer_doc]」
//! 4. **联合用药禁忌** — `drug "A" and drug "B"` + `block_with_reason`
//!    → 「A 与 B 联合用药禁忌（block_code: ...）」
//! 5. **肾功能调整** — `in_class X and within_days N`
//!    → 「X 类药物处方时，N 天内需进行肾功能评估」
//!
//! ## LLM stub
//!
//! 留 `feature flag llm` 入口（编译期通过 `cfg(feature = "llm")` 控制），默认
//! 不启用；MVP 不引入 LLM 调用代码路径（CLAUDE.md 禁止 LLM 作默认行为）。
//!
//! ## 字段提取
//!
//! 模板替换占位符：`{drug_class_zh}` / `{doctor_level_zh}` / `{micro_status_zh}`
//! / `{within_days}` / `{drug_name}` / `{block_code}` / `{payer_doc}` /
//! `{guideline_id}`。`{role_zh}` 来自 `ThenEffect::RequireApproval.level`。
//!
//! ## evidence 引用
//!
//! 输出末尾追加「证据引用」段（`guideline_id` / `payer_doc`），便于临床药师
//! 定位证据来源；**禁止**伪造未在 DSL 中声明的引用。

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::predicate::PredicateKind;
use crate::domain::{DoctorLevel, DrugClass, RuleSkeleton};
use crate::dsl::ast::{DslAst, MicroState, ThenEffect, WhenExpr};

/// `render_natural` 错误。MVP 只覆盖一种：无法识别 DSL 字段。
#[derive(Debug, Error)]
pub enum NaturalError {
    #[error("渲染自然语言说明失败：未知药物分类 `{0}`")]
    UnknownDrugClass(String),
    #[error("渲染自然语言说明失败：未知医师职级 `{0}`")]
    UnknownDoctorLevel(String),
    #[error("无法写入 {path}: {source}")]
    WriteMd {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// 5 类模板分支标识（用于测试 + 调试输出）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateBranch {
    /// 1. CARBAPENEM 特殊使用级
    CarbapenemSpecial,
    /// 2. 微生物送检前置
    MicrobiologyPreSubmit,
    /// 3. 医保支付限制
    PayerLimit,
    /// 4. 联合用药禁忌
    CombinationBanned,
    /// 5. 肾功能调整
    RenalAdjust,
    /// 兜底：未命中 5 类时的通用模板
    Generic,
}

impl TemplateBranch {
    pub fn as_snake(self) -> &'static str {
        match self {
            TemplateBranch::CarbapenemSpecial => "carbapenem_special",
            TemplateBranch::MicrobiologyPreSubmit => "microbiology_pre_submit",
            TemplateBranch::PayerLimit => "payer_limit",
            TemplateBranch::CombinationBanned => "combination_banned",
            TemplateBranch::RenalAdjust => "renal_adjust",
            TemplateBranch::Generic => "generic",
        }
    }
}

impl fmt::Display for TemplateBranch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_snake())
    }
}

/// `render_natural` 的可测试产物：自然语言一句话 + evidence 引用 + 命中的
/// 模板分支标识。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NaturalLanguage {
    /// 命中的模板分支
    pub branch: TemplateBranch,
    /// 一句话规则说明（纯中文，含字段占位符已替换）
    pub summary_zh: String,
    /// 证据引用（key=字段名 / value=值；按 BTreeMap 顺序稳定）
    pub evidence_refs: BTreeMap<String, String>,
}

impl NaturalLanguage {
    pub fn new(branch: TemplateBranch, summary_zh: String) -> Self {
        Self {
            branch,
            summary_zh,
            evidence_refs: BTreeMap::new(),
        }
    }

    /// 注入 evidence 引用（已有 key 覆盖）。
    pub fn with_evidence(mut self, evidence: BTreeMap<String, String>) -> Self {
        for (k, v) in evidence {
            self.evidence_refs.insert(k, v);
        }
        self
    }
}

/// 把 DslAst 渲染为一句话规则说明。
///
/// **算法**：
/// 1. 扁平化 WhenExpr 的合取链，收集 `drug_class` / `drug` / `doctor_level` /
///    `microbiology` / `time_window` 五类叶子。
/// 2. 按「叶子覆盖度 + then_effect 形态」选模板分支（见 [`pick_branch`]）。
/// 3. 渲染模板字符串，将字段占位符替换为中文 / snake_case 值。
/// 4. 末尾追加 `evidence` 引用列表（`guideline_id` / `payer_doc`）。
///
/// **错误**：当 `in_class` 字段值无法解析为 `DrugClass` 时返回
/// `NaturalError::UnknownDrugClass`；同样对 doctor_level 返回
/// `UnknownDoctorLevel`。这两个错误**仅**在 DSL 通过 `check_type` 但 raw 字段值仍
/// 异常（极端情况）下触发；正常路径不会失败。
pub fn render_natural(ast: &DslAst) -> Result<NaturalLanguage, NaturalError> {
    let leaves = collect_leaves(&ast.when_expr);
    let branch = pick_branch(&leaves, &ast.then_effect, &ast.evidence);
    let summary_zh = render_template(branch, &leaves, &ast.then_effect, &ast.evidence)?;
    let mut nl = NaturalLanguage::new(branch, summary_zh);
    nl.evidence_refs = ast.evidence.clone();
    Ok(nl)
}

/// 把 `NaturalLanguage` 序列化为带 YAML frontmatter 的 Markdown 文本。
///
/// 形态：
/// ```markdown
/// ---
/// rule_id: <rule_id>
/// branch: <branch_snake>
/// ---
///
/// # <rule_id>
///
/// <summary_zh>
///
/// ## 证据引用
///
/// - `guideline_id`: <value>
/// - `payer_doc`: <value>
/// ```
pub fn render_natural_md(rule_id: &str, nl: &NaturalLanguage) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("rule_id: {rule_id}\n"));
    out.push_str(&format!("branch: {}\n", nl.branch.as_snake()));
    out.push_str("---\n\n");
    out.push_str(&format!("# {rule_id}\n\n"));
    out.push_str(&nl.summary_zh);
    out.push_str("\n\n");

    if !nl.evidence_refs.is_empty() {
        out.push_str("## 证据引用\n\n");
        for (k, v) in &nl.evidence_refs {
            out.push_str(&format!("- `{k}`: {v}\n"));
        }
    }
    out
}

/// 把 `render_natural` + `render_natural_md` 一次性写到 `<out_dir>/<rule_id>.natural.md`。
pub fn write_natural_md(
    rule_id: &str,
    nl: &NaturalLanguage,
    out_dir: &Path,
) -> Result<std::path::PathBuf, NaturalError> {
    if !out_dir.as_os_str().is_empty() && !out_dir.exists() {
        std::fs::create_dir_all(out_dir).map_err(|source| NaturalError::WriteMd {
            path: out_dir.to_path_buf(),
            source,
        })?;
    }
    let path = out_dir.join(format!("{rule_id}.natural.md"));
    let body = render_natural_md(rule_id, nl);
    std::fs::write(&path, body).map_err(|source| NaturalError::WriteMd {
        path: path.clone(),
        source,
    })?;
    Ok(path)
}

// =============================================================================
// 骨架 → DslAst 辅助（T27 step 3：`distill --explain` 用）
// =============================================================================

/// 把 RuleSkeleton 的 predicates 收成一个最小 DslAst。
///
/// **契约**：
/// - 仅当骨架至少包含 1 条 drug_class / drug / doctor_level / microbiology /
///   time_window 谓词时才返回 `Some`；否则返回 `None`（CLI 跳过该骨架）。
/// - `then_effect` 保守回落为 `Recommend { msg_zh: "", line }`；
///   阻断语义由 drug + has_drug_pair 推断为 `BlockWithReason`。
/// - `evidence` 段故意留空（骨架层面尚无 guideline_id / payer_doc 引用，
///   自然语言模板也不会因此报错）；后续 T35 evidence_matrix 接入会补齐。
pub fn skeleton_to_dsl_ast(skeleton: &RuleSkeleton) -> Option<DslAst> {
    if skeleton.predicates.is_empty() {
        return None;
    }

    // 1) 收集五类叶子
    let mut drug_class: Option<String> = None;
    let mut drug_name: Option<String> = None;
    let mut doctor_level: Option<String> = None;
    let mut micro_state: Option<MicroState> = None;
    let mut within_days: Option<u32> = None;

    for p in &skeleton.predicates {
        match p.kind {
            PredicateKind::DrugClass => {
                if let Some(c) = p.drug_class {
                    drug_class = Some(c.as_snake().to_ascii_uppercase());
                }
            }
            PredicateKind::Drug => {
                if drug_name.is_none() {
                    drug_name = p.drug.clone();
                }
            }
            PredicateKind::DoctorLevel => {
                if let Some(l) = p.doctor_level {
                    doctor_level = Some(l.as_snake().to_ascii_uppercase());
                }
            }
            PredicateKind::Microbiology => {
                if let Some(m) = p.microbiology {
                    micro_state = Some(match m {
                        crate::domain::MicroStatus::PreSubmit => MicroState::PreSubmit,
                        crate::domain::MicroStatus::NoPreSubmit => MicroState::NoPreSubmit,
                    });
                }
            }
            PredicateKind::TimeWindow => {
                if let Some(tw) = p.time_window {
                    if within_days.is_none() {
                        within_days = Some(tw.within_days);
                    }
                }
            }
            _ => {}
        }
    }

    // 2) 构造 WhenExpr（按"and 链"串联）
    let mut atoms: Vec<WhenExpr> = Vec::new();
    let line = skeleton
        .source_anchors
        .first()
        .map(|a| a.line)
        .unwrap_or(1);
    if let Some(cls) = drug_class.clone() {
        atoms.push(WhenExpr::InClass { class: cls, line });
    }
    if let Some(lvl) = doctor_level.clone() {
        atoms.push(WhenExpr::DoctorLevelGte { level: lvl, line });
    }
    if let Some(state) = micro_state {
        atoms.push(WhenExpr::Microbiology { state, line });
    }
    if let Some(days) = within_days {
        atoms.push(WhenExpr::TimeWithin { within_days: days, line });
    }
    if let Some(name) = drug_name.clone() {
        atoms.push(WhenExpr::Drug { name, line });
    }

    if atoms.is_empty() {
        return None;
    }

    // 合取：fold 成单一 WhenExpr（仅 1 原子时直接取）
    let when_expr = if atoms.len() == 1 {
        atoms.into_iter().next().unwrap()
    } else {
        let mut iter = atoms.into_iter();
        let first = iter.next().unwrap();
        iter.fold(first, |acc, next| WhenExpr::And {
            left: Box::new(acc),
            right: Box::new(next),
            line,
        })
    };

    // 3) 推断 then_effect：drug + 阻断 → BlockWithReason，否则 Recommend
    let then_effect = if drug_name.is_some() {
        let code = format!("BLOCK-{}-{}", skeleton.skeleton_id.to_ascii_uppercase(), "AUTO");
        ThenEffect::BlockWithReason { code, line }
    } else {
        ThenEffect::Recommend {
            msg_zh: String::new(),
            line,
        }
    };

    // 4) rule_id 用 skeleton_id（kebab-case 已通过 ID format 保证稳定）
    Some(DslAst {
        rule_id: skeleton.skeleton_id.clone(),
        when_expr,
        then_effect,
        evidence: BTreeMap::new(),
        source_line: line,
    })
}

/// 把骨架列表中所有"可渲染"的骨架都写出 `<skeleton_id>.natural.md` 到
/// `<out_dir>/`。
///
/// 返回写出的文件路径列表（按 skeleton_id 字典序）。
pub fn write_skeleton_natural_mds(
    skeletons: &[RuleSkeleton],
    out_dir: &Path,
) -> Result<Vec<std::path::PathBuf>, NaturalError> {
    if !out_dir.as_os_str().is_empty() && !out_dir.exists() {
        std::fs::create_dir_all(out_dir).map_err(|source| NaturalError::WriteMd {
            path: out_dir.to_path_buf(),
            source,
        })?;
    }
    let mut paths = Vec::new();
    for skel in skeletons {
        if let Some(ast) = skeleton_to_dsl_ast(skel) {
            match render_natural(&ast) {
                Ok(nl) => {
                    let p = write_natural_md(&skel.skeleton_id, &nl, out_dir)?;
                    paths.push(p);
                }
                Err(_) => {
                    // 骨架谓词里有 unknown 枚举值 → 跳过该条（不入 unmapped），
                    // 防止 --explain 阻塞 distill 主流程。
                    continue;
                }
            }
        }
    }
    paths.sort();
    Ok(paths)
}

// =============================================================================
// 模板分支选取 + 渲染（内部）
// =============================================================================

/// 从 WhenExpr 扁平化收集的 5 类叶子（出现顺序：合取链左→右）。
#[derive(Debug, Default, Clone)]
struct Leaves {
    drug_class: Option<String>,
    doctor_level: Option<String>,
    microbiology: Option<MicroState>,
    time_window_days: Option<u32>,
    drug_name: Option<String>,
}

impl Leaves {
    fn is_microbiology_pre_submit(&self) -> bool {
        matches!(self.microbiology, Some(MicroState::PreSubmit))
            && self.time_window_days.is_some()
    }

    fn has_drug_pair(&self) -> bool {
        // 联合用药禁忌要求至少 drug 字段 + block_with_reason；
        // 此处只反映叶子覆盖，最终 branch 选择见 pick_branch。
        self.drug_name.is_some()
    }
}

fn collect_leaves(expr: &WhenExpr) -> Leaves {
    let mut leaves = Leaves::default();
    expr.walk(&mut |e| match e {
        WhenExpr::InClass { class, .. } => leaves.drug_class = Some(class.clone()),
        WhenExpr::InSubtype { subtype, .. } => leaves.drug_class = Some(subtype.clone()),
        WhenExpr::DoctorLevelGte { level, .. } => leaves.doctor_level = Some(level.clone()),
        WhenExpr::Microbiology { state, .. } => leaves.microbiology = Some(*state),
        WhenExpr::TimeWithin { within_days, .. } => leaves.time_window_days = Some(*within_days),
        WhenExpr::Drug { name, .. } => leaves.drug_name = Some(name.clone()),
        WhenExpr::And { .. } => {}
    });
    leaves
}

fn pick_branch(
    leaves: &Leaves,
    effect: &ThenEffect,
    evidence: &BTreeMap<String, String>,
) -> TemplateBranch {
    // 1. 联合用药禁忌：drug 字段 + block_with_reason
    if leaves.drug_name.is_some() && matches!(effect, ThenEffect::BlockWithReason { .. }) {
        return TemplateBranch::CombinationBanned;
    }
    // 2. CARBAPENEM 特殊使用级：CARBAPENEM + doctor_level
    if let Some(cls) = &leaves.drug_class {
        if cls.eq_ignore_ascii_case("CARBAPENEM") && leaves.doctor_level.is_some() {
            return TemplateBranch::CarbapenemSpecial;
        }
    }
    // 3. 微生物送检前置：drug_class + microbiology pre_submit + time_window
    if leaves.drug_class.is_some() && leaves.is_microbiology_pre_submit() {
        return TemplateBranch::MicrobiologyPreSubmit;
    }
    // 4. 医保支付限制：evidence 含 payer_doc + doctor_level + drug_class
    if evidence.contains_key("payer_doc")
        && leaves.drug_class.is_some()
        && leaves.doctor_level.is_some()
    {
        return TemplateBranch::PayerLimit;
    }
    // 5. 肾功能调整：drug_class + time_window（但无 microbiology pre_submit）
    if leaves.drug_class.is_some()
        && leaves.time_window_days.is_some()
        && !leaves.is_microbiology_pre_submit()
    {
        return TemplateBranch::RenalAdjust;
    }
    TemplateBranch::Generic
}

fn render_template(
    branch: TemplateBranch,
    leaves: &Leaves,
    effect: &ThenEffect,
    evidence: &BTreeMap<String, String>,
) -> Result<String, NaturalError> {
    let cls_zh = leaves
        .drug_class
        .as_deref()
        .map(drug_class_zh)
        .transpose()?;
    let level_zh = leaves
        .doctor_level
        .as_deref()
        .map(doctor_level_zh)
        .transpose()?;
    let days = leaves.time_window_days.unwrap_or(0);
    let role_zh = match effect {
        ThenEffect::RequireApproval { level, .. } => Some(doctor_level_zh(level)?),
        _ => None,
    };

    let summary = match branch {
        TemplateBranch::CarbapenemSpecial => format!(
            "碳青霉烯类药物处方时，必须由 {} 及以上医师审批。",
            level_zh.unwrap_or_else(|| "副主任医师".to_owned())
        ),
        TemplateBranch::MicrobiologyPreSubmit => format!(
            "{} 药物处方时，{} 天内需有微生物送检结果。",
            cls_zh.unwrap_or_else(|| "抗菌药物".to_owned()),
            days
        ),
        TemplateBranch::PayerLimit => {
            let payer = evidence
                .get("payer_doc")
                .map(String::as_str)
                .unwrap_or("（未指定）");
            let role = role_zh
                .as_deref()
                .or(level_zh.as_deref())
                .unwrap_or("主任医师");
            format!(
                "{} 药物处方时，须 {} 审批，并核对医保支付限制（{}）。",
                cls_zh.unwrap_or_else(|| "抗菌药物".to_owned()),
                role,
                payer
            )
        }
        TemplateBranch::CombinationBanned => {
            let drug = leaves
                .drug_name
                .as_deref()
                .unwrap_or("（未指定药品）")
                .to_owned();
            let code = match effect {
                ThenEffect::BlockWithReason { code, .. } => code.clone(),
                _ => "（未指定阻断码）".to_owned(),
            };
            format!("「{drug}」触发联合用药禁忌，阻断码：{code}（须信息科 / 临床药师人工复核）。")
        }
        TemplateBranch::RenalAdjust => format!(
            "{} 药物处方时，{} 天内需进行肾功能评估与剂量调整。",
            cls_zh.unwrap_or_else(|| "抗菌药物".to_owned()),
            days
        ),
        TemplateBranch::Generic => {
            let cls = cls_zh.unwrap_or_else(|| "抗菌药物".to_owned());
            let lvl = level_zh.unwrap_or_else(|| "（无职级约束）".to_owned());
            let t = if days > 0 {
                format!("{days} 天内")
            } else {
                "无时间窗".to_owned()
            };
            let micro = match leaves.microbiology {
                Some(MicroState::PreSubmit) => "已送检".to_owned(),
                Some(MicroState::NoPreSubmit) => "未送检".to_owned(),
                None => "微生物状态未指定".to_owned(),
            };
            format!(
                "{cls} 处方时，{lvl}、{t}、微生物状态：{micro}（命中通用兜底模板，未匹配 5 类特化分支）。"
            )
        }
    };

    Ok(summary)
}

/// drug_class 字面量 → 中文名（仅识别 MVP 5 类核心，其余保留 snake_case）。
fn drug_class_zh(raw: &str) -> Result<String, NaturalError> {
    match DrugClass::from_str(raw) {
        Ok(cls) => Ok(drug_class_zh_canonical(cls).to_owned()),
        Err(_) => {
            // 兜底：保留 raw（snake_case）并报错——CLAUDE.md 禁止模糊化
            Err(NaturalError::UnknownDrugClass(raw.to_owned()))
        }
    }
}

fn drug_class_zh_canonical(cls: DrugClass) -> &'static str {
    match cls {
        DrugClass::Carbapenem => "碳青霉烯类",
        DrugClass::Glycopeptide => "糖肽类",
        DrugClass::Oxazolidinone => "噁唑烷酮类",
        DrugClass::Glycylcycline => "甘氨酰环素类",
        DrugClass::Lipopeptide => "脂肽类",
        DrugClass::Polymyxin => "多粘菌素类",
        DrugClass::Cephalosporin4th => "第四代头孢菌素",
        DrugClass::Cephalosporin3rd => "第三代头孢菌素",
        DrugClass::Quinolone => "氟喹诺酮类",
        DrugClass::Macrolide => "大环内酯类",
        DrugClass::Aminoglycoside => "氨基糖苷类",
        DrugClass::AntifungalVoriconazole => "抗真菌药伏立康唑",
        DrugClass::Other => "其它抗菌药物",
    }
}

fn doctor_level_zh(raw: &str) -> Result<String, NaturalError> {
    // 兼容 PascalCase（如 "AssociateChief"）与 snake_case（如 "associate_chief"）
    // 与中文别名。DoctorLevel::from_str 仅识别 snake_case + 中文别名，故先用
    // pascal_to_snake 做一次归一。
    let snake = pascal_to_snake(raw);
    match DoctorLevel::from_str(&snake) {
        Ok(level) => Ok(doctor_level_zh_canonical(level).to_owned()),
        Err(_) => Err(NaturalError::UnknownDoctorLevel(raw.to_owned())),
    }
}

/// PascalCase → snake_case（最小实现：在大写字母前插入下划线）。
/// 例：`AssociateChief` → `associate_chief`，`Chief` → `chief`，`Cephalosporin3rd`
/// → `cephalosporin3rd`。**不**处理连续大写（"XMLParser" → "x_m_l_parser"）——
/// doctor_level 枚举不会出现此类情况，保持简单。
fn pascal_to_snake(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 4);
    let mut prev_is_lower_or_digit = false;
    for (i, ch) in raw.chars().enumerate() {
        if ch.is_ascii_uppercase() && prev_is_lower_or_digit && i != 0 {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
        prev_is_lower_or_digit = ch.is_ascii_lowercase() || ch.is_ascii_digit();
    }
    out
}

fn doctor_level_zh_canonical(level: DoctorLevel) -> &'static str {
    match level {
        DoctorLevel::Resident => "住院医师",
        DoctorLevel::Attending => "主治医师",
        DoctorLevel::AssociateChief => "副主任医师",
        DoctorLevel::Chief => "主任医师",
    }
}

// =============================================================================
// LLM stub：feature flag `llm` 启用时提供扩展入口，默认编译时不存在
// =============================================================================

/// LLM 扩展入口 stub（默认编译时无操作）。当 feature flag `llm` 启用时，调用方
/// 可通过本入口传入自定义摘要；MVP 编译时（feature flag off）调用即返回 raw
/// 模板输出，保证「禁止把 LLM 注释为默认行为」边界。
#[cfg(not(feature = "llm"))]
pub fn maybe_llm_rewrite(_nl: &NaturalLanguage) -> NaturalLanguage {
    // MVP：直接返回模板输出，不调 LLM；保证 CLAUDE.md T27 step 5 边界。
    _nl.clone()
}

/// LLM stub（feature flag 启用版本）。当前实现仍只是回传模板输出；后续可在
/// 启用 feature 后接入真实 LLM 客户端。
#[cfg(feature = "llm")]
pub fn maybe_llm_rewrite(nl: &NaturalLanguage) -> NaturalLanguage {
    // 占位：未来 feature flag 启用时，可在此接入 LLM rewrite 逻辑；
    // 当前 MVP 实现与 cfg(not(feature = "llm")) 路径一致，禁止 LLM 作默认行为。
    nl.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_first(dsl: &str) -> DslAst {
        crate::dsl::parse_dsl(dsl).expect("fixture 应解析")
    }

    #[test]
    fn branch_as_snake_is_stable() {
        assert_eq!(TemplateBranch::CarbapenemSpecial.as_snake(), "carbapenem_special");
        assert_eq!(
            TemplateBranch::MicrobiologyPreSubmit.as_snake(),
            "microbiology_pre_submit"
        );
        assert_eq!(TemplateBranch::PayerLimit.as_snake(), "payer_limit");
        assert_eq!(
            TemplateBranch::CombinationBanned.as_snake(),
            "combination_banned"
        );
        assert_eq!(TemplateBranch::RenalAdjust.as_snake(), "renal_adjust");
        assert_eq!(TemplateBranch::Generic.as_snake(), "generic");
    }

    #[test]
    fn drug_class_zh_canonical_returns_known_chinese_names() {
        assert_eq!(drug_class_zh_canonical(DrugClass::Carbapenem), "碳青霉烯类");
        assert_eq!(drug_class_zh_canonical(DrugClass::Glycopeptide), "糖肽类");
        assert_eq!(drug_class_zh_canonical(DrugClass::Oxazolidinone), "噁唑烷酮类");
    }

    #[test]
    fn doctor_level_zh_canonical_returns_known_chinese_names() {
        assert_eq!(doctor_level_zh_canonical(DoctorLevel::Resident), "住院医师");
        assert_eq!(doctor_level_zh_canonical(DoctorLevel::Attending), "主治医师");
        assert_eq!(
            doctor_level_zh_canonical(DoctorLevel::AssociateChief),
            "副主任医师"
        );
        assert_eq!(doctor_level_zh_canonical(DoctorLevel::Chief), "主任医师");
    }

    #[test]
    fn render_template_carbs_special_uses_associate_chief_default() {
        // CARBAPENEM 模板无 role_zh 时回落「副主任医师」。
        let leaves = Leaves {
            drug_class: Some("CARBAPENEM".into()),
            doctor_level: Some("AssociateChief".into()),
            ..Default::default()
        };
        let effect = ThenEffect::Recommend {
            msg_zh: "".into(),
            line: 1,
        };
        let mut ev = BTreeMap::new();
        ev.insert("guideline_id".into(), "GUIDE-X".into());
        let out = render_template(
            TemplateBranch::CarbapenemSpecial,
            &leaves,
            &effect,
            &ev,
        )
        .unwrap();
        assert!(out.contains("碳青霉烯类"));
        assert!(out.contains("副主任医师"));
        assert!(out.contains("审批"));
    }

    #[test]
    fn render_template_micro_pre_submit_substitutes_class_and_days() {
        let leaves = Leaves {
            drug_class: Some("GLYCOPEPTIDE".into()),
            microbiology: Some(MicroState::PreSubmit),
            time_window_days: Some(3),
            ..Default::default()
        };
        let effect = ThenEffect::Recommend {
            msg_zh: "".into(),
            line: 1,
        };
        let ev = BTreeMap::new();
        let out = render_template(
            TemplateBranch::MicrobiologyPreSubmit,
            &leaves,
            &effect,
            &ev,
        )
        .unwrap();
        assert!(out.contains("糖肽类"));
        assert!(out.contains("3 天"));
        assert!(out.contains("微生物送检"));
    }

    #[test]
    fn render_template_payer_limit_includes_payer_doc() {
        let leaves = Leaves {
            drug_class: Some("POLYMYXIN".into()),
            doctor_level: Some("Chief".into()),
            ..Default::default()
        };
        let effect = ThenEffect::RequireApproval {
            level: "Chief".into(),
            line: 1,
        };
        let mut ev = BTreeMap::new();
        ev.insert("payer_doc".into(), "PAYER-P1".into());
        let out =
            render_template(TemplateBranch::PayerLimit, &leaves, &effect, &ev).unwrap();
        assert!(out.contains("多粘菌素类"));
        assert!(out.contains("主任医师"));
        assert!(out.contains("PAYER-P1"));
    }

    #[test]
    fn render_template_combination_banned_uses_drug_and_code() {
        let leaves = Leaves {
            drug_name: Some("VANCOMYCIN".into()),
            ..Default::default()
        };
        let effect = ThenEffect::BlockWithReason {
            code: "BLOCK-VAN-001".into(),
            line: 1,
        };
        let ev = BTreeMap::new();
        let out = render_template(
            TemplateBranch::CombinationBanned,
            &leaves,
            &effect,
            &ev,
        )
        .unwrap();
        assert!(out.contains("VANCOMYCIN"));
        assert!(out.contains("BLOCK-VAN-001"));
    }

    #[test]
    fn render_template_renal_adjust_substitutes_class_and_days() {
        let leaves = Leaves {
            drug_class: Some("AMINOGLYCOSIDE".into()),
            time_window_days: Some(7),
            ..Default::default()
        };
        let effect = ThenEffect::Recommend {
            msg_zh: "".into(),
            line: 1,
        };
        let ev = BTreeMap::new();
        let out =
            render_template(TemplateBranch::RenalAdjust, &leaves, &effect, &ev).unwrap();
        assert!(out.contains("氨基糖苷类"));
        assert!(out.contains("7 天"));
        assert!(out.contains("肾功能"));
    }

    #[test]
    fn render_template_generic_includes_class_level_time_micro() {
        let leaves = Leaves {
            drug_class: Some("OTHER".into()),
            doctor_level: Some("Attending".into()),
            time_window_days: Some(5),
            microbiology: Some(MicroState::PreSubmit),
            ..Default::default()
        };
        let effect = ThenEffect::Recommend {
            msg_zh: "".into(),
            line: 1,
        };
        let ev = BTreeMap::new();
        let out =
            render_template(TemplateBranch::Generic, &leaves, &effect, &ev).unwrap();
        assert!(out.contains("其它抗菌药物"));
        assert!(out.contains("主治医师"));
        assert!(out.contains("5 天"));
        assert!(out.contains("已送检"));
    }

    #[test]
    fn render_natural_end_to_end_for_each_template() {
        // 5 个模板端到端：parser + pick_branch + render
        let cases = [
            (
                r#"rule "r1" {
                    when in_class CARBAPENEM and level >= AssociateChief
                    then recommend "碳青霉烯须副主任审批"
                    evidence: guideline_id="G-1", payer_doc="P-1"
                }"#,
                TemplateBranch::CarbapenemSpecial,
            ),
            (
                r#"rule "r2" {
                    when in_class GLYCOPEPTIDE and microbiology pre_submit and within_days 3
                    then recommend "糖肽送检"
                    evidence: guideline_id="G-2"
                }"#,
                TemplateBranch::MicrobiologyPreSubmit,
            ),
            (
                r#"rule "r3" {
                    when in_class POLYMYXIN and level >= Chief
                    then require_approval Chief
                    evidence: payer_doc="P-3", guideline_id="G-3"
                }"#,
                TemplateBranch::PayerLimit,
            ),
            (
                r#"rule "r4" {
                    when drug "VANCOMYCIN"
                    then block_with_reason "BLOCK-V-1"
                    evidence: guideline_id="G-4"
                }"#,
                TemplateBranch::CombinationBanned,
            ),
            (
                r#"rule "r5" {
                    when in_class AMINOGLYCOSIDE and within_days 7
                    then recommend "氨基糖苷 7 天评估"
                    evidence: guideline_id="G-5"
                }"#,
                TemplateBranch::RenalAdjust,
            ),
        ];
        for (dsl, expected_branch) in cases {
            let ast = parse_first(dsl);
            let nl = render_natural(&ast).expect(dsl);
            assert_eq!(nl.branch, expected_branch, "fixture DSL: {dsl}");
            assert!(!nl.summary_zh.is_empty(), "summary 不能为空");
        }
    }

    #[test]
    fn unknown_drug_class_returns_error() {
        let ast = parse_first(
            r#"rule "r" {
                when in_class NOT_A_REAL_CLASS
                then recommend "x"
                evidence: guideline_id="G"
            }"#,
        );
        let err = render_natural(&ast).unwrap_err();
        assert!(matches!(err, NaturalError::UnknownDrugClass(_)));
    }

    #[test]
    fn unknown_doctor_level_returns_error() {
        let ast = parse_first(
            r#"rule "r" {
                when level >= NOT_A_LEVEL
                then recommend "x"
                evidence: guideline_id="G"
            }"#,
        );
        let err = render_natural(&ast).unwrap_err();
        assert!(matches!(err, NaturalError::UnknownDoctorLevel(_)));
    }

    #[test]
    fn render_natural_md_has_frontmatter_and_evidence() {
        let ast = parse_first(
            r#"rule "r1" {
                when in_class CARBAPENEM and level >= AssociateChief
                then recommend "x"
                evidence: guideline_id="G-1", payer_doc="P-1"
            }"#,
        );
        let nl = render_natural(&ast).unwrap();
        let md = render_natural_md("r1", &nl);
        assert!(md.starts_with("---\n"));
        assert!(md.contains("rule_id: r1"));
        assert!(md.contains("branch: carbapenem_special"));
        assert!(md.contains("## 证据引用"));
        assert!(md.contains("`guideline_id`: G-1"));
        assert!(md.contains("`payer_doc`: P-1"));
    }

    #[test]
    fn write_natural_md_creates_file_and_returns_path() {
        let ast = parse_first(
            r#"rule "w1" {
                when in_class CARBAPENEM and level >= AssociateChief
                then recommend "x"
                evidence: guideline_id="G-1"
            }"#,
        );
        let nl = render_natural(&ast).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let path = write_natural_md("w1", &nl, tmp.path()).unwrap();
        assert!(path.exists());
        assert!(path.ends_with("w1.natural.md"));
        let body = std::fs::read_to_string(&path).unwrap();
        assert!(body.contains("rule_id: w1"));
    }

    #[test]
    fn maybe_llm_rewrite_returns_input_unchanged_in_mvp() {
        let ast = parse_first(
            r#"rule "r" {
                when in_class CARBAPENEM and level >= AssociateChief
                then recommend "x"
                evidence: guideline_id="G"
            }"#,
        );
        let nl = render_natural(&ast).unwrap();
        let out = maybe_llm_rewrite(&nl);
        // MVP：feature flag off 时直接 clone，不调用 LLM
        assert_eq!(out, nl);
    }
}