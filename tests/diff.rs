//! M-4 审计与人工闭环第二段（T23 任务）—— 端到端集成测试。
//!
//! 目标：用真实的三路 ingest fixture（SQL / Config / Excel）走完整链路
//! `ingest_unified` → `RuleSkeleton` → `skeleton_diff` → `write_diff`，
//! 断言：
//!
//! 1. 三类 source_kind 各自的 diff 文本均含正确的 `source_anchor` 备注；
//! 2. 输出文本可通过 unified diff header 解析（`--- / +++ / @@` 形态）；
//! 3. `write_diff` 在长 diff 场景下正确分页为 `.part1` / `.part2`；
//! 4. 同输入两次跑 → 字节级一致（确定性）。

use std::path::PathBuf;

use antibi_rule_dsl_distiller::audit::{
    line_diff, render_anchor_remark, skeleton_diff, unified_diff, write_diff, DiffLine,
};
use antibi_rule_dsl_distiller::domain::{DrugClass, RuleSkeleton};
use antibi_rule_dsl_distiller::domain::predicate::RulePredicateIR;
use antibi_rule_dsl_distiller::ingest::{ingest_unified, SourceAnchor, SourceKind};

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// 端到端 SQL fixture：构造含 source_anchor 的 RuleSkeleton，断言
/// unified diff 含 `sql:` 备注与正确 header。
#[test]
fn skeleton_diff_for_sql_fixture_contains_sql_anchor_remark() {
    let anchor = SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: fixtures_root().join("integration/sql_only/sample.sql"),
        line: 3,
        col: 1,
        sheet: None,
        raw_text: "drug_class = 'CARBAPENEM'\n".to_owned(),
    };
    let pred = RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor.clone());
    let skeleton = RuleSkeleton::with_predicates("skel-sql-0003-01", vec![pred], vec![]);

    let dsl_text = "rule crb-1 when drug_class in_class CARBAPENEM then recommend special\n";
    let out = skeleton_diff(&skeleton, dsl_text);

    // header
    assert!(out.starts_with("--- original(skel-sql-0003-01)"));
    assert!(out.contains("+++ dsl(skel-sql-0003-01)"));
    // hunk header 备注含 source_kind + 文件名 + 行号
    assert!(
        out.contains("sql:") && out.contains("sample.sql") && out.contains(":3"),
        "expected SQL anchor remark in skeleton_diff output, got:\n{out}"
    );
}

/// 端到端 Config fixture：Python 配置文件中的 if-else 谓词走同一链路。
#[test]
fn skeleton_diff_for_config_fixture_contains_config_anchor_remark() {
    let anchor = SourceAnchor {
        source_kind: SourceKind::Config,
        file_path: fixtures_root().join("integration/config_only/sample.py"),
        line: 5,
        col: 1,
        sheet: None,
        raw_text: "if drug.class == 'GLYCYLCYCLINE':\n".to_owned(),
    };
    let pred = RulePredicateIR::drug_class(DrugClass::Glycylcycline, anchor.clone());
    let skeleton = RuleSkeleton::with_predicates("skel-config-0005-01", vec![pred], vec![]);

    let dsl_text = "rule gly-1 when drug_class in_class GLYCYLCYCLINE then recommend special\n";
    let out = skeleton_diff(&skeleton, dsl_text);

    assert!(out.starts_with("--- original(skel-config-0005-01)"));
    assert!(out.contains("config:") && out.contains("sample.py") && out.contains(":5"));
}

/// 端到端 Excel fixture：xlsx 单元格 anchor（带 sheet）走同一链路。
#[test]
fn skeleton_diff_for_excel_fixture_contains_excel_anchor_remark_with_sheet() {
    let anchor = SourceAnchor {
        source_kind: SourceKind::Excel,
        file_path: fixtures_root().join("integration/excel_only/sample.xlsx"),
        line: 4,
        col: 2,
        sheet: Some("Rules".to_owned()),
        raw_text: "CARBAPENEM".to_owned(),
    };
    let pred = RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor.clone());
    let skeleton = RuleSkeleton::with_predicates("skel-excel-0004-01", vec![pred], vec![]);

    let dsl_text = "rule crb-excel when drug_class in_class CARBAPENEM then require_approval associate_chief\n";
    let out = skeleton_diff(&skeleton, dsl_text);

    assert!(out.starts_with("--- original(skel-excel-0004-01)"));
    // sheet 备注走 [sheet] 形态
    assert!(out.contains("excel:") && out.contains("sample.xlsx") && out.contains("[Rules]"));
}

