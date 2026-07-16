//! 厂商规则输入适配层（M-6，当前仅提供离线 mock）。
//!
//! `VendorAdapter` 是未来接入 HIS / 合理用药厂商规则的窄接口：适配器只负责
//! 把本地或厂商格式转换成统一的 [`UnifiedFact`]，不把数据库连接、凭证或生产
//! 写操作带入反迁移核。MVP 只启用 [`MockAdapter`]，其输出是固定的脱敏
//! `SampleFacts`，用于 CLI / 集成测试的联调。

use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::ingest::{SourceKind, UnifiedFact};

/// 厂商适配器的统一输入契约。
///
/// 适配器不得修改输入文件，也不得连接生产系统；读取失败或尚未实现时应
/// 返回明确的中文错误，禁止静默返回空事实列表。
pub trait VendorAdapter: Send + Sync {
    /// 人类可读且稳定的适配器名称（用于 CLI 日志和审计）。
    fn name(&self) -> &str;

    /// 该适配器可以产出的事实来源类型。
    fn supported_kinds(&self) -> &[SourceKind];

    /// 从脱敏输入读取统一事实。
    fn read_facts(&self, path: &Path) -> Result<Vec<UnifiedFact>, VendorError>;
}

/// 适配器层错误。错误中不包含密码、连接串或生产地址。
#[derive(Debug, Error)]
pub enum VendorError {
    #[error("厂商适配器 {vendor} 尚未在 MVP 实现；仅支持 mock")]
    NotImplemented { vendor: String },
    #[error("适配器输入路径不存在: {path}")]
    InputNotFound { path: PathBuf },
    #[error("mock 适配器不支持该输入类型: {path}（需要 .sql / .py / .js / .xlsx 或目录）")]
    UnsupportedInput { path: PathBuf },
}

const MOCK_KINDS: &[SourceKind] = &[SourceKind::Sql, SourceKind::Config, SourceKind::Excel];
const SQL_KINDS: &[SourceKind] = &[SourceKind::Sql];

/// 离线脱敏联调适配器。
///
/// `MockAdapter` 不读取真实 HIS，也不依赖数据库。它只验证传入路径存在，
/// 然后生成固定五条带来源锚点的样例事实，保证联调测试不会因本机厂商环境
/// 不同而漂移。锚点中的 `file_path` 会保留调用者传入的脱敏路径。
#[derive(Debug, Clone, Copy, Default)]
pub struct MockAdapter;

impl MockAdapter {
    pub fn new() -> Self {
        Self
    }

    /// 生成固定的五条脱敏样例事实（2 SQL + 2 Config + 1 Excel）。
    pub fn sample_facts(path: &Path) -> Vec<UnifiedFact> {
        let sql_path = path.to_path_buf();
        let config_path = path.to_path_buf();
        let excel_path = path.to_path_buf();

        vec![
            UnifiedFact::Sql {
                sql_fact: crate::ingest::SqlFact {
                    kind: crate::ingest::SqlFactKind::If,
                    file_path: sql_path.clone(),
                    start_line: 1,
                    start_col: 1,
                    end_line: 1,
                    end_col: 38,
                    raw_text: "IF drug_class IN ('CARBAPENEM')".to_owned(),
                },
            },
            UnifiedFact::Sql {
                sql_fact: crate::ingest::SqlFact {
                    kind: crate::ingest::SqlFactKind::Select,
                    file_path: sql_path,
                    start_line: 2,
                    start_col: 1,
                    end_line: 2,
                    end_col: 34,
                    raw_text: "SELECT 'REQUIRE_APPROVAL'".to_owned(),
                },
            },
            UnifiedFact::Config {
                config_token: crate::ingest::ConfigToken {
                    kind: crate::ingest::ConfigTokenKind::Comparison,
                    file_path: config_path.clone(),
                    start_line: 3,
                    start_col: 5,
                    end_line: 3,
                    end_col: 36,
                    raw_text: "drug_class == 'CARBAPENEM'".to_owned(),
                    literals: vec!["CARBAPENEM".to_owned()],
                },
            },
            UnifiedFact::Config {
                config_token: crate::ingest::ConfigToken {
                    kind: crate::ingest::ConfigTokenKind::Assignment,
                    file_path: config_path,
                    start_line: 4,
                    start_col: 1,
                    end_line: 4,
                    end_col: 33,
                    raw_text: "precondition = 'MICRO_PRE_SUBMIT'".to_owned(),
                    literals: vec!["MICRO_PRE_SUBMIT".to_owned()],
                },
            },
            UnifiedFact::Excel {
                excel_cell: crate::ingest::ExcelCell {
                    sheet: "脱敏规则".to_owned(),
                    row_1based: 2,
                    col_0based: 0,
                    col_letter: "A".to_owned(),
                    value: "CARBAPENEM".to_owned(),
                    value_kind: crate::ingest::ExcelValueKind::String,
                    is_formula: false,
                    merged: false,
                },
                file_path: excel_path,
            },
        ]
    }
}

