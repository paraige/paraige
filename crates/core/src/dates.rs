//! Calendar dates, months, and month arithmetic compatible with Java's `LocalDate`.

use std::fmt;

use anyhow::{Context as _, bail};

pub use jiff::civil::Date;

/// Today in the local time zone.
pub fn today() -> Date {
    jiff::ZonedDateTime::now().date()
}

/// A month of a year, like Java's `YearMonth`. Ordered chronologically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct YearMonth {
    pub year: i16,
    /// 1 = January … 12 = December.
    pub month: i8,
}

impl YearMonth {
    /// Panics if `month` is not in 1..=12 (programming error).
    pub fn new(year: i16, month: i8) -> YearMonth {
        assert!((1..=12).contains(&month), "invalid month: {month}");
        YearMonth { year, month }
    }

    pub fn of(date: Date) -> YearMonth {
        YearMonth::new(date.year(), date.month())
    }

    pub fn current() -> YearMonth {
        YearMonth::of(today())
    }

    pub fn first_day(self) -> Date {
        jiff::civil::date(self.year, self.month, 1)
    }

    pub fn last_day(self) -> Date {
        self.first_day().last_of_month()
    }

    pub fn next(self) -> YearMonth {
        YearMonth::from_index(self.index() + 1)
    }

    pub fn prev(self) -> YearMonth {
        YearMonth::from_index(self.index() - 1)
    }

    /// Parses "2025-03".
    pub fn parse(text: &str) -> anyhow::Result<YearMonth> {
        let (year, month) = text
            .split_once('-')
            .with_context(|| format!("invalid month {text:?}, expected YYYY-MM"))?;
        let year: i16 = year
            .parse()
            .with_context(|| format!("invalid year in {text:?}"))?;
        let month: i8 = month
            .parse()
            .with_context(|| format!("invalid month in {text:?}"))?;
        if !(1..=12).contains(&month) {
            bail!("invalid month in {text:?}: {month}");
        }
        Ok(YearMonth::new(year, month))
    }

    /// Every month from `from` to `to`, both included. Empty if `from` is after `to`.
    pub fn range_inclusive(from: YearMonth, to: YearMonth) -> Vec<YearMonth> {
        (from.index()..=to.index())
            .map(YearMonth::from_index)
            .collect()
    }

    /// Number of months since year 0: makes month arithmetic simple.
    fn index(self) -> i32 {
        i32::from(self.year) * 12 + i32::from(self.month) - 1
    }

    fn from_index(index: i32) -> YearMonth {
        let year = i16::try_from(index.div_euclid(12)).expect("year out of range");
        let month = (index.rem_euclid(12) + 1) as i8;
        YearMonth::new(year, month)
    }
}

impl fmt::Display for YearMonth {
    /// "2025-03"
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

/// Whole months between two dates, like Java `ChronoUnit.MONTHS.between`: a month only counts
/// once its day is reached (Jan 15 -> Mar 10 = 1). Negative when `end` is before `start`.
pub fn months_between(start: Date, end: Date) -> i32 {
    // Same formula as Java `LocalDate.monthsUntil`.
    let packed = |date: Date| YearMonth::of(date).index() * 32 + i32::from(date.day());
    (packed(end) - packed(start)) / 32
}

/// `date` + `months` months, clamping the day to the end of the month
/// (Jan 31 + 1 month = Feb 28 or 29), like Java `plusMonths`.
pub fn add_months(date: Date, months: i32) -> Date {
    let first_day = YearMonth::from_index(YearMonth::of(date).index() + months).first_day();
    let day = date.day().min(first_day.days_in_month());
    jiff::civil::date(first_day.year(), first_day.month(), day)
}

/// `date` + `days` days (negative to go back).
pub fn add_days(date: Date, days: i64) -> Date {
    date.checked_add(jiff::Span::new().days(days))
        .unwrap_or(date)
}

/// Monday = 0 … Sunday = 6.
pub fn weekday_index(date: Date) -> usize {
    date.weekday().to_monday_zero_offset() as usize
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn months_between_counts_whole_months_like_java() {
        assert_eq!(months_between(date(2024, 1, 15), date(2024, 3, 10)), 1);
        assert_eq!(months_between(date(2024, 1, 15), date(2024, 3, 15)), 2);
        assert_eq!(months_between(date(2024, 1, 31), date(2024, 2, 29)), 0);
        assert_eq!(months_between(date(2024, 3, 10), date(2024, 1, 15)), -1);
        assert_eq!(months_between(date(2023, 12, 1), date(2025, 1, 1)), 13);
    }

    #[test]
    fn add_months_clamps_the_day() {
        assert_eq!(add_months(date(2024, 1, 31), 1), date(2024, 2, 29));
        assert_eq!(add_months(date(2023, 1, 31), 1), date(2023, 2, 28));
        assert_eq!(add_months(date(2024, 11, 15), 3), date(2025, 2, 15));
        assert_eq!(add_months(date(2024, 1, 15), -2), date(2023, 11, 15));
    }

    #[test]
    fn year_month_navigation() {
        assert_eq!(YearMonth::new(2024, 12).next(), YearMonth::new(2025, 1));
        assert_eq!(YearMonth::new(2025, 1).prev(), YearMonth::new(2024, 12));
        assert_eq!(YearMonth::new(2024, 2).first_day(), date(2024, 2, 1));
        assert_eq!(YearMonth::new(2024, 2).last_day(), date(2024, 2, 29));
        assert_eq!(YearMonth::of(date(2025, 3, 14)), YearMonth::new(2025, 3));
        assert!(YearMonth::new(2024, 12) < YearMonth::new(2025, 1));
    }

    #[test]
    fn year_month_parse_and_display() {
        assert_eq!(
            YearMonth::parse("2025-03").unwrap(),
            YearMonth::new(2025, 3)
        );
        assert_eq!(YearMonth::new(2025, 3).to_string(), "2025-03");
        assert!(YearMonth::parse("2025-13").is_err());
        assert!(YearMonth::parse("2025-00").is_err());
        assert!(YearMonth::parse("2025").is_err());
        assert!(YearMonth::parse("abcd-01").is_err());
    }

    #[test]
    fn range_inclusive_spans_years() {
        let months = YearMonth::range_inclusive(YearMonth::new(2024, 11), YearMonth::new(2025, 2));
        assert_eq!(
            months,
            vec![
                YearMonth::new(2024, 11),
                YearMonth::new(2024, 12),
                YearMonth::new(2025, 1),
                YearMonth::new(2025, 2),
            ]
        );
        assert!(
            YearMonth::range_inclusive(YearMonth::new(2025, 2), YearMonth::new(2025, 1)).is_empty()
        );
    }

    #[test]
    fn weekday_index_starts_on_monday() {
        assert_eq!(weekday_index(date(2025, 3, 10)), 0); // Monday
        assert_eq!(weekday_index(date(2025, 3, 16)), 6); // Sunday
    }
}
