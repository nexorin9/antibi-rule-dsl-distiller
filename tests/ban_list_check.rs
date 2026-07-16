//! Ban-list 自检（T33 · M-5 输出与 CLI 第一段 / 全链路回归）。
//!
//! **目的**：守护本项目不滑入「近期 memory 反复出现的几类模板」——
//! 这些模板在邻近 round 中已被显式 ban，但仍可能在不经意间以新包装
//! 重新出现。本测试以「注释形式 + 源码扫描」双锁，确保核心
//! src/、tests/、docs/ 都不含 ban-list 关键词或其紧凑变体。
//!
//! **为什么需要这个文件**：
//! - 邻近 round 出现的模板（详见 docs/RELEASE_NOTES.md）：
//!   * 投诉文本分类（patient complaints → category → KPI）
//!   * BM25 / 向量检索证据清单（embedding 检索 + 长报告）
//!   * 医保财务差异台账（结算 vs HIS 财务对账台账）
//!   * 日志→LLM→分类（接口报错日志送 LLM 输出诊断）
//!   * CSV→规则→静态 HTML（脚本读 CSV 出报表 HTML）
//! - 这些模板与本项目接缝不同：本项目是「硬编码抗菌药物规则 → DSL
//!   受限语法 + 确定性 validator」，主路径**不调 LLM**，输出
//!   **不是** 静态 HTML 也不是「证据清单」。
//!
//! **策略**：
//! 1. 把 5 条 ban 模式的「核心关键词」列在 `BANNED_PATTERNS`；
//! 2. 扫描 `src/`、`tests/`、`docs/` 下的所有 `.rs` / `.md` 文件；
//! 3. 命中即 fail 并打印具体文件 + 行号，便于定位；
//! 4. 本文件**自身**允许出现 ban 关键词（用注释记录规则），
//!    扫描时跳过本文件以避免自指 false positive。

use std::fs;
use std::path::{Path, PathBuf};

const SKIP_SELF: &str = "tests/ban_list_check.rs";
const SKIP_FILES: &[&str] = &[
    // 本文件本体声明 ban 关键词，必须允许
    "tests/ban_list_check.rs",
    // docs/RELEASE_NOTES.md 是 ban-list 的说明文档，列出每条 ban
    // 模式的「关键词 + 接缝区别」，必然出现 ban 关键词
    "docs/RELEASE_NOTES.md",
    // tests/smoke_e2e.rs 端到端测试中可能引用 ban 关键词作为反向断言
    "tests/smoke_e2e.rs",
];

/// 5 条 ban 模式的核心关键词清单（T33 step 3 明确要求覆盖）
///
/// 每条 ban 都附「为何与本项目接缝不同」一行注释，便于后人 review。
const BANNED_PATTERNS: &[BannedPattern] = &[
    BannedPattern {
        key: "complaint_classification",
        markers: &["投诉文本分类", "患者投诉分类", "complaint_classification"],
        reason: "本项目不走「投诉文本 → LLM 分类 → KPI」路径",
    },
    BannedPattern {
        key: "bm25_vector_evidence",
        markers: &["BM25 证据清单", "向量证据清单", "embedding 证据清单", "BM25 evidence list"],
        reason: "本项目不走 embedding / BM25 检索 + 长报告输出",
    },
    BannedPattern {
        key: "insurance_diff_ledger",
        markers: &["医保财务差异台账", "结算差异台账", "对账差异台账"],
        reason: "本项目是规则反向蒸馏，不出医保财务差异台账",
    },
    BannedPattern {
        key: "log_to_llm_to_report",
        markers: &["日志→LLM→分类", "接口日志 LLM 分类", "log LLM classify"],
        reason: "本项目用确定性谓词识别，不走「日志 → LLM → 长报告」",
    },
    BannedPattern {
        key: "csv_to_static_html",
        markers: &["CSV→规则→静态 HTML", "CSV 转静态 HTML", "csv to static html"],
        reason: "本项目输出 JSON / Markdown / DSL 文件，不出静态 HTML",
    },
];

struct BannedPattern {
    key: &'static str,
    markers: &'static [&'static str],
    reason: &'static str,
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn scan_roots() -> Vec<PathBuf> {
    let root = project_root();
    vec![root.join("src"), root.join("tests"), root.join("docs")]
}

fn should_skip(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.contains(SKIP_SELF) {
        return true;
    }
    for skip in SKIP_FILES {
        if s.contains(skip) {
            return true;
        }
    }
    false
}

