use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Dialect of the source file we are tokenizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigDialect {
    Python,
    JavaScript,
}

impl ConfigDialect {
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("py") => Some(ConfigDialect::Python),
            Some("js") | Some("mjs") | Some("cjs") | Some("jsx") => Some(ConfigDialect::JavaScript),
            _ => None,
        }
    }
}

/// One logical token surfaced from a Python / JavaScript config file.
///
/// The tokenizer is intentionally line-aware and quote-aware. It is not a
/// parser; it just emits anchors that the predicate-identification layer
/// (T07 / T08) consumes to spot drug-class strings, doctor-level literals
/// and rule assignments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigToken {
    pub kind: ConfigTokenKind,
    pub file_path: PathBuf,
    pub start_line: u32,
    pub start_col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub raw_text: String,
    /// All string literals (without surrounding quotes) captured inside the
    /// token's raw_text. Template literal interpolations `${...}` are stripped
    /// before recording.
    pub literals: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigTokenKind {
    /// `if`, `elif`, `else if` header line.
    IfHeader,
    /// A comparison expression captured inside an if condition
    /// (e.g. `drug.class == 'CARBAPENEM'`).
    Comparison,
    /// An assignment with `=` (Python) or `=` / `:` (JS object literal).
    Assignment,
    /// Opening brace / colon introducing a block.
    BlockStart,
    /// Closing brace / dedent closing a block.
    BlockEnd,
}

#[derive(Debug, Error)]
pub enum ConfigParseError {
    #[error("无法识别文件方言（需要 .py / .js / .mjs / .cjs / .jsx）: {file_path}")]
    UnknownDialect { file_path: PathBuf },
    #[error("文件第 {line} 行存在未闭合的 {quote} 引号 / 反引号")]
    UnclosedQuote {
        line: u32,
        quote: char,
        file_path: PathBuf,
    },
    #[error("文件第 {line} 行花括号 / 缩进块未闭合")]
    UnclosedBlock { line: u32, file_path: PathBuf },
}

/// Tokenize a Python or JavaScript configuration file.
///
/// The tokenizer intentionally avoids a real parser so the MVP can stay
/// dependency-light. It emits anchors plus a flat list of string literals for
/// downstream predicate identification.
pub fn config_tokenize(
    text: &str,
    file_path: impl AsRef<Path>,
) -> Result<Vec<ConfigToken>, ConfigParseError> {
    let file_path = file_path.as_ref();
    let dialect = ConfigDialect::from_path(file_path).ok_or_else(|| {
        ConfigParseError::UnknownDialect {
            file_path: file_path.to_path_buf(),
        }
    })?;

    validate_quotes(text, file_path)?;
    if dialect == ConfigDialect::JavaScript {
        validate_braces(text, file_path)?;
    }

    let mut out = Vec::new();
    match dialect {
        ConfigDialect::Python => scan_python(text, file_path, &mut out),
        ConfigDialect::JavaScript => scan_javascript(text, file_path, &mut out),
    }
    Ok(out)
}

fn validate_quotes(text: &str, file_path: &Path) -> Result<(), ConfigParseError> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut line: u32 = 1;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\'' | b'"' | b'`' => {
                let quote = byte as char;
                let opened_at_line = line;
                let end = match skip_quoted(bytes, index, byte) {
                    Some(end) => end,
                    None => {
                        return Err(ConfigParseError::UnclosedQuote {
                            line: opened_at_line,
                            quote,
                            file_path: file_path.to_path_buf(),
                        });
                    }
                };
                for &b in &bytes[index..end] {
                    if b == b'\n' {
                        line += 1;
                    }
                }
                index = end;
            }
            b'\n' => {
                line += 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    Ok(())
}

