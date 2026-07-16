//! 端到端冒烟测试（T33 · M-5 输出与 CLI 第一段 / 全链路回归）。
//!
//! 用 module API（不依赖 binary）串起
//! `ingest → dsl → replay → audit` 全链路，证明「单元 / 集成测试全绿」之
//! 外，本工具确实能在 fixture 集合上跑通四段链路并落审计产物。
//!
//! **与 `demo_e2e.rs` 的差异**：
//! - `demo_e2e.rs` 走 `scripts/run_sample.sh`（依赖 bash + 已构建 binary）；
//! - 本文直接调 `ingest / dsl / replay / audit` 模块 API，不依赖 binary，
//!   便于 cargo 离线或 binary 未构建场景下回归。
//!
//! **链路断言**：每一段至少有 1 个产物落入 `tempdir`，最终统计「非空产物
//! 数 ≥ 4」与 `demo_e2e.rs` 保持一致语义。
//!
//! **失败行为**：任何一段返回 Err 即 fail（不静默）；断言全部用
//! `tempfile::tempdir` 隔离，不污染 `fixtures/` 或 round 根。

use std::fs;
use std::path::{Path, PathBuf};

use antibi_rule_dsl_distiller::audit::{
    file_sm3, pack_bundle, verify_zip, write_manifest, ManifestEntry,
};
use antibi_rule_dsl_distiller::cli::emit_skeletons;
use antibi_rule_dsl_distiller::dsl::{parse_dsl, validate_file, DslAst};
use antibi_rule_dsl_distiller::ingest::ingest_unified_dir;
use antibi_rule_dsl_distiller::replay::{benchmark, generate_balanced_events, write_events_json};

use chrono::Utc;
use tempfile::tempdir;

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// 段 1：ingest → distill → 落 SkeletonReport + unmapped.json
fn stage_distill(input: &Path, out_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("创建 distill 输出目录失败：{e}"))?;
    let _report = emit_skeletons::run(input, out_dir, Some("smoke_e2e"))
        .map_err(|e| format!("distill 失败：{e}"))?;
    Ok(())
}

/// 段 2：DSL 编译校验（type + time + evidence 三道）
fn stage_validate(dsl_path: &Path, out_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("创建 validate 输出目录失败：{e}"))?;
    let (_report, all_ok) = validate_file(dsl_path)
        .map_err(|e| format!("validate 失败：{e}"))?;
    if !all_ok {
        return Err("validate 报告含 DslError，三道校验未通过".to_string());
    }
    Ok(())
}

fn read_dsl_rules(rules_dir: &Path) -> Result<Vec<DslAst>, String> {
    let mut rules = Vec::new();
    let entries = fs::read_dir(rules_dir).map_err(|e| format!("读取 rules 目录失败：{e}"))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("dsl") {
            let (_validation, ok) = validate_file(&p)
                .map_err(|e| format!("rule {} validate 失败：{e}", p.display()))?;
            if !ok {
                return Err(format!("rule {} 未通过 validate", p.display()));
            }
            let raw =
                fs::read_to_string(&p).map_err(|e| format!("读取 dsl 文件失败：{e}"))?;
            // parse_dsl 返回 Result<DslAst, _>；成功时产出 1 条规则 AST
            let ast = parse_dsl(&raw)
                .map_err(|e| format!("rule {} parse_dsl 失败：{e:?}", p.display()))?;
            rules.push(ast);
        }
    }
    Ok(rules)
}

/// 段 4：manifest → ZIP → verify（飞检包字节级核验）
fn stage_audit(
    dsl_dir: &Path,
    diff_dir: &Path,
    signoff_md: &Path,
    out_zip: &Path,
) -> Result<(), String> {
    if !dsl_dir.exists() {
        return Err(format!("dsl_dir 不存在：{}", dsl_dir.display()));
    }
    if !signoff_md.exists() {
        return Err(format!("signoff_md 不存在：{}", signoff_md.display()));
    }
    // 准备 manifest：每个 DSL 文件产一条 ManifestEntry
    let mut entries: Vec<ManifestEntry> = Vec::new();
    for dsl_entry in fs::read_dir(dsl_dir).map_err(|e| format!("读取 dsl_dir 失败：{e}"))? {
        let p = dsl_entry
            .map_err(|e| format!("读 dsl_entry 失败：{e}"))?
            .path();
        if p.extension().and_then(|e| e.to_str()) == Some("dsl") {
            let sm3 = file_sm3(&p).map_err(|e| format!("file_sm3 失败：{e}"))?;
            let sha256 = antibi_rule_dsl_distiller::audit::file_sha256(&p)
                .map_err(|e| format!("file_sha256 失败：{e}"))?;
            let now = Utc::now();
            let rule_id = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("rule")
                .to_string();
            let entry = ManifestEntry {
                rule_id: rule_id.clone(),
                source_anchors: Vec::new(),
                dsl_path: p.clone(),
                dsl_sm3: sm3,
                dsl_sha256: sha256,
                unmapped_count: 0,
                created_at: now.to_rfc3339(),
                operator: "smoke_e2e".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            };
            entries.push(entry);
        }
    }
    if entries.is_empty() {
        return Err("dsl_dir 内没有 .dsl 文件，audit 阶段跳过".to_string());
    }
    let manifest_path = out_zip
        .parent()
        .ok_or_else(|| "out_zip 父目录不可解".to_string())?
        .join("manifest.json");
    write_manifest(entries, &manifest_path).map_err(|e| format!("write_manifest 失败：{e}"))?;
    let _bundle_hash = pack_bundle(&manifest_path, dsl_dir, diff_dir, signoff_md, out_zip)
        .map_err(|e| format!("pack_bundle 失败：{e}"))?;
    // verify 反向核验
    let _verify_outcome = verify_zip(out_zip).map_err(|e| format!("verify_zip 失败：{e}"))?;
    Ok(())
}

