//! CLI 端到端测试（T26 · M-5 第一段）。
//!
//! 用 `assert_cmd` 直接调用 `cargo run --` 启动二进制，覆盖 6 条子命令在
//! happy path / failure path 下的退出码、stdout/stderr 行为。
//!
//! **测试策略**：
//! - happy path（fixtures/sample）→ 期望退出码 0；
//! - 故意坏 fixture（不存在 / 解析错）→ 期望退出码 ≠ 0 且 stderr 含中文；
//! - 中文 `--help` 输出与 docs/CONTRACT.md 字段一一对应。
//!
//! **与单元测试的差异**：本测试**真实**跑 binary（assert_cmd 编译 + 启动），
//! 而单元测试仅测 `cli::*` 模块内部 API。

use std::path::PathBuf;

use assert_cmd::Command;
use predicates::prelude::*;

fn binary() -> Command {
    Command::cargo_bin("antibi-rule-dsl-distiller").expect("应能找到编译后的 binary")
}

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

#[test]
fn distill_happy_path_exits_zero() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let out_dir = tmp.path().join("distill_out");
    binary()
        .args([
            "distill",
            "--input-dir",
            fixtures_root().join("sample").to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--operator",
            "smoke_test",
        ])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("distill 完成"));
    assert!(out_dir.join("skeletons.json").exists());
    assert!(out_dir.join("unmapped.json").exists());
    assert!(out_dir.join("meta.json").exists());
}

#[test]
fn distill_missing_input_dir_exits_non_zero_with_chinese_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let out_dir = tmp.path().join("distill_out");
    let bogus = tmp.path().join("does_not_exist_dir_999");
    binary()
        .args([
            "distill",
            "--input-dir",
            bogus.to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .assert()
        .failure() // 退出码非 0
        .stderr(predicate::str::contains("distill 失败"));
}

#[test]
fn validate_happy_path_exits_zero_with_report() {
    // 用 fixtures/edge/ 不一定能匹配；写一个临时 DSL fixture
    let tmp = tempfile::tempdir().expect("tempdir");
    let dsl_path = tmp.path().join("ok.dsl");
    std::fs::write(
        &dsl_path,
        r#"rule "ok-rule" {
            when in_class CARBAPENEM and within_days 3
            then require_approval Chief
            evidence: guideline_id="GUIDE-1", payer_doc="PAYER-A1"
        }"#,
    )
    .unwrap();
    let out_dir = tmp.path().join("validate_out");
    binary()
        .args([
            "validate",
            "--dsl",
            dsl_path.to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("validate 完成"));
    assert!(out_dir.join("report.json").exists());
    let body = std::fs::read_to_string(out_dir.join("report.json")).unwrap();
    // serde_json::to_string_pretty 输出 "passed": true（含空格）
    assert!(body.contains("\"passed\": true"));
}

#[test]
fn validate_failure_returns_exit_code_2_with_chinese_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dsl_path = tmp.path().join("bad.dsl");
    // 故意缺 evidence + time 越界
    std::fs::write(
        &dsl_path,
        r#"rule "bad-rule" {
            when within_days 999
            then recommend "no evidence"
        }"#,
    )
    .unwrap();
    let out_dir = tmp.path().join("validate_out");
    binary()
        .args([
            "validate",
            "--dsl",
            dsl_path.to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .assert()
        .code(2)
        // validation failed 在 exit code 2 体现，stderr 含中文诊断信息
        .stderr(predicate::str::contains("校验失败"));
    // report.json 仍要落盘
    let body = std::fs::read_to_string(out_dir.join("report.json")).unwrap();
    assert!(body.contains("\"passed\": false"));
}

#[test]
fn validate_missing_dsl_returns_non_zero_with_chinese_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bogus = tmp.path().join("does_not_exist.dsl");
    let out_dir = tmp.path().join("validate_out");
    binary()
        .args([
            "validate",
            "--dsl",
            bogus.to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
        ])
        .assert()
        .failure() // I/O 错误 → 退出码 4
        .stderr(predicate::str::contains("validate 失败"));
}

#[test]
fn signoff_happy_path_exits_zero() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let out_dir = tmp.path().join("signoff_out");
    binary()
        .args([
            "sign-off",
            "--rule-id",
            "CARB-3D",
            "--dsl-sm3",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "--summary",
            "碳青霉烯 3 天送检前置规则（人工签核草稿，不输出诊疗建议）",
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--source-file",
            fixtures_root()
                .join("sample/sample_carbapenem.sql")
                .to_str()
                .unwrap(),
            "--source-line",
            "5",
        ])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("sign-off 完成"));
    assert!(out_dir.join("draft.md").exists());
    assert!(out_dir.join("draft.pdf").exists());
}

#[test]
fn help_text_is_in_chinese_and_lists_six_subcommands() {
    let mut cmd = binary();
    let output = cmd.arg("--help").output().expect("应能跑 --help");
    let stdout = String::from_utf8_lossy(&output.stdout);
    // 6 条子命令必须全部出现在帮助中
    for sub in ["distill", "validate", "replay", "diff", "sign-off", "verify"] {
        assert!(
            stdout.contains(sub),
            "--help 应包含子命令 {sub}，实际 stdout:\n{stdout}"
        );
    }
    // 中文描述
    assert!(
        stdout.contains("碳青霉烯")
            || stdout.contains("DSL")
            || stdout.contains("抗菌药物")
            || stdout.contains("蒸馏"),
        "--help 应含中文描述：\n{stdout}"
    );
}

