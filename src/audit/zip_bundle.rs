//! 飞检 ZIP 包打包（T25 第一段）。
//!
//! ## 设计目标
//!
//! 院内飞检 / 内审材料常需一份**可携带、自描述、可重算指纹**的 ZIP 包，
//! 本模块把 `manifest.json` + `dsl/` + `diff/` + `sign_off/` 打包为
//! `antibi-rule-<date>.zip`，并在 ZIP 顶层附带 `bundle.sha256`：
//!
//! * `bundle.sha256` —— 64 hex chars，记录「除自身外**所有** ZIP 条目
//!   （按字典序排列的 name + content）拼接后的 SHA-256；
//! * `manifest.json` —— 由 [`crate::audit::manifest`] 写入；每条
//!   `ManifestEntry` 已含 `dsl_sm3` / `dsl_sha256`，可独立验证单条 DSL
//!   是否被篡改；
//! * `dsl/<basename>` —— DSL 译文原文；
//! * `diff/<basename>.diff` —— 与原代码的 deterministic diff；
//! * `sign_off/draft.md` —— 双签核草稿（PDF 不进 ZIP，因体积 + 字体依赖）。
//!
//! ## ZIP 内命名约定
//!
//! * `manifest.json` 在根目录（路径用 POSIX 形式，不出现 `\`）；
//! * 其它内容按子目录分组（`dsl/` / `diff/` / `sign_off/`）；
//! * `bundle.sha256` 顶层，**不**参与自身 SHA-256 计算（递归定义避免
//!   chicken-and-egg）。
//!
//! ## 确定性
//!
//! * 文件以 **存储模式**（无 deflate）写入，便于 Python / unzip 直接读取
//!   与人工 spot-check；
//! * `bundle.sha256` 的输入是「按 name 字典序排列的所有条目 name + 字节
//!   内容」拼接后的 SHA-256，**任何**条目内容或顺序变化都会触发不匹配；
//! * 不依赖 zip crate 之外的随机源（无时间戳字段参与 SHA-256）。
//!
//! ## 与 ban list
//!
//! 本模块**不**做：CSV→静态 HTML、日志→LLM 分类、投诉分类、向量证据
//! 清单。仅做「按子目录打包 + SHA-256 自描述」。

use std::fs;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest as Sha2Digest, Sha256};
use thiserror::Error;

/// ZIP 包内 `bundle.sha256` 的固定文件名。verify 阶段按此名读取。
pub const BUNDLE_SHA256_NAME: &str = "bundle.sha256";

/// ZIP 包内 manifest 文件名。
pub const MANIFEST_NAME: &str = "manifest.json";

/// ZIP 内 DSL 子目录前缀。
pub const DSL_PREFIX: &str = "dsl/";

/// ZIP 内 diff 子目录前缀。
pub const DIFF_PREFIX: &str = "diff/";

/// ZIP 内 sign_off 子目录前缀。
pub const SIGN_OFF_PREFIX: &str = "sign_off/";

/// ZIP 打包错误。
#[derive(Debug, Error)]
pub enum ZipBundleError {
    #[error("无法创建 ZIP 父目录: {path}: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法打开 ZIP 输出文件: {path}: {source}")]
    OpenZip {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("ZIP 写入失败: {context}: {source}")]
    ZipWrite {
        context: String,
        #[source]
        source: zip::result::ZipError,
    },
    #[error("读取源文件失败: {path}: {source}")]
    ReadSource {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("manifest.json 不是有效 UTF-8: {path}")]
    ManifestNotUtf8 { path: PathBuf },
    #[error("列目录失败: {path}: {source}")]
    ListDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("源路径不是目录: {path}")]
    NotADirectory { path: PathBuf },
    #[error("输入路径不存在: {path}")]
    MissingPath { path: PathBuf },
    #[error("sign-off 文件不存在: {path}")]
    MissingSignOff { path: PathBuf },
    #[error("manifest.json 不存在: {path}")]
    MissingManifest { path: PathBuf },
}

pub type ZipBundleResult<T> = Result<T, ZipBundleError>;

