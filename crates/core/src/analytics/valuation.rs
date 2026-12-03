//! What accounts, assets and loans are worth on a date, optionally for one owner (each item
//! counted for that owner's share, RUST/00-architecture.md §4.1).

use std::collections::HashMap;

use crate::analytics::loans;
use crate::ids::{AccountId, AssetId, OwnerId};
use crate::model::{AccountType, AssetType, BalancePoint, PricePoint};
use crate::ownership::{self, Share};
use crate::snapshot::Snapshot;
use crate::{Date, Decimal, Money};

/// Last balance of the account dated on or before `date`.
pub fn latest_balance_at(s: &Snapshot, account_id: AccountId, date: Date) -> Option<&BalancePoint> {
    let balances = s.balances_of(account_id);
    let count = balances.partition_point(|balance| balance.date <= date);
    count.checked_sub(1).map(|index| &balances[index])
}

/// Last EUR price of the asset dated on or before `date`.
pub fn latest_price_at(s: &Snapshot, asset_id: AssetId, date: Date) -> Option<&PricePoint> {
    let prices = s.prices_of(asset_id);
    let count = prices.partition_point(|price| price.date <= date);
    count.checked_sub(1).map(|index| &prices[index])
}

/// Quantity held on `date`: purchases minus sales dated on or before it, each counted for the
/// owner's share in the trade (all owners: full quantities).
pub fn quantity_at(s: &Snapshot, owner: Option<OwnerId>, asset_id: AssetId, date: Date) -> Decimal {
    s.trades_of(asset_id)
        .iter()
        .take_while(|trade| trade.date <= date)
        .filter_map(|trade| {
            ownership::share_for(&trade.owners, owner)
                .map(|share| share.apply_decimal(trade.signed_quantity()))
        })
        .sum()
}

/// Value of one account on a date.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountValue {
    pub account_id: AccountId,
    pub account_type: AccountType,
    /// Share counted (100 % without owner filter).
    pub share: Share,
    /// Latest balance × share (zero without any balance).
    pub value: Money,
    /// Date of the balance used.
    pub as_of: Option<Date>,
}

/// Accounts open on `date` (only those `owner` holds a share of, if given; only `types`, if
/// given), valued at their latest balance × share.
pub fn account_values_at(
    s: &Snapshot,
    date: Date,
    owner: Option<OwnerId>,
    types: Option<&[AccountType]>,
) -> Vec<AccountValue> {
    s.accounts
        .iter()
        .filter(|account| account.is_open_at(date))
        .filter(|account| types.is_none_or(|types| types.contains(&account.account_type)))
        .filter_map(|account| {
            let share = ownership::share_for(&account.owners, owner)?;
            let balance = latest_balance_at(s, account.id, date);
            Some(AccountValue {
                account_id: account.id,
                account_type: account.account_type,
                share,
                value: balance.map_or(Money::ZERO, |balance| share.apply(balance.amount)),
                as_of: balance.map(|balance| balance.date),
            })
        })
        .collect()
}

/// An asset held on a date.
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    pub asset_id: AssetId,
    pub asset_type: AssetType,
    /// Quantity held (by the filtered owner: shares applied).
    pub quantity: Decimal,
    pub price: Option<Decimal>,
    pub price_date: Option<Date>,
    /// Quantity × price, rounded to the cent; zero without any price.
    pub value: Money,
}

/// Non-zero positions on `date`, one per asset (the owner's part only, if given).
pub fn positions_at(s: &Snapshot, date: Date, owner: Option<OwnerId>) -> Vec<Position> {
    s.assets
        .iter()
        .filter_map(|asset| {
            let quantity = quantity_at(s, owner, asset.id, date);
            if quantity.is_zero() {
                return None;
            }
            let price = latest_price_at(s, asset.id, date);
            let value = price.map_or(Money::ZERO, |price| {
                Money::try_from_decimal(quantity * price.price).unwrap_or(Money::ZERO)
            });
            Some(Position {
                asset_id: asset.id,
                asset_type: asset.asset_type,
                quantity,
                price: price.map(|price| price.price),
                price_date: price.map(|price| price.date),
                value,
            })
        })
        .collect()
}

