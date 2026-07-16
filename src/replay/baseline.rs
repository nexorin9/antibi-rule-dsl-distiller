//! NaiveBaseline（T20 · 朴素文本匹配对照）
//!
//! 朴素 baseline 故意**不**做语义分析，仅按关键词字符串等价判定命中，
//! 作为「真实语义比对」的天花板对照点。T21 BenchmarkReport 用它确认
//! 原实现 / DSL 一致率**不**被一个简单的字符串匹配凑出。
//!
//! ## 设计要点
//! - **纯字符串匹配（大小写不敏感）**：不调 LLM、不依赖字段语义；
//! - **默认 12 关键词**：`DEFAULT_BASELINE_KEYWORDS` 列出 12 类常见抗菌药
//!   规则触发词，便于信息科 / 临床药师「看一眼就知道」；
//! - **microbiology 字符串含「微生物」**：模拟朴素规则用自然语言关键字判
//!   微生物送检（与字段枚举语义解耦；当前 MicroStatus 枚举不会触发该
//!   分支，保留 API 用于未来扩展）。
//!
//! ## 与 BenchmarkReport 的关系
//! `benchmark::run_benchmark` 把 NaiveBaseline 与 OriginalRunner / DslRunner
//! 一起跑，输出 `naive_baseline_hit_count` 与 `naive_baseline_miss_count`，
//! 并断言「baseline 应当落后于真实语义比对」（T21 sanity check）。

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::replay::event::ReplayEvent;

/// 默认 12 关键词：常见抗菌药规则触发词（覆盖 drug_class 枚举主分支）。
///
/// 顺序按临床权重稳定排序；关键词字面量与 `DrugClass::as_snake` 大写形式
/// 对齐，便于 grep / 校验。
pub const DEFAULT_BASELINE_KEYWORDS: &[&str] = &[
    "CARBAPENEM",
    "GLYCOPEPTIDE",
    "OXAZOLIDINONE",
    "GLYCYLCYCLINE",
    "LIPOPEPTIDE",
    "POLYMYXIN",
    "CEPHALOSPORIN_4TH",
    "CEPHALOSPORIN_3RD",
    "QUINOLONE",
    "MACROLIDE",
    "AMINOGLYCOSIDE",
    "VORICONAZOLE",
];

/// 「微生物」字面量用于 microbiology 字段的字符串包含（与字段枚举语义解耦）。
pub const MICROBIOLOGY_LITERAL: &str = "微生物";

/// 朴素 baseline 求值结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BaselineVerdict {
    Hit,
    Miss,
}

impl std::fmt::Display for BaselineVerdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BaselineVerdict::Hit => "hit",
            BaselineVerdict::Miss => "miss",
        })
    }
}

/// 朴素 baseline：drug_class 关键词等价 / microbiology 字符串包含对照。
///
/// **命中规则（任一满足即 Hit）**：
/// 1. `event.drug_class.as_snake()` 的大写形式与任一 keyword 大写形式
///    完全相等（大小写不敏感，避免子串匹配误命中 Other 等大类）；
/// 2. `event.microbiology.is_some()` 且其 Display 形式含「微生物」字面量
///    （朴素规则常将「微生物送检」字段视为关键词触发；当前 MicroStatus 枚举
///    不含该字面量，故该分支保留 API 但默认不会触发）。
///
/// **其余 Miss**。无 LLM，无语义分析。
#[derive(Debug, Clone)]
pub struct NaiveBaseline {
    pub keywords: Vec<String>,
}