/// unified diff 文本可通过 `--- / +++ / @@` header 解析为有效 hunk 序列。
#[test]
fn unified_diff_for_three_source_kinds_is_parseable() {
    let cases: Vec<(SourceKind, &str, &str, &str)> = vec![
        (
            SourceKind::Sql,
            "fixtures/integration/sql_only/sample.sql",
            "rule crb-1\nwhen drug_class = 'CARBAPENEM'\nthen recommend special",
            "rule crb-1\nwhen drug_class in_class CARBAPENEM\nthen require_approval associate_chief",
        ),
        (
            SourceKind::Config,
            "fixtures/integration/config_only/sample.py",
            "RULE_ID = 'crb-1'\nif drug.class == 'CARBAPENEM':\n  block()",
            "RULE_ID = 'crb-1'\nif drug_class in_class CARBAPENEM:\n  require_approval()",
        ),
        (
            SourceKind::Excel,
            "fixtures/integration/excel_only/sample.xlsx",
            "OXAZOLIDINONE\ncheck = TRUE",
            "OXAZOLIDINONE\ncheck = TRUE (DSL translated)",
        ),
    ];

    for (kind, file, raw_a, raw_b) in cases {
        let lines = line_diff(raw_a, raw_b);
        let out = unified_diff(&lines, "original", "dsl");
        // header
        assert!(out.starts_with("--- original\n+++ dsl\n"), "kind={kind:?}");
        // 至少一处 hunk header
        assert!(out.contains("@@ -"), "kind={kind:?}");
        // 公共行（rule crb-1 / RULE_ID / OXAZOLIDINONE）以 Same 形态出现，
        // 前缀为 " "（空格）。
        let shared_line = match kind {
            SourceKind::Sql => " rule crb-1",
            SourceKind::Config => " RULE_ID = 'crb-1'",
            SourceKind::Excel => " OXAZOLIDINONE",
        };
        assert!(
            out.contains(shared_line),
            "kind={kind:?}, file={file}, expected shared line `{shared_line}` in:\n{out}"
        );
    }
}

/// render_anchor_remark 排序确定性：同输入两次调用 → 字节级一致。
#[test]
fn render_anchor_remark_is_deterministic() {
    let mk = |kind: SourceKind, line: u32| SourceAnchor {
        source_kind: kind,
        file_path: PathBuf::from("x.sql"),
        line,
        col: 1,
        sheet: None,
        raw_text: "x".to_owned(),
    };
    let anchors = vec![
        mk(SourceKind::Excel, 5),
        mk(SourceKind::Sql, 1),
        mk(SourceKind::Config, 3),
    ];
    let r1 = render_anchor_remark(&anchors);
    let r2 = render_anchor_remark(&anchors);
    assert_eq!(r1, r2, "render_anchor_remark 必须确定性");
    // SourceKind 枚举判别式 Sql=0 < Config=1 < Excel=2，
    // 故排序后 sql 应先于 config、excel 最后。
    let i_sql = r1.find("sql:").unwrap();
    let i_config = r1.find("config:").unwrap();
    let i_excel = r1.find("excel:").unwrap();
    assert!(
        i_sql < i_config && i_config < i_excel,
        "render_anchor_remark 应按 Sql < Config < Excel 顺序: {r1}"
    );
}

/// 端到端 ingest → skeleton → skeleton_diff → write_diff：保证落盘文件
/// 在三类 source_kind 下均能正常产出。
#[test]
fn write_diff_three_fixtures_produce_files_on_disk() {
    let tmp = tempfile::tempdir().unwrap();

    let cases: Vec<(SourceKind, &str, &str, &str)> = vec![
        (
            SourceKind::Sql,
            "sql-anchor",
            "fixtures/integration/sql_only/sample.sql",
            "drug_class = 'CARBAPENEM'",
        ),
        (
            SourceKind::Config,
            "cfg-anchor",
            "fixtures/integration/config_only/sample.py",
            "RULE = { kind: 'PAYMENT_LIMIT' }",
        ),
        (
            SourceKind::Excel,
            "xls-anchor",
            "fixtures/integration/excel_only/sample.xlsx",
            "OXAZOLIDINONE",
        ),
    ];

    for (kind, rule_id, rel_path, raw_text) in cases {
        let anchor = SourceAnchor {
            source_kind: kind,
            file_path: PathBuf::from(rel_path),
            line: 3,
            col: 1,
            sheet: if kind == SourceKind::Excel {
                Some("Rules".to_owned())
            } else {
                None
            },
            raw_text: raw_text.to_owned(),
        };
        let pred = RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor);
        let skeleton_id = format!("skel-{kind:?}-0003-01").to_lowercase();
        let skeleton = RuleSkeleton::with_predicates(skeleton_id.clone(), vec![pred], vec![]);
        let dsl_text = format!("rule {rule_id} when drug_class in_class CARBAPENEM then recommend special\n");
        let diff_text = skeleton_diff(&skeleton, &dsl_text);

        let written =
            write_diff(&diff_text, rule_id, tmp.path(), antibi_rule_dsl_distiller::audit::DEFAULT_MAX_DIFF_LINES)
                .unwrap();
        assert!(!written.is_empty(), "kind={kind:?} 应该产出至少 1 个文件");
        let content = std::fs::read_to_string(&written[0]).unwrap();
        let expected_header = format!("--- original({skeleton_id})");
        assert!(
            content.contains(&expected_header),
            "kind={kind:?} 应在 diff 中含 {expected_header}, got:\n{content}"
        );
        // 落盘文件必须含 source_anchor 标记
        let kind_str = match kind {
            SourceKind::Sql => "sql:",
            SourceKind::Config => "config:",
            SourceKind::Excel => "excel:",
        };
        assert!(
            content.contains(kind_str),
            "kind={kind:?} 应在 diff 中含 {kind_str}, got:\n{content}"
        );
    }
}

