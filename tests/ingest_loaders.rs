//! M-1 反向迁移核第十一段：Ingest 集成测试。
//!
//! 覆盖：
//! * 仅 SQL / 仅 Config / 仅 Excel / SQL+Config+Excel 混合 4 套端到端用例
//! * 每套：UnifiedFact 数量 ≥ 10、source_anchor 行号 ≥ 1、source_kind 与扩展名一一对应
//! * 混合：SQL SqlFact、Config ConfigToken、Excel ExcelCell 可按 source_kind 区分
//! * 故意损坏 xlsx：返回 I/O 错误而非 panic
//!
//! fixture 路径统一从 `fixtures/integration/` 读取：
//! * `sql_only/`、`config_only/`、`excel_only/`、`mixed/` 各一套独立子目录
//! * `excel_only/sample.xlsx` 与 `mixed/sample.xlsx` 由 `examples/gen_integration_xlsx.rs`
//!   一次性生成（见 `cargo run --example gen_integration_xlsx`）
//!
//! 运行：`cargo test --test ingest_loaders`。
//!
//! 与 `boundary_fixtures`（predicates/）/ `edge_fixtures` 互不依赖；fixture 完全隔离。

use antibi_rule_dsl_distiller::ingest::{
    ingest_unified, ingest_unified_dir, IngestError, SourceKind, UnifiedFact,
};
use std::path::PathBuf;

const FIXTURES_DIR: &str = "fixtures/integration";

fn integration_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURES_DIR)
}

fn subdir(name: &str) -> PathBuf {
    integration_root().join(name)
}

/// 关键约束：每个测试独立子目录（sql_only / config_only / excel_only / mixed），
/// fixture 之间不交叉依赖。
fn assert_fixtures_segregated() {
    let sql_only = subdir("sql_only");
    let config_only = subdir("config_only");
    let excel_only = subdir("excel_only");
    let mixed = subdir("mixed");

    assert!(
        sql_only.join("sample.sql").exists(),
        "missing fixtures/integration/sql_only/sample.sql"
    );
    assert!(
        config_only.join("sample.py").exists(),
        "missing fixtures/integration/config_only/sample.py"
    );
    assert!(
        excel_only.join("sample.xlsx").exists(),
        "missing fixtures/integration/excel_only/sample.xlsx — 请先运行 cargo run --example gen_integration_xlsx"
    );
    assert!(
        mixed.join("sample.sql").exists()
            && mixed.join("sample.py").exists()
            && mixed.join("sample.xlsx").exists(),
        "missing fixtures/integration/mixed/{{sample.sql, sample.py, sample.xlsx}} — 请先运行 cargo run --example gen_integration_xlsx"
    );

    // 隔离校验：每个子目录不应包含其它来源的文件，避免交叉污染
    for path in [&sql_only, &config_only, &excel_only, &mixed] {
        for entry in std::fs::read_dir(path).expect("readdir") {
            let entry = entry.unwrap();
            let entry_path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let ext_owned = entry_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_owned();
            let ext = ext_owned.as_str();
            match path.file_name().and_then(|n| n.to_str()) {
                Some("sql_only") => {
                    assert!(
                        ext == "sql",
                        "sql_only/ 不应包含非 .sql 文件: {name}"
                    );
                }
                Some("config_only") => {
                    assert!(
                        ext == "py" || ext == "js",
                        "config_only/ 不应包含非 .py / .js 文件: {name}"
                    );
                }
                Some("excel_only") => {
                    assert!(
                        ext == "xlsx",
                        "excel_only/ 不应包含非 .xlsx 文件: {name}"
                    );
                }
                Some("mixed") => {
                    assert!(
                        ext == "sql" || ext == "py" || ext == "xlsx",
                        "mixed/ 不应包含 .sql/.py/.xlsx 之外的文件: {name}"
                    );
                }
                _ => {}
            }
        }
    }
}

fn assert_basic_fact_invariants(facts: &[UnifiedFact]) {
    assert!(
        facts.len() >= 10,
        "expected ≥ 10 UnifiedFact, got {}",
        facts.len()
    );
    for fact in facts {
        let anchor = fact.source_anchor();
        assert!(anchor.line >= 1, "anchor line < 1: {:?}", anchor);
        assert!(
            !anchor.file_path.as_os_str().is_empty(),
            "file_path empty: {:?}",
            anchor
        );
        assert!(fact.has_valid_anchor(), "invalid anchor: {:?}", anchor);
    }
}

#[test]
fn ingest_sql_only_directory_produces_only_sql_facts() {
    assert_fixtures_segregated();
    let dir = subdir("sql_only");

    let facts = ingest_unified_dir(&dir).expect("ingest sql_only");
    assert_basic_fact_invariants(&facts);

    // 全部 source_kind 必须为 Sql；与扩展名一一对应
    for fact in &facts {
        let anchor = fact.source_anchor();
        assert_eq!(
            anchor.source_kind,
            SourceKind::Sql,
            "sql_only/ 含非 Sql 事实: {:?}",
            anchor
        );
        assert_eq!(
            anchor.file_path.extension().and_then(|e| e.to_str()),
            Some("sql"),
            "source_kind=Sql 但扩展名不是 .sql: {:?}",
            anchor
        );
        assert!(anchor.sheet.is_none(), "Sql anchor 不应携带 sheet");
    }

    // SqlFact 必须能从 UnifiedFact 还原
    for fact in &facts {
        assert!(matches!(fact, UnifiedFact::Sql { .. }));
    }
}

