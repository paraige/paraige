//! What accounts, assets and loans are worth on a date, optionally for one owner (each item
//! counted for that owner's share, RUST/00-architecture.md §4.1).
//!
//! Every value is in the reference currency (`Snapshot::reference_currency`), converted at the
//! rate of the date valued: a USD balance is worth what those dollars are worth that day. An
//! item whose rate is unknown on that day counts for zero and is flagged (`rate_missing`); the
//! alert "missing_fx_rate" says why.

use std::collections::HashMap;

use crate::analytics::loans;
use crate::ids::{AccountId, AssetId};
use crate::model::{AccountType, Asset, AssetType, BalancePoint, PricePoint};
use crate::ownership::Holder;
use crate::ownership::Share;
use crate::snapshot::Snapshot;
use crate::{Date, Decimal, Money};

/// Last balance of the account dated on or before `date`.
pub fn latest_balance_at(s: &Snapshot, account_id: AccountId, date: Date) -> Option<&BalancePoint> {
    let balances = s.balances_of(account_id);
    let count = balances.partition_point(|balance| balance.date <= date);
    count.checked_sub(1).map(|index| &balances[index])
}

/// Last price of the asset dated on or before `date`, in any currency (see
/// `Snapshot::quotes_of`).
pub fn latest_quote_at(s: &Snapshot, asset_id: AssetId, date: Date) -> Option<&PricePoint> {
    let quotes = s.quotes_of(asset_id);
    let count = quotes.partition_point(|quote| quote.date <= date);
    count.checked_sub(1).map(|index| &quotes[index])
}

