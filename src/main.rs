//! antibi-rule-dsl-distiller
//!
//! 把现网 HIS / 合理用药系统中硬编码的抗菌药物规则反向蒸馏为
//! 受限、可审计、可版本化的 DSL 资产。
//!
//! ## CLI 主线（T26 · 6 条子命令 + 统一退出码）
//!
//! | 子命令    | 退出码（0=ok / 1=输入 / 2=校验 / 3=解析 / 4=IO / 5=内部） |
//! |-----------|----------------------------------------------------------|
//! | distill   | 0 / 1 / 4                                                 |
//! | validate  | 0 / 2 / 3 / 4                                              |
//! | replay    | 0 / 3 / 4                                                  |
//! | diff      | 0 / 3 / 4                                                  |
//! | sign-off  | 0 / 2 / 4                                                  |
//! | verify    | 0 / 2 / 4                                                  |
//!
//! 任意阶段错误立即返回对应退出码；`--log-dir` 落 CLI 日志；stdout 仅打印
//! 关键路径与退出码，stderr 打印错误与诊断信息。
//!
//! ## T28 stdout 模式（顶层 `--json` / `--quiet`）
//!
//! - `--quiet`：stdout 完全静默，仅返回退出码；
//! - `--json`：stdout 仅打印 JSON（短摘要 JSON ≤ 1 KiB 时直接打印；超
//!   出则落 `<out-dir>/stdout.json`）；
//! - 默认（human-readable）：stdout 打印关键路径与计数，详细 JSON /
//!   Markdown 落 `--out-dir/<file>`。

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Arg, ArgAction, ArgMatches, Command};

use antibi_rule_dsl_distiller::audit::{verify_zip, write_signoff_pair, SignOffDraft, VerifyOutcome};
use antibi_rule_dsl_distiller::cli::{
    config as cli_config, diff_cmd, emit_skeletons, exit as exit_mod, replay_cmd, validate_cmd,
    CliLog, Config,
};
use antibi_rule_dsl_distiller::ingest::{SourceAnchor, SourceKind};
use antibi_rule_dsl_distiller::output::{
    write_skeleton_evidence_mds, write_skeleton_natural_mds, StdoutMode,
};

const PKG_NAME: &str = env!("CARGO_PKG_NAME");
const PKG_VERSION: &str = env!("CARGO_PKG_VERSION");
const PKG_DESCRIPTION: &str = env!("CARGO_PKG_DESCRIPTION");

fn main() -> ExitCode {
    let matches = build_cli().get_matches();

    if matches.get_flag("version") {
        if !matches.get_flag("quiet") {
            println!("{} {}", PKG_NAME, PKG_VERSION);
            println!("{}", PKG_DESCRIPTION);
        }
        return ExitCode::SUCCESS;
    }

    let log_dir = resolve_log_dir(&matches).map(PathBuf::from);
    let mut log = CliLog::new(log_dir.as_deref());
    let stdout_mode = StdoutMode::from_flags(
        matches.get_flag("json"),
        matches.get_flag("quiet"),
    );
    log.info(&format!("stdout 模式：{stdout_mode:?}"));

    // T29：CLI 启动时加载 --config，缺省回落 config.toml.default
    let config = load_runtime_config(&matches, &mut log);
    log.info(&format!(
        "config 加载：strictness={} sm3_engine={:?} keywords={}",
        config.strictness,
        config.sm3_engine,
        config.keywords.len()
    ));

    let exit_code = match matches.subcommand() {
        Some(("distill", sub)) => cmd_distill(sub, &mut log, stdout_mode, &config),
        Some(("validate", sub)) => cmd_validate(sub, &mut log, stdout_mode, &config),
        Some(("replay", sub)) => cmd_replay(sub, &mut log, stdout_mode),
        Some(("diff", sub)) => cmd_diff(sub, &mut log, stdout_mode),
        Some(("sign-off", sub)) => cmd_signoff(sub, &mut log, stdout_mode),
        Some(("verify", sub)) => cmd_verify(sub, &mut log, stdout_mode),
        _ => {
            if stdout_mode.allows_stdout() {
                eprintln!(
                    "antibi-rule-dsl-distiller {PKG_VERSION}（{PKG_DESCRIPTION}）"
                );
                eprintln!("已实现 6 条子命令：distill / validate / replay / diff / sign-off / verify");
                eprintln!("使用 --help 查看子命令清单。");
            }
            exit_mod::EXIT_OK
        }
    };

    log.info(&format!(
        "子命令退出码：{}（{}）",
        exit_code,
        exit_mod::label_zh(exit_code)
    ));
    exit_mod::exit_code(exit_code)
}