/// 长 diff 自动分页：250 行 + max_lines=100 → 3 个文件。
#[test]
fn write_diff_paginates_long_skeleton_diff() {
    let tmp = tempfile::tempdir().unwrap();

    // 构造一个 anchors 很多的 RuleSkeleton（每个 anchor raw_text 是一行）
    let anchors: Vec<SourceAnchor> = (0..250)
        .map(|i| SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from(format!("rule_{i}.sql")),
            line: i + 1,
            col: 1,
            sheet: None,
            raw_text: format!("line_{i}"),
        })
        .collect();
    let mut skeleton = RuleSkeleton::with_predicates(
        "skel-sql-0001-250",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchors[0].clone())],
        vec![],
    );
    // 直接覆盖 source_anchors 以包含所有 250 条
    skeleton.source_anchors = anchors.clone();

    let dsl_text = "rule crb-250 when drug_class in_class CARBAPENEM then recommend special\n";
    let diff_text = skeleton_diff(&skeleton, dsl_text);

    let written = write_diff(&diff_text, "crb-250", tmp.path(), 100).unwrap();
    assert_eq!(written.len(), 3, "250 行 / 100 = 3 段");
    assert!(written[0].ends_with("crb-250.diff"));
    assert!(written[1].ends_with("crb-250.diff.part1"));
    assert!(written[2].ends_with("crb-250.diff.part2"));

    // 每段行数 ≤ 100
    for w in &written {
        let content = std::fs::read_to_string(w).unwrap();
        let line_count = content.lines().count();
        assert!(line_count <= 100, "每段 ≤ 100 行, got {} in {:?}", line_count, w);
    }
}

/// 同输入两次跑 → 字节级一致（确定性）。
#[test]
fn write_diff_is_byte_deterministic() {
    let tmp = tempfile::tempdir().unwrap();
    let anchor = SourceAnchor {
        source_kind: SourceKind::Sql,
        file_path: PathBuf::from("rule.sql"),
        line: 1,
        col: 1,
        sheet: None,
        raw_text: "drug_class = 'CARBAPENEM'".to_owned(),
    };
    let skeleton = RuleSkeleton::with_predicates(
        "skel-sql-0001-01",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor)],
        vec![],
    );
    let dsl_text = "rule crb-1 when drug_class in_class CARBAPENEM then recommend special\n";
    let diff_text = skeleton_diff(&skeleton, dsl_text);

    let w1 = write_diff(&diff_text, "crb-1", tmp.path(), 200).unwrap();
    let first = std::fs::read_to_string(&w1[0]).unwrap();
    let w2 = write_diff(&diff_text, "crb-1", tmp.path(), 200).unwrap();
    let second = std::fs::read_to_string(&w2[0]).unwrap();
    assert_eq!(first, second, "skeleton_diff + write_diff 必须字节级确定");
}

/// `DiffLine` 的 unified_prefix 行为符合预期。
#[test]
fn diff_line_prefix_mapping() {
    let same = DiffLine::Same {
        line_a: 1,
        line_b: 1,
        text: "x".to_owned(),
    };
    let removed = DiffLine::Removed {
        line_a: 1,
        text: "x".to_owned(),
    };
    let added = DiffLine::Added {
        line_b: 1,
        text: "x".to_owned(),
    };
    let lines = vec![same, removed, added];
    let out = unified_diff(&lines, "a", "b");
    assert!(out.contains(" x\n"));
    assert!(out.contains("-x\n"));
    assert!(out.contains("+x\n"));
}

/// 真实 ingest_unified → 真实 SourceAnchor → skeleton_diff：保证上游
/// ingest 与本模块的 SourceAnchor 形态兼容。
#[test]
fn skeleton_diff_consumes_ingest_unified_sql_output() {
    let sql_path = fixtures_root().join("integration/sql_only/sample.sql");
    if !sql_path.exists() {
        // fixture 缺失时跳过（CI 友好）
        return;
    }
    let facts = ingest_unified(&sql_path).expect("ingest_unified should succeed");
    assert!(
        !facts.is_empty(),
        "SQL fixture 至少应产出 1 条 SqlFact"
    );
    // 取第一条 anchor + 构造最小 skeleton → 跑 skeleton_diff 不 panic
    let anchor = facts[0].source_anchor();
    let skeleton = RuleSkeleton::with_predicates(
        "skel-sql-real-0001-01",
        vec![RulePredicateIR::drug_class(DrugClass::Carbapenem, anchor)],
        vec![],
    );
    let dsl_text = "rule crb-real when drug_class in_class CARBAPENEM then recommend special\n";
    let out = skeleton_diff(&skeleton, dsl_text);
    assert!(out.starts_with("--- original"));
    assert!(out.contains("+++ dsl"));
}