//! 文档自检（T30）。
//!
//! 覆盖：
//! - 每篇 docs 文件首行是 H1（以 `# ` 开头）；
//! - 每篇 docs 含中文标题（H1 行 ≥ 1 个汉字）；
//! - 每篇 docs 不含 emoji 装饰（按 code-point 范围判定 4 字节 emoji 区段）；
//! - 必含的 docs 文件齐全（INSTALL / CONTRACT / MODULES / NEWS_SEED_TRACEABILITY）；
//! - docs 不放生产接入步骤（不出现「生产 HIS」/「直连」/「调用医保接口」等措辞，仅允许
//!   「不连生产」/「不调用医保接口」等否定表达）；
//! - benchmark_template.md 与 demo.md 仍存在（T21 / T1 固化，不被覆盖）。

use std::fs;
use std::path::{Path, PathBuf};

fn docs_dir() -> PathBuf {
    // CARGO_MANIFEST_DIR 由 cargo 注入为当前 crate 的根
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs")
}

fn first_line(p: &Path) -> String {
    let content = fs::read_to_string(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
    content
        .lines()
        .next()
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn has_chinese(s: &str) -> bool {
    s.chars().any(|c| {
        // CJK Unified Ideographs (基本汉字) + 扩展 A 区
        matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
    })
}

fn contains_emoji(s: &str) -> bool {
    // 简易 emoji 检测：扫描 BMP 之外的字符以及常见 emoji 区段
    s.chars().any(|c| {
        let cp = c as u32;
        // Miscellaneous Symbols and Pictographs
        (0x1F300..=0x1F5FF).contains(&cp)
            // Emoticons
            || (0x1F600..=0x1F64F).contains(&cp)
            // Transport and Map
            || (0x1F680..=0x1F6FF).contains(&cp)
            // Supplemental Symbols and Pictographs
            || (0x1F900..=0x1F9FF).contains(&cp)
            // Symbols and Pictographs Extended-A
            || (0x1FA70..=0x1FAFF).contains(&cp)
            // Flags
            || (0x1F1E6..=0x1F1FF).contains(&cp)
    })
}

/// 必含的 docs 文件清单（T30 落地）
const REQUIRED_DOCS: &[&str] = &[
    "INSTALL.md",
    "CONTRACT.md",
    "MODULES.md",
    "NEWS_SEED_TRACEABILITY.md",
];

/// 须保留的旧 docs 文件（T1 / T21 / T30 共同保证不覆盖）
const KEPT_DOCS: &[&str] = &["demo.md", "benchmark_template.md"];

#[test]
fn all_required_docs_exist() {
    let dir = docs_dir();
    for name in REQUIRED_DOCS {
        let p = dir.join(name);
        assert!(
            p.exists(),
            "docs/{name} 必须存在（T30 任务强制落盘）"
        );
    }
}

#[test]
fn kept_docs_not_overwritten() {
    let dir = docs_dir();
    for name in KEPT_DOCS {
        let p = dir.join(name);
        assert!(
            p.exists(),
            "docs/{name} 必须保留（T1 / T21 旧文件，不允许被 T30 删除）"
        );
    }
}

#[test]
fn first_line_is_h1_with_chinese_title() {
    let dir = docs_dir();
    for name in REQUIRED_DOCS.iter().chain(KEPT_DOCS.iter()) {
        let p = dir.join(name);
        let first = first_line(&p);
        assert!(
            first.starts_with("# "),
            "docs/{name} 首行必须是 H1（以 `# ` 开头），实际首行: {first:?}"
        );
        let title = first.trim_start_matches("# ").trim();
        assert!(
            has_chinese(title),
            "docs/{name} H1 标题必须含中文，实际: {title:?}"
        );
    }
}

#[test]
fn no_emoji_decoration_in_any_doc() {
    let dir = docs_dir();
    for name in REQUIRED_DOCS.iter().chain(KEPT_DOCS.iter()) {
        let p = dir.join(name);
        let content = fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
        assert!(
            !contains_emoji(&content),
            "docs/{name} 不应含 emoji 装饰（任务约束：标题层级与中文为主）"
        );
    }
}

#[test]
fn docs_no_production_integration_steps() {
    // 文档禁止包含「生产接入」步骤；只允许否定表达（不连生产 / 不调用医保接口）
    let dir = docs_dir();
    let forbidden_patterns = [
        // 「生产 HIS / LIS / EMR 直连」是接入步骤；否定形态除外
        "直连生产",
        "写入生产",
        "下发到生产",
        "接入 HIS",
        "接入医保",
        "调用医保接口",
        "对接卫健委",
        // 「生产接入步骤」本身
        "生产接入步骤",
    ];
    for name in REQUIRED_DOCS {
        let p = dir.join(name);
        let content = fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
        for bad in forbidden_patterns {
            assert!(
                !content.contains(bad),
                "docs/{name} 不应包含生产接入措辞 {bad:?}（T30 边界：仅本地离线 + 脱敏 fixture）"
            );
        }
    }
}

#[test]
fn install_md_links_to_contract_and_modules() {
    // INSTALL.md 应在末尾引用 CONTRACT.md 与 MODULES.md，便于读者导航
    let dir = docs_dir();
    let install = fs::read_to_string(dir.join("INSTALL.md"))
        .unwrap_or_else(|e| panic!("read INSTALL.md: {e}"));
    assert!(
        install.contains("CONTRACT.md"),
        "INSTALL.md 应交叉引用 CONTRACT.md"
    );
    assert!(
        install.contains("MODULES.md") || install.contains("ERROR_CODES.md"),
        "INSTALL.md 应交叉引用 MODULES.md 或 ERROR_CODES.md 之一"
    );
}

#[test]
fn contract_md_documents_exit_codes_and_error_codes() {
    let dir = docs_dir();
    let contract = fs::read_to_string(dir.join("CONTRACT.md"))
        .unwrap_or_else(|e| panic!("read CONTRACT.md: {e}"));
    // 6 类退出码（0..5）
    for code in &["0", "1", "2", "3", "4", "5"] {
        assert!(
            contract.contains(&format!("| {code} |")) || contract.contains(&format!("退出码 {code}")),
            "CONTRACT.md 应列出退出码 {code}"
        );
    }
    // 6 条子命令
    for cmd in &["distill", "validate", "replay", "diff", "sign-off", "verify"] {
        assert!(
            contract.contains(cmd),
            "CONTRACT.md 应覆盖子命令 {cmd}"
        );
    }
    // DSL 错误码 6 类
    for code in &["DSL-E001", "DSL-E002", "DSL-E003", "DSL-E004", "DSL-E005", "DSL-E006"] {
        assert!(
            contract.contains(code),
            "CONTRACT.md 应覆盖 DSL 错误码 {code}"
        );
    }
}

#[test]
fn modules_md_covers_all_six_modules() {
    let dir = docs_dir();
    let modules = fs::read_to_string(dir.join("MODULES.md"))
        .unwrap_or_else(|e| panic!("read MODULES.md: {e}"));
    for m in &["M-1", "M-2", "M-3", "M-4", "M-5", "M-6"] {
        assert!(modules.contains(m), "MODULES.md 应覆盖模块 {m}");
    }
}

#[test]
fn news_seed_traceability_covers_four_mechanisms() {
    let dir = docs_dir();
    let trace = fs::read_to_string(dir.join("NEWS_SEED_TRACEABILITY.md"))
        .unwrap_or_else(|e| panic!("read NEWS_SEED_TRACEABILITY.md: {e}"));
    // 4 个 NEWS_SEED 机制
    for mech in &["M-S1", "M-S2", "M-S3", "M-S4"] {
        assert!(trace.contains(mech), "NEWS_SEED_TRACEABILITY.md 应覆盖机制 {mech}");
    }
    // 4 个机制中文名
    for zh in &["受限语法", "确定性 validator", "域语言错误", "系统信任源"] {
        assert!(
            trace.contains(zh),
            "NEWS_SEED_TRACEABILITY.md 应出现机制中文名 {zh}"
        );
    }
}

#[test]
fn chinese_title_present_in_h1_of_all_docs() {
    // 与 first_line_is_h1_with_chinese_title 互为冗余的双保险；防止第一行是空行后再用 `# xxx`
    let dir = docs_dir();
    for name in REQUIRED_DOCS.iter().chain(KEPT_DOCS.iter()) {
        let p = dir.join(name);
        let content = fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
        let first_h1 = content
            .lines()
            .find(|l| l.starts_with("# "))
            .unwrap_or_else(|| panic!("docs/{name} 应至少有一个 H1 行"));
        assert!(
            has_chinese(first_h1),
            "docs/{name} 第一个 H1 必须含中文: {first_h1:?}"
        );
    }
}