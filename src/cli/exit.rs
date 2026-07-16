//! 统一退出码（M-5 输出与 CLI 第一段 / T26 任务）。
//!
//! 所有 CLI 子命令（distill / validate / replay / diff / sign-off / verify）
//! 在任意阶段失败时，**立即**返回对应退出码，**不静默**吞错。
//!
//! | 退出码 | 含义 | 触发场景（与 CLAUDE.md T26 step 2 一致） |
//! |--------|------|-------------------------------------------|
//! | 0 | ok  | 子命令正常完成；所有阶段成功。 |
//! | 1 | 输入错误 | 命令行参数缺失 / 非法（如缺 `--dsl` / 缺 `--out-dir`）；config.toml 不存在但未 `--config` 注入；事件文件缺字段等。 |
//! | 2 | 校验失败 | `validate` / `verify` 子命令发现 DSL 错误码或 ZIP 校验不一致。**业务级**失败。 |
//! | 3 | 解析失败 | peg 解析 / tree-sitter 解析 / Excel 解析阶段失败；含 `ParseFailure` 错误。 |
//! | 4 | I/O 错误 | 文件读 / 写 / 创建目录失败；权限拒绝；磁盘满等。 |
//! | 5 | 内部错误 | 编译期未捕捉的 panic 残留 / 未知错误类型 / 子模块 invariant 破坏。 |
//!
//! **重要边界**：禁止使用除 0..5 之外的退出码；禁止在退出码 0 下掩盖业务失败
//! （如 `validate` 失败仍返回 0）；禁止把所有错误都映射为 1（会掩盖业务级
//! 校验失败）。

use std::process::ExitCode;

/// 退出码常量（与上表一致）。
pub const EXIT_OK: u8 = 0;
pub const EXIT_INPUT_ERROR: u8 = 1;
pub const EXIT_VALIDATION_FAILED: u8 = 2;
pub const EXIT_PARSE_FAILED: u8 = 3;
pub const EXIT_IO_ERROR: u8 = 4;
pub const EXIT_INTERNAL_ERROR: u8 = 5;

/// 把数字退出码转 `std::process::ExitCode`（CLI 主线统一包装）。
///
/// 上限保护：超过 255 时 Rust `ExitCode::from(u8)` 会被截断；这里显式
/// 把 `> 5` 的值归一为 `EXIT_INTERNAL_ERROR`，避免越界。
pub fn exit_code(code: u8) -> ExitCode {
    let normalized = if code <= 5 { code } else { EXIT_INTERNAL_ERROR };
    ExitCode::from(normalized)
}

/// 退出码中文标签（用于 `eprintln!` 调试 / 文档化）。
pub fn label_zh(code: u8) -> &'static str {
    match code {
        EXIT_OK => "成功",
        EXIT_INPUT_ERROR => "输入错误",
        EXIT_VALIDATION_FAILED => "校验失败",
        EXIT_PARSE_FAILED => "解析失败",
        EXIT_IO_ERROR => "I/O 错误",
        EXIT_INTERNAL_ERROR => "内部错误",
        _ => "未知退出码（已归一为内部错误）",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_code_zero_succeeds() {
        let ec = exit_code(EXIT_OK);
        assert_eq!(ec, ExitCode::from(0));
    }

    #[test]
    fn exit_code_normalizes_out_of_range() {
        // 任何 > 5 的值都归一为 EXIT_INTERNAL_ERROR
        let ec = exit_code(99);
        assert_eq!(ec, ExitCode::from(EXIT_INTERNAL_ERROR));
    }

    #[test]
    fn label_zh_for_each_code() {
        assert_eq!(label_zh(0), "成功");
        assert_eq!(label_zh(1), "输入错误");
        assert_eq!(label_zh(2), "校验失败");
        assert_eq!(label_zh(3), "解析失败");
        assert_eq!(label_zh(4), "I/O 错误");
        assert_eq!(label_zh(5), "内部错误");
        assert!(label_zh(99).contains("归一"));
    }

    #[test]
    fn exit_codes_in_range_pass_through() {
        for c in 0u8..=5 {
            assert_eq!(exit_code(c), ExitCode::from(c));
        }
    }
}