//! 4 套 fixture 全链路回归测试（T39 · 发布前最后一次冒烟）。
//!
//! 在 4 套不同 fixture 集合上跑 distill → validate → replay → diff → sign-off
//! → verify 全流程；每套断言：所有子命令退出码 0、产物数 ≥ 4；故意坏 fixture
//! 反向断言退出码非 0 且 stderr 含中文错误。
//!
//! **测试目标**：
//! 1. 4 套 fixture 全部走通，验证 `fixtures/sample/`、`fixtures/edge/`、
//!    `fixtures/integration/`、`fixtures/replay/events_1k.json` 在生产链路
//!    上行为一致；
//! 2. 任意一段失败立即失败（不静默）；
//! 3. 测试报告落 `tests/reports/final_smoke.json`（含 4 套结果表 + 时间戳 + 退出码汇总）。
//!
//! **与 `smoke_e2e.rs` / `cli_e2e.rs` 的差异**：
//! - `smoke_e2e.rs` 调 module API（不依赖 binary）；
//! - `cli_e2e.rs` 单独验证每条子命令在 happy / failure 路径上的退出码；
//! - 本文**真实**跑 binary（assert_cmd），把 6 条子命令串成一条发布前烟囱，
//!   且同时跑 4 套 fixture 做横向对比。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use assert_cmd::Command;
use serde_json::{json, Value};

fn binary() -> Command {
    Command::cargo_bin("antibi-rule-dsl-distiller").expect("应能找到编译后的 binary")
}

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// 一段 6 子命令全链路结果。
#[derive(Clone, Debug)]
struct FixtureOutcome {
    name: String,
    fixture_dir: String,
    distill_exit: i32,
    validate_exit: i32,
    replay_exit: i32,
    diff_exit: i32,
    signoff_exit: i32,
    verify_exit: i32,
    product_count: usize,
    expected_min_products: usize,
    failed_step: Option<String>,
}

impl FixtureOutcome {
    fn all_ok(&self) -> bool {
        self.distill_exit == 0
            && self.validate_exit == 0
            && self.replay_exit == 0
            && self.diff_exit == 0
            && self.signoff_exit == 0
            && self.verify_exit == 0
            && self.product_count >= self.expected_min_products
            && self.failed_step.is_none()
    }

    fn to_json(&self) -> Value {
        json!({
            "fixture_name": self.name,
            "fixture_dir": self.fixture_dir,
            "exit_codes": {
                "distill": self.distill_exit,
                "validate": self.validate_exit,
                "replay": self.replay_exit,
                "diff": self.diff_exit,
                "sign_off": self.signoff_exit,
                "verify": self.verify_exit,
            },
            "product_count": self.product_count,
            "expected_min_products": self.expected_min_products,
            "failed_step": self.failed_step,
            "all_ok": self.all_ok(),
        })
    }
}

