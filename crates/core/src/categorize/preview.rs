//! Labels grouped once per snapshot (`LabelIndex`), then: preview of a rule, rules to apply to
//! the uncategorized transactions, number of transactions of each rule, groups to categorize.

use std::collections::HashMap;

use super::engine::Categorizer;
use super::normalize::normalize;
use crate::ids::{CategoryId, RuleId, TxId};
use crate::model::{CategoryRule, MatchType};
use crate::snapshot::Snapshot;
use crate::{Date, Money};

/// Transactions sharing a normalized label.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelEntry {
    /// Normalized label.
    pub label: String,
    /// Uncategorized transactions, by date.
    pub uncategorized: Vec<TxId>,
    /// Categorized transactions, per category (sorted by category id).
    pub categories: Vec<(CategoryId, usize)>,
}

impl LabelEntry {
    pub fn categorized(&self) -> usize {
        self.categories.iter().map(|(_, count)| count).sum()
    }
}

/// Every normalized label of the snapshot. Built once per snapshot: normalizing is the slow
/// part (each distinct raw label is normalized once).
#[derive(Debug, Default)]
pub struct LabelIndex {
    /// Sorted by label.
    pub entries: Vec<LabelEntry>,
}

impl LabelIndex {
    pub fn new(s: &Snapshot) -> LabelIndex {
        // Raw label -> position in `entries`: one hash lookup per transaction, one
        // normalization per distinct raw label.
        let mut by_raw: HashMap<&str, usize> = HashMap::new();
        let mut by_label: HashMap<String, usize> = HashMap::new();
        let mut entries: Vec<LabelEntry> = Vec::new();
        for tx in s.txs.all() {
            let position = match by_raw.get(tx.description.as_str()) {
                Some(position) => *position,
                None => {
                    let label = normalize(&tx.description);
                    let position = *by_label.entry(label.clone()).or_insert_with(|| {
                        entries.push(LabelEntry {
                            label,
                            uncategorized: Vec::new(),
                            categories: Vec::new(),
                        });
                        entries.len() - 1
                    });
                    by_raw.insert(tx.description.as_str(), position);
                    position
                }
            };
            let entry = &mut entries[position];
            match tx.category_id {
                None => entry.uncategorized.push(tx.id),
                Some(category_id) => {
                    match entry
                        .categories
                        .iter_mut()
                        .find(|(id, _)| *id == category_id)
                    {
                        Some((_, count)) => *count += 1,
                        None => entry.categories.push((category_id, 1)),
                    }
                }
            }
        }
        for entry in &mut entries {
            entry.categories.sort_by_key(|(id, _)| *id);
        }
        entries.sort_by(|a, b| a.label.cmp(&b.label));
        LabelIndex { entries }
    }

    pub fn uncategorized_count(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| entry.uncategorized.len())
            .sum()
    }
}

/// Whether a normalized label matches a normalized pattern alone (no other rule involved).
pub fn matches(match_type: MatchType, pattern: &str, label: &str) -> bool {
    match match_type {
        MatchType::Exact => label == pattern,
        MatchType::Prefix => label.starts_with(pattern),
        MatchType::Suffix => label.ends_with(pattern),
        MatchType::Contains => label.contains(pattern),
    }
}

/// What a new rule would do.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RulePreview {
    pub normalized_pattern: String,
    /// Uncategorized transactions that would take this rule (rule priorities included).
    pub uncategorized_hits: Vec<TxId>,
    /// Categorized transactions matching it too (never changed).
    pub categorized_hits: usize,
}

/// Id given to the rule being previewed.
const CANDIDATE: RuleId = -1;

/// Existing rules plus the candidate (added last), tested on every label.
pub fn preview_rule(
    index: &LabelIndex,
    rules: &[CategoryRule],
    pattern: &str,
    match_type: MatchType,
) -> RulePreview {
    let normalized_pattern = normalize(pattern);
    let mut preview = RulePreview {
        normalized_pattern: normalized_pattern.clone(),
        ..RulePreview::default()
    };
    if normalized_pattern.is_empty() {
        return preview;
    }
    let mut categorizer = Categorizer::new(rules);
    categorizer.add(CANDIDATE, 0, &normalized_pattern, match_type);
    for entry in &index.entries {
        if !matches(match_type, &normalized_pattern, &entry.label) {
            continue;
        }
        preview.categorized_hits += entry.categorized();
        let wins = categorizer
            .categorize_normalized(&entry.label)
            .is_some_and(|found| found.rule_id == CANDIDATE);
        if wins {
            preview
                .uncategorized_hits
                .extend(entry.uncategorized.iter().copied());
        }
    }
    preview
}

/// For each uncategorized transaction, the category given by the current rules (if any).
pub fn apply_rules_to_uncategorized(
    index: &LabelIndex,
    categorizer: &Categorizer,
) -> Vec<(TxId, CategoryId)> {
    let mut result = Vec::new();
    for entry in index
        .entries
        .iter()
        .filter(|entry| !entry.uncategorized.is_empty())
    {
        if let Some(found) = categorizer.categorize_normalized(&entry.label) {
            result.extend(
                entry
                    .uncategorized
                    .iter()
                    .map(|id| (*id, found.category_id)),
            );
        }
    }
    result
}

