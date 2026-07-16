//! T38 集成测试：JSON Schema 校验全链路覆盖。
//!
//! 目标：
//! 1. 在 `fixtures/sample/` 上跑 distill → 落 skeleton_report.json →
//!    schema_check 自检通过；
//! 2. 故意破坏产物某字段（如把 `dsl_sm3` 缩短为非 64 hex）→ 自检返回
//!    `SchemaMismatch` 且 `instance_path` 含具体字段名；
//! 3. CLI `--strict` 等价：手写三份 sample manifest / skeleton / benchmark
//!    JSON，跑 `check_payload_file` 全链路。
//!
//! **与 CLAUDE.md 一致**：不连生产 HIS / LIS / EMR / 医保，全部走脱敏
//! fixture；不输出诊断 / 治疗建议。

use std::fs;
use std::path::Path;

use antibi_rule_dsl_distiller::audit::manifest::{write_manifest, ManifestEntry};
use antibi_rule_dsl_distiller::cli::emit_skeletons;
use antibi_rule_dsl_distiller::ingest::SourceAnchor;
use antibi_rule_dsl_distiller::output::{
    check_benchmark_file, check_manifest_file, check_payload, check_payload_file,
    check_skeleton_file, BenchmarkReportJson, CheckOutcome, ReportKind,
    SchemaError, SkeletonReport,
};
use antibi_rule_dsl_distiller::replay::benchmark::BenchmarkReport as ReplayBenchmarkReport;
use antibi_rule_dsl_distiller::replay::benchmark::run_benchmark;
use antibi_rule_dsl_distiller::replay::event::ReplayEvent;
use antibi_rule_dsl_distiller::domain::{DoctorLevel, DrugClass, RuleSkeleton, MicroStatus};
use antibi_rule_dsl_distiller::domain::predicate::RulePredicateIR;
use antibi_rule_dsl_distiller::dsl::ast::{DslAst, ThenEffect, WhenExpr};
use antibi_rule_dsl_distiller::ingest::SourceKind;
use antibi_rule_dsl_distiller::output::to_pretty_json;

use std::path::PathBuf;
use std::collections::BTreeMap;

/// 准备 fixture 目录（脱敏 .sql + .py + .xlsx），跑 distill，输出产
/// 物路径。
fn run_distill_on_sample(out_dir: &Path) -> std::path::PathBuf {
    let input = PathBuf::from("fixtures/sample");
    assert!(
        input.is_dir(),
        "fixtures/sample 必须存在：{}",
        input.display()
    );
    fs::create_dir_all(out_dir).unwrap();
    let report = emit_skeletons::run(&input, out_dir, Some("info_sec")).unwrap();
    assert!(
        report.summary.fact_count > 0,
        "fixtures/sample 跑 distill 应产出 fact"
    );
    out_dir.to_path_buf()
}

/// 写一份合法 manifest（用于 schema_check 全链路回归）。
fn write_valid_manifest(path: &Path) {
    let entry = ManifestEntry {
        rule_id: "crb-1".to_owned(),
        source_anchors: vec![SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from("rule_carbapenem_1.sql"),
            line: 1,
            col: 1,
            sheet: None,
            raw_text: "-- line 1".to_owned(),
        }],
        dsl_path: PathBuf::from("rules/dsl/crb-1.dsl"),
        dsl_sm3: "0".repeat(64),
        dsl_sha256: "1".repeat(64),
        unmapped_count: 0,
        created_at: "2026-07-16T07:55:30Z".to_owned(),
        operator: "info_sec".to_owned(),
        version: "0.1.0".to_owned(),
    };
    write_manifest(vec![entry], path).unwrap();
}

/// 写一份合法 skeleton_report.json（distill 产物 + schema 包装）。
fn write_valid_skeleton_report(
    report: &antibi_rule_dsl_distiller::cli::emit_skeletons::SkeletonReport,
    path: &Path,
) {
    let wrapped = SkeletonReport::from_emit(report.clone());
    let json = to_pretty_json(&wrapped).unwrap();
    fs::write(path, json).unwrap();
}

/// 写一份合法 benchmark_report.json（replay --bench 产物 + schema 包装）。
fn write_valid_benchmark_report(path: &Path) {
    let src = ReplayBenchmarkReport {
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
        performance_ms_avg: 0.05,
        note_zh: "三档分类 agree=3 differ=1 unmapped=0；朴素 baseline 命中率 0.50，与原实现一致率 0.50。".to_owned(),
        fingerprint: "agree=3;differ=1;unmapped=0|bhit=2;bmiss=2;bagree=2|n=4".to_owned(),
    };
    let wrapped = BenchmarkReportJson::from_replay(src);
    let json = to_pretty_json(&wrapped).unwrap();
    fs::write(path, json).unwrap();
}

