//! M-4 审计与人工闭环第一段（T22 / T23 任务）。
//!
//! 本模块提供审计与人工闭环所需的基础能力：
//!
//! * [`sm3_manifest`]：文件级 SM3 指纹 + SHA-256 双指纹计算。
//!   - SM3 用于国密合规（卫健委 / 医保办常见要求）；
//!   - SHA-256 作为跨院跨厂商互通参考。
//! * [`manifest`]：`ManifestEntry` 结构 + `write_manifest` 入口，把每条
//!   DSL 输出（含 `source_anchors` / `dsl_sm3` / `created_at` / `operator` /
//!   `version`）聚合写入 `manifest.json`。
//! * [`diff`]：行级 LCS + unified diff 渲染 + 分页落盘。
//!   - `line_diff` 自实现 LCS（O(m*n)），输出 `Vec<DiffLine>` 三态；
//!   - `skeleton_diff` 把 `RuleSkeleton.source_anchors.raw_text` 与 DSL
//!     译文对齐，渲染标准 unified diff 文本（含 `@@` hunk header）；
//!   - `write_diff` 落盘 `dist/<rule_id>.diff`，长 diff 自动分页为
//!     `.part1` / `.part2` ……
//! * [`sign_off`]：信息科工程师 / 临床药师双签核空白草稿（Markdown + PDF）。
//!
//! **两条硬约束**（来自 CLAUDE.md）：
//!
//! 1. **不静默丢弃边界节点**：动态 SQL / 黑盒 / 合并公式等 unmapped 在
//!    manifest 中通过 `unmapped_count` 显式呈现，不被 silently skip；
//! 2. **不输出诊断 / 治疗建议**：manifest 仅承载规则元数据 + 指纹 +
//!    审计追溯信息，不含任何 PHI 或临床结论。
//!
//! **确定性**：相同输入文件两次计算得到的 SM3 / SHA-256 必须字节级一致
//! （由 SM3 / SHA-256 算法本身的确定性保证）；`manifest.json` 字段顺序
//! 走 BTreeMap / Vec 自然顺序；`diff.rs` 的 LCS 回溯方向唯一，分页按
//! 行数硬切，无随机性；`zip_bundle.rs` 的 ZIP 内条目按 name 字典序参与
//! SHA-256，无时间戳字段。

pub mod diff;
pub mod manifest;
pub mod sign_off;
pub mod sm3_manifest;
pub mod verify;
pub mod zip_bundle;

// 常用 re-export：CLI / 后续 audit 任务可一行拿到。
pub use diff::{
    line_diff, render_anchor_remark, skeleton_diff, unified_diff, write_diff, DiffError,
    DiffLine, DiffResult, DEFAULT_MAX_DIFF_LINES,
};
pub use manifest::{write_manifest, ManifestEntry, ManifestSummary, DEFAULT_OPERATOR};
pub use sign_off::{
    render_signoff_md, write_signoff_md, write_signoff_pair, write_signoff_pdf, SignOffDraft,
    SignOffError, Signer, SignerRole,
};
pub use sm3_manifest::{file_sha256, file_sm3, FileDigestError, FileDigestResult};
pub use verify::{compute_sm3_hex, verify_zip, VerifyError, VerifyOutcome, VerifyResult};
pub use zip_bundle::{
    compute_bundle_hash, hash_to_hex, pack_bundle, ZipBundleError, ZipBundleResult,
    BUNDLE_SHA256_NAME, DIFF_PREFIX, DSL_PREFIX, MANIFEST_NAME, SIGN_OFF_PREFIX,
};
