//! ZIP 包验证（T25 第二段）。
//!
//! ## 设计目标
//!
//! 飞检 / 内审人员拿到 `antibi-rule-<date>.zip` 后，需要做两类独立核验：
//!
//! 1. **字节级核验**：重算 ZIP 内所有条目（除 `bundle.sha256` 外）的
//!    SHA-256，与 `bundle.sha256` 字段比对。**任意**条目内容被修改、
//!    被删、被加（即使再压一遍），都会落到 `Sha256Mismatch`；
//! 2. **条目级核验**：从 `manifest.json` 读出每条 `ManifestEntry`，对
//!    其 `dsl_path` 重新计算 SM3，与 entry 的 `dsl_sm3` 比对；
//!    **不一致**返回 `ManifestSm3Mismatch` 并指出 rule_id；
//! 3. **存在性核验**：manifest 引用的 DSL 必须在 ZIP 内 `dsl/<basename>`
//!    处存在；缺失返回 `FileMissing` 并附缺失的 entry。
//!
//! ## 错误码 vs 退出码
//!
//! 本模块只产出结构化 `VerifyResult`，不直接退出；CLI 层把它映射到
//! 退出码 2（校验失败）。三类失败**互斥**：第一个触发的失败类型优先
//! 返回（按 `Sha256Mismatch` → `FileMissing` → `ManifestSm3Mismatch` 的
//! 顺序短路求值）。
//!
//! ## 与 ban list
//!
//! 本模块**不**做：LLM 复核、向量比对、申诉话术生成；仅做「按 ZIP 字节
//! 流 + SM3 双指纹重算」机械式核验。

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest as Sha2Digest, Sha256};
use sm3::{Digest as Sm3Digest, Sm3};
use thiserror::Error;

use crate::audit::manifest::Manifest;
use crate::audit::zip_bundle::{
    collect_zip_entries, hash_to_hex, BUNDLE_SHA256_NAME, DIFF_PREFIX, DSL_PREFIX, MANIFEST_NAME,
    SIGN_OFF_PREFIX,
};

/// verify 错误。
#[derive(Debug, Error)]
pub enum VerifyError {
    #[error("无法打开 ZIP: {path}: {source}")]
    OpenZip {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("ZIP 读取失败: {context}: {source}")]
    ZipRead {
        context: String,
        #[source]
        source: zip::result::ZipError,
    },
    #[error("ZIP 缺少必需条目: {name}")]
    MissingEntry { name: String },
    #[error("bundle.sha256 不是合法 UTF-8: {path}")]
    BundleSha256NotUtf8 { path: std::path::PathBuf },
    #[error("bundle.sha256 长度非法（期望 64 hex chars，实际 {actual}）")]
    BundleSha256BadLength { actual: usize },
    #[error("manifest.json 不是合法 UTF-8 JSON: {context}")]
    ManifestParse { context: String },
    #[error("I/O 错误: {path}: {source}")]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("ZIP 处理失败: {0}")]
    Bundle(String),
}

impl From<crate::audit::zip_bundle::ZipBundleError> for VerifyError {
    fn from(e: crate::audit::zip_bundle::ZipBundleError) -> Self {
        VerifyError::Bundle(format!("{e}"))
    }
}

pub type VerifyResult<T> = Result<T, VerifyError>;