impl NaiveBaseline {
    /// 用 12 关键词默认值构造（`DEFAULT_BASELINE_KEYWORDS`）。
    pub fn with_default_keywords() -> Self {
        Self {
            keywords: DEFAULT_BASELINE_KEYWORDS.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// 从纯文本文件加载关键词（一行一词；空行 / `#` 开头跳过；UTF-8）。
    ///
    /// 错误：文件读不到返回 `io::Error`；解析过程无内部错误（每行视为字符串）。
    pub fn from_keywords_file(path: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(path)?;
        let mut keywords = Vec::new();
        for (idx, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            // 行号 1-based；保留前 200 字符的注释便于诊断
            if trimmed.len() > 200 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "第 {} 行关键词过长（{} 字符 > 200）",
                        idx + 1,
                        trimmed.len()
                    ),
                ));
            }
            keywords.push(trimmed.to_string());
        }
        Ok(Self { keywords })
    }

    /// 自定义关键词构造。
    pub fn new(keywords: Vec<String>) -> Self {
        Self { keywords }
    }

    /// 关键词数量。
    pub fn keyword_count(&self) -> usize {
        self.keywords.len()
    }

    /// 对一条事件求值。
    ///
    /// 命中规则（任一满足即 Hit）：
    /// 1. drug_class snake_case 形式与任一 keyword 大写形式完全相等；
    /// 2. microbiology Display 输出含「微生物」字面量。
    pub fn run(&self, event: &ReplayEvent) -> BaselineVerdict {
        if self.hit_drug_class(event) || self.hit_microbiology(event) {
            BaselineVerdict::Hit
        } else {
            BaselineVerdict::Miss
        }
    }

    fn hit_drug_class(&self, event: &ReplayEvent) -> bool {
        let drug = event.drug_class.as_snake().to_ascii_uppercase();
        self.keywords
            .iter()
            .any(|kw| drug == kw.to_ascii_uppercase())
    }

    fn hit_microbiology(&self, event: &ReplayEvent) -> bool {
        // MicroStatus::Display 输出 snake_case（pre_submit / no_pre_submit），
        // 不含「微生物」字面量；保留 API 便于未来扩展（如 raw 字符串字段）。
        if let Some(m) = event.microbiology {
            m.to_string().contains(MICROBIOLOGY_LITERAL)
        } else {
            false
        }
    }

    /// 批量求值，输出 hit / miss 计数。
    pub fn run_many(&self, events: &[ReplayEvent]) -> BaselineCounts {
        let mut hit = 0usize;
        let mut miss = 0usize;
        for ev in events {
            match self.run(ev) {
                BaselineVerdict::Hit => hit += 1,
                BaselineVerdict::Miss => miss += 1,
            }
        }
        BaselineCounts { hit, miss }
    }

    /// 确定性 fingerprint：keywords 排序后拼接，便于跨进程比对。
    pub fn fingerprint(&self) -> String {
        let mut sorted: Vec<&str> = self.keywords.iter().map(|s| s.as_str()).collect();
        sorted.sort();
        sorted.join("|")
    }
}

/// 朴素 baseline 批量求值结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineCounts {
    pub hit: usize,
    pub miss: usize,
}

impl BaselineCounts {
    pub fn total(&self) -> usize {
        self.hit + self.miss
    }

    pub fn hit_ratio(&self) -> f64 {
        if self.total() == 0 {
            0.0
        } else {
            self.hit as f64 / self.total() as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{DoctorLevel, DrugClass, MicroStatus};
    use chrono::NaiveDate;

    fn ts() -> chrono::NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 7, 16)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    }

    fn event(dc: DrugClass, micro: Option<MicroStatus>) -> ReplayEvent {
        ReplayEvent::new("evt", dc, DoctorLevel::Attending, ts())
            .with_microbiology(micro.unwrap_or(MicroStatus::PreSubmit))
    }

    #[test]
    fn default_keywords_count_is_twelve() {
        assert_eq!(DEFAULT_BASELINE_KEYWORDS.len(), 12);
        let b = NaiveBaseline::with_default_keywords();
        assert_eq!(b.keyword_count(), 12);
    }

    #[test]
    fn default_keywords_cover_major_drug_classes() {
        // 默认关键词覆盖 M-1 反迁移核主要分支
        let joined = DEFAULT_BASELINE_KEYWORDS.join(",");
        for expected in [
            "CARBAPENEM",
            "GLYCOPEPTIDE",
            "OXAZOLIDINONE",
            "CEPHALOSPORIN_4TH",
            "CEPHALOSPORIN_3RD",
            "QUINOLONE",
            "VORICONAZOLE",
        ] {
            assert!(joined.contains(expected), "default keywords missing {expected}");
        }
    }

