//! 文件级 SM3 + SHA-256 双指纹计算（T22 第一段）。
//!
//! ## 设计动机
//!
//! 卫健委 / 医保办的飞检与院内审计场景中，常同时要求两类指纹：
//!
//! * **SM3**（国密 GM/T 0004-2012）：合规审计、跨院跨厂商互通；
//! * **SHA-256**：与既有开源工具链 / 浏览器哈希对齐，便于人工核对。
//!
//! 故每条 DSL 输出文件（以及后续 ZIP 包内的 manifest / diff / sign-off
//! 等元数据）都同时附带两种指纹——任何一种被篡改都能在 verify 阶段
//! 即时发现。
//!
//! ## 实现边界
//!
//! * **不分块**（无 `BufReader` 中转）：MVP 仅面向单文件 ≤ 数十 KiB 的
//!   DSL 文本 + manifest；Phase 4c 后续若引入大文件审计，再切换到分块
//!   streaming 实现。
//! * **不引入新 crate**：直接复用 `sm3` + `sha2` + `digest::Digest`（sm3
//!   已 re-export），保持依赖面最小。
//! * **错误语义**：`FileDigestError` 三类（Io / EmptyPath / NonUtf8Path），
//!   全部带 `path` 字段，便于 CLI 输出中文错误「第 X 行: ...」时定位。
//! * **确定性**：相同字节流 → 相同 hex 字符串（SM3 / SHA-256 算法本身
//!   保证），指纹长度恒为 64 hex chars（256 bit）。
//!
//! ## 用法示例
//!
//! ```no_run
//! use antibi_rule_dsl_distiller::audit::sm3_manifest::{file_sm3, file_sha256};
//!
//! let path = std::path::Path::new("rules/dsl/rule-crb-001.dsl");
//! let sm3  = file_sm3(path).expect("计算 SM3 失败");
//! let sha  = file_sha256(path).expect("计算 SHA-256 失败");
//! assert_eq!(sm3.len(), 64);
//! assert_eq!(sha.len(), 64);
//! ```

use std::path::{Path, PathBuf};

use sha2::{Digest as Sha2Digest, Sha256};
use sm3::{Digest as Sm3Digest, Sm3};
use thiserror::Error;

/// 文件指纹计算统一错误。
///
/// 三类失败模式：
///
/// * `Io` —— 文件读不到 / 权限不足 / 路径不存在；
/// * `EmptyPath` —— 调用方传了空路径（防御性自检）；
/// * `NonUtf8Path` —— 路径含非 UTF-8 字节，无法嵌入 manifest JSON
///   （manifest 里所有路径字段都是字符串而非 PathBuf-bytes）。
#[derive(Debug, Error)]
pub enum FileDigestError {
    #[error("无法读取文件用于指纹计算: {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("文件路径为空字符串，无法计算指纹")]
    EmptyPath,
    #[error("路径含非 UTF-8 字节，无法嵌入 manifest: {path:?}")]
    NonUtf8Path { path: PathBuf },
}

/// 文件指纹计算统一结果类型。
///
/// 仅承载成功路径（`String` = hex 大写 + 小写均可；当前统一输出**小写**
/// hex）；错误统一走 `FileDigestError`。
pub type FileDigestResult = Result<String, FileDigestError>;

