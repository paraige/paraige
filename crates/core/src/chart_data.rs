//! Pure helpers preparing chart data (tested without the UI).

use crate::Date;
use crate::dates::add_months;

/// Time span of an evolution chart: "1 an", "3 ans", "5 ans", "Tout".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PeriodRange {
    OneYear,
    ThreeYears,
    #[default]
    FiveYears,
    All,
}

impl PeriodRange {
    pub const ALL: [PeriodRange; 4] = [
        PeriodRange::OneYear,
        PeriodRange::ThreeYears,
        PeriodRange::FiveYears,
        PeriodRange::All,
    ];

    pub fn i18n_key(self) -> &'static str {
        match self {
            PeriodRange::OneYear => "period.1y",
            PeriodRange::ThreeYears => "period.3y",
            PeriodRange::FiveYears => "period.5y",
            PeriodRange::All => "period.all",
        }
    }

    /// First day shown: `today` minus N years, or the first data date for "All"
    /// (`today` when there is no data at all).
    pub fn start(self, today: Date, first_data_date: Option<Date>) -> Date {
        let years = match self {
            PeriodRange::OneYear => 1,
            PeriodRange::ThreeYears => 3,
            PeriodRange::FiveYears => 5,
            PeriodRange::All => return first_data_date.unwrap_or(today).min(today),
        };
        add_months(today, -12 * years)
    }
}

/// Reduces a long series to at most `max_points` points: the series is cut into regular
/// buckets and the **last** point of each bucket is kept (right for balances, which change in
/// steps). The very last point is always kept. 20 years of daily values -> ~400 points.
pub fn downsample_last(dates: &[Date], values: &[f64], max_points: usize) -> (Vec<Date>, Vec<f64>) {
    assert_eq!(dates.len(), values.len(), "one value per date");
    let len = dates.len();
    if max_points == 0 || len <= max_points {
        return (dates.to_vec(), values.to_vec());
    }
    let mut kept_dates = Vec::with_capacity(max_points);
    let mut kept_values = Vec::with_capacity(max_points);
    for bucket in 1..=max_points {
        // Last index of the bucket: the buckets split 0..len evenly, the last ends at len - 1.
        let index = bucket * len / max_points - 1;
        kept_dates.push(dates[index]);
        kept_values.push(values[index]);
    }
    (kept_dates, kept_values)
}

/// Cumulative sums for a stacked area chart: series k becomes series 0 + … + k (point by
/// point). The chart draws them from the highest to the lowest, each filled from the axis.
pub fn stack_cumulative(series: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let mut stacked: Vec<Vec<f64>> = Vec::with_capacity(series.len());
    for values in series {
        let next = match stacked.last() {
            Some(below) => values
                .iter()
                .zip(below)
                .map(|(value, base)| value + base)
                .collect(),
            None => values.clone(),
        };
        stacked.push(next);
    }
    stacked
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn period_start() {
        let today = date(2025, 3, 14);
        assert_eq!(PeriodRange::OneYear.start(today, None), date(2024, 3, 14));
        assert_eq!(PeriodRange::FiveYears.start(today, None), date(2020, 3, 14));
        assert_eq!(
            PeriodRange::All.start(today, Some(date(2011, 6, 1))),
            date(2011, 6, 1)
        );
        assert_eq!(PeriodRange::All.start(today, None), today);
        assert_eq!(PeriodRange::default(), PeriodRange::FiveYears);
    }

    #[test]
    fn downsample_keeps_short_series_whole() {
        let dates = [date(2025, 1, 1), date(2025, 1, 2)];
        let (d, v) = downsample_last(&dates, &[1.0, 2.0], 400);
        assert_eq!(d.len(), 2);
        assert_eq!(v, [1.0, 2.0]);
    }

    #[test]
    fn downsample_keeps_the_last_point_of_each_bucket() {
        let mut dates = Vec::new();
        let mut day = date(2005, 1, 1);
        for _ in 0..7300 {
            dates.push(day);
            day = day.tomorrow().unwrap();
        }
        let values: Vec<f64> = (0..7300).map(f64::from).collect();
        let (d, v) = downsample_last(&dates, &values, 400);
        assert_eq!(d.len(), 400);
        assert_eq!(v.len(), 400);
        assert_eq!(*v.last().unwrap(), 7299.0, "last point always kept");
        assert_eq!(*d.last().unwrap(), *dates.last().unwrap());
        assert!(
            v.windows(2).all(|pair| pair[0] < pair[1]),
            "order preserved"
        );
        assert_eq!(v[0], 17.0, "first bucket ends at index 7300/400 - 1");
    }

    #[test]
    fn stacks_series_cumulatively() {
        let stacked = stack_cumulative(&[vec![1.0, 2.0], vec![10.0, 20.0], vec![100.0, 200.0]]);
        assert_eq!(
            stacked,
            vec![vec![1.0, 2.0], vec![11.0, 22.0], vec![111.0, 222.0]]
        );
        assert!(stack_cumulative(&[]).is_empty());
    }
}
