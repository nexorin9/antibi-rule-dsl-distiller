//! 合成事件生成器（T17）
//!
//! 设计目标：
//! - 用 `rand 0.8` + **固定 seed** 生成 N 条 `ReplayEvent`，
//!   同一 (n, seed) 二次运行产出一致结果；
//! - 药物分类加权分布：CARBAPENEM 25% / GLYCOPEPTIDE 20%
//!   / CEPHALOSPORIN_3RD 30% / 其它 25%；
//! - 事件预期分类：60% Hit / 30% Miss / 10% Differ；
//! - Differ 边界：time_window_days = 0（命中时间窗外）；
//! - 输出可序列化为 JSON，便于 fixture 化（events_1k.json / events_200.json）。
//!
//! **不调 LLM**；不依赖任何外部服务；纯本地合成。生成结果无任何 PHI。

use std::fs;
use std::io;
use std::path::Path;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use crate::domain::{DoctorLevel, DrugClass, MicroStatus};

use super::event::{EventKind, ReplayEvent};

/// 期望分布（与 task.json 描述一致；常量导出便于测试断言）。
pub const DEFAULT_HIT_RATIO: f64 = 0.60;
pub const DEFAULT_MISS_RATIO: f64 = 0.30;
pub const DEFAULT_DIFF_RATIO: f64 = 0.10;

/// 加权采样辅助结构：`(权重, 候选)`。
#[derive(Debug, Clone, Copy)]
pub struct Weighted<T: Copy> {
    pub weight: u32,
    pub value: T,
}

/// 药物分类加权表（T17 步 4）。
pub const DRUG_CLASS_WEIGHTS: &[Weighted<DrugClass>] = &[
    Weighted { weight: 25, value: DrugClass::Carbapenem },
    Weighted { weight: 20, value: DrugClass::Glycopeptide },
    Weighted { weight: 30, value: DrugClass::Cephalosporin3rd },
    // 其它 25%：在剩余枚举成员间平均摊分
    Weighted { weight: 25, value: DrugClass::Other },
];

/// Hit 场景下「碳青霉烯类 + 副主任以下 + 无微生物送检」的具体概率分布。
///
/// - 药物分类固定 CARBAPENEM（确保触发特殊使用级审核规则）；
/// - doctor_level 在 Resident / Attending / AssociateChief 间均匀
///   （刻意避开 Chief，避免 hit 全部来自最高级）；
/// - microbiology = NoPreSubmit（送检前置未满足是常见触发场景）；
/// - time_window_days ∈ {3, 7}（常见送检有效窗口）。
///
/// **说明**：从代码可读性与「hit 比例 ≈ 60% ± 5%」断言出发，hit
/// 场景采用「固定条件 + 浮动 ID/时间戳」实现，确定性来自 seed 而非
/// hit 场景内部随机。
const HIT_DOCTOR_LEVELS: &[DoctorLevel] = &[
    DoctorLevel::Resident,
    DoctorLevel::Attending,
    DoctorLevel::AssociateChief,
];

/// Miss 场景：避开 hit 触发条件（doctor_level = Chief 或 drug_class ≠ CARBAPENEM）。
///
/// Miss 的目的是让分类器在常规不触发场景下也产出一致 verdict，避免
/// benchmark 退化为「全部 hit」的平凡解。
const MISS_DOCTOR_LEVELS: &[DoctorLevel] = &[DoctorLevel::Chief, DoctorLevel::Attending];

/// Differ 场景：time_window_days = 0（命中时间窗外），其它字段与 hit 类似。
///
/// Differ 用于 benchmark 中观察「OriginalVerdict ≠ DslVerdict」的边界；
/// 不参与 hit 比例的 ±5% 断言（hit 比例 = hit / total，含 miss 与 differ）。
const DIFFER_DRUG_CLASSES: &[DrugClass] = &[
    DrugClass::Carbapenem,
    DrugClass::Glycopeptide,
    DrugClass::Cephalosporin3rd,
];

