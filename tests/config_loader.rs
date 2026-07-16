use antibi_rule_dsl_distiller::ingest::{
    config_tokenize, ConfigParseError, ConfigTokenKind,
};
use std::path::PathBuf;

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("config")
        .join(name)
}

#[test]
fn python_if_chain_extracts_anchors_and_literals() {
    let path = fixture_path("antibi_rules.py");
    let text = std::fs::read_to_string(&path).expect("fixture present");
    let tokens = config_tokenize(&text, &path).expect("tokenize succeeds");

    assert!(
        tokens.len() >= 8,
        "expected >= 8 tokens for if-chain fixture, got {}",
        tokens.len()
    );

    let if_headers: Vec<_> = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::IfHeader)
        .collect();
    assert!(
        if_headers.len() >= 4,
        "expected >= 4 if/elif headers, got {}",
        if_headers.len()
    );

    // Drug-class literals must be captured somewhere in the token list.
    let all_literals: Vec<&str> = tokens
        .iter()
        .flat_map(|t| t.literals.iter().map(|s| s.as_str()))
        .collect();
    for needle in [
        "CARBAPENEM",
        "GLYCYLCYCLINE",
        "OXAZOLIDINONE",
        "副主任医师",
        "主任医师",
    ] {
        assert!(
            all_literals.iter().any(|l| l.contains(needle)),
            "expected literal {needle:?} to be captured, literals={all_literals:?}"
        );
    }

    // Each token must point to a real line in the file.
    let total_lines = text.lines().count() as u32;
    for t in &tokens {
        assert!(t.start_line >= 1 && t.start_line <= total_lines);
        assert!(t.end_line >= t.start_line);
        assert!(t.start_col >= 1);
    }

    // At least one Assignment must be emitted for the RULE_xxx = {...} lines.
    let assignments: Vec<_> = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::Assignment)
        .collect();
    assert!(
        assignments.len() >= 3,
        "expected >= 3 assignments (RULE_xxx), got {}",
        assignments.len()
    );
}

#[test]
fn python_rule_assignment_captures_string_literals() {
    let path = fixture_path("rule_assignments.py");
    let text = std::fs::read_to_string(&path).expect("fixture present");
    let tokens = config_tokenize(&text, &path).expect("tokenize succeeds");

    let assignments: Vec<_> = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::Assignment)
        .collect();
    assert!(
        assignments.len() >= 3,
        "expected >= 3 RULE assignments, got {}",
        assignments.len()
    );

    // Every assignment must capture its value-side string literal.
    let joined: Vec<String> = assignments
        .iter()
        .flat_map(|t| t.literals.clone())
        .collect();
    for needle in ["CARBAPENEM", "支付限制", "GLYCOPEPTIDE"] {
        assert!(
            joined.iter().any(|l| l.contains(needle)),
            "assignment literal {needle:?} missing in {joined:?}"
        );
    }
}

#[test]
fn javascript_object_rule_extracts_anchors() {
    let path = fixture_path("antibi_rules.js");
    let text = std::fs::read_to_string(&path).expect("fixture present");
    let tokens = config_tokenize(&text, &path).expect("tokenize succeeds");

    // At least 3 if / else if headers and 3 RULE assignments.
    let if_headers = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::IfHeader)
        .count();
    let assignments = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::Assignment)
        .count();
    let block_starts = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::BlockStart)
        .count();
    assert!(if_headers >= 3, "if_headers={if_headers}");
    assert!(assignments >= 3, "assignments={assignments}");
    assert!(block_starts >= 3, "block_starts={block_starts}");

    // Template literal with ${...} interpolation must keep the surrounding text
    // and drop the interpolated expression.
    let literals: Vec<String> = tokens
        .iter()
        .flat_map(|t| t.literals.clone())
        .collect();
    let joined = literals.join("|");
    assert!(
        joined.contains("CARBAPENEM"),
        "CARBAPENEM literal missing in {joined:?}"
    );
    assert!(
        !joined.contains("drugName"),
        "${{...}} interpolation should be stripped, got {joined:?}"
    );

    let total_lines = text.lines().count() as u32;
    for t in &tokens {
        assert!(t.start_line >= 1 && t.start_line <= total_lines);
    }
}

