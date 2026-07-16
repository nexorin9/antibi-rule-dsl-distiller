//! M-1 反向迁移核第四段：Unified IR 与 SourceAnchor（统一中间表示）。
//!
//! 三路 loader（SQL / Config / Excel）输出各自的领域事实类型
//! （`SqlFact` / `ConfigToken` / `ExcelCell`），但下游 predicate_id 与
//! skeleton_group 只能接受**一种**输入契约。本模块定义了：
//!
//! * `SourceKind` 枚举标记事实来源类型；
//! * `SourceAnchor` 记录文件 + 行 + 列 + 工作表 + 原文片段，用于反向追溯；
//! * `UnifiedFact` 枚举对三路输出做 tagged union 包装（serde tag = `"source_kind"`）；
//!   Excel 分支额外携带 `file_path`（calamine 原始 `ExcelCell` 不含 path，
//!   由 Unified IR 层在入口处注入）；
//! * `ingest_unified(path)` 按扩展名分派到对应 loader 并合并为 `Vec<UnifiedFact>`。
//!
//! 任何新增输入类型必须先扩 `UnifiedFact`，否则下游将无法消费。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

pub mod config_loader;
pub mod excel_loader;
pub mod sql_loader;
pub mod predicate_id;
pub mod skeleton_group;

pub use config_loader::{
    config_tokenize, ConfigDialect, ConfigParseError, ConfigToken, ConfigTokenKind,
};
pub use predicate_id::{
    default_inn_csv_path, default_inn_table, identify_all_predicates, identify_clinical_predicates,
    identify_drug_predicates, identify_drug_predicates_with, load_inn_csv,
    DRUG_INN_DEFAULT,
};
pub use skeleton_group::{group_into_skeletons, group_into_skeletons_with};
pub use excel_loader::{ingest_excel, ExcelCell, ExcelLoadError, ExcelLoader, ExcelValueKind};
pub use sql_loader::{ingest_sql, SqlFact, SqlFactKind, SqlParseError, SqlParser, SqlSourceAnchor};

/// 一条事实的来源标记。serde tag 为 `"source_kind"`，与 `UnifiedFact` 一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Sql,
    Config,
    Excel,
}

impl SourceKind {
    /// 由文件扩展名推断来源类型。命中则返回 `Some(kind)`，否则 `None`。
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("sql") => Some(SourceKind::Sql),
            Some("py") | Some("js") | Some("mjs") | Some("cjs") | Some("jsx") => {
                Some(SourceKind::Config)
            }
            Some("xlsx") => Some(SourceKind::Excel),
            _ => None,
        }
    }
}

/// 文件级锚点：供人工审计 / 反向追溯使用。
///
/// `line` 与 `col` 在 SQL 与 Config 中按字节偏移换算（1-based 行，1-based
/// 列，按字符数而非字节数计）；在 Excel 中退化为 sheet 内的 1-based 行
/// 与 0-based 列。`sheet` 仅 Excel 使用，其它来源为 `None`。`raw_text`
/// 保留该锚点附近的原文片段，便于人工核对语义。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceAnchor {
    pub source_kind: SourceKind,
    pub file_path: PathBuf,
    pub line: u32,
    pub col: u32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub sheet: Option<String>,
    pub raw_text: String,
}

/// 统一事实。三路 loader 的所有输出都被包装为 `UnifiedFact`。
///
/// 使用 `#[serde(tag = "source_kind")]` 让 JSON 形态为扁平 discriminated
/// union（不是嵌套 `{ SqlFact: {...} }`），便于 audit / replay 阶段的快速
/// 分类。Excel 分支额外携带 `file_path`（calamine 原始 `ExcelCell` 不含
/// path，由 Unified IR 层在入口处注入并序列化在 JSON 中）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "source_kind", rename_all = "snake_case")]
pub enum UnifiedFact {
    Sql {
        #[serde(flatten)]
        sql_fact: SqlFact,
    },
    Config {
        #[serde(flatten)]
        config_token: ConfigToken,
    },
    Excel {
        #[serde(flatten)]
        excel_cell: ExcelCell,
        file_path: PathBuf,
    },
}

