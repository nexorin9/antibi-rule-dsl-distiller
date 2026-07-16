//! 回放（replay）模块。
//!
//! M-3 回放与 benchmark 段。本模块提供：
//! - `event::ReplayEvent` — 合成事件 IR（T17）
//! - `event_gen::generate_events` — 1,000+ 合成事件生成器，固定 seed 可复现
//! - `original_runner::OriginalRunner` — mock 原 SQL / if-else 执行器（T18）
//! - `dsl_runner::DslRunner` — DSL → 可执行谓词 + 分类（T19）
//! - `baseline::NaiveBaseline` — 朴素文本匹配对照（T20）
//! - `benchmark::run_benchmark` — 三档分类 + baseline 对比 + Markdown 报告（T21）
//! - `perf::measure` — 性能 P50/P95 + 确定性 hash（T34）
//!
//! 当前文件仅作为子模块的入口声明；具体实现分散到各文件，便于独立阅读。

pub mod event;
pub mod event_gen;
pub mod original_runner;
pub mod dsl_runner;
pub mod classify;
pub mod baseline;
pub mod benchmark;
pub mod perf;

pub use event::{ReplayEvent, EventKind};
pub use event_gen::{
    generate_events, write_events_json, generate_balanced_events, write_event_bundle,
    EventSetBundle,
    DEFAULT_HIT_RATIO, DEFAULT_DIFF_RATIO, DEFAULT_MISS_RATIO,
};
pub use classify::{Classification, ClassificationCounts};
pub use baseline::{
    NaiveBaseline, BaselineVerdict, BaselineCounts,
    DEFAULT_BASELINE_KEYWORDS, MICROBIOLOGY_LITERAL,
};