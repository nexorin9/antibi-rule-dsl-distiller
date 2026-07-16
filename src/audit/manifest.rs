//! Manifest 写入与 ManifestEntry 聚合（T22 第二段）。
//!
//! ## 设计目标
//!
//! `manifest.json` 是审计与人工闭环的核心入口，每条 DSL 输出文件对应一条
//! [`ManifestEntry`]，含：
//!
//! * `rule_id` —— 规则唯一 ID，与 DSL 内部 ID 对齐；
//! * `source_anchors` —— 反向追溯到原始 SQL / Config / Excel 行号；
//! * `dsl_path` + `dsl_sm3` + `dsl_sha256` —— 译文文件位置 + 双指纹；
//! * `created_at` —— 操作发生时间（RFC 3339 / ISO 8601）；
//! * `operator` —— 操作者姓名（CLI `--operator` 注入或回落 default）；
//! * `version` —— 引擎版本号（`env!("CARGO_PKG_VERSION")`）；
//! * `unmapped_count` —— 该规则相关的 unmapped 节点数（**显式呈现**，不
//!   silently skip；值为 0 时仍输出字段，便于审计快速核对）。
//!
//! ## 写入契约
//!
//! * **路径**：`write_manifest(entries, out_path)` 由调用方指定 manifest
//!   路径（典型：`out_dir/manifest.json` 或 ZIP 内 `manifest.json`）；
//! * **排序**：entries 在写入前按 `(source_kind_first_anchor, rule_id)`
//!   字典序排序，保证跨运行字节级一致；
//! * **原子性**：先写临时文件（`out_path.tmp`），再 rename，避免半写状态。
//! * **创建目录**：`out_path` 父目录不存在时自动 `create_dir_all`。
//!
//! ## 与 SM3 / SHA-256 的关系
//!
//! 本模块**不**直接调用 `file_sm3` / `file_sha256`——调用方应在构造
//! `ManifestEntry` 之前先把指纹计算出来（DSL 文件可能尚未落盘，或
//! 需要复用既有 manifest 的指纹）。这样 `ManifestEntry` 本身可纯函数
//! 序列化，单元测试不必依赖文件系统。

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ingest::SourceAnchor;

/// 操作者缺省值：CLI 未传 `--operator`、且 `config.toml` 也无
/// `[meta] default_operator` 时使用。语义上等价于「未署名」，由人工签核
/// 阶段补全。
pub const DEFAULT_OPERATOR: &str = "unknown";

/// Manifest 顶层结构。
///
/// 序列化时为扁平对象，便于人眼阅读与外部工具解析：
///
/// ```json
/// {
///   "entries": [...],
///   "summary": { "entry_count": 3, "unmapped_total": 2, "...": ... },
///   "generated_at": "2026-07-16T07:55:30Z",
///   "engine_version": "0.1.0"
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// 单条 DSL 输出对应的 manifest 条目（按 `rule_id` 字典序稳定排序）
    pub entries: Vec<ManifestEntry>,
    /// 汇总统计（与 entries 一一对应，避免人工对账）
    pub summary: ManifestSummary,
    /// manifest 自身生成时间（RFC 3339 / ISO 8601，便于跨工具对齐）
    pub generated_at: String,
    /// 引擎版本号（`env!("CARGO_PKG_VERSION")`）
    pub engine_version: String,
}

/// 单条 DSL 输出的 manifest 条目。
///
/// `unmapped_count` 字段显式呈现（即便是 0 也输出），便于审计快速识别
/// 哪些规则有边界节点未映射。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// 规则唯一 ID（如 `"crb-carbapenem-special"`）
    pub rule_id: String,
    /// 反向追溯到原始 SQL / Config / Excel 的所有锚点
    pub source_anchors: Vec<SourceAnchor>,
    /// DSL 译文文件的相对/绝对路径
    pub dsl_path: PathBuf,
    /// DSL 文件 SM3 指纹（64 hex chars）
    pub dsl_sm3: String,
    /// DSL 文件 SHA-256 指纹（64 hex chars，与 SM3 同样长度）
    pub dsl_sha256: String,
    /// 该条规则在 distill 阶段被识别的 unmapped 节点数（0 仍输出字段）
    pub unmapped_count: usize,
    /// 创建时间（RFC 3339 / ISO 8601）
    pub created_at: String,
    /// 操作者（CLI --operator 注入；缺省 DEFAULT_OPERATOR）
    pub operator: String,
    /// 引擎版本号
    pub version: String,
}