fn skip_quoted(bytes: &[u8], mut index: usize, quote: u8) -> Option<usize> {
    index += 1;
    while index < bytes.len() {
        let b = bytes[index];
        if b == quote {
            if bytes.get(index + 1) == Some(&quote) {
                index += 2;
                continue;
            }
            return Some(index + 1);
        }
        if quote == b'`' && b == b'$' && bytes.get(index + 1) == Some(&b'{') {
            let mut depth = 1usize;
            index += 2;
            while index < bytes.len() && depth > 0 {
                match bytes[index] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    b'\'' | b'"' | b'`' => {
                        let inner = skip_quoted(bytes, index, bytes[index])?;
                        index = inner;
                        continue;
                    }
                    _ => {}
                }
                index += 1;
            }
            if depth != 0 {
                return None;
            }
            continue;
        }
        if b == b'\\' && index + 1 < bytes.len() {
            index += 2;
        } else {
            index += 1;
        }
    }
    None
}

fn validate_braces(text: &str, file_path: &Path) -> Result<(), ConfigParseError> {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut depth: i32 = 0;
    let mut last_open_line: u32 = 1;
    let mut line: u32 = 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\'' | b'"' | b'`' => {
                let end = skip_quoted(bytes, index, bytes[index]).ok_or_else(|| {
                    ConfigParseError::UnclosedQuote {
                        line,
                        quote: bytes[index] as char,
                        file_path: file_path.to_path_buf(),
                    }
                })?;
                for &b in &bytes[index..end] {
                    if b == b'\n' {
                        line += 1;
                    }
                }
                index = end;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                while index + 1 < bytes.len()
                    && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    if bytes[index] == b'\n' {
                        line += 1;
                    }
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
            }
            b'{' => {
                if depth == 0 {
                    last_open_line = line;
                }
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth -= 1;
                index += 1;
            }
            b'\n' => {
                line += 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    if depth != 0 {
        return Err(ConfigParseError::UnclosedBlock {
            line: last_open_line,
            file_path: file_path.to_path_buf(),
        });
    }
    Ok(())
}

// ---------- Python scanner ----------

fn scan_python(text: &str, file_path: &Path, out: &mut Vec<ConfigToken>) {
    let mut line: u32 = 1;
    let mut col: u32 = 1;
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let start = index;
        let start_line = line;
        let start_col = col;
        let line_text = take_line(&bytes[index..]);
        let line_len = line_text.len();

        // Strip inline comment
        let code = strip_py_comment(line_text);
        let trimmed = code.trim_start();

        if let Some(rest) = trimmed.strip_prefix("if ") {
            push_if_header(out, file_path, &code, rest, start_line, start_col);
        } else if let Some(rest) = trimmed.strip_prefix("elif ") {
            push_if_header(out, file_path, &code, rest, start_line, start_col);
        } else if trimmed == "else:" || trimmed.starts_with("else:") {
            push_simple(out, ConfigTokenKind::IfHeader, file_path, &code, start_line, start_col);
        } else if is_py_assignment(trimmed) {
            let literals = collect_literals(&code);
            out.push(ConfigToken {
                kind: ConfigTokenKind::Assignment,
                file_path: file_path.to_path_buf(),
                start_line,
                start_col,
                end_line: start_line,
                end_col: start_col + line_len as u32,
                raw_text: code.to_string(),
                literals,
            });
        } else if trimmed.ends_with(':') && !trimmed.is_empty() {
            push_simple(out, ConfigTokenKind::BlockStart, file_path, &code, start_line, start_col);
        } else if matches!(trimmed, "break" | "pass" | "continue") {
            // skip control keywords silently
        } else if !trimmed.is_empty() {
            // Inline statement (e.g. assignment body, function call). Treat
            // it as an assignment candidate when it contains `=`.
            if code.contains('=') && !code.contains("==") && !code.contains("!=") {
                let literals = collect_literals(&code);
                out.push(ConfigToken {
                    kind: ConfigTokenKind::Assignment,
                    file_path: file_path.to_path_buf(),
                    start_line,
                    start_col,
                    end_line: start_line,
                    end_col: start_col + line_len as u32,
                    raw_text: code.to_string(),
                    literals,
                });
            }
        }

        // Advance counters past the line
        index += line_len;
        if index < bytes.len() && bytes[index] == b'\n' {
            index += 1;
        }
        line += 1;
        col = 1;
        let _ = start;
    }
}

