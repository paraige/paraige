//! Searching, filtering and sorting transactions (RUST/10-mouvements.md).

use std::cmp::Ordering;
use std::collections::HashMap;

use crate::dates::add_days;
use crate::ids::{AccountId, CategoryId, TxId};
use crate::model::Tx;
use crate::ownership::Holder;
use crate::ownership::Share;
use crate::snapshot::Snapshot;
use crate::text::search_key;
use crate::{Date, Money};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CategoryFilter {
    #[default]
    Any,
    Uncategorized,
    Is(CategoryId),
}

/// All the filters of the transactions list. The default filter keeps everything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TxFilter {
    /// Transactions of the accounts this owner holds a share of.
    pub owner: Option<Holder>,
    pub account: Option<AccountId>,
    /// Included.
    pub from: Option<Date>,
    /// Included.
    pub to: Option<Date>,
    /// Searched in the label, case and accents ignored; empty = no filter.
    pub text: String,
    /// Signed amount, included (a spending is negative).
    pub min: Option<Money>,
    /// Signed amount, included.
    pub max: Option<Money>,
    pub category: CategoryFilter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxSortKey {
    Date,
    Description,
    Account,
    Category,
    Amount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TxSort {
    pub key: TxSortKey,
    pub descending: bool,
}

impl Default for TxSort {
    /// Most recent first.
    fn default() -> Self {
        TxSort {
            key: TxSortKey::Date,
            descending: true,
        }
    }
}

/// Ids of the matching transactions, sorted.
pub fn query(s: &Snapshot, filter: &TxFilter, sort: TxSort) -> Vec<TxId> {
    let positions = match (filter.from, filter.to) {
        (None, None) => 0..s.txs.len(),
        (from, to) => {
            let from = from.unwrap_or(Date::MIN);
            let to_exclusive = to.map_or(Date::MAX, |to| add_days(to, 1));
            s.txs.range_positions(from, to_exclusive)
        }
    };

    // Accounts of the owner, computed once (a handful of accounts).
    let owner_accounts: Option<Vec<AccountId>> = filter.owner.map(|owner| {
        s.accounts
            .iter()
            .filter(|account| s.account_share(account.id, Some(owner)).is_some())
            .map(|account| account.id)
            .collect()
    });
    // Text first: one scan of the contiguous search text (fast even on 1M rows).
    let needle = search_key(&filter.text);
    let all = s.txs.all();
    let candidates: Vec<&Tx> = if needle.is_empty() {
        all[positions].iter().collect()
    } else {
        s.txs
            .matching_rows(&needle, positions)
            .into_iter()
            .map(|position| &all[position])
            .collect()
    };

    let mut matching: Vec<&Tx> = candidates
        .into_iter()
        .filter(|tx| {
            filter
                .account
                .is_none_or(|account| tx.account_id == account)
        })
        .filter(|tx| {
            owner_accounts
                .as_ref()
                .is_none_or(|accounts| accounts.contains(&tx.account_id))
        })
        .filter(|tx| filter.min.is_none_or(|min| tx.amount >= min))
        .filter(|tx| filter.max.is_none_or(|max| tx.amount <= max))
        .filter(|tx| match filter.category {
            CategoryFilter::Any => true,
            CategoryFilter::Uncategorized => tx.category_id.is_none(),
            CategoryFilter::Is(category_id) => tx.category_id == Some(category_id),
        })
        .collect();
    sort_txs(s, &mut matching, sort);
    matching.into_iter().map(|tx| tx.id).collect()
}

/// Sorts transaction ids; ties keep (date, id), most recent first, so the order is stable.
pub fn sort_ids(s: &Snapshot, ids: &mut Vec<TxId>, sort: TxSort) {
    let mut txs: Vec<&Tx> = ids.iter().filter_map(|id| s.txs.get(*id)).collect();
    sort_txs(s, &mut txs, sort);
    *ids = txs.into_iter().map(|tx| tx.id).collect();
}

/// Sorts transactions (references: no lookup by id during the sort).
fn sort_txs(s: &Snapshot, txs: &mut [&Tx], sort: TxSort) {
    // Sort keys of text columns, computed once per account and category.
    let account_labels: HashMap<AccountId, String> = s
        .accounts
        .iter()
        .map(|account| (account.id, search_key(&s.account_label(account.id))))
        .collect();
    let category_names: HashMap<CategoryId, String> = s
        .categories
        .iter()
        .map(|category| (category.id, search_key(&category.name)))
        .collect();
    let empty = String::new();

    let compare = |a: &Tx, b: &Tx| -> Ordering {
        let primary = match sort.key {
            TxSortKey::Date => Ordering::Equal,
            TxSortKey::Description => a.search_key.cmp(&b.search_key),
            TxSortKey::Account => account_labels
                .get(&a.account_id)
                .unwrap_or(&empty)
                .cmp(account_labels.get(&b.account_id).unwrap_or(&empty)),
            // "Non catégorisé" (None) first.
            TxSortKey::Category => a
                .category_id
                .map(|id| category_names.get(&id).unwrap_or(&empty))
                .cmp(
                    &b.category_id
                        .map(|id| category_names.get(&id).unwrap_or(&empty)),
                ),
            TxSortKey::Amount => a.amount.cmp(&b.amount),
        };
        let primary = if sort.descending {
            primary.reverse()
        } else {
            primary
        };
        // Tie-break: most recent first (or oldest first when sorting by date ascending).
        let by_date = (a.booking_date, a.id).cmp(&(b.booking_date, b.id));
        let by_date = if sort.key == TxSortKey::Date && !sort.descending {
            by_date
        } else {
            by_date.reverse()
        };
        primary.then(by_date)
    };
    txs.sort_by(|a, b| compare(a, b));
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TxSummary {
    pub count: usize,
    /// Credits (≥ 0).
    pub total_in: Money,
    /// Debits (≤ 0).
    pub total_out: Money,
    pub net: Money,
}

/// Count and totals of the transactions; with an owner, each amount × that owner's share of
/// the account (RUST/00-architecture.md §4.1).
pub fn summarize(s: &Snapshot, ids: &[TxId], owner: Option<Holder>) -> TxSummary {
    let mut summary = TxSummary {
        count: ids.len(),
        ..TxSummary::default()
    };
    for tx in ids.iter().filter_map(|id| s.txs.get(*id)) {
        let share = s.account_share(tx.account_id, owner).unwrap_or(Share::FULL);
        // In the reference currency; without rate, left out of the totals (still counted).
        let Some(amount) = s.tx_amount(tx) else {
            continue;
        };
        let amount = share.apply(amount);
        if amount.is_negative() {
            summary.total_out += amount;
        } else {
            summary.total_in += amount;
        }
    }
    summary.net = summary.total_in + summary.total_out;
    summary
}

/// The label without digits nor punctuation, to find similar transactions
/// ("CB CARREFOUR 13/03 PARIS 12" → "cb carrefour paris").
pub fn similar_text(description: &str) -> String {
    let letters: String = description
        .chars()
        .map(|c| if c.is_alphabetic() { c } else { ' ' })
        .collect();
    search_key(&letters)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::model::AccountType;
    use crate::test_support::SnapshotBuilder;

    fn sample() -> Snapshot {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .owner(2, "Eva")
            .bank(1, "Boursobank")
            .account(1, 1, AccountType::Checking)
            .account_shared(2, &[(1, 5000), (2, 5000)], AccountType::Checking)
            .account_bank(2, 1)
            .category(1, "Courses")
            .category(2, "Énergie")
            .tx_desc(1, date(2025, 3, 1), -4_550, Some(1), "CAFÉ DE LA GARE")
            .tx_desc(1, date(2025, 3, 5), 250_000, None, "VIR SALAIRE")
            .tx_desc(2, date(2025, 3, 10), -12_000, Some(2), "PRLV EDF")
            .tx_desc(2, date(2025, 4, 2), -800, Some(1), "Café du coin")
            .build()
    }

    fn descriptions(s: &Snapshot, ids: &[TxId]) -> Vec<String> {
        ids.iter()
            .map(|id| s.txs.get(*id).unwrap().description.clone())
            .collect()
    }

    #[test]
    fn text_search_ignores_case_and_accents() {
        let s = sample();
        let filter = TxFilter {
            text: "cafe".into(),
            ..TxFilter::default()
        };
        let ids = query(&s, &filter, TxSort::default());
        assert_eq!(descriptions(&s, &ids), ["Café du coin", "CAFÉ DE LA GARE"]);
    }

    #[test]
    fn each_filter_alone_and_combined() {
        let s = sample();
        let count = |filter: TxFilter| query(&s, &filter, TxSort::default()).len();
        assert_eq!(count(TxFilter::default()), 4);
        assert_eq!(
            count(TxFilter {
                account: Some(2),
                ..TxFilter::default()
            }),
            2
        );
        assert_eq!(
            count(TxFilter {
                owner: Some(Holder::Owner(2)),
                ..TxFilter::default()
            }),
            2,
            "Eva: joint account only"
        );
        assert_eq!(
            count(TxFilter {
                from: Some(date(2025, 3, 5)),
                to: Some(date(2025, 3, 10)),
                ..TxFilter::default()
            }),
            2,
            "bounds included"
        );
        assert_eq!(
            count(TxFilter {
                min: Some(Money::from_cents(-5_000)),
                max: Some(Money::from_cents(0)),
                ..TxFilter::default()
            }),
            2
        );
        assert_eq!(
            count(TxFilter {
                category: CategoryFilter::Uncategorized,
                ..TxFilter::default()
            }),
            1
        );
        assert_eq!(
            count(TxFilter {
                category: CategoryFilter::Is(1),
                ..TxFilter::default()
            }),
            2
        );
        assert_eq!(
            count(TxFilter {
                owner: Some(Holder::Owner(2)),
                category: CategoryFilter::Is(1),
                from: Some(date(2025, 4, 1)),
                ..TxFilter::default()
            }),
            1
        );
    }

    #[test]
    fn sorts_by_every_key_in_both_directions() {
        let s = sample();
        let sorted = |key, descending| {
            let ids = query(&s, &TxFilter::default(), TxSort { key, descending });
            descriptions(&s, &ids)
        };
        assert_eq!(sorted(TxSortKey::Date, true)[0], "Café du coin");
        assert_eq!(sorted(TxSortKey::Date, false)[0], "CAFÉ DE LA GARE");
        assert_eq!(sorted(TxSortKey::Amount, false)[0], "PRLV EDF");
        assert_eq!(sorted(TxSortKey::Amount, true)[0], "VIR SALAIRE");
        assert_eq!(
            sorted(TxSortKey::Description, false),
            ["CAFÉ DE LA GARE", "Café du coin", "PRLV EDF", "VIR SALAIRE"]
        );
        assert_eq!(
            sorted(TxSortKey::Category, false)[0],
            "VIR SALAIRE",
            "uncategorized first"
        );
        // Same category (Courses): ties broken by date, most recent first.
        assert_eq!(
            sorted(TxSortKey::Category, false)[1..3],
            ["Café du coin", "CAFÉ DE LA GARE"]
        );
        assert_eq!(
            sorted(TxSortKey::Account, false)[0],
            "VIR SALAIRE",
            "\"Account 1\" before \"Account 2 - Boursobank\""
        );
    }

    #[test]
    fn summary_applies_the_owner_share() {
        let s = sample();
        let all = query(&s, &TxFilter::default(), TxSort::default());
        let summary = summarize(&s, &all, None);
        assert_eq!(summary.count, 4);
        assert_eq!(summary.total_in, Money::from_cents(250_000));
        assert_eq!(summary.total_out, Money::from_cents(-17_350));
        assert_eq!(summary.net, Money::from_cents(232_650));
        let eva = query(
            &s,
            &TxFilter {
                owner: Some(Holder::Owner(2)),
                ..TxFilter::default()
            },
            TxSort::default(),
        );
        assert_eq!(
            summarize(&s, &eva, Some(Holder::Owner(2))).total_out,
            Money::from_cents(-6_400)
        );
    }

    #[test]
    fn similar_text_drops_digits() {
        assert_eq!(
            similar_text("CB CARREFOUR 13/03 PARIS 12"),
            "cb carrefour paris"
        );
    }

    #[test]
    #[ignore = "performance check: cargo test -p paraige-core --release -- --ignored"]
    fn one_million_transactions_filter_and_sort_fast() {
        use crate::snapshot::SnapshotParts;
        let mut parts = SnapshotParts::default();
        let start = date(2005, 1, 1);
        parts.txs = (0..1_000_000i64)
            .map(|id| {
                let description = format!("CB MERCHANT {} PARIS", id % 3_000);
                Tx {
                    id,
                    account_id: 1,
                    booking_date: add_days(start, id % 7_300),
                    value_date: None,
                    amount: Money::from_cents(-(id % 30_000)),
                    currency: "EUR".into(),
                    category_id: None,
                    search_key: search_key(&description),
                    description,
                    raw_description: None,
                    external_id: None,
                    fingerprint: String::new(),
                    import_batch_id: None,
                    created_at: crate::Timestamp::UNIX_EPOCH,
                }
            })
            .collect();
        let s = Snapshot::new(parts);
        let filter = TxFilter {
            text: "merchant 12".into(),
            ..TxFilter::default()
        };
        let started = std::time::Instant::now();
        let ids = query(
            &s,
            &filter,
            TxSort {
                key: TxSortKey::Amount,
                descending: false,
            },
        );
        let elapsed = started.elapsed();
        assert!(!ids.is_empty());
        assert!(elapsed.as_millis() < 20, "took {elapsed:?}");
    }
}