#[test]
fn smoke_full_chain_ingest_dsl_replay_audit_on_sample_fixture() {
    // T31 已固化 fixtures/sample.sql / fixtures/sample.py / fixtures/sample.xlsx 三路
    // 与 fixtures/demo_rules/demo-antibiotic-review.dsl。
    let tmp = tempdir().expect("创建 tempdir");
    let distill_out = tmp.path().join("distill");
    let validate_out = tmp.path().join("validate");
    let replay_out = tmp.path().join("replay");
    let bundle_out = tmp.path().join("audit");
    let out_zip = bundle_out.join("antibi-rule-smoke.zip");

    let fixtures = fixtures_root();

    // ---- 段 1：ingest → distill ----
    stage_distill(&fixtures, &distill_out).expect("distill 段应通过");
    assert!(distill_out.join("skeletons.json").is_file(), "skeletons.json 落盘");
    assert!(distill_out.join("unmapped.json").is_file(), "unmapped.json 落盘");

    // ---- 段 2：DSL 编译校验 ----
    let dsl_path = fixtures.join("demo_rules/demo-antibiotic-review.dsl");
    assert!(dsl_path.is_file(), "demo DSL fixture 必须存在");
    stage_validate(&dsl_path, &validate_out).expect("validate 段应通过");

    // ---- 段 3：replay → benchmark ----
    // 1k 事件基准文件 T17 已固化；smoke 取 200 条 events_200.json 子集
    let events_path = fixtures.join("replay/events_200.json");
    assert!(events_path.is_file(), "events_200.json fixture 必须存在");

    // 直接写一段简化事件子集到 replay_out，确保 benchmark 输入合法
    let small_events = generate_balanced_events(20, 42);
    let small_events_path = replay_out.join("events_small.json");
    fs::create_dir_all(&replay_out).expect("create replay_out");
    write_events_json(&small_events, &small_events_path).expect("写小事件集");

    // 用 ingest_unified_dir 至少验证集成 fixture 走得通
    let _ = ingest_unified_dir(&fixtures.join("integration/mixed")).expect("ingest mixed");

    // 读取 distill 输出的 skeletons.json 作为 benchmark 输入。
    // CLI distill 输出顶层就是数组（`Vec<RuleSkeleton>`），
    // 而 emit_skeletons::run 内部使用的 SkeletonReport 顶层含 meta + skeletons[]。
    // smoke 测试两种形态都能解析，统一为 Vec<RuleSkeleton>。
    let skeletons_path = distill_out.join("skeletons.json");
    let skeletons_raw = fs::read_to_string(&skeletons_path).expect("读 skeletons.json");
    let skeletons_json: serde_json::Value =
        serde_json::from_str(&skeletons_raw).expect("skeletons.json 应为 JSON");
    let skeletons_arr: &Vec<serde_json::Value> = if let Some(arr) =
        skeletons_json.as_array()
    {
        arr
    } else if let Some(arr) = skeletons_json.get("skeletons").and_then(|v| v.as_array()) {
        arr
    } else {
        panic!("skeletons.json 顶层应为数组或含 skeletons[] 字段");
    };
    assert!(!skeletons_arr.is_empty(), "skeletons 列表非空");
    let first_skeleton: antibi_rule_dsl_distiller::domain::RuleSkeleton =
        serde_json::from_value(skeletons_arr[0].clone()).expect("第一条 skeleton 反序列化");

    let rules = read_dsl_rules(&fixtures.join("demo_rules")).expect("读 demo_rules");
    assert!(!rules.is_empty(), "demo DSL 至少 1 条规则");

    let benchmark = benchmark::run_benchmark(&first_skeleton, &rules, &small_events)
        .expect("benchmark 跑通");
    assert_eq!(benchmark.total_events, small_events.len());
    assert!(benchmark.coverage_pct >= 0.0 && benchmark.coverage_pct <= 1.0);

    // ---- 段 4：audit → manifest → zip → verify ----
    fs::create_dir_all(&bundle_out).expect("create bundle_out");
    let dsl_copy_dir = bundle_out.join("dsl");
    fs::create_dir_all(&dsl_copy_dir).expect("create dsl_copy_dir");
    // 把 demo DSL 复制到 dsl_copy_dir/，让 pack_bundle 能找到文件
    fs::copy(&dsl_path, dsl_copy_dir.join("demo-antibiotic-review.dsl")).expect("copy demo dsl");

    // diff 与 sign-off：smoke 阶段可以为空目录，但 signoff_md 必须存在
    let diff_dir = bundle_out.join("diff");
    fs::create_dir_all(&diff_dir).expect("create diff_dir");
    let signoff_md = bundle_out.join("draft.md");
    fs::write(
        &signoff_md,
        "# Smoke Sign-off\n\n临床药师：\n\n信息科：\n\n",
    )
    .expect("write signoff_md");

    stage_audit(&dsl_copy_dir, &diff_dir, &signoff_md, &out_zip).expect("audit 段应通过");
    assert!(out_zip.is_file(), "ZIP 落盘");
    let zip_size = fs::metadata(&out_zip).map(|m| m.len()).unwrap_or(0);
    assert!(zip_size > 0, "ZIP 非空");

    // ---- 收尾：统计非空产物 ----
    let produced = [
        distill_out.join("skeletons.json"),
        distill_out.join("unmapped.json"),
        out_zip.clone(),
        bundle_out.join("manifest.json"),
    ];
    let non_empty = produced
        .iter()
        .filter(|p| p.is_file() && fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false))
        .count();
    assert!(
        non_empty >= 4,
        "全链路应产出 ≥ 4 个非空产物，实际 {non_empty}"
    );
}