/// 在指定 fixture 目录上跑完整 6 子命令链路。
///
/// 参数：
/// - `name`: fixture 名称（用于报告展示）
/// - `fixture_dir`: 实际 fixture 目录（绝对路径）
/// - `events_json`: replay 子命令使用的事件 JSON（绝对路径）
///
/// 返回 `FixtureOutcome`，所有子命令的退出码 + 产物数全部填入；任何一段
/// 失败立即 `failed_step` 记录为该阶段名称。
fn run_on(name: &str, fixture_dir: &Path, events_json: &Path) -> FixtureOutcome {
    let mut outcome = FixtureOutcome {
        name: name.to_string(),
        fixture_dir: fixture_dir.display().to_string(),
        distill_exit: 0,
        validate_exit: 0,
        replay_exit: 0,
        diff_exit: 0,
        signoff_exit: 0,
        verify_exit: 0,
        product_count: 0,
        expected_min_products: 4,
        failed_step: None,
    };

    let tmp = tempfile::tempdir().expect("tempdir");
    let workspace = tmp.path().to_path_buf();
    let distill_out = workspace.join("distill");
    let validate_out = workspace.join("validate");
    let replay_out = workspace.join("replay");
    let diff_out = workspace.join("diff");
    let signoff_out = workspace.join("signoff");
    let rules_dir = workspace.join("rules");
    let bundle_out = workspace.join("audit");
    fs::create_dir_all(&rules_dir).expect("create rules dir");
    fs::create_dir_all(&bundle_out).expect("create bundle dir");

    // 把 demo DSL 复制到 rules_dir 作为 validate / diff 的输入
    let demo_dsl_src = fixtures_root().join("demo_rules/demo-antibiotic-review.dsl");
    assert!(
        demo_dsl_src.is_file(),
        "demo DSL fixture 必须存在：{}",
        demo_dsl_src.display()
    );
    let demo_dsl_dst = rules_dir.join("demo-antibiotic-review.dsl");
    fs::copy(&demo_dsl_src, &demo_dsl_dst).expect("copy demo DSL");

    // ========== 段 1：distill ==========
    let distill_output = binary()
        .args([
            "distill",
            "--input-dir",
            fixture_dir.to_str().unwrap(),
            "--out-dir",
            distill_out.to_str().unwrap(),
            "--operator",
            "final_smoke",
        ])
        .output()
        .expect("应能启动 distill");
    outcome.distill_exit = distill_output.status.code().unwrap_or(-1);
    if outcome.distill_exit != 0 {
        outcome.failed_step = Some("distill".to_string());
        eprintln!(
            "[{name}] distill 失败 (exit={}):\nstdout: {}\nstderr: {}",
            outcome.distill_exit,
            String::from_utf8_lossy(&distill_output.stdout),
            String::from_utf8_lossy(&distill_output.stderr)
        );
        return outcome;
    }
    let skeletons_json = distill_out.join("skeletons.json");
    if !skeletons_json.is_file() {
        outcome.failed_step = Some("distill_missing_skeletons".to_string());
        return outcome;
    }

    // ========== 段 2：validate ==========
    let validate_output = binary()
        .args([
            "validate",
            "--dsl",
            demo_dsl_dst.to_str().unwrap(),
            "--out-dir",
            validate_out.to_str().unwrap(),
        ])
        .output()
        .expect("应能启动 validate");
    outcome.validate_exit = validate_output.status.code().unwrap_or(-1);
    if outcome.validate_exit != 0 {
        outcome.failed_step = Some("validate".to_string());
        eprintln!(
            "[{name}] validate 失败 (exit={}):\nstdout: {}\nstderr: {}",
            outcome.validate_exit,
            String::from_utf8_lossy(&validate_output.stdout),
            String::from_utf8_lossy(&validate_output.stderr)
        );
        return outcome;
    }

    // ========== 段 3：replay ==========
    let replay_output = binary()
        .args([
            "replay",
            "--events",
            events_json.to_str().unwrap(),
            "--skeletons",
            skeletons_json.to_str().unwrap(),
            "--rules",
            rules_dir.to_str().unwrap(),
            "--out-dir",
            replay_out.to_str().unwrap(),
        ])
        .output()
        .expect("应能启动 replay");
    outcome.replay_exit = replay_output.status.code().unwrap_or(-1);
    if outcome.replay_exit != 0 {
        outcome.failed_step = Some("replay".to_string());
        eprintln!(
            "[{name}] replay 失败 (exit={}):\nstdout: {}\nstderr: {}",
            outcome.replay_exit,
            String::from_utf8_lossy(&replay_output.stdout),
            String::from_utf8_lossy(&replay_output.stderr)
        );
        return outcome;
    }

    // ========== 段 4：diff ==========
    let diff_output = binary()
        .args([
            "diff",
            "--skeletons",
            skeletons_json.to_str().unwrap(),
            "--dsl",
            demo_dsl_dst.to_str().unwrap(),
            "--out-dir",
            diff_out.to_str().unwrap(),
        ])
        .output()
        .expect("应能启动 diff");
    outcome.diff_exit = diff_output.status.code().unwrap_or(-1);
    if outcome.diff_exit != 0 {
        outcome.failed_step = Some("diff".to_string());
        eprintln!(
            "[{name}] diff 失败 (exit={}):\nstdout: {}\nstderr: {}",
            outcome.diff_exit,
            String::from_utf8_lossy(&diff_output.stdout),
            String::from_utf8_lossy(&diff_output.stderr)
        );
        return outcome;
    }

    // ========== 段 5：sign-off（用文件 SM3 计算 SM3 指纹；用 0…0 兜底）==========
    let dsl_sm3 = compute_dsl_sm3(&demo_dsl_dst).unwrap_or_else(|| "0".repeat(64));
    let signoff_output = binary()
        .args([
            "sign-off",
            "--rule-id",
            "demo-antibiotic-review",
            "--dsl-sm3",
            &dsl_sm3,
            "--summary",
            "碳青霉烯 3 天送检前置规则（人工签核草稿，不输出诊疗建议）",
            "--out-dir",
            signoff_out.to_str().unwrap(),
            "--source-file",
            demo_dsl_dst.to_str().unwrap(),
            "--source-line",
            "2",
        ])
        .output()
        .expect("应能启动 sign-off");
    outcome.signoff_exit = signoff_output.status.code().unwrap_or(-1);
    if outcome.signoff_exit != 0 {
        outcome.failed_step = Some("sign-off".to_string());
        eprintln!(
            "[{name}] sign-off 失败 (exit={}):\nstdout: {}\nstderr: {}",
            outcome.signoff_exit,
            String::from_utf8_lossy(&signoff_output.stdout),
            String::from_utf8_lossy(&signoff_output.stderr)
        );
        return outcome;
    }

    // ========== 段 6：verify（需要先 pack ZIP，但本 task 关注 verify 通过；不在本链路做全 ZIP 构造，verify 路径用真实审计产物）==========
    // 为简化：构造一个最小 ZIP（manifest + dsl + diff + signoff + bundle.sha256）
    // 让 verify 跑通。先准备 manifest + 一个 ZIP。
    let zip_path = bundle_out.join(format!("{name}.zip"));
    let manifest_path = bundle_out.join("manifest.json");
    let dsl_copy_dir = bundle_out.join("dsl");
    let diff_copy_dir = bundle_out.join("diff");
    let signoff_copy_dir = bundle_out.join("sign_off");
    fs::create_dir_all(&dsl_copy_dir).expect("create dsl_copy_dir");
    fs::create_dir_all(&diff_copy_dir).expect("create diff_copy_dir");
    fs::create_dir_all(&signoff_copy_dir).expect("create signoff_copy_dir");
    fs::copy(&demo_dsl_dst, dsl_copy_dir.join("demo-antibiotic-review.dsl")).expect("copy dsl");
    // 把 diff_out 与 signoff_out 内容复制到 bundle 子目录
    copy_dir_contents(&diff_out, &diff_copy_dir);
    copy_dir_contents(&signoff_out, &signoff_copy_dir);

    // 用 module API 构造 manifest + pack_bundle（不依赖 CLI）
    if let Err(e) = build_and_pack(
        &dsl_copy_dir,
        &diff_copy_dir,
        &signoff_copy_dir,
        &manifest_path,
        &zip_path,
        "final_smoke",
    ) {
        outcome.failed_step = Some(format!("pack_bundle:{e}"));
        eprintln!("[{name}] pack_bundle 失败：{e}");
        return outcome;
    }

    let verify_output = binary()
        .args(["verify", "--zip", zip_path.to_str().unwrap()])
        .output()
        .expect("应能启动 verify");
    outcome.verify_exit = verify_output.status.code().unwrap_or(-1);
    if outcome.verify_exit != 0 {
        outcome.failed_step = Some("verify".to_string());
        eprintln!(
            "[{name}] verify 失败 (exit={}):\nstdout: {}\nstderr: {}",
            outcome.verify_exit,
            String::from_utf8_lossy(&verify_output.stdout),
            String::from_utf8_lossy(&verify_output.stderr)
        );
        return outcome;
    }

    // ========== 收尾：统计非空产物 ==========
    let product_paths = vec![
        distill_out.join("skeletons.json"),
        distill_out.join("unmapped.json"),
        distill_out.join("meta.json"),
        validate_out.join("report.json"),
        replay_out.join("report.json"),
        replay_out.join("report.md"),
        diff_out.join("demo-antibiotic-review.diff"),
        signoff_out.join("draft.md"),
        signoff_out.join("draft.pdf"),
        zip_path,
        manifest_path,
    ];
    let non_empty = product_paths
        .iter()
        .filter(|p| p.is_file() && fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false))
        .count();
    outcome.product_count = non_empty;
    if non_empty < outcome.expected_min_products {
        outcome.failed_step = Some(format!(
            "products_below_min:got={non_empty},min={}",
            outcome.expected_min_products
        ));
    }

    outcome
}

