//! Annualized return of assets ("TRI", the money-weighted return a spreadsheet's XIRR gives):
//! the yearly rate at which the money put in (purchases, fees included) would have grown into
//! what came out (sales and dividends, net of fees) plus what is held today.
//!
//! Unlike the unrealized gain, it accounts for when the money was put in: 1 000 € gained on
//! money invested five years ago is not worth 1 000 € gained last month.

use crate::analytics::valuation;
use crate::model::{Asset, TradeSide};
use crate::ownership::Holder;
use crate::snapshot::Snapshot;
use crate::{Date, Decimal, Money};

/// Below a year of history, an annualized rate means little (a 3 % rise in a month would show
/// as +40 %/year): it is not given.
const MIN_DAYS: i32 = 365;

#[derive(Debug, Clone, PartialEq)]
pub struct Performance {
    /// Annualized return in % (7.2 = +7.2 % a year). `None`: less than a year since the first
    /// purchase, a held asset without price, or no rate found.
    pub annual_pct: Option<f64>,
    /// Dividends received, net of fees and taxes withheld, in the reference currency.
    pub dividends: Money,
    /// Date of the first purchase taken into account.
    pub since: Date,
}

/// Performance of the assets `include` accepts, for `holder` (`None`: everyone, full amounts),
/// on `today`: every trade up to `today` (sold assets included) and the value held today.
/// `None` when the holder never traded any of them.
///
/// Each trade counts at the holder's share and is converted at the rate of its day (a trade
/// without rate is left out, as in the cost basis).
pub fn performance(
    s: &Snapshot,
    holder: Option<Holder>,
    today: Date,
    include: impl Fn(&Asset) -> bool,
) -> Option<Performance> {
    let mut flows: Vec<(Date, f64)> = Vec::new();
    let mut dividends = Decimal::ZERO;
    let mut price_missing = false;
    let mut final_value = Money::ZERO;
    for asset in s.assets.iter().filter(|asset| include(asset)) {
        let mut traded = false;
        for trade in s
            .trades_of(asset.id)
            .iter()
            .take_while(|trade| trade.date <= today)
        {
            let Some(share) = s.share_for(&trade.owners, holder) else {
                continue;
            };
            traded = true;
            let Some(rate) = s.fx_rate(&trade.currency, s.reference_currency(), trade.date) else {
                continue;
            };
            let amount = share.apply_decimal(trade.cash_flow()) * rate;
            if trade.side == TradeSide::Dividend {
                dividends += amount;
            }
            flows.push((trade.date, to_f64(amount)));
        }
        if !traded {
            continue;
        }
        if let Some(position) = valuation::position_at(s, asset, today, holder) {
            price_missing |= position.price.is_none();
            final_value += position.value;
        }
    }
    let since = flows
        .iter()
        .filter(|(_, amount)| *amount < 0.0)
        .map(|(date, _)| *date)
        .min()?;
    flows.push((today, final_value.to_f64()));

    let long_enough = days_between(since, today) >= MIN_DAYS;
    let annual_pct = (long_enough && !price_missing)
        .then(|| xirr(&flows))
        .flatten()
        .map(|rate| rate * 100.0);
    Some(Performance {
        annual_pct,
        dividends: Money::try_from_decimal(dividends).unwrap_or(Money::ZERO),
        since,
    })
}

