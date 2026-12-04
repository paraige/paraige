//! Proposals learned from the history (decision of 2026-12-02, RUST/18): a rule if one
//! applies, else the most frequent category of the same label, else of the labels starting
//! with the same significant words. Measured on the real data: right 97 to 99 % of the time.
//! Never written without the user's agreement.

use std::collections::{HashMap, HashSet};

use super::STOPWORDS;
use super::engine::Categorizer;
use super::normalize::normalize;
use super::preview::LabelIndex;
use crate::ids::{CategoryId, RuleId};

/// Why a category is proposed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    Rule {
        rule_id: RuleId,
    },
    /// `count` of the `total` transactions with the same label have this category.
    SameLabel {
        count: usize,
        total: usize,
    },
    /// `count` of the `total` transactions whose label starts with `words` have it.
    Similar {
        words: String,
        count: usize,
        total: usize,
    },
    /// The statement names this category (QIF `L`).
    FromFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub category_id: CategoryId,
    pub reason: Reason,
    /// A rule, or a label always categorized the same way (at least twice): can be validated
    /// in bulk.
    pub sure: bool,
}

/// Same label: the category must have at least this share.
const SAME_LABEL_SHARE: f64 = 0.6;
/// Similar labels: at least this share, and at least `SIMILAR_MIN` transactions.
const SIMILAR_SHARE: f64 = 0.75;
const SIMILAR_MIN: usize = 2;
/// Words compared, from the most specific to the least.
const MAX_WORDS: usize = 3;
/// A word found in the labels of at least this many categories, none of which has half of
/// them, identifies nothing: a payment word in any language ("PAYMENT", "LASTSCHRIFT"), a
/// town, a card name.
const NOISE_CATEGORIES: usize = 4;
const NOISE_TOP_SHARE: f64 = 0.5;

/// Categories of the categorized transactions, by label and by first significant words.
#[derive(Debug, Default)]
pub struct History {
    labels: HashMap<String, Vec<(CategoryId, usize)>>,
    /// `words[n - 1]`: by the first `n` significant words.
    words: [HashMap<String, Vec<(CategoryId, usize)>>; MAX_WORDS],
    /// Words learned as noise (besides `STOPWORDS`).
    noise: HashSet<String>,
}

impl History {
    pub fn new(index: &LabelIndex) -> History {
        let categorized: Vec<_> = index
            .entries
            .iter()
            .filter(|entry| !entry.categories.is_empty())
            .collect();
        let mut history = History {
            noise: learn_noise(&categorized),
            ..History::default()
        };
        for entry in categorized {
            history
                .labels
                .insert(entry.label.clone(), entry.categories.clone());
            let words = history.significant_words(&entry.label);
            for n in 1..=MAX_WORDS {
                if words.is_empty() {
                    break;
                }
                let key = words[..n.min(words.len())].join(" ");
                let counts = history.words[n - 1].entry(key).or_default();
                for (category_id, count) in &entry.categories {
                    match counts.iter_mut().find(|(id, _)| id == category_id) {
                        Some((_, total)) => *total += count,
                        None => counts.push((*category_id, *count)),
                    }
                }
            }
        }
        history
    }

    /// Words that identify nothing: `STOPWORDS`, then those learned from the history. Sorted.
    /// For `SuggestConfig::noise_words`.
    pub fn noise_words(&self) -> Vec<String> {
        let mut words: Vec<String> = STOPWORDS
            .iter()
            .map(|word| word.to_string())
            .chain(self.noise.iter().cloned())
            .collect();
        words.sort_unstable();
        words.dedup();
        words
    }