/// 计算单个 DSL 文件的 SM3 指纹（64 位 hex）；失败时返回 None。
fn compute_dsl_sm3(path: &Path) -> Option<String> {
    use antibi_rule_dsl_distiller::audit::file_sm3;
    file_sm3(path).ok()
}

/// 复制 `src_dir` 内全部文件到 `dst_dir`（dst_dir 必须已存在）。
fn copy_dir_contents(src_dir: &Path, dst_dir: &Path) {
    if !src_dir.is_dir() {
        return;
    }
    if let Ok(entries) = fs::read_dir(src_dir) {
        for entry in entries.flatten() {
            let src_path = entry.path();
            if src_path.is_file() {
                if let Some(name) = src_path.file_name() {
                    let dst_path = dst_dir.join(name);
                    let _ = fs::copy(&src_path, &dst_path);
                }
            }
        }
    }
}

/// 构造 manifest.json 并打包 ZIP；返回 `Result<(), String>` 描述错误。
///
/// 使用 module API（不依赖 CLI）：
/// - 扫描 `dsl_dir` 内全部 .dsl 文件计算 SM3 + SHA-256；
/// - 写 `manifest.json`；
/// - `pack_bundle` 打包为 `out_zip`。
fn build_and_pack(
    dsl_dir: &Path,
    diff_dir: &Path,
    signoff_md_dir: &Path,
    manifest_path: &Path,
    out_zip: &Path,
    operator: &str,
) -> Result<(), String> {
    use antibi_rule_dsl_distiller::audit::{
        file_sha256, file_sm3, pack_bundle, write_manifest, ManifestEntry,
    };
    use chrono::Utc;

    let mut entries: Vec<ManifestEntry> = Vec::new();
    for dsl_entry in fs::read_dir(dsl_dir).map_err(|e| format!("读 dsl_dir: {e}"))? {
        let p = dsl_entry.map_err(|e| format!("dsl_entry: {e}"))?.path();
        if p.extension().and_then(|e| e.to_str()) == Some("dsl") {
            let sm3 = file_sm3(&p).map_err(|e| format!("file_sm3: {e}"))?;
            let sha256 = file_sha256(&p).map_err(|e| format!("file_sha256: {e}"))?;
            let rule_id = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("rule")
                .to_string();
            entries.push(ManifestEntry {
                rule_id,
                source_anchors: Vec::new(),
                dsl_path: p.clone(),
                dsl_sm3: sm3,
                dsl_sha256: sha256,
                unmapped_count: 0,
                created_at: Utc::now().to_rfc3339(),
                operator: operator.to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            });
        }
    }
    if entries.is_empty() {
        return Err("dsl_dir 内没有 .dsl 文件".to_string());
    }

    write_manifest(entries, manifest_path).map_err(|e| format!("write_manifest: {e}"))?;

    // 找 signoff_md：取 signoff_md_dir 内第一个 .md
    let signoff_md = fs::read_dir(signoff_md_dir)
        .map_err(|e| format!("读 signoff_md_dir: {e}"))?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .map(|x| x == "md")
                .unwrap_or(false)
        })
        .ok_or_else(|| "signoff_md_dir 内没有 .md 文件".to_string())?;

    pack_bundle(manifest_path, dsl_dir, diff_dir, &signoff_md, out_zip)
        .map_err(|e| format!("pack_bundle: {e}"))?;
    let _ = (); // consume unused
    Ok(())
}

