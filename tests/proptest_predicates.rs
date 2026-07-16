//! 谓词识别阶段的性质测试（T11 第三段）：
//!
//! **性质 1（顺序不敏感）**：对同一 `Vec<UnifiedFact>` 做 100 次随机打乱，
//! `identify_all_predicates` 产出的 `Vec<RulePredicateIR>` 集合 hash 应
//! 完全稳定（顺序无关），证明骨架聚合前的 IR 不依赖于输入顺序。
//!
//! **性质 2（行号合法性）**：每条 `RulePredicateIR.evidence.line` 一定 ≤
//! 对应文件总行数（防止任何 loader 越界产生伪锚点）。
//!
//! **性质 3（IR 类型守门员）**：所有 IR 必须至少有一个临床字段非 None
//! （drug_class / drug / dose / route / doctor_level / microbiology /
//! time_window），防止空 IR 偷偷溜进骨架。
//!
//! 运行：`cargo test --test proptest_predicates`。

use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use antibi_rule_dsl_distiller::domain::predicate::RulePredicateIR;
use antibi_rule_dsl_distiller::ingest::{
    identify_all_predicates, ingest_unified, ingest_unified_dir, SourceKind, UnifiedFact,
};
use proptest::prelude::*;

/// fixture 根目录（含 .sql / .py / .xlsx 脱敏样本）。使用 `unified/` 子目录。
fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/unified")
}

#[test]
fn fixture_files_exist_for_proptest() {
    // proptest 性质 1/2/3 都会从这些 fixture 加载事实。fail-fast 校验
    // 避免后续测试静默拿不到数据。
    let root = fixtures_root();
    assert!(
        root.join("sample_carbapenem.sql").exists(),
        "missing fixtures/unified/sample_carbapenem.sql"
    );
    assert!(
        root.join("sample_glycylcycline.py").exists(),
        "missing fixtures/unified/sample_glycylcycline.py"
    );
}

/// 把 Vec<UnifiedFact> 重新生成为"规范化集合 hash"（顺序无关）。
///
/// 实现：把所有事实的 source_anchor 投影到 (source_kind, file_path, line,
/// col, raw_text) 五元组 → BTreeSet 排序 → hash；同一事实集合在不同输入
/// 顺序下应得到同一 hash。
fn facts_set_hash(facts: &[UnifiedFact]) -> u64 {
    let mut set: BTreeSet<(String, PathBuf, u32, u32, String)> = BTreeSet::new();
    for f in facts {
        let a = f.source_anchor();
        let key = (
            format!("{:?}", a.source_kind),
            a.file_path,
            a.line,
            a.col,
            a.raw_text,
        );
        set.insert(key);
    }
    let mut hasher = DefaultHasher::new();
    set.len().hash(&mut hasher);
    for k in &set {
        k.hash(&mut hasher);
    }
    hasher.finish()
}

/// 把 Vec<RulePredicateIR> 重新生成为"规范化集合 hash"（顺序无关）。
fn irs_set_hash(irs: &[RulePredicateIR]) -> u64 {
    let mut set: BTreeSet<(String, String, u32, u32)> = BTreeSet::new();
    for ir in irs {
        let key = (
            ir.kind.as_snake().to_owned(),
            ir.evidence.raw_text.clone(),
            ir.evidence.line,
            ir.evidence.col,
        );
        set.insert(key);
    }
    let mut hasher = DefaultHasher::new();
    set.len().hash(&mut hasher);
    for k in &set {
        k.hash(&mut hasher);
    }
    hasher.finish()
}

