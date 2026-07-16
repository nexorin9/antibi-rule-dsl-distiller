//! README 自检（T32）。
//!
//! 覆盖：
//! - README 含「关注我们」区块（公众号关注链接）+ `qrcode.jpg` 引用；
//! - README 标题层级合规：H1 = 项目名 / H2 含中文 / 末段关注区块；
//! - README 链接到 NEWS_SEED 文档（`docs/NEWS_SEED_TRACEABILITY.md` 或 README 内 NEWS_SEED 段）；
//! - README 含「## 离线 demo」区块 + 30 秒跑通标语；
//! - README 含 4 个 NEWS_SEED 机制中文名（受限语法 / 确定性 validator / 域语言错误 / 系统信任源）；
//! - README 不含禁词（不出现「生成规则」/「AI 自动审批」/「智能审批」等夸大措辞）；
//! - README 不含 emoji 装饰（按 code-point 范围判定 4 字节 emoji 区段）。
//!
//! 与 `tests/docs_check.rs` 的 `docs/` 守护互补：本文档守护 README.md 自身。

use std::fs;
use std::path::{Path, PathBuf};

fn project_root() -> PathBuf {
    // CARGO_MANIFEST_DIR 由 cargo 注入为当前 crate 的根（antibi-rule-dsl-distiller/）
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn readme_path() -> PathBuf {
    project_root().join("README.md")
}

fn qrcode_path() -> PathBuf {
    project_root().join("qrcode.jpg")
}

fn read_readme() -> String {
    fs::read_to_string(readme_path()).unwrap_or_else(|e| panic!("read README.md: {e}"))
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
        (0x1F300..=0x1F5FF).contains(&cp)
            || (0x1F600..=0x1F64F).contains(&cp)
            || (0x1F680..=0x1F6FF).contains(&cp)
            || (0x1F900..=0x1F9FF).contains(&cp)
            || (0x1FA70..=0x1FAFF).contains(&cp)
            || (0x1F1E6..=0x1F1FF).contains(&cp)
    })
}

/// README 必含的 H2 区块（T32 任务要求固化）
const REQUIRED_H2_SECTIONS: &[&str] = &[
    "项目目标",
    "MVP 验收故事",
    "命令清单",
    "目录结构",
    "与 NEWS_SEED 机制对照",
    "离线 demo",
    "不做什么（明确边界）",
];

/// NEWS_SEED 4 机制中文名（与 `docs/NEWS_SEED_TRACEABILITY.md` 一致）
const NEWS_SEED_MECHANISMS_ZH: &[&str] = &[
    "受限语法",
    "确定性 validator",
    "域语言错误",
    "系统信任源",
];

/// NEWS_SEED 4 机制编号（M-S1..M-S4）
const NEWS_SEED_MECHANISM_CODES: &[&str] = &["M-S1", "M-S2", "M-S3", "M-S4"];

/// README 禁词：夸大 / 未验证能力的措辞（T32 任务明确禁用）
const FORBIDDEN_WORDS: &[&str] = &[
    // "生成规则" 暗含自动产出可执行规则的承诺，本工具只产出"抽取候选 / 编译 / 双签核草稿"
    "生成规则",
    // "AI 自动审批" / "智能审批" 暗含替代临床药师签核的承诺，违反边界
    "AI 自动审批",
    "智能审批",
    // 暗含自动判定的承诺
    "自动判读",
    "自动判定",
    // 暗含连接生产 HIS 的承诺
    "对接生产",
];

#[test]
fn readme_exists_and_non_empty() {
    let p = readme_path();
    assert!(p.exists(), "README.md 必须存在（项目子目录根）");
    let content = read_readme();
    assert!(
        !content.trim().is_empty(),
        "README.md 不允许为空文件（T1 + T32）"
    );
}

#[test]
fn readme_h1_is_project_name() {
    let content = read_readme();
    let first_line = content
        .lines()
        .next()
        .unwrap_or_else(|| panic!("README.md 不应为空"));
    assert!(
        first_line.starts_with("# "),
        "README.md 首行必须是 H1（以 `# ` 开头），实际首行: {first_line:?}"
    );
    let title = first_line.trim_start_matches("# ").trim();
    assert!(
        title.contains("antibi-rule-dsl-distiller"),
        "README.md H1 必须包含项目名，实际: {title:?}"
    );
}