/// 计算文件的 SM3 指纹（32 字节 → 64 个小写 hex 字符）。
///
/// **算法选择**：SM3（GM/T 0004-2012），与卫健委密评常见要求对齐。
/// 哈希输出长度恒为 256 bit。
///
/// **性能**：MVP 不分块；一次 `std::fs::read` 读到内存后送 `Sm3::digest`。
/// 适配 DSL 文本与 manifest 文件（KB 级），不适用于大文件审计。
pub fn file_sm3(path: &Path) -> FileDigestResult {
    let bytes = std::fs::read(path).map_err(|source| FileDigestError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let digest = <Sm3 as Sm3Digest>::digest(&bytes);
    Ok(hex_lower(&digest))
}

/// 计算文件的 SHA-256 指纹（32 字节 → 64 个小写 hex 字符）。
///
/// 与 `file_sm3` 形态对齐，仅算法不同。两份指纹同时写入 manifest，便于
/// 跨工具链核对。
pub fn file_sha256(path: &Path) -> FileDigestResult {
    let bytes = std::fs::read(path).map_err(|source| FileDigestError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let digest = <Sha256 as Sha2Digest>::digest(&bytes);
    Ok(hex_lower(&digest))
}

/// 字节切片 → 小写 hex 字符串（无 0x 前缀、无分块）。
///
/// **为什么自己写**：避免引入 `hex` crate（多 1 个传递依赖）。SM3 / SHA-256
/// 输出恒为 32 字节，性能非瓶颈，循环实现足够。
///
/// **格式约定**：全程小写 hex，与 Git / sha256sum / openssl 默认输出一致；
/// 长度恒为 64 字符（256 bit / 4 bit per hex char）。
fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// 把 `Path` 序列化为 UTF-8 字符串，便于嵌入 JSON manifest。
///
/// **失败模式**：空路径或非 UTF-8 字节；用于 manifest 字段写入前自检，
/// 防止 `serde_json` 序列化阶段 panic（`PathBuf::display()` 不会 panic，
/// 但会输出 `"<non-utf8>"` 占位，破坏审计可读性，故此处严格报错）。
pub fn path_to_utf8_string(path: &Path) -> Result<String, FileDigestError> {
    if path.as_os_str().is_empty() {
        return Err(FileDigestError::EmptyPath);
    }
    path.to_str().map(|s| s.to_owned()).ok_or_else(|| {
        FileDigestError::NonUtf8Path {
            path: path.to_path_buf(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::Digest as Sha2Digest;
    use sm3::Digest as Sm3Digest;

    #[test]
    fn hex_lower_sm3_known_vector() {
        // SM3("abc") = "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
        // 见 GM/T 0004-2012 附录 A.1 示例 1。
        let got = hex_lower(&<Sm3 as Sm3Digest>::digest(b"abc"));
        assert_eq!(
            got,
            "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
        );
        assert_eq!(got.len(), 64);
    }

    #[test]
    fn hex_lower_sha256_known_vector() {
        // SHA-256("abc") =
        // "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        let got = hex_lower(&<Sha256 as Sha2Digest>::digest(b"abc"));
        assert_eq!(
            got,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(got.len(), 64);
    }

    #[test]
    fn file_sm3_matches_inline_digest() {
        // 写入临时文件，验证 file_sm3 与 Sm3::digest 一致
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.dsl");
        std::fs::write(&p, b"rule \"x\" { when drug_class in CARBAPENEM then recommend }").unwrap();
        let inline = hex_lower(&<Sm3 as Sm3Digest>::digest(
            b"rule \"x\" { when drug_class in CARBAPENEM then recommend }",
        ));
        let from_file = file_sm3(&p).unwrap();
        assert_eq!(from_file, inline);
        assert_eq!(from_file.len(), 64);
    }

    #[test]
    fn file_sha256_matches_inline_digest() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.dsl");
        std::fs::write(&p, b"hello, antibi").unwrap();
        let inline = hex_lower(&<Sha256 as Sha2Digest>::digest(b"hello, antibi"));
        let from_file = file_sha256(&p).unwrap();
        assert_eq!(from_file, inline);
    }

    #[test]
    fn missing_file_returns_io_error() {
        let tmp = tempfile::tempdir().unwrap();
        let bogus = tmp.path().join("does_not_exist.dsl");
        let r = file_sm3(&bogus);
        assert!(matches!(r, Err(FileDigestError::Io { .. })));
    }

    #[test]
    fn empty_path_is_rejected_by_path_to_utf8() {
        let p = PathBuf::new();
        let r = path_to_utf8_string(&p);
        assert!(matches!(r, Err(FileDigestError::EmptyPath)));
    }

    #[test]
    fn fingerprints_are_deterministic_across_calls() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("stable.dsl");
        std::fs::write(&p, b"deterministic content").unwrap();
        let s1 = file_sm3(&p).unwrap();
        let s2 = file_sm3(&p).unwrap();
        assert_eq!(s1, s2);
        let h1 = file_sha256(&p).unwrap();
        let h2 = file_sha256(&p).unwrap();
        assert_eq!(h1, h2);
    }
}