/// T29：根据 `--config <PATH>` 加载配置；缺省 / 加载失败回落 [`Config::default`]。
///
/// 故意不 panic：CLI 主线希望「缺配置」不是 fatal。
fn load_runtime_config(matches: &ArgMatches, log: &mut CliLog) -> Config {
    // 优先顶层 --config；其次子命令 --config
    let config_path = matches
        .get_one::<String>("config")
        .cloned()
        .or_else(|| {
            matches
                .subcommand()
                .and_then(|(_, sub)| sub.get_one::<String>("config").cloned())
        });

    match config_path.as_deref() {
        Some(p) => match Config::load(std::path::Path::new(p)) {
            Ok(cfg) => {
                log.info(&format!("config 已加载：{p}"));
                cfg
            }
            Err(e) => {
                log.info(&format!(
                    "config 加载失败 {p}：{e}；回落默认配置"
                ));
                Config::default()
            }
        },
        None => {
            // 缺省尝试 ./config.toml.default
            let default_path = std::path::Path::new(cli_config::CONFIG_FILE_NAME);
            match Config::load(default_path) {
                Ok(cfg) => {
                    log.info(&format!(
                        "config 缺省回落：{}（strictness={}）",
                        default_path.display(),
                        cfg.strictness
                    ));
                    cfg
                }
                Err(e) => {
                    log.info(&format!(
                        "config 缺省回落失败：{e}；使用 Config::default()"
                    ));
                    Config::default()
                }
            }
        }
    }
}

/// 构建 clap 命令树（6 条子命令 + 共享 `--log-dir` + `--config` + T28 全局 `--json`/`--quiet`）。
fn build_cli() -> Command {
    Command::new(PKG_NAME)
        .disable_version_flag(true)
        .version(PKG_VERSION)
        .about(PKG_DESCRIPTION)
        .arg(
            Arg::new("version")
                .long("version")
                .help("打印版本信息并退出")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("config")
                .long("config")
                .value_name("PATH")
                .help("配置文件路径（T29：缺省回落 ./config.toml.default）"),
        )
        .arg(
            Arg::new("log-dir")
                .long("log-dir")
                .value_name("DIR")
                .help("CLI 日志目录（落 log.txt；不指定则仅 stderr）"),
        )
        .arg(
            Arg::new("json")
                .long("json")
                .help("stdout 仅打印 JSON（T28）；超过 1 KiB 自动落 <out-dir>/stdout.json")
                .action(ArgAction::SetTrue),
        )
        .arg(
            Arg::new("quiet")
                .long("quiet")
                .help("stdout 完全静默，仅返回退出码（T28）；优先级高于 --json")
                .action(ArgAction::SetTrue),
        )
        .subcommand(build_distill_cmd())
        .subcommand(build_validate_cmd())
        .subcommand(build_replay_cmd())
        .subcommand(build_diff_cmd())
        .subcommand(build_signoff_cmd())
        .subcommand(build_verify_cmd())
}

fn shared_common_args(cmd: Command) -> Command {
    cmd.arg(
        Arg::new("config")
            .long("config")
            .value_name("PATH")
            .help("配置文件路径（MVP 仅记录到日志；config.toml 解析留 T29）"),
    )
    .arg(
        Arg::new("log-dir")
            .long("log-dir")
            .value_name("DIR")
            .help("CLI 日志目录（落 log.txt；不指定则仅 stderr）"),
    )
}

