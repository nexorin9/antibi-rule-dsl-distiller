use assert_cmd::Command;
use serde_json::Value;
use std::fs;
use tempfile::tempdir;

#[test]
fn offline_demo_runs_full_chain_and_writes_auditable_outputs() {
    let project_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let demo_dir = tempdir().expect("创建 demo 临时目录");
    let output = Command::new("bash")
        .arg(project_root.join("scripts/run_sample.sh"))
        .env("ANTIBI_RULE_DEMO_DIR", demo_dir.path())
        .output()
        .expect("启动 scripts/run_sample.sh");

    assert!(
        output.status.success(),
        "demo 应返回 0\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let expected = [
        demo_dir.path().join("distill/skeletons.json"),
        demo_dir.path().join("distill/unmapped.json"),
        demo_dir.path().join("replay/report.json"),
        demo_dir.path().join("replay/report.md"),
        demo_dir.path().join("diffs/demo-antibiotic-review.diff"),
        demo_dir.path().join("sign-off/draft.md"),
        demo_dir.path().join("antibi-rule-demo.zip"),
    ];
    let non_empty = expected
        .iter()
        .filter(|path| path.is_file() && fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false))
        .count();
    assert!(non_empty >= 4, "应至少生成 4 个非空 demo 产物，实际 {non_empty}");

    let report: Value = serde_json::from_str(
        &fs::read_to_string(demo_dir.path().join("replay/report.json")).expect("读取 benchmark 报告"),
    )
    .expect("benchmark 报告应为 JSON");
    assert_eq!(report["total_events"], 200);
    assert!(report["agree_count"].as_u64().is_some());

    let unmapped: Value = serde_json::from_str(
        &fs::read_to_string(demo_dir.path().join("distill/unmapped.json")).expect("读取 unmapped 报告"),
    )
    .expect("unmapped 报告应为 JSON");
    assert!(unmapped.as_array().is_some_and(|items| !items.is_empty()));

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("30 秒内跑通"), "demo 输出应包含验收标语");
    assert!(stdout.contains("verify 通过"), "demo 输出应确认 ZIP 校验通过");
}