    /// Words of a normalized label that identify it: 2 characters or more, not a number, not
    /// a noise word. "PRLV SEPA EDF CLIENT" -> ["EDF", "CLIENT"].
    pub fn significant_words<'a>(&self, label: &'a str) -> Vec<&'a str> {
        words(label)
            .filter(|word| !STOPWORDS.contains(word) && !self.noise.contains(*word))
            .collect()
    }

    /// The category proposed for a raw label, if any.
    pub fn propose(&self, categorizer: &Categorizer, description: &str) -> Option<Proposal> {
        self.propose_normalized(categorizer, &normalize(description))
    }

    /// Same as `propose`, for a label already normalized.
    pub fn propose_normalized(&self, categorizer: &Categorizer, label: &str) -> Option<Proposal> {
        if let Some(found) = categorizer.categorize_normalized(label) {
            return Some(Proposal {
                category_id: found.category_id,
                reason: Reason::Rule {
                    rule_id: found.rule_id,
                },
                sure: true,
            });
        }
        if let Some(counts) = self.labels.get(label)
            && let Some((category_id, count, total)) = majority(counts)
            && share(count, total) >= SAME_LABEL_SHARE
        {
            return Some(Proposal {
                category_id,
                reason: Reason::SameLabel { count, total },
                sure: count == total && total >= 2,
            });
        }
        let words = self.significant_words(label);
        for n in (1..=MAX_WORDS).rev() {
            if words.is_empty() {
                break;
            }
            let key = words[..n.min(words.len())].join(" ");
            if let Some(counts) = self.words[n - 1].get(&key)
                && let Some((category_id, count, total)) = majority(counts)
                && total >= SIMILAR_MIN
                && share(count, total) >= SIMILAR_SHARE
            {
                return Some(Proposal {
                    category_id,
                    reason: Reason::Similar {
                        words: key,
                        count,
                        total,
                    },
                    sure: false,
                });
            }
        }
        None
    }
}

/// (category, its count, total): the most frequent; on a tie, the smallest id.
fn majority(counts: &[(CategoryId, usize)]) -> Option<(CategoryId, usize, usize)> {
    let total = counts.iter().map(|(_, count)| count).sum();
    counts
        .iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(category_id, count)| (*category_id, *count, total))
}

fn share(count: usize, total: usize) -> f64 {
    count as f64 / total.max(1) as f64
}

/// Words of a normalized label: 2 characters or more, not a number.
fn words(label: &str) -> impl Iterator<Item = &str> {
    label
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.len() >= 2)
        .filter(|word| !word.chars().all(|c| c.is_ascii_digit()))
}