/// Quantity held on `date`: purchases minus sales dated on or before it, each counted for the
/// owner's share in the trade (all owners: full quantities).
pub fn quantity_at(s: &Snapshot, owner: Option<Holder>, asset_id: AssetId, date: Date) -> Decimal {
    s.trades_of(asset_id)
        .iter()
        .take_while(|trade| trade.date <= date)
        .filter_map(|trade| {
            s.share_for(&trade.owners, owner)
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
    /// Latest balance × share, in the reference currency (zero without any balance, or
    /// without exchange rate).
    pub balance: Money,
    /// Latest balance × share, in the account's own currency.
    pub native: Money,
    /// Date of the balance used.
    pub as_of: Option<Date>,
    /// The account is in another currency and no rate is known on the date: `balance` is zero.
    pub rate_missing: bool,
    /// The account holds assets (RUST/33): their value on the date (the owner's part, from the
    /// trades), in the reference currency. None: it holds none.
    pub holdings: Option<Money>,
}

impl AccountValue {
    /// What the account is worth: the value of its assets when it holds some (the balance
    /// given by the bank is then only compared with it), its balance otherwise.
    pub fn worth(&self) -> Money {
        self.holdings.unwrap_or(self.balance)
    }

    /// What the account adds to the wealth: its balance, or nothing when it holds assets.
    /// Those count as assets, by their type (ETF, stocks…): never twice.
    pub fn counted(&self) -> Money {
        if self.holdings.is_some() {
            Money::ZERO
        } else {
            self.balance
        }
    }
}

/// Accounts open on `date` (only those `owner` holds a share of, if given; only `types`, if
/// given), valued at their latest balance × share, and at the value of their assets for the
/// accounts holding some (RUST/33).
pub fn account_values_at(
    s: &Snapshot,
    date: Date,
    owner: Option<Holder>,
    types: Option<&[AccountType]>,
) -> Vec<AccountValue> {
    s.accounts
        .iter()
        .filter(|account| account.is_open_at(date))
        .filter(|account| types.is_none_or(|types| types.contains(&account.account_type)))
        .filter_map(|account| {
            let share = s.share_for(&account.owners, owner)?;
            let balance = latest_balance_at(s, account.id, date);
            let native = balance.map_or(Money::ZERO, |balance| share.apply(balance.amount));
            let converted = s.convert(native, &account.currency, date);
            let holdings = s
                .holds_assets(account.id)
                .then(|| holdings_at(s, account.id, date, owner));
            Some(AccountValue {
                account_id: account.id,
                account_type: account.account_type,
                share,
                balance: converted.unwrap_or(Money::ZERO),
                native,
                as_of: balance.map(|balance| balance.date),
                rate_missing: converted.is_none(),
                holdings,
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
    /// Unit price in the reference currency (None without any price, or without rate).
    pub price: Option<Decimal>,
    pub price_date: Option<Date>,
    /// The price as known, when in another currency than the reference one: (price, code).
    pub native_price: Option<(Decimal, String)>,
    /// Quantity × price, rounded to the cent; zero without any price or rate.
    pub value: Money,
    /// The price is in another currency and no rate is known on the date: `value` is zero.
    pub rate_missing: bool,
}

/// Non-zero positions on `date`, one per asset (the owner's part only, if given).
pub fn positions_at(s: &Snapshot, date: Date, owner: Option<Holder>) -> Vec<Position> {
    s.assets
        .iter()
        .filter_map(|asset| position_at(s, asset, date, owner))
        .collect()
}

/// The position on `date` in one asset (the owner's part only, if given); None when nothing
/// is held.
pub fn position_at(
    s: &Snapshot,
    asset: &Asset,
    date: Date,
    owner: Option<Holder>,
) -> Option<Position> {
    let quantity = quantity_at(s, owner, asset.id, date);
    if quantity.is_zero() {
        return None;
    }
    let quote = latest_quote_at(s, asset.id, date);
    // Converted at the rate of the date valued, not of the price's date.
    let price = quote.and_then(|quote| s.convert_price(quote.price, &quote.currency, date));
    let value = price.map_or(Money::ZERO, |price| {
        Money::try_from_decimal(quantity * price).unwrap_or(Money::ZERO)
    });
    Some(Position {
        asset_id: asset.id,
        asset_type: asset.asset_type,
        quantity,
        price,
        price_date: quote.map(|quote| quote.date),
        native_price: quote
            .filter(|quote| quote.currency != s.reference_currency())
            .map(|quote| (quote.price, quote.currency.clone())),
        value,
        rate_missing: quote.is_some() && price.is_none(),
    })
}

/// Value on `date` of the assets held in the account (the owner's part only, if given), in the
/// reference currency (RUST/33).
pub fn holdings_at(
    s: &Snapshot,
    account_id: AccountId,
    date: Date,
    owner: Option<Holder>,
) -> Money {
    s.assets_in(account_id)
        .filter_map(|asset| position_at(s, asset, date, owner))
        .map(|position| position.value)
        .sum()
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

/// An account holding assets: the balance its bank gives, against the value of its assets on
/// that same day (RUST/33). A gap is usually cash waiting in the account, a trade not entered
/// yet, or prices of another day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BankComparison {
    /// Date of the bank's balance.
    pub as_of: Date,
    /// That balance × share, in the reference currency at the rate of its day.
    pub balance: Money,
    /// Value of the account's assets on `as_of` (the owner's part).
    pub holdings: Money,
}

impl BankComparison {
    /// What the bank says more than the assets are worth (negative: less).
    pub fn gap(&self) -> Money {
        self.balance - self.holdings
    }

    /// The bank and the assets disagree by a euro or more (cents of rounding are no gap).
    pub fn differs(&self) -> bool {
        self.gap().abs() >= Money::from_cents(100)
    }
}

/// See [`BankComparison`]. None when the account holds no asset, `owner` has no share of it,
/// it has no balance on or before `date`, or the balance's rate is unknown.
pub fn bank_comparison(
    s: &Snapshot,
    account_id: AccountId,
    date: Date,
    owner: Option<Holder>,
) -> Option<BankComparison> {
    if !s.holds_assets(account_id) {
        return None;
    }
    let account = s.account(account_id)?;
    let share = s.share_for(&account.owners, owner)?;
    let point = latest_balance_at(s, account_id, date)?;
    let balance = s.convert(share.apply(point.amount), &account.currency, point.date)?;
    Some(BankComparison {
        as_of: point.date,
        balance,
        holdings: holdings_at(s, account_id, point.date, owner),
    })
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
/// An account holding assets adds nothing of its own: its assets are counted as assets.
pub fn net_worth_at(s: &Snapshot, date: Date, owner: Option<Holder>) -> NetWorth {
    let mut worth = NetWorth::default();
    for account in account_values_at(s, date, owner, None) {
        let counted = account.counted();
        if counted.is_negative() {
            worth.card_debts += counted.abs();
        } else {
            worth.gross += counted;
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
pub fn liquidity_at(s: &Snapshot, date: Date, owner: Option<Holder>) -> Liquidity {
    let mut liquidity = Liquidity::default();
    for value in account_values_at(s, date, owner, None) {
        let counted = value.counted();
        if !counted.is_positive() {
            continue;
        }
        let blocked_until = s
            .account(value.account_id)
            .and_then(|account| account.blocked_until)
            .filter(|until| *until > date);
        match blocked_until {
            Some(until) => liquidity.blocked.push((value.account_id, counted, until)),
            None => liquidity.available += counted,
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

/// Remaining principal of each loan on `date` (× the owner's share), in the reference
/// currency; loans not owed omitted, and loans whose rate is unknown on the date too (alert
/// "missing_fx_rate").
pub fn loan_debts_at(
    s: &Snapshot,
    date: Date,
    owner: Option<Holder>,
) -> Vec<(crate::ids::LoanId, Money)> {
    s.loans
        .iter()
        .filter_map(|loan| {
            let share = s.share_for(&loan.owners, owner)?;
            let remaining = share.apply(loans::remaining_at(loan, date));
            let remaining = s.convert(remaining, &loan.currency, date)?;
            (!remaining.is_zero()).then_some((loan.id, remaining))
        })
        .collect()
}

/// Positive account balances by account type, asset positions by asset type; zero rows
/// omitted, largest first (ties in the stable type order).
pub fn gross_breakdown(s: &Snapshot, date: Date, owner: Option<Holder>) -> Vec<BreakdownRow> {
    let mut totals: HashMap<BreakdownKey, Money> = HashMap::new();
    for account in account_values_at(s, date, owner, None) {
        if account.counted().is_positive() {
            *totals
                .entry(BreakdownKey::Account(account.account_type))
                .or_default() += account.counted();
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
    fn a_group_counts_its_members_shares_added_up() {
        // Alex (1) and Eva (2) as "Couple"; Léo (3), their child.
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .owner(3, "Léo")
            .owner_group(1, "Couple", &[1, 2])
            .account_shared(1, &[(1, 5000), (2, 5000)], AccountType::Checking)
            .account(2, 1, AccountType::Savings)
            .account(3, 3, AccountType::Savings)
            .account_shared(4, &[(1, 5000), (3, 5000)], AccountType::Savings)
            .balance(1, day(), 1_000_000)
            .balance(2, day(), 200_000)
            .balance(3, day(), 300_000)
            .balance(4, day(), 400_000)
            .asset(1, AssetType::Etf, "World")
            .trade_shared(
                &[(1, 6000), (3, 4000)],
                1,
                date(2025, 1, 2),
                TradeSide::Buy,
                "10",
                "100",
            )
            .price(1, day(), "100")
            .build();
        let gross = |owner| net_worth_at(&s, day(), owner).gross;
        let couple = Some(Holder::Group(1));
        // Joint account whole, Alex's own savings, half of the account shared with Léo, 60 % of
        // the ETF; nothing of Léo's own savings.
        assert_eq!(
            gross(couple),
            Money::from_cents(1_000_000 + 200_000 + 200_000 + 60_000)
        );
        assert_eq!(
            gross(couple),
            gross(Some(Holder::Owner(1))) + gross(Some(Holder::Owner(2)))
        );
        assert_eq!(s.account_share(3, couple), None);
        // A group left with nobody, or deleted: nothing.
        assert_eq!(gross(Some(Holder::Group(9))), Money::ZERO);
        assert!(s.includes(couple, 2));
        assert!(!s.includes(couple, 3));
        assert_eq!(s.holder_name(Holder::Group(1)), Some("Couple"));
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
    fn an_account_holding_assets_is_worth_them_and_never_counts_twice() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Brokerage)
            .balance(1, day(), 100_000)
            // What the bank says the brokerage account holds.
            .balance(2, day(), 1_050_000)
            .asset(1, AssetType::Etf, "World")
            .asset(2, AssetType::Gold, "Napoléon")
            .asset_in_account(1, 2)
            .trade_shared(
                &[(1, 5000), (2, 5000)],
                1,
                date(2025, 1, 2),
                TradeSide::Buy,
                "100",
                "90",
            )
            .trade(1, 2, date(2025, 1, 2), TradeSide::Buy, "1", "400")
            .price(1, day(), "100")
            .price(2, day(), "500")
            .build();
        let broker = |owner| {
            account_values_at(&s, day(), owner, None)
                .into_iter()
                .find(|value| value.account_id == 2)
        };
        let all = broker(None).unwrap();
        assert_eq!(all.holdings, Some(Money::from_cents(1_000_000)));
        assert_eq!(all.balance, Money::from_cents(1_050_000));
        assert_eq!(all.worth(), Money::from_cents(1_000_000));
        assert!(all.counted().is_zero());
        // Checking 1 000 € + the ETF 10 000 € + the coin 500 €: the bank's 10 500 € are only
        // shown next to the ETF, never added.
        assert_eq!(
            net_worth_at(&s, day(), None).gross,
            Money::from_cents(1_150_000)
        );
        let rows = gross_breakdown(&s, day(), None);
        assert!(
            rows.iter()
                .all(|row| row.key != BreakdownKey::Account(AccountType::Brokerage))
        );
        let liquidity = liquidity_at(&s, day(), None);
        assert_eq!(liquidity.available, Money::from_cents(100_000));
        assert_eq!(liquidity.investments, Money::from_cents(1_050_000));
        // Each owner: their part of the assets, from the trades.
        assert_eq!(
            broker(Some(Holder::Owner(1))).unwrap().holdings,
            Some(Money::from_cents(500_000))
        );
        assert!(broker(Some(Holder::Owner(2))).is_none()); // Eva has no share of the account itself
        assert_eq!(
            net_worth_at(&s, day(), Some(Holder::Owner(2))).gross,
            Money::from_cents(500_000)
        );
        let compared = bank_comparison(&s, 2, day(), None).unwrap();
        assert_eq!(compared.gap(), Money::from_cents(50_000));
        assert!(bank_comparison(&s, 1, day(), None).is_none());
        // An account holding no asset keeps its balance.
        let checking = account_values_at(&s, day(), None, None)[0].clone();
        assert_eq!(checking.holdings, None);
        assert_eq!(checking.worth(), Money::from_cents(100_000));
        assert_eq!(checking.counted(), Money::from_cents(100_000));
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
        let eva = net_worth_at(&s, day(), Some(Holder::Owner(2)));
        assert_eq!(all.gross, Money::from_cents(1_000_000 + 100_000));
        assert_eq!(eva.gross, Money::from_cents(500_000 + 40_000));
        // 200 000 € over 100 months at 0 %: one installment (2 000 €) paid on June 1st.
        assert_eq!(all.loan_debts, Money::from_cents(19_800_000));
        assert_eq!(eva.loan_debts, Money::from_cents(9_900_000));
        assert_eq!(
            quantity_at(&s, Some(Holder::Owner(1)), 1, day()),
            Decimal::from(6)
        );
        assert!(
            net_worth_at(&s, day(), Some(Holder::Owner(3)))
                .gross
                .is_zero()
        );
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

    /// A household with 1 000 € and 1 000 $ on two accounts, 10 shares of an ETF bought at
    /// 100 $ when 1 $ was worth 0.90 €, priced 120 $; 1 $ = 0.80 € in June, 0.85 € in December.
    fn dollars() -> SnapshotBuilder {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Checking)
            .account_currency(2, "USD")
            .balance(1, date(2025, 1, 2), 100_000)
            .balance(2, date(2025, 1, 2), 100_000)
            .asset(1, AssetType::Etf, "S&P 500")
            .trade(1, 1, date(2025, 1, 2), TradeSide::Buy, "10", "100")
            .last_trade_currency("USD")
            .price_in(1, date(2025, 6, 1), "120", "USD")
            .fx_rate("USD", date(2025, 1, 2), "0.9")
            .fx_rate("USD", date(2025, 6, 13), "0.8")
            .fx_rate("USD", date(2025, 12, 1), "0.85")
    }

    #[test]
    fn foreign_amounts_are_converted_at_the_rate_of_the_date() {
        let s = dollars().build();
        // June 15: 1 000 € + 1 000 $ × 0.80 + 10 × 120 $ × 0.80.
        let june = net_worth_at(&s, day(), None);
        assert_eq!(june.gross, Money::from_cents(100_000 + 80_000 + 96_000));
        // December 15: same holdings, the dollar is worth more.
        let december = net_worth_at(&s, date(2025, 12, 15), None);
        assert_eq!(
            december.gross,
            Money::from_cents(100_000 + 85_000 + 102_000)
        );

        let usd = account_values_at(&s, day(), None, None)
            .into_iter()
            .find(|value| value.account_id == 2)
            .unwrap();
        assert_eq!(
            usd.native,
            Money::from_cents(100_000),
            "kept in dollars too"
        );
        assert!(!usd.rate_missing);
        let position = &positions_at(&s, day(), None)[0];
        assert_eq!(position.price, Some(Decimal::from(96)));
        assert_eq!(
            position.native_price,
            Some((Decimal::from(120), "USD".to_string()))
        );
    }

    #[test]
    fn the_gain_includes_the_currency_move() {
        let s = dollars().build();
        // Bought 1 000 $ × 0.90 = 900 €; worth 960 € in June: +60 €, though +20 % in dollars.
        let (quantity, invested) = crate::analytics::assets::cost_basis(&s, 1, None, day());
        assert_eq!(quantity, Decimal::from(10));
        assert_eq!(invested, Money::from_cents(90_000));
        let view = crate::analytics::assets::assets_view(
            &s,
            &Default::default(),
            crate::chart_data::PeriodRange::default(),
            day(),
        );
        assert_eq!(view.rows[0].gain, Money::from_cents(6_000));
    }

    #[test]
    fn the_reference_currency_price_wins_on_the_same_day() {
        let s = dollars()
            .price(1, date(2025, 6, 1), "100") // also quoted in euros that day
            .build();
        let position = &positions_at(&s, day(), None)[0];
        assert_eq!(position.price, Some(Decimal::from(100)));
        assert_eq!(position.native_price, None);
        // In dollars as reference currency, the dollar price wins and needs no rate.
        let s = dollars()
            .price(1, date(2025, 6, 1), "100")
            .reference_currency("USD")
            .build();
        let position = &positions_at(&s, day(), None)[0];
        assert_eq!(position.price, Some(Decimal::from(120)));
        // 1 000 € at 0.80 € per dollar: 1 250 $.
        let euros = account_values_at(&s, day(), None, None)[0].clone();
        assert_eq!(euros.balance, Money::from_cents(125_000));
    }

    #[test]
    fn without_rate_an_item_counts_for_zero() {
        let s = dollars()
            .account(3, 1, AccountType::Savings)
            .account_currency(3, "JPY")
            .balance(3, date(2025, 1, 2), 10_000_000)
            .loan(1, &[(1, 10_000)], 1_200_000, "0", date(2025, 1, 1), 12)
            .loan_currency(1, "GBP")
            .build();
        let yen = account_values_at(&s, day(), None, None)
            .into_iter()
            .find(|value| value.account_id == 3)
            .unwrap();
        assert!(yen.rate_missing);
        assert_eq!(yen.balance, Money::ZERO);
        assert!(loan_debts_at(&s, day(), None).is_empty());
        let worth = net_worth_at(&s, day(), None);
        assert_eq!(worth.gross, Money::from_cents(276_000));
        assert!(worth.loan_debts.is_zero());
        // Before the first dollar rate, the dollars count for zero too.
        let early = dollars().balance(2, date(2024, 12, 1), 50_000).build();
        let values = account_values_at(&early, date(2024, 12, 15), None, None);
        assert!(values[1].rate_missing);
        assert!(
            net_worth_at(&early, date(2024, 12, 15), None)
                .gross
                .is_zero()
        );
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
