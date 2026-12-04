//! Vacances (RUST/23-vacances.md): what a stay cost. Transactions of every account dated within
//! the stay are taken automatically, except fixed charges, incomes and transfers; links adjust
//! that (EXCLUDE an automatic one, INCLUDE one from outside the period).

use std::collections::{HashMap, HashSet};

use crate::ids::{CategoryId, HolidayId, TxId};
use crate::model::{Holiday, HolidayLink, LinkMode, Tx};
use crate::snapshot::Snapshot;
use crate::text::search_key;
use crate::{Date, Money};

/// Search results offered to add to a stay.
pub const SEARCH_LIMIT: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxSource {
    /// Dated within the stay.
    Auto,
    /// Added by hand (INCLUDE link).
    Manual,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HolidayDetail {
    /// Most recent first.
    pub effective: Vec<(TxId, TxSource)>,
    /// Automatic transactions removed by hand (EXCLUDE link), most recent first.
    pub excluded: Vec<TxId>,
    /// |Σ| if Σ < 0, otherwise Σ (rule of the Kotlin app).
    pub spent: Money,
    /// budget − spent, when there is a budget > 0.
    pub budget_diff: Option<Money>,
    /// spent × 100 / budget, when there is a budget > 0.
    pub budget_pct: Option<u32>,
    /// Largest |amount| first; `None` = uncategorized.
    pub by_category: Vec<(Option<CategoryId>, Money)>,
    /// Days, both ends included.
    pub duration_days: u32,
}

/// Not taken automatically: fixed charges, incomes, transfers. Uncategorized is taken.
pub fn is_excluded_category(s: &Snapshot, category: Option<CategoryId>) -> bool {
    category
        .and_then(|id| s.category(id))
        .is_some_and(|c| c.fixed_charge || c.income || c.transfer)
}

fn links_of(s: &Snapshot, holiday_id: HolidayId) -> impl Iterator<Item = &HolidayLink> {
    s.holiday_links
        .iter()
        .filter(move |link| link.holiday_id == holiday_id)
}

fn duration_days(holiday: &Holiday) -> u32 {
    let days = (holiday.date_to - holiday.date_from).get_days();
    (days + 1).max(1) as u32
}

/// Automatic transactions of the stay (before links).
fn automatic<'a>(s: &'a Snapshot, holiday: &Holiday) -> Vec<&'a Tx> {
    let end = holiday.date_to.tomorrow().unwrap_or(holiday.date_to);
    s.txs
        .range(holiday.date_from, end)
        .iter()
        .filter(|tx| !is_excluded_category(s, tx.category_id))
        .collect()
}