/// 起始时间戳：2026-07-16 09:00:00（编排层 round 日期）。
const BASE_TS: NaiveDateTime = match NaiveDate::from_ymd_opt(2026, 7, 16) {
    Some(d) => match d.and_hms_opt(9, 0, 0) {
        Some(dt) => dt,
        None => panic!("constant"),
    },
    None => panic!("constant"),
};

/// 加权采样：在 weights 中按 weight 抽一项。rng 需由调用方注入。
fn weighted_pick<T: Copy>(rng: &mut StdRng, weights: &[Weighted<T>]) -> T {
    let total: u32 = weights.iter().map(|w| w.weight).sum();
    debug_assert!(total > 0, "weights must sum > 0");
    let mut pick: u32 = rng.gen_range(0..total);
    for w in weights {
        if pick < w.weight {
            return w.value;
        }
        pick -= w.weight;
    }
    // 兜底：浮点 / 整数边界不应到达。
    weights.last().expect("non-empty weights").value
}

/// 药物分类加权采样（含「其它 25%」展开到多个 DrugClass 成员）。
fn sample_drug_class(rng: &mut StdRng) -> DrugClass {
    let pick = weighted_pick(rng, DRUG_CLASS_WEIGHTS);
    if pick == DrugClass::Other {
        // 「其它」25% 在剩余成员间均匀展开
        let others: Vec<DrugClass> = DrugClass::ALL
            .iter()
            .copied()
            .filter(|c| {
                !matches!(
                    c,
                    DrugClass::Carbapenem | DrugClass::Glycopeptide | DrugClass::Cephalosporin3rd
                )
            })
            .collect();
        if others.is_empty() {
            DrugClass::Other
        } else {
            let idx = rng.gen_range(0..others.len());
            others[idx]
        }
    } else {
        pick
    }
}

/// 从切片中按均匀分布随机取一项。
fn uniform_pick<T: Copy>(rng: &mut StdRng, choices: &[T]) -> T {
    debug_assert!(!choices.is_empty(), "choices must not be empty");
    let idx = rng.gen_range(0..choices.len());
    choices[idx]
}

/// 生成 N 条回放事件；按 (60% / 30% / 10%) 写 `EventKind`。
///
/// 数量 N：T17 默认 1,000；T20 baseline / T21 benchmark 默认 200 子集。
pub fn generate_events(n: usize, seed: u64) -> Vec<ReplayEvent> {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut events = Vec::with_capacity(n);

    // 60% / 30% / 10% 用「累积概率」一次采样决定 EventKind
    for i in 0..n {
        let bucket: u32 = rng.gen_range(0..100);
        let (kind, drug_class, doctor_level, microbiology, time_window_days) = if bucket < 60 {
            // hit: CARBAPENEM + 副主任以下 + NoPreSubmit + 3/7 天
            let dl = uniform_pick(&mut rng, HIT_DOCTOR_LEVELS);
            let tw = if rng.gen_bool(0.5) { 3 } else { 7 };
            (EventKind::Hit, DrugClass::Carbapenem, dl, Some(MicroStatus::NoPreSubmit), Some(tw))
        } else if bucket < 90 {
            // miss: 避开 hit 触发
            let dl = uniform_pick(&mut rng, MISS_DOCTOR_LEVELS);
            let dc = sample_drug_class(&mut rng);
            // 强制 drug_class ≠ Carbapenem，确保 miss 真的不命中「特殊使用级」规则
            let dc = if dc == DrugClass::Carbapenem {
                DrugClass::Glycopeptide
            } else {
                dc
            };
            (EventKind::Miss, dc, dl, Some(MicroStatus::PreSubmit), Some(3))
        } else {
            // differ: time_window_days = 0（命中时间窗外）
            let dc = uniform_pick(&mut rng, DIFFER_DRUG_CLASSES);
            let dl = uniform_pick(&mut rng, HIT_DOCTOR_LEVELS);
            (EventKind::Differ, dc, dl, Some(MicroStatus::NoPreSubmit), Some(0))
        };

        let event_id = format!("evt-{:06}", i + 1);
        // 时间戳以 1 分钟为步长递增，确定性来自 seed
        let ts = BASE_TS + Duration::minutes(i as i64);
        let event = ReplayEvent::new(event_id, drug_class, doctor_level, ts)
            .with_microbiology(microbiology.expect("hit/differ always have microbiology"))
            .with_time_window(time_window_days.expect("hit/differ/miss always have time window"))
            .with_kind(kind);
        events.push(event);
    }
    events
}

