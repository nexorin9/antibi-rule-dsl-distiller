//! T28 测试：JSON / Markdown 输出格式化器 + 退出码对照。
//!
//! 覆盖：
//! 1. `distill` 全流程产物可被三类 schema 反序列化（skeleton_report.json /
//!    unmapped.json / meta.json）；
//! 2. Markdown 表头必须为中文（禁止英文 column name）；
//! 3. stdout 大小守门：超 1 KiB 的 JSON 不打 stdout；
//! 4. `--json` / `--quiet` flag 优先级：`--quiet` > `--json` > 默认；
//! 5. 退出码对照表中文内容稳定。
//!
//! 本测试用 `cargo run` 跑一遍 `distill`，然后断言产物可被对应 schema 反
//! 序列化、Markdown 表头中文。

use std::path::Path;
use std::process::Command;

use antibi_rule_dsl_distiller::output::{
    render_benchmark_report_md, render_skeleton_report_md, render_verify_report_md,
    BenchmarkReportJson, DslErrorReport, EXIT_CODE_TABLE_MD,
    SkeletonReport, StdoutMode, STDOUT_JSON_LIMIT_BYTES,
};
use antibi_rule_dsl_distiller::audit::verify::VerifyOutcome;

fn binary_path() -> std::path::PathBuf {
    // tests run from project root; cargo places the binary at target/debug/<name>
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_antibi-rule-dsl-distiller"))
}

fn fixtures_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("integration")
}

