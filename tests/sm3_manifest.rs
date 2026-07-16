//! T22 集成测试：SM3 文件指纹 + manifest.json 端到端。
//!
//! 覆盖以下契约：
//!
//! 1. `file_sm3` / `file_sha256` 与内联 digest 字节级一致；
//! 2. 同一文件两次调用指纹一致（确定性）；
//! 3. `build_entry` 拒绝空 `rule_id` / 短指纹 / 空 operator（回落
//!    DEFAULT_OPERATOR 而不是报错）；
//! 4. `write_manifest` 落盘后 JSON 可被 `serde_json` 反序列化；
//! 5. `manifest_summary` 按 source_kind 正确分桶；
//! 6. SM3 / SHA-256 已知向量校验（防止以后升级 sm3 / sha2 crate 时漂移）；
//! 7. `manifest.json` 字段齐全（含 unmapped_count / created_at /
//!    engine_version / entries / summary）。

use std::path::{Path, PathBuf};

use antibi_rule_dsl_distiller::audit::manifest::{
    build_entry, write_manifest, Manifest, ManifestSummary, DEFAULT_OPERATOR,
};
use antibi_rule_dsl_distiller::audit::sm3_manifest::{
    file_sha256, file_sm3, path_to_utf8_string, FileDigestError,
};
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};

// ---------- 测试夹具辅助 ----------

/// 写一个临时 DSL 文件并返回路径 + SM3 / SHA-256 指纹。
fn write_dsl_with_fingerprint(
    tmp: &tempfile::TempDir,
    name: &str,
    content: &[u8],
) -> (PathBuf, String, String) {
    let path = tmp.path().join(name);
    std::fs::write(&path, content).unwrap();
    let sm3 = file_sm3(&path).unwrap();
    let sha = file_sha256(&path).unwrap();
    (path, sm3, sha)
}

/// 构造一条 SQL 来源的 SourceAnchor，方便构造 ManifestEntry。
fn sql_anchor(file: &str, line: u32) -> SourceAnchor {
    SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: PathBuf::from(file),
        line,
        col: 1,
        sheet: None,
        raw_text: format!("-- line {line}"),
    }
}

// ---------- SM3 / SHA-256 指纹层 ----------

#[test]
fn sm3_known_vector_for_abc() {
    // GM/T 0004-2012 附录 A.1 示例 1 —— 防 sm3 crate 升级漂移
    let p = tempfile::tempdir().unwrap();
    let path = p.path().join("abc.txt");
    std::fs::write(&path, b"abc").unwrap();
    assert_eq!(
        file_sm3(&path).unwrap(),
        "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
    );
}