    #[test]
    fn run_hits_drug_class_match() {
        let b = NaiveBaseline::with_default_keywords();
        assert_eq!(
            b.run(&event(DrugClass::Carbapenem, Some(MicroStatus::PreSubmit))),
            BaselineVerdict::Hit
        );
        assert_eq!(
            b.run(&event(DrugClass::Glycopeptide, Some(MicroStatus::PreSubmit))),
            BaselineVerdict::Hit
        );
        // Other 不在关键词列表中（不在 DEFAULT_BASELINE_KEYWORDS 内）→ Miss
        assert_eq!(
            b.run(&event(DrugClass::Other, Some(MicroStatus::PreSubmit))),
            BaselineVerdict::Miss
        );
    }

    #[test]
    fn run_microbiology_branch_does_not_fire_for_enum_values() {
        // 当前 MicroStatus 是枚举（Display 输出 snake_case），
        // 不含「微生物」字面量 → microbiology 分支不会命中
        let b = NaiveBaseline::with_default_keywords();
        assert_eq!(
            b.run(&event(DrugClass::Other, Some(MicroStatus::PreSubmit))),
            BaselineVerdict::Miss
        );
        assert_eq!(
            b.run(&event(DrugClass::Other, Some(MicroStatus::NoPreSubmit))),
            BaselineVerdict::Miss
        );
    }

    #[test]
    fn run_misses_when_no_field_matches() {
        let b = NaiveBaseline::with_default_keywords();
        let ev = event(DrugClass::Other, Some(MicroStatus::NoPreSubmit));
        assert_eq!(b.run(&ev), BaselineVerdict::Miss);
    }

    #[test]
    fn keyword_match_is_case_insensitive() {
        // 自定义关键词全部小写，仍然命中 drug_class 大写形式
        let b = NaiveBaseline::new(vec!["carbapenem".to_string()]);
        assert_eq!(
            b.run(&event(DrugClass::Carbapenem, Some(MicroStatus::PreSubmit))),
            BaselineVerdict::Hit
        );
    }

    #[test]
    fn from_keywords_file_reads_keywords_and_skips_comments() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("kw.txt");
        let body = "\
# 注释行：抗菌药规则触发词
CARBAPENEM

GLYCOPEPTIDE
# 另一个注释
OXAZOLIDINONE
";
        std::fs::write(&p, body).unwrap();
        let b = NaiveBaseline::from_keywords_file(&p).unwrap();
        assert_eq!(b.keyword_count(), 3);
        assert_eq!(b.keywords[0], "CARBAPENEM");
        assert_eq!(b.keywords[2], "OXAZOLIDINONE");
    }

    #[test]
    fn from_keywords_file_errors_on_missing_file() {
        let p = std::path::Path::new("/tmp/__no_such_keywords_file_for_test.txt");
        assert!(NaiveBaseline::from_keywords_file(p).is_err());
    }

    #[test]
    fn run_many_counts_hit_and_miss() {
        let b = NaiveBaseline::with_default_keywords();
        let events = vec![
            event(DrugClass::Carbapenem, Some(MicroStatus::PreSubmit)),  // Hit (drug_class)
            event(DrugClass::Glycopeptide, Some(MicroStatus::PreSubmit)), // Hit (drug_class)
            event(DrugClass::Other, Some(MicroStatus::PreSubmit)),       // Miss
            event(DrugClass::Other, Some(MicroStatus::NoPreSubmit)),     // Miss
        ];
        let c = b.run_many(&events);
        assert_eq!(c.hit, 2);
        assert_eq!(c.miss, 2);
        assert_eq!(c.total(), 4);
        assert!((c.hit_ratio() - 0.50).abs() < 1e-9);
    }

    #[test]
    fn fingerprint_is_stable_and_changes_with_keywords() {
        let b1 = NaiveBaseline::with_default_keywords();
        let b2 = NaiveBaseline::with_default_keywords();
        assert_eq!(b1.fingerprint(), b2.fingerprint());
        let b3 = NaiveBaseline::new(vec!["X".to_string()]);
        assert_ne!(b1.fingerprint(), b3.fingerprint());
    }
}