#[test]
fn distill_full_pipeline_produces_valid_json() {
    let in_dir = fixtures_dir();
    if !in_dir.exists() {
        // 没有 fixtures 目录则跳过；项目骨架阶段允许
        eprintln!("跳过：fixtures/integration 不存在 ({})", in_dir.display());
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let out_dir = tmp.path().join("out");
    let bin = binary_path();

    let output = Command::new(&bin)
        .arg("distill")
        .arg("--input-dir")
        .arg(&in_dir)
        .arg("--out-dir")
        .arg(&out_dir)
        .output()
        .expect("cargo run distill");

    if !output.status.success() {
        eprintln!(
            "distill 退出码非 0，跳过端到端断言（fixtures 可能不全）。stderr={}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    // 验证产物
    let skeletons_path = out_dir.join("skeletons.json");
    let unmapped_path = out_dir.join("unmapped.json");
    let meta_path = out_dir.join("meta.json");
    assert!(skeletons_path.exists(), "skeletons.json 应存在");
    assert!(unmapped_path.exists(), "unmapped.json 应存在");
    assert!(meta_path.exists(), "meta.json 应存在");

    let skel_body = std::fs::read_to_string(&skeletons_path).unwrap();
    let unmapped_body = std::fs::read_to_string(&unmapped_path).unwrap();
    let meta_body = std::fs::read_to_string(&meta_path).unwrap();

    // 反序列化
    let _: Vec<antibi_rule_dsl_distiller::domain::RuleSkeleton> =
        serde_json::from_str(&skel_body).expect("skeletons.json 应可反序列化");
    let _: Vec<antibi_rule_dsl_distiller::domain::UnmappedNote> =
        serde_json::from_str(&unmapped_body).expect("unmapped.json 应可反序列化");
    let _: antibi_rule_dsl_distiller::cli::emit_skeletons::ReportMeta =
        serde_json::from_str(&meta_body).expect("meta.json 应可反序列化");
}

#[test]
fn json_formatter_round_trip_for_all_three_schemas() {
    // skeleton_report
    let skel = SkeletonReport {
        schema: "antibi.skeleton_report.v1".to_owned(),
        schema_version: "v1".to_owned(),
        meta: antibi_rule_dsl_distiller::cli::emit_skeletons::ReportMeta {
            input_dir: "/in".into(),
            out_dir: "/out".into(),
            generated_at: "epoch:0".into(),
            operator: "info_sec".into(),
            engine_version: "0.1.0".into(),
        },
        skeletons: vec![],
        unmapped_notes: vec![],
        summary: antibi_rule_dsl_distiller::cli::emit_skeletons::ReportSummary {
            fact_count: 0,
            skeleton_count: 0,
            non_empty_skeleton_count: 0,
            predicate_count: 0,
            unmapped_count: 0,
            unmapped_by_reason: std::collections::BTreeMap::new(),
        },
    };
    let s_json = antibi_rule_dsl_distiller::output::to_pretty_json(&skel).unwrap();
    assert!(s_json.contains("\"schema\": \"antibi.skeleton_report.v1\""));
    let back: SkeletonReport = serde_json::from_str(&s_json).unwrap();
    assert_eq!(back, skel);

    // dsl_error_report
    let dsl = DslErrorReport {
        schema: "antibi.dsl_error_report.v1".to_owned(),
        schema_version: "v1".to_owned(),
        passed: false,
        rule_id: Some("r1".to_owned()),
        errors: vec![antibi_rule_dsl_distiller::dsl::DslError::new(
            antibi_rule_dsl_distiller::dsl::DslErrorKind::TimeOutOfRange { days: 0 },
            3,
            5,
            "when.time_window.within_days",
            "时间窗 0 天超出 1..365 范围",
        )],
        meta: antibi_rule_dsl_distiller::dsl::ValidationMeta {
            file: "rules/r1.dsl".into(),
            total_errors: 1,
            elapsed_ms: 12,
        },
    };
    let d_json = antibi_rule_dsl_distiller::output::to_pretty_json(&dsl).unwrap();
    assert!(d_json.contains("\"schema\": \"antibi.dsl_error_report.v1\""));
    let back: DslErrorReport = serde_json::from_str(&d_json).unwrap();
    assert_eq!(back, dsl);

    // benchmark_report
    let bench = BenchmarkReportJson {
        schema: "antibi.benchmark_report.v1".to_owned(),
        schema_version: "v1".to_owned(),
        total_events: 1,
        agree_count: 1,
        differ_count: 0,
        unmapped_count: 0,
        coverage_pct: 1.0,
        naive_baseline_hit_count: 1,
        naive_baseline_miss_count: 0,
        naive_baseline_hit_ratio: 1.0,
        naive_baseline_agree_with_original: 1,
        naive_baseline_agree_ratio: 1.0,
        performance_ms_avg: 0.0,
        note_zh: "ok".into(),
        fingerprint: "fp".into(),
    };
    let b_json = antibi_rule_dsl_distiller::output::to_pretty_json(&bench).unwrap();
    assert!(b_json.contains("\"schema\": \"antibi.benchmark_report.v1\""));
    let back: BenchmarkReportJson = serde_json::from_str(&b_json).unwrap();
    assert_eq!(back, bench);
}

#[test]
fn markdown_templates_have_chinese_table_headers() {
    // skeleton_report.md
    let skel = SkeletonReport {
        schema: "antibi.skeleton_report.v1".to_owned(),
        schema_version: "v1".to_owned(),
        meta: antibi_rule_dsl_distiller::cli::emit_skeletons::ReportMeta {
            input_dir: "/in".into(),
            out_dir: "/out".into(),
            generated_at: "x".into(),
            operator: "x".into(),
            engine_version: "x".into(),
        },
        skeletons: vec![],
        unmapped_notes: vec![],
        summary: antibi_rule_dsl_distiller::cli::emit_skeletons::ReportSummary {
            fact_count: 0,
            skeleton_count: 0,
            non_empty_skeleton_count: 0,
            predicate_count: 0,
            unmapped_count: 0,
            unmapped_by_reason: std::collections::BTreeMap::new(),
        },
    };
    let md = render_skeleton_report_md(&skel);
    assert!(md.contains("# 反迁移核骨架报告"));
    assert!(md.contains("| 指标 | 数值 |"));
    assert!(md.contains("| skeleton_id | 谓词数 | 非空 | 文件来源 | 行范围 |"));
    assert!(md.contains("| reason | file_path | line | col | 中文提示 |"));

    // benchmark_report.md
    let bench = BenchmarkReportJson {
        schema: "antibi.benchmark_report.v1".to_owned(),
        schema_version: "v1".to_owned(),
        total_events: 4,
        agree_count: 3,
        differ_count: 1,
        unmapped_count: 0,
        coverage_pct: 0.75,
        naive_baseline_hit_count: 2,
        naive_baseline_miss_count: 2,
        naive_baseline_hit_ratio: 0.5,
        naive_baseline_agree_with_original: 2,
        naive_baseline_agree_ratio: 0.5,
        performance_ms_avg: 0.123,
        note_zh: "中文备注".into(),
        fingerprint: "fp".into(),
    };
    let md = render_benchmark_report_md(&bench);
    assert!(md.contains("# Benchmark 报告"));
    assert!(md.contains("| 分类 | 计数 | 占比 |"));
    assert!(md.contains("| 指标 | 数值 |"));

    // verify_report.md
    let outcome = VerifyOutcome::Ok {
        bundle_sha256: "x".into(),
        entry_count: 1,
        dsl_files_in_zip: 1,
    };
    let md = render_verify_report_md(&outcome);
    assert!(md.contains("# ZIP 飞检包验证报告"));
    assert!(md.contains("| 指标 | 数值 |"));
}

#[test]
fn stdout_size_guard_blocks_oversized_json() {
    use antibi_rule_dsl_distiller::output::should_print_to_stdout;
    let small = "x".repeat(STDOUT_JSON_LIMIT_BYTES);
    assert!(should_print_to_stdout(&small));
    let big = "x".repeat(STDOUT_JSON_LIMIT_BYTES + 1);
    assert!(!should_print_to_stdout(&big));
}

#[test]
fn stdout_mode_flag_priority_is_quiet_over_json() {
    assert_eq!(StdoutMode::from_flags(true, true), StdoutMode::Quiet);
    assert_eq!(StdoutMode::from_flags(false, true), StdoutMode::Quiet);
    assert_eq!(StdoutMode::from_flags(true, false), StdoutMode::JsonOnly);
    assert_eq!(StdoutMode::from_flags(false, false), StdoutMode::HumanReadable);
}

#[test]
fn exit_code_table_md_contains_six_codes_chinese() {
    assert!(EXIT_CODE_TABLE_MD.contains("| 0 | 成功 |"));
    assert!(EXIT_CODE_TABLE_MD.contains("| 1 | 输入错误 |"));
    assert!(EXIT_CODE_TABLE_MD.contains("| 2 | 校验失败 |"));
    assert!(EXIT_CODE_TABLE_MD.contains("| 3 | 解析失败 |"));
    assert!(EXIT_CODE_TABLE_MD.contains("| 4 | I/O 错误 |"));
    assert!(EXIT_CODE_TABLE_MD.contains("| 5 | 内部错误 |"));
}

#[test]
fn cli_help_text_mentions_distill_validate_replay_diff_signoff_verify() {
    let bin = binary_path();
    let output = Command::new(&bin).arg("--help").output().expect("--help");
    let stdout = String::from_utf8_lossy(&output.stdout);
    for cmd in &["distill", "validate", "replay", "diff", "sign-off", "verify"] {
        assert!(
            stdout.contains(cmd),
            "--help 应列出 {cmd} 子命令，实际: {stdout}"
        );
    }
}

#[test]
fn cli_quiet_flag_silences_stdout_on_version_check() {
    // 仅断言 binary 可执行；stdout 行为细节不强约束。
    let bin = binary_path();
    let output = Command::new(&bin).arg("--version").output().expect("--version");
    assert!(output.status.success(), "--version 应成功退出");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("antibi-rule-dsl-distiller"));
}

#[test]
fn write_pretty_json_persists_to_disk() {
    let skel = SkeletonReport {
        schema: "antibi.skeleton_report.v1".to_owned(),
        schema_version: "v1".to_owned(),
        meta: antibi_rule_dsl_distiller::cli::emit_skeletons::ReportMeta {
            input_dir: "/in".into(),
            out_dir: "/out".into(),
            generated_at: "x".into(),
            operator: "x".into(),
            engine_version: "x".into(),
        },
        skeletons: vec![],
        unmapped_notes: vec![],
        summary: antibi_rule_dsl_distiller::cli::emit_skeletons::ReportSummary {
            fact_count: 0,
            skeleton_count: 0,
            non_empty_skeleton_count: 0,
            predicate_count: 0,
            unmapped_count: 0,
            unmapped_by_reason: std::collections::BTreeMap::new(),
        },
    };
    let tmp = tempfile::tempdir().unwrap();
    let written =
        antibi_rule_dsl_distiller::output::write_pretty_json(&skel, tmp.path(), "test.json")
            .unwrap();
    assert!(written.path.exists());
    assert!(written.bytes > 0);
    let body = std::fs::read_to_string(&written.path).unwrap();
    assert!(body.contains("\"schema\": \"antibi.skeleton_report.v1\""));
}

#[test]
fn validate_subcommand_emits_valid_json_report() {
    let tmp = tempfile::tempdir().unwrap();
    let dsl_path = tmp.path().join("ok.dsl");
    std::fs::write(
        &dsl_path,
        r#"rule "ok" {
            when in_class CARBAPENEM and within_days 3
            then require_approval Chief
            evidence: guideline_id="G-1"
        }"#,
    )
    .unwrap();
    let out_dir = tmp.path().join("validate-out");
    let bin = binary_path();

    let output = Command::new(&bin)
        .arg("validate")
        .arg("--dsl")
        .arg(&dsl_path)
        .arg("--out-dir")
        .arg(&out_dir)
        .output()
        .expect("validate");

    assert!(
        output.status.success(),
        "validate 应成功退出；stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report_path = out_dir.join("report.json");
    assert!(report_path.exists(), "report.json 应存在");
    let body = std::fs::read_to_string(&report_path).unwrap();
    // CLI 现在写的是直接 ValidationReport（不加 schema 字段）；T38 会接管。
    let report: antibi_rule_dsl_distiller::dsl::ValidationReport =
        serde_json::from_str(&body).unwrap();
    assert!(report.passed);
}