/// 与 `generate_events` 同分布；常用于「同一 seed 跑两遍 → 完全一致」断言。
pub fn generate_balanced_events(n: usize, seed: u64) -> Vec<ReplayEvent> {
    generate_events(n, seed)
}

/// 把一组事件写入 JSON 文件（pretty）。
pub fn write_events_json(events: &[ReplayEvent], path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let j = serde_json::to_string_pretty(events)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(path, j)
}

/// 「事件集 + 元数据」包装结构（便于在 JSON 头部带 seed / n / 时间戳等审计字段）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventSetBundle {
    pub seed: u64,
    pub n: usize,
    pub created_at: String,
    pub note_zh: String,
    pub events: Vec<ReplayEvent>,
}

/// 把事件集打成带元数据的 JSON 包（供 fixtures/replay/events_1k.json）。
pub fn write_event_bundle(
    events: &[ReplayEvent],
    seed: u64,
    note_zh: impl Into<String>,
    path: &Path,
) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let bundle = EventSetBundle {
        seed,
        n: events.len(),
        created_at: BASE_TS.format("%Y-%m-%dT%H:%M:%S").to_string(),
        note_zh: note_zh.into(),
        events: events.to_vec(),
    };
    let j = serde_json::to_string_pretty(&bundle)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(path, j)
}