#[test]
fn ingest_config_only_directory_produces_only_config_facts() {
    assert_fixtures_segregated();
    let dir = subdir("config_only");

    let facts = ingest_unified_dir(&dir).expect("ingest config_only");
    assert_basic_fact_invariants(&facts);

    for fact in &facts {
        let anchor = fact.source_anchor();
        assert_eq!(
            anchor.source_kind,
            SourceKind::Config,
            "config_only/ 含非 Config 事实: {:?}",
            anchor
        );
        let ext = anchor.file_path.extension().and_then(|e| e.to_str());
        assert!(
            ext == Some("py") || ext == Some("js"),
            "source_kind=Config 但扩展名不是 .py / .js: {:?}",
            anchor
        );
        assert!(anchor.sheet.is_none(), "Config anchor 不应携带 sheet");
        assert!(matches!(fact, UnifiedFact::Config { .. }));
    }
}

#[test]
fn ingest_excel_only_directory_produces_only_excel_facts() {
    assert_fixtures_segregated();
    let dir = subdir("excel_only");

    let facts = ingest_unified_dir(&dir).expect("ingest excel_only");
    assert_basic_fact_invariants(&facts);

    for fact in &facts {
        let anchor = fact.source_anchor();
        assert_eq!(
            anchor.source_kind,
            SourceKind::Excel,
            "excel_only/ 含非 Excel 事实: {:?}",
            anchor
        );
        assert_eq!(
            anchor.file_path.extension().and_then(|e| e.to_str()),
            Some("xlsx"),
            "source_kind=Excel 但扩展名不是 .xlsx: {:?}",
            anchor
        );
        // Excel 必须携带 sheet 名
        assert!(
            anchor.sheet.is_some(),
            "Excel anchor 必须携带 sheet: {:?}",
            anchor
        );
        assert!(matches!(fact, UnifiedFact::Excel { .. }));
    }
}

#[test]
fn ingest_mixed_directory_produces_three_source_kinds() {
    assert_fixtures_segregated();
    let dir = subdir("mixed");

    let facts = ingest_unified_dir(&dir).expect("ingest mixed");
    assert_basic_fact_invariants(&facts);

    // 至少 1 条 SQL、1 条 Config、1 条 Excel
    let mut sql_count = 0usize;
    let mut config_count = 0usize;
    let mut excel_count = 0usize;
    for fact in &facts {
        match fact {
            UnifiedFact::Sql { sql_fact } => {
                sql_count += 1;
                // SqlFact 字段自洽
                assert!(sql_fact.start_line >= 1);
                assert!(sql_fact.end_line >= sql_fact.start_line);
                assert!(sql_fact.start_col >= 1);
            }
            UnifiedFact::Config { config_token } => {
                config_count += 1;
                assert!(config_token.start_line >= 1);
                assert!(config_token.end_line >= config_token.start_line);
            }
            UnifiedFact::Excel { excel_cell, file_path } => {
                excel_count += 1;
                assert!(excel_cell.row_1based >= 1);
                assert!(!excel_cell.sheet.is_empty());
                assert!(!file_path.as_os_str().is_empty());
            }
        }
    }
    assert!(sql_count >= 1, "mixed 目录缺少 SQL 事实 (count={sql_count})");
    assert!(
        config_count >= 1,
        "mixed 目录缺少 Config 事实 (count={config_count})"
    );
    assert!(
        excel_count >= 1,
        "mixed 目录缺少 Excel 事实 (count={excel_count})"
    );
}

#[test]
fn ingest_mixed_directory_distinguishes_three_fact_kinds() {
    assert_fixtures_segregated();
    let dir = subdir("mixed");

    let facts = ingest_unified_dir(&dir).expect("ingest mixed");

    // 三种 source_kind 必须都能从 Vec<UnifiedFact> 中独立枚举
    let sql_facts: Vec<std::path::PathBuf> = facts
        .iter()
        .filter_map(|f| match f {
            UnifiedFact::Sql { sql_fact } => Some(sql_view(sql_fact)),
            _ => None,
        })
        .collect();
    let config_facts: Vec<std::path::PathBuf> = facts
        .iter()
        .filter_map(|f| match f {
            UnifiedFact::Config { config_token } => Some(config_view(config_token)),
            _ => None,
        })
        .collect();
    let excel_facts: Vec<std::path::PathBuf> = facts
        .iter()
        .filter_map(|f| match f {
            UnifiedFact::Excel { .. } => Some(excel_view(f)),
            _ => None,
        })
        .collect();

    assert!(!sql_facts.is_empty(), "mixed 中未分离出 SqlFact");
    assert!(!config_facts.is_empty(), "mixed 中未分离出 ConfigToken");
    assert!(!excel_facts.is_empty(), "mixed 中未分离出 ExcelCell");

    // 任何一条 SqlFact 的 file_path 扩展名必须是 .sql；ConfigToken 必须是 .py / .js；ExcelCell 必须是 .xlsx
    for v in &sql_facts {
        assert_eq!(v.extension().and_then(|e| e.to_str()), Some("sql"));
    }
    for v in &config_facts {
        let ext = v.extension().and_then(|e| e.to_str());
        assert!(
            ext == Some("py") || ext == Some("js"),
            "ConfigToken 扩展名非法: {ext:?}"
        );
    }
    for v in &excel_facts {
        assert_eq!(v.extension().and_then(|e| e.to_str()), Some("xlsx"));
    }
}