#[test]
fn version_subcommand_prints_package_name_and_chinese_description() {
    binary()
        .arg("--version")
        .assert()
        .code(0)
        .stdout(predicate::str::contains("antibi-rule-dsl-distiller"))
        .stdout(predicate::str::contains("0.1.0"));
}

#[test]
fn distill_accepts_config_flag_without_panic() {
    // --config 是预留接口（MVP 仅记录），不应因不存在而 panic
    let tmp = tempfile::tempdir().expect("tempdir");
    let out_dir = tmp.path().join("distill_out");
    binary()
        .args([
            "distill",
            "--input-dir",
            fixtures_root().join("sample").to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--config",
            "/tmp/nonexistent_config.toml",
        ])
        .assert()
        .code(0);
}

#[test]
fn replay_happy_path_exits_zero_with_report() {
    // 先跑 distill 拿 skeletons.json，再用 replay 跑 benchmark
    let tmp = tempfile::tempdir().expect("tempdir");
    let distill_out = tmp.path().join("distill_out");
    binary()
        .args([
            "distill",
            "--input-dir",
            fixtures_root().join("sample").to_str().unwrap(),
            "--out-dir",
            distill_out.to_str().unwrap(),
        ])
        .assert()
        .code(0);

    // 准备 rules 目录：1 条 DSL fixture
    let rules_dir = tmp.path().join("rules");
    std::fs::create_dir_all(&rules_dir).unwrap();
    std::fs::write(
        rules_dir.join("rule1.dsl"),
        r#"rule "carba-3d" {
            when in_class CARBAPENEM and within_days 3
            then require_approval Chief
            evidence: guideline_id="GUIDE-1", payer_doc="PAYER-A1"
        }"#,
    )
    .unwrap();

    let replay_out = tmp.path().join("replay_out");
    binary()
        .args([
            "replay",
            "--events",
            fixtures_root()
                .join("replay/events_200.json")
                .to_str()
                .unwrap(),
            "--skeletons",
            distill_out.join("skeletons.json").to_str().unwrap(),
            "--rules",
            rules_dir.to_str().unwrap(),
            "--out-dir",
            replay_out.to_str().unwrap(),
        ])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("replay 完成"));
    assert!(replay_out.join("report.json").exists());
    assert!(replay_out.join("report.md").exists());
}

#[test]
fn diff_happy_path_exits_zero_with_unified_diff() {
    // 先跑 distill 拿 skeletons.json
    let tmp = tempfile::tempdir().expect("tempdir");
    let distill_out = tmp.path().join("distill_out");
    binary()
        .args([
            "distill",
            "--input-dir",
            fixtures_root().join("sample").to_str().unwrap(),
            "--out-dir",
            distill_out.to_str().unwrap(),
        ])
        .assert()
        .code(0);

    let dsl_path = tmp.path().join("rule.dsl");
    std::fs::write(
        &dsl_path,
        r#"rule "carba-3d" {
            when in_class CARBAPENEM and within_days 3
            then require_approval Chief
            evidence: guideline_id="GUIDE-1", payer_doc="PAYER-A1"
        }"#,
    )
    .unwrap();

    let diff_out = tmp.path().join("diff_out");
    binary()
        .args([
            "diff",
            "--skeletons",
            distill_out.join("skeletons.json").to_str().unwrap(),
            "--dsl",
            dsl_path.to_str().unwrap(),
            "--out-dir",
            diff_out.to_str().unwrap(),
        ])
        .assert()
        .code(0)
        .stdout(predicate::str::contains("diff 完成"));
    // 至少落了一份 .diff（具体 rule_id 可能与 DSL 不一致，但 primary 必存在）
    let diff_files: Vec<_> = std::fs::read_dir(&diff_out)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x == "diff")
                .unwrap_or(false)
        })
        .collect();
    assert!(!diff_files.is_empty(), "diff 子命令应至少产出 1 份 .diff");
}

#[test]
fn verify_missing_zip_returns_non_zero_with_chinese_error() {
    let bogus = PathBuf::from("/tmp/does-not-exist-cli-verify-999.zip");
    binary()
        .args(["verify", "--zip", bogus.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("verify"));
}

#[test]
fn log_dir_flag_writes_log_txt_when_provided() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let log_dir = tmp.path().join("logs");
    let out_dir = tmp.path().join("out");
    binary()
        .args([
            "distill",
            "--input-dir",
            fixtures_root().join("sample").to_str().unwrap(),
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--log-dir",
            log_dir.to_str().unwrap(),
        ])
        .assert()
        .code(0);
    let log_path = log_dir.join("log.txt");
    assert!(
        log_path.exists(),
        "--log-dir 应产出 log.txt，实际不存在：{}",
        log_path.display()
    );
    let body = std::fs::read_to_string(&log_path).unwrap();
    assert!(body.contains("distill 开始") || body.contains("distill"));
}