fn push_if_header(
    out: &mut Vec<ConfigToken>,
    file_path: &Path,
    code: &str,
    rest: &str,
    start_line: u32,
    start_col: u32,
) {
    let literals = collect_literals(code);
    let condition = rest.trim_end_matches(':').trim();
    let _ = code;
    out.push(ConfigToken {
        kind: ConfigTokenKind::IfHeader,
        file_path: file_path.to_path_buf(),
        start_line,
        start_col,
        end_line: start_line,
        end_col: start_col + code.chars().count() as u32,
        raw_text: code.to_string(),
        literals: literals.clone(),
    });
    if !condition.is_empty() {
        out.push(ConfigToken {
            kind: ConfigTokenKind::Comparison,
            file_path: file_path.to_path_buf(),
            start_line,
            start_col: start_col + (code.len() - code.trim_start().len()) as u32 + 3,
            end_line: start_line,
            end_col: start_col + code.chars().count() as u32,
            raw_text: condition.to_string(),
            literals,
        });
    }
}

fn push_simple(
    out: &mut Vec<ConfigToken>,
    kind: ConfigTokenKind,
    file_path: &Path,
    code: &str,
    start_line: u32,
    start_col: u32,
) {
    out.push(ConfigToken {
        kind,
        file_path: file_path.to_path_buf(),
        start_line,
        start_col,
        end_line: start_line,
        end_col: start_col + code.chars().count() as u32,
        raw_text: code.to_string(),
        literals: Vec::new(),
    });
}

fn strip_py_comment(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut index = 0usize;
    while index < bytes.len() {
        let b = bytes[index];
        match b {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b'#' if !in_single && !in_double => return line[..index].to_string(),
            _ => {}
        }
        index += 1;
    }
    line.to_string()
}

fn is_py_assignment(trimmed: &str) -> bool {
    // Variable = value or CONST = ... — exclude comparisons
    if trimmed.starts_with("elif ") || trimmed.starts_with("if ") {
        return false;
    }
    if !trimmed.contains('=') {
        return false;
    }
    if trimmed.contains("==") || trimmed.contains("!=") || trimmed.contains("<=") || trimmed.contains(">=") {
        return false;
    }
    let bytes = trimmed.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'\'' if !in_double => in_single = !in_single,
            b'"' if !in_single => in_double = !in_double,
            b'=' if !in_single && !in_double => {
                // Make sure it isn't `=>` (walrus not allowed in classic py)
                if bytes.get(i + 1) == Some(&b'=') || bytes.get(i + 1) == Some(&b'>') {
                    continue;
                }
                // Make sure it isn't a keyword argument on its own
                return true;
            }
            _ => {}
        }
    }
    false
}

fn take_line(rest: &[u8]) -> &str {
    let end = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
    std::str::from_utf8(&rest[..end]).unwrap_or("")
}

// ---------- JavaScript scanner ----------

fn scan_javascript(text: &str, file_path: &Path, out: &mut Vec<ConfigToken>) {
    let mut line: u32 = 1;
    let bytes = text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        let start_line = line;
        let line_text = take_line(&bytes[index..]);
        let line_len = line_text.len();
        let code = strip_js_comment(line_text);
        let trimmed = code.trim_start();

        // Multi-line const/let/var = { ... } blocks: collapse into one
        // Assignment and capture literals across the whole body.
        if is_js_multi_line_assignment(trimmed) {
            let (block_end_index, block_end_line, full_block) =
                collect_js_block(&bytes[index..], line_len);
            let literals = collect_literals(&full_block);
            out.push(ConfigToken {
                kind: ConfigTokenKind::Assignment,
                file_path: file_path.to_path_buf(),
                start_line,
                start_col: 1,
                end_line: block_end_line,
                end_col: 1,
                raw_text: full_block.clone(),
                literals,
            });
            // Advance past the entire block.
            index += block_end_index;
            if index < bytes.len() && bytes[index] == b'\n' {
                index += 1;
            }
            line = block_end_line + 1;
            continue;
        }

        let (kind, emit_comparison) = classify_js_line(trimmed);
        if let Some(kind) = kind {
            let literals = collect_literals(&code);
            out.push(ConfigToken {
                kind,
                file_path: file_path.to_path_buf(),
                start_line,
                start_col: 1,
                end_line: start_line,
                end_col: code.chars().count() as u32 + 1,
                raw_text: code.to_string(),
                literals: literals.clone(),
            });
            if emit_comparison && kind == ConfigTokenKind::IfHeader {
                let condition = condition_after_if(trimmed);
                if !condition.is_empty() {
                    out.push(ConfigToken {
                        kind: ConfigTokenKind::Comparison,
                        file_path: file_path.to_path_buf(),
                        start_line,
                        start_col: 1,
                        end_line: start_line,
                        end_col: code.chars().count() as u32 + 1,
                        raw_text: condition.to_string(),
                        literals,
                    });
                }
            }
            // If the line also opens a block (e.g. `if (...) {`), emit a
            // BlockStart so downstream skeleton-grouping can align braces.
            if trimmed.ends_with('{') || trimmed.ends_with(" {") {
                out.push(ConfigToken {
                    kind: ConfigTokenKind::BlockStart,
                    file_path: file_path.to_path_buf(),
                    start_line,
                    start_col: 1,
                    end_line: start_line,
                    end_col: code.chars().count() as u32 + 1,
                    raw_text: code.to_string(),
                    literals: Vec::new(),
                });
            }
        }

        index += line_len;
        if index < bytes.len() && bytes[index] == b'\n' {
            index += 1;
        }
        line += 1;
    }
}