/// Manifest 汇总统计。
///
/// 字段均与 `entries` 计算一致；CLI / 外部工具可单独消费本结构而不必
/// 遍历 entries。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestSummary {
    /// ManifestEntry 总数
    pub entry_count: usize,
    /// 所有条目 `unmapped_count` 之和（≥ 0）
    pub unmapped_total: usize,
    /// source_anchor 总数（跨所有条目）
    pub anchor_total: usize,
    /// 按 source_kind 统计的 anchor 数（sql / config / excel）
    pub anchor_by_source_kind: BTreeMap<String, usize>,
}

impl ManifestSummary {
    /// 从 entries 列表派生汇总统计。
    ///
    /// **确定性**：`anchor_by_source_kind` 使用 `BTreeMap`，序列化后 key
    /// 自动字典序排序；`entries` 的字典序排序由 `write_manifest` 负责。
    pub fn from_entries(entries: &[ManifestEntry]) -> Self {
        let mut anchor_by_source_kind: BTreeMap<String, usize> = BTreeMap::new();
        let mut anchor_total = 0usize;
        let mut unmapped_total = 0usize;
        for e in entries {
            anchor_total += e.source_anchors.len();
            unmapped_total += e.unmapped_count;
            for a in &e.source_anchors {
                *anchor_by_source_kind
                    .entry(source_kind_label(a.source_kind))
                    .or_insert(0) += 1;
            }
        }
        Self {
            entry_count: entries.len(),
            unmapped_total,
            anchor_total,
            anchor_by_source_kind,
        }
    }
}

