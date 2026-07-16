//! 生成回放事件 fixture（events_1k.json / events_200.json）
//!
//! T17 步骤 5 要求把生成结果导出到 fixtures/replay/ 下作为离线 fixture。
//! 该 example 用固定 seed 跑 `generate_events`，把结果写到磁盘；
//! 上层测试（tests/event_gen.rs）只读不写，保证 fixture 稳定可复现。
//!
//! 运行方式：
//!   cargo run --example gen_replay_fixtures
//!
//! 覆盖产物：
//!   fixtures/replay/events_1k.json   — 1,000 条事件 + 元数据
//!   fixtures/replay/events_200.json  — 200 条事件子集（benchmark 默认）

use std::path::PathBuf;

use antibi_rule_dsl_distiller::replay::{
    generate_events, write_event_bundle, write_events_json,
};

const SEED_1K: u64 = 0xC0FFEE;
const SEED_200: u64 = 0xBEEFCAFE;

fn main() {
    let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("replay");

    // 1,000 条带元数据的事件包
    let events_1k = generate_events(1000, SEED_1K);
    let bundle_path = out_dir.join("events_1k.json");
    write_event_bundle(
        &events_1k,
        SEED_1K,
        "1000 条合成回放事件：hit≈60% / miss≈30% / differ≈10%；用于 benchmark 与 sanity check",
        &bundle_path,
    )
    .expect("write events_1k.json");
    println!("写入：{} ({} 条)", bundle_path.display(), events_1k.len());

    // 200 条事件（benchmark 默认子集）
    let events_200 = generate_events(200, SEED_200);
    let bundle_path_200 = out_dir.join("events_200.json");
    write_event_bundle(
        &events_200,
        SEED_200,
        "200 条事件子集：用于 baseline / benchmark P95 / unit tests 的快速回归",
        &bundle_path_200,
    )
    .expect("write events_200.json");
    println!("写入：{} ({} 条)", bundle_path_200.display(), events_200.len());

    // 同时导出裸数组版本（便于 tests/event_gen.rs 直接反序列化为 Vec<ReplayEvent>）
    let array_path_200 = out_dir.join("events_200_array.json");
    write_events_json(&events_200, &array_path_200).expect("write events_200_array.json");
    println!("写入：{} ({} 条)", array_path_200.display(), events_200.len());
}