//! Frais fixes (RUST/22-frais-fixes.md): a month calendar of the transactions of chosen
//! categories (fixed charges by default), each with its total since January 1st, and a recap
//! per category.

use std::collections::{BTreeSet, HashMap};

use crate::categorize::normalize;
use crate::dates::weekday_index;
use crate::ids::{AccountId, CategoryId, TxId};
use crate::model::Tx;
use crate::ownership::Holder;
use crate::snapshot::Snapshot;
use crate::{Date, Money, YearMonth};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecurringFilter {
    pub owner: Option<Holder>,
    pub account: Option<AccountId>,
    /// Empty = no category (empty calendar).
    pub categories: BTreeSet<CategoryId>,
}

/// A transaction of the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecurringItem {
    pub tx_id: TxId,
    /// Amount × the owner's share.
    pub amount: Money,
    /// Total since January 1st of the transactions with the same normalized label.
    pub ytd_total: Money,
}

/// A box of the calendar: `date` is `None` before the 1st and after the last day.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalendarDay {
    pub date: Option<Date>,
    /// Largest expenses first.
    pub items: Vec<RecurringItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecurringRecapRow {
    pub category_id: CategoryId,
    pub month_total: Money,
    pub previous_month_total: Money,
    pub ytd_total: Money,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecurringMonth {
    pub month: YearMonth,
    /// Monday first.
    pub weeks: Vec<[CalendarDay; 7]>,
    /// Categories with transactions this month, the previous one or since January 1st
    /// (so that the totals add up), largest |month total| first, then |year total|.
    pub recap: Vec<RecurringRecapRow>,
    pub month_total: Money,
    pub previous_month_total: Money,
    pub ytd_total: Money,
}

/// Default selection: the categories flagged `fixed_charge`.
pub fn default_recurring_categories(s: &Snapshot) -> BTreeSet<CategoryId> {
    s.categories
        .iter()
        .filter(|category| category.fixed_charge)
        .map(|category| category.id)
        .collect()
}

/// Transactions of `[from, to)` passing the filter, with their amount × share.
fn filtered<'a>(
    s: &'a Snapshot,
    from: Date,
    to: Date,
    filter: &RecurringFilter,
) -> Vec<(&'a Tx, Money)> {
    s.txs
        .range(from, to)
        .iter()
        .filter(|tx| {
            tx.category_id
                .is_some_and(|c| filter.categories.contains(&c))
        })
        .filter(|tx| {
            filter
                .account
                .is_none_or(|account| tx.account_id == account)
        })
        .filter_map(|tx| {
            let share = s.account_share(tx.account_id, filter.owner)?;
            Some((tx, share.apply(s.tx_amount(tx)?)))
        })
        .collect()
}