/// 把 `manifest.json` + `dsl_dir` + `diff_dir` + `signoff_path` 打包成
/// `out_zip`；返回 `[u8; 32]` 即 ZIP 字节流内容**之外**所有条目
/// （按字典序）的 SHA-256。
///
/// **处理流程**：
/// 1. 校验所有输入路径存在（manifest.json / signoff_md 必须存在；dsl / diff
///    若不存在则报错，避免静默空目录）；
/// 2. 收集所有需要写入 ZIP 的条目（manifest.json 1 份 + dsl_dir 内所有
///    常规文件 + diff_dir 内所有 `.diff` 文件 + signoff_md 1 份）；
/// 3. 计算所有条目的 SHA-256（按 name 字典序）；
/// 4. 把所有条目写入 ZIP（manifest + dsl + diff + sign_off + bundle.sha256
///    排在最后）；
/// 5. 返回 `[u8; 32]` 给调用方做日志 / 二次比对。
///
/// **确定性**：
/// * 条目按 name 字典序排序后参与 SHA-256；
/// * ZIP 内条目顺序固定（manifest → dsl → diff → sign_off → bundle.sha256
///   在末尾），但**SHA-256 不依赖** ZIP 内顺序，仅依赖 name 字典序；
/// * 字节级确定性输出：相同输入两次跑产出的 ZIP **字节级一致**（不依赖
///   系统时间，因为 zip crate 在 `set_last_modified_time` 未设置时不写
///   DOS 时间；本函数故意不调用）。
pub fn pack_bundle(
    manifest_path: &Path,
    dsl_dir: &Path,
    diff_dir: &Path,
    signoff_md: &Path,
    out_zip: &Path,
) -> ZipBundleResult<[u8; 32]> {
    // 1. 校验输入路径
    if !manifest_path.exists() {
        return Err(ZipBundleError::MissingManifest {
            path: manifest_path.to_path_buf(),
        });
    }
    if !dsl_dir.exists() {
        return Err(ZipBundleError::MissingPath {
            path: dsl_dir.to_path_buf(),
        });
    }
    if !diff_dir.exists() {
        return Err(ZipBundleError::MissingPath {
            path: diff_dir.to_path_buf(),
        });
    }
    if !signoff_md.exists() {
        return Err(ZipBundleError::MissingSignOff {
            path: signoff_md.to_path_buf(),
        });
    }

    // 2. 收集条目（name, bytes）
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    entries.push((MANIFEST_NAME.to_owned(), read_file(manifest_path)?));
    collect_dir_files(dsl_dir, DSL_PREFIX, &mut entries)?;
    collect_dir_files(diff_dir, DIFF_PREFIX, &mut entries)?;
    entries.push((
        format!("{SIGN_OFF_PREFIX}{}", signoff_md_basename(signoff_md)),
        read_file(signoff_md)?,
    ));

    // 3. 计算 SHA-256（按 name 字典序，排除 bundle.sha256 自身）
    let bundle_hash = compute_bundle_hash(&entries);

    // 4. 准备 ZIP 输出
    if let Some(parent) = out_zip.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent).map_err(|source| ZipBundleError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }
    let zip_file = fs::File::create(out_zip).map_err(|source| ZipBundleError::OpenZip {
        path: out_zip.to_path_buf(),
        source,
    })?;
    let mut zip_writer = zip::ZipWriter::new(zip_file);
    let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .large_file(true);

    for (name, bytes) in &entries {
        zip_writer
            .start_file(name, options)
            .map_err(|source| ZipBundleError::ZipWrite {
                context: format!("start_file {name}"),
                source,
            })?;
        zip_writer
            .write_all(bytes)
            .map_err(|source| ZipBundleError::ZipWrite {
                context: format!("write_all {name}"),
                source: zip::result::ZipError::Io(source),
            })?;
    }

    // 5. 写入 bundle.sha256（顶层；含末尾换行便于 cat 显示）
    let mut hex_buf = String::with_capacity(64 + 1);
    for byte in bundle_hash {
        hex_buf.push_str(&format!("{byte:02x}"));
    }
    hex_buf.push('\n');
    zip_writer
        .start_file(BUNDLE_SHA256_NAME, options)
        .map_err(|source| ZipBundleError::ZipWrite {
            context: format!("start_file {BUNDLE_SHA256_NAME}"),
            source,
        })?;
    zip_writer
        .write_all(hex_buf.as_bytes())
        .map_err(|source| ZipBundleError::ZipWrite {
            context: format!("write_all {BUNDLE_SHA256_NAME}"),
            source: zip::result::ZipError::Io(source),
        })?;

    zip_writer
        .finish()
        .map_err(|source| ZipBundleError::ZipWrite {
            context: "finish".to_owned(),
            source,
        })?;

    Ok(bundle_hash)
}

