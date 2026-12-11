//! View model of the Home page: gross wealth, debts, net worth, breakdown (RUST/07).

use crate::analytics::valuation::{self, BreakdownRow, NetWorth};
use crate::ids::{AssetId, LoanId};
use crate::ownership::Holder;
use crate::snapshot::Snapshot;
use crate::{Date, Money};

#[derive(Debug, Clone, PartialEq)]
pub enum DebtRow {
    /// Principal still owed (× the owner's share).
    Loan { loan_id: LoanId, remaining: Money },
    /// Negative account balances, as a positive amount.
    CardsAndOverdrafts { total: Money },
}

impl DebtRow {
    pub fn amount(&self) -> Money {
        match self {
            DebtRow::Loan { remaining, .. } => *remaining,
            DebtRow::CardsAndOverdrafts { total } => *total,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HomeView {
    pub as_of: Date,
    pub net_worth: NetWorth,
    /// What is owned, by account type and asset type; non-zero, largest first.
    pub asset_rows: Vec<BreakdownRow>,
    /// One row per loan (largest first), then cards and overdrafts; non-zero.
    pub debt_rows: Vec<DebtRow>,
    /// Assets held without any known price (worth zero until a price is entered).
    pub assets_without_price: Vec<AssetId>,
}

pub fn home_view(s: &Snapshot, owner: Option<Holder>, today: Date) -> HomeView {
    let net_worth = valuation::net_worth_at(s, today, owner);

    let mut loans = valuation::loan_debts_at(s, today, owner);
    loans.sort_by_key(|(_, remaining)| std::cmp::Reverse(*remaining)); // largest first
    let mut debt_rows: Vec<DebtRow> = loans
        .into_iter()
        .map(|(loan_id, remaining)| DebtRow::Loan { loan_id, remaining })
        .collect();
    if !net_worth.card_debts.is_zero() {
        debt_rows.push(DebtRow::CardsAndOverdrafts {
            total: net_worth.card_debts,
        });
    }

    let assets_without_price = valuation::positions_at(s, today, owner)
        .into_iter()
        .filter(|position| position.price.is_none())
        .map(|position| position.asset_id)
        .collect();

    HomeView {
        as_of: today,
        net_worth,
        asset_rows: valuation::gross_breakdown(s, today, owner),
        debt_rows,
        assets_without_price,
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::analytics::valuation::BreakdownKey;
    use crate::model::{AccountType, AssetType, TradeSide};
    use crate::test_support::SnapshotBuilder;

    #[test]
    fn home_rows_are_sorted_and_debts_listed_by_loan_then_cards() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Savings)
            .account(3, 1, AccountType::Card)
            .account(4, 1, AccountType::Savings)
            .balance(1, date(2025, 1, 1), 200_000)
            .balance(2, date(2025, 1, 1), 500_000)
            .balance(3, date(2025, 1, 1), -30_000)
            .balance(4, date(2025, 1, 1), 0)
            .asset(1, AssetType::Etf, "World")
            .asset(2, AssetType::Watch, "Montre")
            .price(1, date(2025, 1, 1), "100")
            .trade(1, 1, date(2024, 1, 1), TradeSide::Buy, "30", "80")
            .trade(1, 2, date(2024, 1, 1), TradeSide::Buy, "1", "900")
            .loan(1, &[(1, 10_000)], 1_200_000, "0", date(2025, 1, 1), 12)
            .loan(2, &[(1, 10_000)], 12_000_000, "0", date(2025, 1, 1), 120)
            .build();
        let view = home_view(&s, None, date(2025, 6, 15));

        let keys: Vec<_> = view.asset_rows.iter().map(|row| row.key).collect();
        assert_eq!(
            keys,
            [
                BreakdownKey::Account(AccountType::Savings),
                BreakdownKey::Asset(AssetType::Etf),
                BreakdownKey::Account(AccountType::Checking),
            ],
            "largest first, zero rows (watch without price, empty savings) left out"
        );
        assert_eq!(view.net_worth.gross, Money::from_cents(1_000_000));
        assert_eq!(
            view.debt_rows,
            vec![
                DebtRow::Loan {
                    loan_id: 2,
                    remaining: Money::from_cents(11_400_000)
                },
                DebtRow::Loan {
                    loan_id: 1,
                    remaining: Money::from_cents(600_000)
                },
                DebtRow::CardsAndOverdrafts {
                    total: Money::from_cents(30_000)
                },
            ]
        );
        assert_eq!(view.assets_without_price, [2]);
        assert_eq!(
            view.net_worth.net,
            Money::from_cents(1_000_000 - 11_400_000 - 600_000 - 30_000)
        );
    }
}
