//! CLI 入口层（M-5 输出与 CLI 第一段 / T26 任务）。
//!
//! 注册全部 6 条 CLI 子命令对应的实现模块：
//! * `distill`  — 见 `emit_skeletons`（T11）
//! * `validate` — 见 `validate_cmd`（T26）
//! * `replay`   — 见 `replay_cmd`（T26）
//! * `diff`     — 见 `diff_cmd`（T26）
//! * `sign-off` — 见 `audit::sign_off`，由 `main.rs` 直接调用（T24）
//! * `verify`   — 见 `audit::verify`，由 `main.rs` 直接调用（T25）
//!
//! 统一退出码与中文错误信息由 `exit` 模块集中映射，避免散落。
//!
//! **硬约束**：所有子命令退出码 ∈ {0, 1, 2, 3, 4, 5}；不静默吞错；不在
//! 退出码 0 下掩盖业务失败。

pub mod config;
pub mod diff_cmd;
pub mod emit_skeletons;
pub mod exit;
pub mod replay_cmd;
pub mod validate_cmd;

// re-export 常用入口，便于 `use antibi_rule_dsl_distiller::cli::*;`
pub use config::{Config, ConfigError, Sm3Engine, Strictness, CONFIG_FILE_NAME, STRICTNESS_HELP_ZH};
pub use exit::{EXIT_INTERNAL_ERROR, EXIT_IO_ERROR, EXIT_OK, EXIT_PARSE_FAILED, EXIT_VALIDATION_FAILED};
pub use validate_cmd::CliLog;