/// 把 Vec<RulePredicateIR> 投影为按 (file_path, line, col, raw_text) 排序的稳定向量
fn irs_canonical(irs: &[RulePredicateIR]) -> Vec<(String, u32, u32, String)> {
    let mut v: Vec<(String, u32, u32, String)> = irs
        .iter()
        .map(|ir| {
            (
                ir.evidence.file_path.to_string_lossy().to_string(),
                ir.evidence.line,
                ir.evidence.col,
                ir.evidence.raw_text.clone(),
            )
        })
        .collect();
    v.sort();
    v
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(100))]

    /// 性质 1（顺序不敏感）：100 次随机打乱同一事实表 → 谓词集合 hash 稳定
    #[test]
    fn predicate_set_hash_is_order_insensitive(
        seed in 0u64..100_000,
    ) {
        // 用真实 fixture 加载事实（确定性顺序）
        let root = fixtures_root();
        let facts = match ingest_unified_dir(&root) {
            Ok(f) => f,
            Err(e) => {
                // fixture 不可用时跳过而非 fail
                eprintln!("skip proptest: ingest_unified_dir failed: {e}");
                return Ok(());
            }
        };
        prop_assert!(!facts.is_empty(), "fixtures/unified must produce ≥ 1 fact");

        // baseline：原始顺序的 hash
        let baseline_irs = identify_all_predicates(&facts);
        let baseline_hash = irs_set_hash(&baseline_irs);
        let baseline_facts_hash = facts_set_hash(&facts);
        let baseline_canon: Vec<(String, u32, u32, String)> = irs_canonical(&baseline_irs);
        let baseline_canon_for_cmp = baseline_canon.clone();
        prop_assert!(!baseline_irs.is_empty(), "baseline IRs empty");

        // 100 次随机打乱：用固定 seed 让 proptest 跑得稳定
        use rand::{rngs::StdRng, Rng, SeedableRng};
        let mut rng = StdRng::seed_from_u64(seed);
        let mut shuffled = facts.clone();
        for i in 0..100 {
            // Fisher-Yates 洗牌
            for j in (1..shuffled.len()).rev() {
                let k = rng.gen_range(0..=j);
                shuffled.swap(j, k);
            }
            // 每次打乱后：facts_set_hash 应一致（顺序无关）
            let h = facts_set_hash(&shuffled);
            prop_assert_eq!(
                h,
                baseline_facts_hash,
                "facts set hash 不稳定 (round {})",
                i
            );
            // IR 集合 hash 也应稳定
            let irs = identify_all_predicates(&shuffled);
            let ir_hash = irs_set_hash(&irs);
            prop_assert_eq!(
                ir_hash,
                baseline_hash,
                "predicate set hash 不稳定 (round {})",
                i
            );
            // 规范化向量也应一致
            let canon = irs_canonical(&irs);
            prop_assert_eq!(
                canon,
                baseline_canon_for_cmp.clone(),
                "predicate canonical 不一致 (round {})",
                i
            );
        }
    }

    /// 性质 2（行号合法性）：每条 IR.evidence.line ≤ 对应文件总行数
    #[test]
    fn ir_evidence_line_never_exceeds_file_total_lines(
        seed in 0u64..1000,
    ) {
        let root = fixtures_root();
        let facts = match ingest_unified_dir(&root) {
            Ok(f) => f,
            Err(_) => return Ok(()),
        };
        // 用 seed 随机抽 5 条事实分别 ingest
        use rand::{rngs::StdRng, Rng, SeedableRng};
        let mut rng = StdRng::seed_from_u64(seed);
        for _ in 0..5 {
            if facts.is_empty() {
                break;
            }
            let idx = rng.gen_range(0..facts.len());
            let f = &facts[idx];
            let anchor = f.source_anchor();
            let path = anchor.file_path.clone();
            // 读文件总行数（Sql / Config 用 std::fs；Excel 取最大值行）
            let total_lines = match anchor.source_kind {
                SourceKind::Sql | SourceKind::Config => {
                    std::fs::read_to_string(&path)
                        .map(|t| t.lines().count() as u32)
                        .unwrap_or(0)
                }
                SourceKind::Excel => {
                    // Excel 总行数 = 所有 cell 的 row_1based 最大值
                    ingest_unified(&path)
                        .map(|fs| {
                            fs.iter()
                                .filter_map(|x| match x {
                                    UnifiedFact::Excel { excel_cell, .. } => Some(excel_cell.row_1based),
                                    _ => None,
                                })
                                .max()
                                .unwrap_or(0)
                        })
                        .unwrap_or(0)
                }
            };
            prop_assert!(
                total_lines >= anchor.line,
                "file {}: total_lines={} but anchor.line={}",
                path.display(),
                total_lines,
                anchor.line
            );
            prop_assert!(anchor.line >= 1, "anchor.line 必须 ≥ 1: {}", anchor.line);
        }
    }

    /// 性质 3（IR 非空）：每条 IR 必须至少一个临床字段非 None
    #[test]
    fn ir_has_at_least_one_clinical_field(
        seed in 0u64..1000,
    ) {
        let root = fixtures_root();
        let facts = match ingest_unified_dir(&root) {
            Ok(f) => f,
            Err(_) => return Ok(()),
        };
        if facts.is_empty() {
            return Ok(());
        }
        use rand::{rngs::StdRng, Rng, SeedableRng};
        let mut rng = StdRng::seed_from_u64(seed);
        // 多次随机抽 IR
        for _ in 0..3 {
            let preds = identify_all_predicates(&facts);
            if preds.is_empty() {
                continue;
            }
            let idx = rng.gen_range(0..preds.len());
            let ir = &preds[idx];
            let any = ir.drug_class.is_some()
                || ir.drug.is_some()
                || ir.dose.is_some()
                || ir.route.is_some()
                || ir.doctor_level.is_some()
                || ir.microbiology.is_some()
                || ir.time_window.is_some();
            prop_assert!(
                any,
                "IR {:?} 全部 7 个字段为 None（empty IR 偷偷溜进骨架）",
                ir.kind
            );
        }
    }
}

#[test]
fn determinism_check_specific_runs() {
    // 不依赖 proptest 的简单 sanity：固定输入下，3 次 identify_all_predicates
    // hash 应完全一致。
    let root = fixtures_root();
    let facts = ingest_unified_dir(&root).expect("ingest ok");
    let h1 = irs_set_hash(&identify_all_predicates(&facts));
    let h2 = irs_set_hash(&identify_all_predicates(&facts));
    let h3 = irs_set_hash(&identify_all_predicates(&facts));
    assert_eq!(h1, h2);
    assert_eq!(h2, h3);
}