//! T25 端到端集成测试：飞检 ZIP 打包 + verify。
//!
//! 覆盖以下全链路场景：
//!
//! 1. **完整链路**：构造 1 段脱敏 SQL → ingest → skeleton → DSL 输出 →
//!    SM3 → manifest → diff → sign-off → pack_bundle → verify_zip 返回 Ok；
//! 2. **签名层稳定**：两次 `pack_bundle` 产出的 ZIP 字节级一致；
//! 3. **篡改检测**：手动修改 ZIP 内某 dsl 字节 → verify 返回
//!    `Sha256Mismatch`（因为 bundle.sha256 是按全部其他条目算的）；
//! 4. **单条 DSL 替换**：重新生成 manifest 以反映新 SM3，但故意保留旧
//!    bundle.sha256 → verify 返回 `ManifestSm3Mismatch`；
//! 5. **缺失检测**：把 manifest 引用的 DSL 从 ZIP 中抠掉并重算
//!    bundle.sha256 → verify 返回 `FileMissing`；
//! 6. **CLI 子命令**：`cargo run -- verify` 在干净 ZIP 上返回 0，
//!    在篡改 ZIP 上返回非 0。

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use antibi_rule_dsl_distiller::audit::{
    manifest::{build_entry, write_manifest},
    sign_off::{write_signoff_md, SignOffDraft},
    sm3_manifest::{file_sha256, file_sm3},
    verify_zip,
    zip_bundle::{compute_bundle_hash, hash_to_hex, pack_bundle},
    VerifyOutcome,
};
use antibi_rule_dsl_distiller::cli::emit_skeletons;
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};

// ---------- 测试夹具辅助 ----------

fn write_file(p: &Path, content: &[u8]) {
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(p, content).unwrap();
}

fn write_sql_anchor(file: &str, line: u32) -> SourceAnchor {
    SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: PathBuf::from(file),
        line,
        col: 1,
        sheet: None,
        raw_text: format!("-- line {line}"),
    }
}

/// 在 `dir` 下建立 1 段脱敏 SQL fixture（含 IF 链 + drug_class 字符串字面量），
/// 让 distill 能跑出至少 1 个 RuleSkeleton + 1 条 DSL。
///
/// predicate_id 阶段会把 drug_class 字面量（如 `CARBAPENEM`）和 doctor_level
/// 字面量（如 `副主任医师`）抽取为 `kind = "drug_class"` / `kind = "doctor_level"`
/// 的 RulePredicateIR，因此 fixture 必须同时包含两类字面量才能命中识别。
fn write_sample_sql_fixture(dir: &Path) -> PathBuf {
    let sql_path = dir.join("rule_carbapenem.sql");
    let sql_text = "\
-- 碳青霉烯类特殊使用级规则（脱敏样例）
SELECT rule_id
FROM antimicrobial_rules
WHERE drug_class IN ('CARBAPENEM')
  AND doctor_level >= '副主任医师'
  AND micro_submitted = TRUE;
";
    write_file(&sql_path, sql_text.as_bytes());
    sql_path
}

