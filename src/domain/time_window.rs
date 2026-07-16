//! 时间窗（TimeWindow）
//!
//! 抗菌药物规则常用「送检 3 天内有效」「TDM 7 天内」之类时间窗；
//! 反迁移核 `predicate_id.rs` 在 SQL DATEDIFF / config `within 3 days` /
//! Excel 列名 `within_days:N` 处识别，构造 TimeWindow；DSL 编译核
//! `check_time.rs` 校验 `1..=365` 合法范围。
//!
//! **单位**：天（u32）。`is_valid` 内部边界与外部边界一致，
//! 既不静默截断为零，也不静默放大到年。

use serde::{Deserialize, Serialize};

/// 时间窗（天）。合法值范围 **1..=365**。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TimeWindow {
    /// 天数（1..=365）
    pub within_days: u32,
}

impl TimeWindow {
    /// 时间窗合法下界（含）。
    pub const MIN_DAYS: u32 = 1;
    /// 时间窗合法上界（含）。
    pub const MAX_DAYS: u32 = 365;

    pub fn new(within_days: u32) -> Self {
        Self { within_days }
    }

    /// 时间窗是否在合法范围 [1, 365]。
    pub fn is_valid(self) -> bool {
        self.within_days >= Self::MIN_DAYS && self.within_days <= Self::MAX_DAYS
    }

    /// 构造 + 校验一步到位；非法值返回 None（不 panic）。
    pub fn try_new(within_days: u32) -> Option<Self> {
        let tw = Self::new(within_days);
        if tw.is_valid() {
            Some(tw)
        } else {
            None
        }
    }
}

impl Default for TimeWindow {
    fn default() -> Self {
        // 缺省 3 天（送检常见有效窗口），调用方若需更改须显式覆盖。
        Self::new(3)
    }
}

impl std::fmt::Display for TimeWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "within_{}_days", self.within_days)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidTimeWindow(pub u32);

impl std::fmt::Display for InvalidTimeWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "时间窗 {} 天超出 {}.={} 范围",
            self.0,
            TimeWindow::MIN_DAYS,
            TimeWindow::MAX_DAYS
        )
    }
}

impl std::error::Error for InvalidTimeWindow {}

impl std::str::FromStr for TimeWindow {
    type Err = InvalidTimeWindow;

    /// 接受 `within_3_days` / `within 3 days` / `3 days` / `3` 等格式。
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let cleaned: String = s
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        let n: u32 = cleaned.parse().map_err(|_| InvalidTimeWindow(0))?;
        Self::try_new(n).ok_or(InvalidTimeWindow(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_valid_passes_in_range() {
        for d in [1u32, 2, 3, 7, 30, 90, 180, 364, 365] {
            let tw = TimeWindow::new(d);
            assert!(tw.is_valid(), "expected {} to be valid", d);
        }
    }

    #[test]
    fn is_valid_rejects_out_of_range() {
        for d in [0u32, 366, 500, 1000, u32::MAX] {
            let tw = TimeWindow::new(d);
            assert!(!tw.is_valid(), "expected {} to be invalid", d);
        }
    }

    #[test]
    fn try_new_returns_none_for_invalid() {
        assert!(TimeWindow::try_new(0).is_none());
        assert!(TimeWindow::try_new(366).is_none());
        assert!(TimeWindow::try_new(1).is_some());
        assert!(TimeWindow::try_new(365).is_some());
    }

    #[test]
    fn default_is_three_days() {
        assert_eq!(TimeWindow::default().within_days, 3);
        assert!(TimeWindow::default().is_valid());
    }

    #[test]
    fn display_format() {
        assert_eq!(format!("{}", TimeWindow::new(3)), "within_3_days");
        assert_eq!(format!("{}", TimeWindow::new(30)), "within_30_days");
    }

    #[test]
    fn parse_within_format() {
        let tw: TimeWindow = "within_3_days".parse().unwrap();
        assert_eq!(tw.within_days, 3);
        let tw: TimeWindow = "within 7 days".parse().unwrap();
        assert_eq!(tw.within_days, 7);
        let tw: TimeWindow = "14".parse().unwrap();
        assert_eq!(tw.within_days, 14);
    }

    #[test]
    fn parse_invalid_returns_err() {
        let err = "0".parse::<TimeWindow>().unwrap_err();
        assert_eq!(err.0, 0);
        assert!(format!("{}", err).contains("超出"));
        let err = "500".parse::<TimeWindow>().unwrap_err();
        assert_eq!(err.0, 500);
    }
}