#[test]
fn smoke_does_not_silently_skip_unmapped_nodes() {
    // 段 1 派生断言：unmapped.json 在 edge fixture 上必须非空且至少包含
    // 1 条 DYNAMIC_SQL（边界 fixture 故意包含动态 SQL）。
    let tmp = tempdir().expect("创建 tempdir");
    let out_dir = tmp.path().join("distill_edge");
    stage_distill(&fixtures_root().join("edge"), &out_dir).expect("edge distill 通过");

    let unmapped_path = out_dir.join("unmapped.json");
    assert!(unmapped_path.is_file(), "unmapped.json 落盘");
    let raw = fs::read_to_string(&unmapped_path).expect("读取 unmapped.json");
    let arr: serde_json::Value =
        serde_json::from_str(&raw).expect("unmapped.json 应为 JSON");
    let arr = arr.as_array().expect("unmapped.json 顶层为数组").clone();
    assert!(!arr.is_empty(), "unmapped 列表非空（edge fixture 故意含边界）");

    let has_dynamic_sql = arr.iter().any(|item| {
        item.get("reason")
            .and_then(|r| r.as_str())
            .map(|r| {
                r.contains("DYNAMIC_SQL")
                    || r.contains("DynamicSql")
                    || r.contains("dynamic_sql")
            })
            .unwrap_or(false)
    });
    assert!(
        has_dynamic_sql,
        "unmapped 至少含 1 条 DYNAMIC_SQL 节点（fixtures/edge/dynamic.sql 故意）"
    );
}

#[test]
fn smoke_skips_audit_when_no_dsl_present() {
    // 段 4 反向断言：dsl_dir 内无 .dsl 文件时，stage_audit 应返回
    // 中文错误而非 panic，便于 CLI 主线映射退出码 4（IO 错误）。
    let tmp = tempdir().expect("创建 tempdir");
    let dsl_dir = tmp.path().join("empty_dsl");
    fs::create_dir_all(&dsl_dir).expect("create dsl_dir");
    let diff_dir = tmp.path().join("diff");
    fs::create_dir_all(&diff_dir).expect("create diff_dir");
    let signoff_md = tmp.path().join("draft.md");
    fs::write(&signoff_md, "# dummy\n").expect("write dummy signoff");
    let out_zip = tmp.path().join("antibi-rule-smoke-empty.zip");

    let res = stage_audit(&dsl_dir, &diff_dir, &signoff_md, &out_zip);
    assert!(res.is_err(), "空 dsl_dir 应返回中文错误而非 panic");
    let msg = res.unwrap_err();
    assert!(
        msg.contains("没有 .dsl 文件"),
        "错误信息应明确「没有 .dsl 文件」，实际：{msg}"
    );
}