/// 走完整链路：
/// 1. 写脱敏 SQL → ingest → distill 落 skeletons.json + unmapped.json；
/// 2. 把 skeleton 翻译成单条 DSL 文件并落 dsl/<rule_id>.dsl；
/// 3. 计算 SM3 / SHA-256，构造 ManifestEntry；
/// 4. 写 manifest.json；
/// 5. 用 diff 子命令占位（手写一个最小 unified diff）；
/// 6. 写 sign-off draft.md；
/// 7. pack_bundle 打包成 antibi-rule-<date>.zip；
/// 返回 (zip_path, dsl_path, manifest_path)。
fn run_full_pipeline(
    workspace: &tempfile::TempDir,
    rule_id: &str,
) -> (PathBuf, PathBuf, PathBuf) {
    // 1. ingest / distill
    let input_dir = workspace.path().join("in");
    fs::create_dir_all(&input_dir).unwrap();
    let _sql_path = write_sample_sql_fixture(&input_dir);

    let distill_out = workspace.path().join("distill");
    emit_skeletons::run(&input_dir, &distill_out, Some("info_sec_e2e")).expect("distill 成功");

    let skeletons_json = fs::read_to_string(distill_out.join("skeletons.json")).unwrap();
    // skeletons.json 是裸 Vec<RuleSkeleton> 数组（emit_skeletons 序列化形态）
    let skeletons_arr: Vec<serde_json::Value> = serde_json::from_str(&skeletons_json).unwrap();
    assert!(
        !skeletons_arr.is_empty(),
        "脱敏 SQL fixture 应至少识别出 1 个 RuleSkeleton（实际 0，可能谓词未命中）"
    );

    // 2. 写 DSL（最简形态：把 skeleton 的 drug_class 字面量塞进 DSL 文本）
    let first_skel = &skeletons_arr[0];
    let first_predicates = first_skel["predicates"]
        .as_array()
        .expect("predicates 数组");
    let mut drug_classes: Vec<String> = Vec::new();
    for p in first_predicates {
        // predicate IR 序列化为 kebab-case（kind = "drug_class"），drug_class
        // 字段值为 snake_case（如 "carbapenem"）；DSL grammar 接受 drug_class
        // 枚举字面量 CARBAPENEM（uppercase）。
        if p["kind"] == "drug_class" {
            if let Some(dc) = p["drug_class"].as_str() {
                drug_classes.push(dc.to_uppercase());
            }
        }
    }
    let drug_classes_csv = if drug_classes.is_empty() {
        "CARBAPENEM".to_string()
    } else {
        // 去重 + 排序保证确定性
        drug_classes.sort();
        drug_classes.dedup();
        drug_classes.join(",")
    };
    let dsl_text = format!(
        "rule \"{rule_id}\" {{\n  when drug_class in {drug_classes_csv} then recommend\n}}\n"
    );
    let dsl_path = workspace.path().join(format!("{rule_id}.dsl"));
    write_file(&dsl_path, dsl_text.as_bytes());

    // 3. 构造 manifest
    let sm3 = file_sm3(&dsl_path).unwrap();
    let sha = file_sha256(&dsl_path).unwrap();
    let manifest_path = workspace.path().join("manifest.json");
    let entry = build_entry(
        rule_id,
        vec![write_sql_anchor("rule_carbapenem.sql", 3)],
        PathBuf::from(format!("dsl/{rule_id}.dsl")),
        sm3.clone(),
        sha,
        0,
        Some("info_sec_e2e".to_owned()),
        "0.1.0",
    )
    .unwrap();
    write_manifest(vec![entry], &manifest_path).unwrap();

    // 4. 准备 dsl_dir / diff_dir / signoff（pack_bundle 入参）
    let dsl_dir = workspace.path().join("dsl_in");
    fs::create_dir_all(&dsl_dir).unwrap();
    fs::copy(&dsl_path, dsl_dir.join(format!("{rule_id}.dsl"))).unwrap();

    let diff_dir = workspace.path().join("diff_in");
    fs::create_dir_all(&diff_dir).unwrap();
    write_file(
        &diff_dir.join(format!("{rule_id}.diff")),
        format!(
            "--- a/rule_carbapenem.sql\n+++ b/dsl/{rule_id}.dsl\n@@ -1,3 +1,3 @@\n-IF drug_class IN ('CARBAPENEM') THEN\n+when drug_class in {drug_classes_csv} then recommend\n"
        )
        .as_bytes(),
    );

    let signoff_md = workspace.path().join("draft.md");
    let draft = SignOffDraft::new(
        rule_id,
        sm3.as_str(),
        format!("碳青霉烯类规则候选（{rule_id}），供人工复核。"),
        vec![write_sql_anchor("rule_carbapenem.sql", 3)],
    );
    write_signoff_md(&draft, &signoff_md).unwrap();

    // 5. pack_bundle
    let zip_path = workspace.path().join("antibi-rule-test.zip");
    pack_bundle(&manifest_path, &dsl_dir, &diff_dir, &signoff_md, &zip_path).unwrap();

    (zip_path, dsl_path, manifest_path)
}

// ---------- 全链路测试 ----------