/// Grouping key of the breakdowns (Home, Recap).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BreakdownKey {
    Account(AccountType),
    Asset(AssetType),
    Loans,
}

impl BreakdownKey {
    pub fn i18n_key(self) -> &'static str {
        match self {
            BreakdownKey::Account(account_type) => account_type.i18n_key(),
            BreakdownKey::Asset(asset_type) => asset_type.i18n_key(),
            BreakdownKey::Loans => "breakdown.loans",
        }
    }

    /// Stable position (account types, then asset types, in enum order): use it as color index,
    /// so that a type keeps its color whatever the filter.
    pub fn stable_index(self) -> usize {
        match self {
            BreakdownKey::Account(account_type) => position(&AccountType::ALL, account_type),
            BreakdownKey::Asset(asset_type) => {
                AccountType::ALL.len() + position(&AssetType::ALL, asset_type)
            }
            BreakdownKey::Loans => AccountType::ALL.len() + AssetType::ALL.len(),
        }
    }
}

fn position<T: PartialEq>(all: &[T], value: T) -> usize {
    all.iter()
        .position(|candidate| *candidate == value)
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq)]
pub struct BreakdownRow {
    pub key: BreakdownKey,
    pub value: Money,
}

/// Gross, debts and net worth.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NetWorth {
    /// What is owned: positive account balances + asset positions.
    pub gross: Money,
    /// Negative account balances (cards, overdrafts), as a positive amount.
    pub card_debts: Money,
    /// Principal still owed on loans, as a positive amount.
    pub loan_debts: Money,
    /// gross − card_debts − loan_debts.
    pub net: Money,
}

impl NetWorth {
    pub fn debts(&self) -> Money {
        self.card_debts + self.loan_debts
    }
}

/// Net worth on `date`, optionally for one owner (their shares of accounts, assets and loans).
/// Accounts are classified one by one: a positive balance is owned, a negative one is a debt.
pub fn net_worth_at(s: &Snapshot, date: Date, owner: Option<OwnerId>) -> NetWorth {
    let mut worth = NetWorth::default();
    for account in account_values_at(s, date, owner, None) {
        if account.value.is_negative() {
            worth.card_debts += account.value.abs();
        } else {
            worth.gross += account.value;
        }
    }
    worth.gross += positions_at(s, date, owner)
        .iter()
        .map(|position| position.value)
        .sum();
    worth.loan_debts = loan_debts_at(s, date, owner)
        .iter()
        .map(|(_, remaining)| *remaining)
        .sum();
    worth.net = worth.gross - worth.card_debts - worth.loan_debts;
    worth
}

/// What the gross wealth is made of, by how fast it can be spent (RUST/29: "can I afford
/// it?"). Every amount is the owner's share.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Liquidity {
    /// Positive balances of the accounts that are not blocked on the date: spendable now.
    pub available: Money,
    /// Accounts blocked on the date (term deposits, retirement savings…): value and end.
    pub blocked: Vec<(AccountId, Money, Date)>,
    /// ETFs, stocks, crypto, gold, silver: can be sold, at a price that moves.
    pub investments: Money,
    /// Property, cars, watches: not money.
    pub goods: Money,
}

impl Liquidity {
    pub fn blocked_total(&self) -> Money {
        self.blocked.iter().map(|(_, value, _)| *value).sum()
    }
}

/// See [`Liquidity`]. An account is blocked while its "bloqué jusqu'au" date is after `date`.
pub fn liquidity_at(s: &Snapshot, date: Date, owner: Option<OwnerId>) -> Liquidity {
    let mut liquidity = Liquidity::default();
    for value in account_values_at(s, date, owner, None) {
        if !value.value.is_positive() {
            continue;
        }
        let blocked_until = s
            .account(value.account_id)
            .and_then(|account| account.blocked_until)
            .filter(|until| *until > date);
        match blocked_until {
            Some(until) => liquidity
                .blocked
                .push((value.account_id, value.value, until)),
            None => liquidity.available += value.value,
        }
    }
    for position in positions_at(s, date, owner) {
        match position.asset_type {
            AssetType::House | AssetType::Car | AssetType::Watch => {
                liquidity.goods += position.value;
            }
            _ => liquidity.investments += position.value,
        }
    }
    liquidity
}

