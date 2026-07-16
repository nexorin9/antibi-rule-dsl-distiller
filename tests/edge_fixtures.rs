//! 边界 fixture 测试（T11 第二段）：
//!
//! 在 `fixtures/edge/` 上跑 `emit_skeletons::run`，断言 3 类边界：
//! * `DYNAMIC_SQL`（fixtures/edge/dynamic.sql，含 `EXEC sp_executesql` /
//!   模板字符串）
//! * `EXCEL_FORMULA`（fixtures/edge/formula.xlsx 含 `=IF(...)` 公式 + 合并单元格）
//! * `AMBIGUOUS_PREDICATE`（fixtures/edge/ambiguous.py '美罗培南'/'万古霉素'
//!   同时命中 DrugClass + Drug INN）
//!
//! 各自落进 `unmapped.json` 且 skeleton 列表非空（仍保留正常规则）。
//!
//! 运行：`cargo test --test edge_fixtures`。

use std::path::PathBuf;

use antibi_rule_dsl_distiller::cli::emit_skeletons;
use antibi_rule_dsl_distiller::domain::UnmappedReason;
use tempfile::TempDir;

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/edge")
}

/// 创建临时输入/输出目录对；返回 `TempDir` 让其在测试期间保持存活。
/// 调用方需把两个 TempDir 都绑定到变量才能避免提前 drop。
struct DistillEnv {
    #[allow(dead_code)]
    input_tmp: TempDir,
    out_dir: PathBuf,
}

fn make_env() -> DistillEnv {
    // input_tmp 实际指向真实 fixtures/edge/，但通过 TempDir 接口绑定一个
    // 「逻辑输入根」，便于未来动态生成 fixture 的场景。当前实现直接指向
    // fixtures/edge/；保留 input_tmp 字段只为 API 一致性。
    let input_tmp = tempfile::tempdir().expect("create input tempdir");
    let out_tmp = tempfile::tempdir().expect("create out tempdir");
    let out_dir = out_tmp.path().join("out");
    DistillEnv {
        input_tmp,
        out_dir,
    }
}

fn real_input_root() -> PathBuf {
    let p = fixtures_root();
    assert!(
        p.join("dynamic.sql").exists(),
        "missing fixtures/edge/dynamic.sql — 请先运行 cargo run --example gen_edge_xlsx"
    );
    assert!(
        p.join("ambiguous.py").exists(),
        "missing fixtures/edge/ambiguous.py"
    );
    assert!(
        p.join("formula.xlsx").exists(),
        "missing fixtures/edge/formula.xlsx"
    );
    p
}

#[test]
fn edge_fixtures_distill_produces_report_and_files() {
    let input = real_input_root();
    let env = make_env();
    let out_dir = env.out_dir.clone();
    // 防止 out_tmp 在测试结束前被 drop
    let _out_tmp = tempfile::tempdir().unwrap();

    let report = emit_skeletons::run(&input, &out_dir, Some("edge_test")).expect("distill ok");

    // 输出文件应存在
    assert!(out_dir.join("skeletons.json").exists());
    assert!(out_dir.join("unmapped.json").exists());

    // 3 类边界必须各自落到 unmapped
    let reasons: Vec<UnmappedReason> = report
        .unmapped_notes
        .iter()
        .map(|n| n.reason)
        .collect();
    assert!(
        reasons.contains(&UnmappedReason::DynamicSql),
        "missing DYNAMIC_SQL in unmapped: {reasons:?}"
    );
    assert!(
        reasons.contains(&UnmappedReason::ExcelFormula),
        "missing EXCEL_FORMULA in unmapped: {reasons:?}"
    );
    assert!(
        reasons.contains(&UnmappedReason::AmbiguousPredicate),
        "missing AMBIGUOUS_PREDICATE in unmapped: {reasons:?}"
    );

    // skeleton 列表非空（正常规则片段仍聚合）
    assert!(
        !report.skeletons.is_empty(),
        "skeleton 列表为空 — 边界 fixture 把所有节点都打成 unmapped 了"
    );

    // summary 应记录至少 1 条 unmapped
    assert!(report.summary.unmapped_count >= 3);
    assert!(report.summary.unmapped_by_reason.len() >= 3);
}