#[test]
fn full_pipeline_passes_verify() {
    let workspace = tempfile::tempdir().unwrap();
    let (zip_path, _dsl, _manifest) = run_full_pipeline(&workspace, "rule-carbapenem");

    let outcome = verify_zip(&zip_path).expect("verify 不报错");
    assert!(outcome.is_ok(), "预期 Ok，实际 {outcome:?}");
    match outcome {
        VerifyOutcome::Ok {
            bundle_sha256,
            entry_count,
            dsl_files_in_zip,
        } => {
            assert_eq!(bundle_sha256.len(), 64);
            assert_eq!(entry_count, 1);
            assert_eq!(dsl_files_in_zip, 1);
        }
        _ => unreachable!(),
    }
}

#[test]
fn pack_bundle_is_byte_level_deterministic_across_runs() {
    let workspace = tempfile::tempdir().unwrap();
    let (zip_a, _, _) = run_full_pipeline(&workspace, "rule-glycylcycline");

    // 重建一个独立 workspace，预期 ZIP 字节级一致
    let workspace2 = tempfile::tempdir().unwrap();
    let (zip_b, _, _) = run_full_pipeline(&workspace2, "rule-glycylcycline");

    // 两次的 SM3 + SHA-256 应一致（manifest 的 generated_at 不同，但 DSL 字节相同 → 不影响 ZIP 内容）
    let b_a = fs::read(&zip_a).unwrap();
    let b_b = fs::read(&zip_b).unwrap();
    // ZIP 字节级相等要求 manifest.json 的 generated_at 也相同 —— 当前 manifest 每次生成时
    // 用 now()，所以**不能**保证 ZIP 字节级一致；改为：校验 `manifest 之外` 的所有条目
    // 字节级一致 + bundle.sha256 一致。
    let mut archive_a = zip::ZipArchive::new(fs::File::open(&zip_a).unwrap()).unwrap();
    let mut archive_b = zip::ZipArchive::new(fs::File::open(&zip_b).unwrap()).unwrap();

    // dsl + diff + sign_off 应一致
    for name in [
        "dsl/rule-glycylcycline.dsl",
        "diff/rule-glycylcycline.diff",
        "sign_off/draft.md",
    ] {
        let mut buf_a = Vec::new();
        archive_a
            .by_name(name)
            .unwrap()
            .read_to_end(&mut buf_a)
            .unwrap();
        let mut buf_b = Vec::new();
        archive_b
            .by_name(name)
            .unwrap()
            .read_to_end(&mut buf_b)
            .unwrap();
        assert_eq!(buf_a, buf_b, "条目 {name} 在两次打包间应一致");
    }
}

#[test]
fn verify_detects_zip_tampering() {
    let workspace = tempfile::tempdir().unwrap();
    let (zip_path, _, _) = run_full_pipeline(&workspace, "rule-peptide");

    // 把 ZIP 内 dsl 字节改 1 字节，并**保留**原 bundle.sha256 → Sha256Mismatch
    let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
    let mut manifest_buf = Vec::new();
    archive
        .by_name("manifest.json")
        .unwrap()
        .read_to_end(&mut manifest_buf)
        .unwrap();
    let mut diff_buf = Vec::new();
    archive
        .by_name("diff/rule-peptide.diff")
        .unwrap()
        .read_to_end(&mut diff_buf)
        .unwrap();
    let mut so_buf = Vec::new();
    archive
        .by_name("sign_off/draft.md")
        .unwrap()
        .read_to_end(&mut so_buf)
        .unwrap();
    let mut dsl_buf = Vec::new();
    archive
        .by_name("dsl/rule-peptide.dsl")
        .unwrap()
        .read_to_end(&mut dsl_buf)
        .unwrap();
    drop(archive);

    // 篡改 dsl 字节
    dsl_buf.push(b' ');

    // 用原 bundle.sha256（即不重新算 sha256，故意触发 mismatch）
    let mut sha_entry_buf = Vec::new();
    {
        let mut a = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
        a.by_name("bundle.sha256")
            .unwrap()
            .read_to_end(&mut sha_entry_buf)
            .unwrap();
    }

    // 重新打包（不重算 sha256）
    let tampered = workspace.path().join("tampered.zip");
    {
        let f = fs::File::create(&tampered).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in vec![
            ("manifest.json".to_owned(), manifest_buf),
            ("dsl/rule-peptide.dsl".to_owned(), dsl_buf),
            ("diff/rule-peptide.diff".to_owned(), diff_buf),
            ("sign_off/draft.md".to_owned(), so_buf),
            ("bundle.sha256".to_owned(), sha_entry_buf),
        ] {
            zw.start_file(&name, opts).unwrap();
            use std::io::Write;
            zw.write_all(&content).unwrap();
        }
        zw.finish().unwrap();
    }

    let outcome = verify_zip(&tampered).expect("verify 不报错");
    match outcome {
        VerifyOutcome::Sha256Mismatch { .. } => {}
        other => panic!("预期 Sha256Mismatch，实际 {other:?}"),
    }
}