impl UnifiedFact {
    /// 取出该事实的 source_anchor，便于下游 audit / diff 共用同一锚点形态。
    pub fn source_anchor(&self) -> SourceAnchor {
        match self {
            UnifiedFact::Sql { sql_fact } => SourceAnchor {
                source_kind: SourceKind::Sql,
                file_path: sql_fact.file_path.clone(),
                line: sql_fact.start_line,
                col: sql_fact.start_col,
                sheet: None,
                raw_text: sql_fact.raw_text.clone(),
            },
            UnifiedFact::Config { config_token } => SourceAnchor {
                source_kind: SourceKind::Config,
                file_path: config_token.file_path.clone(),
                line: config_token.start_line,
                col: config_token.start_col,
                sheet: None,
                raw_text: config_token.raw_text.clone(),
            },
            UnifiedFact::Excel {
                excel_cell,
                file_path,
            } => SourceAnchor {
                source_kind: SourceKind::Excel,
                file_path: file_path.clone(),
                line: excel_cell.row_1based,
                col: excel_cell.col_0based,
                sheet: Some(excel_cell.sheet.clone()),
                raw_text: excel_cell.value.clone(),
            },
        }
    }

    /// 行号一定 ≥ 1（防御性自检）。
    pub fn has_valid_anchor(&self) -> bool {
        self.source_anchor().line >= 1
    }
}