#[test]
fn sha256_known_vector_for_abc() {
    let p = tempfile::tempdir().unwrap();
    let path = p.path().join("abc.txt");
    std::fs::write(&path, b"abc").unwrap();
    assert_eq!(
        file_sha256(&path).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn sm3_and_sha256_are_64_chars() {
    let p = tempfile::tempdir().unwrap();
    let path = p.path().join("any.dsl");
    std::fs::write(&path, b"rule \"x\" { when ... then ... }").unwrap();
    let s = file_sm3(&path).unwrap();
    let h = file_sha256(&path).unwrap();
    assert_eq!(s.len(), 64, "SM3 必须为 256 bit / 64 hex chars");
    assert_eq!(h.len(), 64, "SHA-256 必须为 256 bit / 64 hex chars");
    // 全小写 hex
    assert!(s.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    assert!(h.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
}

#[test]
fn fingerprints_are_deterministic_across_two_files() {
    // 同一字节流写到两个不同路径 → 指纹一致（与路径无关）
    let p = tempfile::tempdir().unwrap();
    let a = p.path().join("a.dsl");
    let b = p.path().join("b.dsl");
    std::fs::write(&a, b"same content").unwrap();
    std::fs::write(&b, b"same content").unwrap();
    assert_eq!(file_sm3(&a).unwrap(), file_sm3(&b).unwrap());
    assert_eq!(file_sha256(&a).unwrap(), file_sha256(&b).unwrap());
}

#[test]
fn fingerprints_differ_when_content_changes() {
    let p = tempfile::tempdir().unwrap();
    let a = p.path().join("a.dsl");
    let b = p.path().join("b.dsl");
    std::fs::write(&a, b"alpha").unwrap();
    std::fs::write(&b, b"beta").unwrap();
    assert_ne!(file_sm3(&a).unwrap(), file_sm3(&b).unwrap());
    assert_ne!(file_sha256(&a).unwrap(), file_sha256(&b).unwrap());
}

#[test]
fn missing_file_returns_io_error() {
    let p = tempfile::tempdir().unwrap();
    let bogus = p.path().join("does_not_exist.dsl");
    let r = file_sm3(&bogus);
    assert!(matches!(r, Err(FileDigestError::Io { .. })));
    let r2 = file_sha256(&bogus);
    assert!(matches!(r2, Err(FileDigestError::Io { .. })));
}

#[test]
fn path_to_utf8_string_round_trips() {
    let p = tempfile::tempdir().unwrap();
    let f = p.path().join("rules/dsl/x.dsl");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, b"x").unwrap();
    let s = path_to_utf8_string(&f).unwrap();
    assert!(s.contains("x.dsl"));
}

// ---------- build_entry 校验层 ----------

#[test]
fn build_entry_accepts_valid_inputs() {
    let p = tempfile::tempdir().unwrap();
    let (path, sm3, sha) = write_dsl_with_fingerprint(&p, "crb.dsl", b"rule ...");
    let e = build_entry(
        "crb-1",
        vec![sql_anchor("rule_carbapenem.sql", 3)],
        path,
        sm3,
        sha,
        0,
        Some("info_sec_zhang".to_owned()),
        "0.1.0",
    )
    .unwrap();
    assert_eq!(e.rule_id, "crb-1");
    assert_eq!(e.operator, "info_sec_zhang");
    assert_eq!(e.version, "0.1.0");
    assert_eq!(e.unmapped_count, 0);
    assert_eq!(e.source_anchors.len(), 1);
    assert_eq!(e.source_anchors[0].line, 3);
    assert_eq!(e.dsl_sm3.len(), 64);
    assert_eq!(e.dsl_sha256.len(), 64);
    // created_at 非空
    assert!(!e.created_at.is_empty());
}

#[test]
fn build_entry_falls_back_to_default_operator_on_empty() {
    let p = tempfile::tempdir().unwrap();
    let (path, sm3, sha) = write_dsl_with_fingerprint(&p, "crb.dsl", b"x");
    let e = build_entry(
        "crb-1",
        vec![sql_anchor("x.sql", 1)],
        path,
        sm3,
        sha,
        0,
        None,
        "0.1.0",
    )
    .unwrap();
    assert_eq!(e.operator, DEFAULT_OPERATOR);
}

#[test]
fn build_entry_rejects_empty_rule_id() {
    let p = tempfile::tempdir().unwrap();
    let (path, sm3, sha) = write_dsl_with_fingerprint(&p, "crb.dsl", b"x");
    let r = build_entry(
        "   ",
        vec![sql_anchor("x.sql", 1)],
        path,
        sm3,
        sha,
        0,
        None,
        "0.1.0",
    );
    assert!(r.is_err());
    assert!(r.unwrap_err().contains("rule_id"));
}

#[test]
fn build_entry_rejects_short_sm3() {
    let p = tempfile::tempdir().unwrap();
    let (path, _sm3, sha) = write_dsl_with_fingerprint(&p, "crb.dsl", b"x");
    let r = build_entry(
        "crb-1",
        vec![sql_anchor("x.sql", 1)],
        path,
        "deadbeef",
        sha,
        0,
        None,
        "0.1.0",
    );
    assert!(r.is_err());
    assert!(r.unwrap_err().contains("dsl_sm3"));
}

#[test]
fn build_entry_rejects_short_sha256() {
    let p = tempfile::tempdir().unwrap();
    let (path, sm3, _sha) = write_dsl_with_fingerprint(&p, "crb.dsl", b"x");
    let r = build_entry(
        "crb-1",
        vec![sql_anchor("x.sql", 1)],
        path,
        sm3,
        "deadbeef",
        0,
        None,
        "0.1.0",
    );
    assert!(r.is_err());
    assert!(r.unwrap_err().contains("dsl_sha256"));
}

// ---------- write_manifest 端到端 ----------

fn build_entry_with_fingerprint(
    p: &tempfile::TempDir,
    rule_id: &str,
    content: &[u8],
    anchors: Vec<SourceAnchor>,
    unmapped_count: usize,
    operator: Option<String>,
) -> (PathBuf, antibi_rule_dsl_distiller::audit::manifest::ManifestEntry) {
    let (path, sm3, sha) = write_dsl_with_fingerprint(p, &format!("{rule_id}.dsl"), content);
    let e = build_entry(
        rule_id,
        anchors,
        path.clone(),
        sm3,
        sha,
        unmapped_count,
        operator,
        "0.1.0",
    )
    .unwrap();
    (path, e)
}

#[test]
fn write_manifest_produces_valid_json() {
    let p = tempfile::tempdir().unwrap();
    let out = p.path().join("manifest.json");
    let (_path, e1) = build_entry_with_fingerprint(
        &p,
        "crb-1",
        b"rule \"crb-1\" { ... }",
        vec![sql_anchor("rule_carbapenem.sql", 3)],
        0,
        Some("info_sec".to_owned()),
    );
    let (_path2, e2) = build_entry_with_fingerprint(
        &p,
        "gly-1",
        b"rule \"gly-1\" { ... }",
        vec![sql_anchor("rule_glycylcycline.sql", 5)],
        2,
        Some("pharmacist".to_owned()),
    );
    write_manifest(vec![e1, e2], &out).unwrap();
    let json = std::fs::read_to_string(&out).unwrap();
    // 必含字段
    assert!(json.contains("\"entries\""));
    assert!(json.contains("\"summary\""));
    assert!(json.contains("\"generated_at\""));
    assert!(json.contains("\"engine_version\""));
    assert!(json.contains("\"unmapped_count\""));
    assert!(json.contains("\"dsl_sm3\""));
    assert!(json.contains("\"dsl_sha256\""));
    assert!(json.contains("\"source_anchors\""));
    // 反序列化 round-trip
    let back: Manifest = serde_json::from_str(&json).unwrap();
    assert_eq!(back.entries.len(), 2);
    assert_eq!(back.summary.entry_count, 2);
    assert_eq!(back.summary.unmapped_total, 2);
}

#[test]
fn write_manifest_orders_entries_deterministically() {
    let p = tempfile::tempdir().unwrap();
    let out = p.path().join("manifest.json");
    let (_a, e1) = build_entry_with_fingerprint(
        &p,
        "zeta-1",
        b"rule",
        vec![sql_anchor("zeta.sql", 1)],
        0,
        None,
    );
    let (_b, e2) = build_entry_with_fingerprint(
        &p,
        "alpha-1",
        b"rule",
        vec![sql_anchor("alpha.sql", 1)],
        0,
        None,
    );
    let (_c, e3) = build_entry_with_fingerprint(
        &p,
        "beta-1",
        b"rule",
        vec![sql_anchor("beta.sql", 1)],
        0,
        None,
    );
    write_manifest(vec![e1, e2, e3], &out).unwrap();
    let json = std::fs::read_to_string(&out).unwrap();
    let i_alpha = json.find("\"alpha-1\"").unwrap();
    let i_beta = json.find("\"beta-1\"").unwrap();
    let i_zeta = json.find("\"zeta-1\"").unwrap();
    assert!(i_alpha < i_beta);
    assert!(i_beta < i_zeta);
}

#[test]
fn write_manifest_creates_nested_parent_dirs() {
    let p = tempfile::tempdir().unwrap();
    let out = p.path().join("a/b/c/manifest.json");
    let (_path, e) = build_entry_with_fingerprint(
        &p,
        "crb-1",
        b"rule",
        vec![sql_anchor("x.sql", 1)],
        0,
        None,
    );
    write_manifest(vec![e], &out).unwrap();
    assert!(out.exists());
}

#[test]
fn write_manifest_atomic_via_rename() {
    // 写完后临时文件不应残留
    let p = tempfile::tempdir().unwrap();
    let out = p.path().join("manifest.json");
    let (_path, e) = build_entry_with_fingerprint(
        &p,
        "crb-1",
        b"rule",
        vec![sql_anchor("x.sql", 1)],
        0,
        None,
    );
    write_manifest(vec![e], &out).unwrap();
    assert!(out.exists());
    let tmp_residue = out.with_extension("json.tmp");
    assert!(!tmp_residue.exists(), "临时文件应被 rename 覆盖，不应残留");
}

#[test]
fn manifest_summary_aggregates_correctly() {
    let p = tempfile::tempdir().unwrap();
    let (_a, e1) = build_entry_with_fingerprint(
        &p,
        "crb-1",
        b"x",
        vec![
            sql_anchor("rule.sql", 1),
            sql_anchor("rule.sql", 3),
        ],
        1,
        None,
    );
    let (_b, e2) = build_entry_with_fingerprint(
        &p,
        "gly-1",
        b"x",
        vec![SourceAnchor {
            source_kind: SourceKind::Config,
            file_path: PathBuf::from("rule.py"),
            line: 2,
            col: 1,
            sheet: None,
            raw_text: "y".into(),
        }],
        3,
        None,
    );
    let entries = vec![e1, e2];
    let s = ManifestSummary::from_entries(&entries);
    assert_eq!(s.entry_count, 2);
    assert_eq!(s.anchor_total, 3);
    assert_eq!(s.unmapped_total, 4);
    assert_eq!(s.anchor_by_source_kind.get("sql").copied(), Some(2));
    assert_eq!(s.anchor_by_source_kind.get("config").copied(), Some(1));
    assert!(s.anchor_by_source_kind.get("excel").is_none());
}

#[test]
fn dsl_fingerprints_in_manifest_match_actual_files() {
    // 落盘后从 manifest 反序列化 → 重读 dsl 文件 → 指纹必须一致（验证
    // write_manifest 透传而非瞎填）。
    let p = tempfile::tempdir().unwrap();
    let out = p.path().join("manifest.json");
    let (path1, e1) = build_entry_with_fingerprint(
        &p,
        "crb-1",
        b"rule \"crb-1\" { when drug_class in CARBAPENEM then recommend }",
        vec![sql_anchor("rule.sql", 1)],
        0,
        None,
    );
    write_manifest(vec![e1], &out).unwrap();
    let json = std::fs::read_to_string(&out).unwrap();
    let back: Manifest = serde_json::from_str(&json).unwrap();
    let entry = &back.entries[0];
    assert_eq!(file_sm3(&path1).unwrap(), entry.dsl_sm3);
    assert_eq!(file_sha256(&path1).unwrap(), entry.dsl_sha256);
}

// ---------- sample.dsl / 真实输入 ----------

#[test]
fn smoke_on_sample_dsl_in_fixtures() {
    // 把 fixtures/sample.dsl 作为真实输入跑一次；smoke 性质，不强校验内容。
    let workspace = std::env::current_dir().unwrap();
    // 当前 cwd 是 round 根目录
    let fixture = workspace.join("antibi-rule-dsl-distiller/fixtures/sample.dsl");
    let fixture = if fixture.exists() {
        fixture
    } else {
        // 备选：从项目子目录运行
        let alt = workspace.join("fixtures/sample.dsl");
        if alt.exists() {
            alt
        } else {
            // sample.dsl 可能尚未生成（task T31 才创建），跳过此测试。
            eprintln!("fixtures/sample.dsl 不存在，跳过 smoke（task T31 阶段创建）");
            return;
        }
    };
    let sm3 = file_sm3(&fixture).unwrap();
    let sha = file_sha256(&fixture).unwrap();
    assert_eq!(sm3.len(), 64);
    assert_eq!(sha.len(), 64);
    // 不允许空指纹
    assert!(sm3.chars().any(|c| c != '0'));
}

#[test]
fn helper_path_to_utf8_rejects_empty() {
    let empty = PathBuf::new();
    let r = path_to_utf8_string(&empty);
    assert!(matches!(r, Err(FileDigestError::EmptyPath)));
}

#[test]
fn helper_path_to_utf8_accepts_normal_path() {
    let p = Path::new("/tmp/foo/bar.dsl");
    let s = path_to_utf8_string(p).unwrap();
    assert_eq!(s, "/tmp/foo/bar.dsl");
}
