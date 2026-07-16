//! 配置层集成测试（T29）。
//!
//! 覆盖：
//! - 缺 config 文件时不 panic，回落 [`Config::default`]；
//! - 空文件 / 注释-only 文件回落默认；
//! - 部分字段 toml 文件按字段回落默认；
//! - 关键字白名单长度超限 / 含未登记项 → 拒绝加载；
//! - 三档严格度（loose / default / strict）作用于 `dsl::validate_file_with_strictness`；
//! - strict 模式拒绝 evidence 字段空值；
//! - 仓库内 `config.toml.default` 可被解析（与 src/dsl/keywords.rs 一致）；
//! - 关键字字面量与 `dsl::KEYWORDS` 严格一致。

use std::io::Write;
use std::path::PathBuf;

use antibi_rule_dsl_distiller::cli::config::{Config, Strictness, CONFIG_FILE_NAME};
use antibi_rule_dsl_distiller::dsl::{validate_file_with_strictness, KEYWORDS};

fn write_tmp_toml(content: &str) -> tempfile::NamedTempFile {
    let mut f = tempfile::Builder::new()
        .suffix(".toml")
        .tempfile()
        .expect("tempfile");
    f.write_all(content.as_bytes()).unwrap();
    f
}

fn write_tmp_dsl(content: &str) -> tempfile::NamedTempFile {
    let mut f = tempfile::Builder::new()
        .suffix(".dsl")
        .tempfile()
        .expect("tempfile");
    f.write_all(content.as_bytes()).unwrap();
    f
}

#[test]
fn config_load_missing_file_falls_back_to_default_no_panic() {
    let cfg = Config::load(std::path::Path::new("/tmp/__definitely_missing__.toml"))
        .expect("缺文件应回落默认，不 panic");
    assert_eq!(cfg.strictness, Strictness::Default);
    assert_eq!(cfg.benchmark_event_threshold, 200);
    assert_eq!(cfg.keywords.len(), KEYWORDS.len());
}

#[test]
fn config_load_empty_string_falls_back_to_default() {
    let f = write_tmp_toml("");
    let cfg = Config::load(f.path()).unwrap();
    assert_eq!(cfg.strictness, Strictness::Default);
}

#[test]
fn config_load_comment_only_toml_falls_back_to_default() {
    let f = write_tmp_toml("# this is a comment\n# another comment\n");
    let cfg = Config::load(f.path()).unwrap();
    assert_eq!(cfg.strictness, Strictness::Default);
}

#[test]
fn config_partial_toml_fills_missing_fields_from_default() {
    let f = write_tmp_toml(r#"strictness = "strict""#);
    let cfg = Config::load(f.path()).unwrap();
    assert_eq!(cfg.strictness, Strictness::Strict);
    assert_eq!(cfg.sm3_engine, antibi_rule_dsl_distiller::cli::config::Sm3Engine::Builtin);
    assert_eq!(cfg.benchmark_event_threshold, 200);
}

#[test]
fn config_rejects_too_many_keywords() {
    let mut text = String::from("[dsl]\nkeywords = [");
    for (i, kw) in KEYWORDS.iter().enumerate() {
        if i > 0 {
            text.push_str(", ");
        }
        text.push_str(&format!("\"{kw}\""));
    }
    // 故意多塞一项
    text.push_str(", \"EXTRA_KEYWORD_NOT_IN_WHITELIST\"");
    text.push_str("]\n");
    let f = write_tmp_toml(&text);
    let res = Config::load(f.path());
    assert!(res.is_err(), "关键字超限应拒绝加载");
}

#[test]
fn config_rejects_unknown_keyword() {
    // 替换第一项为未登记关键字
    let mut items: Vec<String> = KEYWORDS.iter().map(|s| s.to_string()).collect();
    items[0] = "totally_made_up_keyword".to_string();
    let text = format!("[dsl]\nkeywords = [{}]\n", items.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", "));
    let f = write_tmp_toml(&text);
    let res = Config::load(f.path());
    assert!(res.is_err(), "含未登记关键字应拒绝加载");
}

#[test]
fn config_keywords_match_dsl_keywords_one_to_one() {
    let cfg = Config::default();
    assert_eq!(cfg.keywords.len(), KEYWORDS.len());
    for (a, b) in cfg.keywords.iter().zip(KEYWORDS.iter()) {
        assert_eq!(a, b, "关键字字面量与 dsl::KEYWORDS 不一致");
    }
}

#[test]
fn config_default_file_in_repo_is_parseable_and_consistent() {
    let path = locate_config_default();
    let cfg = Config::load(&path).expect("config.toml.default 应可解析");
    assert_eq!(cfg.strictness, Strictness::Default);
    assert_eq!(cfg.keywords.len(), KEYWORDS.len());
    // 字面量一致性
    for (i, kw) in cfg.keywords.iter().enumerate() {
        assert_eq!(kw.as_str(), KEYWORDS[i], "关键字 {i} 不一致");
    }
}

#[test]
fn strictness_loose_skips_evidence_check() {
    // evidence 字段完全缺失 + 字段值是空 → loose 模式应放行
    let dsl = write_tmp_dsl(
        r#"rule "loose-ok" {
            when in_class CARBAPENEM
            then recommend "loose 不卡 evidence"
        }"#,
    );
    let (_report, passed) =
        validate_file_with_strictness(dsl.path(), Strictness::Loose).expect("loose 应跑通");
    assert!(passed, "loose 模式应忽略 evidence 缺失");
}

