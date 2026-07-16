//! Cleanup verification for Phase 7 (publish cleanup).
//!
//! Asserts that the project subdirectory is publishable:
//!   - No `target/` (cargo build artifacts)
//!   - No `*.log` / `*.tmp` (build/test logs)
//!   - No `__pycache__/`, `.cache/`, `.pytest_cache/`, `.mypy_cache/`, `.ruff_cache/`
//!   - No `coverage/`, `dist/`, `build/` (test coverage / build outputs)
//!   - No `score.json` (round-level metadata, must not enter GitHub repo)
//!   - Total project size (excluding `target/`) <= 5 MB
//!
//! Source code, README, fixtures, scripts, docs, schemas, examples,
//! Cargo.toml / Cargo.lock, .env.example, .gitignore, qrcode.jpg are
//! preserved as expected.

use std::fs;
use std::path::{Path, PathBuf};

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

const FORBIDDEN_DIRS: &[&str] = &[
    "target",
    "dist",
    "build",
    "coverage",
    "__pycache__",
    ".cache",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    "tmp",
    "temp",
    ".next",
    ".nuxt",
];

const FORBIDDEN_TOP_LEVEL_FILES: &[&str] = &["score.json"];

const REQUIRED_TOP_LEVEL_ENTRIES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "README.md",
    ".gitignore",
    ".env.example",
    "qrcode.jpg",
    "src",
    "tests",
    "fixtures",
    "scripts",
    "docs",
    "schemas",
    "examples",
];

/// Returns the project root directory for this integration test.
fn project_root() -> PathBuf {
    PathBuf::from(PROJECT_ROOT)
}

/// Walks `root` and returns the immediate child paths (files or directories).
fn list_children(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(root) {
        Ok(it) => it,
        Err(e) => panic!("cannot read {}: {}", root.display(), e),
    };
    for entry in entries.flatten() {
        out.push(entry.path());
    }
    out
}

/// Recursively walks `root`, returning all file paths (excluding `target/`).
fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn visit(p: &Path, out: &mut Vec<PathBuf>) {
        let entries = match fs::read_dir(p) {
            Ok(it) => it,
            Err(_) => return,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // Always skip target/ — its size dwarfs everything else.
            if path.file_name().map(|n| n == "target").unwrap_or(false) {
                continue;
            }
            if path.is_file() {
                out.push(path);
            } else if path.is_dir() {
                visit(&path, out);
            }
        }
    }
    visit(root, &mut out);
    out
}

#[test]
fn no_forbidden_build_directories_present() {
    let root = project_root();
    let names: Vec<String> = list_children(&root)
        .iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(String::from))
        .collect();

    for forbidden in FORBIDDEN_DIRS {
        assert!(
            !names.iter().any(|n| n == forbidden),
            "forbidden build/cache dir '{}' still exists at project root; \
             Phase 7 cleanup did not remove it",
            forbidden
        );
    }
}

#[test]
fn no_top_level_log_or_tmp_files() {
    let root = project_root();
    let names: Vec<String> = list_children(&root)
        .iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(String::from))
        .collect();

    let log_or_tmp: Vec<&String> = names
        .iter()
        .filter(|n| n.ends_with(".log") || n.ends_with(".tmp") || n.ends_with(".temp"))
        .collect();

    assert!(
        log_or_tmp.is_empty(),
        "found {} log/tmp file(s) at project root: {:?}; \
         Phase 7 cleanup should have removed them",
        log_or_tmp.len(),
        log_or_tmp
    );
}

#[test]
fn no_score_json_in_subdirectory() {
    let root = project_root();
    for entry in FORBIDDEN_TOP_LEVEL_FILES {
        let p = root.join(entry);
        assert!(
            !p.exists(),
            "{} exists in project subdir; round metadata must not enter GitHub",
            p.display()
        );
    }
}

#[test]
fn required_top_level_entries_preserved() {
    let root = project_root();
    let names: Vec<String> = list_children(&root)
        .iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(String::from))
        .collect();

    for required in REQUIRED_TOP_LEVEL_ENTRIES {
        assert!(
            names.iter().any(|n| n == required),
            "required entry '{}' missing at project root; \
             cleanup must preserve it (was: {:?})",
            required,
            names
        );
    }
}

#[test]
fn no_python_cache_or_compiled_files_anywhere() {
    let root = project_root();
    let files = walk_files(&root);

    let mut offenders: Vec<String> = Vec::new();
    for path in &files {
        let s = path.to_string_lossy();
        if s.contains("/__pycache__/")
            || s.contains("/.cache/")
            || s.contains("/.pytest_cache/")
            || s.contains("/.mypy_cache/")
            || s.contains("/.ruff_cache/")
            || s.ends_with(".pyc")
            || s.ends_with(".pyo")
        {
            offenders.push(s.to_string());
        }
    }

    assert!(
        offenders.is_empty(),
        "found {} Python cache/compiled file(s): {:?}",
        offenders.len(),
        offenders
    );
}

#[test]
fn project_size_under_5_mb_excluding_target() {
    let root = project_root();
    let files = walk_files(&root);

    let total_bytes: u64 = files
        .iter()
        .filter_map(|p| fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();

    const MAX_BYTES: u64 = 5 * 1024 * 1024; // 5 MB
    assert!(
        total_bytes < MAX_BYTES,
        "project size {} bytes exceeds {} byte cap (target/ excluded). \
         Largest contributors:",
        total_bytes, MAX_BYTES
    );
}

#[test]
fn cargo_toml_still_deserializes_and_name_matches_subdir() {
    let root = project_root();
    let toml_path = root.join("Cargo.toml");
    assert!(toml_path.is_file(), "Cargo.toml missing");

    let content = fs::read_to_string(&toml_path).expect("read Cargo.toml");
    assert!(
        content.contains("name = \"antibi-rule-dsl-distiller\""),
        "Cargo.toml package name does not match subdirectory name 'antibi-rule-dsl-distiller'; \
         this would break `cargo` commands in the published repo"
    );
}

#[test]
fn readme_contains_follow_us_block() {
    let root = project_root();
    let readme = root.join("README.md");
    assert!(readme.is_file(), "README.md missing");

    let content = fs::read_to_string(&readme).expect("read README.md");
    assert!(
        content.contains("## 关注我们"),
        "README.md missing '## 关注我们' follow-us block; \
         Phase 1 task required this template to be appended"
    );
    assert!(
        content.contains("qrcode.jpg"),
        "README.md missing 'qrcode.jpg' reference"
    );
}

#[test]
fn qrcode_jpg_present_at_project_root() {
    let root = project_root();
    let qr = root.join("qrcode.jpg");
    assert!(qr.is_file(), "qrcode.jpg missing from project root");
}