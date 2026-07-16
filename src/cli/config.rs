//! 配置层（T29 · M-6 产品化收口第一段）。
//!
//! 提供 `--config <path>` 接入与回落默认 `config.toml.default` 的能力；
//! 三档严格度（loose / default / strict）控制 DSL 四道校验的执行范围。
//!
//! ## 硬约束（与 CLAUDE.md T29 一致）
//!
//! - 仅引入 [`toml`] 与 [`serde`] 两个解析依赖；**不**引入 env 解析、
//!   **不**读取系统环境变量以外的真实密钥；
//! - `Config::load(path)` 找不到文件时回落 [`Config::default`]，**不 panic**；
//! - `Config::save_default(path)` 仅供 CLI `--init-config` 一次性写盘；
//! - `Strictness::Strict` 模式下 [`check_evidence`] 要求 evidence 字段
//!   全部 trim 后非空；
//! - **禁止**把任何密钥 / 真实 IP / 真实路径写入 config.toml；
//! - 与 `dsl::KEYWORDS` 共享关键字白名单（≤20），强约束由编译期
//!   `const _: () = assert!(KEYWORDS.len() <= 20);` 守护。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::dsl::KEYWORDS;

/// 三档严格度档位（T29 step 4）。
///
/// - `Loose`：仅校验语法 + 时间窗；
/// - `Default`：在 `Loose` 基础上加枚举白名单校验；
/// - `Strict`：在 `Default` 基础上加 evidence 引用完整性（非空 + 必填）。
///
/// 三档与 `dsl::validate_file` 的四道校验（parse / type / time / evidence）
/// 映射关系如下：
///
/// | 档位     | parse | type | time | evidence 非空 | evidence 必填 |
/// |----------|-------|------|------|---------------|----------------|
/// | Loose    | ✅    | ❌   | ✅   | ❌            | ❌             |
/// | Default  | ✅    | ✅   | ✅   | ❌            | ❌             |
/// | Strict   | ✅    | ✅   | ✅   | ✅            | ✅             |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Strictness {
    Loose,
    Default,
    Strict,
}

impl Default for Strictness {
    fn default() -> Self {
        Strictness::Default
    }
}

impl Strictness {
    /// 在 `Strict` 档位下要求 evidence 字段全部 trim 后非空。
    pub fn enforce_evidence_non_empty(self) -> bool {
        matches!(self, Strictness::Strict)
    }

    /// 在 `Default` / `Strict` 档位下执行枚举白名单校验。
    pub fn enforce_type_check(self) -> bool {
        matches!(self, Strictness::Default | Strictness::Strict)
    }

    pub fn as_snake(&self) -> &'static str {
        match self {
            Strictness::Loose => "loose",
            Strictness::Default => "default",
            Strictness::Strict => "strict",
        }
    }
}

impl std::fmt::Display for Strictness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_snake())
    }
}

impl std::str::FromStr for Strictness {
    type Err = ConfigError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "loose" => Ok(Strictness::Loose),
            "default" | "" => Ok(Strictness::Default),
            "strict" => Ok(Strictness::Strict),
            other => Err(ConfigError::UnknownStrictness {
                value: other.to_string(),
            }),
        }
    }
}

/// SM3 引擎默认值（与 [`crate::audit::sm3_manifest`] 保持一致）。
///
/// MVP 阶段只支持 `Builtin`；`Vendor` 留待未来 HIS 厂商 SDK 接入。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sm3Engine {
    Builtin,
}

impl Default for Sm3Engine {
    fn default() -> Self {
        Sm3Engine::Builtin
    }
}