#[test]
fn strictness_default_skips_evidence_but_enforces_type() {
    // evidence 缺失 + 合法 enum → default 模式应放行
    let dsl = write_tmp_dsl(
        r#"rule "default-ok" {
            when in_class CARBAPENEM
            then recommend "default 不卡 evidence"
        }"#,
    );
    let (_report, passed) =
        validate_file_with_strictness(dsl.path(), Strictness::Default).expect("default 应跑通");
    assert!(passed, "default 模式应忽略 evidence 缺失");
}

#[test]
fn strictness_default_rejects_unknown_drug_class() {
    // 未登记 drug_class → default 模式应拒
    let dsl = write_tmp_dsl(
        r#"rule "bad-class" {
            when in_class NOT_A_REAL_CLASS
            then recommend "type 校验失败"
        }"#,
    );
    let (_report, passed) =
        validate_file_with_strictness(dsl.path(), Strictness::Default).expect("应跑通");
    assert!(!passed, "default 模式应拒未知 drug_class");
}

#[test]
fn strictness_loose_skips_type_check() {
    // 未登记 drug_class → loose 模式应放行
    let dsl = write_tmp_dsl(
        r#"rule "loose-bad-class" {
            when in_class NOT_A_REAL_CLASS
            then recommend "loose 不卡 type"
        }"#,
    );
    let (_report, passed) =
        validate_file_with_strictness(dsl.path(), Strictness::Loose).expect("应跑通");
    assert!(passed, "loose 模式应忽略 type 校验失败");
}

#[test]
fn strictness_strict_rejects_missing_evidence() {
    let dsl = write_tmp_dsl(
        r#"rule "no-evidence" {
            when in_class CARBAPENEM
            then recommend "缺 evidence"
        }"#,
    );
    let (_report, passed) =
        validate_file_with_strictness(dsl.path(), Strictness::Strict).expect("应跑通");
    assert!(!passed, "strict 模式应拒 evidence 缺失");
}

#[test]
fn strictness_strict_rejects_empty_evidence_value() {
    // guideline_id="" 但 payer_doc 存在 → strict 模式仍应拒（空值非法）
    let dsl = write_tmp_dsl(
        r#"rule "empty-evidence" {
            when in_class CARBAPENEM
            then recommend "guideline_id 空串"
            evidence: guideline_id="", payer_doc="PAYER-A1"
        }"#,
    );
    let (report, passed) =
        validate_file_with_strictness(dsl.path(), Strictness::Strict).expect("应跑通");
    assert!(!passed, "strict 模式应拒 evidence 空值");
    // 错误码 DSL-E005 (EmptyEvidenceValue) 应命中
    assert!(
        report.errors.iter().any(|e| e.code() == "DSL-E005"),
        "strict 模式应触发 DSL-E005；实际错误：{:?}",
        report.errors
    );
}

#[test]
fn strictness_strict_accepts_well_formed_evidence() {
    let dsl = write_tmp_dsl(
        r#"rule "well-formed" {
            when in_class CARBAPENEM and within_days 3
            then require_approval Chief
            evidence: guideline_id="GUIDE-1", payer_doc="PAYER-A1"
        }"#,
    );
    let (_report, passed) =
        validate_file_with_strictness(dsl.path(), Strictness::Strict).expect("应跑通");
    assert!(passed, "strict 模式应通过结构完整 DSL");
}

#[test]
fn strictness_loose_still_enforces_time_window() {
    // within_days 999 → loose 模式仍应拒（time 是所有档位的硬约束）
    let dsl = write_tmp_dsl(
        r#"rule "bad-time" {
            when within_days 999
            then recommend "时间窗越界"
        }"#,
    );
    let (report, passed) =
        validate_file_with_strictness(dsl.path(), Strictness::Loose).expect("应跑通");
    assert!(!passed, "loose 模式仍应拒 within_days 越界");
    assert!(
        report.errors.iter().any(|e| e.code() == "DSL-E003"),
        "loose 模式仍应触发 DSL-E003；实际错误：:?",
    );
}

#[test]
fn config_to_toml_round_trip_preserves_strictness() {
    let mut cfg = Config::default();
    cfg.strictness = Strictness::Strict;
    let text = cfg.to_toml().expect("serialize");
    let parsed: Config = toml::from_str(&text).expect("parse");
    assert_eq!(parsed.strictness, Strictness::Strict);
    assert_eq!(parsed.keywords.len(), KEYWORDS.len());
}

#[test]
fn config_no_secrets_in_default_file() {
    // 严禁写入：真实 IP / 真实路径 / 密钥 / 身份证 / 住院号 / 患者姓名
    let path = locate_config_default();
    let body = std::fs::read_to_string(&path).unwrap();
    assert!(!body.contains("api_key"), "config.toml.default 不应含 api_key 字样");
    assert!(!body.contains("secret"), "config.toml.default 不应含 secret 字样");
    assert!(!body.contains("password"), "config.toml.default 不应含 password 字样");
    assert!(!body.contains("token"), "config.toml.default 不应含 token 字样");
    // 中文表头（zh-CN）
    assert!(body.contains("严格度"));
}

fn locate_config_default() -> PathBuf {
    // tests/ 在项目子目录；CARGO_MANIFEST_DIR 在编译期指向项目子目录
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
        .expect("CARGO_MANIFEST_DIR 应可用");
    PathBuf::from(manifest_dir).join(CONFIG_FILE_NAME)
}