/// `ingest_unified` 的统一错误类型。各 loader 内部错误统一折叠到这里。
#[derive(Debug, Error)]
pub enum IngestError {
    #[error("无法识别文件扩展名（需要 .sql / .py / .js / .xlsx）: {file_path}")]
    UnknownExtension { file_path: PathBuf },
    #[error("SQL 解析失败: {0}")]
    Sql(#[from] SqlParseError),
    #[error("Config 解析失败: {0}")]
    Config(#[from] ConfigParseError),
    #[error("Excel 读取失败: {0}")]
    Excel(#[from] ExcelLoadError),
    #[error("无法读取文件: {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// 单一文件 → `Vec<UnifiedFact>` 的统一入口。
///
/// 按扩展名分派到 `ingest_sql` / `config_tokenize` / `ingest_excel`，
/// 每个 SQL / Config 锚点转为一条 `UnifiedFact`，每个 Excel 单元格转为
/// 一条 `UnifiedFact`（带 file_path）。错误统一折叠为 `IngestError`。
pub fn ingest_unified(path: &Path) -> Result<Vec<UnifiedFact>, IngestError> {
    let kind = SourceKind::from_path(path).ok_or_else(|| IngestError::UnknownExtension {
        file_path: path.to_path_buf(),
    })?;

    match kind {
        SourceKind::Sql => {
            let text = std::fs::read_to_string(path).map_err(|source| IngestError::Io {
                path: path.to_path_buf(),
                source,
            })?;
            let facts = ingest_sql(&text, path)?;
            Ok(facts
                .into_iter()
                .map(|sql_fact| UnifiedFact::Sql { sql_fact })
                .collect())
        }
        SourceKind::Config => {
            let text = std::fs::read_to_string(path).map_err(|source| IngestError::Io {
                path: path.to_path_buf(),
                source,
            })?;
            let tokens = config_tokenize(&text, path)?;
            Ok(tokens
                .into_iter()
                .map(|config_token| UnifiedFact::Config { config_token })
                .collect())
        }
        SourceKind::Excel => {
            let cells = ingest_excel(path).map_err(IngestError::Excel)?;
            let file_path = path.to_path_buf();
            Ok(cells
                .into_iter()
                .map(|excel_cell| UnifiedFact::Excel {
                    excel_cell,
                    file_path: file_path.clone(),
                })
                .collect())
        }
    }
}

/// 目录级入口：递归遍历 `dir`，把每个被识别扩展名的文件喂给
/// `ingest_unified`，并合并为 `Vec<UnifiedFact>`。
///
/// 对任一文件失败：直接返回 `Err(IngestError::...)`（**不**静默跳过，
/// 与 T10 的『禁止 silently skip』约定一致）。Excel 分支由
/// `ingest_unified` 内部注入 file_path。
///
/// 隐藏文件 / 目录（如 `.DS_Store`、`.git`）会被跳过；其它未识别扩展名
/// 同样静默跳过（不构成错误）。任意层目录递归。
pub fn ingest_unified_dir(dir: &Path) -> Result<Vec<UnifiedFact>, IngestError> {
    let mut out = Vec::new();
    walk_dir(dir, &mut out)?;
    // 排序保证：source_kind → file_path → line → col，让下游 JSON
    // diff 在不同运行之间保持字节级一致（确定性）。
    out.sort_by(|a, b| {
        let aa = a.source_anchor();
        let bb = b.source_anchor();
        (aa.source_kind as u8)
            .cmp(&(bb.source_kind as u8))
            .then(aa.file_path.cmp(&bb.file_path))
            .then(aa.line.cmp(&bb.line))
            .then(aa.col.cmp(&bb.col))
    });
    Ok(out)
}

fn walk_dir(dir: &Path, out: &mut Vec<UnifiedFact>) -> Result<(), IngestError> {
    let entries = std::fs::read_dir(dir).map_err(|source| IngestError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    // 先收集路径并排序：保证目录遍历顺序确定（不同 OS read_dir 顺序可能不同）
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| {
            !p.file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.starts_with('.'))
                .unwrap_or(false)
        })
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            walk_dir(&path, out)?;
        } else if SourceKind::from_path(&path).is_some() {
            out.extend(ingest_unified(&path)?);
        }
        // 其它扩展名默默跳过（不构成错误）
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_kind_infers_extension() {
        assert_eq!(SourceKind::from_path(Path::new("a.sql")), Some(SourceKind::Sql));
        assert_eq!(SourceKind::from_path(Path::new("a.py")), Some(SourceKind::Config));
        assert_eq!(SourceKind::from_path(Path::new("a.js")), Some(SourceKind::Config));
        assert_eq!(SourceKind::from_path(Path::new("a.mjs")), Some(SourceKind::Config));
        assert_eq!(SourceKind::from_path(Path::new("a.xlsx")), Some(SourceKind::Excel));
        assert_eq!(SourceKind::from_path(Path::new("a.txt")), None);
        // 大写扩展名不识别（SQL 不是 .SQL，按规范走小写）
        assert_eq!(SourceKind::from_path(Path::new("a.SQL")), None);
    }

    #[test]
    fn sql_fact_round_trips_through_anchor() {
        let sql_fact = SqlFact {
            kind: SqlFactKind::If,
            file_path: PathBuf::from("a.sql"),
            start_line: 3,
            start_col: 1,
            end_line: 3,
            end_col: 3,
            raw_text: "IF".to_owned(),
        };
        let fact = UnifiedFact::Sql { sql_fact: sql_fact.clone() };
        let anchor = fact.source_anchor();
        assert_eq!(anchor.source_kind, SourceKind::Sql);
        assert_eq!(anchor.line, 3);
        assert_eq!(anchor.col, 1);
        assert_eq!(anchor.raw_text, "IF");
        assert_eq!(anchor.file_path, PathBuf::from("a.sql"));
        assert!(fact.has_valid_anchor());
    }

    #[test]
    fn config_token_round_trips_through_anchor() {
        let token = ConfigToken {
            kind: ConfigTokenKind::IfHeader,
            file_path: PathBuf::from("a.py"),
            start_line: 7,
            start_col: 1,
            end_line: 7,
            end_col: 3,
            raw_text: "if".to_owned(),
            literals: vec!["CARBAPENEM".to_owned()],
        };
        let fact = UnifiedFact::Config { config_token: token };
        let anchor = fact.source_anchor();
        assert_eq!(anchor.source_kind, SourceKind::Config);
        assert_eq!(anchor.line, 7);
        assert_eq!(anchor.col, 1);
        assert_eq!(anchor.raw_text, "if");
        assert!(fact.has_valid_anchor());
    }

    #[test]
    fn excel_cell_round_trips_through_anchor() {
        let cell = ExcelCell {
            sheet: "Rules".to_owned(),
            row_1based: 4,
            col_0based: 2,
            col_letter: "C".to_owned(),
            value: "CARBAPENEM".to_owned(),
            value_kind: ExcelValueKind::String,
            is_formula: false,
            merged: false,
        };
        let fact = UnifiedFact::Excel {
            excel_cell: cell,
            file_path: PathBuf::from("/tmp/foo.xlsx"),
        };
        let anchor = fact.source_anchor();
        assert_eq!(anchor.source_kind, SourceKind::Excel);
        assert_eq!(anchor.line, 4);
        assert_eq!(anchor.col, 2);
        assert_eq!(anchor.sheet.as_deref(), Some("Rules"));
        assert_eq!(anchor.file_path, PathBuf::from("/tmp/foo.xlsx"));
        assert_eq!(anchor.raw_text, "CARBAPENEM");
        assert!(fact.has_valid_anchor());
    }

    #[test]
    fn serde_json_uses_source_kind_tag() {
        let fact = UnifiedFact::Sql {
            sql_fact: SqlFact {
                kind: SqlFactKind::Select,
                file_path: PathBuf::from("a.sql"),
                start_line: 1,
                start_col: 1,
                end_line: 1,
                end_col: 6,
                raw_text: "SELECT".to_owned(),
            },
        };
        let json = serde_json::to_string(&fact).unwrap();
        assert!(json.contains("\"source_kind\":\"sql\""));
        assert!(json.contains("\"kind\":\"select\""));
        assert!(json.contains("\"raw_text\":\"SELECT\""));
    }
}