/// verify 失败分类。
///
/// 排序优先级（短路顺序）：
///
/// 1. [`Sha256Mismatch`](VerifyOutcome::Sha256Mismatch) —— 整包不完整；
/// 2. [`FileMissing`](VerifyOutcome::FileMissing) —— manifest 引用的 DSL
///    在 ZIP 内缺失；
/// 3. [`ManifestSm3Mismatch`](VerifyOutcome::ManifestSm3Mismatch) —— 字节
///    完好但单条 DSL SM3 与 manifest 不一致（典型场景：DSL 被单独替换）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum VerifyOutcome {
    /// 所有核验通过
    Ok {
        /// ZIP 字节级 SHA-256（hex）
        bundle_sha256: String,
        /// manifest 内条目数（用于人眼交叉确认）
        entry_count: usize,
        /// ZIP 内 `dsl/` 前缀文件数
        dsl_files_in_zip: usize,
    },
    /// ZIP 顶层 `bundle.sha256` 与实际条目 SHA-256 不一致
    Sha256Mismatch {
        /// bundle.sha256 中声明的 SHA-256（hex）
        declared_sha256: String,
        /// 实际重算的 SHA-256（hex）
        actual_sha256: String,
        /// 实际参与计算的条目数（不含 bundle.sha256 自身）
        entry_count: usize,
        /// ZIP 内**所有**条目名（按字典序），便于人工比对被篡改项
        entry_names: Vec<String>,
    },
    /// manifest 引用的 DSL 不在 ZIP 内
    FileMissing {
        /// 缺失的 rule_id
        rule_id: String,
        /// 期望的 ZIP 内路径
        expected_zip_path: String,
        /// manifest 中实际声明的 dsl_path
        declared_dsl_path: String,
    },
    /// manifest 声明的 dsl_sm3 与 ZIP 内 dsl 字节级 SM3 不一致
    ManifestSm3Mismatch {
        /// 受影响的 rule_id
        rule_id: String,
        /// ZIP 内实际重算的 SM3（hex）
        actual_sm3: String,
        /// manifest 声明的 SM3（hex）
        declared_sm3: String,
        /// manifest 声明的 dsl_path（PathBuf 转字符串）
        declared_dsl_path: String,
    },
}

impl VerifyOutcome {
    /// 是否完全通过。
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }

    /// 中文一行说明（CLI 输出用）。
    pub fn label_zh(&self) -> String {
        match self {
            Self::Ok { bundle_sha256, .. } => {
                format!("校验通过：字节级 SHA-256 = {bundle_sha256}")
            }
            Self::Sha256Mismatch {
                declared_sha256,
                actual_sha256,
                ..
            } => format!(
                "字节级 SM3 不匹配：bundle.sha256 声明 {declared_sha256}，实际 {actual_sha256}"
            ),
            Self::FileMissing {
                rule_id,
                expected_zip_path,
                ..
            } => format!("条目缺失：{rule_id} 期望 ZIP 内 {expected_zip_path}"),
            Self::ManifestSm3Mismatch {
                rule_id,
                actual_sm3,
                declared_sm3,
                ..
            } => format!(
                "manifest SM3 不一致：{rule_id} 声明 {declared_sm3}，实际 {actual_sm3}"
            ),
        }
    }
}