/// The yearly rate `r` such that the flows, each discounted by `(1 + r)^(years since the first
/// flow)`, add up to zero (negative: money put in; positive: money taken out or still held).
/// `None` without both money in and money out, or when no rate between −99.99 % and +1 000 000 %
/// solves it.
pub fn xirr(flows: &[(Date, f64)]) -> Option<f64> {
    if !flows.iter().any(|(_, amount)| *amount < 0.0)
        || !flows.iter().any(|(_, amount)| *amount > 0.0)
    {
        return None;
    }
    let start = flows.iter().map(|(date, _)| *date).min()?;
    let timed: Vec<(f64, f64)> = flows
        .iter()
        .map(|(date, amount)| (f64::from(days_between(start, *date)) / 365.0, *amount))
        .collect();
    let npv = |rate: f64| -> f64 {
        timed
            .iter()
            .map(|(years, amount)| amount / (1.0 + rate).powf(*years))
            .sum()
    };

    // Bisection: robust whatever the flows (Newton can wander off with irregular ones). The
    // value at −99.99 % and at the upper bound must have opposite signs.
    let mut low = -0.9999;
    let mut high = 1.0;
    let low_value = npv(low);
    while npv(high).signum() == low_value.signum() {
        high *= 10.0;
        if high > 10_000.0 {
            return None;
        }
    }
    for _ in 0..200 {
        let middle = (low + high) / 2.0;
        let value = npv(middle);
        if value == 0.0 || (high - low) < 1e-12 {
            return Some(middle);
        }
        if value.signum() == low_value.signum() {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some((low + high) / 2.0)
}

/// Days from `start` to `end` (a civil span is in days).
fn days_between(start: Date, end: Date) -> i32 {
    start.until(end).map_or(0, |span| span.get_days())
}

fn to_f64(value: Decimal) -> f64 {
    use rust_decimal::prelude::ToPrimitive;
    value.to_f64().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AssetType, TradeSide};
    use crate::test_support::SnapshotBuilder;

    fn close(actual: Option<f64>, expected: f64) {
        let actual = actual.expect("a rate");
        assert!(
            (actual - expected).abs() < 0.01,
            "{actual} instead of {expected}"
        );
    }

    #[test]
    fn xirr_of_simple_flows() {
        // 1 000 put in, 1 100 a year later: 10 %.
        close(
            xirr(&[(date(2023, 1, 1), -1000.0), (date(2024, 1, 1), 1100.0)]).map(|r| r * 100.0),
            10.0,
        );
        // Spreadsheet example: XIRR = 37.34 %.
        close(
            xirr(&[
                (date(2008, 1, 1), -10000.0),
                (date(2008, 3, 1), 2750.0),
                (date(2008, 10, 30), 4250.0),
                (date(2009, 2, 15), 3250.0),
                (date(2009, 4, 1), 2750.0),
            ])
            .map(|r| r * 100.0),
            37.34,
        );
        // A loss.
        close(
            xirr(&[(date(2021, 1, 1), -1000.0), (date(2023, 1, 1), 810.0)]).map(|r| r * 100.0),
            -10.0,
        );
        // Nothing came out, or nothing went in.
        assert_eq!(xirr(&[(date(2023, 1, 1), -1000.0)]), None);
        assert_eq!(xirr(&[(date(2023, 1, 1), 1000.0)]), None);
    }

    #[test]
    fn the_timing_of_purchases_matters() {
        // Two purchases of 1 000: one two years ago, one a year ago, both worth 1 100 each
        // today. Unrealized gain: +10 %, but the first one took twice as long.
        let s = SnapshotBuilder::new()
            .owner(1, "A")
            .asset(1, AssetType::Etf, "ETF")
            .trade(1, 1, date(2023, 1, 1), TradeSide::Buy, "10", "100")
            .trade(1, 1, date(2024, 1, 1), TradeSide::Buy, "10", "100")
            .price(1, date(2025, 1, 1), "110")
            .build();
        let performance = performance(&s, None, date(2025, 1, 1), |_| true).unwrap();
        assert_eq!(performance.since, date(2023, 1, 1));
        assert_eq!(performance.dividends, Money::ZERO);
        // Between 2.5 % (both over two years) and 10 % (both over one year).
        let rate = performance.annual_pct.unwrap();
        assert!(rate > 6.0 && rate < 7.0, "{rate}");
    }

    #[test]
    fn dividends_count_and_are_added_up() {
        // 1 000 in two years ago, 50 of dividend each year (net of 5 withheld), worth 1 000
        // today: 5 % a year.
        let s = SnapshotBuilder::new()
            .owner(1, "A")
            .asset(1, AssetType::Stock, "Action")
            .trade(1, 1, date(2023, 1, 1), TradeSide::Buy, "10", "100")
            .trade_with_fees(1, 1, date(2024, 1, 1), TradeSide::Dividend, "1", "55", 500)
            .trade_with_fees(1, 1, date(2025, 1, 1), TradeSide::Dividend, "1", "55", 500)
            .price(1, date(2025, 1, 1), "100")
            .build();
        let performance = performance(&s, None, date(2025, 1, 1), |_| true).unwrap();
        assert_eq!(performance.dividends, Money::from_cents(10_000));
        close(performance.annual_pct, 5.0);
    }

    #[test]
    fn sold_assets_and_shares_count() {
        // Bought 1 000 together (half each), sold 1 210 two years later (no 29 February in between): 10 % a year, and
        // each half earned the same rate.
        let s = SnapshotBuilder::new()
            .owner(1, "A")
            .owner(2, "B")
            .asset(1, AssetType::Gold, "Or")
            .trade_shared(
                &[(1, 5_000), (2, 5_000)],
                1,
                date(2021, 1, 1),
                TradeSide::Buy,
                "1",
                "1000",
            )
            .trade_shared(
                &[(1, 5_000), (2, 5_000)],
                1,
                date(2023, 1, 1),
                TradeSide::Sell,
                "1",
                "1210",
            )
            .build();
        let all = performance(&s, None, date(2023, 6, 1), |_| true).unwrap();
        close(all.annual_pct, 10.0);
        let half = performance(&s, Some(Holder::Owner(2)), date(2023, 6, 1), |_| true).unwrap();
        close(half.annual_pct, 10.0);
    }

    #[test]
    fn not_given_before_a_year_nor_without_price() {
        let s = SnapshotBuilder::new()
            .owner(1, "A")
            .owner(2, "B")
            .asset(1, AssetType::Etf, "ETF")
            .asset(2, AssetType::Watch, "Montre")
            .trade(1, 1, date(2025, 1, 1), TradeSide::Buy, "10", "100")
            .price(1, date(2025, 6, 1), "120")
            .trade(1, 2, date(2020, 1, 1), TradeSide::Buy, "1", "5000")
            .build();
        let recent = performance(&s, None, date(2025, 6, 1), |asset| asset.id == 1).unwrap();
        assert_eq!(recent.annual_pct, None);
        assert_eq!(recent.since, date(2025, 1, 1));
        // The watch has no price: its value is unknown.
        let watch = performance(&s, None, date(2025, 6, 1), |asset| asset.id == 2).unwrap();
        assert_eq!(watch.annual_pct, None);
        // B never traded.
        assert_eq!(
            performance(&s, Some(Holder::Owner(2)), date(2025, 6, 1), |_| true),
            None
        );
    }
}
