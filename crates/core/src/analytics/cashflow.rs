//! Cash flow of a month: incomes and expenses by category, fixed and other expenses, budgets,
//! spending per day, drill-down (RUST/11-flux.md).

use std::collections::HashMap;

use crate::analytics::budgets::{self, BudgetLine};
use crate::ids::{CategoryId, TxId};
use crate::model::Tx;
use crate::ownership::Holder;
use crate::snapshot::Snapshot;
use crate::{Date, Money, YearMonth};

/// A category, `None` = uncategorized.
pub type CategoryKey = Option<CategoryId>;

/// An inflow or outflow of one category (amount > 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowItem {
    pub category: CategoryKey,
    pub amount: Money,
}

/// Spending of one day of the month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayCell {
    pub date: Date,
    /// Σ of the day's debits, as a positive amount.
    pub spent: Money,
    /// Number of debits that day.
    pub tx_count: usize,
    /// 0 = nothing spent, then 1 to 4 by quartile of the spending days.
    pub level: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CashflowMonth {
    pub month: YearMonth,
    /// Largest first.
    pub incomes: Vec<FlowItem>,
    /// Largest first.
    pub expenses: Vec<FlowItem>,
    pub total_in: Money,
    pub total_out: Money,
    /// total_in − total_out.
    pub net: Money,
    /// Expenses of categories flagged `fixed_charge`.
    pub fixed_expenses: Vec<FlowItem>,
    pub other_expenses: Vec<FlowItem>,
    pub budget_lines: Vec<BudgetLine>,
    /// One per day of the month.
    pub days: Vec<DayCell>,
    /// Number of transactions in the month (for the empty state).
    pub tx_count: usize,
}

/// The month's transactions (owner's accounts only, if given), each with its amount × share in
/// the reference currency (a transaction without exchange rate is left out).
/// The month's flows: "Transfer" categories are left out, neither income nor spending (money
/// moved between one's own accounts, a deferred card's monthly debit).
fn month_txs(s: &Snapshot, month: YearMonth, owner: Option<Holder>) -> Vec<(&Tx, Money)> {
    s.txs
        .range(month.first_day(), month.next().first_day())
        .iter()
        .filter(|tx| {
            !tx.category_id
                .and_then(|id| s.category(id))
                .is_some_and(|category| category.transfer)
        })
        .filter_map(|tx| {
            let share = s.account_share(tx.account_id, owner)?;
            Some((tx, share.apply(s.tx_amount(tx)?)))
        })
        .collect()
}

pub fn cashflow_month(s: &Snapshot, month: YearMonth, owner: Option<Holder>) -> CashflowMonth {
    let txs = month_txs(s, month, owner);

    // Per category: positives, negatives, and whether each side exists.
    #[derive(Default)]
    struct Sums {
        positive: Money,
        negative: Money,
        has_positive: bool,
        has_negative: bool,
    }
    let mut by_category: HashMap<CategoryKey, Sums> = HashMap::new();
    for (tx, amount) in &txs {
        let sums = by_category.entry(tx.category_id).or_default();
        if amount.is_negative() {
            sums.negative += *amount;
            sums.has_negative = true;
        } else if amount.is_positive() {
            sums.positive += *amount;
            sums.has_positive = true;
        }
    }

    // A category on both sides is netted: it is an income or an expense of its net amount.
    let mut incomes = Vec::new();
    let mut expenses = Vec::new();
    for (category, sums) in by_category {
        let (income, expense) = if sums.has_positive && sums.has_negative {
            let net = sums.positive + sums.negative;
            if net.is_positive() {
                (net, Money::ZERO)
            } else {
                (Money::ZERO, -net)
            }
        } else {
            (sums.positive, -sums.negative)
        };
        if income.is_positive() {
            incomes.push(FlowItem {
                category,
                amount: income,
            });
        }
        if expense.is_positive() {
            expenses.push(FlowItem {
                category,
                amount: expense,
            });
        }
    }
    sort_items(&mut incomes);
    sort_items(&mut expenses);

    let total_in: Money = incomes.iter().map(|item| item.amount).sum();
    let total_out: Money = expenses.iter().map(|item| item.amount).sum();
    let (fixed_expenses, other_expenses) = expenses.iter().partition(|item| {
        item.category
            .and_then(|id| s.category(id))
            .is_some_and(|category| category.fixed_charge)
    });

    CashflowMonth {
        month,
        budget_lines: budgets::month_lines(s, &expenses),
        days: day_cells(month, &txs),
        tx_count: txs.len(),
        incomes,
        expenses,
        total_in,
        total_out,
        net: total_in - total_out,
        fixed_expenses,
        other_expenses,
    }
}

