//! Financial wealth (Home › "Patrimoine financier"): what is owned in accounts and in
//! securities, gold, silver and crypto, without property, cars and watches; and the part of it
//! available quickly: not in a blocked account, and of a type the user counts as available
//! (Settings: `Settings::not_available`). Market values, before taxes.

use std::collections::HashMap;

use jiff::civil::Date;

use crate::Money;
use crate::analytics::valuation::{self, BreakdownKey};
use crate::ids::OwnerId;
use crate::model::AssetType;
use crate::ownership::Holder;
use crate::snapshot::Snapshot;

/// One type of financial wealth.
#[derive(Debug, Clone, PartialEq)]
pub struct FinancialRow {
    pub key: BreakdownKey,
    pub value: Money,
    /// The part available quickly.
    pub available: Money,
    /// Part of the value is in accounts blocked on the date: the latest end of them.
    pub blocked_until: Option<Date>,
    /// The type is not counted as available (Settings).
    pub excluded: bool,
    /// The accounts and assets that make it up, largest first ("Détails").
    pub items: Vec<FinancialItem>,
}

/// One account or one asset of a financial row.
#[derive(Debug, Clone, PartialEq)]
pub struct FinancialItem {
    /// The account's name, or the asset's label.
    pub name: String,
    pub value: Money,
    pub available: Money,
    /// Blocked on the date (the account, or the account holding the asset): until when.
    pub blocked_until: Option<Date>,
    /// Who holds it: the account's owners, or the owners holding the asset on the date.
    pub owners: Vec<OwnerId>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FinancialView {
    /// Largest first (ties in the stable type order); zero rows omitted.
    pub rows: Vec<FinancialRow>,
    pub total: Money,
    pub available: Money,
}

/// Assets that are not financial: kept out of the financial wealth.
pub fn is_financial_asset(asset_type: AssetType) -> bool {
    !matches!(
        asset_type,
        AssetType::House | AssetType::Car | AssetType::Watch
    )
}

/// Code of a type in the settings: "account:SAVINGS", "asset:GOLD".
pub fn key_code(key: BreakdownKey) -> Option<String> {
    match key {
        BreakdownKey::Account(account_type) => Some(format!("account:{}", account_type.code())),
        BreakdownKey::Asset(asset_type) => Some(format!("asset:{}", asset_type.code())),
        BreakdownKey::Loans => None,
    }
}

pub fn key_from_code(code: &str) -> Option<BreakdownKey> {
    let (kind, type_code) = code.split_once(':')?;
    match kind {
        "account" => crate::model::AccountType::from_code(type_code).map(BreakdownKey::Account),
        "asset" => AssetType::from_code(type_code).map(BreakdownKey::Asset),
        _ => None,
    }
}

/// The types offered in Settings, in the stable order: the account types, then the financial
/// asset types. Not the deferred debit cards: what they hold is a debt, not savings.
pub fn financial_keys() -> Vec<BreakdownKey> {
    crate::model::AccountType::ALL
        .into_iter()
        .filter(|account_type| *account_type != crate::model::AccountType::Card)
        .map(BreakdownKey::Account)
        .chain(
            AssetType::ALL
                .into_iter()
                .filter(|asset_type| is_financial_asset(*asset_type))
                .map(BreakdownKey::Asset),
        )
        .collect()
}

/// The financial wealth on `date` (the owner's part, if given). `not_available`: the types
/// the user does not count as available quickly.
pub fn financial_view(
    s: &Snapshot,
    date: Date,
    owner: Option<Holder>,
    not_available: &[BreakdownKey],
) -> FinancialView {
    let blocked_until = |account_id| {
        s.account(account_id)
            .and_then(|account| account.blocked_until)
            .filter(|until| *until > date)
    };
    let mut rows: HashMap<BreakdownKey, FinancialRow> = HashMap::new();
    let mut add = |key: BreakdownKey,
                   name: &str,
                   owners: Vec<OwnerId>,
                   value: Money,
                   blocked: Option<Date>| {
        if !value.is_positive() {
            return;
        }
        let excluded = not_available.contains(&key);
        let row = rows.entry(key).or_insert(FinancialRow {
            key,
            value: Money::ZERO,
            available: Money::ZERO,
            blocked_until: None,
            excluded,
            items: Vec::new(),
        });
        let available = if blocked.is_none() && !excluded {
            value
        } else {
            Money::ZERO
        };
        row.value += value;
        row.available += available;
        row.blocked_until = row.blocked_until.max(blocked);
        row.items.push(FinancialItem {
            name: name.to_string(),
            value,
            available,
            blocked_until: blocked,
            owners,
        });
    };
    for account in valuation::account_values_at(s, date, owner, None) {
        let model = s.account(account.account_id);
        let name = model.map_or("", |model| model.name.as_str());
        let owners = model.map_or_else(Vec::new, |model| {
            model.owners.iter().map(|owner| owner.owner_id).collect()
        });
        add(
            BreakdownKey::Account(account.account_type),
            name,
            owners,
            account.counted(),
            blocked_until(account.account_id),
        );
    }
    for asset in &s.assets {
        if !is_financial_asset(asset.asset_type) {
            continue;
        }
        let Some(position) = valuation::position_at(s, asset, date, owner) else {
            continue;
        };
        // An asset held in a blocked account (employee savings…) is blocked with it.
        let blocked = asset.account_id.and_then(blocked_until);
        add(
            BreakdownKey::Asset(asset.asset_type),
            &asset.label,
            crate::analytics::assets::holders(s, asset.id, date),
            position.value,
            blocked,
        );
    }
    let mut rows: Vec<FinancialRow> = rows.into_values().collect();
    for row in &mut rows {
        row.items
            .sort_by(|a, b| b.value.cmp(&a.value).then(a.name.cmp(&b.name)));
    }
    rows.sort_by(|a, b| {
        b.value
            .cmp(&a.value)
            .then(a.key.stable_index().cmp(&b.key.stable_index()))
    });
    FinancialView {
        total: rows.iter().map(|row| row.value).sum(),
        available: rows.iter().map(|row| row.available).sum(),
        rows,
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::{AccountType, TradeSide};
    use crate::test_support::SnapshotBuilder;

    fn day() -> Date {
        date(2025, 6, 15)
    }

    fn row(view: &FinancialView, key: BreakdownKey) -> &FinancialRow {
        view.rows.iter().find(|row| row.key == key).unwrap()
    }

    #[test]
    fn blocked_accounts_excluded_types_and_goods() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Savings)
            .account(3, 1, AccountType::Savings)
            .account(4, 1, AccountType::Brokerage)
            .account_blocked(3, date(2027, 1, 1))
            .account_blocked(4, date(2029, 3, 31))
            .balance(1, day(), 200_000)
            .balance(2, day(), 1_000_000)
            .balance(3, day(), 500_000)
            .asset(1, AssetType::Gold, "Or")
            .asset(2, AssetType::House, "Maison")
            .asset(3, AssetType::Etf, "World")
            .asset_in_account(3, 4)
            .trade(1, 1, date(2025, 1, 2), TradeSide::Buy, "2", "1000")
            .trade(1, 2, date(2025, 1, 2), TradeSide::Buy, "1", "300000")
            .trade(1, 3, date(2025, 1, 2), TradeSide::Buy, "10", "100")
            .price(1, day(), "1500")
            .price(2, day(), "300000")
            .price(3, day(), "100")
            .build();
        let gold = BreakdownKey::Asset(AssetType::Gold);
        let view = financial_view(&s, day(), None, &[gold]);
        // House left out: 2 000 + 10 000 + 5 000 + 3 000 of gold + 1 000 of ETF.
        assert_eq!(view.total, Money::from_cents(2_100_000));
        // Blocked savings, gold (not counted as available) and the ETF of the blocked
        // account left out.
        assert_eq!(view.available, Money::from_cents(1_200_000));
        let savings = row(&view, BreakdownKey::Account(AccountType::Savings));
        assert_eq!(savings.value, Money::from_cents(1_500_000));
        assert_eq!(savings.available, Money::from_cents(1_000_000));
        assert_eq!(savings.blocked_until, Some(date(2027, 1, 1)));
        assert!(row(&view, gold).excluded);
        assert_eq!(row(&view, gold).available, Money::ZERO);
        // The detail tells which savings account is blocked.
        let names: Vec<(&str, Money)> = savings
            .items
            .iter()
            .map(|item| (item.name.as_str(), item.available))
            .collect();
        assert_eq!(names.len(), 2);
        assert_eq!(savings.items[0].available, Money::from_cents(1_000_000));
        assert_eq!(savings.items[1].blocked_until, Some(date(2027, 1, 1)));
        assert_eq!(savings.items[1].available, Money::ZERO);
        let etf = row(&view, BreakdownKey::Asset(AssetType::Etf));
        assert_eq!(etf.available, Money::ZERO);
        assert_eq!(etf.blocked_until, Some(date(2029, 3, 31)));
    }

    #[test]
    fn a_block_that_ended_no_longer_counts() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Savings)
            .account_blocked(1, date(2025, 6, 1))
            .balance(1, day(), 100_000)
            .build();
        let view = financial_view(&s, day(), None, &[]);
        assert_eq!(view.available, view.total);
        assert_eq!(view.rows[0].blocked_until, None);
    }
}
