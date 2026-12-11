//! Monthly budget targets per category (RUST/11-flux.md; yearly recap in RUST/12).

use std::collections::HashMap;

use crate::analytics::cashflow::FlowItem;
use crate::ids::CategoryId;
use crate::ownership::Holder;
use crate::ownership::Share;
use crate::snapshot::Snapshot;
use crate::{Date, Money, YearMonth};

#[derive(Debug, Clone, PartialEq)]
pub struct BudgetLine {
    pub category_id: CategoryId,
    /// Net spend of the month (≥ 0).
    pub actual: Money,
    pub budget: Money,
    /// budget − actual: positive = under budget.
    pub diff: Money,
    /// actual × 100 / budget, rounded down.
    pub pct: u32,
}

/// One line per budgeted category (even without spending), largest spend first, then by name.
/// `expenses` are the month's net outflows by category (from `cashflow_month`).
pub fn month_lines(s: &Snapshot, expenses: &[FlowItem]) -> Vec<BudgetLine> {
    let mut lines: Vec<BudgetLine> = s
        .budgets
        .iter()
        .map(|budget| {
            let actual = expenses
                .iter()
                .find(|item| item.category == Some(budget.category_id))
                .map_or(Money::ZERO, |item| item.amount);
            let pct = if budget.monthly.is_positive() {
                (actual.cents().max(0) * 100 / budget.monthly.cents()) as u32
            } else {
                0
            };
            BudgetLine {
                category_id: budget.category_id,
                actual,
                budget: budget.monthly,
                diff: budget.monthly - actual,
                pct,
            }
        })
        .collect();
    let name = |id: CategoryId| {
        s.category(id)
            .map(|category| category.name.to_lowercase())
            .unwrap_or_default()
    };
    lines.sort_by(|a, b| {
        b.actual
            .cmp(&a.actual)
            .then_with(|| name(a.category_id).cmp(&name(b.category_id)))
    });
    lines
}

/// Net spend of one category in one month: max(0, −Σ amounts), amounts × the owner's share.
pub fn category_month_spend(
    s: &Snapshot,
    category_id: CategoryId,
    month: YearMonth,
    owner: Option<Holder>,
) -> Money {
    let total: Money = s
        .txs
        .range(month.first_day(), month.next().first_day())
        .iter()
        .filter(|tx| tx.category_id == Some(category_id))
        .filter_map(|tx| {
            let share: Share = s.account_share(tx.account_id, owner)?;
            Some(share.apply(s.tx_amount(tx)?))
        })
        .sum();
    if total.is_negative() {
        -total
    } else {
        Money::ZERO
    }
}

/// Average monthly net spend of a category over the `n` full months before `today`'s month
/// (the current month excluded, months without spending counted as 0, refunds deducted). A
/// hint when creating a budget.
pub fn average_monthly_spend(s: &Snapshot, category_id: CategoryId, n: u32, today: Date) -> Money {
    if n == 0 {
        return Money::ZERO;
    }
    let current = YearMonth::of(today);
    let total: i64 = (1..=n as i32)
        .map(|back| {
            let mut month = current;
            for _ in 0..back {
                month = month.prev();
            }
            category_month_spend(s, category_id, month, None).cents()
        })
        .sum();
    // Rounded to the cent, half away from zero.
    let n = i64::from(n);
    Money::from_cents((total + n / 2) / n)
}

/// One month of a budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthStatus {
    pub month: YearMonth,
    /// Net spend of the month (≥ 0).
    pub actual: Money,
    pub budget: Money,
    /// budget − actual.
    pub diff: Money,
    /// actual > budget.
    pub over: bool,
}

/// How a budget was kept over some months.
#[derive(Debug, Clone, PartialEq)]
pub struct BudgetYearSummary {
    pub category_id: CategoryId,
    pub monthly: Money,
    pub months_evaluated: u32,
    pub months_under: u32,
    pub months_over: u32,
    /// Shares of the months, rounded down.
    pub under_pct: u32,
    pub over_pct: u32,
    pub total_actual: Money,
    pub total_budget: Money,
    pub total_diff: Money,
    pub months: Vec<MonthStatus>,
}

