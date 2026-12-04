//! Currencies: conversion of an amount to the reference currency (setting
//! `reference_currency`), and the exchange rates to fetch.
//!
//! Amounts stay stored in their own currency; they are converted when computed, at the rate of
//! their own date. Rates are euros per unit of a currency (ECB, through Frankfurter): any
//! conversion goes through the euro. A day without a rate (week-end, holiday) uses the last one
//! before it; a day before the first known rate has none (`None`: never a silent zero).

use std::collections::BTreeMap;

use jiff::civil::Weekday;

use crate::dates::add_days;
use crate::model::Tx;
use crate::snapshot::Snapshot;
use crate::{Date, Decimal, Money};

pub const EUR: &str = "EUR";

/// The currencies offered in the forms: the euro, then those the European Central Bank
/// publishes a daily rate for (and so that Paraige can convert), by code.
pub const CURRENCIES: [&str; 30] = [
    "EUR", "AUD", "BRL", "CAD", "CHF", "CNY", "CZK", "DKK", "GBP", "HKD", "HUF", "IDR", "ILS",
    "INR", "ISK", "JPY", "KRW", "MXN", "MYR", "NOK", "NZD", "PHP", "PLN", "RON", "SEK", "SGD",
    "THB", "TRY", "USD", "ZAR",
];

impl Snapshot {
    /// Currency of every total (Settings).
    pub fn reference_currency(&self) -> &str {
        &self.settings.reference_currency
    }

    /// Euros per unit of `currency` on `date`: 1 for EUR, else the last rate on or before that
    /// day. None before the first known rate.
    pub fn eur_per_unit(&self, currency: &str, date: Date) -> Option<Decimal> {
        if currency == EUR {
            return Some(Decimal::ONE);
        }
        let rates = self.fx_rates_of(currency);
        let after = rates.partition_point(|(day, _)| *day <= date);
        after.checked_sub(1).map(|index| rates[index].1)
    }

    /// Units of `to` for one unit of `from` on `date` (through the euro).
    pub fn fx_rate(&self, from: &str, to: &str, date: Date) -> Option<Decimal> {
        if from == to {
            return Some(Decimal::ONE);
        }
        let from_eur = self.eur_per_unit(from, date)?;
        let to_eur = self.eur_per_unit(to, date)?;
        from_eur.checked_div(to_eur)
    }

    /// `amount` in `from`, converted to `to` at the rate of `date`, rounded to the cent (half
    /// away from zero, like `Money`).
    pub fn convert_between(
        &self,
        amount: Money,
        from: &str,
        to: &str,
        date: Date,
    ) -> Option<Money> {
        if from == to {
            return Some(amount);
        }
        let rate = self.fx_rate(from, to, date)?;
        Money::try_from_decimal(amount.to_decimal().checked_mul(rate)?).ok()
    }

    /// `amount` in `currency`, in the reference currency at the rate of `date`.
    pub fn convert(&self, amount: Money, currency: &str, date: Date) -> Option<Money> {
        self.convert_between(amount, currency, self.reference_currency(), date)
    }

    /// Amount of a transaction in the reference currency, at the rate of its booking date: what
    /// every sum of transactions adds up (flows, budgets, recap, holidays…). None without rate:
    /// the transaction is left out of the sums (alert "missing_fx_rate").
    pub fn tx_amount(&self, tx: &Tx) -> Option<Money> {
        self.convert(tx.amount, &tx.currency, tx.booking_date)
    }

    /// Rate from `currency` to the reference currency for each day of `start..=end` (None for
    /// a day without rate), in one pass. None when `currency` is the reference currency (no
    /// conversion).
    pub fn daily_rates(
        &self,
        currency: &str,
        start: Date,
        end: Date,
    ) -> Option<Vec<Option<Decimal>>> {
        let reference = self.reference_currency();
        if currency == reference {
            return None;
        }
        let from_rates = self.daily_eur_per_unit(currency, start, end);
        let to_rates = self.daily_eur_per_unit(reference, start, end);
        let result = from_rates
            .into_iter()
            .zip(to_rates)
            .map(|(from, to)| from.zip(to).and_then(|(from, to)| from.checked_div(to)))
            .collect();
        Some(result)
    }