/// Largest amount first; ties by category id (stable).
fn sort_items(items: &mut [FlowItem]) {
    items.sort_by(|a, b| b.amount.cmp(&a.amount).then(a.category.cmp(&b.category)));
}

/// One cell per day; levels by quartile of the spending days, like the Kotlin app:
/// with the sorted spends `a`, q1 = a[n/4], q2 = a[n/2], q3 = a[3n/4]; level 1 if ≤ q1,
/// 2 if ≤ q2, 3 if ≤ q3, 4 above.
fn day_cells(month: YearMonth, txs: &[(&Tx, Money)]) -> Vec<DayCell> {
    let mut cells: Vec<DayCell> = Vec::new();
    let mut day = month.first_day();
    while day <= month.last_day() {
        let debits = txs
            .iter()
            .filter(|(tx, amount)| tx.booking_date == day && amount.is_negative());
        let (spent, tx_count) = debits.fold((Money::ZERO, 0), |(total, count), (_, amount)| {
            (total - *amount, count + 1)
        });
        cells.push(DayCell {
            date: day,
            spent,
            tx_count,
            level: 0,
        });
        day = match day.tomorrow() {
            Ok(next) => next,
            Err(_) => break,
        };
    }

    let mut spends: Vec<Money> = cells
        .iter()
        .map(|cell| cell.spent)
        .filter(|spent| spent.is_positive())
        .collect();
    spends.sort();
    if !spends.is_empty() {
        let n = spends.len();
        let (q1, q2, q3) = (spends[n / 4], spends[n / 2], spends[(3 * n / 4).min(n - 1)]);
        for cell in cells.iter_mut().filter(|cell| cell.spent.is_positive()) {
            cell.level = if cell.spent <= q1 {
                1
            } else if cell.spent <= q2 {
                2
            } else if cell.spent <= q3 {
                3
            } else {
                4
            };
        }
    }
    cells
}

/// Transactions of some categories in a month (owner's accounts only), most recent first.
/// Several categories: the "Autres" slice of a chart.
pub fn month_category_txs(
    s: &Snapshot,
    month: YearMonth,
    categories: &[CategoryKey],
    owner: Option<Holder>,
) -> Vec<TxId> {
    let mut txs: Vec<&Tx> = month_txs(s, month, owner)
        .into_iter()
        .map(|(tx, _)| tx)
        .filter(|tx| categories.contains(&tx.category_id))
        .collect();
    txs.sort_by_key(|tx| std::cmp::Reverse((tx.booking_date, tx.id))); // most recent first
    txs.into_iter().map(|tx| tx.id).collect()
}