#[test]
fn edge_fixtures_dynamic_sql_hint_mentions_keyword() {
    let input = real_input_root();
    let out_dir = make_env().out_dir;
    let report = emit_skeletons::run(&input, &out_dir, Some("edge_test")).unwrap();
    let dynamic_notes: Vec<&_> = report
        .unmapped_notes
        .iter()
        .filter(|n| matches!(n.reason, UnmappedReason::DynamicSql))
        .collect();
    assert!(!dynamic_notes.is_empty(), "no DynamicSql notes");
    // hint 必须含「动态」且 ≥ 8 汉字（T10 contract）
    for n in &dynamic_notes {
        assert!(
            n.hint_zh.chars().count() >= 8,
            "hint_zh 太短: {}",
            n.hint_zh
        );
        assert!(n.hint_zh.contains("动态") || n.hint_zh.contains("EXEC") || n.hint_zh.contains("模板"),
            "hint 不含动态/EXEC/模板关键词: {}",
            n.hint_zh);
        assert!(n.has_valid_anchor(), "DynamicSql note anchor invalid");
    }
}

#[test]
fn edge_fixtures_excel_formula_hint_mentions_formula() {
    let input = real_input_root();
    let out_dir = make_env().out_dir;
    let report = emit_skeletons::run(&input, &out_dir, Some("edge_test")).unwrap();
    let excel_notes: Vec<&_> = report
        .unmapped_notes
        .iter()
        .filter(|n| matches!(n.reason, UnmappedReason::ExcelFormula))
        .collect();
    assert!(!excel_notes.is_empty(), "no ExcelFormula notes");
    for n in &excel_notes {
        assert!(n.hint_zh.contains("公式"));
        assert!(n.has_valid_anchor());
        // sheet 字段非空（Excel 来源必填）
        assert!(n.source_anchor.sheet.is_some());
    }
}

#[test]
fn edge_fixtures_ambiguous_predicate_hint_lists_kinds() {
    let input = real_input_root();
    let out_dir = make_env().out_dir;
    let report = emit_skeletons::run(&input, &out_dir, Some("edge_test")).unwrap();
    let amb_notes: Vec<&_> = report
        .unmapped_notes
        .iter()
        .filter(|n| matches!(n.reason, UnmappedReason::AmbiguousPredicate))
        .collect();
    assert!(!amb_notes.is_empty(), "no AmbiguousPredicate notes");
    for n in &amb_notes {
        // hint 含「同一字面量同时命中」关键字 + ≥ 8 汉字
        assert!(
            n.hint_zh.chars().count() >= 8,
            "ambiguous hint 太短: {}",
            n.hint_zh
        );
        assert!(n.hint_zh.contains("同一") || n.hint_zh.contains("字面量"));
        // hint 必须显式列出 ≥2 种 PredicateKind（kind1+kind2 或 kind1+kind2+kind3）
        // 数「+」分隔的 snake 字段数 ≥ 2 即可。
        let plus_count = n.hint_zh.matches('+').count();
        assert!(
            plus_count >= 1,
            "ambiguous hint 应至少列 2 种 predicate kind: {}",
            n.hint_zh
        );
        assert!(n.has_valid_anchor(), "ambiguous anchor invalid");
        // raw_text 非空
        assert!(!n.source_anchor.raw_text.is_empty(), "ambiguous raw_text empty");
    }
}

#[test]
fn edge_fixtures_skeletons_contain_normal_predicates() {
    // 即使 3 类边界都进 unmapped，dynamic.sql / formula.xlsx 中仍保留
    // 正常规则片段（CARBAPENEM / GLYCOPEPTIDE / POLYMYXIN + 副主任医师 +
    // iv）→ skeleton 列表非空 + predicate_count > 0
    let input = real_input_root();
    let out_dir = make_env().out_dir;
    let report = emit_skeletons::run(&input, &out_dir, Some("edge_test")).unwrap();
    assert!(report.summary.non_empty_skeleton_count >= 1);
    assert!(report.summary.predicate_count >= 1);
    // 至少 1 条 skeleton 含 drug_class 谓词
    let has_drug_class = report
        .skeletons
        .iter()
        .flat_map(|s| s.predicates.iter())
        .any(|p| p.drug_class.is_some());
    assert!(
        has_drug_class,
        "正常 drug_class 谓词没被聚合进任何 skeleton"
    );
}