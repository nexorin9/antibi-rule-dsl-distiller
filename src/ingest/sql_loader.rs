use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use thiserror::Error;
use tree_sitter::{Node, Parser};

const MAX_SEMANTIC_DEPTH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SqlFactKind {
    Select,
    Where,
    Join,
    If,
    Case,
    And,
    Or,
    In,
    FunctionCall,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlFact {
    pub kind: SqlFactKind,
    pub file_path: PathBuf,
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub raw_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlSourceAnchor {
    pub file_path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub raw_text: String,
}

#[derive(Debug, Error)]
pub enum SqlParseError {
    #[error("无法加载 SQL grammar: {0}")]
    Language(String),
    #[error("SQL parser 未返回语法树: {file_path}")]
    ParseFailed { file_path: PathBuf },
    #[error("SQL 控制结构超过 {max_depth} 层，位置 {source_anchor:?}")]
    DepthExceeded {
        max_depth: usize,
        source_anchor: SqlSourceAnchor,
    },
}

pub struct SqlParser {
    parser: Parser,
}

impl SqlParser {
    pub fn new() -> Result<Self, SqlParseError> {
        let mut parser = Parser::new();
        parser
            .set_language(tree_sitter_sql::language())
            .map_err(|error| SqlParseError::Language(error.to_string()))?;
        Ok(Self { parser })
    }

    pub fn ingest_sql(
        &mut self,
        text: &str,
        file_path: impl AsRef<Path>,
    ) -> Result<Vec<SqlFact>, SqlParseError> {
        let file_path = file_path.as_ref();
        let tree = self
            .parser
            .parse(text, None)
            .ok_or_else(|| SqlParseError::ParseFailed {
                file_path: file_path.to_path_buf(),
            })?;

        let tokens = scan_sql_tokens(text);
        check_lexical_depth(text, file_path, &tokens)?;

        let mut located = Vec::new();
        visit_ast(
            tree.root_node(),
            text,
            file_path,
            0,
            &mut located,
        )?;

        // tree-sitter-sql 0.0.2 focuses on portable SQL and represents common
        // stored-procedure constructs (IF/CASE/JOIN) as recovery nodes. Preserve
        // those source anchors with a quote/comment-aware lexical pass instead of
        // silently dropping them.
        for token in tokens {
            let Some(kind) = keyword_kind(&token.word) else {
                continue;
            };
            located.push(LocatedFact::new(kind, token.start, token.end));
        }

        let mut seen = HashSet::new();
        located.retain(|fact| seen.insert((fact.kind, fact.start, fact.end)));
        located.sort_by_key(|fact| (fact.start, fact.end, fact.kind as u8));

        Ok(located
            .into_iter()
            .map(|fact| fact.into_sql_fact(text, file_path))
            .collect())
    }
}

pub fn ingest_sql(
    text: &str,
    file_path: impl AsRef<Path>,
) -> Result<Vec<SqlFact>, SqlParseError> {
    SqlParser::new()?.ingest_sql(text, file_path)
}

#[derive(Debug, Clone, Copy)]
struct LocatedFact {
    kind: SqlFactKind,
    start: usize,
    end: usize,
}

impl LocatedFact {
    fn new(kind: SqlFactKind, start: usize, end: usize) -> Self {
        Self { kind, start, end }
    }

    fn into_sql_fact(self, text: &str, file_path: &Path) -> SqlFact {
        let (start_line, start_col) = byte_to_line_col(text, self.start);
        let (end_line, end_col) = byte_to_line_col(text, self.end);
        SqlFact {
            kind: self.kind,
            file_path: file_path.to_path_buf(),
            start_line,
            start_col,
            end_line,
            end_col,
            raw_text: safe_utf8_slice(text, self.start, self.end).to_owned(),
        }
    }
}

fn visit_ast(
    node: Node<'_>,
    text: &str,
    file_path: &Path,
    enclosing_select_depth: usize,
    facts: &mut Vec<LocatedFact>,
) -> Result<(), SqlParseError> {
    let select_depth = if node.kind() == "select_statement" {
        enclosing_select_depth + 1
    } else {
        enclosing_select_depth
    };
    if select_depth > MAX_SEMANTIC_DEPTH {
        return Err(depth_error(text, file_path, node.start_byte()));
    }

    if let Some(kind) = ast_fact_kind(node, text) {
        facts.push(LocatedFact::new(kind, node.start_byte(), node.end_byte()));
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        visit_ast(child, text, file_path, select_depth, facts)?;
    }
    Ok(())
}

fn ast_fact_kind(node: Node<'_>, text: &str) -> Option<SqlFactKind> {
    match node.kind() {
        "select_statement" | "select_clause" => Some(SqlFactKind::Select),
        "where_clause" => Some(SqlFactKind::Where),
        "in_expression" => Some(SqlFactKind::In),
        "function_call" => Some(SqlFactKind::FunctionCall),
        "binary_expression" => {
            let raw = safe_utf8_slice(text, node.start_byte(), node.end_byte());
            if contains_ascii_word(raw, "AND") {
                Some(SqlFactKind::And)
            } else if contains_ascii_word(raw, "OR") {
                Some(SqlFactKind::Or)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct SqlToken {
    word: String,
    start: usize,
    end: usize,
    paren_depth: usize,
}

fn scan_sql_tokens(text: &str) -> Vec<SqlToken> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;
    let mut paren_depth: usize = 0;

    while index < bytes.len() {
        match bytes[index] {
            b'\'' | b'"' => {
                index = skip_quoted(bytes, index, bytes[index]);
            }
            b'-' if bytes.get(index + 1) == Some(&b'-') => {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                while index + 1 < bytes.len()
                    && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
            }
            b'(' => {
                paren_depth += 1;
                index += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                index += 1;
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                index += 1;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                tokens.push(SqlToken {
                    word: text[start..index].to_ascii_uppercase(),
                    start,
                    end: index,
                    paren_depth,
                });
            }
            _ => index += 1,
        }
    }
    tokens
}

fn skip_quoted(bytes: &[u8], mut index: usize, quote: u8) -> usize {
    index += 1;
    while index < bytes.len() {
        if bytes[index] == quote {
            if bytes.get(index + 1) == Some(&quote) {
                index += 2;
                continue;
            }
            return index + 1;
        }
        if bytes[index] == b'\\' && index + 1 < bytes.len() {
            index += 2;
        } else {
            index += 1;
        }
    }
    bytes.len()
}

fn check_lexical_depth(
    text: &str,
    file_path: &Path,
    tokens: &[SqlToken],
) -> Result<(), SqlParseError> {
    let mut select_paren_depths = Vec::new();
    let mut block_depth = 0usize;

    for token in tokens {
        match token.word.as_str() {
            "BEGIN" => block_depth += 1,
            "END" => block_depth = block_depth.saturating_sub(1),
            "IF" if block_depth + 1 > MAX_SEMANTIC_DEPTH => {
                return Err(depth_error(text, file_path, token.start));
            }
            "SELECT" => {
                select_paren_depths.push(token.paren_depth);
                let baseline = *select_paren_depths.iter().min().unwrap_or(&0);
                let nesting = token.paren_depth.saturating_sub(baseline) + 1;
                if nesting > MAX_SEMANTIC_DEPTH {
                    return Err(depth_error(text, file_path, token.start));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn depth_error(text: &str, file_path: &Path, byte: usize) -> SqlParseError {
    let (line, col) = byte_to_line_col(text, byte);
    SqlParseError::DepthExceeded {
        max_depth: MAX_SEMANTIC_DEPTH,
        source_anchor: SqlSourceAnchor {
            file_path: file_path.to_path_buf(),
            line,
            col,
            raw_text: line_at(text, byte).trim().to_owned(),
        },
    }
}

fn keyword_kind(word: &str) -> Option<SqlFactKind> {
    match word {
        "SELECT" => Some(SqlFactKind::Select),
        "WHERE" => Some(SqlFactKind::Where),
        "JOIN" => Some(SqlFactKind::Join),
        "IF" => Some(SqlFactKind::If),
        "CASE" => Some(SqlFactKind::Case),
        "AND" => Some(SqlFactKind::And),
        "OR" => Some(SqlFactKind::Or),
        "IN" => Some(SqlFactKind::In),
        _ => None,
    }
}

fn contains_ascii_word(text: &str, needle: &str) -> bool {
    scan_sql_tokens(text)
        .iter()
        .any(|token| token.word == needle)
}

fn byte_to_line_col(text: &str, byte: usize) -> (u32, u32) {
    let byte = floor_char_boundary(text, byte.min(text.len()));
    let before = &text[..byte];
    let line = before.bytes().filter(|byte| *byte == b'\n').count() as u32 + 1;
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    let col = text[line_start..byte].chars().count() as u32 + 1;
    (line, col)
}

fn line_at(text: &str, byte: usize) -> &str {
    let byte = floor_char_boundary(text, byte.min(text.len()));
    let start = text[..byte].rfind('\n').map_or(0, |index| index + 1);
    let end = text[byte..]
        .find('\n')
        .map_or(text.len(), |offset| byte + offset);
    &text[start..end]
}

fn safe_utf8_slice(text: &str, start: usize, end: usize) -> &str {
    let start = floor_char_boundary(text, start.min(text.len()));
    let end = ceil_char_boundary(text, end.min(text.len())).max(start);
    &text[start..end]
}

fn floor_char_boundary(text: &str, mut byte: usize) -> usize {
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

fn ceil_char_boundary(text: &str, mut byte: usize) -> usize {
    while byte < text.len() && !text.is_char_boundary(byte) {
        byte += 1;
    }
    byte
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_slice_expands_to_utf8_boundaries() {
        let text = "A医院B";
        assert_eq!(safe_utf8_slice(text, 2, 4), "医");
    }

    #[test]
    fn scanner_ignores_keywords_inside_quotes_and_comments() {
        let tokens = scan_sql_tokens("SELECT 'IF JOIN'; -- CASE\nWHERE x IN (1)");
        let words: Vec<_> = tokens.iter().map(|token| token.word.as_str()).collect();
        assert!(words.contains(&"SELECT"));
        assert!(words.contains(&"WHERE"));
        assert!(!words.contains(&"JOIN"));
        assert!(!words.contains(&"CASE"));
    }
}