#[test]
fn readme_contains_follow_block() {
    let content = read_readme();
    // 「关注我们」区块是 README 末尾强制保留的关注入口
    assert!(
        content.contains("## 关注我们"),
        "README.md 必须含「## 关注我们」区块（T1 任务强制保留；T32 守护）"
    );
    assert!(
        content.contains("欢迎扫码关注公众号"),
        "README.md 关注区块必须含引导语"
    );
    assert!(
        content.contains("qrcode.jpg"),
        "README.md 关注区块必须引用 qrcode.jpg"
    );
}

#[test]
fn qrcode_jpg_exists() {
    let p = qrcode_path();
    assert!(
        p.exists(),
        "qrcode.jpg 必须存在于项目子目录根（T1 任务复制 ../qrcode.jpg 落地）"
    );
    let meta = fs::metadata(&p).unwrap_or_else(|e| panic!("stat qrcode.jpg: {e}"));
    assert!(
        meta.len() > 0,
        "qrcode.jpg 不应为空文件"
    );
}

#[test]
fn readme_required_h2_sections() {
    let content = read_readme();
    for section in REQUIRED_H2_SECTIONS {
        let needle = format!("## {section}");
        assert!(
            content.contains(&needle),
            "README.md 必须含 H2 区块「## {section}」（T32 任务固化）"
        );
    }
}

#[test]
fn readme_offline_demo_section_30s_slogan() {
    let content = read_readme();
    // 「## 离线 demo」段必须出现 + 30 秒跑通标语
    assert!(
        content.contains("## 离线 demo"),
        "README.md 必须含「## 离线 demo」区块（T32 任务固化）"
    );
    assert!(
        content.contains("30 秒") || content.contains("30秒"),
        "README.md 离线 demo 区块必须含「30 秒」跑通标语"
    );
}

#[test]
fn readme_news_seed_link_and_mechanisms() {
    let content = read_readme();
    // 与 NEWS_SEED 机制对照段必须存在
    assert!(
        content.contains("## 与 NEWS_SEED 机制对照"),
        "README.md 必须含「## 与 NEWS_SEED 机制对照」段（T1 任务固化 + T32 守护）"
    );
    // 链接到 NEWS_SEED 详细文档
    assert!(
        content.contains("NEWS_SEED_TRACEABILITY.md")
            || content.contains("news-seed"),
        "README.md 应交叉引用 docs/NEWS_SEED_TRACEABILITY.md 或含 news-seed 链接"
    );
    // 4 个机制中文名全部出现
    for mech in NEWS_SEED_MECHANISMS_ZH {
        assert!(
            content.contains(mech),
            "README.md NEWS_SEED 段必须含机制中文名 {mech:?}"
        );
    }
    // 4 个机制编号
    for code in NEWS_SEED_MECHANISM_CODES {
        assert!(
            content.contains(code),
            "README.md NEWS_SEED 段必须含机制编号 {code}"
        );
    }
}

#[test]
fn readme_no_forbidden_exaggeration_words() {
    let content = read_readme();
    for bad in FORBIDDEN_WORDS {
        assert!(
            !content.contains(bad),
            "README.md 不应包含夸大 / 未验证能力的措辞 {bad:?}（T32 任务边界）"
        );
    }
}

#[test]
fn readme_no_emoji_decoration() {
    let content = read_readme();
    assert!(
        !contains_emoji(&content),
        "README.md 不应含 emoji 装饰（任务约束：标题层级与中文为主）"
    );
}

#[test]
fn readme_chinese_h1_and_h2_present() {
    let content = read_readme();
    // 双保险：除了 H1 是项目名（英文 + 连字符），第一个 H2 必须是中文
    let first_h2 = content
        .lines()
        .find(|l| l.starts_with("## "))
        .unwrap_or_else(|| panic!("README.md 应至少有一个 H2 行"));
    assert!(
        has_chinese(first_h2),
        "README.md 第一个 H2 必须含中文: {first_h2:?}"
    );
}