#[test]
fn schema_check_accepts_valid_manifest_file() {
    let tmp = tempfile::tempdir().unwrap();
    let manifest_path = tmp.path().join("manifest.json");
    write_valid_manifest(&manifest_path);
    let r = check_manifest_file(&manifest_path).unwrap();
    assert_eq!(r, CheckOutcome::Pass);
}

#[test]
fn schema_check_accepts_valid_skeleton_report_file() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run_distill_on_sample(&tmp.path().join("distill"));
    // 把 emit_skeletons::run 返回的 report 重新构造一份 schema-wrapped 文件
    let input = PathBuf::from("fixtures/sample");
    let report = emit_skeletons::run(&input, &out, Some("info_sec")).unwrap();
    let skeleton_report_path = tmp.path().join("skeleton_report.json");
    write_valid_skeleton_report(&report, &skeleton_report_path);
    let r = check_skeleton_file(&skeleton_report_path).unwrap();
    assert_eq!(r, CheckOutcome::Pass);
    // 落盘产物 + 自检产物 至少 2 个文件
    let entries: Vec<_> = fs::read_dir(&out)
        .unwrap()
        .filter_map(|e| e.ok())
        .collect();
    assert!(
        entries.len() >= 2,
        "distill 至少应落 2 个产物，实际 {} 个",
        entries.len()
    );
}

#[test]
fn schema_check_accepts_valid_benchmark_report_file() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("benchmark_report.json");
    write_valid_benchmark_report(&p);
    let r = check_benchmark_file(&p).unwrap();
    assert_eq!(r, CheckOutcome::Pass);
}

#[test]
fn schema_check_reports_mismatch_on_tampered_manifest() {
    // 故意把 dsl_sm3 改成非 64 hex（schema 不匹配）
    let tmp = tempfile::tempdir().unwrap();
    let manifest_path = tmp.path().join("manifest.json");
    write_valid_manifest(&manifest_path);
    let text = fs::read_to_string(&manifest_path).unwrap();
    let tampered = text.replace(
        "\"dsl_sm3\": \"0000000000000000000000000000000000000000000000000000000000000000\"",
        "\"dsl_sm3\": \"deadbeef\"",
    );
    fs::write(&manifest_path, tampered).unwrap();
    let err = check_manifest_file(&manifest_path).unwrap_err();
    match err {
        SchemaError::SchemaMismatch {
            path,
            instance_path,
            ..
        } => {
            assert_eq!(path, "manifest.schema.json");
            assert!(
                instance_path.contains("dsl_sm3"),
                "instance_path 应指向 dsl_sm3，实际：'{instance_path}'"
            );
        }
        other => panic!("应返回 SchemaMismatch，实际：{other:?}"),
    }
}

#[test]
fn schema_check_reports_mismatch_on_missing_required_field() {
    // 故意去掉 entries（必填字段之一）
    let tmp = tempfile::tempdir().unwrap();
    let manifest_path = tmp.path().join("manifest.json");
    write_valid_manifest(&manifest_path);
    let text = fs::read_to_string(&manifest_path).unwrap();
    // 删除 "entries": [...] 整段（保留摘要）
    let tampered = text.replace(
        "\"entries\": [",
        "\"entries_disabled\": [",
    );
    fs::write(&manifest_path, tampered).unwrap();
    let err = check_manifest_file(&manifest_path).unwrap_err();
    match err {
        SchemaError::SchemaMismatch { path, .. } => {
            assert_eq!(path, "manifest.schema.json");
        }
        other => panic!("应返回 SchemaMismatch，实际：{other:?}"),
    }
}

#[test]
fn schema_check_reports_mismatch_on_tampered_skeleton_report() {
    let tmp = tempfile::tempdir().unwrap();
    let out = run_distill_on_sample(&tmp.path().join("distill"));
    let input = PathBuf::from("fixtures/sample");
    let report = emit_skeletons::run(&input, &out, Some("info_sec")).unwrap();
    let skeleton_report_path = tmp.path().join("skeleton_report.json");
    write_valid_skeleton_report(&report, &skeleton_report_path);
    // 故意破坏 schema 字段
    let text = fs::read_to_string(&skeleton_report_path).unwrap();
    let tampered = text.replace(
        "\"antibi.skeleton_report.v1\"",
        "\"antibi.skeleton_report.v0\"",
    );
    fs::write(&skeleton_report_path, tampered).unwrap();
    let err = check_skeleton_file(&skeleton_report_path).unwrap_err();
    match err {
        SchemaError::SchemaMismatch { path, instance_path, .. } => {
            assert_eq!(path, "skeleton_report.schema.json");
            assert!(
                instance_path.contains("schema") || instance_path.is_empty(),
                "instance_path 应指向 schema 字段或根，实际：'{instance_path}'"
            );
        }
        other => panic!("应返回 SchemaMismatch，实际：{other:?}"),
    }
}