/// (effective transactions, excluded automatic ones), most recent first.
fn effective_and_excluded<'a>(
    s: &'a Snapshot,
    holiday: &Holiday,
    links: &[&HolidayLink],
) -> (Vec<(&'a Tx, TxSource)>, Vec<&'a Tx>) {
    let excluded_ids: HashSet<TxId> = links
        .iter()
        .filter(|link| link.mode == LinkMode::Exclude)
        .map(|link| link.tx_id)
        .collect();
    let mut effective = Vec::new();
    let mut excluded = Vec::new();
    let mut seen = HashSet::new();
    for tx in automatic(s, holiday) {
        seen.insert(tx.id);
        if excluded_ids.contains(&tx.id) {
            excluded.push(tx);
        } else {
            effective.push((tx, TxSource::Auto));
        }
    }
    for link in links.iter().filter(|link| link.mode == LinkMode::Include) {
        if seen.contains(&link.tx_id) {
            continue; // already automatic: not counted twice
        }
        if let Some(tx) = s.txs.get(link.tx_id) {
            seen.insert(tx.id);
            effective.push((tx, TxSource::Manual));
        }
    }
    let newest_first = |a: &&Tx, b: &&Tx| b.booking_date.cmp(&a.booking_date).then(b.id.cmp(&a.id));
    effective.sort_by(|(a, _), (b, _)| newest_first(a, b));
    excluded.sort_by(newest_first);
    (effective, excluded)
}

/// Σ amounts in the reference currency (a transaction without rate counts for zero).
fn total_of<T>(s: &Snapshot, txs: &[(&Tx, T)]) -> Money {
    txs.iter().filter_map(|(tx, _)| s.tx_amount(tx)).sum()
}

/// Spent amount, budget gap and percentage.
fn money_summary(holiday: &Holiday, total: Money) -> (Money, Option<Money>, Option<u32>) {
    let spent = if total.is_negative() { -total } else { total };
    let budget = holiday.budget.filter(|budget| budget.is_positive());
    let diff = budget.map(|budget| budget - spent);
    let pct = budget.map(|budget| {
        (spent.cents().max(0) as i128 * 100 / budget.cents() as i128).min(u32::MAX as i128) as u32
    });
    (spent, diff, pct)
}

pub fn holiday_detail(s: &Snapshot, holiday: &Holiday) -> HolidayDetail {
    let links: Vec<&HolidayLink> = links_of(s, holiday.id).collect();
    let (effective, excluded) = effective_and_excluded(s, holiday, &links);
    let total = total_of(s, &effective);
    let (spent, budget_diff, budget_pct) = money_summary(holiday, total);
    let mut by_category: HashMap<Option<CategoryId>, Money> = HashMap::new();
    for (tx, _) in &effective {
        *by_category.entry(tx.category_id).or_default() += s.tx_amount(tx).unwrap_or_default();
    }
    let mut by_category: Vec<(Option<CategoryId>, Money)> = by_category.into_iter().collect();
    by_category.sort_by_key(|(category, amount)| (std::cmp::Reverse(amount.abs()), *category));
    HolidayDetail {
        effective: effective
            .iter()
            .map(|(tx, source)| (tx.id, *source))
            .collect(),
        excluded: excluded.iter().map(|tx| tx.id).collect(),
        spent,
        budget_diff,
        budget_pct,
        by_category,
        duration_days: duration_days(holiday),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HolidaySort {
    TitleAsc,
    TitleDesc,
    DateAsc,
    #[default]
    DateDesc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HolidayRow {
    pub holiday_id: HolidayId,
    pub spent: Money,
    pub budget_diff: Option<Money>,
    pub budget_pct: Option<u32>,
    pub duration_days: u32,
    /// Ended before today.
    pub is_past: bool,
}

/// The list: stays starting in `year` (all if `None`) whose title contains `title_query`
/// (accents and case ignored).
pub fn holiday_rows(
    s: &Snapshot,
    year: Option<i16>,
    title_query: &str,
    sort: HolidaySort,
    today: Date,
) -> Vec<HolidayRow> {
    let needle = search_key(title_query);
    let mut links: HashMap<HolidayId, Vec<&HolidayLink>> = HashMap::new();
    for link in &s.holiday_links {
        links.entry(link.holiday_id).or_default().push(link);
    }
    let mut holidays: Vec<&Holiday> = s
        .holidays
        .iter()
        .filter(|h| year.is_none_or(|year| h.date_from.year() == year))
        .filter(|h| needle.is_empty() || search_key(&h.title).contains(&needle))
        .collect();
    match sort {
        HolidaySort::TitleAsc => holidays.sort_by_key(|h| (search_key(&h.title), h.id)),
        HolidaySort::TitleDesc => {
            holidays.sort_by_key(|h| std::cmp::Reverse((search_key(&h.title), h.id)))
        }
        HolidaySort::DateAsc => holidays.sort_by_key(|h| (h.date_from, h.id)),
        HolidaySort::DateDesc => holidays.sort_by_key(|h| std::cmp::Reverse((h.date_from, h.id))),
    }
    holidays
        .into_iter()
        .map(|holiday| {
            let own = links.get(&holiday.id).map(Vec::as_slice).unwrap_or(&[]);
            let (effective, _) = effective_and_excluded(s, holiday, own);
            let total = total_of(s, &effective);
            let (spent, budget_diff, budget_pct) = money_summary(holiday, total);
            HolidayRow {
                holiday_id: holiday.id,
                spent,
                budget_diff,
                budget_pct,
                duration_days: duration_days(holiday),
                is_past: holiday.date_to < today,
            }
        })
        .collect()
}

/// Years of the stays' start dates, most recent first.
pub fn holiday_years(s: &Snapshot) -> Vec<i16> {
    let mut years: Vec<i16> = s.holidays.iter().map(|h| h.date_from.year()).collect();
    years.sort_unstable_by(|a, b| b.cmp(a));
    years.dedup();
    years
}

/// Transactions to add: label contains `query` (≥ 2 characters, accents and case ignored),
/// most recent first, at most 50, not already counted in the stay.
pub fn search_txs_for_holiday(s: &Snapshot, holiday: &Holiday, query: &str) -> Vec<TxId> {
    let needle = search_key(query);
    if needle.chars().count() < 2 {
        return Vec::new();
    }
    let detail = holiday_detail(s, holiday);
    let taken: HashSet<TxId> = detail.effective.iter().map(|(id, _)| *id).collect();
    s.txs
        .all()
        .iter()
        .rev()
        .filter(|tx| !taken.contains(&tx.id) && tx.search_key.contains(&needle))
        .take(SEARCH_LIMIT)
        .map(|tx| tx.id)
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::AccountType;
    use crate::test_support::SnapshotBuilder;

    /// Stay 1: 2025-08-02 → 2025-08-16; two accounts; categories: 1 food, 2 fixed, 3 income,
    /// 4 transfer.
    fn base() -> SnapshotBuilder {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .account(2, 1, AccountType::Checking)
            .category(1, "Restaurants")
            .category(2, "Logement")
            .category_flags(2, true, false, false)
            .category(3, "Salaire")
            .category_flags(3, false, true, false)
            .category(4, "Virement")
            .category_flags(4, false, false, true)
            .holiday(1, date(2025, 8, 2), date(2025, 8, 16))
    }

    fn holiday(s: &Snapshot) -> &Holiday {
        &s.holidays[0]
    }

    #[test]
    fn spending_abroad_is_converted() {
        let s = base()
            .account_currency(2, "USD")
            .fx_rate("USD", date(2025, 8, 1), "0.9")
            .tx(2, date(2025, 8, 3), -10_000, Some(1)) // 100 $ = 90 €
            .last_tx_currency("USD")
            .tx(1, date(2025, 8, 4), -5_000, Some(1))
            .build();
        let detail = holiday_detail(&s, holiday(&s));
        assert_eq!(detail.spent, Money::from_cents(14_000));
        assert_eq!(detail.by_category, [(Some(1), Money::from_cents(-14_000))]);
        let rows = holiday_rows(&s, None, "", HolidaySort::DateAsc, date(2025, 9, 1));
        assert_eq!(rows[0].spent, Money::from_cents(14_000));
    }

    #[test]
    fn automatic_transactions() {
        let s = base()
            .tx_desc(1, date(2025, 8, 1), -100, Some(1), "BEFORE") // id 1
            .tx_desc(1, date(2025, 8, 2), -200, Some(1), "FIRST DAY") // 2
            .tx_desc(2, date(2025, 8, 16), -300, None, "LAST DAY UNCATEGORIZED") // 3
            .tx_desc(1, date(2025, 8, 5), -400, Some(2), "RENT") // 4
            .tx_desc(1, date(2025, 8, 6), 500, Some(3), "SALARY") // 5
            .tx_desc(1, date(2025, 8, 7), -600, Some(4), "TRANSFER") // 6
            .tx_desc(1, date(2025, 8, 17), -700, Some(1), "AFTER") // 7
            .build();
        let detail = holiday_detail(&s, holiday(&s));
        let ids: Vec<TxId> = detail.effective.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [3, 2]);
        assert_eq!(detail.spent, Money::from_cents(500));
        assert_eq!(detail.duration_days, 15);
    }

    #[test]
    fn links_exclude_and_include() {
        let s = base()
            .tx_desc(1, date(2025, 8, 3), -200, Some(1), "IN") // 1
            .tx_desc(1, date(2025, 8, 4), -300, Some(1), "EXCLUDED") // 2
            .tx_desc(1, date(2025, 7, 1), -1000, Some(1), "BOOKING") // 3
            .holiday_link(1, 2, LinkMode::Exclude)
            .holiday_link(1, 3, LinkMode::Include)
            .holiday_link(1, 1, LinkMode::Include)
            .build();
        let detail = holiday_detail(&s, holiday(&s));
        assert_eq!(
            detail.effective,
            [(1, TxSource::Auto), (3, TxSource::Manual)]
        );
        assert_eq!(detail.excluded, [2]);
        assert_eq!(detail.spent, Money::from_cents(1200));
    }

    #[test]
    fn spent_and_budget() {
        let s = base()
            .tx_desc(1, date(2025, 8, 3), -300, Some(1), "A")
            .tx_desc(1, date(2025, 8, 4), 50, Some(1), "REFUND")
            .build();
        let mut stay = holiday(&s).clone();
        assert_eq!(holiday_detail(&s, &stay).spent, Money::from_cents(250));
        assert_eq!(holiday_detail(&s, &stay).budget_pct, None);
        stay.budget = Some(Money::from_cents(200));
        let detail = holiday_detail(&s, &stay);
        assert_eq!(detail.budget_diff, Some(Money::from_cents(-50)));
        assert_eq!(detail.budget_pct, Some(125));
        stay.budget = Some(Money::ZERO);
        assert_eq!(holiday_detail(&s, &stay).budget_diff, None);
        // A positive sum stays as it is.
        let s = base()
            .tx_desc(1, date(2025, 8, 3), 80, Some(1), "GIFT")
            .build();
        assert_eq!(holiday_detail(&s, holiday(&s)).spent, Money::from_cents(80));
    }

    #[test]
    fn rows_filter_search_sort() {
        let s = SnapshotBuilder::new()
            .holiday_titled(1, "Toscane", date(2025, 8, 2), date(2025, 8, 16))
            .holiday_titled(2, "Été en Bretagne", date(2024, 7, 1), date(2024, 7, 10))
            .holiday_titled(3, "Ski", date(2026, 2, 1), date(2026, 2, 8))
            .build();
        let today = date(2025, 12, 1);
        let ids = |year, query: &str, sort| -> Vec<HolidayId> {
            holiday_rows(&s, year, query, sort, today)
                .iter()
                .map(|row| row.holiday_id)
                .collect()
        };
        assert_eq!(ids(None, "", HolidaySort::DateDesc), [3, 1, 2]);
        assert_eq!(ids(None, "", HolidaySort::DateAsc), [2, 1, 3]);
        assert_eq!(ids(None, "", HolidaySort::TitleAsc), [2, 3, 1]);
        assert_eq!(ids(None, "", HolidaySort::TitleDesc), [1, 3, 2]);
        assert_eq!(ids(Some(2025), "", HolidaySort::DateDesc), [1]);
        assert_eq!(ids(None, "ete", HolidaySort::DateDesc), [2]);
        let rows = holiday_rows(&s, None, "", HolidaySort::DateDesc, today);
        assert!(!rows[0].is_past && rows[1].is_past);
        assert_eq!(holiday_years(&s), [2026, 2025, 2024]);
    }

    #[test]
    fn search_to_add() {
        let mut builder = base();
        for day in 1..=28 {
            builder = builder.tx_desc(1, date(2025, 6, day), -10, Some(1), "HOTEL DU PORT");
            builder = builder.tx_desc(1, date(2025, 5, day), -10, Some(1), "HÔTEL DU PORT");
        }
        let s = builder
            .tx_desc(1, date(2025, 8, 3), -10, Some(1), "HOTEL DU PORT") // automatic: not offered
            .build();
        let stay = holiday(&s);
        assert!(search_txs_for_holiday(&s, stay, "h").is_empty());
        let found = search_txs_for_holiday(&s, stay, "hotel");
        assert_eq!(found.len(), SEARCH_LIMIT);
        let automatic = holiday_detail(&s, stay).effective[0].0;
        assert!(!found.contains(&automatic));
        // Newest first: June before May.
        assert_eq!(s.txs.get(found[0]).unwrap().booking_date, date(2025, 6, 28));
    }
}