fn build_distill_cmd() -> Command {
    shared_common_args(
        Command::new("distill")
            .about("反向蒸馏硬编码抗菌药物规则为受限 DSL 骨架（输入目录 → 输出目录）")
            .arg(
                Arg::new("input-dir")
                    .long("input-dir")
                    .short('i')
                    .value_name("DIR")
                    .required(true)
                    .help("输入目录（含 .sql / .py / .js / .xlsx 脱敏 fixture）"),
            )
            .arg(
                Arg::new("out-dir")
                    .long("out-dir")
                    .short('o')
                    .value_name("DIR")
                    .required(true)
                    .help("输出目录（落 skeletons.json + unmapped.json + meta.json）"),
            )
            .arg(
                Arg::new("operator")
                    .long("operator")
                    .value_name("NAME")
                    .help("操作者姓名（写入 ReportMeta.operator）"),
            )
            .arg(
                Arg::new("explain")
                    .long("explain")
                    .help("为每条可渲染骨架额外落 <skeleton_id>.natural.md 与 .evidence.md（T27/T35）")
                    .action(ArgAction::SetTrue),
            )
            .arg(
                Arg::new("vendor")
                    .long("vendor")
                    .value_name("NAME")
                    .help("规则来源适配器（MVP 仅支持 mock；mysql / tsql / dameng / oracle 预留）"),
            ),
    )
}

fn build_validate_cmd() -> Command {
    shared_common_args(
        Command::new("validate")
            .about("对单条 DSL 文件跑四道校验（parse / type / time / evidence），落 report.json")
            .arg(
                Arg::new("dsl")
                    .long("dsl")
                    .value_name("PATH")
                    .required(true)
                    .help("待校验 DSL 文件路径"),
            )
            .arg(
                Arg::new("out-dir")
                    .long("out-dir")
                    .short('o')
                    .value_name("DIR")
                    .required(true)
                    .help("输出目录（落 report.json）"),
            ),
    )
}

fn build_replay_cmd() -> Command {
    shared_common_args(
        Command::new("replay")
            .about("在合成事件上跑 OriginalRunner + DslRunner + NaiveBaseline 三方对比，落 report.json + report.md")
            .arg(
                Arg::new("events")
                    .long("events")
                    .value_name("PATH")
                    .required(true)
                    .help("合成事件 JSON 文件路径（如 fixtures/replay/events_200.json）"),
            )
            .arg(
                Arg::new("skeletons")
                    .long("skeletons")
                    .value_name("PATH")
                    .required(true)
                    .help("distill 阶段产出的 skeletons.json"),
            )
            .arg(
                Arg::new("rules")
                    .long("rules")
                    .value_name("DIR")
                    .required(true)
                    .help("含若干 .dsl 文件的目录"),
            )
            .arg(
                Arg::new("out-dir")
                    .long("out-dir")
                    .short('o')
                    .value_name("DIR")
                    .required(true)
                    .help("输出目录（落 report.json + report.md）"),
            ),
    )
}

fn build_diff_cmd() -> Command {
    shared_common_args(
        Command::new("diff")
            .about("对单条 DSL 与对应骨架渲染 unified diff，落 <rule_id>.diff")
            .arg(
                Arg::new("skeletons")
                    .long("skeletons")
                    .value_name("PATH")
                    .required(true)
                    .help("distill 阶段产出的 skeletons.json"),
            )
            .arg(
                Arg::new("dsl")
                    .long("dsl")
                    .value_name("PATH")
                    .required(true)
                    .help("单条 DSL 文件路径"),
            )
            .arg(
                Arg::new("out-dir")
                    .long("out-dir")
                    .short('o')
                    .value_name("DIR")
                    .required(true)
                    .help("输出目录（落 <rule_id>.diff）"),
            ),
    )
}

fn build_signoff_cmd() -> Command {
    shared_common_args(
        Command::new("sign-off")
            .about("生成信息科工程师与临床药师双签核草稿（Markdown + PDF）")
            .arg(
                Arg::new("rule-id")
                    .long("rule-id")
                    .value_name("ID")
                    .required(true)
                    .help("规则 ID"),
            )
            .arg(
                Arg::new("dsl-sm3")
                    .long("dsl-sm3")
                    .value_name("HEX")
                    .required(true)
                    .help("DSL 文件的 64 位 SM3 指纹"),
            )
            .arg(
                Arg::new("summary")
                    .long("summary")
                    .value_name("TEXT")
                    .required(true)
                    .help("供人工复核的规则说明，不输出诊断或治疗建议"),
            )
            .arg(
                Arg::new("out-dir")
                    .long("out-dir")
                    .short('o')
                    .value_name("DIR")
                    .required(true)
                    .help("输出目录（draft.md + draft.pdf）"),
            )
            .arg(
                Arg::new("source-file")
                    .long("source-file")
                    .value_name("PATH")
                    .help("可选来源文件路径，用于来源坐标留痕"),
            )
            .arg(
                Arg::new("source-line")
                    .long("source-line")
                    .value_name("N")
                    .default_value("1")
                    .value_parser(clap::value_parser!(u32))
                    .help("来源行号（1-based）"),
            )
            .arg(
                Arg::new("source-col")
                    .long("source-col")
                    .value_name("N")
                    .default_value("1")
                    .value_parser(clap::value_parser!(u32))
                    .help("来源列号（1-based）"),
            ),
    )
}