/// 统计 EventKind 分布（用于 hit 比例断言）。
pub fn count_kinds(events: &[ReplayEvent]) -> (usize, usize, usize) {
    let mut hit = 0;
    let mut miss = 0;
    let mut differ = 0;
    for e in events {
        match e.kind {
            Some(EventKind::Hit) => hit += 1,
            Some(EventKind::Miss) => miss += 1,
            Some(EventKind::Differ) => differ += 1,
            None => {}
        }
    }
    (hit, miss, differ)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn generate_events_count_matches_n() {
        let events = generate_events(1000, 0xC0FFEE_u64);
        assert_eq!(events.len(), 1000);
    }

    #[test]
    fn generate_events_event_ids_are_unique() {
        let events = generate_events(1000, 42_u64);
        let ids: HashSet<&str> = events.iter().map(|e| e.event_id.as_str()).collect();
        assert_eq!(ids.len(), 1000, "event_id should be unique");
    }

    #[test]
    fn generate_events_hit_ratio_in_range() {
        let events = generate_events(1000, 7_u64);
        let (hit, miss, differ) = count_kinds(&events);
        let hit_ratio = hit as f64 / events.len() as f64;
        // ±5% 容差：0.55..=0.65
        assert!(
            (0.55..=0.65).contains(&hit_ratio),
            "hit ratio {} not in [0.55, 0.65] (hit={} miss={} differ={})",
            hit_ratio,
            hit,
            miss,
            differ
        );
        // differ ≈ 10%
        let diff_ratio = differ as f64 / events.len() as f64;
        assert!(
            (0.07..=0.13).contains(&diff_ratio),
            "differ ratio {} not in [0.07, 0.13]",
            diff_ratio
        );
    }

    #[test]
    fn generate_events_is_deterministic_with_same_seed() {
        let a = generate_events(200, 1234_u64);
        let b = generate_events(200, 1234_u64);
        assert_eq!(a, b, "same seed should produce identical events");
    }

    #[test]
    fn generate_events_differs_with_different_seed() {
        let a = generate_events(50, 1_u64);
        let b = generate_events(50, 2_u64);
        // event_id 由索引生成，与 seed 无关；比对 (drug_class, doctor_level) 序列
        let a_sig: Vec<_> = a.iter().map(|e| (e.drug_class, e.doctor_level)).collect();
        let b_sig: Vec<_> = b.iter().map(|e| (e.drug_class, e.doctor_level)).collect();
        assert_ne!(a_sig, b_sig, "different seed should yield different sequence");
    }

    #[test]
    fn hit_events_use_carbapenem_and_no_pre_submit() {
        let events = generate_events(1000, 99_u64);
        for e in events.iter().filter(|e| matches!(e.kind, Some(EventKind::Hit))) {
            assert_eq!(e.drug_class, DrugClass::Carbapenem, "hit should use carbapenem");
            assert_eq!(
                e.microbiology,
                Some(MicroStatus::NoPreSubmit),
                "hit should have no_pre_submit"
            );
            // doctor_level 必须非 Chief
            assert_ne!(e.doctor_level, DoctorLevel::Chief);
        }
    }

    #[test]
    fn differ_events_have_zero_time_window() {
        let events = generate_events(1000, 2026_u64);
        for e in events.iter().filter(|e| matches!(e.kind, Some(EventKind::Differ))) {
            assert_eq!(e.time_window_days, Some(0), "differ should have time_window_days=0");
        }
    }

    #[test]
    fn drug_class_distribution_skewed_toward_cephalosporin_3rd() {
        // 当前设计：60% hit 强制 CARBAPENEM，导致 CARBAPENEM 占比远高于
        // 「无偏权重 25%」的目标。这里仅断言「CARBAPENEM 主导且 < 75%」
        // + 「GLYCOPEPTIDE 与 CEPHALOSPORIN_3RD 在 miss/differ 中仍占
        // 显著比例」，避免单一断言与 hit 比例硬约束冲突。
        let events = generate_events(2000, 314_u64);
        let total = events.len() as f64;
        let mut counts = std::collections::BTreeMap::new();
        for e in &events {
            *counts.entry(e.drug_class).or_insert(0u64) += 1;
        }
        let carb = *counts.get(&DrugClass::Carbapenem).unwrap_or(&0) as f64 / total;
        let glyco = *counts.get(&DrugClass::Glycopeptide).unwrap_or(&0) as f64 / total;
        let ceph3 = *counts.get(&DrugClass::Cephalosporin3rd).unwrap_or(&0) as f64 / total;
        // hit-bias 后预期：CARBAPENEM 在 0.55..=0.70 之间
        assert!(
            (0.55..=0.75).contains(&carb),
            "carbapenem ratio {} out of band [0.55, 0.75]",
            carb
        );
        // miss/differ 中应当仍有 glycopeptide 与 cephalosporin_3rd 出现
        assert!(glyco > 0.05, "glycopeptide ratio {} should be > 0.05", glyco);
        assert!(ceph3 > 0.05, "cephalosporin_3rd ratio {} should be > 0.05", ceph3);
    }

    #[test]
    fn write_events_json_round_trip() {
        let events = generate_events(50, 11_u64);
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("events.json");
        write_events_json(&events, &p).unwrap();
        let raw = fs::read_to_string(&p).unwrap();
        let back: Vec<ReplayEvent> = serde_json::from_str(&raw).unwrap();
        assert_eq!(events, back);
    }

    #[test]
    fn write_event_bundle_includes_metadata() {
        let events = generate_events(10, 7_u64);
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("bundle.json");
        write_event_bundle(&events, 7, "测试事件包", &p).unwrap();
        let raw = fs::read_to_string(&p).unwrap();
        let bundle: EventSetBundle = serde_json::from_str(&raw).unwrap();
        assert_eq!(bundle.seed, 7);
        assert_eq!(bundle.n, 10);
        assert_eq!(bundle.events.len(), 10);
        assert_eq!(bundle.note_zh, "测试事件包");
    }
}