/// Per rule, the number of transactions (any category) whose label matches the rule alone.
pub fn rule_hit_counts(index: &LabelIndex, rules: &[CategoryRule]) -> HashMap<RuleId, usize> {
    rules
        .iter()
        .map(|rule| {
            let pattern = normalize(&rule.pattern);
            let count = if pattern.is_empty() {
                0
            } else {
                index
                    .entries
                    .iter()
                    .filter(|entry| matches(rule.match_type, &pattern, &entry.label))
                    .map(|entry| entry.uncategorized.len() + entry.categorized())
                    .sum()
            };
            (rule.id, count)
        })
        .collect()
}

/// Uncategorized transactions sharing a normalized label.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelGroup {
    pub label: String,
    pub tx_ids: Vec<TxId>,
    pub total: Money,
    pub last_date: Date,
    /// One raw label of the group (the most recent).
    pub example: String,
}

/// Groups of uncategorized transactions: most transactions first, then by label.
pub fn uncategorized_groups(s: &Snapshot, index: &LabelIndex) -> Vec<LabelGroup> {
    let mut groups: Vec<LabelGroup> = index
        .entries
        .iter()
        .filter(|entry| !entry.uncategorized.is_empty())
        .filter_map(|entry| {
            let txs: Vec<_> = entry
                .uncategorized
                .iter()
                .filter_map(|id| s.txs.get(*id))
                .collect();
            let last = txs.iter().max_by_key(|tx| (tx.booking_date, tx.id))?;
            Some(LabelGroup {
                label: entry.label.clone(),
                tx_ids: txs.iter().map(|tx| tx.id).collect(),
                // In the reference currency (left out without exchange rate).
                total: txs
                    .iter()
                    .filter_map(|tx| s.tx_amount(tx))
                    .fold(Money::ZERO, |sum, amount| sum + amount),
                last_date: last.booking_date,
                example: last.description.clone(),
            })
        })
        .collect();
    groups.sort_by(|a, b| {
        b.tx_ids
            .len()
            .cmp(&a.tx_ids.len())
            .then_with(|| a.label.cmp(&b.label))
    });
    groups
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::Timestamp;
    use crate::model::AccountType;
    use crate::test_support::SnapshotBuilder;

    fn rule(
        id: RuleId,
        category_id: CategoryId,
        pattern: &str,
        match_type: MatchType,
    ) -> CategoryRule {
        CategoryRule {
            id,
            category_id,
            pattern: pattern.to_string(),
            match_type,
            created_at: Timestamp::UNIX_EPOCH,
        }
    }

    fn snapshot() -> Snapshot {
        SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .category(10, "Courses")
            .category(20, "Énergie")
            .tx_desc(
                1,
                date(2026, 11, 2),
                -1250,
                None,
                "CB CARREFOUR MARKET 02/11",
            )
            .tx_desc(
                1,
                date(2026, 11, 9),
                -3010,
                None,
                "CB CARREFOUR MARKET 09/11",
            )
            .tx_desc(1, date(2026, 11, 3), -8000, None, "PRLV SEPA EDF 4381133")
            .tx_desc(
                1,
                date(2026, 10, 3),
                -7500,
                Some(20),
                "PRLV SEPA EDF 4381100",
            )
            .tx_desc(1, date(2026, 11, 5), -500, Some(10), "CB CARREFOUR CITY")
            .build()
    }

    #[test]
    fn groups_of_uncategorized_labels() {
        let s = snapshot();
        let index = LabelIndex::new(&s);
        assert_eq!(index.uncategorized_count(), 3);
        let groups = uncategorized_groups(&s, &index);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].label, "CB CARREFOUR MARKET");
        assert_eq!(groups[0].tx_ids.len(), 2);
        assert_eq!(groups[0].total, Money::from_cents(-4260));
        assert_eq!(groups[0].last_date, date(2026, 11, 9));
        assert_eq!(groups[0].example, "CB CARREFOUR MARKET 09/11");
        let edf = index
            .entries
            .iter()
            .find(|entry| entry.label == "PRLV SEPA EDF")
            .unwrap();
        assert_eq!((edf.uncategorized.len(), edf.categorized()), (1, 1));
    }

    #[test]
    fn preview_counts_only_what_the_new_rule_would_win() {
        let s = snapshot();
        let index = LabelIndex::new(&s);
        // An existing longer prefix takes "CB CARREFOUR MARKET".
        let rules = [rule(1, 10, "CB CARREFOUR MARKET", MatchType::Prefix)];
        let preview = preview_rule(&index, &rules, "cb carrefour", MatchType::Prefix);
        assert_eq!(preview.normalized_pattern, "CB CARREFOUR");
        assert!(preview.uncategorized_hits.is_empty());
        assert_eq!(preview.categorized_hits, 1); // CB CARREFOUR CITY

        let preview = preview_rule(&index, &[], "EDF", MatchType::Contains);
        assert_eq!(preview.uncategorized_hits.len(), 1);
        assert_eq!(preview.categorized_hits, 1);
        assert_eq!(
            preview_rule(&index, &[], " 12.50 ", MatchType::Contains),
            RulePreview::default()
        );
    }

    #[test]
    fn rules_applied_to_uncategorized_and_hit_counts() {
        let s = snapshot();
        let index = LabelIndex::new(&s);
        let rules = [
            rule(1, 20, "EDF", MatchType::Suffix),
            rule(2, 10, "CB CARREFOUR", MatchType::Prefix),
        ];
        let mut applied = apply_rules_to_uncategorized(&index, &Categorizer::new(&rules));
        applied.sort();
        assert_eq!(applied.len(), 3);
        assert!(applied.iter().any(|(_, category)| *category == 20));
        let counts = rule_hit_counts(&index, &rules);
        assert_eq!(counts[&1], 2);
        assert_eq!(counts[&2], 3);
    }
}