/// Transactions of a day (owner's accounts only), most recent id first.
pub fn day_txs(s: &Snapshot, date: Date, owner: Option<Holder>) -> Vec<TxId> {
    let mut ids: Vec<TxId> = month_txs(s, YearMonth::of(date), owner)
        .into_iter()
        .map(|(tx, _)| tx)
        .filter(|tx| tx.booking_date == date)
        .map(|tx| tx.id)
        .collect();
    ids.sort_by(|a, b| b.cmp(a));
    ids
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::AccountType;
    use crate::test_support::SnapshotBuilder;

    fn march() -> YearMonth {
        YearMonth::new(2025, 3)
    }

    fn base() -> SnapshotBuilder {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .account(1, 1, AccountType::Checking)
            .account_shared(2, &[(1, 5000), (2, 5000)], AccountType::Checking)
            .category(1, "Salaire")
            .category(2, "Remboursements")
            .category(3, "Logement")
            .category(4, "Neutre")
            .category_flags(3, true, false, false)
    }

    /// March 2025: groceries paid in euros and in dollars (1 $ = 0.90 € until March 14,
    /// 0.80 € from March 15), a transfer of 1 000 € that arrives as 1 240 $ (992 €), and a
    /// payment in pounds without any rate.
    fn two_currencies() -> Snapshot {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(3, 1, AccountType::Checking)
            .account_currency(3, "USD")
            .category(2, "Courses")
            .category(5, "Virements")
            .category_flags(5, false, false, true)
            .budget(2, 14_000)
            .fx_rate("USD", date(2025, 3, 1), "0.9")
            .fx_rate("USD", date(2025, 3, 15), "0.8")
            .tx(1, date(2025, 3, 5), -10_000, Some(2))
            .tx(3, date(2025, 3, 10), -5_000, Some(2))
            .last_tx_currency("USD")
            .tx(3, date(2025, 3, 20), -2_500, Some(2))
            .last_tx_currency("USD")
            .tx(1, date(2025, 3, 16), -100_000, Some(5))
            .tx(3, date(2025, 3, 16), 124_000, Some(5))
            .last_tx_currency("USD")
            .tx(1, date(2025, 3, 25), -9_999, Some(2))
            .last_tx_currency("GBP")
            .build()
    }

    #[test]
    fn flows_in_two_currencies_are_added_in_euros() {
        let s = two_currencies();
        let month = cashflow_month(&s, march(), None);
        // 100 € + 50 $ × 0.90 + 25 $ × 0.80; the pounds are left out (no rate).
        assert_eq!(amount(&month.expenses, Some(2)), Some(16_500));
        // The transfer is neither income nor spending, even the 8 € lost in the exchange.
        assert_eq!(amount(&month.expenses, Some(5)), None);
        assert_eq!(amount(&month.incomes, Some(5)), None);
        assert_eq!(
            month.days[9].spent,
            Money::from_cents(4_500),
            "March 10, in euros"
        );
        // Budget of 140 €: under it in euros alone, over it with the dollars.
        let line = &month.budget_lines[0];
        assert_eq!(line.actual, Money::from_cents(16_500));
        assert!(line.actual > line.budget);

        let in_out =
            crate::analytics::recap::in_out_between(&s, date(2025, 3, 1), date(2025, 3, 31), None);
        assert_eq!(
            in_out.spending,
            Money::from_cents(16_500),
            "transfers left out"
        );
        let spending = crate::analytics::spending::spending(
            &s,
            date(2025, 3, 1),
            date(2025, 3, 31),
            None,
            None,
            crate::analytics::spending::GroupBy::Category,
        );
        assert_eq!(
            spending.spending,
            Money::from_cents(16_500),
            "transfers left out"
        );
        let ids: Vec<_> = s.txs.all().iter().map(|tx| tx.id).collect();
        let summary = crate::analytics::tx_query::summarize(&s, &ids, None);
        assert_eq!(summary.count, 6);
        assert_eq!(summary.net, Money::from_cents(-17_300));
    }

    /// A deferred debit card: its payments are on the card account, their monthly total is
    /// debited from the checking account and put in a "Transfer" category. Counted once.
    #[test]
    fn a_deferred_card_debit_is_counted_once() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Card)
            .category(1, "Salaire")
            .category_flags(1, false, true, false)
            .category(2, "Courses")
            .category(5, "Virements")
            .category_flags(5, false, false, true)
            .tx(1, date(2025, 3, 25), 300_000, Some(1))
            .tx(2, date(2025, 3, 5), -120_000, Some(2))
            .tx(2, date(2025, 3, 12), -79_772, Some(2))
            .tx(1, date(2025, 3, 31), -199_772, Some(5))
            .build();
        let month = cashflow_month(&s, march(), None);
        assert_eq!(month.total_out, Money::from_cents(199_772));
        assert_eq!(month.total_in, Money::from_cents(300_000));
        assert_eq!(amount(&month.expenses, Some(5)), None);
        assert_eq!(
            month.days[30].spent,
            Money::ZERO,
            "no spike on the debit day"
        );

        let in_out =
            crate::analytics::recap::in_out_between(&s, date(2025, 3, 1), date(2025, 3, 31), None);
        assert_eq!(in_out.spending, Money::from_cents(199_772));
        assert_eq!(in_out.savings, Money::from_cents(100_228));
    }

    /// From one's own account to a joint account: nothing, for the household or for one
    /// owner (it used to be 250 € of spending for Alex, his share given to the joint account).
    #[test]
    fn a_transfer_to_a_joint_account_is_neither_income_nor_spending() {
        let s = base()
            .category(5, "Virements")
            .category_flags(5, false, false, true)
            .tx(1, date(2025, 3, 10), -50_000, Some(5))
            .tx(2, date(2025, 3, 10), 50_000, Some(5))
            .build();
        for owner in [None, Some(Holder::Owner(1)), Some(Holder::Owner(2))] {
            let month = cashflow_month(&s, march(), owner);
            assert_eq!(month.total_in, Money::ZERO, "{owner:?}");
            assert_eq!(month.total_out, Money::ZERO, "{owner:?}");
            let in_out = crate::analytics::recap::in_out_between(
                &s,
                date(2025, 3, 1),
                date(2025, 3, 31),
                owner,
            );
            assert_eq!(in_out.spending, Money::ZERO, "{owner:?}");
            assert_eq!(in_out.income, Money::ZERO, "{owner:?}");
        }
    }

    fn amount(items: &[FlowItem], category: CategoryKey) -> Option<i64> {
        items
            .iter()
            .find(|item| item.category == category)
            .map(|item| item.amount.cents())
    }

    #[test]
    fn categories_on_both_sides_are_netted() {
        let s = base()
            .tx(1, date(2025, 3, 1), 10_000, Some(1))
            .tx(1, date(2025, 3, 2), -3_000, Some(1))
            .tx(1, date(2025, 3, 3), -10_000, Some(2))
            .tx(1, date(2025, 3, 4), 3_000, Some(2))
            .tx(1, date(2025, 3, 5), 5_000, Some(4))
            .tx(1, date(2025, 3, 6), -5_000, Some(4))
            .tx(1, date(2025, 3, 7), 2_000, None)
            .tx(1, date(2025, 3, 8), -500, None)
            .build();
        let month = cashflow_month(&s, march(), None);
        assert_eq!(amount(&month.incomes, Some(1)), Some(7_000));
        assert_eq!(amount(&month.expenses, Some(1)), None);
        assert_eq!(amount(&month.expenses, Some(2)), Some(7_000));
        assert_eq!(
            amount(&month.incomes, Some(4)),
            None,
            "+50 and -50: on neither side"
        );
        assert_eq!(amount(&month.expenses, Some(4)), None);
        assert_eq!(
            amount(&month.incomes, None),
            Some(1_500),
            "uncategorized is netted too"
        );
        assert_eq!(month.total_in.cents(), 8_500);
        assert_eq!(month.total_out.cents(), 7_000);
        assert_eq!(month.net.cents(), 1_500);
        assert_eq!(month.tx_count, 8);
    }

    #[test]
    fn fixed_and_other_expenses() {
        let s = base()
            .tx(1, date(2025, 3, 1), -80_000, Some(3))
            .tx(1, date(2025, 3, 2), -2_000, None)
            .build();
        let month = cashflow_month(&s, march(), None);
        assert_eq!(
            month.fixed_expenses,
            [FlowItem {
                category: Some(3),
                amount: Money::from_cents(80_000)
            }]
        );
        assert_eq!(
            month.other_expenses,
            [FlowItem {
                category: None,
                amount: Money::from_cents(2_000)
            }]
        );
    }

    #[test]
    fn owner_filter_applies_shares() {
        let s = base()
            .tx(1, date(2025, 3, 1), -1_000, Some(3))
            .tx(2, date(2025, 3, 1), -4_000, Some(3))
            .build();
        let eva = cashflow_month(&s, march(), Some(Holder::Owner(2)));
        assert_eq!(
            eva.total_out.cents(),
            2_000,
            "half of the joint account only"
        );
        assert_eq!(
            month_category_txs(&s, march(), &[Some(3)], Some(Holder::Owner(2))).len(),
            1
        );
    }

    #[test]
    fn budget_lines_include_unspent_and_overspent_categories() {
        let s = base()
            .budget(3, 50_000)
            .budget(4, 10_000)
            .tx(1, date(2025, 3, 1), -60_000, Some(3))
            .build();
        let month = cashflow_month(&s, march(), None);
        assert_eq!(month.budget_lines.len(), 2);
        let housing = &month.budget_lines[0];
        assert_eq!(
            (housing.category_id, housing.diff.cents(), housing.pct),
            (3, -10_000, 120)
        );
        let unspent = &month.budget_lines[1];
        assert_eq!((unspent.actual, unspent.pct), (Money::ZERO, 0));
        assert_eq!(
            budgets::category_month_spend(&s, 3, march(), None).cents(),
            60_000
        );
    }

    #[test]
    fn day_strip_levels_follow_quartiles() {
        let s = base()
            .tx(1, date(2025, 3, 1), -1_000, None)
            .tx(1, date(2025, 3, 2), -2_000, None)
            .tx(1, date(2025, 3, 3), -3_000, None)
            .tx(1, date(2025, 3, 4), -4_000, None)
            .tx(1, date(2025, 3, 5), -2_000, None)
            .tx(1, date(2025, 3, 5), -3_000, None)
            .tx(1, date(2025, 3, 6), 9_000, None)
            .build();
        let month = cashflow_month(&s, march(), None);
        assert_eq!(month.days.len(), 31);
        let levels: Vec<u8> = month.days[..6].iter().map(|day| day.level).collect();
        assert_eq!(
            levels,
            [1, 1, 2, 3, 4, 0],
            "10, 20, 30, 40, 50 then a day with only a credit"
        );
        assert_eq!(month.days[4].tx_count, 2);
        assert_eq!(month.days[4].spent.cents(), 5_000);
        assert_eq!(
            cashflow_month(&s, YearMonth::new(2025, 2), None).days.len(),
            28
        );
    }

    #[test]
    fn drill_down_lists_are_most_recent_first() {
        let s = base()
            .tx(1, date(2025, 3, 1), -1_000, Some(3))
            .tx(1, date(2025, 3, 9), -2_000, Some(3))
            .tx(1, date(2025, 4, 1), -3_000, Some(3))
            .tx(1, date(2025, 3, 9), -50, None)
            .build();
        let ids = month_category_txs(&s, march(), &[Some(3)], None);
        let dates: Vec<_> = ids
            .iter()
            .map(|id| s.txs.get(*id).unwrap().booking_date)
            .collect();
        assert_eq!(dates, [date(2025, 3, 9), date(2025, 3, 1)]);
        assert_eq!(day_txs(&s, date(2025, 3, 9), None).len(), 2);
        assert_eq!(
            month_category_txs(&s, march(), &[Some(3), None], None).len(),
            3,
            "several categories (the \"Autres\" slice)"
        );
    }
}
