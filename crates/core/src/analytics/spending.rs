//! Spending and income over any period, grouped by category and/or month (RUST/29: the
//! `spending` tool of the assistant). Same rules as the Recap: income = credits of the `income`
//! categories; every other category gives its net amount (debits − refunds).

use std::collections::BTreeMap;

use crate::dates::YearMonth;
use crate::ids::CategoryId;
use crate::ownership::Holder;
use crate::snapshot::Snapshot;
use crate::{Date, Money};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupBy {
    Category,
    Month,
    CategoryMonth,
}

/// One group: `category` (`None` = uncategorized; absent when grouped by month only) and
/// `month` (absent when grouped by category only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendingRow {
    pub category: Option<Option<CategoryId>>,
    pub month: Option<YearMonth>,
    /// Net spent (positive = money out), income categories excluded.
    pub spent: Money,
    /// Credits of the income categories.
    pub income: Money,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spending {
    pub rows: Vec<SpendingRow>,
    /// Credits of the income categories.
    pub income: Money,
    /// Net spent, without the internal transfers and the savings ("Épargne") categories.
    pub spending: Money,
    /// Net put into the savings categories.
    pub savings_transfers: Money,
}

/// Between `from` and `to` (both included), the owner's share of each transaction; only the
/// given `categories` if any (`None` in the list = uncategorized).
pub fn spending(
    s: &Snapshot,
    from: Date,
    to: Date,
    owner: Option<Holder>,
    categories: Option<&[Option<CategoryId>]>,
    group_by: GroupBy,
) -> Spending {
    let end = to.tomorrow().unwrap_or(to);
    let mut groups: BTreeMap<(Option<Option<CategoryId>>, Option<YearMonth>), SpendingRow> =
        BTreeMap::new();
    let mut total = Spending {
        rows: Vec::new(),
        income: Money::ZERO,
        spending: Money::ZERO,
        savings_transfers: Money::ZERO,
    };
    for tx in s.txs.range(from, end) {
        if categories.is_some_and(|wanted| !wanted.contains(&tx.category_id)) {
            continue;
        }
        let (Some(share), Some(amount)) = (s.account_share(tx.account_id, owner), s.tx_amount(tx))
        else {
            continue;
        };
        let amount = share.apply(amount);
        let category = tx.category_id.and_then(|id| s.category(id));
        let is_income = category.is_some_and(|c| c.income);
        let key = (
            matches!(group_by, GroupBy::Category | GroupBy::CategoryMonth)
                .then_some(tx.category_id),
            matches!(group_by, GroupBy::Month | GroupBy::CategoryMonth)
                .then(|| YearMonth::of(tx.booking_date)),
        );
        let row = groups.entry(key).or_insert_with(|| SpendingRow {
            category: key.0,
            month: key.1,
            spent: Money::ZERO,
            income: Money::ZERO,
            count: 0,
        });
        row.count += 1;
        if is_income {
            if amount.is_positive() {
                row.income += amount;
                total.income += amount;
            }
        } else {
            row.spent -= amount;
            if category.is_some_and(|c| c.investment) {
                total.savings_transfers -= amount;
            } else if !category.is_some_and(|c| c.transfer) {
                total.spending -= amount;
            }
        }
    }
    total.rows = groups.into_values().collect();
    // Largest spending first when grouped by category only; chronological otherwise.
    if group_by == GroupBy::Category {
        total.rows.sort_by_key(|row| std::cmp::Reverse(row.spent));
    }
    total
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::AccountType;
    use crate::test_support::SnapshotBuilder;

    fn snapshot() -> Snapshot {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .account(1, 1, AccountType::Checking)
            .category(1, "Salaire")
            .category_flags(1, false, true, false)
            .category(2, "Courses")
            .category(3, "Virement")
            .category_flags(3, false, false, true)
            .tx_desc(1, date(2026, 10, 1), 300_000, Some(1), "SALAIRE")
            .tx_desc(1, date(2026, 10, 5), -12_000, Some(2), "CB MARCHE")
            .tx_desc(1, date(2026, 10, 9), 2_000, Some(2), "REMBOURSEMENT MARCHE")
            .tx_desc(1, date(2026, 11, 5), -8_000, Some(2), "CB MARCHE")
            .tx_desc(1, date(2026, 11, 6), -50_000, Some(3), "VIR LIVRET")
            .tx_desc(1, date(2026, 11, 7), -1_000, None, "INCONNU")
            .build()
    }

    #[test]
    fn by_category_then_by_month() {
        let s = snapshot();
        let (from, to) = (date(2026, 10, 1), date(2026, 11, 30));
        let result = spending(&s, from, to, None, None, GroupBy::Category);
        let spent: Vec<(Option<Option<CategoryId>>, i64)> = result
            .rows
            .iter()
            .map(|row| (row.category, row.spent.cents()))
            .collect();
        // Refunds count against the spending; largest first.
        assert_eq!(
            spent,
            [
                (Some(Some(3)), 50_000),
                (Some(Some(2)), 18_000),
                (Some(None), 1_000),
                (Some(Some(1)), 0)
            ]
        );
        assert_eq!(result.income, Money::from_cents(300_000));
        // The internal transfer is not spending.
        assert_eq!(result.spending, Money::from_cents(19_000));

        let by_month = spending(&s, from, to, None, Some(&[Some(2)]), GroupBy::Month);
        let months: Vec<(Option<YearMonth>, i64)> = by_month
            .rows
            .iter()
            .map(|row| (row.month, row.spent.cents()))
            .collect();
        assert_eq!(
            months,
            [
                (Some(YearMonth::new(2026, 10)), 10_000),
                (Some(YearMonth::new(2026, 11)), 8_000)
            ]
        );
        // Another owner holds no share of the account.
        assert!(
            spending(&s, from, to, Some(Holder::Owner(2)), None, GroupBy::Month)
                .rows
                .is_empty()
        );
    }
}