fn is_js_multi_line_assignment(trimmed: &str) -> bool {
    let is_decl = trimmed.starts_with("const ")
        || trimmed.starts_with("let ")
        || trimmed.starts_with("var ")
        || trimmed.starts_with("function ")
        || trimmed.starts_with("RULE");
    is_decl && trimmed.contains('=') && trimmed.contains('{') && !trimmed.ends_with('}')
}

/// Walk forward through the bytes from `start`, returning the byte index just
/// after the matching close brace for a block opened by `{`, the line number
/// of the closing brace, and the concatenated text of the block.
fn collect_js_block(bytes: &[u8], first_line_len: usize) -> (usize, u32, String) {
    let mut depth: i32 = 0;
    let mut index = 0usize;
    let mut line: u32 = 1;
    let mut opened = false;
    let mut block_text = String::new();

    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\'' | b'"' | b'`' => {
                if let Some(end) = skip_quoted(bytes, index, byte) {
                    if opened {
                        block_text.push_str(
                            std::str::from_utf8(&bytes[index..end]).unwrap_or(""),
                        );
                    }
                    index = end;
                    continue;
                }
                index += 1;
            }
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                if opened {
                    block_text.push('\n');
                    line += 1;
                }
                continue;
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                index += 2;
                while index + 1 < bytes.len()
                    && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    if bytes[index] == b'\n' {
                        line += 1;
                    }
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
                continue;
            }
            b'{' => {
                depth += 1;
                opened = true;
                if depth == 1 {
                    // include the open brace line and everything after it
                    let line_text = take_line(&bytes[index..]);
                    block_text.push_str(line_text);
                    block_text.push('\n');
                    let consumed = line_text.len();
                    index += consumed;
                    if index < bytes.len() && bytes[index] == b'\n' {
                        index += 1;
                    }
                    line += 1;
                    continue;
                }
                index += 1;
            }
            b'}' => {
                depth -= 1;
                if opened {
                    let line_text = take_line(&bytes[index..]);
                    block_text.push_str(line_text);
                    let consumed = line_text.len();
                    index += consumed;
                    if depth == 0 {
                        return (index, line, block_text);
                    }
                    block_text.push('\n');
                    if index < bytes.len() && bytes[index] == b'\n' {
                        index += 1;
                    }
                    line += 1;
                    continue;
                }
                index += 1;
            }
            b'\n' => {
                if opened {
                    block_text.push('\n');
                    line += 1;
                }
                index += 1;
            }
            _ => {
                if !opened {
                    // Pre-brace portion of the line; track line counts.
                    if byte == b'\n' {
                        line += 1;
                    }
                    index += 1;
                } else {
                    // Inside block: copy char by char.
                    let line_text = take_line(&bytes[index..]);
                    block_text.push_str(line_text);
                    let consumed = line_text.len();
                    index += consumed;
                    if index < bytes.len() && bytes[index] == b'\n' {
                        block_text.push('\n');
                        index += 1;
                        line += 1;
                    } else if consumed == 0 {
                        index += 1;
                    }
                }
            }
        }
        let _ = first_line_len;
    }
    (index, line, block_text)
}