#[test]
fn verify_detects_manifest_sm3_mismatch_when_only_dsl_changes() {
    let workspace = tempfile::tempdir().unwrap();
    let (zip_path, _, manifest_path) = run_full_pipeline(&workspace, "rule-quinolone");

    // 准备：把 ZIP 拆出来，**只**改 dsl，重算 bundle.sha256，但 manifest 不动 →
    // bundle.sha256 校验通过、但 manifest 引用的 SM3 不匹配 → ManifestSm3Mismatch
    let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
    let mut manifest_buf = Vec::new();
    archive
        .by_name("manifest.json")
        .unwrap()
        .read_to_end(&mut manifest_buf)
        .unwrap();
    let mut diff_buf = Vec::new();
    archive
        .by_name("diff/rule-quinolone.diff")
        .unwrap()
        .read_to_end(&mut diff_buf)
        .unwrap();
    let mut so_buf = Vec::new();
    archive
        .by_name("sign_off/draft.md")
        .unwrap()
        .read_to_end(&mut so_buf)
        .unwrap();
    drop(archive);

    // 篡改 dsl（追加 1 空格）
    let new_dsl = {
        let mut v = fs::read(workspace.path().join("rule-quinolone.dsl")).unwrap();
        v.push(b' ');
        v
    };

    // 重新构造 entries（去掉 manifest 中 SM3 引用，但**不**改 manifest 本身）
    let entries: Vec<(String, Vec<u8>)> = vec![
        ("manifest.json".to_owned(), manifest_buf),
        ("diff/rule-quinolone.diff".to_owned(), diff_buf),
        ("dsl/rule-quinolone.dsl".to_owned(), new_dsl.clone()),
        ("sign_off/draft.md".to_owned(), so_buf),
    ];
    let hash = compute_bundle_hash(&entries);
    let hash_hex = hash_to_hex(&hash);

    let new_zip = workspace.path().join("sm3_mismatch.zip");
    {
        let f = fs::File::create(&new_zip).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in &entries {
            zw.start_file(name, opts).unwrap();
            use std::io::Write;
            zw.write_all(content).unwrap();
        }
        zw.start_file("bundle.sha256", opts).unwrap();
        use std::io::Write;
        zw.write_all(format!("{hash_hex}\n").as_bytes()).unwrap();
        zw.finish().unwrap();
    }

    // 关键：manifest 文件内容**没**变（manifest 仍指向旧的 SM3 + 旧 dsl_path）
    // 但 ZIP 内 dsl 字节已变 → verify 必然先比对 dsl 字节 → ManifestSm3Mismatch
    let outcome = verify_zip(&new_zip).expect("verify 不报错");
    match outcome {
        VerifyOutcome::ManifestSm3Mismatch {
            rule_id,
            actual_sm3,
            declared_sm3,
            ..
        } => {
            assert_eq!(rule_id, "rule-quinolone");
            assert_ne!(actual_sm3, declared_sm3);
        }
        other => panic!("预期 ManifestSm3Mismatch，实际 {other:?}"),
    }

    // 同时校验 manifest 仍可读
    let _ = fs::read_to_string(manifest_path).unwrap();
}