/// 验证 `zip_path` 是否完整、未被篡改、manifest 与 DSL SM3 一致。
///
/// **处理流程**：
/// 1. 打开 ZIP，枚举所有条目；
/// 2. 校验 `manifest.json` 与 `bundle.sha256` 存在；
/// 3. 解析 manifest（反序列化为 `Manifest`）；
/// 4. 重算所有非 `bundle.sha256` 条目的 SHA-256 → 与 `bundle.sha256` 比对
///    （不一致 → `Sha256Mismatch` 短路返回）；
/// 5. 遍历 manifest.entries，每条查找 ZIP 内 `dsl/<basename(dsl_path)>`
///    → 不存在 → `FileMissing` 短路返回；
/// 6. 计算 ZIP 内该条 DSL 的 SM3 → 与 entry.dsl_sm3 比对 → 不一致 →
///    `ManifestSm3Mismatch` 短路返回；
/// 7. 通过 → 返回 `Ok` 含统计字段。
///
/// **确定性**：所有读取按 ZIP 内 name 顺序遍历；SM3 / SHA-256 由算法决定；
/// 不引入随机源。
pub fn verify_zip(zip_path: &Path) -> VerifyResult<VerifyOutcome> {
    let f = std::fs::File::open(zip_path).map_err(|source| VerifyError::OpenZip {
        path: zip_path.to_path_buf(),
        source,
    })?;
    let mut archive = zip::ZipArchive::new(f).map_err(|source| VerifyError::ZipRead {
        context: format!("open {}", zip_path.display()),
        source,
    })?;

    let entries = collect_zip_entries(&mut archive)?;

    // 1. 必须有 manifest.json 与 bundle.sha256
    let mut bundle_sha256_entry: Option<Vec<u8>> = None;
    let mut manifest_entry: Option<Vec<u8>> = None;
    let mut has_diff_prefix = false;
    let mut has_sign_off_prefix = false;
    let mut dsl_file_count = 0usize;
    for (name, bytes) in &entries {
        if name == MANIFEST_NAME {
            manifest_entry = Some(bytes.clone());
        } else if name == BUNDLE_SHA256_NAME {
            bundle_sha256_entry = Some(bytes.clone());
        } else if name.starts_with(DSL_PREFIX) {
            dsl_file_count += 1;
        } else if name.starts_with(DIFF_PREFIX) {
            has_diff_prefix = true;
        } else if name.starts_with(SIGN_OFF_PREFIX) {
            has_sign_off_prefix = true;
        }
    }
    let manifest_bytes = manifest_entry
        .ok_or_else(|| VerifyError::MissingEntry { name: MANIFEST_NAME.to_owned() })?;
    let bundle_bytes = bundle_sha256_entry
        .ok_or_else(|| VerifyError::MissingEntry { name: BUNDLE_SHA256_NAME.to_owned() })?;

    // 2. 解析 manifest
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| VerifyError::ManifestParse { context: format!("{e}") })?;

    // 3. 解析 bundle.sha256
    let declared_hex = std::str::from_utf8(&bundle_bytes)
        .map_err(|_| VerifyError::BundleSha256NotUtf8 { path: zip_path.to_path_buf() })?
        .trim();
    if declared_hex.len() != 64 {
        return Err(VerifyError::BundleSha256BadLength {
            actual: declared_hex.len(),
        });
    }

    // 4. 重算 SHA-256（除 bundle.sha256 外），与 bundle.sha256 比对
    let mut sorted: Vec<(&str, &[u8])> = entries
        .iter()
        .filter(|(name, _)| name != BUNDLE_SHA256_NAME)
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut hasher = Sha256::new();
    for (name, content) in &sorted {
        hasher.update(name.as_bytes());
        hasher.update([0u8]);
        hasher.update(content);
    }
    let actual_hash = hasher.finalize();
    let mut actual_hash_arr = [0u8; 32];
    actual_hash_arr.copy_from_slice(&actual_hash);
    let actual_hex = hash_to_hex(&actual_hash_arr);
    if actual_hex != declared_hex {
        let entry_names: Vec<String> = sorted.iter().map(|(n, _)| n.to_string()).collect();
        return Ok(VerifyOutcome::Sha256Mismatch {
            declared_sha256: declared_hex.to_owned(),
            actual_sha256: actual_hex,
            entry_count: sorted.len(),
            entry_names,
        });
    }

    // 5. 遍历 manifest entries，做存在性 + SM3 比对
    let mut zip_names: BTreeSet<&str> = BTreeSet::new();
    for (name, _) in &entries {
        zip_names.insert(name.as_str());
    }

    for entry in &manifest.entries {
        // 期望的 ZIP 内路径：dsl/<basename(declared_dsl_path)>
        let basename = entry
            .dsl_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(entry.dsl_path.to_str().unwrap_or("unknown.dsl"))
            .to_owned();
        let expected_zip_path = format!("{DSL_PREFIX}{basename}");
        if !zip_names.contains(expected_zip_path.as_str()) {
            return Ok(VerifyOutcome::FileMissing {
                rule_id: entry.rule_id.clone(),
                expected_zip_path,
                declared_dsl_path: entry.dsl_path.display().to_string(),
            });
        }
        // 取出 ZIP 内该 DSL 字节，重算 SM3
        let (_, bytes) = entries
            .iter()
            .find(|(n, _)| n == &expected_zip_path)
            .expect("BTreeSet 已确认存在");
        let actual_sm3 = compute_sm3_hex(bytes);
        if actual_sm3 != entry.dsl_sm3 {
            return Ok(VerifyOutcome::ManifestSm3Mismatch {
                rule_id: entry.rule_id.clone(),
                actual_sm3,
                declared_sm3: entry.dsl_sm3.clone(),
                declared_dsl_path: entry.dsl_path.display().to_string(),
            });
        }
    }

    // 6. 通过
    let _ = (has_diff_prefix, has_sign_off_prefix); // 当前契约不强校验这两类前缀；保留 future hook
    Ok(VerifyOutcome::Ok {
        bundle_sha256: declared_hex.to_owned(),
        entry_count: manifest.entries.len(),
        dsl_files_in_zip: dsl_file_count,
    })
}