/// 完整配置（与 config.toml.default 一一对应）。
///
/// 字段含义详见 [`Config::default`]；`#[serde(default)]` 保证
/// 缺字段时不报错，按默认值回落。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_strictness")]
    pub strictness: Strictness,

    #[serde(default = "default_sm3_engine")]
    pub sm3_engine: Sm3Engine,

    #[serde(default = "default_input_dir")]
    pub input_dir: PathBuf,

    #[serde(default = "default_output_dir")]
    pub output_dir: PathBuf,

    #[serde(default = "default_benchmark_event_threshold")]
    pub benchmark_event_threshold: usize,

    #[serde(default = "default_meta_operator")]
    pub meta_default_operator: String,

    /// 关键字白名单。**必须**与 [`KEYWORDS`] 长度一致（≤ 20）；CI grep
    /// 守护字面量与 `dsl/keywords.rs` 完全一致。
    #[serde(default = "default_keywords_clone")]
    pub keywords: Vec<String>,
}

fn default_strictness() -> Strictness {
    Strictness::Default
}

fn default_sm3_engine() -> Sm3Engine {
    Sm3Engine::Builtin
}

fn default_input_dir() -> PathBuf {
    PathBuf::from("./fixtures/sample")
}

fn default_output_dir() -> PathBuf {
    PathBuf::from("./out")
}

fn default_benchmark_event_threshold() -> usize {
    200
}

fn default_meta_operator() -> String {
    "unknown".to_string()
}

fn default_keywords_clone() -> Vec<String> {
    KEYWORDS.iter().map(|s| s.to_string()).collect()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            strictness: default_strictness(),
            sm3_engine: default_sm3_engine(),
            input_dir: default_input_dir(),
            output_dir: default_output_dir(),
            benchmark_event_threshold: default_benchmark_event_threshold(),
            meta_default_operator: default_meta_operator(),
            keywords: default_keywords_clone(),
        }
    }
}

impl Config {
    /// 默认严格度常量（供 CLI `--config` 缺省回落）。
    pub const DEFAULT_STRICTNESS: Strictness = Strictness::Default;

    /// 从 TOML 文件加载；找不到文件或文件为空时回落 [`Config::default`]。
    ///
    /// 故意**不** panic：CLI 主线希望「缺配置」不是 fatal，
    /// 而是 silently fallback 到内置默认。
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                if text.trim().is_empty() {
                    return Ok(Config::default());
                }
                let cfg: Config = toml::from_str(&text)?;
                cfg.validate()?;
                Ok(cfg)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Ok(Config::default())
            }
            Err(e) => Err(ConfigError::Io {
                path: path.to_path_buf(),
                source: e,
            }),
        }
    }

    /// 把当前 [`Config`] 序列化为 TOML 字符串，供 `--init-config` 一次性写盘。
    pub fn to_toml(&self) -> Result<String, ConfigError> {
        toml::to_string_pretty(self).map_err(ConfigError::Serialize)
    }

    /// 校验：关键字数 ≤ 20、与 [`KEYWORDS`] 字面量一致。
    fn validate(&self) -> Result<(), ConfigError> {
        if self.keywords.len() > KEYWORDS.len() {
            return Err(ConfigError::TooManyKeywords {
                count: self.keywords.len(),
                max: KEYWORDS.len(),
            });
        }
        for kw in &self.keywords {
            if !KEYWORDS.iter().any(|k| *k == kw.as_str()) {
                return Err(ConfigError::UnknownKeyword {
                    keyword: kw.clone(),
                });
            }
        }
        Ok(())
    }
}

/// 默认配置文件名（T29 step 2）。
pub const CONFIG_FILE_NAME: &str = "config.toml.default";