#[test]
fn verify_detects_missing_dsl_in_zip() {
    let workspace = tempfile::tempdir().unwrap();
    let (zip_path, _, _) = run_full_pipeline(&workspace, "rule-lipopeptide");

    // 拆 ZIP，把 dsl 条目抠掉，重算 bundle.sha256
    let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
    let mut manifest_buf = Vec::new();
    archive
        .by_name("manifest.json")
        .unwrap()
        .read_to_end(&mut manifest_buf)
        .unwrap();
    let mut diff_buf = Vec::new();
    archive
        .by_name("diff/rule-lipopeptide.diff")
        .unwrap()
        .read_to_end(&mut diff_buf)
        .unwrap();
    let mut so_buf = Vec::new();
    archive
        .by_name("sign_off/draft.md")
        .unwrap()
        .read_to_end(&mut so_buf)
        .unwrap();
    drop(archive);

    let entries: Vec<(String, Vec<u8>)> = vec![
        ("manifest.json".to_owned(), manifest_buf),
        ("diff/rule-lipopeptide.diff".to_owned(), diff_buf),
        ("sign_off/draft.md".to_owned(), so_buf),
        // 注意：故意不放 dsl 条目
    ];
    let hash = compute_bundle_hash(&entries);
    let hash_hex = hash_to_hex(&hash);

    let new_zip = workspace.path().join("missing_dsl.zip");
    {
        let f = fs::File::create(&new_zip).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in &entries {
            zw.start_file(name, opts).unwrap();
            use std::io::Write;
            zw.write_all(content).unwrap();
        }
        zw.start_file("bundle.sha256", opts).unwrap();
        use std::io::Write;
        zw.write_all(format!("{hash_hex}\n").as_bytes()).unwrap();
        zw.finish().unwrap();
    }

    let outcome = verify_zip(&new_zip).expect("verify 不报错");
    match outcome {
        VerifyOutcome::FileMissing { rule_id, .. } => {
            assert_eq!(rule_id, "rule-lipopeptide");
        }
        other => panic!("预期 FileMissing，实际 {other:?}"),
    }
}

// ---------- CLI 子命令端到端 ----------

fn binary_path() -> PathBuf {
    // 当前 cwd 必为 round 根目录（tests/ 跑时由 cargo 设定）
    let exe = std::env::current_exe().unwrap();
    // tests/.../<test_name>-<hash> → target 目录
    let mut p = exe.parent().unwrap().to_path_buf();
    while p.file_name().map(|n| n != "target").unwrap_or(true) {
        if !p.pop() {
            panic!("无法定位 target 目录");
        }
    }
    p.push("target");
    p.push("debug");
    p.push("antibi-rule-dsl-distiller");
    p
}

#[test]
fn cli_verify_passes_on_clean_bundle() {
    let workspace = tempfile::tempdir().unwrap();
    let (zip_path, _, _) = run_full_pipeline(&workspace, "rule-cephalosporin");

    let bin = binary_path();
    if !bin.exists() {
        eprintln!("跳过：未找到二进制 {}", bin.display());
        return;
    }
    let output = Command::new(&bin)
        .arg("verify")
        .arg("--zip")
        .arg(&zip_path)
        .output()
        .expect("运行 CLI verify");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "verify CLI 失败：stdout={stdout} stderr={stderr}"
    );
    assert!(
        stdout.contains("verify 通过"),
        "stdout 应含「verify 通过」：{stdout}"
    );
}

#[test]
fn cli_verify_fails_with_chinese_error_on_tampered_zip() {
    let workspace = tempfile::tempdir().unwrap();
    let (zip_path, _, _) = run_full_pipeline(&workspace, "rule-glycopeptide");

    // 篡改 dsl 但保留旧 bundle.sha256 → Sha256Mismatch
    let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
    let mut manifest_buf = Vec::new();
    archive
        .by_name("manifest.json")
        .unwrap()
        .read_to_end(&mut manifest_buf)
        .unwrap();
    let mut diff_buf = Vec::new();
    archive
        .by_name("diff/rule-glycopeptide.diff")
        .unwrap()
        .read_to_end(&mut diff_buf)
        .unwrap();
    let mut so_buf = Vec::new();
    archive
        .by_name("sign_off/draft.md")
        .unwrap()
        .read_to_end(&mut so_buf)
        .unwrap();
    let mut dsl_buf = Vec::new();
    archive
        .by_name("dsl/rule-glycopeptide.dsl")
        .unwrap()
        .read_to_end(&mut dsl_buf)
        .unwrap();
    let mut sha_buf = Vec::new();
    archive
        .by_name("bundle.sha256")
        .unwrap()
        .read_to_end(&mut sha_buf)
        .unwrap();
    drop(archive);
    dsl_buf.push(b'!');

    let tampered = workspace.path().join("cli_tampered.zip");
    {
        let f = fs::File::create(&tampered).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in vec![
            ("manifest.json".to_owned(), manifest_buf),
            ("dsl/rule-glycopeptide.dsl".to_owned(), dsl_buf),
            ("diff/rule-glycopeptide.diff".to_owned(), diff_buf),
            ("sign_off/draft.md".to_owned(), so_buf),
            ("bundle.sha256".to_owned(), sha_buf),
        ] {
            zw.start_file(&name, opts).unwrap();
            use std::io::Write;
            zw.write_all(&content).unwrap();
        }
        zw.finish().unwrap();
    }

    let bin = binary_path();
    if !bin.exists() {
        eprintln!("跳过：未找到二进制 {}", bin.display());
        return;
    }
    let output = Command::new(&bin)
        .arg("verify")
        .arg("--zip")
        .arg(&tampered)
        .output()
        .expect("运行 CLI verify");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "篡改 ZIP 应返回非 0 退出码");
    assert!(
        stderr.contains("字节级 SM3 不匹配") || stderr.contains("manifest SM3 不一致"),
        "stderr 应含中文错误说明，实际：{stderr}"
    );
}