/// 给定 (name, bytes) 列表，按 name 字典序拼接所有 name + content 后
/// 计算 SHA-256；返回 32 字节裸哈希（与 sha2 输出同形态）。
///
/// **确定性**：
/// * 排序键为 `name` 字典序；
/// * 每条目拼入顺序为 `name_bytes || separator || content`（separator = b"\0"）；
/// * 不依赖条目在 Vec 中的原始顺序。
pub fn compute_bundle_hash(entries: &[(String, Vec<u8>)]) -> [u8; 32] {
    let mut sorted: Vec<&(String, Vec<u8>)> = entries.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    for (name, content) in sorted {
        hasher.update(name.as_bytes());
        hasher.update([0u8]); // name-content 分隔符
        hasher.update(content);
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// 把 32 字节裸哈希序列化为 64 个小写 hex 字符。
pub fn hash_to_hex(hash: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for b in hash {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// 收集 `dir` 内所有**常规文件**（非隐藏、非目录）到 `entries`，ZIP 内
/// 名称前缀为 `prefix/<basename>`。空目录合法（不写入条目）。
fn collect_dir_files(
    dir: &Path,
    prefix: &str,
    entries: &mut Vec<(String, Vec<u8>)>,
) -> ZipBundleResult<()> {
    if !dir.is_dir() {
        return Err(ZipBundleError::NotADirectory {
            path: dir.to_path_buf(),
        });
    }
    let read_dir = fs::read_dir(dir).map_err(|source| ZipBundleError::ListDir {
        path: dir.to_path_buf(),
        source,
    })?;
    let mut names: Vec<String> = Vec::new();
    let mut by_name: std::collections::BTreeMap<String, PathBuf> = std::collections::BTreeMap::new();
    for entry in read_dir {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                return Err(ZipBundleError::ListDir {
                    path: dir.to_path_buf(),
                    source: err,
                });
            }
        };
        let path = entry.path();
        let name = match entry.file_name().into_string() {
            Ok(s) => s,
            Err(_) => continue, // 非 UTF-8 文件名跳过
        };
        if name.starts_with('.') {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        names.push(name.clone());
        by_name.insert(name, path);
    }
    // 排序保证确定性
    names.sort();
    for name in names {
        let path = by_name.remove(&name).expect("路径已收集");
        let bytes = read_file(&path)?;
        entries.push((format!("{prefix}{name}"), bytes));
    }
    Ok(())
}

/// 读取 `path` 全部字节；包装 IO 错误为 `ZipBundleError::ReadSource`。
fn read_file(path: &Path) -> ZipBundleResult<Vec<u8>> {
    let mut buf = Vec::new();
    let mut f = fs::File::open(path).map_err(|source| ZipBundleError::ReadSource {
        path: path.to_path_buf(),
        source,
    })?;
    f.read_to_end(&mut buf)
        .map_err(|source| ZipBundleError::ReadSource {
            path: path.to_path_buf(),
            source,
        })?;
    Ok(buf)
}

/// 提取 `signoff_md` 的 basename（去掉父目录），用作 ZIP 内 `sign_off/`
/// 子目录下的文件名。
fn signoff_md_basename(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_owned())
        .unwrap_or_else(|| "draft.md".to_owned())
}

/// 读取 ZIP 文件到内存（helper，verify 与测试复用）。
pub(crate) fn read_zip_entries(zip_path: &Path) -> ZipBundleResult<Vec<(String, Vec<u8>)>> {
    let f = fs::File::open(zip_path).map_err(|source| ZipBundleError::OpenZip {
        path: zip_path.to_path_buf(),
        source,
    })?;
    let mut archive = zip::ZipArchive::new(f).map_err(|source| ZipBundleError::ZipWrite {
        context: format!("open {}", zip_path.display()),
        source,
    })?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|source| ZipBundleError::ZipWrite {
                context: format!("by_index {i}"),
                source,
            })?;
        let name = file.name().to_owned();
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)
            .map_err(|source| ZipBundleError::ReadSource {
                path: zip_path.to_path_buf(),
                source,
            })?;
        entries.push((name, buf));
    }
    Ok(entries)
}