fn build_verify_cmd() -> Command {
    shared_common_args(
        Command::new("verify")
            .about("重算飞检 ZIP 的字节级 SHA-256 + manifest SM3（不修改文件）")
            .arg(
                Arg::new("zip")
                    .long("zip")
                    .short('z')
                    .value_name("PATH")
                    .required(true)
                    .help("antibi-rule-<date>.zip 路径"),
            ),
    )
}

// =============================================================================
// 6 条子命令的具体实现（仅做参数解析 + 错误映射；业务逻辑在各 cmd 模块）
// =============================================================================

fn cmd_distill(sub: &ArgMatches, log: &mut CliLog, stdout_mode: StdoutMode, _config: &Config) -> u8 {
    let input_dir = PathBuf::from(sub.get_one::<String>("input-dir").expect("--input-dir 必填"));
    let out_dir = PathBuf::from(sub.get_one::<String>("out-dir").expect("--out-dir 必填"));
    let operator = sub.get_one::<String>("operator").map(|s| s.as_str());
    let explain = sub.get_flag("explain");
    if let Some(vendor_name) = sub.get_one::<String>("vendor") {
        match antibi_rule_dsl_distiller::vendor::adapter_for(vendor_name) {
            Ok(adapter) => {
                log.info(&format!(
                    "vendor 适配器：{}，支持来源：{:?}（MVP 走离线 fixture）",
                    adapter.name(),
                    adapter.supported_kinds()
                ));
            }
            Err(error) => {
                if stdout_mode.allows_stdout() {
                    eprintln!("distill 失败：{error}");
                }
                return exit_mod::EXIT_INPUT_ERROR;
            }
        }
    }
    log_config(sub, log);
    log.info(&format!(
        "distill 开始：input_dir={} out_dir={} explain={}",
        input_dir.display(),
        out_dir.display(),
        explain
    ));

    match emit_skeletons::run(&input_dir, &out_dir, operator) {
        Ok(report) => {
            log.info(&format!(
                "distill 完成：fact={} skeleton={} unmapped={}",
                report.summary.fact_count,
                report.summary.skeleton_count,
                report.summary.unmapped_count
            ));

            // T28：stdout 输出策略（--quiet 静默 / --json 仅 JSON / 默认 human-readable）
            print_distill_summary(&report, &out_dir, stdout_mode);

            // meta.json 同时落 out_dir，便于审计一眼看到
            match serde_json::to_string_pretty(&report.meta) {
                Ok(s) => {
                    if let Err(e) = std::fs::write(out_dir.join("meta.json"), s) {
                        eprintln!("写入 meta.json 失败: {e}");
                        return exit_mod::EXIT_IO_ERROR;
                    }
                }
                Err(e) => {
                    eprintln!("序列化 meta.json 失败: {e}");
                    return exit_mod::EXIT_INTERNAL_ERROR;
                }
            }
            // --explain：为每条可渲染骨架同时写出自然语言说明与证据矩阵。
            if explain {
                let natural_paths = match write_skeleton_natural_mds(&report.skeletons, &out_dir) {
                    Ok(paths) => paths,
                    Err(e) => {
                        eprintln!("--explain 自然语言说明落盘失败：{e}");
                        return exit_mod::EXIT_IO_ERROR;
                    }
                };
                let evidence_paths =
                    match write_skeleton_evidence_mds(&report.skeletons, &out_dir) {
                        Ok(paths) => paths,
                        Err(e) => {
                            eprintln!("--explain 证据矩阵落盘失败：{e}");
                            return exit_mod::EXIT_IO_ERROR;
                        }
                    };
                log.info(&format!(
                    "--explain：写出 {} 份自然语言说明与 {} 份证据矩阵至 {}",
                    natural_paths.len(),
                    evidence_paths.len(),
                    out_dir.display()
                ));
                if stdout_mode.allows_stdout() {
                    println!(
                        "--explain：写出 {} 份自然语言说明与 {} 份证据矩阵",
                        natural_paths.len(),
                        evidence_paths.len()
                    );
                }
            }
            exit_mod::EXIT_OK
        }
        Err(e) => {
            if stdout_mode.allows_stdout() {
                eprintln!("distill 失败：{e}");
            }
            classify_emit_error(&e)
        }
    }
}