fn classify_js_line(trimmed: &str) -> (Option<ConfigTokenKind>, bool) {
    if trimmed.starts_with("if (") || trimmed.starts_with("if(") {
        return (Some(ConfigTokenKind::IfHeader), true);
    }
    if trimmed.starts_with("else if (") || trimmed.starts_with("else if(") {
        return (Some(ConfigTokenKind::IfHeader), true);
    }
    if trimmed == "else {" || trimmed.starts_with("else{") {
        return (Some(ConfigTokenKind::IfHeader), false);
    }
    if trimmed.starts_with("function ") || trimmed.starts_with("const ") || trimmed.starts_with("let ")
        || trimmed.starts_with("var ")
    {
        if trimmed.contains('=') {
            return (Some(ConfigTokenKind::Assignment), false);
        }
    }
    if trimmed == "{"
        || trimmed.ends_with(" {")
        || trimmed.ends_with("{")
    {
        return (Some(ConfigTokenKind::BlockStart), false);
    }
    if trimmed == "}" || trimmed.ends_with(" }") || trimmed.ends_with("}") {
        return (Some(ConfigTokenKind::BlockEnd), false);
    }
    if trimmed.starts_with("RULE")
        || (trimmed.contains("kind:")
            && trimmed.contains("PAYMENT_LIMIT")
            || trimmed.contains("class:")
            || trimmed.contains("rule_id:"))
    {
        return (Some(ConfigTokenKind::Assignment), false);
    }
    (None, false)
}

fn condition_after_if(trimmed: &str) -> String {
    let after = if let Some(rest) = trimmed.strip_prefix("else if") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("if") {
        rest
    } else {
        return String::new();
    };
    let after = after.trim_start();
    let after = after.trim_start_matches('(');
    // Find matching close paren
    let mut depth = 1i32;
    let bytes = after.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() && depth > 0 {
        match bytes[index] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            break;
        }
        index += 1;
    }
    after[..index].trim().to_string()
}

fn strip_js_comment(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut in_back = false;
    let mut index = 0usize;
    while index < bytes.len() {
        let b = bytes[index];
        match b {
            b'\'' if !in_double && !in_back => in_single = !in_single,
            b'"' if !in_single && !in_back => in_double = !in_double,
            b'`' if !in_single && !in_double => in_back = !in_back,
            b'/' if !in_single && !in_double && !in_back => {
                if bytes.get(index + 1) == Some(&b'/') {
                    return line[..index].to_string();
                }
            }
            _ => {}
        }
        index += 1;
    }
    line.to_string()
}

// ---------- Shared literal collector ----------

fn collect_literals(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut literals = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let b = bytes[index];
        if b == b'\'' || b == b'"' || b == b'`' {
            let quote = b;
            // Skip Python triple-quoted docstring prefix — treat as a single
            // quote to keep behavior simple; downstream can ignore unusually
            // long literals.
            let start = index + 1;
            let after = index + 1;
            let end_pos = skip_quoted(bytes, index, quote);
            let Some(end) = end_pos else { break };
            let inner_end = end.saturating_sub(1);
            let raw = &text[start..inner_end];
            let cleaned = if quote == b'`' {
                strip_template(raw)
            } else {
                raw.to_string()
            };
            if !cleaned.is_empty() {
                literals.push(cleaned);
            }
            index = end;
            let _ = after;
        } else {
            index += 1;
        }
    }
    literals
}

fn strip_template(raw: &str) -> String {
    // Remove ${...} interpolations — leave surrounding text.
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'$' && bytes.get(index + 1) == Some(&b'{') {
            index += 2;
            let mut depth = 1i32;
            while index < bytes.len() && depth > 0 {
                match bytes[index] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    index += 1;
                    break;
                }
                index += 1;
            }
            continue;
        }
        out.push(raw[index..].chars().next().unwrap());
        index += raw[index..].chars().next().unwrap().len_utf8();
    }
    out
}