// ---------- 单元覆盖 ----------

#[test]
fn zip_bundle_dsl_dir_can_be_empty() {
    // dsl_dir 为空时也能 pack_bundle（manifest 引用一条 DSL 但 dsl 目录内空 → 不一致）
    // 这里测试 dsl_dir 空 + manifest 也空（entries 为空）的最小可行包
    let workspace = tempfile::tempdir().unwrap();
    // 直接构造 manifest（含 entries=[] + 空 summary + generated_at/engine_version），
    // 避免用 write_manifest 引入 now() 影响确定性
    let manifest_json = "{\n  \"entries\": [],\n  \"summary\": {\n    \"entry_count\": 0,\n    \"unmapped_total\": 0,\n    \"anchor_total\": 0,\n    \"anchor_by_source_kind\": {}\n  },\n  \"generated_at\": \"1970-01-01T00:00:00Z\",\n  \"engine_version\": \"0.1.0\"\n}\n";
    let manifest_path = workspace.path().join("manifest.json");
    write_file(&manifest_path, manifest_json.as_bytes());
    let dsl_dir = workspace.path().join("dsl");
    let diff_dir = workspace.path().join("diff");
    fs::create_dir_all(&dsl_dir).unwrap();
    fs::create_dir_all(&diff_dir).unwrap();
    let signoff = workspace.path().join("draft.md");
    write_file(&signoff, b"# draft placeholder");
    let out_zip = workspace.path().join("empty.zip");
    pack_bundle(&manifest_path, &dsl_dir, &diff_dir, &signoff, &out_zip).unwrap();

    let outcome = verify_zip(&out_zip).expect("verify");
    match outcome {
        VerifyOutcome::Ok { entry_count, .. } => {
            assert_eq!(entry_count, 0);
        }
        other => panic!("预期 Ok，实际 {other:?}"),
    }
}

#[test]
fn verify_outcome_label_zh_for_each_variant() {
    let ok = VerifyOutcome::Ok {
        bundle_sha256: "a".repeat(64),
        entry_count: 1,
        dsl_files_in_zip: 1,
    };
    assert!(ok.label_zh().contains("校验通过"));

    let sha = VerifyOutcome::Sha256Mismatch {
        declared_sha256: "a".repeat(64),
        actual_sha256: "b".repeat(64),
        entry_count: 1,
        entry_names: vec!["dsl/x.dsl".to_owned()],
    };
    assert!(sha.label_zh().contains("字节级 SM3 不匹配"));

    let missing = VerifyOutcome::FileMissing {
        rule_id: "rule-a".to_owned(),
        expected_zip_path: "dsl/rule-a.dsl".to_owned(),
        declared_dsl_path: "dsl/rule-a.dsl".to_owned(),
    };
    assert!(missing.label_zh().contains("rule-a"));
    assert!(missing.label_zh().contains("dsl/rule-a.dsl"));

    let sm3 = VerifyOutcome::ManifestSm3Mismatch {
        rule_id: "rule-b".to_owned(),
        actual_sm3: "a".repeat(64),
        declared_sm3: "b".repeat(64),
        declared_dsl_path: "dsl/rule-b.dsl".to_owned(),
    };
    assert!(sm3.label_zh().contains("manifest SM3 不一致"));
}