    /// Euros per unit of `currency` for each day of `start..=end`, in one pass over its rates.
    fn daily_eur_per_unit(&self, currency: &str, start: Date, end: Date) -> Vec<Option<Decimal>> {
        let rates = self.fx_rates_of(currency);
        let mut next = rates.partition_point(|(day, _)| *day <= start);
        let mut last = next.checked_sub(1).map(|index| rates[index].1);
        let mut result = Vec::new();
        let mut day = start;
        while day <= end {
            if currency == EUR {
                result.push(Some(Decimal::ONE));
            } else {
                while next < rates.len() && rates[next].0 <= day {
                    last = Some(rates[next].1);
                    next += 1;
                }
                result.push(last);
            }
            match day.tomorrow() {
                Ok(tomorrow) => day = tomorrow,
                Err(_) => break,
            }
        }
        result
    }

    /// A unit price in `currency`, in the reference currency at the rate of `date`. Not rounded:
    /// prices can have many decimals (a crypto worth a few cents).
    pub fn convert_price(&self, price: Decimal, currency: &str, date: Date) -> Option<Decimal> {
        let rate = self.fx_rate(currency, self.reference_currency(), date)?;
        price.checked_mul(rate)
    }
}

/// Currencies that need exchange rates, with the first day one is needed: every currency other
/// than EUR used by an account (its balances and transactions), a transaction, a loan, a trade
/// or a price, and the reference currency when it is not EUR (from the first day of any data).
pub fn currencies_needed(s: &Snapshot, today: Date) -> BTreeMap<String, Date> {
    let mut needed: BTreeMap<String, Date> = BTreeMap::new();
    let mut need = |currency: &str, date: Date| {
        if currency != EUR {
            let first = needed.entry(currency.to_string()).or_insert(date);
            *first = (*first).min(date);
        }
    };
    // Earliest dated data, whatever its currency: from then on, the reference currency is used.
    let mut earliest: Option<Date> = None;
    let mut seen = |date: Date| earliest = Some(earliest.map_or(date, |first| first.min(date)));

    for account in &s.accounts {
        let first_balance = s.balances_of(account.id).first().map(|point| point.date);
        for date in account.opened_on.into_iter().chain(first_balance) {
            need(&account.currency, date);
            seen(date);
        }
    }
    let account_currency: BTreeMap<_, &str> = s
        .accounts
        .iter()
        .map(|account| (account.id, account.currency.as_str()))
        .collect();
    // Sorted by date: the first transaction of each currency is its earliest one.
    let mut first_tx: BTreeMap<&str, Date> = BTreeMap::new();
    for tx in s.txs.all() {
        first_tx
            .entry(tx.currency.as_str())
            .or_insert(tx.booking_date);
        if let Some(currency) = account_currency.get(&tx.account_id) {
            first_tx.entry(currency).or_insert(tx.booking_date);
        }
    }
    for (currency, date) in first_tx {
        need(currency, date);
        seen(date);
    }
    for loan in &s.loans {
        need(&loan.currency, loan.start_date);
        seen(loan.start_date);
    }
    for trade in &s.trades {
        need(&trade.currency, trade.date);
        seen(trade.date);
    }
    for asset in &s.assets {
        for price in s
            .prices_of(asset.id)
            .first()
            .into_iter()
            .chain(s.other_prices_of(asset.id))
        {
            need(&price.currency, price.date);
            seen(price.date);
        }
    }
    need(s.reference_currency(), earliest.unwrap_or(today));
    for first in needed.values_mut() {
        *first = (*first).min(today);
    }
    needed
}

/// Rates of one currency to fetch, from `from` to `to` (included).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FxJob {
    pub currency: String,
    pub from: Date,
    pub to: Date,
}

/// Rates missing for the currencies needed: the days before the first stored rate, and the days
/// after the last one when a newer rate should be published by now. Nothing when only euros are
/// used (no request at all).
pub fn fx_jobs(s: &Snapshot, today: Date) -> Vec<FxJob> {
    let mut jobs = Vec::new();
    for (currency, first_needed) in currencies_needed(s, today) {
        let mut job = |from: Date, to: Date| {
            if from <= to {
                jobs.push(FxJob {
                    currency: currency.clone(),
                    from,
                    to,
                });
            }
        };
        match (
            s.fx_rates_of(&currency).first(),
            s.fx_rates_of(&currency).last(),
        ) {
            (Some((first, _)), Some((last, _))) => {
                if first_needed < *first {
                    job(first_needed, add_days(*first, -1));
                }
                if *last < last_published(today) {
                    job(add_days(*last, 1), today);
                }
            }
            _ => job(first_needed, today),
        }
    }
    jobs
}