/// 计算字节流的 SM3 并输出 64 hex 字符。
///
/// 与 [`crate::audit::sm3_manifest::file_sm3`] 同算法（GM/T 0004-2012），
/// 本 helper 直接对内存字节流计算，避免 verify 阶段再走文件读路径。
pub fn compute_sm3_hex(bytes: &[u8]) -> String {
    let digest = <Sm3 as Sm3Digest>::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::manifest::{build_entry, write_manifest};
    use crate::audit::sm3_manifest::{file_sha256, file_sm3};
    use crate::audit::zip_bundle::pack_bundle;
    use crate::ingest::{SourceAnchor, SourceKind};
    use std::path::PathBuf;
    use std::io::Read;

    fn write(p: &Path, c: &[u8]) {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(p, c).unwrap();
    }

    /// 构造 manifest + 1 条 DSL 的最小合法 bundle，返回 ZIP 路径与
    /// （dsl 文件路径，manifest entry）。
    fn build_minimal_bundle(
        tmp: &tempfile::TempDir,
        rule_id: &str,
        dsl_content: &[u8],
        anchor_line: u32,
    ) -> (PathBuf, PathBuf) {
        let dsl_path = tmp.path().join(format!("{rule_id}.dsl"));
        write(&dsl_path, dsl_content);
        let sm3 = file_sm3(&dsl_path).unwrap();
        let sha = file_sha256(&dsl_path).unwrap();
        let entry = build_entry(
            rule_id,
            vec![SourceAnchor {
                source_kind: SourceKind::Sql,
                file_path: PathBuf::from(format!("{rule_id}.sql")),
                line: anchor_line,
                col: 1,
                sheet: None,
                raw_text: format!("-- {rule_id}"),
            }],
            PathBuf::from(format!("dsl/{rule_id}.dsl")),
            sm3,
            sha,
            0,
            Some("info_sec_zhang".to_owned()),
            "0.1.0",
        )
        .unwrap();
        let manifest_path = tmp.path().join("manifest.json");
        write_manifest(vec![entry], &manifest_path).unwrap();
        let dsl_dir = tmp.path().join("dsl_in");
        std::fs::create_dir_all(&dsl_dir).unwrap();
        std::fs::copy(&dsl_path, dsl_dir.join(format!("{rule_id}.dsl"))).unwrap();
        let diff_dir = tmp.path().join("diff_in");
        std::fs::create_dir_all(&diff_dir).unwrap();
        write(&diff_dir.join(format!("{rule_id}.diff")), b"--- a\n+++ b\n");
        let signoff = tmp.path().join("draft.md");
        write(&signoff, b"# sign-off draft placeholder");
        let out_zip = tmp.path().join("bundle.zip");
        pack_bundle(&manifest_path, &dsl_dir, &diff_dir, &signoff, &out_zip).unwrap();
        (out_zip, dsl_path)
    }

    #[test]
    fn compute_sm3_hex_matches_known_vector() {
        // SM3("abc") = "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
        assert_eq!(
            compute_sm3_hex(b"abc"),
            "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
        );
    }

    #[test]
    fn verify_zip_passes_on_clean_bundle() {
        let tmp = tempfile::tempdir().unwrap();
        let (zip_path, _dsl) = build_minimal_bundle(
            &tmp,
            "rule-carbapenem",
            b"rule \"crb\" { when drug_class in CARBAPENEM then recommend }",
            7,
        );
        let outcome = verify_zip(&zip_path).unwrap();
        assert!(outcome.is_ok(), "预期 Ok，实际 {outcome:?}");
        match outcome {
            VerifyOutcome::Ok {
                bundle_sha256,
                entry_count,
                dsl_files_in_zip,
            } => {
                assert_eq!(bundle_sha256.len(), 64);
                assert_eq!(entry_count, 1);
                assert_eq!(dsl_files_in_zip, 1);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn verify_zip_detects_sha256_mismatch_after_tampering() {
        let tmp = tempfile::tempdir().unwrap();
        let (zip_path, _) = build_minimal_bundle(
            &tmp,
            "rule-carbapenem",
            b"rule \"crb\" { when drug_class in CARBAPENEM then recommend }",
            7,
        );
        // 把 ZIP 内 dsl 字节流拿出来改 1 字节再塞回去
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let dsl_target = "dsl/rule-carbapenem.dsl";
        let mut dsl_bytes = Vec::new();
        archive
            .by_name(dsl_target)
            .unwrap()
            .read_to_end(&mut dsl_bytes)
            .unwrap();
        let mut manifest_buf = Vec::new();
        archive
            .by_name("manifest.json")
            .unwrap()
            .read_to_end(&mut manifest_buf)
            .unwrap();
        let mut diff_buf = Vec::new();
        archive
            .by_name("diff/rule-carbapenem.diff")
            .unwrap()
            .read_to_end(&mut diff_buf)
            .unwrap();
        drop(archive);

        dsl_bytes.push(b' '); // 篡改

        // 重新打包（绕过 pack_bundle，直接生成一个新 ZIP + 伪造的 sha256）
        let new_zip = tmp.path().join("tampered.zip");
        {
            let f = std::fs::File::create(&new_zip).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, content) in vec![
                ("manifest.json".to_owned(), manifest_buf),
                ("dsl/rule-carbapenem.dsl".to_owned(), dsl_bytes),
                ("diff/rule-carbapenem.diff".to_owned(), diff_buf),
                ("sign_off/draft.md".to_owned(), b"# draft placeholder".to_vec()),
            ] {
                zw.start_file(&name, opts).unwrap();
                std::io::Write::write_all(&mut zw, &content).unwrap();
            }
            // 用全 0 的 sha256 触发 Sha256Mismatch
            zw.start_file("bundle.sha256", opts).unwrap();
            std::io::Write::write_all(&mut zw, b"0000000000000000000000000000000000000000000000000000000000000000\n")
                .unwrap();
            zw.finish().unwrap();
        }

        let outcome = verify_zip(&new_zip).unwrap();
        match outcome {
            VerifyOutcome::Sha256Mismatch { .. } => {}
            other => panic!("预期 Sha256Mismatch，实际 {other:?}"),
        }
    }

    #[test]
    fn verify_zip_detects_manifest_sm3_mismatch_when_only_zip_dsl_changes() {
        // 在原 ZIP 基础上：**只**改 ZIP 内 dsl 字节 + 重算 bundle.sha256 → manifest 不动 →
        // bundle.sha256 一致但 manifest 引用的 SM3 不匹配 → ManifestSm3Mismatch
        let tmp = tempfile::tempdir().unwrap();
        let (zip_path, _) = build_minimal_bundle(
            &tmp,
            "rule-glycylcycline",
            b"rule \"gly\" { when drug_class in GLYCYLCYCLINE then recommend }",
            3,
        );
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let mut manifest_buf = Vec::new();
        archive
            .by_name("manifest.json")
            .unwrap()
            .read_to_end(&mut manifest_buf)
            .unwrap();
        let mut diff_buf = Vec::new();
        archive
            .by_name("diff/rule-glycylcycline.diff")
            .unwrap()
            .read_to_end(&mut diff_buf)
            .unwrap();
        let mut so_buf = Vec::new();
        archive
            .by_name("sign_off/draft.md")
            .unwrap()
            .read_to_end(&mut so_buf)
            .unwrap();
        drop(archive);

        // 篡改 dsl 字节（追加 1 字节）
        let new_dsl = {
            let mut v = b"rule \"gly\" { when drug_class in GLYCYLCYCLINE then recommend }".to_vec();
            v.push(b' ');
            v
        };

        // 重算 bundle.sha256（按字典序：diff/ + dsl/ + manifest.json + sign_off/）
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            ("manifest.json".to_owned(), manifest_buf),
            ("diff/rule-glycylcycline.diff".to_owned(), diff_buf),
            ("dsl/rule-glycylcycline.dsl".to_owned(), new_dsl.clone()),
            ("sign_off/draft.md".to_owned(), so_buf),
        ];
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let hash = crate::audit::zip_bundle::compute_bundle_hash(&entries);
        let hash_hex = hash_to_hex(&hash);

        let new_zip = tmp.path().join("sm3mismatch.zip");
        let f = std::fs::File::create(&new_zip).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in &entries {
            zw.start_file(name, opts).unwrap();
            std::io::Write::write_all(&mut zw, content).unwrap();
        }
        zw.start_file("bundle.sha256", opts).unwrap();
        std::io::Write::write_all(&mut zw, format!("{hash_hex}\n").as_bytes()).unwrap();
        zw.finish().unwrap();

        let outcome = verify_zip(&new_zip).unwrap();
        match outcome {
            VerifyOutcome::ManifestSm3Mismatch {
                rule_id,
                actual_sm3,
                declared_sm3,
                ..
            } => {
                assert_eq!(rule_id, "rule-glycylcycline");
                assert_ne!(actual_sm3, declared_sm3);
                assert_eq!(actual_sm3, compute_sm3_hex(&new_dsl));
            }
            other => panic!("预期 ManifestSm3Mismatch，实际 {other:?}"),
        }
    }

    #[test]
    fn verify_zip_detects_file_missing_when_dsl_not_in_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let (zip_path, _) = build_minimal_bundle(
            &tmp,
            "rule-oxazolidinone",
            b"rule \"oxa\" { when drug_class in OXAZOLIDINONE then recommend }",
            11,
        );
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
        let mut manifest_buf = Vec::new();
        archive
            .by_name("manifest.json")
            .unwrap()
            .read_to_end(&mut manifest_buf)
            .unwrap();
        let mut diff_buf = Vec::new();
        archive
            .by_name("diff/rule-oxazolidinone.diff")
            .unwrap()
            .read_to_end(&mut diff_buf)
            .unwrap();
        let mut so_buf = Vec::new();
        archive
            .by_name("sign_off/draft.md")
            .unwrap()
            .read_to_end(&mut so_buf)
            .unwrap();
        drop(archive);

        // 不带 dsl 条目打包
        let entries: Vec<(String, Vec<u8>)> = vec![
            ("manifest.json".to_owned(), manifest_buf),
            ("diff/rule-oxazolidinone.diff".to_owned(), diff_buf),
            ("sign_off/draft.md".to_owned(), so_buf),
        ];
        let hash = crate::audit::zip_bundle::compute_bundle_hash(&entries);
        let hash_hex = hash_to_hex(&hash);

        let new_zip = tmp.path().join("missing.zip");
        let f = std::fs::File::create(&new_zip).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, content) in &entries {
            zw.start_file(name, opts).unwrap();
            std::io::Write::write_all(&mut zw, content).unwrap();
        }
        zw.start_file("bundle.sha256", opts).unwrap();
        std::io::Write::write_all(&mut zw, format!("{hash_hex}\n").as_bytes()).unwrap();
        zw.finish().unwrap();

        let outcome = verify_zip(&new_zip).unwrap();
        match outcome {
            VerifyOutcome::FileMissing { rule_id, .. } => {
                assert_eq!(rule_id, "rule-oxazolidinone");
            }
            other => panic!("预期 FileMissing，实际 {other:?}"),
        }
    }

    #[test]
    fn verify_zip_reports_missing_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let zip_path = tmp.path().join("no_manifest.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file("bundle.sha256", opts).unwrap();
            std::io::Write::write_all(&mut zw, b"0".repeat(64).as_ref()).unwrap();
            zw.finish().unwrap();
        }
        let r = verify_zip(&zip_path);
        assert!(matches!(r, Err(VerifyError::MissingEntry { .. })));
    }

    #[test]
    fn verify_zip_label_zh_is_meaningful() {
        let outcome = VerifyOutcome::Ok {
            bundle_sha256: "a".repeat(64),
            entry_count: 1,
            dsl_files_in_zip: 1,
        };
        assert!(outcome.label_zh().contains("校验通过"));
        let outcome = VerifyOutcome::Sha256Mismatch {
            declared_sha256: "d".repeat(64),
            actual_sha256: "a".repeat(64),
            entry_count: 3,
            entry_names: vec!["dsl/a.dsl".to_owned()],
        };
        assert!(outcome.label_zh().contains("字节级 SM3 不匹配"));
        assert!(outcome.label_zh().contains("bundle.sha256"));
    }
}