/// Words spread over many categories, without a clear majority (see `NOISE_CATEGORIES`).
/// Each label counts once per category it has, so that a label seen every month does not
/// outweigh the others.
fn learn_noise(categorized: &[&super::preview::LabelEntry]) -> HashSet<String> {
    let mut by_word: HashMap<&str, HashMap<CategoryId, usize>> = HashMap::new();
    for entry in categorized {
        let mut seen = HashSet::new();
        for word in words(&entry.label).filter(|word| seen.insert(*word)) {
            let categories = by_word.entry(word).or_default();
            for (category_id, _) in &entry.categories {
                *categories.entry(*category_id).or_default() += 1;
            }
        }
    }
    by_word
        .into_iter()
        .filter(|(_, categories)| {
            let total: usize = categories.values().sum();
            let top = categories.values().max().copied().unwrap_or(0);
            categories.len() >= NOISE_CATEGORIES && share(top, total) < NOISE_TOP_SHARE
        })
        .map(|(word, _)| word.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::Timestamp;
    use crate::model::{AccountType, CategoryRule, MatchType};
    use crate::test_support::SnapshotBuilder;

    #[test]
    fn significant_words_skip_payment_words_and_numbers() {
        let history = History::default();
        assert_eq!(
            history.significant_words("PRLV SEPA EDF CLIENT"),
            ["EDF", "CLIENT"]
        );
        assert_eq!(
            history.significant_words("CB CARREFOUR MARKET X 1"),
            ["CARREFOUR", "MARKET"]
        );
        assert!(history.significant_words("VIR SEPA").is_empty());
    }

    /// A bank abroad: its payment words, unknown to `STOPWORDS`, are learned as noise, so that
    /// a new shop is recognized by its name and not by "KARTENZAHLUNG".
    #[test]
    fn noise_words_are_learned_in_any_language() {
        let mut builder =
            SnapshotBuilder::new()
                .owner(1, "Alex")
                .account(1, 1, AccountType::Checking);
        let shops = [
            (10, "Courses", ["EDEKA", "REWE", "ALDI"]),
            (
                20,
                "Restaurants",
                ["PIZZERIA ROMA", "SUSHI BAR", "CAFE KRANZ"],
            ),
            (30, "Transports", ["DB VERTRIEB", "MVG", "TANKSTELLE"]),
            (40, "Shopping", ["ZALANDO", "MEDIAMARKT", "IKEA"]),
            (50, "Pharmacie", ["APOTHEKE", "DM DROGERIE", "ROSSMANN"]),
        ];
        let mut day = 1;
        for (id, name, labels) in shops {
            builder = builder.category(id, name);
            for label in labels {
                for _ in 0..2 {
                    builder = builder.tx_desc(
                        1,
                        date(2026, 10, day),
                        -100,
                        Some(id),
                        &format!("KARTENZAHLUNG {label} MUENCHEN"),
                    );
                    day = day % 28 + 1;
                }
            }
        }
        // Mostly groceries: a real shop, kept even if it appears in 4 categories.
        for (category, n) in [(10, 6), (20, 1), (40, 1), (50, 1)] {
            for _ in 0..n {
                builder = builder.tx_desc(
                    1,
                    date(2026, 11, day),
                    -100,
                    Some(category),
                    &format!("LIDL FILIALE {day}"),
                );
                day = day % 28 + 1;
            }
        }
        let s = builder.build();
        let history = History::new(&LabelIndex::new(&s));
        let noise = history.noise_words();
        assert!(noise.contains(&"KARTENZAHLUNG".to_string()));
        assert!(noise.contains(&"MUENCHEN".to_string()));
        assert!(!noise.contains(&"LIDL".to_string()));
        assert!(!noise.contains(&"EDEKA".to_string()));
        assert_eq!(
            history.significant_words("KARTENZAHLUNG EDEKA MUENCHEN"),
            ["EDEKA"]
        );
        // A new label from a known shop, in another town: found by its name.
        let categorizer = Categorizer::new(&[]);
        let proposal = history
            .propose(&categorizer, "KARTENZAHLUNG EDEKA BERLIN")
            .unwrap();
        assert_eq!(proposal.category_id, 10);
        assert_eq!(
            proposal.reason,
            Reason::Similar {
                words: "EDEKA".to_string(),
                count: 2,
                total: 2
            }
        );
    }

    #[test]
    fn cascade_rule_same_label_similar() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .category(10, "Courses")
            .category(20, "Restaurant")
            .category(30, "Énergie")
            .tx_desc(
                1,
                date(2026, 10, 1),
                -100,
                Some(10),
                "CB CARREFOUR MARKET 01/10",
            )
            .tx_desc(
                1,
                date(2026, 10, 8),
                -100,
                Some(10),
                "CB CARREFOUR MARKET 08/10",
            )
            .tx_desc(
                1,
                date(2026, 10, 2),
                -100,
                Some(10),
                "CB CARREFOUR CITY 02/10",
            )
            .tx_desc(1, date(2026, 10, 3), -100, Some(20), "CB LE BISTROT")
            .tx_desc(1, date(2026, 10, 4), -100, Some(10), "CB LE BISTROT")
            .tx_desc(1, date(2026, 10, 5), -100, Some(20), "CB LE BISTROT")
            .build();
        let index = LabelIndex::new(&s);
        let history = History::new(&index);
        let rules = [CategoryRule {
            id: 7,
            category_id: 30,
            pattern: "EDF".to_string(),
            match_type: MatchType::Contains,
            created_at: Timestamp::UNIX_EPOCH,
        }];
        let categorizer = Categorizer::new(&rules);

        let rule = history.propose(&categorizer, "PRLV EDF 123456").unwrap();
        assert_eq!(rule.reason, Reason::Rule { rule_id: 7 });
        assert!(rule.sure);

        let same = history
            .propose(&categorizer, "CB CARREFOUR MARKET 15/11")
            .unwrap();
        assert_eq!(same.category_id, 10);
        assert_eq!(same.reason, Reason::SameLabel { count: 2, total: 2 });
        assert!(same.sure);

        // 2 of 3: proposed, not sure.
        let mixed = history.propose(&categorizer, "CB LE BISTROT").unwrap();
        assert_eq!((mixed.category_id, mixed.sure), (20, false));

        // New label, same first words as 3 Carrefour transactions.
        let similar = history.propose(&categorizer, "CB CARREFOUR DRIVE").unwrap();
        assert_eq!(similar.category_id, 10);
        assert_eq!(
            similar.reason,
            Reason::Similar {
                words: "CARREFOUR".to_string(),
                count: 3,
                total: 3
            }
        );
        assert!(!similar.sure);

        assert_eq!(history.propose(&categorizer, "CB INCONNU"), None);
    }
}