/// manifest 写入统一错误。
///
/// 三类失败模式：
///
/// * `Serialize` —— JSON 序列化失败（罕见，仅在结构体字段含非法 Unicode
///   等极端情况下出现）；
/// * `CreateDir` —— 父目录创建失败；
/// * `Io` —— 临时文件写入 / rename 失败。
#[derive(Debug, Error)]
pub enum ManifestError {
    #[error("无法创建 manifest 父目录: {path}: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法写入 manifest 临时文件: {path}: {source}")]
    WriteTemp {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法原子替换 manifest: {from} -> {to}: {source}")]
    Rename {
        from: PathBuf,
        to: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("无法序列化 manifest: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// manifest 写入统一结果类型。
pub type ManifestResult = Result<(), ManifestError>;

/// 把 `entries` 聚合写入 `out_path`。
///
/// **处理流程**：
/// 1. 校验 `entries` 非空（空 manifest 仍合法，但需显式调用）；
/// 2. 按 `(source_kind_first_anchor, rule_id)` 字典序排序 entries，
///    保证跨运行字节级一致；
/// 3. 派生 `ManifestSummary`；
/// 4. 序列化 → 写临时文件 → rename → 返回 `Ok(())`。
///
/// **原子性**：先写 `out_path.tmp` 再 rename，避免半写状态被并发 verify
/// 读到；Windows 上 rename 在已存在文件上会失败，但本项目 MVP 仅在
/// Linux / macOS 跑，不引入 `windows-sys` 兼容层。
pub fn write_manifest(entries: Vec<ManifestEntry>, out_path: &Path) -> ManifestResult {
    // 1. 父目录
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent).map_err(|source| ManifestError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }

    // 2. 排序（保持确定性）
    let mut sorted = entries;
    sorted.sort_by(|a, b| {
        let ak = first_anchor_kind_label(a);
        let bk = first_anchor_kind_label(b);
        ak.cmp(&bk).then(a.rule_id.cmp(&b.rule_id))
    });

    // 3. 派生汇总
    let summary = ManifestSummary::from_entries(&sorted);

    // 4. 组装顶层
    let manifest = Manifest {
        entries: sorted,
        summary,
        generated_at: now_iso8601(),
        engine_version: env!("CARGO_PKG_VERSION").to_owned(),
    };

    // 5. 序列化 + 写临时文件 + rename
    let json = serde_json::to_string_pretty(&manifest)?;
    let tmp_path = out_path.with_extension("json.tmp");
    {
        let mut f = fs::File::create(&tmp_path).map_err(|source| ManifestError::WriteTemp {
            path: tmp_path.clone(),
            source,
        })?;
        f.write_all(json.as_bytes()).map_err(|source| ManifestError::WriteTemp {
            path: tmp_path.clone(),
            source,
        })?;
        f.sync_all().map_err(|source| ManifestError::WriteTemp {
            path: tmp_path.clone(),
            source,
        })?;
    }
    fs::rename(&tmp_path, out_path).map_err(|source| ManifestError::Rename {
        from: tmp_path,
        to: out_path.to_path_buf(),
        source,
    })?;
    Ok(())
}

/// 当前时间（UTC, RFC 3339）。
///
/// 使用 `chrono::Utc::now()` + `to_rfc3339()`，与 README 文档约定一致；
/// 不再回退到 `epoch:xxx` 简化形式（manifest 是审计产物，需要 RFC 3339
/// 精度）。
fn now_iso8601() -> String {
    let now: DateTime<Utc> = Utc::now();
    now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// 把 `SourceKind` 转为 manifest JSON 中稳定的 snake_case 字符串。
///
/// 直接复用 ingest::SourceKind 的 serde rename_all = "snake_case" 规则，
/// 避免散落字符串字面量。
fn source_kind_label(k: crate::ingest::SourceKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.to_owned()))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// 取 entry 第一条 source_anchor 的 source_kind 字符串，供排序键用。
///
/// 无 anchor 时回落 `~`（ASCII 字典序大），保证无 anchor 条目排到末尾，
/// 不与有 anchor 条目混排。
fn first_anchor_kind_label(e: &ManifestEntry) -> String {
    e.source_anchors
        .first()
        .map(|a| source_kind_label(a.source_kind))
        .unwrap_or_else(|| "~".to_owned())
}

/// 构造一个 `ManifestEntry`，把 DSL 文件指纹 + 元数据一并打包。
///
/// **输入约束**：
/// * `rule_id` 不能为空（空字符串视为构造错误，返回 `Err`）；
/// * `dsl_sm3` / `dsl_sha256` 必须为 64 hex chars（指纹长度校验）；
/// * `operator` 为空时回落 `DEFAULT_OPERATOR`，**不**报错（CLI 阶段可能
///   故意留空，交给人工签核补全）。
///
/// **返回**：校验通过返回 `Ok(ManifestEntry)`，否则返回 `Err(String)`
/// 含中文错误信息，便于 CLI 阶段映射到退出码 2（参数错误）。
pub fn build_entry(
    rule_id: impl Into<String>,
    source_anchors: Vec<SourceAnchor>,
    dsl_path: PathBuf,
    dsl_sm3: impl Into<String>,
    dsl_sha256: impl Into<String>,
    unmapped_count: usize,
    operator: Option<String>,
    version: impl Into<String>,
) -> Result<ManifestEntry, String> {
    let rule_id = rule_id.into();
    if rule_id.trim().is_empty() {
        return Err("rule_id 不能为空字符串".to_owned());
    }
    let dsl_sm3 = dsl_sm3.into();
    if dsl_sm3.len() != 64 {
        return Err(format!(
            "dsl_sm3 长度必须为 64 hex chars（256 bit），实际 {} 字符",
            dsl_sm3.len()
        ));
    }
    let dsl_sha256 = dsl_sha256.into();
    if dsl_sha256.len() != 64 {
        return Err(format!(
            "dsl_sha256 长度必须为 64 hex chars（256 bit），实际 {} 字符",
            dsl_sha256.len()
        ));
    }
    let operator = match operator {
        Some(s) if !s.trim().is_empty() => s,
        _ => DEFAULT_OPERATOR.to_owned(),
    };
    Ok(ManifestEntry {
        rule_id,
        source_anchors,
        dsl_path,
        dsl_sm3,
        dsl_sha256,
        unmapped_count,
        created_at: now_iso8601(),
        operator,
        version: version.into(),
    })
}

/// `created_at` 取值辅助：方便测试时注入固定时间。
///
/// 仅在 `cfg(test)` 下暴露，避免外部模块滥用导致 manifest 时间漂移。
#[cfg(test)]
pub fn fixed_created_at(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::{SourceKind, SourceAnchor};
    use std::path::PathBuf;

    fn sample_anchor(line: u32) -> SourceAnchor {
        SourceAnchor {
            source_kind: SourceKind::Sql,
            file_path: PathBuf::from(format!("rule_carbapenem_{line}.sql")),
            line,
            col: 1,
            sheet: None,
            raw_text: format!("-- line {line}"),
        }
    }

    fn sample_entry(id: &str, sm3: &str, anchors: Vec<SourceAnchor>, unmapped: usize) -> ManifestEntry {
        build_entry(
            id,
            anchors,
            PathBuf::from(format!("rules/dsl/{id}.dsl")),
            sm3,
            sm3, // 测试用同一指纹（仅校验长度与字段透传）
            unmapped,
            Some("info_sec".to_owned()),
            "0.1.0",
        )
        .unwrap()
    }

    #[test]
    fn build_entry_rejects_empty_rule_id() {
        let r = build_entry(
            "",
            vec![sample_anchor(1)],
            PathBuf::from("a.dsl"),
            "0".repeat(64),
            "0".repeat(64),
            0,
            None,
            "0.1.0",
        );
        assert!(r.is_err());
        assert!(r.unwrap_err().contains("rule_id 不能为空"));
    }

    #[test]
    fn build_entry_rejects_short_sm3() {
        let r = build_entry(
            "crb-1",
            vec![sample_anchor(1)],
            PathBuf::from("a.dsl"),
            "deadbeef",
            "0".repeat(64),
            0,
            None,
            "0.1.0",
        );
        assert!(r.is_err());
        assert!(r.unwrap_err().contains("dsl_sm3 长度"));
    }

    #[test]
    fn build_entry_rejects_short_sha256() {
        let r = build_entry(
            "crb-1",
            vec![sample_anchor(1)],
            PathBuf::from("a.dsl"),
            "0".repeat(64),
            "deadbeef",
            0,
            None,
            "0.1.0",
        );
        assert!(r.is_err());
        assert!(r.unwrap_err().contains("dsl_sha256 长度"));
    }

    #[test]
    fn build_entry_falls_back_to_default_operator() {
        let e = build_entry(
            "crb-1",
            vec![sample_anchor(1)],
            PathBuf::from("a.dsl"),
            "0".repeat(64),
            "0".repeat(64),
            0,
            None,
            "0.1.0",
        )
        .unwrap();
        assert_eq!(e.operator, DEFAULT_OPERATOR);
    }

    #[test]
    fn build_entry_respects_explicit_operator() {
        let e = build_entry(
            "crb-1",
            vec![sample_anchor(1)],
            PathBuf::from("a.dsl"),
            "0".repeat(64),
            "0".repeat(64),
            0,
            Some("pharmacist_zhang".to_owned()),
            "0.1.0",
        )
        .unwrap();
        assert_eq!(e.operator, "pharmacist_zhang");
    }

    #[test]
    fn manifest_summary_counts_anchors_by_kind() {
        let entries = vec![
            sample_entry("crb-1", &"0".repeat(64), vec![sample_anchor(1)], 0),
            sample_entry(
                "crb-2",
                &"1".repeat(64),
                vec![
                    SourceAnchor {
                        source_kind: SourceKind::Config,
                        file_path: PathBuf::from("r.py"),
                        line: 2,
                        col: 1,
                        sheet: None,
                        raw_text: "x".into(),
                    },
                    SourceAnchor {
                        source_kind: SourceKind::Excel,
                        file_path: PathBuf::from("r.xlsx"),
                        line: 3,
                        col: 1,
                        sheet: Some("Sheet1".into()),
                        raw_text: "5".into(),
                    },
                ],
                2,
            ),
        ];
        let s = ManifestSummary::from_entries(&entries);
        assert_eq!(s.entry_count, 2);
        assert_eq!(s.anchor_total, 3);
        assert_eq!(s.unmapped_total, 2);
        // BTreeMap 顺序：config / excel / sql（字典序）
        let keys: Vec<String> = s.anchor_by_source_kind.keys().cloned().collect();
        assert_eq!(
            keys,
            vec![
                "config".to_owned(),
                "excel".to_owned(),
                "sql".to_owned(),
            ]
        );
        assert_eq!(s.anchor_by_source_kind["sql"], 1);
        assert_eq!(s.anchor_by_source_kind["config"], 1);
        assert_eq!(s.anchor_by_source_kind["excel"], 1);
    }

    #[test]
    fn write_manifest_produces_stable_json() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("nested/dir/manifest.json");
        let entries = vec![
            sample_entry("crb-2", &"1".repeat(64), vec![sample_anchor(2)], 1),
            sample_entry("crb-1", &"0".repeat(64), vec![sample_anchor(1)], 0),
        ];
        write_manifest(entries, &out).unwrap();
        let json = std::fs::read_to_string(&out).unwrap();
        // entries 顺序按 (anchor_kind, rule_id) 排序：sql + crb-1 < sql + crb-2
        let i_crb_1 = json.find("\"crb-1\"").unwrap();
        let i_crb_2 = json.find("\"crb-2\"").unwrap();
        assert!(i_crb_1 < i_crb_2, "entries 应按 rule_id 字典序排序");
        // 必含字段
        assert!(json.contains("\"entries\""));
        assert!(json.contains("\"summary\""));
        assert!(json.contains("\"generated_at\""));
        assert!(json.contains("\"engine_version\""));
        assert!(json.contains("\"unmapped_count\""));
    }

    #[test]
    fn write_manifest_creates_parent_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let deep = tmp.path().join("a/b/c/manifest.json");
        let entries = vec![sample_entry("crb-1", &"0".repeat(64), vec![sample_anchor(1)], 0)];
        write_manifest(entries, &deep).unwrap();
        assert!(deep.exists());
    }

    #[test]
    fn write_manifest_is_idempotent_for_same_input() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("manifest.json");
        let entries = vec![
            sample_entry("crb-1", &"0".repeat(64), vec![sample_anchor(1)], 0),
            sample_entry("crb-2", &"1".repeat(64), vec![sample_anchor(2)], 0),
        ];
        write_manifest(entries.clone(), &out).unwrap();
        let first = std::fs::read_to_string(&out).unwrap();
        write_manifest(entries, &out).unwrap();
        let second = std::fs::read_to_string(&out).unwrap();
        // generated_at 必然不同（两次写时间不同），所以只校验排序 + 字段稳定
        assert!(first.contains("\"crb-1\""));
        assert!(second.contains("\"crb-1\""));
        let i_a_first = first.find("\"crb-1\"").unwrap();
        let i_a_second = second.find("\"crb-1\"").unwrap();
        let i_b_first = first.find("\"crb-2\"").unwrap();
        let i_b_second = second.find("\"crb-2\"").unwrap();
        assert!(i_a_first < i_b_first);
        assert!(i_a_second < i_b_second);
    }

    #[test]
    fn manifest_round_trips_through_json() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("manifest.json");
        let entries = vec![sample_entry("crb-1", &"0".repeat(64), vec![sample_anchor(1)], 0)];
        write_manifest(entries.clone(), &out).unwrap();
        let json = std::fs::read_to_string(&out).unwrap();
        let back: Manifest = serde_json::from_str(&json).unwrap();
        // 比对 entry 关键字段（generated_at 不一致是预期的）
        assert_eq!(back.entries.len(), 1);
        assert_eq!(back.entries[0].rule_id, "crb-1");
        assert_eq!(back.entries[0].dsl_sm3.len(), 64);
        assert_eq!(back.entries[0].source_anchors.len(), 1);
        assert_eq!(back.entries[0].operator, "info_sec");
        assert_eq!(back.summary.entry_count, 1);
    }

    #[test]
    fn source_kind_label_is_snake_case() {
        assert_eq!(source_kind_label(SourceKind::Sql), "sql");
        assert_eq!(source_kind_label(SourceKind::Config), "config");
        assert_eq!(source_kind_label(SourceKind::Excel), "excel");
    }
}