/// Latest day whose ECB rate is surely published: the working day before `today` (the rate
/// of the day comes out in the afternoon). Saturday, Sunday and Monday: Friday.
pub(crate) fn last_published(today: Date) -> Date {
    let mut day = add_days(today, -1);
    while matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday) {
        day = add_days(day, -1);
    }
    day
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AccountType, AssetType, TradeSide};
    use crate::test_support::SnapshotBuilder;

    fn dec(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn rates() -> SnapshotBuilder {
        // Thursday 2025-06-05, Friday 2025-06-06; then Monday 2025-06-09.
        SnapshotBuilder::new()
            .fx_rate("USD", date(2025, 6, 5), "0.9")
            .fx_rate("USD", date(2025, 6, 6), "0.8")
            .fx_rate("USD", date(2025, 6, 9), "0.75")
            .fx_rate("CHF", date(2025, 6, 6), "1.25")
    }

    #[test]
    fn last_rate_on_or_before_the_day() {
        let s = rates().build();
        assert_eq!(s.eur_per_unit("EUR", date(1990, 1, 1)), Some(Decimal::ONE));
        assert_eq!(s.eur_per_unit("USD", date(2025, 6, 4)), None);
        assert_eq!(s.eur_per_unit("USD", date(2025, 6, 5)), Some(dec("0.9")));
        // Saturday and Sunday: Friday's rate.
        assert_eq!(s.eur_per_unit("USD", date(2025, 6, 7)), Some(dec("0.8")));
        assert_eq!(s.eur_per_unit("USD", date(2025, 6, 8)), Some(dec("0.8")));
        assert_eq!(s.eur_per_unit("USD", date(2026, 1, 1)), Some(dec("0.75")));
        assert_eq!(s.eur_per_unit("GBP", date(2025, 6, 6)), None);
    }

    #[test]
    fn converts_to_the_reference_currency_through_the_euro() {
        let s = rates().build();
        let usd = Money::from_cents(10_000);
        assert_eq!(s.reference_currency(), "EUR");
        assert_eq!(
            s.convert(usd, "USD", date(2025, 6, 7)),
            Some(Money::from_cents(8_000))
        );
        assert_eq!(s.convert(usd, "EUR", date(1990, 1, 1)), Some(usd));
        assert_eq!(s.convert(usd, "USD", date(2025, 6, 1)), None);
        // USD -> CHF: 0.8 / 1.25 = 0.64.
        assert_eq!(
            s.convert_between(usd, "USD", "CHF", date(2025, 6, 6)),
            Some(Money::from_cents(6_400))
        );

        let s = rates().reference_currency("CHF").build();
        assert_eq!(
            s.convert(Money::from_cents(-1_000), "EUR", date(2025, 6, 6)),
            Some(Money::from_cents(-800))
        );
        assert_eq!(
            s.convert(Money::from_cents(1_000), "CHF", date(1990, 1, 1)),
            Some(Money::from_cents(1_000))
        );
        // A CHF total needs CHF rates: none before the first one.
        assert_eq!(s.convert(usd, "EUR", date(2025, 6, 5)), None);
        assert_eq!(
            s.convert_price(dec("2.5"), "USD", date(2025, 6, 6)),
            Some(dec("1.6"))
        );
    }

    #[test]
    fn daily_rates_in_one_pass() {
        let s = rates().build();
        let daily = s
            .daily_rates("USD", date(2025, 6, 4), date(2025, 6, 9))
            .unwrap();
        let expected = [
            None,
            Some("0.9"),
            Some("0.8"),
            Some("0.8"),
            Some("0.8"),
            Some("0.75"),
        ]
        .map(|rate| rate.map(dec));
        assert_eq!(daily, expected);
        assert_eq!(
            s.daily_rates("EUR", date(2025, 6, 4), date(2025, 6, 9)),
            None
        );
        // To CHF: USD / CHF, and nothing before the first CHF rate (June 6).
        let s = rates().reference_currency("CHF").build();
        let daily = s
            .daily_rates("USD", date(2025, 6, 5), date(2025, 6, 6))
            .unwrap();
        assert_eq!(daily, [None, Some(dec("0.64"))]);
        let daily = s
            .daily_rates("EUR", date(2025, 6, 6), date(2025, 6, 6))
            .unwrap();
        assert_eq!(daily, [Some(dec("0.8"))]);
    }

    #[test]
    fn rounds_half_away_from_zero() {
        let s = SnapshotBuilder::new()
            .fx_rate("USD", date(2025, 1, 1), "0.5")
            .build();
        let day = date(2025, 1, 2);
        // 0.05 × 0.5 = 0.025 -> 0.03; -0.025 -> -0.03.
        assert_eq!(
            s.convert(Money::from_cents(5), "USD", day),
            Some(Money::from_cents(3))
        );
        assert_eq!(
            s.convert(Money::from_cents(-5), "USD", day),
            Some(Money::from_cents(-3))
        );
    }

    #[test]
    fn the_last_given_rate_of_a_day_wins() {
        let s = SnapshotBuilder::new()
            .fx_rate("USD", date(2025, 1, 2), "0.9")
            .fx_rate("USD", date(2025, 1, 2), "0.95")
            .build();
        assert_eq!(s.fx_rates_of("USD"), [(date(2025, 1, 2), dec("0.95"))]);
    }

    #[test]
    fn only_euros_need_nothing() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2020, 1, 1), 100)
            .tx(1, date(2020, 1, 2), -100, None)
            .build();
        let today = date(2025, 6, 11);
        assert!(currencies_needed(&s, today).is_empty());
        assert!(fx_jobs(&s, today).is_empty());
    }

    #[test]
    fn first_day_needed_per_currency() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2019, 5, 1), 100)
            .account(2, 1, AccountType::Checking)
            .account_currency(2, "USD")
            .tx(2, date(2021, 3, 1), -100, None)
            .tx(1, date(2020, 7, 1), -100, None)
            .last_tx_currency("GBP")
            .loan(3, &[(1, 10_000)], 10_000_000, "0.01", date(2022, 1, 1), 120)
            .loan_currency(3, "CHF")
            .asset(4, AssetType::Stock, "Apple")
            .trade(1, 4, date(2023, 2, 1), TradeSide::Buy, "1", "150")
            .last_trade_currency("USD")
            .price_in(4, date(2018, 1, 1), "100", "JPY")
            .build();
        let today = date(2025, 6, 11);
        let needed: Vec<(String, Date)> = currencies_needed(&s, today).into_iter().collect();
        assert_eq!(
            needed,
            [
                ("CHF".to_string(), date(2022, 1, 1)),
                ("GBP".to_string(), date(2020, 7, 1)),
                ("JPY".to_string(), date(2018, 1, 1)),
                ("USD".to_string(), date(2021, 3, 1)),
            ]
        );
    }

    #[test]
    fn a_reference_currency_other_than_eur_needs_rates_from_the_first_data() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2019, 5, 1), 100)
            .reference_currency("CHF")
            .build();
        let today = date(2025, 6, 11);
        assert_eq!(
            fx_jobs(&s, today),
            [FxJob {
                currency: "CHF".into(),
                from: date(2019, 5, 1),
                to: today,
            }]
        );
        // Nothing at all yet: today only.
        let empty = SnapshotBuilder::new().reference_currency("CHF").build();
        assert_eq!(fx_jobs(&empty, today)[0].from, today);
    }

    #[test]
    fn jobs_fill_the_gaps_before_and_after_the_stored_rates() {
        let base = || {
            SnapshotBuilder::new()
                .owner(1, "Alex")
                .account(1, 1, AccountType::Checking)
                .account_currency(1, "USD")
                .balance(1, date(2025, 1, 10), 100)
        };
        // Wednesday 2025-06-11.
        let today = date(2025, 6, 11);
        let job = |from, to| FxJob {
            currency: "USD".into(),
            from,
            to,
        };
        // Stored from 2025-03-03 to 2025-06-06: the beginning, and the days since Friday.
        let s = base()
            .fx_rate("USD", date(2025, 3, 3), "0.9")
            .fx_rate("USD", date(2025, 6, 6), "0.9")
            .build();
        assert_eq!(
            fx_jobs(&s, today),
            [
                job(date(2025, 1, 10), date(2025, 3, 2)),
                job(date(2025, 6, 7), today)
            ]
        );
        // Up to Tuesday: up to date (Wednesday's rate comes out in the afternoon).
        let s = base()
            .fx_rate("USD", date(2025, 1, 9), "0.9")
            .fx_rate("USD", date(2025, 6, 10), "0.9")
            .build();
        assert!(fx_jobs(&s, today).is_empty());
        // Monday with Friday's rate: up to date.
        let s = base()
            .fx_rate("USD", date(2025, 1, 9), "0.9")
            .fx_rate("USD", date(2025, 6, 6), "0.9")
            .build();
        assert!(fx_jobs(&s, date(2025, 6, 9)).is_empty());
        assert_eq!(
            fx_jobs(&s, date(2025, 6, 10)),
            [job(date(2025, 6, 7), date(2025, 6, 10))]
        );
    }
}