#[test]
fn schema_check_reports_mismatch_on_tampered_benchmark_report() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("benchmark_report.json");
    write_valid_benchmark_report(&p);
    let text = fs::read_to_string(&p).unwrap();
    // 故意把 coverage_pct 改到 [0,1] 之外
    let tampered = text.replace("\"coverage_pct\": 0.75", "\"coverage_pct\": 1.5");
    fs::write(&p, tampered).unwrap();
    let err = check_benchmark_file(&p).unwrap_err();
    match err {
        SchemaError::SchemaMismatch { path, instance_path, .. } => {
            assert_eq!(path, "benchmark_report.schema.json");
            assert!(
                instance_path.contains("coverage_pct"),
                "instance_path 应指向 coverage_pct，实际：'{instance_path}'"
            );
        }
        other => panic!("应返回 SchemaMismatch，实际：{other:?}"),
    }
}

#[test]
fn schema_check_reports_io_error_for_missing_file() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("no_such_file.json");
    let r = check_manifest_file(&missing);
    match r {
        Err(SchemaError::IoRead { path, .. }) => {
            assert!(path.contains("no_such_file.json"));
        }
        other => panic!("应返回 IoRead，实际：{other:?}"),
    }
}

#[test]
fn schema_check_payload_helper_works_inline() {
    // check_payload 直接校验 JSON 字符串，不需要文件
    let json = r#"{
      "entries": [],
      "summary": {"entry_count": 0, "unmapped_total": 0, "anchor_total": 0, "anchor_by_source_kind": {}},
      "generated_at": "2026-07-16T07:55:30Z",
      "engine_version": "0.1.0"
    }"#;
    let r = check_payload(ReportKind::Manifest, json).unwrap();
    assert_eq!(r, CheckOutcome::Pass);
}

#[test]
fn schema_check_replay_benchmark_three_class_proportions_pass() {
    // 跑一次真实 benchmark → 把产物写盘 → 校验 schema
    let tmp = tempfile::tempdir().unwrap();
    let anchor = SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: PathBuf::from("fixtures/sample.sql"),
        line: 2,
        col: 1,
        sheet: None,
        raw_text: "predicate_2".to_owned(),
    };
    let skeleton = RuleSkeleton::with_predicates(
        "skel-bench",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor.clone())],
        vec![],
    );
    let rules = vec![DslAst {
        rule_id: "rule_carbapenem".to_string(),
        when_expr: WhenExpr::InClass {
            class: "CARBAPENEM".to_string(),
            line: 1,
        },
        then_effect: ThenEffect::Recommend {
            msg_zh: "碳青霉烯类药物需副主任医师审批".to_string(),
            line: 2,
        },
        evidence: BTreeMap::new(),
        source_line: 1,
    }];
    // 50 条事件，分布：30 Carbapenem + 20 Other
    let mut events: Vec<ReplayEvent> = Vec::new();
    for i in 0..30 {
        events.push(ReplayEvent::new(
            format!("evt-carb-{i}"),
            DrugClass::Carbapenem,
            DoctorLevel::Attending,
            chrono::NaiveDate::from_ymd_opt(2026, 7, 16)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap(),
        ).with_microbiology(MicroStatus::NoPreSubmit));
    }
    for i in 0..20 {
        events.push(ReplayEvent::new(
            format!("evt-other-{i}"),
            DrugClass::Other,
            DoctorLevel::Attending,
            chrono::NaiveDate::from_ymd_opt(2026, 7, 16)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap(),
        ).with_microbiology(MicroStatus::PreSubmit));
    }
    let report = run_benchmark(&skeleton, &rules, &events).unwrap();
    assert_eq!(report.total_events, 50);
    let wrapped = BenchmarkReportJson::from_replay(report);
    let p = tmp.path().join("benchmark_report.json");
    let json = to_pretty_json(&wrapped).unwrap();
    fs::write(&p, json).unwrap();
    let r = check_benchmark_file(&p).unwrap();
    assert_eq!(r, CheckOutcome::Pass);
}

#[test]
fn schema_check_payload_file_matches_check_payload() {
    // 同一 JSON 串，走 check_payload 与 check_payload_file 应得到相同结果
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("manifest.json");
    write_valid_manifest(&p);
    let text = fs::read_to_string(&p).unwrap();
    let r1 = check_payload(ReportKind::Manifest, &text).unwrap();
    let r2 = check_payload_file(ReportKind::Manifest, &p).unwrap();
    assert_eq!(r1, r2);
    assert_eq!(r1, CheckOutcome::Pass);
}