pub fn recurring_month(s: &Snapshot, month: YearMonth, filter: &RecurringFilter) -> RecurringMonth {
    let first = month.first_day();
    let next = month.next().first_day();
    let january = YearMonth::new(month.year, 1).first_day();
    let previous = month.prev();

    let month_txs = filtered(s, first, next, filter);
    let ytd_txs = filtered(s, january, next, filter);
    let previous_txs = filtered(s, previous.first_day(), first, filter);

    let mut ytd_by_label: HashMap<String, Money> = HashMap::new();
    let mut ytd_by_category: HashMap<CategoryId, Money> = HashMap::new();
    for (tx, amount) in &ytd_txs {
        *ytd_by_label.entry(normalize(&tx.description)).or_default() += *amount;
        if let Some(category) = tx.category_id {
            *ytd_by_category.entry(category).or_default() += *amount;
        }
    }
    let mut previous_by_category: HashMap<CategoryId, Money> = HashMap::new();
    for (tx, amount) in &previous_txs {
        if let Some(category) = tx.category_id {
            *previous_by_category.entry(category).or_default() += *amount;
        }
    }

    // Recap: every category seen this month, the previous one or since January 1st.
    let mut month_by_category: HashMap<CategoryId, Money> = HashMap::new();
    for (tx, amount) in &month_txs {
        if let Some(category) = tx.category_id {
            *month_by_category.entry(category).or_default() += *amount;
        }
    }
    let categories: BTreeSet<CategoryId> = month_by_category
        .keys()
        .chain(previous_by_category.keys())
        .chain(ytd_by_category.keys())
        .copied()
        .collect();
    let total = |map: &HashMap<CategoryId, Money>, id| map.get(&id).copied().unwrap_or_default();
    let mut recap: Vec<RecurringRecapRow> = categories
        .into_iter()
        .map(|category_id| RecurringRecapRow {
            category_id,
            month_total: total(&month_by_category, category_id),
            previous_month_total: total(&previous_by_category, category_id),
            ytd_total: total(&ytd_by_category, category_id),
        })
        .collect();
    recap.sort_by_key(|row| {
        (
            std::cmp::Reverse(row.month_total.abs()),
            std::cmp::Reverse(row.ytd_total.abs()),
            row.category_id,
        )
    });

    // Calendar.
    let mut days: Vec<CalendarDay> = vec![CalendarDay::default(); weekday_index(first)];
    let mut date = first;
    while date < next {
        let mut items: Vec<RecurringItem> = month_txs
            .iter()
            .filter(|(tx, _)| tx.booking_date == date)
            .map(|(tx, amount)| RecurringItem {
                tx_id: tx.id,
                amount: *amount,
                ytd_total: ytd_by_label
                    .get(&normalize(&tx.description))
                    .copied()
                    .unwrap_or_default(),
            })
            .collect();
        items.sort_by_key(|item| (item.amount, item.tx_id));
        days.push(CalendarDay {
            date: Some(date),
            items,
        });
        date = date.tomorrow().expect("dates of a month");
    }
    while !days.len().is_multiple_of(7) {
        days.push(CalendarDay::default());
    }
    let weeks = days
        .chunks(7)
        .map(|week| std::array::from_fn(|i| week[i].clone()))
        .collect();

    RecurringMonth {
        month,
        weeks,
        month_total: recap.iter().map(|row| row.month_total).sum(),
        previous_month_total: recap.iter().map(|row| row.previous_month_total).sum(),
        ytd_total: recap.iter().map(|row| row.ytd_total).sum(),
        recap,
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::AccountType;
    use crate::test_support::SnapshotBuilder;

    fn all(categories: &[CategoryId]) -> RecurringFilter {
        RecurringFilter {
            categories: categories.iter().copied().collect(),
            ..RecurringFilter::default()
        }
    }

    #[test]
    fn calendar_layout() {
        let s = SnapshotBuilder::new().build();
        // March 2025 starts on a Saturday: 5 empty boxes, 31 days, 6 weeks.
        let march = recurring_month(&s, YearMonth::new(2025, 3), &all(&[]));
        assert_eq!(march.weeks.len(), 6);
        assert!(march.weeks[0][..5].iter().all(|day| day.date.is_none()));
        assert_eq!(march.weeks[0][5].date, Some(date(2025, 3, 1)));
        assert_eq!(march.weeks[5][0].date, Some(date(2025, 3, 31)));
        assert!(march.weeks[5][1..].iter().all(|day| day.date.is_none()));
        // February 2027 starts on a Monday: no empty box first, exactly 4 weeks.
        let february = recurring_month(&s, YearMonth::new(2027, 2), &all(&[]));
        assert_eq!(february.weeks[0][0].date, Some(date(2027, 2, 1)));
        assert_eq!(february.weeks.len(), 4);
    }

    #[test]
    fn year_total_by_normalized_label() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .category(5, "Energie")
            .tx_desc(1, date(2025, 1, 13), -8000, Some(5), "PRLV SEPA EDF 13/01")
            .tx_desc(1, date(2025, 2, 13), -8500, Some(5), "PRLV SEPA EDF 13/02")
            .tx_desc(1, date(2025, 3, 13), -9000, Some(5), "PRLV SEPA EDF 13/03")
            .build();
        let february = recurring_month(&s, YearMonth::new(2025, 2), &all(&[5]));
        let day = february
            .weeks
            .iter()
            .flatten()
            .find(|day| day.date == Some(date(2025, 2, 13)))
            .unwrap();
        // January + February, not March.
        assert_eq!(day.items[0].ytd_total, Money::from_cents(-16500));
        assert_eq!(february.ytd_total, Money::from_cents(-16500));
        assert_eq!(february.month_total, Money::from_cents(-8500));
    }

    #[test]
    fn filters() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .account(1, 1, AccountType::Checking)
            .account_shared(2, &[(1, 5000), (2, 5000)], AccountType::Checking)
            .category(5, "Energie")
            .category(6, "Sport")
            .tx_desc(1, date(2025, 3, 3), -1000, Some(5), "A")
            .tx_desc(2, date(2025, 3, 4), -2000, Some(5), "B")
            .tx_desc(2, date(2025, 3, 5), -3000, Some(6), "C")
            .build();
        let month = YearMonth::new(2025, 3);
        let total = |filter: &RecurringFilter| recurring_month(&s, month, filter).month_total;
        assert_eq!(total(&all(&[5, 6])), Money::from_cents(-6000));
        assert_eq!(total(&all(&[5])), Money::from_cents(-3000));
        assert_eq!(total(&all(&[])), Money::ZERO);
        // Eva: half of the joint account only.
        let eva = RecurringFilter {
            owner: Some(Holder::Owner(2)),
            ..all(&[5, 6])
        };
        assert_eq!(total(&eva), Money::from_cents(-2500));
        let account = RecurringFilter {
            account: Some(1),
            ..all(&[5, 6])
        };
        assert_eq!(total(&account), Money::from_cents(-1000));
    }

    #[test]
    fn recap_sorted_with_previous_month() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .category(5, "Energie")
            .category(6, "Logement")
            .tx_desc(1, date(2024, 12, 5), -7000, Some(5), "EDF")
            .tx_desc(1, date(2025, 1, 5), -8000, Some(5), "EDF")
            .tx_desc(1, date(2025, 1, 2), -110_000, Some(6), "LOYER")
            .tx_desc(1, date(2025, 1, 20), -500, Some(6), "CHARGES")
            .build();
        let january = recurring_month(&s, YearMonth::new(2025, 1), &all(&[5, 6]));
        let ids: Vec<CategoryId> = january.recap.iter().map(|row| row.category_id).collect();
        assert_eq!(ids, [6, 5]);
        assert_eq!(january.recap[0].month_total, Money::from_cents(-110_500));
        // January -> December of the previous year.
        assert_eq!(
            january.recap[1].previous_month_total,
            Money::from_cents(-7000)
        );
        assert_eq!(january.previous_month_total, Money::from_cents(-7000));
        // The year total starts on January 1st.
        assert_eq!(january.recap[1].ytd_total, Money::from_cents(-8000));
        assert_eq!(january.month_total, Money::from_cents(-118_500));
        // February: no transaction, but the categories of January (previous month and year)
        // are listed, so that the totals add up.
        let february = recurring_month(&s, YearMonth::new(2025, 2), &all(&[5, 6]));
        assert_eq!(february.recap.len(), 2);
        assert_eq!(february.month_total, Money::ZERO);
        assert_eq!(february.previous_month_total, Money::from_cents(-118_500));
        assert_eq!(
            february.ytd_total,
            february
                .recap
                .iter()
                .map(|row| row.ytd_total)
                .sum::<Money>()
        );
    }

    #[test]
    fn default_categories_are_fixed_charges() {
        let s = SnapshotBuilder::new()
            .category(5, "Energie")
            .category_flags(5, true, false, false)
            .category(6, "Sport")
            .build();
        assert_eq!(default_recurring_categories(&s), BTreeSet::from([5]));
    }
}
