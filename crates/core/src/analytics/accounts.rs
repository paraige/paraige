//! Accounts page: balances today and their daily evolution (RUST/08-comptes.md).

use crate::analytics::valuation;
use crate::chart_data::PeriodRange;
use crate::ids::AccountId;
use crate::model::AccountType;
use crate::ownership::Holder;
use crate::ownership::{OwnerShare, Share};
use crate::snapshot::Snapshot;
use crate::{Date, Money};

/// A balance older than this is shown as stale (orange).
pub const STALE_AFTER_DAYS: i64 = 45;

/// Filters of the Accounts page (also set from the Home page).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccountsFilter {
    /// `None` = every type.
    pub account_type: Option<AccountType>,
    /// `None` = every owner (full values).
    pub owner: Option<Holder>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountRow {
    pub account_id: AccountId,
    pub owners: Vec<OwnerShare>,
    /// Share of the filtered owner (100 % without filter).
    pub share: Share,
    /// What the account is worth, in the reference currency: latest balance × share (zero
    /// without exchange rate), or the value of its assets when it holds some (RUST/33).
    pub value: Money,
    /// An account holding assets: the balance given by the bank, against the value of its
    /// assets that day. None: no such account, or no balance.
    pub bank: Option<valuation::BankComparison>,
    /// Latest balance × share, in the account's currency.
    pub native: Money,
    pub currency: String,
    /// No exchange rate on the day: `value` is zero, `native` is not.
    pub rate_missing: bool,
    /// Date of that balance.
    pub as_of: Option<Date>,
    pub blocked_until: Option<Date>,
    /// No balance, or a balance older than `STALE_AFTER_DAYS` (never for an account holding
    /// assets: its value comes from their prices).
    pub stale: bool,
    /// No balance yet (a new account, before a statement, a sync or "Ajouter un solde"): shown
    /// with "—", after the others.
    pub no_balance: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountsView {
    /// Non-zero balances, largest first, then the accounts without any balance yet.
    pub rows: Vec<AccountRow>,
    pub total: Money,
    /// Open accounts whose latest balance is zero (not listed; an account without any balance
    /// yet, or without exchange rate, is listed).
    pub hidden_zero_count: usize,
    /// Types with at least one open account (for the owner filter): the type tabs.
    pub available_types: Vec<AccountType>,
    /// First day of the evolution chart.
    pub chart_start: Date,
    /// One series per row with a balance, same order: values[i] is the value on
    /// `chart_start + i days`.
    pub series: Vec<(AccountId, Vec<Money>)>,
}

pub fn accounts_view(
    s: &Snapshot,
    filter: &AccountsFilter,
    range: PeriodRange,
    today: Date,
) -> AccountsView {
    let stale_before = crate::dates::add_days(today, -STALE_AFTER_DAYS);

    let available_types = AccountType::ALL
        .into_iter()
        .filter(|account_type| {
            !valuation::account_values_at(s, today, filter.owner, Some(&[*account_type])).is_empty()
        })
        .collect();

    let types = filter.account_type.map(|account_type| [account_type]);
    let values =
        valuation::account_values_at(s, today, filter.owner, types.as_ref().map(|t| &t[..]));
    // An emptied account (latest balance 0: a savings account emptied, an old card) is hidden;
    // a new one, without any balance yet, is listed: otherwise the accounts just created would
    // be missing from the page.
    let empty = |value: &valuation::AccountValue| {
        value.as_of.is_some()
            && value.native.is_zero()
            && value.holdings.is_none_or(|holdings| holdings.is_zero())
    };
    let hidden_zero_count = values.iter().filter(|value| empty(value)).count();
    let mut rows: Vec<AccountRow> = values
        .into_iter()
        .filter(|value| !empty(value))
        .filter_map(|value| {
            let account = s.account(value.account_id)?;
            let holds_assets = value.holdings.is_some();
            Some(AccountRow {
                account_id: value.account_id,
                owners: account.owners.clone(),
                share: value.share,
                value: value.worth(),
                bank: valuation::bank_comparison(s, value.account_id, today, filter.owner),
                native: value.native,
                currency: account.currency.clone(),
                rate_missing: value.rate_missing,
                as_of: value.as_of,
                blocked_until: account.blocked_until.filter(|until| *until > today),
                stale: !holds_assets && value.as_of.is_none_or(|as_of| as_of < stale_before),
                no_balance: !holds_assets && value.as_of.is_none(),
            })
        })
        .collect();
    rows.sort_by(|a, b| {
        (a.no_balance.cmp(&b.no_balance))
            .then(b.value.cmp(&a.value))
            .then(a.account_id.cmp(&b.account_id))
    });
    let total = rows.iter().map(|row| row.value).sum();

    let first_balance = rows
        .iter()
        .filter_map(|row| first_value_date(s, row.account_id))
        .min();
    let chart_start = range.start(today, first_balance);
    // Nothing to draw for an account without any balance yet.
    let series = rows
        .iter()
        .filter(|row| !row.no_balance)
        .map(|row| {
            if s.holds_assets(row.account_id) {
                let values =
                    holdings_daily_values(s, filter.owner, row.account_id, chart_start, today);
                return (row.account_id, values);
            }
            let native = account_daily_values(s, row.account_id, chart_start, today);
            let currency = s
                .account(row.account_id)
                .map_or(crate::fx::EUR, |account| account.currency.as_str());
            let values = convert_daily(s, &native, currency, chart_start, today)
                .into_iter()
                .map(|value| row.share.apply(value))
                .collect();
            (row.account_id, values)
        })
        .collect();

    AccountsView {
        rows,
        total,
        hidden_zero_count,
        available_types,
        chart_start,
        series,
    }
}

/// First day the account is worth something: its first balance, or the first trade of its
/// assets when it holds some.
fn first_value_date(s: &Snapshot, account_id: AccountId) -> Option<Date> {
    if s.holds_assets(account_id) {
        s.assets_in(account_id)
            .filter_map(|asset| s.trades_of(asset.id).first().map(|trade| trade.date))
            .min()
    } else {
        s.balances_of(account_id)
            .first()
            .map(|balance| balance.date)
    }
}

/// Value of the assets held in the account each day from `start` to `end` (the owner's part,
/// if given), in the reference currency (RUST/33).
pub fn holdings_daily_values(
    s: &Snapshot,
    owner: Option<Holder>,
    account_id: AccountId,
    start: Date,
    end: Date,
) -> Vec<Money> {
    let mut total: Vec<f64> = Vec::new();
    for asset in s.assets_in(account_id) {
        let values =
            crate::analytics::assets::position_daily_values(s, owner, asset.id, start, end);
        if total.is_empty() {
            total = values;
        } else {
            for (sum, value) in total.iter_mut().zip(values) {
                *sum += value;
            }
        }
    }
    total
        .into_iter()
        .map(|euros| Money::from_cents((euros * 100.).round() as i64))
        .collect()
}

/// Daily amounts in `currency` (day `start + i` at index i), in the reference currency at the
/// rate of each day; zero on a day without rate.
pub fn convert_daily(
    s: &Snapshot,
    values: &[Money],
    currency: &str,
    start: Date,
    end: Date,
) -> Vec<Money> {
    let Some(rates) = s.daily_rates(currency, start, end) else {
        return values.to_vec();
    };
    values
        .iter()
        .zip(rates)
        .map(|(value, rate)| {
            rate.and_then(|rate| Money::try_from_decimal(value.to_decimal() * rate).ok())
                .unwrap_or(Money::ZERO)
        })
        .collect()
}

/// Balance of the account each day from `start` to `end` (inclusive), in its own currency: the
/// last balance on or
/// before the day, zero before the first balance and from the closing day on.
/// One pass over days and balances (O(days + balances)).
pub fn account_daily_values(
    s: &Snapshot,
    account_id: AccountId,
    start: Date,
    end: Date,
) -> Vec<Money> {
    let points = s.balances_of(account_id);
    let closed_on = s.account(account_id).and_then(|account| account.closed_on);
    let mut next = points.partition_point(|point| point.date <= start);
    let mut last = next
        .checked_sub(1)
        .map_or(Money::ZERO, |index| points[index].amount);

    let mut values = Vec::new();
    let mut day = start;
    while day <= end {
        while next < points.len() && points[next].date <= day {
            last = points[next].amount;
            next += 1;
        }
        let closed = closed_on.is_some_and(|closed_on| day >= closed_on);
        values.push(if closed { Money::ZERO } else { last });
        match day.tomorrow() {
            Ok(tomorrow) => day = tomorrow,
            Err(_) => break,
        }
    }
    values
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::test_support::SnapshotBuilder;

    fn cents(values: &[Money]) -> Vec<i64> {
        values.iter().map(|value| value.cents()).collect()
    }

    #[test]
    fn daily_values_carry_the_last_balance_forward() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2025, 3, 1), 100)
            .balance(1, date(2025, 3, 10), 250)
            .build();
        let values = account_daily_values(&s, 1, date(2025, 3, 1), date(2025, 3, 12));
        assert_eq!(cents(&values), [vec![100; 9], vec![250; 3]].concat());
    }

    #[test]
    fn the_series_of_a_dollar_account_is_converted_day_by_day() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account_currency(1, "USD")
            .balance(1, date(2025, 3, 1), 10_000)
            .fx_rate("USD", date(2025, 3, 1), "0.9")
            .fx_rate("USD", date(2025, 3, 3), "0.8")
            .build();
        let native = account_daily_values(&s, 1, date(2025, 3, 1), date(2025, 3, 3));
        let values = convert_daily(&s, &native, "USD", date(2025, 3, 1), date(2025, 3, 3));
        assert_eq!(cents(&values), [9_000, 9_000, 8_000]);
    }

    #[test]
    fn daily_values_before_the_first_balance_are_zero() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2025, 3, 3), 100)
            .build();
        let values = account_daily_values(&s, 1, date(2025, 3, 1), date(2025, 3, 4));
        assert_eq!(cents(&values), [0, 0, 100, 100]);
    }

    #[test]
    fn daily_values_start_from_an_earlier_balance() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2024, 12, 1), 700)
            .build();
        let values = account_daily_values(&s, 1, date(2025, 3, 1), date(2025, 3, 2));
        assert_eq!(cents(&values), [700, 700]);
    }

    #[test]
    fn daily_values_are_zero_once_closed() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Savings)
            .account_closed(1, date(2025, 3, 3))
            .balance(1, date(2025, 3, 1), 500)
            .build();
        let values = account_daily_values(&s, 1, date(2025, 3, 1), date(2025, 3, 4));
        assert_eq!(cents(&values), [500, 500, 0, 0]);
    }

    fn sample() -> Snapshot {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .account_shared(1, &[(1, 5000), (2, 5000)], AccountType::Checking)
            .account(2, 1, AccountType::Savings)
            .account(3, 2, AccountType::Savings)
            .account(4, 1, AccountType::Card)
            .account(5, 1, AccountType::Checking)
            .balance(1, date(2025, 5, 1), 100_000)
            .balance(2, date(2025, 1, 1), 500_000)
            .balance(3, date(2025, 5, 1), 0)
            .balance(4, date(2025, 5, 1), -20_000)
            .build()
    }

    #[test]
    fn view_lists_non_zero_balances_largest_first() {
        let view = accounts_view(
            &sample(),
            &AccountsFilter::default(),
            PeriodRange::All,
            date(2025, 5, 15),
        );
        let ids: Vec<_> = view.rows.iter().map(|row| row.account_id).collect();
        assert_eq!(
            ids,
            [2, 1, 4, 5],
            "negative balances shown, zero ones hidden, account 5 without balance last"
        );
        assert_eq!(view.hidden_zero_count, 1, "account 3 at zero");
        assert!(view.rows[3].no_balance);
        assert!(!view.rows[2].no_balance);
        assert_eq!(view.total, Money::from_cents(580_000));
        assert_eq!(
            view.available_types,
            [
                AccountType::Checking,
                AccountType::Savings,
                AccountType::Card
            ]
        );
        assert_eq!(view.chart_start, date(2025, 1, 1));
        assert_eq!(view.series.len(), 3, "nothing to draw for account 5");
        assert_eq!(view.series[0].1.len(), 135, "January 1st to May 15th");
        assert!(
            view.rows[0].stale,
            "balance of January 1st is older than 45 days"
        );
        assert!(!view.rows[1].stale);
    }

    #[test]
    fn view_filters_by_type_and_owner() {
        let s = sample();
        let today = date(2025, 5, 15);
        let savings = AccountsFilter {
            account_type: Some(AccountType::Savings),
            owner: None,
        };
        let view = accounts_view(&s, &savings, PeriodRange::All, today);
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.hidden_zero_count, 1);

        let eva = AccountsFilter {
            account_type: None,
            owner: Some(Holder::Owner(2)),
        };
        let view = accounts_view(&s, &eva, PeriodRange::All, today);
        assert_eq!(
            view.rows.len(),
            1,
            "joint account only (her savings are at zero)"
        );
        assert_eq!(
            view.rows[0].value,
            Money::from_cents(50_000),
            "half of the joint account"
        );
        assert_eq!(view.series[0].1.last(), Some(&Money::from_cents(50_000)));
        assert_eq!(
            view.available_types,
            [AccountType::Checking, AccountType::Savings]
        );
    }

    #[test]
    fn new_accounts_without_any_balance_are_listed() {
        // First launch: a checking account and a card just created, nothing imported yet.
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Card)
            .build();
        let today = date(2025, 5, 15);
        let view = accounts_view(&s, &AccountsFilter::default(), PeriodRange::All, today);
        let ids: Vec<_> = view.rows.iter().map(|row| row.account_id).collect();
        assert_eq!(ids, [1, 2]);
        assert!(
            view.rows
                .iter()
                .all(|row| row.no_balance && row.as_of.is_none())
        );
        assert_eq!(view.hidden_zero_count, 0);
        assert_eq!(view.total, Money::ZERO);
        assert_eq!(
            view.available_types,
            [AccountType::Checking, AccountType::Card]
        );
        assert!(view.series.is_empty(), "nothing to draw yet");
    }

    #[test]
    #[ignore = "performance check: cargo test -p paraige-core --release -- --ignored"]
    fn thirty_accounts_over_twenty_years_are_fast() {
        let mut builder = SnapshotBuilder::new().owner(1, "Alex");
        let start = date(2005, 1, 1);
        for account in 1..=30 {
            builder = builder.account(account, 1, AccountType::Checking);
            for n in 0..3650 {
                let day = start.checked_add(jiff::Span::new().days(2 * n)).unwrap();
                builder = builder.balance(account, day, 1_000 + n);
            }
        }
        let s = builder.build();
        let started = std::time::Instant::now();
        let view = accounts_view(
            &s,
            &AccountsFilter::default(),
            PeriodRange::All,
            date(2025, 1, 1),
        );
        let elapsed = started.elapsed();
        assert_eq!(view.series.len(), 30);
        assert!(elapsed.as_millis() < 5, "took {elapsed:?}");
    }
}