/// 判断一行是否为注释（Rust doc 注释 `///` / `//!`、模块注释、Markdown
/// 标题 / 列表项）。注释中提及 ban 关键词是「说明 / 守护」而非「实现」，
/// 不应触发 fail。
fn is_comment_line(ext: &str, line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("///")
        || trimmed.starts_with("//!")
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with('*')
    {
        return true;
    }
    if ext == "md" {
        // Markdown 标题 / 列表项 / 引用 / 表格行 / 分隔线
        if trimmed.starts_with('#')
            || trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed.starts_with("| ")
            || trimmed.starts_with("> ")
            || trimmed.starts_with("---")
            || trimmed.starts_with("```")
        {
            return true;
        }
    }
    false
}

fn collect_text_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            out.extend(collect_text_files(&p));
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            if ext == "rs" || ext == "md" {
                out.push(p);
            }
        }
    }
    out
}

fn scan_one_file(path: &Path, body: &str) -> Vec<(String, String, String)> {
    // 返回 (key, marker, line_preview) 命中列表
    let mut hits = Vec::new();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    for (idx, line) in body.lines().enumerate() {
        if is_comment_line(ext, line) {
            continue;
        }
        for pat in BANNED_PATTERNS {
            for marker in pat.markers {
                if line.contains(marker) {
                    let preview: String = line.chars().take(80).collect();
                    hits.push((
                        pat.key.to_string(),
                        marker.to_string(),
                        format!("L{}: {}", idx + 1, preview),
                    ));
                }
            }
        }
    }
    hits
}

#[test]
fn no_banned_patterns_in_src_tests_docs() {
    let roots = scan_roots();
    let mut all_hits: Vec<(PathBuf, String, String, String)> = Vec::new();
    for root in &roots {
        if !root.exists() {
            continue;
        }
        for f in collect_text_files(root) {
            if should_skip(&f) {
                continue;
            }
            let Ok(body) = fs::read_to_string(&f) else {
                continue;
            };
            for (key, marker, preview) in scan_one_file(&f, &body) {
                all_hits.push((f.clone(), key, marker, preview));
            }
        }
    }
    if !all_hits.is_empty() {
        let mut msg = String::from("ban-list 自检失败：源码 / 测试 / 文档内命中以下被禁止的模板关键词\n");
        for (path, key, marker, preview) in &all_hits {
            msg.push_str(&format!(
                "  - 文件: {}\n    ban: {}\n    marker: {}\n    {}\n",
                path.display(),
                key,
                marker,
                preview
            ));
        }
        msg.push_str("\n详见 docs/RELEASE_NOTES.md 「Ban-list 自检」段。\n");
        panic!("{msg}");
    }
}

#[test]
fn llm_feature_flag_stays_off_in_default_build() {
    // T33 step 6 守护：Cargo.toml 的 default features 不能启用任何 LLM
    // 相关 feature flag；feature flag off 时编译必须通过（即默认编译）。
    let cargo_toml = project_root().join("Cargo.toml");
    assert!(cargo_toml.is_file(), "Cargo.toml 必须存在");
    let body = fs::read_to_string(&cargo_toml).expect("读 Cargo.toml");
    let default_block = body
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("default"))
        .take_while(|l| !l.trim_start().starts_with("[features]"))
        .collect::<Vec<_>>()
        .join("\n");
    // 必须显式声明 default = []（不允许 default = ["full"] 等）
    assert!(
        default_block.contains("default = []"),
        "Cargo.toml 必须显式声明 default = []，当前 default 段：\n{}",
        default_block
    );
    // 不得引入 LLM 依赖（langchain_openai / openai / anthropic_sdk /
    // reqwest 在源码被注释提示但实际 Cargo.toml 不锁这些依赖）
    let forbidden_deps = ["openai", "anthropic", "langchain", "reqwest"];
    for dep in forbidden_deps {
        assert!(
            !body.contains(dep),
            "Cargo.toml 不得引入 LLM / 网络依赖 {dep}"
        );
    }
}

#[test]
fn src_natural_does_not_call_llm_by_default() {
    // 守护 output::natural.rs 的 LLM stub 在 default build 下不展开
    // （cfg(feature = "llm") 标注）。README/CONTRACT 措辞不夸大。
    let natural_rs = project_root().join("src/output/natural.rs");
    if !natural_rs.is_file() {
        return; // 文件不存在时跳过（极端防御）
    }
    let body = fs::read_to_string(&natural_rs).expect("读 natural.rs");
    // 必须有 cfg(not(feature = "llm")) 守门
    assert!(
        body.contains("cfg(not(feature = \"llm\"))"),
        "natural.rs 必须有 cfg(not(feature = \"llm\")) 守门"
    );
    // 默认实现必须直接返回模板输出，不调用任何远端
    let lower = body.to_ascii_lowercase();
    assert!(
        !lower.contains("reqwest"),
        "natural.rs 默认实现不得引入 reqwest"
    );
    assert!(
        !lower.contains("http::request"),
        "natural.rs 默认实现不得构造 HTTP 请求"
    );
}