impl VendorAdapter for MockAdapter {
    fn name(&self) -> &str {
        "mock"
    }

    fn supported_kinds(&self) -> &[SourceKind] {
        MOCK_KINDS
    }

    fn read_facts(&self, path: &Path) -> Result<Vec<UnifiedFact>, VendorError> {
        if !path.exists() {
            return Err(VendorError::InputNotFound {
                path: path.to_path_buf(),
            });
        }
        if path.is_file() && SourceKind::from_path(path).is_none() {
            return Err(VendorError::UnsupportedInput {
                path: path.to_path_buf(),
            });
        }
        Ok(Self::sample_facts(path))
    }
}

macro_rules! not_implemented_adapter {
    ($name:ident, $display:literal) => {
        #[derive(Debug, Clone, Copy, Default)]
        pub struct $name;

        impl $name {
            pub fn new() -> Self {
                Self
            }
        }

        impl VendorAdapter for $name {
            fn name(&self) -> &str {
                $display
            }

            fn supported_kinds(&self) -> &[SourceKind] {
                SQL_KINDS
            }

            fn read_facts(&self, _path: &Path) -> Result<Vec<UnifiedFact>, VendorError> {
                Err(VendorError::NotImplemented {
                    vendor: $display.to_owned(),
                })
            }
        }
    };
}

// 未来 MySQL 厂商规则适配器占位；MVP 不引入 MySQL 驱动。
not_implemented_adapter!(MySqlAdapter, "mysql");
// 未来 T-SQL / SQL Server 厂商规则适配器占位；MVP 不连接数据库。
not_implemented_adapter!(TsSqlAdapter, "tsql");
// 未来达梦厂商规则适配器占位；MVP 不引入达梦驱动。
not_implemented_adapter!(DamengAdapter, "dameng");
// 未来 Oracle 厂商规则适配器占位；MVP 不引入 Oracle 驱动。
not_implemented_adapter!(OracleAdapter, "oracle");

/// 根据 CLI 的 `--vendor` 名称选择适配器。
///
/// 只有 `mock` 可以在 MVP 中实例化；其它名称明确返回未实现错误，避免用户
/// 误以为已经建立了生产连接。
pub fn adapter_for(name: &str) -> Result<Box<dyn VendorAdapter>, VendorError> {
    match name.trim().to_ascii_lowercase().as_str() {
        "mock" => Ok(Box::new(MockAdapter::new())),
        "mysql" => Err(VendorError::NotImplemented {
            vendor: "mysql".to_owned(),
        }),
        "tsql" | "sqlserver" | "sql-server" => Err(VendorError::NotImplemented {
            vendor: "tsql".to_owned(),
        }),
        "dameng" | "dm" => Err(VendorError::NotImplemented {
            vendor: "dameng".to_owned(),
        }),
        "oracle" => Err(VendorError::NotImplemented {
            vendor: "oracle".to_owned(),
        }),
        other => Err(VendorError::NotImplemented {
            vendor: other.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_returns_five_stable_facts() {
        let facts = MockAdapter::new()
            .read_facts(Path::new("fixtures/sample.sql"))
            .expect("sample path should be accepted in the repository");
        assert_eq!(facts.len(), 5);
        assert_eq!(facts[0].source_anchor().source_kind, SourceKind::Sql);
        assert_eq!(facts[2].source_anchor().source_kind, SourceKind::Config);
        assert_eq!(facts[4].source_anchor().source_kind, SourceKind::Excel);
    }

    #[test]
    fn unknown_vendor_is_explicitly_rejected() {
        let error = match adapter_for("oracle") {
            Ok(_) => panic!("oracle is not part of the MVP"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("尚未在 MVP 实现"));
    }
}