/// 默认严格度文档常量（中文一句话说明，便于 `--help` 与错误信息）。
pub const STRICTNESS_HELP_ZH: &str = "三档严格度：loose（仅语法 + 时间窗） / default（加枚举校验）/ strict（再加 evidence 完整性）";

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("读取配置文件 {path:?} 失败：{source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("TOML 解析失败：{0}")]
    Parse(#[from] toml::de::Error),

    #[error("TOML 序列化失败：{0}")]
    Serialize(#[from] toml::ser::Error),

    #[error("严格度档位 {value:?} 非法；仅允许 loose / default / strict")]
    UnknownStrictness { value: String },

    #[error("关键字白名单长度 {count} 超出 {max} 上限（T29 硬约束）")]
    TooManyKeywords { count: usize, max: usize },

    #[error("关键字白名单含未登记项 {keyword:?}；必须与 dsl::KEYWORDS 完全一致")]
    UnknownKeyword { keyword: String },
}

// =============================================================================
// 单元测试
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strictness_default_is_default_variant() {
        assert_eq!(Strictness::default(), Strictness::Default);
    }

    #[test]
    fn strictness_display_round_trip() {
        for s in [Strictness::Loose, Strictness::Default, Strictness::Strict] {
            assert_eq!(s.as_snake(), format!("{s}"));
        }
    }

    #[test]
    fn strictness_from_str_accepts_three_levels_and_empty() {
        assert_eq!("loose".parse::<Strictness>().unwrap(), Strictness::Loose);
        assert_eq!("default".parse::<Strictness>().unwrap(), Strictness::Default);
        assert_eq!("strict".parse::<Strictness>().unwrap(), Strictness::Strict);
        assert_eq!("".parse::<Strictness>().unwrap(), Strictness::Default);
        assert_eq!("  ".parse::<Strictness>().unwrap(), Strictness::Default);
        assert!("unknown".parse::<Strictness>().is_err());
    }

    #[test]
    fn strictness_enforce_flags_map_to_three_levels() {
        assert!(!Strictness::Loose.enforce_type_check());
        assert!(!Strictness::Loose.enforce_evidence_non_empty());
        assert!(Strictness::Default.enforce_type_check());
        assert!(!Strictness::Default.enforce_evidence_non_empty());
        assert!(Strictness::Strict.enforce_type_check());
        assert!(Strictness::Strict.enforce_evidence_non_empty());
    }

    #[test]
    fn config_default_has_strictness_default_and_keywords() {
        let cfg = Config::default();
        assert_eq!(cfg.strictness, Strictness::Default);
        assert_eq!(cfg.sm3_engine, Sm3Engine::Builtin);
        assert_eq!(cfg.keywords.len(), KEYWORDS.len());
        for kw in &cfg.keywords {
            assert!(KEYWORDS.iter().any(|k| *k == kw.as_str()));
        }
    }

    #[test]
    fn config_load_missing_file_falls_back_to_default() {
        let cfg = Config::load(Path::new("/tmp/__nonexistent__/config.toml")).unwrap();
        assert_eq!(cfg.strictness, Strictness::Default);
        assert_eq!(cfg.benchmark_event_threshold, 200);
    }

    #[test]
    fn config_load_empty_string_falls_back_to_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.toml");
        std::fs::write(&path, "").unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.strictness, Strictness::Default);
    }

    #[test]
    fn config_to_toml_round_trip() {
        let cfg = Config::default();
        let text = cfg.to_toml().unwrap();
        let parsed = Config::load(Path::new("/tmp/__definitely_not_exist__")) // 先用默认
            .unwrap();
        let parsed_from_text: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed_from_text.strictness, parsed.strictness);
        assert_eq!(parsed_from_text.keywords, parsed.keywords);
    }

    #[test]
    fn config_validate_rejects_too_many_keywords() {
        let mut cfg = Config::default();
        cfg.keywords.push("EXTRA".to_string());
        cfg.validate().unwrap_err();
    }

    #[test]
    fn config_validate_rejects_unknown_keyword() {
        let mut cfg = Config::default();
        cfg.keywords[0] = "totally_made_up_keyword".to_string();
        cfg.validate().unwrap_err();
    }

    #[test]
    fn config_partial_toml_falls_back_field_by_field() {
        // 只写 strictness = "strict"，其余字段全部 default
        let text = r#"strictness = "strict""#;
        let cfg: Config = toml::from_str(text).unwrap();
        assert_eq!(cfg.strictness, Strictness::Strict);
        assert_eq!(cfg.sm3_engine, Sm3Engine::Builtin);
        assert_eq!(cfg.benchmark_event_threshold, 200);
    }
}