#[test]
fn javascript_rule_module_with_const_assignment() {
    let path = fixture_path("rule_module.js");
    let text = std::fs::read_to_string(&path).expect("fixture present");
    let tokens = config_tokenize(&text, &path).expect("tokenize succeeds");

    let assignments = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::Assignment)
        .count();
    assert!(assignments >= 3, "assignments={assignments}");

    let if_headers = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::IfHeader)
        .count();
    assert!(if_headers >= 3, "if_headers={if_headers}");

    let literals: Vec<String> = tokens
        .iter()
        .flat_map(|t| t.literals.clone())
        .collect();
    let joined = literals.join("|");
    for needle in ["GLYCYLCYCLINE", "POLYMYXIN", "副主任医师"] {
        assert!(
            joined.contains(needle),
            "expected literal {needle:?} present, got {joined:?}"
        );
    }
}

#[test]
fn unclosed_single_quote_returns_error_with_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("broken.py");
    std::fs::write(&path, "RULE = 'CARBAPENEM\nx = 1\n").expect("write");
    let text = std::fs::read_to_string(&path).expect("read");
    let err = config_tokenize(&text, &path).expect_err("should fail");
    match err {
        ConfigParseError::UnclosedQuote { line, quote, .. } => {
            assert_eq!(line, 1, "unclosed quote opened on line 1");
            assert_eq!(quote, '\'');
        }
        other => panic!("expected UnclosedQuote, got {other:?}"),
    }
}

#[test]
fn unclosed_double_quote_in_js_reports_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("broken.js");
    std::fs::write(&path, "const X = \"PAYMENT_LIMIT;\nconst Y = 2;\n").expect("write");
    let text = std::fs::read_to_string(&path).expect("read");
    let err = config_tokenize(&text, &path).expect_err("should fail");
    match err {
        ConfigParseError::UnclosedQuote { line, quote, .. } => {
            assert_eq!(line, 1);
            assert_eq!(quote, '"');
        }
        other => panic!("expected UnclosedQuote, got {other:?}"),
    }
}

#[test]
fn unmatched_brace_in_js_returns_error_with_line() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("broken.js");
    std::fs::write(
        &path,
        "function rule() {\n  if (drug.class === 'CARBAPENEM') {\n    return true;\n",
    )
    .expect("write");
    let text = std::fs::read_to_string(&path).expect("read");
    let err = config_tokenize(&text, &path).expect_err("should fail");
    match err {
        ConfigParseError::UnclosedBlock { line, .. } => {
            assert_eq!(line, 1, "outer brace opened on line 1");
        }
        other => panic!("expected UnclosedBlock, got {other:?}"),
    }
}

#[test]
fn unknown_dialect_returns_clear_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.txt");
    std::fs::write(&path, "if x = 1: pass").expect("write");
    let text = std::fs::read_to_string(&path).expect("read");
    let err = config_tokenize(&text, &path).expect_err("should fail");
    assert!(matches!(err, ConfigParseError::UnknownDialect { .. }));
}

#[test]
fn py_comment_does_not_split_assignment() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("commented.py");
    std::fs::write(
        &path,
        "# top-level rule\nRULE_1 = 'CARBAPENEM'  # inline comment\nif RULE_1:\n    pass\n",
    )
    .expect("write");
    let text = std::fs::read_to_string(&path).expect("read");
    let tokens = config_tokenize(&text, &path).expect("tokenize succeeds");
    let assignments = tokens
        .iter()
        .filter(|t| t.kind == ConfigTokenKind::Assignment)
        .count();
    assert!(assignments >= 1, "expected at least one assignment");
    let literals: Vec<String> = tokens
        .iter()
        .flat_map(|t| t.literals.clone())
        .collect();
    assert!(
        literals.iter().any(|l| l == "CARBAPENEM"),
        "literals should still contain CARBAPENEM, got {literals:?}"
    );
}