/// T28 step 3：按 stdout_mode 决定 distill 完成行的打印形态。
///
/// - `Quiet`：完全静默；
/// - `JsonOnly`：stdout 仅打印 skeleton_report.json（含 schema 字段）；
///   超过 1 KiB 自动落 `<out-dir>/stdout.json`；
/// - `HumanReadable`（默认）：打印一行人类可读中文摘要 + 关键路径。
fn print_distill_summary(
    report: &antibi_rule_dsl_distiller::cli::emit_skeletons::SkeletonReport,
    out_dir: &std::path::Path,
    stdout_mode: StdoutMode,
) {
    if !stdout_mode.allows_stdout() {
        return;
    }
    if matches!(stdout_mode, StdoutMode::JsonOnly) {
        let wrapped = antibi_rule_dsl_distiller::output::SkeletonReport::from_emit(report.clone());
        match antibi_rule_dsl_distiller::output::to_pretty_json(&wrapped) {
            Ok(json) => {
                if antibi_rule_dsl_distiller::output::should_print_to_stdout(&json) {
                    println!("{json}");
                } else {
                    // 超过 1 KiB → 落 <out-dir>/stdout.json
                    let path = out_dir.join("stdout.json");
                    if let Err(e) = std::fs::write(&path, &json) {
                        eprintln!("写入 stdout.json 失败: {e}");
                    } else {
                        eprintln!("distill JSON 超 1 KiB，已落盘: {}", path.display());
                    }
                }
            }
            Err(e) => {
                eprintln!("序列化 skeleton_report 失败: {e}");
            }
        }
        return;
    }
    println!(
        "distill 完成：fact={} skeleton={} unmapped={}",
        report.summary.fact_count,
        report.summary.skeleton_count,
        report.summary.unmapped_count
    );
}

fn classify_emit_error(e: &antibi_rule_dsl_distiller::cli::emit_skeletons::EmitError) -> u8 {
    use antibi_rule_dsl_distiller::cli::emit_skeletons::EmitError as E;
    match e {
        E::IoDir { .. } | E::MkdirOut { .. } | E::WriteFile { .. } => exit_mod::EXIT_IO_ERROR,
        E::Serialize { .. } => exit_mod::EXIT_INTERNAL_ERROR,
        E::Ingest(_) => exit_mod::EXIT_INPUT_ERROR,
    }
}

fn cmd_validate(sub: &ArgMatches, log: &mut CliLog, stdout_mode: StdoutMode, config: &Config) -> u8 {
    let dsl_path = PathBuf::from(sub.get_one::<String>("dsl").expect("--dsl 必填"));
    let out_dir = PathBuf::from(sub.get_one::<String>("out-dir").expect("--out-dir 必填"));
    log_config(sub, log);

    match validate_cmd::run(&dsl_path, &out_dir, log, config.strictness) {
        Ok((code, report_path)) => {
            if stdout_mode.allows_stdout() {
                println!("validate 完成：exit={} report={}", code, report_path.display());
            }
            code
        }
        Err(e) => {
            if stdout_mode.allows_stdout() {
                eprintln!("validate 失败：{e}");
            }
            match e {
                validate_cmd::ValidateCmdError::Validate(_) => exit_mod::EXIT_IO_ERROR,
                validate_cmd::ValidateCmdError::MkdirOut { .. }
                | validate_cmd::ValidateCmdError::Write { .. } => exit_mod::EXIT_IO_ERROR,
                validate_cmd::ValidateCmdError::Serialize(_) => exit_mod::EXIT_INTERNAL_ERROR,
            }
        }
    }
}