#[test]
fn ingest_unified_dir_is_deterministic_for_mixed() {
    assert_fixtures_segregated();
    let dir = subdir("mixed");

    let first = ingest_unified_dir(&dir).expect("first ingest");
    let second = ingest_unified_dir(&dir).expect("second ingest");

    assert_eq!(first.len(), second.len());
    for (a, b) in first.iter().zip(second.iter()) {
        assert_eq!(a.source_anchor(), b.source_anchor(), "anchor not stable");
    }
}

#[test]
fn ingest_unified_dir_skips_unknown_extension_silently() {
    // 在 mixed 目录里临时放一个 .txt 不应导致 ingest 报错（约定：未识别扩展名静默跳过）
    let tmp = tempfile::TempDir::new().expect("create tmp");
    let sql_src = subdir("mixed").join("sample.sql");
    let txt_dst = tmp.path().join("notes.txt");
    std::fs::copy(&sql_src, tmp.path().join("a.sql")).unwrap();
    std::fs::write(&txt_dst, "SELECT 1 -- 这是注释不是规则").unwrap();

    let facts = ingest_unified_dir(tmp.path()).expect("should skip .txt");
    assert!(!facts.is_empty(), "应至少含 1 条 SQL 事实");
    for fact in &facts {
        assert_eq!(
            fact.source_anchor().source_kind,
            SourceKind::Sql,
            "混入 .txt 后不应出现非 SQL 事实"
        );
    }
}

#[test]
fn corrupt_xlsx_returns_io_error_not_panic() {
    // 故意写一个损坏的 xlsx（文件头不是 zip magic），断言 ingest_excel 返回错误而非 panic
    let tmp = tempfile::TempDir::new().expect("create tmp");
    let bad = tmp.path().join("corrupt.xlsx");
    let payload = b"this-is-not-a-valid-xlsx-just-random-bytes";
    std::fs::write(&bad, payload).expect("write corrupt");

    // 直接走 ingest_excel 路径
    let result =
        antibi_rule_dsl_distiller::ingest::ingest_excel(&bad);
    assert!(
        result.is_err(),
        "损坏 xlsx 应返回错误，而非 Ok；got: {result:?}"
    );

    // 走 ingest_unified 也应折叠为 IngestError::Excel(_)
    let unified = ingest_unified(&bad);
    assert!(
        unified.is_err(),
        "损坏 xlsx 经 ingest_unified 应折叠为 IngestError"
    );
    match unified.expect_err("must be error") {
        IngestError::Excel(_) => {}
        other => panic!("期望 IngestError::Excel(_), got {other:?}"),
    }
}

#[test]
fn ingest_loaders_isolated_from_edge_fixtures() {
    // 明确断言：本测试套件不依赖 fixtures/edge/，与 edge_fixtures / boundary_fixtures 互不影响。
    // 即：即使 fixtures/edge/ 缺失（被人为删除），本测试仍能跑通。
    let edge_dir = integration_root().parent().map(|p| p.join("edge"));
    if let Some(edge) = edge_dir {
        if !edge.exists() {
            // edge/ 缺失不影响本套测试
            let _ = ingest_unified_dir(&subdir("sql_only")).expect("ingest sql_only without edge/");
            return;
        }
    }

    // 正常路径：edge/ 在场，本套测试照样跑通
    let dir = subdir("sql_only");
    let facts = ingest_unified_dir(&dir).expect("ingest");
    assert!(!facts.is_empty());
    assert!(facts
        .iter()
        .all(|f| f.source_anchor().source_kind == SourceKind::Sql));
}

/// 提取 SqlFact 视图（仅保留 file_path，避免直接外泄私有字段）
fn sql_view(f: &antibi_rule_dsl_distiller::ingest::SqlFact) -> std::path::PathBuf {
    f.file_path.clone()
}

/// 提取 ConfigToken 视图（仅保留 file_path）
fn config_view(f: &antibi_rule_dsl_distiller::ingest::ConfigToken) -> std::path::PathBuf {
    f.file_path.clone()
}

/// ExcelCell 视图：ExcelCell 不含 file_path，统一从 source_anchor 取
fn excel_view(f: &UnifiedFact) -> std::path::PathBuf {
    f.source_anchor().file_path.clone()
}