/// One summary per budgeted category over `months` (ascending), sorted by category name.
/// One pass over the transactions of the months: (category, month) → net amount.
pub fn budget_summaries(
    s: &Snapshot,
    months: &[YearMonth],
    owner: Option<Holder>,
) -> Vec<BudgetYearSummary> {
    let (Some(first), Some(last)) = (months.first(), months.last()) else {
        return Vec::new();
    };
    let mut net: HashMap<(CategoryId, YearMonth), Money> = HashMap::new();
    for tx in s.txs.range(first.first_day(), last.next().first_day()) {
        let Some(category_id) = tx.category_id else {
            continue;
        };
        if !s
            .budgets
            .iter()
            .any(|budget| budget.category_id == category_id)
        {
            continue;
        }
        if let Some(share) = s.account_share(tx.account_id, owner)
            && let Some(amount) = s.tx_amount(tx)
        {
            *net.entry((category_id, YearMonth::of(tx.booking_date)))
                .or_default() += share.apply(amount);
        }
    }

    let mut summaries: Vec<BudgetYearSummary> = s
        .budgets
        .iter()
        .map(|budget| {
            let statuses: Vec<MonthStatus> = months
                .iter()
                .map(|&month| {
                    let total = net
                        .get(&(budget.category_id, month))
                        .copied()
                        .unwrap_or(Money::ZERO);
                    let actual = if total.is_negative() {
                        -total
                    } else {
                        Money::ZERO
                    };
                    MonthStatus {
                        month,
                        actual,
                        budget: budget.monthly,
                        diff: budget.monthly - actual,
                        over: actual > budget.monthly,
                    }
                })
                .collect();
            let evaluated = statuses.len() as u32;
            let over = statuses.iter().filter(|status| status.over).count() as u32;
            let under = evaluated - over;
            let share = |count: u32| (count * 100).checked_div(evaluated).unwrap_or(0);
            let total_actual: Money = statuses.iter().map(|status| status.actual).sum();
            let total_budget = Money::from_cents(budget.monthly.cents() * i64::from(evaluated));
            BudgetYearSummary {
                category_id: budget.category_id,
                monthly: budget.monthly,
                months_evaluated: evaluated,
                months_under: under,
                months_over: over,
                under_pct: share(under),
                over_pct: share(over),
                total_actual,
                total_budget,
                total_diff: total_budget - total_actual,
                months: statuses,
            }
        })
        .collect();
    let name = |id: CategoryId| {
        s.category(id)
            .map(|category| category.name.to_lowercase())
            .unwrap_or_default()
    };
    summaries.sort_by_key(|summary| name(summary.category_id));
    summaries
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::AccountType;
    use crate::test_support::SnapshotBuilder;

    #[test]
    fn average_spend_over_full_months_before_today() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .category(1, "Restaurant")
            .tx(1, date(2025, 3, 10), -99_999, Some(1)) // current month: excluded
            .tx(1, date(2025, 2, 5), -12_000, Some(1))
            .tx(1, date(2025, 2, 6), 2_000, Some(1)) // refund deducted
            .tx(1, date(2024, 3, 5), -14_000, Some(1)) // 12 months back: included
            .tx(1, date(2024, 2, 5), -50_000, Some(1)) // 13 months back: excluded
            .build();
        let today = date(2025, 3, 15);
        // (10 000 + 14 000) / 12 months (10 of them without spending).
        assert_eq!(average_monthly_spend(&s, 1, 12, today).cents(), 2_000);
        assert_eq!(average_monthly_spend(&s, 1, 1, today).cents(), 10_000);
    }

    #[test]
    fn budget_summaries_count_months_with_refunds_deducted() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .category(1, "Restaurant")
            .category(2, "Courses")
            .budget(1, 10_000)
            .budget(2, 50_000)
            .tx(1, date(2024, 1, 5), -15_000, Some(1))
            .tx(1, date(2024, 1, 6), 6_000, Some(1))
            .tx(1, date(2024, 2, 5), -12_000, Some(1))
            .tx(1, date(2024, 2, 5), -60_000, Some(2))
            .build();
        let months = YearMonth::range_inclusive(YearMonth::new(2024, 1), YearMonth::new(2024, 3));
        let summaries = budget_summaries(&s, &months, None);
        let names: Vec<i64> = summaries
            .iter()
            .map(|summary| summary.category_id)
            .collect();
        assert_eq!(names, [2, 1], "sorted by name: Courses, Restaurant");
        let restaurant = &summaries[1];
        assert_eq!(
            restaurant.months[0].actual.cents(),
            9_000,
            "refund deducted: under"
        );
        assert!(!restaurant.months[0].over && restaurant.months[1].over);
        assert_eq!(
            restaurant.months[2].actual,
            Money::ZERO,
            "no spending: under"
        );
        assert_eq!((restaurant.months_under, restaurant.months_over), (2, 1));
        assert_eq!((restaurant.under_pct, restaurant.over_pct), (66, 33));
        assert_eq!(restaurant.total_actual.cents(), 21_000);
        assert_eq!(restaurant.total_budget.cents(), 30_000);
        assert_eq!(restaurant.total_diff.cents(), 9_000);
    }
}
