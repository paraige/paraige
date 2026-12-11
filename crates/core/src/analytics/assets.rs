//! Assets page: value of the holdings today (by type or by asset), cost and unrealized gain,
//! daily evolution (RUST/09-actifs.md).

use std::collections::HashMap;

use crate::analytics::{performance, valuation};
use crate::chart_data::PeriodRange;
use crate::ids::{AssetId, OwnerId};
use crate::model::{AssetType, TradeSide};
use crate::ownership::Holder;
use crate::snapshot::Snapshot;
use crate::{Date, Decimal, Money};

/// Filters of the Assets page (also set from the Home page).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssetsFilter {
    /// `None` = every type: one row per type. A type: one row per asset.
    pub asset_type: Option<AssetType>,
    /// `None` = every owner (full values).
    pub owner: Option<Holder>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HoldingKey {
    Type(AssetType),
    Asset(AssetId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct HoldingRow {
    pub key: HoldingKey,
    /// Owners holding a non-zero quantity (asset rows, without owner filter).
    pub holders: Vec<OwnerId>,
    /// Asset rows only.
    pub quantity: Option<Decimal>,
    /// Unit price in the reference currency.
    pub price: Option<Decimal>,
    pub price_date: Option<Date>,
    /// The price as known, when in another currency: (price, code).
    pub native_price: Option<(Decimal, String)>,
    pub value: Money,
    /// Cost of what is still held (average-cost method).
    pub invested: Money,
    /// value − invested.
    pub gain: Money,
    /// gain / invested × 100; `None` when nothing was invested.
    pub gain_pct: Option<f64>,
    /// Annualized return (money-weighted, sales and dividends included), in %; `None` under a
    /// year of history (`performance::performance`). For a type: its assets sold since too.
    pub annual_pct: Option<f64>,
    /// Dividends received, net.
    pub dividends: Money,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AssetsView {
    /// Non-zero values, largest first.
    pub rows: Vec<HoldingRow>,
    pub total: Money,
    pub total_invested: Money,
    /// Annualized return of everything shown (sold assets of the scope included).
    pub total_annual_pct: Option<f64>,
    pub total_dividends: Money,
    /// Types with at least one non-zero position (the type tabs).
    pub available_types: Vec<AssetType>,
    pub chart_start: Date,
    /// Types (all types) or assets (one type) in stable order; values[i] = day chart_start + i.
    /// Includes holdings sold since, so that the past is right; all-zero series are left out.
    pub series: Vec<(HoldingKey, Vec<f64>)>,
}

pub fn assets_view(
    s: &Snapshot,
    filter: &AssetsFilter,
    range: PeriodRange,
    today: Date,
) -> AssetsView {
    let positions = valuation::positions_at(s, today, filter.owner);
    let mut available_types: Vec<AssetType> = Vec::new();
    for asset_type in AssetType::ALL {
        if positions
            .iter()
            .any(|position| position.asset_type == asset_type)
        {
            available_types.push(asset_type);
        }
    }

    let mut rows: Vec<HoldingRow> = Vec::new();
    match filter.asset_type {
        None => {
            let mut by_type: HashMap<AssetType, (Money, Money)> = HashMap::new();
            for position in &positions {
                let (_, invested) = cost_basis(s, position.asset_id, filter.owner, today);
                let entry = by_type.entry(position.asset_type).or_default();
                entry.0 += position.value;
                entry.1 += invested;
            }
            for (asset_type, (value, invested)) in by_type {
                let mut row = holding(HoldingKey::Type(asset_type), value, invested);
                with_performance(
                    &mut row,
                    performance::performance(s, filter.owner, today, |asset| {
                        asset.asset_type == asset_type
                    }),
                );
                rows.push(row);
            }
        }
        Some(asset_type) => {
            for position in positions
                .iter()
                .filter(|position| position.asset_type == asset_type)
            {
                let (_, invested) = cost_basis(s, position.asset_id, filter.owner, today);
                let mut row = holding(
                    HoldingKey::Asset(position.asset_id),
                    position.value,
                    invested,
                );
                row.quantity = Some(position.quantity);
                row.price = position.price;
                row.price_date = position.price_date;
                row.native_price = position.native_price.clone();
                with_performance(
                    &mut row,
                    performance::performance(s, filter.owner, today, |asset| {
                        asset.id == position.asset_id
                    }),
                );
                if filter.owner.is_none() {
                    row.holders = holders(s, position.asset_id, today);
                }
                rows.push(row);
            }
        }
    }
    rows.retain(|row| !row.value.is_zero());
    rows.sort_by_key(|row| std::cmp::Reverse(row.value)); // largest first
    let total = rows.iter().map(|row| row.value).sum();
    let total_invested = rows.iter().map(|row| row.invested).sum();
    let total_performance = performance::performance(s, filter.owner, today, |asset| {
        filter
            .asset_type
            .is_none_or(|asset_type| asset.asset_type == asset_type)
    });

    // Every asset of the shown scope that the owner ever traded, sold ones included.
    let charted: Vec<(AssetId, AssetType)> = s
        .assets
        .iter()
        .filter(|asset| {
            filter
                .asset_type
                .is_none_or(|asset_type| asset.asset_type == asset_type)
        })
        .filter(|asset| {
            s.trades_of(asset.id)
                .iter()
                .any(|trade| s.share_for(&trade.owners, filter.owner).is_some())
        })
        .map(|asset| (asset.id, asset.asset_type))
        .collect();
    let first_trade = charted
        .iter()
        .filter_map(|(asset_id, _)| s.trades_of(*asset_id).first())
        .map(|trade| trade.date)
        .min();
    let chart_start = range.start(today, first_trade);
    let series = match filter.asset_type {
        None => AssetType::ALL
            .into_iter()
            .map(|asset_type| {
                let mut total: Vec<f64> = Vec::new();
                for (asset_id, _) in charted.iter().filter(|(_, t)| *t == asset_type) {
                    let values =
                        position_daily_values(s, filter.owner, *asset_id, chart_start, today);
                    add_into(&mut total, &values);
                }
                (HoldingKey::Type(asset_type), total)
            })
            .collect::<Vec<_>>(),
        Some(_) => charted
            .iter()
            .map(|(asset_id, _)| {
                let values = position_daily_values(s, filter.owner, *asset_id, chart_start, today);
                (HoldingKey::Asset(*asset_id), values)
            })
            .collect(),
    };
    let series = series
        .into_iter()
        .filter(|(_, values)| values.iter().any(|value| *value != 0.0))
        .collect();

    AssetsView {
        rows,
        total,
        total_invested,
        total_annual_pct: total_performance
            .as_ref()
            .and_then(|performance| performance.annual_pct),
        total_dividends: total_performance.map_or(Money::ZERO, |performance| performance.dividends),
        available_types,
        chart_start,
        series,
    }
}

fn holding(key: HoldingKey, value: Money, invested: Money) -> HoldingRow {
    let gain = value - invested;
    HoldingRow {
        key,
        holders: Vec::new(),
        quantity: None,
        price: None,
        price_date: None,
        native_price: None,
        value,
        invested,
        gain,
        gain_pct: (!invested.is_zero()).then(|| gain.to_f64() / invested.to_f64() * 100.0),
        annual_pct: None,
        dividends: Money::ZERO,
    }
}

fn with_performance(row: &mut HoldingRow, performance: Option<performance::Performance>) {
    if let Some(performance) = performance {
        row.annual_pct = performance.annual_pct;
        row.dividends = performance.dividends;
    }
}

/// Owners holding a non-zero quantity of the asset on `date`, sorted by name.
pub(crate) fn holders(s: &Snapshot, asset_id: AssetId, date: Date) -> Vec<OwnerId> {
    s.owners
        .iter()
        .filter(|owner| {
            !valuation::quantity_at(s, Some(Holder::Owner(owner.id)), asset_id, date).is_zero()
        })
        .map(|owner| owner.id)
        .collect()
}

/// Adds `values` into `total` point by point (growing it if needed).
fn add_into(total: &mut Vec<f64>, values: &[f64]) {
    if total.len() < values.len() {
        total.resize(values.len(), 0.0);
    }
    for (sum, value) in total.iter_mut().zip(values) {
        *sum += value;
    }
}

/// Value of a position each day from `start` to `end` (inclusive): quantity held that day ×
/// last price on or before that day (any currency, converted at the rate of the day); zero
/// before the first price and on a day without rate. With an owner filter, each trade counts
/// for that owner's share only.
///
/// Fast: dates of trades and prices become day numbers once, and the value is recomputed only
/// when the quantity or the price changes (500 positions × 20 years in a few milliseconds).
pub fn position_daily_values(
    s: &Snapshot,
    owner: Option<Holder>,
    asset_id: AssetId,
    start: Date,
    end: Date,
) -> Vec<f64> {
    let Some(day_count) = days_between(start, end).map(|days| days + 1) else {
        return Vec::new();
    };
    let trades: Vec<(i64, Decimal)> = s
        .trades_of(asset_id)
        .iter()
        .filter(|trade| trade.date <= end)
        .filter_map(|trade| {
            let share = s.share_for(&trade.owners, owner)?;
            Some((
                day_number(start, trade.date),
                share.apply_decimal(trade.signed_quantity()),
            ))
        })
        .collect();
    let prices: Vec<(i64, Decimal, &str)> = s
        .quotes_of(asset_id)
        .iter()
        .filter(|price| price.date <= end)
        .map(|price| {
            (
                day_number(start, price.date),
                price.price,
                price.currency.as_str(),
            )
        })
        .collect();
    // Rate of each day, per currency of the prices (none for the reference currency).
    let mut rates: HashMap<&str, Vec<Option<Decimal>>> = HashMap::new();
    for (_, _, currency) in &prices {
        if !rates.contains_key(currency)
            && let Some(daily) = s.daily_rates(currency, start, end)
        {
            rates.insert(currency, daily);
        }
    }

    let mut values = vec![0.0; day_count as usize];
    let (mut next_trade, mut next_price) = (0, 0);
    let mut quantity = Decimal::ZERO;
    let mut price: Option<(Decimal, &str)> = None;
    let mut value = 0.0;
    for (day, slot) in values.iter_mut().enumerate() {
        let day = day as i64;
        let mut changed = false;
        while next_trade < trades.len() && trades[next_trade].0 <= day {
            quantity += trades[next_trade].1;
            next_trade += 1;
            changed = true;
        }
        while next_price < prices.len() && prices[next_price].0 <= day {
            price = Some((prices[next_price].1, prices[next_price].2));
            next_price += 1;
            changed = true;
        }
        // A foreign price moves with the rate every day.
        let foreign = price.and_then(|(_, currency)| rates.get(currency));
        if changed || foreign.is_some() {
            value = match (price, foreign) {
                (None, _) => 0.0,
                (Some((price, _)), None) => decimal_to_f64(quantity * price),
                (Some((price, _)), Some(daily)) => {
                    daily[day as usize].map_or(0.0, |rate| decimal_to_f64(quantity * price * rate))
                }
            };
        }
        *slot = value;
    }
    values
}

/// Days from `start` to `date` (negative before `start`).
fn day_number(start: Date, date: Date) -> i64 {
    start
        .until(date)
        .map_or(0, |span| i64::from(span.get_days()))
}

/// Days from `start` to `end`; `None` if `end` is before `start`.
fn days_between(start: Date, end: Date) -> Option<i64> {
    let days = day_number(start, end);
    (days >= 0).then_some(days)
}

/// Quantity still held and its cost on `date`, by the average-cost method over the trades
/// (sorted by date) dated on or before it:
/// - purchase: cost += quantity × price + fees; quantity += q;
/// - sale: cost −= cost × q / quantity before; quantity −= q.
///
/// With an owner filter, quantities and fees of each trade are × that owner's share.
///
/// The cost is in the reference currency: each purchase converted at the rate of its own day
/// (so the gain includes the currency's move since). A purchase without rate adds nothing to
/// the cost (alert "missing_fx_rate").
pub fn cost_basis(
    s: &Snapshot,
    asset_id: AssetId,
    owner: Option<Holder>,
    date: Date,
) -> (Decimal, Money) {
    let mut quantity = Decimal::ZERO;
    let mut cost = Decimal::ZERO;
    for trade in s
        .trades_of(asset_id)
        .iter()
        .take_while(|trade| trade.date <= date)
    {
        let Some(share) = s.share_for(&trade.owners, owner) else {
            continue;
        };
        let traded = share.apply_decimal(trade.quantity);
        match trade.side {
            TradeSide::Buy => {
                let paid = traded * trade.price + share.apply_decimal(trade.fees.to_decimal());
                if let Some(rate) = s.fx_rate(&trade.currency, s.reference_currency(), trade.date) {
                    cost += paid * rate;
                }
                quantity += traded;
            }
            TradeSide::Sell => {
                if !quantity.is_zero() {
                    cost -= cost * (traded / quantity).min(Decimal::ONE);
                }
                quantity -= traded;
            }
            TradeSide::Dividend => {}
        }
    }
    let cost = Money::try_from_decimal(cost.max(Decimal::ZERO)).unwrap_or(Money::ZERO);
    (quantity, cost)
}

fn decimal_to_f64(value: Decimal) -> f64 {
    use rust_decimal::prelude::ToPrimitive;
    value.to_f64().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::civil::date;

    use super::*;
    use crate::test_support::SnapshotBuilder;

    fn dec(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    #[test]
    fn daily_value_uses_the_quantity_of_the_day() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "World")
            .price(1, date(2025, 3, 1), "100")
            .trade(1, 1, date(2025, 3, 3), TradeSide::Buy, "2", "100")
            .price(1, date(2025, 3, 5), "110")
            .build();
        let values = position_daily_values(&s, None, 1, date(2025, 3, 1), date(2025, 3, 6));
        assert_eq!(values, [0.0, 0.0, 200.0, 200.0, 220.0, 220.0]);
    }

    #[test]
    fn daily_value_is_zero_after_a_full_sale() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "World")
            .price(1, date(2025, 1, 1), "10")
            .trade(1, 1, date(2025, 3, 1), TradeSide::Buy, "5", "10")
            .trade(1, 1, date(2025, 3, 3), TradeSide::Sell, "5", "10")
            .build();
        let values = position_daily_values(&s, None, 1, date(2025, 3, 1), date(2025, 3, 4));
        assert_eq!(values, [50.0, 50.0, 0.0, 0.0]);
    }

    #[test]
    fn daily_value_of_a_dollar_price_follows_the_rate() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "S&P 500")
            .price_in(1, date(2025, 3, 1), "10", "USD")
            .trade(1, 1, date(2025, 3, 1), TradeSide::Buy, "5", "10")
            .fx_rate("USD", date(2025, 3, 2), "0.9")
            .fx_rate("USD", date(2025, 3, 4), "0.8")
            .build();
        let values = position_daily_values(&s, None, 1, date(2025, 3, 1), date(2025, 3, 4));
        assert_eq!(values, [0.0, 45.0, 45.0, 40.0], "no rate on March 1st");
    }

    #[test]
    fn average_cost_method() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Etf, "World")
            .trade_with_fees(1, 1, date(2025, 1, 1), TradeSide::Buy, "10", "100", 100)
            .trade(1, 1, date(2025, 2, 1), TradeSide::Buy, "10", "120")
            .trade(1, 1, date(2025, 3, 1), TradeSide::Sell, "5", "130")
            .build();
        assert_eq!(
            cost_basis(&s, 1, None, date(2025, 2, 15)),
            (dec("20"), Money::from_cents(220_100))
        );
        assert_eq!(
            cost_basis(&s, 1, None, date(2025, 3, 15)),
            (dec("15"), Money::from_cents(165_075))
        );
    }

    fn sample() -> Snapshot {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .asset(1, AssetType::Etf, "World")
            .asset(2, AssetType::Etf, "Europe")
            .asset(3, AssetType::Gold, "Napoléon")
            .asset(4, AssetType::Watch, "Montre")
            .price(1, date(2025, 1, 1), "100")
            .price(2, date(2025, 1, 1), "50")
            .price(3, date(2025, 1, 1), "500")
            .trade(1, 1, date(2024, 1, 1), TradeSide::Buy, "10", "80")
            .trade(2, 2, date(2024, 6, 1), TradeSide::Buy, "4", "50")
            .trade_shared(
                &[(1, 5000), (2, 5000)],
                3,
                date(2024, 3, 1),
                TradeSide::Buy,
                "2",
                "400",
            )
            .trade(1, 4, date(2024, 3, 1), TradeSide::Buy, "1", "900")
            .build()
    }

    #[test]
    fn view_by_type_then_by_asset() {
        let s = sample();
        let today = date(2025, 6, 1);
        let all = assets_view(&s, &AssetsFilter::default(), PeriodRange::All, today);
        let keys: Vec<_> = all.rows.iter().map(|row| row.key).collect();
        assert_eq!(
            keys,
            [
                HoldingKey::Type(AssetType::Etf),
                HoldingKey::Type(AssetType::Gold)
            ]
        );
        assert_eq!(all.rows[0].value, Money::from_cents(120_000));
        assert_eq!(all.rows[0].invested, Money::from_cents(100_000));
        assert_eq!(all.rows[0].gain_pct, Some(20.0));
        assert_eq!(all.total, Money::from_cents(220_000));
        assert_eq!(
            all.available_types,
            [AssetType::Etf, AssetType::Gold, AssetType::Watch],
            "the watch without price is held: it has its tab, but no row (value 0)"
        );
        assert_eq!(all.chart_start, date(2024, 1, 1));

        let etf = AssetsFilter {
            asset_type: Some(AssetType::Etf),
            owner: None,
        };
        let view = assets_view(&s, &etf, PeriodRange::All, today);
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0].quantity, Some(dec("10")));
        assert_eq!(view.rows[0].holders, [1]);
        assert_eq!(view.series.len(), 2);
    }

    #[test]
    fn owner_filter_applies_trade_shares() {
        let s = sample();
        let eva_gold = AssetsFilter {
            asset_type: Some(AssetType::Gold),
            owner: Some(Holder::Owner(2)),
        };
        let view = assets_view(&s, &eva_gold, PeriodRange::All, date(2025, 6, 1));
        assert_eq!(view.rows[0].quantity, Some(dec("1")));
        assert_eq!(view.rows[0].value, Money::from_cents(50_000));
        assert_eq!(view.rows[0].invested, Money::from_cents(40_000));
        assert!(
            view.rows[0].holders.is_empty(),
            "holders are listed without owner filter only"
        );
    }

    #[test]
    fn gain_percentage_needs_an_investment() {
        let row = holding(
            HoldingKey::Type(AssetType::Car),
            Money::from_cents(100),
            Money::ZERO,
        );
        assert_eq!(row.gain_pct, None);
    }

    #[test]
    #[ignore = "performance check: cargo test -p paraige-core --release -- --ignored"]
    fn five_hundred_positions_over_twenty_years_are_fast() {
        let mut builder = SnapshotBuilder::new().owner(1, "Alex");
        let start = date(2005, 1, 1);
        for asset in 1..=500 {
            builder = builder.asset(asset, AssetType::Stock, "Stock").trade(
                1,
                asset,
                start,
                TradeSide::Buy,
                "1",
                "10",
            );
            for n in 0..240 {
                builder = builder.price(asset, crate::dates::add_months(start, n), "11");
            }
        }
        let s = builder.build();
        let filter = AssetsFilter {
            asset_type: Some(AssetType::Stock),
            owner: None,
        };
        let started = std::time::Instant::now();
        let view = assets_view(&s, &filter, PeriodRange::All, date(2025, 1, 1));
        let elapsed = started.elapsed();
        assert_eq!(view.series.len(), 500);
        assert!(elapsed.as_millis() < 10, "took {elapsed:?}");
    }
}