/// Remaining principal of each loan on `date` (× the owner's share), loans not owed omitted.
pub fn loan_debts_at(
    s: &Snapshot,
    date: Date,
    owner: Option<OwnerId>,
) -> Vec<(crate::ids::LoanId, Money)> {
    s.loans
        .iter()
        .filter_map(|loan| {
            let share = ownership::share_for(&loan.owners, owner)?;
            let remaining = share.apply(loans::remaining_at(loan, date));
            (!remaining.is_zero()).then_some((loan.id, remaining))
        })
        .collect()
}

/// Positive account balances by account type, asset positions by asset type; zero rows
/// omitted, largest first (ties in the stable type order).
pub fn gross_breakdown(s: &Snapshot, date: Date, owner: Option<OwnerId>) -> Vec<BreakdownRow> {
    let mut totals: HashMap<BreakdownKey, Money> = HashMap::new();
    for account in account_values_at(s, date, owner, None) {
        if account.value.is_positive() {
            *totals
                .entry(BreakdownKey::Account(account.account_type))
                .or_default() += account.value;
        }
    }
    for position in positions_at(s, date, owner) {
        if position.value.is_positive() {
            *totals
                .entry(BreakdownKey::Asset(position.asset_type))
                .or_default() += position.value;
        }
    }
    let mut rows: Vec<BreakdownRow> = totals
        .into_iter()
        .map(|(key, value)| BreakdownRow { key, value })
        .collect();
    rows.sort_by(|a, b| {
        b.value
            .cmp(&a.value)
            .then(a.key.stable_index().cmp(&b.key.stable_index()))
    });
    rows
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use jiff::civil::date;

    use super::*;
    use crate::model::TradeSide;
    use crate::test_support::SnapshotBuilder;

    fn day() -> Date {
        date(2025, 6, 15)
    }

    #[test]
    fn liquidity_separates_blocked_accounts_and_goods() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Savings)
            .account(3, 1, AccountType::Savings)
            .account(4, 1, AccountType::Card)
            .account_blocked(2, date(2030, 1, 1))
            .account_blocked(3, date(2025, 1, 1)) // already free
            .balance(1, day(), 300_000)
            .balance(2, day(), 2_000_000)
            .balance(3, day(), 500_000)
            .balance(4, day(), -40_000)
            .asset(1, AssetType::Etf, "World")
            .asset(2, AssetType::House, "Maison")
            .trade(1, 1, date(2025, 1, 2), TradeSide::Buy, "10", "100")
            .trade(1, 2, date(2025, 1, 2), TradeSide::Buy, "1", "200000")
            .price(1, day(), "100")
            .price(2, day(), "200000")
            .build();
        let liquidity = liquidity_at(&s, day(), None);
        assert_eq!(liquidity.available, Money::from_cents(800_000));
        assert_eq!(
            liquidity.blocked,
            [(2, Money::from_cents(2_000_000), date(2030, 1, 1))]
        );
        assert_eq!(liquidity.investments, Money::from_cents(100_000));
        assert_eq!(liquidity.goods, Money::from_cents(20_000_000));
    }

    #[test]
    fn latest_balance_ignores_later_balances() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2025, 6, 1), 10_000)
            .balance(1, date(2025, 6, 20), 99_900)
            .build();
        assert_eq!(
            latest_balance_at(&s, 1, day()).unwrap().amount,
            Money::from_cents(10_000)
        );
        assert!(latest_balance_at(&s, 1, date(2025, 5, 1)).is_none());
    }

    #[test]
    fn closed_accounts_are_excluded_after_closing() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Savings)
            .account(2, 1, AccountType::Savings)
            .account_closed(1, date(2025, 1, 1))
            .account_closed(2, date(2025, 12, 31))
            .balance(1, date(2024, 12, 1), 100)
            .balance(2, date(2024, 12, 1), 200)
            .build();
        let ids: Vec<_> = account_values_at(&s, day(), None, None)
            .iter()
            .map(|a| a.account_id)
            .collect();
        assert_eq!(ids, [2]);
    }

    #[test]
    fn owner_filter_applies_shares() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .account_shared(1, &[(1, 5000), (2, 5000)], AccountType::Checking)
            .balance(1, date(2025, 1, 1), 1_000_000)
            .loan(
                1,
                &[(1, 5000), (2, 5000)],
                20_000_000,
                "0",
                date(2025, 6, 1),
                100,
            )
            .asset(1, AssetType::Gold, "Or")
            .price(1, date(2025, 1, 1), "100")
            .trade_shared(
                &[(1, 6000), (2, 4000)],
                1,
                date(2025, 1, 1),
                TradeSide::Buy,
                "10",
                "90",
            )
            .build();
        let all = net_worth_at(&s, day(), None);
        let eva = net_worth_at(&s, day(), Some(2));
        assert_eq!(all.gross, Money::from_cents(1_000_000 + 100_000));
        assert_eq!(eva.gross, Money::from_cents(500_000 + 40_000));
        // 200 000 € over 100 months at 0 %: one installment (2 000 €) paid on June 1st.
        assert_eq!(all.loan_debts, Money::from_cents(19_800_000));
        assert_eq!(eva.loan_debts, Money::from_cents(9_900_000));
        assert_eq!(quantity_at(&s, Some(1), 1, day()), Decimal::from(6));
        assert!(net_worth_at(&s, day(), Some(3)).gross.is_zero());
    }

    #[test]
    fn positions_sum_purchases_and_sales() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Crypto, "BTC")
            .asset(2, AssetType::Etf, "World")
            .price(1, date(2025, 1, 1), "65432.10")
            .trade(1, 1, date(2024, 1, 1), TradeSide::Buy, "0.2", "30000")
            .trade(1, 1, date(2024, 6, 1), TradeSide::Sell, "0.0766", "50000")
            .trade(1, 1, date(2025, 12, 1), TradeSide::Buy, "5", "1")
            .trade(1, 2, date(2024, 1, 1), TradeSide::Buy, "3", "100")
            .trade(1, 2, date(2024, 2, 1), TradeSide::Sell, "3", "110")
            .build();
        let positions = positions_at(&s, day(), None);
        assert_eq!(positions.len(), 1, "a position back to zero is excluded");
        assert_eq!(positions[0].quantity, Decimal::from_str("0.1234").unwrap());
        assert_eq!(
            positions[0].value,
            Money::from_cents(807_432),
            "0.1234 × 65432.10 = 8 074,32 €"
        );
    }

    #[test]
    fn asset_without_price_is_worth_zero() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .asset(1, AssetType::Watch, "Montre")
            .trade(1, 1, date(2024, 1, 1), TradeSide::Buy, "1", "5000")
            .build();
        let positions = positions_at(&s, day(), None);
        assert_eq!(positions[0].value, Money::ZERO);
        assert_eq!(positions[0].price, None);
    }

    #[test]
    fn accounts_are_classified_one_by_one() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Card)
            .account(3, 1, AccountType::Savings)
            .account(4, 1, AccountType::Savings)
            .balance(1, date(2025, 1, 1), 300_000)
            .balance(2, date(2025, 1, 1), -40_000)
            .balance(3, date(2025, 1, 1), 10_000)
            .balance(4, date(2025, 1, 1), -30_000)
            .build();
        let worth = net_worth_at(&s, day(), None);
        assert_eq!(worth.gross, Money::from_cents(310_000));
        assert_eq!(worth.card_debts, Money::from_cents(70_000));
        assert_eq!(worth.net, Money::from_cents(240_000));
    }

    #[test]
    fn loans_count_only_while_running() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .loan(1, &[(1, 10_000)], 1_200_000, "0", date(2026, 1, 1), 12)
            .loan(2, &[(1, 10_000)], 1_200_000, "0", date(2020, 1, 1), 12)
            .build();
        assert!(net_worth_at(&s, day(), None).loan_debts.is_zero());
    }

    #[test]
    fn stable_indexes_follow_the_enums() {
        assert_eq!(
            BreakdownKey::Account(AccountType::Checking).stable_index(),
            0
        );
        assert_eq!(BreakdownKey::Asset(AssetType::Crypto).stable_index(), 5);
        assert_eq!(BreakdownKey::Loans.stable_index(), 13);
    }
}
