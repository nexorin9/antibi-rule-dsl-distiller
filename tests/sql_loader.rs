use antibi_rule_dsl_distiller::ingest::{ingest_sql, SqlFactKind, SqlParseError};

const IF_CHAIN_SQL: &str = r#"
CREATE FUNCTION antibiotic_gate()
RETURNS integer AS $$
IF EXISTS (SELECT 1 FROM prescriptions WHERE drug_class IN ('CARBAPENEM'))
BEGIN
    SELECT COUNT(order_id)
    FROM prescriptions p
    JOIN doctors d ON p.doctor_id = d.id
    WHERE p.route IN ('iv', 'im')
      AND d.level IN ('chief', 'associate_chief')
      OR p.emergency_flag = TRUE;
END
$$ LANGUAGE SQL;
"#;

const NESTED_QUERY_SQL: &str = r#"
SELECT outer_rule.rule_id, COUNT(outer_rule.rule_id)
FROM (
    SELECT middle_rule.rule_id, middle_rule.drug_class
    FROM (
        SELECT rule_id, drug_class
        FROM antibiotic_rules
        WHERE enabled = TRUE
          AND drug_class IN ('CARBAPENEM', 'GLYCOPEPTIDE')
    ) middle_rule
    WHERE middle_rule.rule_id IN (SELECT rule_id FROM approvals WHERE active = TRUE)
) outer_rule
JOIN audit_log a ON a.rule_id = outer_rule.rule_id
WHERE a.operator IN ('clinical_pharmacist', 'info_engineer')
  OR a.reviewed_at IS NULL;
"#;

const CASE_WHEN_SQL: &str = r#"
SELECT rule_id,
       CASE
           WHEN drug_class IN ('CARBAPENEM') AND route IN ('iv') THEN 'special'
           WHEN drug_class IN ('GLYCOPEPTIDE') OR route IN ('im') THEN 'review'
           ELSE 'normal'
       END AS approval_band,
       COALESCE(guideline_id, '未配置指南') AS guideline_label
FROM antibiotic_rules
WHERE hospital_name = '某医院'
  AND enabled = TRUE
  OR payer_doc IN ('LOCAL_POLICY');
"#;

#[test]
fn extracts_supported_constructs_with_one_based_coordinates() {
    for (path, sql) in [
        ("if_chain.sql", IF_CHAIN_SQL),
        ("nested.sql", NESTED_QUERY_SQL),
        ("case_when.sql", CASE_WHEN_SQL),
    ] {
        let facts = ingest_sql(sql, path).expect("fixture should parse");
        assert!(facts.len() >= 8, "{path} only produced {} facts", facts.len());
        assert!(facts.iter().all(|fact| fact.start_line >= 1));
        assert!(facts.iter().all(|fact| fact.start_col >= 1));
        assert!(facts.iter().all(|fact| fact.end_line >= fact.start_line));
        assert!(facts.iter().all(|fact| fact.file_path.to_string_lossy() == path));
    }
}

#[test]
fn preserves_if_case_join_and_function_facts() {
    let if_facts = ingest_sql(IF_CHAIN_SQL, "if_chain.sql").unwrap();
    assert!(if_facts.iter().any(|fact| fact.kind == SqlFactKind::If));
    assert!(if_facts.iter().any(|fact| fact.kind == SqlFactKind::Join));

    let case_facts = ingest_sql(CASE_WHEN_SQL, "case_when.sql").unwrap();
    assert!(case_facts.iter().any(|fact| fact.kind == SqlFactKind::Case));
    assert!(case_facts
        .iter()
        .any(|fact| fact.kind == SqlFactKind::FunctionCall));
}

#[test]
fn raw_text_remains_valid_utf8() {
    let facts = ingest_sql(CASE_WHEN_SQL, "case_when.sql").unwrap();
    assert!(facts.iter().all(|fact| std::str::from_utf8(fact.raw_text.as_bytes()).is_ok()));
    assert!(facts.iter().any(|fact| fact.raw_text.contains("某医院") || fact.raw_text == "WHERE"));
}

#[test]
fn rejects_queries_nested_beyond_sixteen_levels_without_panicking() {
    let mut sql = "SELECT rule_id FROM rules".to_owned();
    for depth in 0..20 {
        sql = format!("SELECT level_{depth}.rule_id FROM ({sql}) level_{depth}");
    }

    let error = ingest_sql(&sql, "too_deep.sql").expect_err("depth must be rejected");
    match error {
        SqlParseError::DepthExceeded {
            max_depth,
            source_anchor,
        } => {
            assert_eq!(max_depth, 16);
            assert_eq!(source_anchor.file_path.to_string_lossy(), "too_deep.sql");
            assert!(source_anchor.line >= 1);
            assert!(source_anchor.col >= 1);
        }
        other => panic!("unexpected error: {other}"),
    }
}