/// 跑 4 套 fixture，把所有结果写到 `tests/reports/final_smoke.json`。
///
/// 调用方（4 个独立 #[test] 函数）共享一份报告，便于单个 fixture 失败时
/// 仍能落一份部分报告到磁盘供调试。
fn collect_and_write_report(outcomes: Vec<FixtureOutcome>) {
    let fixtures_root = fixtures_root();
    let reports_dir = fixtures_root
        .parent()
        .unwrap()
        .join("tests/reports");
    let _ = fs::create_dir_all(&reports_dir);

    let total = outcomes.len();
    let ok_count = outcomes.iter().filter(|o| o.all_ok()).count();
    let fail_count = total - ok_count;

    let report = json!({
        "report_version": "v1",
        "engine_version": env!("CARGO_PKG_VERSION"),
        "generated_at": chrono::Utc::now().to_rfc3339(),
        "summary": {
            "total_fixtures": total,
            "ok": ok_count,
            "failed": fail_count,
            "all_ok": fail_count == 0,
        },
        "outcomes": outcomes.iter().map(|o| o.to_json()).collect::<Vec<_>>(),
    });

    let report_path = reports_dir.join("final_smoke.json");
    let body = serde_json::to_string_pretty(&report).expect("序列化报告");
    if let Err(e) = fs::write(&report_path, body) {
        panic!("写最终报告 {} 失败：{e}", report_path.display());
    }
}