/// 把 `&mut ZipArchive<R: Read + Seek>` 的所有条目读取为 Vec；
/// `verify_zip` 路径需要 Seek，而 E2E 测试可不依赖 Seek。
pub fn collect_zip_entries<R: Read + Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> ZipBundleResult<Vec<(String, Vec<u8>)>> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|source| ZipBundleError::ZipWrite {
                context: format!("by_index {i}"),
                source,
            })?;
        let name = file.name().to_owned();
        let mut buf = Vec::new();
        file.read_to_end(&mut buf)
            .map_err(|source| ZipBundleError::ReadSource {
                path: PathBuf::from(name.clone()),
                source,
            })?;
        entries.push((name, buf));
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_file(p: &Path, content: &[u8]) {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(p, content).unwrap();
    }

    #[test]
    fn hash_to_hex_is_64_chars_lowercase() {
        let h = [0u8; 32];
        let s = hash_to_hex(&h);
        assert_eq!(s.len(), 64);
        assert_eq!(s, "0".repeat(64));
    }

    #[test]
    fn compute_bundle_hash_is_order_independent() {
        let e1 = ("a.txt".to_owned(), b"alpha".to_vec());
        let e2 = ("b.txt".to_owned(), b"beta".to_vec());
        let h_forward = compute_bundle_hash(&[e1.clone(), e2.clone()]);
        let h_reversed = compute_bundle_hash(&[e2, e1]);
        assert_eq!(h_forward, h_reversed);
    }

    #[test]
    fn compute_bundle_hash_differs_when_content_changes() {
        let h1 = compute_bundle_hash(&[("a.txt".to_owned(), b"alpha".to_vec())]);
        let h2 = compute_bundle_hash(&[("a.txt".to_owned(), b"beta".to_vec())]);
        assert_ne!(h1, h2);
    }

    #[test]
    fn pack_bundle_creates_zip_with_expected_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = tmp.path().join("manifest.json");
        let dsl_dir = tmp.path().join("dsl");
        let diff_dir = tmp.path().join("diff");
        let signoff = tmp.path().join("draft.md");
        let out_zip = tmp.path().join("bundle.zip");
        write_file(&manifest, b"{\"entries\":[]}");
        write_file(&dsl_dir.join("rule_carbapenem.dsl"), b"rule \"crb\" {}");
        write_file(&diff_dir.join("rule_carbapenem.diff"), b"--- a\n+++ b\n");
        write_file(&signoff, b"# sign-off placeholder");

        let hash = pack_bundle(&manifest, &dsl_dir, &diff_dir, &signoff, &out_zip).unwrap();
        assert_eq!(hash.len(), 32);
        assert!(out_zip.exists());

        let entries = read_zip_entries(&out_zip).unwrap();
        let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains(&"manifest.json"));
        assert!(names.contains(&"dsl/rule_carbapenem.dsl"));
        assert!(names.contains(&"diff/rule_carbapenem.diff"));
        assert!(names.contains(&"sign_off/draft.md"));
        assert!(names.contains(&"bundle.sha256"));

        // bundle.sha256 内容是 64 hex + 换行
        let sha_entry = entries.iter().find(|(n, _)| n == "bundle.sha256").unwrap();
        let sha_str = String::from_utf8(sha_entry.1.clone()).unwrap();
        let trimmed = sha_str.trim();
        assert_eq!(trimmed.len(), 64);
        assert!(trimmed.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn pack_bundle_is_deterministic_across_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = tmp.path().join("manifest.json");
        let dsl_dir = tmp.path().join("dsl");
        let diff_dir = tmp.path().join("diff");
        let signoff = tmp.path().join("draft.md");
        write_file(&manifest, b"{\"entries\":[]}");
        write_file(&dsl_dir.join("rule_a.dsl"), b"a");
        write_file(&dsl_dir.join("rule_b.dsl"), b"b");
        write_file(&diff_dir.join("rule_a.diff"), b"diff-a");
        write_file(&signoff, b"# draft");

        let z1 = tmp.path().join("z1.zip");
        let z2 = tmp.path().join("z2.zip");
        let h1 = pack_bundle(&manifest, &dsl_dir, &diff_dir, &signoff, &z1).unwrap();
        let h2 = pack_bundle(&manifest, &dsl_dir, &diff_dir, &signoff, &z2).unwrap();
        assert_eq!(h1, h2);

        // ZIP 字节流也应一致（zip crate Stored mode 无时间戳）
        let b1 = std::fs::read(&z1).unwrap();
        let b2 = std::fs::read(&z2).unwrap();
        assert_eq!(b1, b2);
    }

    #[test]
    fn pack_bundle_rejects_missing_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = tmp.path().join("manifest.json"); // 不创建
        let dsl_dir = tmp.path().join("dsl");
        let diff_dir = tmp.path().join("diff");
        let signoff = tmp.path().join("draft.md");
        std::fs::create_dir_all(&dsl_dir).unwrap();
        std::fs::create_dir_all(&diff_dir).unwrap();
        std::fs::write(&signoff, b"x").unwrap();
        let out_zip = tmp.path().join("bundle.zip");
        let r = pack_bundle(&manifest, &dsl_dir, &diff_dir, &signoff, &out_zip);
        assert!(matches!(r, Err(ZipBundleError::MissingManifest { .. })));
    }

    #[test]
    fn pack_bundle_rejects_missing_signoff() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = tmp.path().join("manifest.json");
        let dsl_dir = tmp.path().join("dsl");
        let diff_dir = tmp.path().join("diff");
        std::fs::create_dir_all(&dsl_dir).unwrap();
        std::fs::create_dir_all(&diff_dir).unwrap();
        std::fs::write(&manifest, b"{}").unwrap();
        let signoff = tmp.path().join("draft.md"); // 不创建
        let out_zip = tmp.path().join("bundle.zip");
        let r = pack_bundle(&manifest, &dsl_dir, &diff_dir, &signoff, &out_zip);
        assert!(matches!(r, Err(ZipBundleError::MissingSignOff { .. })));
    }

    #[test]
    fn pack_bundle_creates_parent_dir_for_output_zip() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = tmp.path().join("manifest.json");
        let dsl_dir = tmp.path().join("dsl");
        let diff_dir = tmp.path().join("diff");
        let signoff = tmp.path().join("draft.md");
        std::fs::create_dir_all(&dsl_dir).unwrap();
        std::fs::create_dir_all(&diff_dir).unwrap();
        std::fs::write(&manifest, b"{}").unwrap();
        std::fs::write(&signoff, b"x").unwrap();
        let out_zip = tmp.path().join("nested/dir/bundle.zip");
        pack_bundle(&manifest, &dsl_dir, &diff_dir, &signoff, &out_zip).unwrap();
        assert!(out_zip.exists());
    }

    #[test]
    fn bundle_hash_changes_when_any_entry_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = tmp.path().join("manifest.json");
        let dsl_dir = tmp.path().join("dsl");
        let diff_dir = tmp.path().join("diff");
        let signoff = tmp.path().join("draft.md");
        write_file(&manifest, b"{\"entries\":[]}");
        write_file(&dsl_dir.join("rule.dsl"), b"original");
        write_file(&diff_dir.join("rule.diff"), b"d1");
        write_file(&signoff, b"sign");

        let out_a = tmp.path().join("a.zip");
        let h_a = pack_bundle(&manifest, &dsl_dir, &diff_dir, &signoff, &out_a).unwrap();

        // 修改 dsl 文件
        write_file(&dsl_dir.join("rule.dsl"), b"tampered");
        let out_b = tmp.path().join("b.zip");
        let h_b = pack_bundle(&manifest, &dsl_dir, &diff_dir, &signoff, &out_b).unwrap();
        assert_ne!(h_a, h_b);
    }
}