fn cmd_replay(sub: &ArgMatches, log: &mut CliLog, stdout_mode: StdoutMode) -> u8 {
    let events = PathBuf::from(sub.get_one::<String>("events").expect("--events 必填"));
    let skeletons = PathBuf::from(sub.get_one::<String>("skeletons").expect("--skeletons 必填"));
    let rules = PathBuf::from(sub.get_one::<String>("rules").expect("--rules 必填"));
    let out_dir = PathBuf::from(sub.get_one::<String>("out-dir").expect("--out-dir 必填"));
    log_config(sub, log);

    match replay_cmd::run(&events, &skeletons, &rules, &out_dir, log) {
        Ok((code, report)) => {
            if stdout_mode.allows_stdout() {
                println!("replay 完成：exit={} report={}", code, report.display());
            }
            code
        }
        Err(e) => {
            if stdout_mode.allows_stdout() {
                eprintln!("replay 失败：{e}");
            }
            match e {
                replay_cmd::ReplayCmdError::ReadSkeletons { .. }
                | replay_cmd::ReplayCmdError::ReadEvents { .. }
                | replay_cmd::ReplayCmdError::ReadRulesDir { .. }
                | replay_cmd::ReplayCmdError::ReadDsl { .. }
                | replay_cmd::ReplayCmdError::MkdirOut { .. }
                | replay_cmd::ReplayCmdError::Write { .. } => exit_mod::EXIT_IO_ERROR,
                replay_cmd::ReplayCmdError::ParseSkeletons { .. }
                | replay_cmd::ReplayCmdError::ParseEvents { .. }
                | replay_cmd::ReplayCmdError::DslParse { .. }
                | replay_cmd::ReplayCmdError::Compile(_) => exit_mod::EXIT_PARSE_FAILED,
            }
        }
    }
}

fn cmd_diff(sub: &ArgMatches, log: &mut CliLog, stdout_mode: StdoutMode) -> u8 {
    let skeletons = PathBuf::from(sub.get_one::<String>("skeletons").expect("--skeletons 必填"));
    let dsl = PathBuf::from(sub.get_one::<String>("dsl").expect("--dsl 必填"));
    let out_dir = PathBuf::from(sub.get_one::<String>("out-dir").expect("--out-dir 必填"));
    log_config(sub, log);

    match diff_cmd::run(&skeletons, &dsl, &out_dir, log) {
        Ok((code, primary)) => {
            if stdout_mode.allows_stdout() {
                println!("diff 完成：exit={} primary={}", code, primary.display());
            }
            code
        }
        Err(e) => {
            if stdout_mode.allows_stdout() {
                eprintln!("diff 失败：{e}");
            }
            match e {
                diff_cmd::DiffCmdError::ReadSkeletons { .. }
                | diff_cmd::DiffCmdError::ReadDsl { .. }
                | diff_cmd::DiffCmdError::MkdirOut { .. } => exit_mod::EXIT_IO_ERROR,
                diff_cmd::DiffCmdError::ParseSkeletons { .. }
                | diff_cmd::DiffCmdError::DslParse { .. }
                | diff_cmd::DiffCmdError::NoMatchingSkeleton { .. } => exit_mod::EXIT_PARSE_FAILED,
                diff_cmd::DiffCmdError::Diff(_) => exit_mod::EXIT_IO_ERROR,
            }
        }
    }
}