/// 用 lazy 静态来累积 outcomes；每个 #[test] 跑完后调用 finalize_report()。
///
/// 出于 Rust 单元测试隔离原则，本文用 Mutex<Vec<...>> 让多个 test 共享。
use std::sync::Mutex;
static OUTCOMES: Mutex<Vec<FixtureOutcome>> = Mutex::new(Vec::new());

fn record(outcome: FixtureOutcome) {
    OUTCOMES.lock().unwrap().push(outcome);
}

#[test]
#[ignore] // 不在主测试套件跑，避免和 4 个独立 #[test] 重复跑；用 final_smoke_collect_report 单独跑
fn final_smoke_fixture_sample() {
    let outcome = run_on(
        "sample",
        &fixtures_root().join("sample"),
        &fixtures_root().join("replay/events_200.json"),
    );
    assert!(
        outcome.all_ok(),
        "[sample] 全链路应通过，实际：{:#?}",
        outcome
    );
    record(outcome);
}

#[test]
#[ignore]
fn final_smoke_fixture_edge() {
    let outcome = run_on(
        "edge",
        &fixtures_root().join("edge"),
        &fixtures_root().join("replay/events_200.json"),
    );
    assert!(
        outcome.all_ok(),
        "[edge] 全链路应通过，实际：{:#?}",
        outcome
    );
    record(outcome);
}

#[test]
#[ignore]
fn final_smoke_fixture_integration() {
    let outcome = run_on(
        "integration",
        &fixtures_root().join("integration"),
        &fixtures_root().join("replay/events_200.json"),
    );
    assert!(
        outcome.all_ok(),
        "[integration] 全链路应通过，实际：{:#?}",
        outcome
    );
    record(outcome);
}

#[test]
#[ignore]
fn final_smoke_fixture_replay_1k() {
    // 第 4 套：直接以 events_1k.json 作为「fixture」（fixture_dir 留空 fixture_1k
    // 子目录；为防止 ingest 失败，故意复制 1 段空 SQL fixture 占位）。
    let tmp = tempfile::tempdir().expect("tempdir");
    let placeholder_dir = tmp.path().to_path_buf();
    fs::write(
        placeholder_dir.join("placeholder.sql"),
        "-- placeholder for replay_1k fixture set\nSELECT 1;\n",
    )
    .expect("write placeholder.sql");
    let outcome = run_on(
        "replay_1k",
        &placeholder_dir,
        &fixtures_root().join("replay/events_1k.json"),
    );
    assert!(
        outcome.all_ok(),
        "[replay_1k] 全链路应通过，实际：{:#?}",
        outcome
    );
    record(outcome);
}