fn cmd_signoff(sub: &ArgMatches, log: &mut CliLog, stdout_mode: StdoutMode) -> u8 {
    let rule_id = sub
        .get_one::<String>("rule-id")
        .expect("--rule-id 必填")
        .to_owned();
    let dsl_sm3 = sub
        .get_one::<String>("dsl-sm3")
        .expect("--dsl-sm3 必填")
        .to_owned();
    let summary = sub
        .get_one::<String>("summary")
        .expect("--summary 必填")
        .to_owned();
    let out_dir = PathBuf::from(sub.get_one::<String>("out-dir").expect("--out-dir 必填"));
    log_config(sub, log);

    let source_anchors = sub.get_one::<String>("source-file").map(|raw| {
        let path = PathBuf::from(raw);
        SourceAnchor {
            source_kind: SourceKind::from_path(&path).unwrap_or(SourceKind::Sql),
            file_path: path,
            line: *sub.get_one::<u32>("source-line").unwrap_or(&1),
            col: *sub.get_one::<u32>("source-col").unwrap_or(&1),
            sheet: None,
            raw_text: String::new(),
        }
    });
    let draft = SignOffDraft::new(rule_id, dsl_sm3, summary, source_anchors.into_iter().collect());
    let markdown_path = out_dir.join("draft.md");
    let pdf_path = out_dir.join("draft.pdf");

    match write_signoff_pair(&draft, &markdown_path, &pdf_path) {
        Ok(()) => {
            if stdout_mode.allows_stdout() {
                println!(
                    "sign-off 完成：{} + {}（空白双签核草稿）",
                    markdown_path.display(),
                    pdf_path.display()
                );
            }
            exit_mod::EXIT_OK
        }
        Err(error) => {
            if stdout_mode.allows_stdout() {
                eprintln!("sign-off 失败：{error}");
            }
            exit_mod::EXIT_VALIDATION_FAILED
        }
    }
}

fn cmd_verify(sub: &ArgMatches, log: &mut CliLog, stdout_mode: StdoutMode) -> u8 {
    let zip_path = PathBuf::from(sub.get_one::<String>("zip").expect("--zip 必填"));
    log_config(sub, log);

    match verify_zip(&zip_path) {
        Ok(VerifyOutcome::Ok {
            bundle_sha256,
            entry_count,
            dsl_files_in_zip,
        }) => {
            if stdout_mode.allows_stdout() {
                println!(
                    "verify 通过：{bundle_sha256}（manifest 条目 {entry_count}，ZIP 内 dsl/ 文件 {dsl_files_in_zip}）"
                );
            }
            exit_mod::EXIT_OK
        }
        Ok(outcome) => {
            if stdout_mode.allows_stdout() {
                eprintln!("verify 失败：{}", outcome.label_zh());
                match &outcome {
                    VerifyOutcome::Sha256Mismatch { entry_names, .. } => {
                        eprintln!("ZIP 内条目（按字典序）:");
                        for name in entry_names {
                            eprintln!("  - {name}");
                        }
                    }
                    VerifyOutcome::FileMissing {
                        rule_id,
                        expected_zip_path,
                        declared_dsl_path,
                    } => {
                        eprintln!("缺失 rule_id={rule_id} 期望 {expected_zip_path}（manifest 声明 {declared_dsl_path}）");
                    }
                    VerifyOutcome::ManifestSm3Mismatch {
                        rule_id,
                        actual_sm3,
                        declared_sm3,
                        declared_dsl_path,
                    } => {
                        eprintln!("rule_id={rule_id}（{declared_dsl_path}）字节级 SM3 不匹配");
                        eprintln!("  manifest 声明: {declared_sm3}");
                        eprintln!("  ZIP 内实际:    {actual_sm3}");
                    }
                    _ => {}
                }
            }
            exit_mod::EXIT_VALIDATION_FAILED
        }
        Err(err) => {
            if stdout_mode.allows_stdout() {
                eprintln!("verify 失败：{err}");
            }
            exit_mod::EXIT_VALIDATION_FAILED
        }
    }
}

/// 记录 --config 参数到日志（仅记录，不真正读 config.toml，留 T29）。
fn log_config(sub: &ArgMatches, log: &mut CliLog) {
    if let Some(cfg) = sub.get_one::<String>("config") {
        log.info(&format!("--config={cfg}（MVP 仅记录，留 T29 接入）"));
    }
}

/// 解析 `--log-dir`：优先取子命令级，缺省回落顶层。
/// 同时支持 `--log-dir X distill ...` 与 `distill --log-dir X ...` 两种形态。
fn resolve_log_dir(matches: &ArgMatches) -> Option<String> {
    if let Some((_, sub)) = matches.subcommand() {
        if let Some(v) = sub.get_one::<String>("log-dir") {
            return Some(v.clone());
        }
    }
    matches.get_one::<String>("log-dir").cloned()
}