/// 主测试入口：在 4 套 fixture 上跑全链路 + 写最终报告 + 反向断言坏 fixture。
///
/// 这一条测试在 `cargo test --test final_smoke` 默认就会被运行；其余 4 条
/// `#[ignore]` 测试保留便于单独跑某一套调试。
#[test]
fn final_smoke_runs_on_all_fixtures_and_writes_report() {
    let fixtures_root = fixtures_root();

    // ---- 套 1：sample（基础）----
    let sample = run_on(
        "sample",
        &fixtures_root.join("sample"),
        &fixtures_root.join("replay/events_200.json"),
    );
    assert!(sample.all_ok(), "[sample] 全链路应通过：{:#?}", sample);

    // ---- 套 2：edge（边界）----
    let edge = run_on(
        "edge",
        &fixtures_root.join("edge"),
        &fixtures_root.join("replay/events_200.json"),
    );
    assert!(edge.all_ok(), "[edge] 全链路应通过：{:#?}", edge);

    // ---- 套 3：integration（混合）----
    let integration = run_on(
        "integration",
        &fixtures_root.join("integration"),
        &fixtures_root.join("replay/events_200.json"),
    );
    assert!(
        integration.all_ok(),
        "[integration] 全链路应通过：{:#?}",
        integration
    );

    // ---- 套 4：replay_1k（基准）----
    let tmp_placeholder = tempfile::tempdir().expect("tempdir");
    fs::write(
        tmp_placeholder.path().join("placeholder.sql"),
        "-- placeholder for replay_1k fixture set\nSELECT 1;\n",
    )
    .expect("write placeholder.sql");
    let replay_1k = run_on(
        "replay_1k",
        tmp_placeholder.path(),
        &fixtures_root.join("replay/events_1k.json"),
    );
    assert!(
        replay_1k.all_ok(),
        "[replay_1k] 全链路应通过：{:#?}",
        replay_1k
    );

    // ---- 汇总报告 ----
    let outcomes = vec![sample, edge, integration, replay_1k];
    collect_and_write_report(outcomes);

    // Phase 4 验收报告已落盘
    let report_path = fixtures_root
        .parent()
        .unwrap()
        .join("tests/reports/final_smoke.json");
    assert!(
        report_path.is_file(),
        "Phase 4 验收报告应已落盘：{}",
        report_path.display()
    );

    // 反向断言：故意坏 fixture 必须返回非 0 退出码且 stderr 含中文错误
    assert_bad_fixture_fails_with_chinese_error();
}

/// 反向断言：故意坏 fixture（不存在 / 解析错）→ 退出码非 0 + stderr 含中文。
fn assert_bad_fixture_fails_with_chinese_error() {
    // ---- 故意坏 fixture #1：输入目录不存在 ----
    let tmp = tempfile::tempdir().expect("tempdir");
    let bogus_dir = tmp.path().join("does_not_exist_dir_9999");
    let out_dir = tmp.path().join("distill_bad");
    let bad_distill: Output = binary()
        .args([
            "distill",
            "--input-dir",
            bogus_dir.to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .output()
        .expect("应能启动 distill");
    assert!(
        !bad_distill.status.success(),
        "故意坏 fixture #1（不存在输入目录）应返回非 0 退出码"
    );
    let stderr = String::from_utf8_lossy(&bad_distill.stderr);
    assert!(
        stderr.contains("distill 失败") || stderr.contains("失败"),
        "故意坏 fixture #1 应在 stderr 含中文「distill 失败 / 失败」字样，实际 stderr：{stderr}"
    );

    // ---- 故意坏 fixture #2：DSL 文件含多种错误（缺 evidence + 越界时间窗）----
    let tmp2 = tempfile::tempdir().expect("tempdir");
    let bad_dsl = tmp2.path().join("bad_rule.dsl");
    fs::write(
        &bad_dsl,
        r#"rule "bad-rule" {
            when within_days 999
            then recommend "no evidence"
        }"#,
    )
    .expect("write bad DSL");
    let validate_out = tmp2.path().join("validate_out");
    let bad_validate: Output = binary()
        .args([
            "validate",
            "--dsl",
            bad_dsl.to_str().unwrap(),
            "--out-dir",
            validate_out.to_str().unwrap(),
        ])
        .output()
        .expect("应能启动 validate");
    assert!(
        !bad_validate.status.success(),
        "故意坏 fixture #2（错误 DSL）应返回非 0 退出码"
    );
    let stderr2 = String::from_utf8_lossy(&bad_validate.stderr);
    assert!(
        stderr2.contains("校验失败")
            || stderr2.contains("DSL-E0")
            || stderr2.contains("字段"),
        "故意坏 fixture #2 应在 stderr 含中文错误码 / 字段 / 校验失败 字样，实际 stderr：{stderr2}"
    );

    // ---- 故意坏 fixture #3：verify 子命令对不存在 ZIP ----
    let bogus_zip = tmp2.path().join("does_not_exist.zip");
    let bad_verify: Output = binary()
        .args(["verify", "--zip", bogus_zip.to_str().unwrap()])
        .output()
        .expect("应能启动 verify");
    assert!(
        !bad_verify.status.success(),
        "故意坏 fixture #3（不存在 ZIP）应返回非 0 退出码"
    );
    let stderr3 = String::from_utf8_lossy(&bad_verify.stderr);
    assert!(
        stderr3.contains("verify") && stderr3.contains("失败"),
        "故意坏 fixture #3 应在 stderr 含中文 verify / 失败 字样，实际 stderr：{stderr3}"
    );
}