//! Rule suggestions: port of the Kotlin `TxRuleSuggester` (written there, never used). Finds
//! frequent labels, prefixes, suffixes and words among the uncategorized labels.

use std::collections::{HashMap, HashSet};

use super::STOPWORDS;
use super::preview::matches;
use crate::model::MatchType;

#[derive(Debug, Clone, PartialEq)]
pub struct SuggestConfig {
    /// Shortest pattern.
    pub min_len: usize,
    /// Fewest labels a pattern must match (≥ 2).
    pub min_support: usize,
    /// Candidates kept per rule type.
    pub top_k_per_type: usize,
    /// CONTAINS: groups of 1 to this many words.
    pub max_token_gram: usize,
    /// Labels shown as examples.
    pub example_count: usize,
    /// CONTAINS: words never used alone to build a pattern.
    pub contains_stopwords: Vec<String>,
}

impl Default for SuggestConfig {
    fn default() -> SuggestConfig {
        SuggestConfig {
            min_len: 4,
            min_support: 3,
            top_k_per_type: 40,
            max_token_gram: 3,
            example_count: 4,
            contains_stopwords: STOPWORDS.iter().map(|word| word.to_string()).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RuleSuggestion {
    pub match_type: MatchType,
    /// Normalized pattern: a valid rule as is.
    pub pattern: String,
    /// Number of labels matched.
    pub support: usize,
    /// Positions of the matched labels in the input.
    pub label_indices: Vec<usize>,
    pub score: f64,
    pub examples: Vec<String>,
}

struct Candidate {
    pattern: String,
    score: f64,
}

/// Suggestions for `labels` (normalized labels of uncategorized transactions, one per
/// transaction: a label seen 5 times counts 5). Sorted by score, support, then length.
pub fn suggest(labels: &[String], config: &SuggestConfig) -> Vec<RuleSuggestion> {
    let min_support = config.min_support.max(2);
    if labels.is_empty() {
        return Vec::new();
    }
    let mut all = Vec::new();

    // EXACT
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for label in labels {
        *counts.entry(label.as_str()).or_default() += 1;
    }
    let candidates = top_k(&counts, config, min_support, |len, n| n * 10.0 + len * 0.2);
    all.extend(build(
        labels,
        candidates,
        MatchType::Exact,
        config,
        min_support,
    ));

    // PREFIX and SUFFIX: every prefix (suffix) of min_len..=50 characters.
    for match_type in [MatchType::Prefix, MatchType::Suffix] {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for label in labels {
            let limit = label.len().min(50);
            for len in config.min_len..=limit {
                let part = match match_type {
                    MatchType::Prefix => label.get(..len),
                    _ => label.get(label.len() - len..),
                };
                // A pattern starting or ending with a space would change once normalized.
                if let Some(part) = part.filter(|part| part.trim() == *part) {
                    *counts.entry(part).or_default() += 1;
                }
            }
        }
        let candidates = top_k(&counts, config, min_support, |len, n| n * 8.0 + len * 0.6);
        all.extend(build(labels, candidates, match_type, config, min_support));
    }

    // CONTAINS: groups of words, counted once per label.
    let mut counts: HashMap<String, usize> = HashMap::new();
    for label in labels {
        let tokens = tokens(label, config);
        let mut seen = HashSet::new();
        for size in 1..=config.max_token_gram.max(1) {
            if tokens.len() < size {
                break;
            }
            for start in 0..=tokens.len() - size {
                let pattern = tokens[start..start + size].join(" ");
                if pattern.len() >= config.min_len && seen.insert(pattern.clone()) {
                    *counts.entry(pattern).or_default() += 1;
                }
            }
        }
    }
    let borrowed: HashMap<&str, usize> = counts
        .iter()
        .map(|(pattern, count)| (pattern.as_str(), *count))
        .collect();
    let candidates = top_k(&borrowed, config, min_support, |len, n| n * 7.0 + len * 0.8);
    all.extend(build(
        labels,
        candidates,
        MatchType::Contains,
        config,
        min_support,
    ));

    // Same (type, pattern): best score. Same labels covered: best score.
    let mut by_key: HashMap<(MatchType, String), RuleSuggestion> = HashMap::new();
    for suggestion in all {
        let key = (suggestion.match_type, suggestion.pattern.clone());
        match by_key.get(&key) {
            Some(previous) if previous.score >= suggestion.score => {}
            _ => {
                by_key.insert(key, suggestion);
            }
        }
    }
    let mut by_coverage: HashMap<Vec<usize>, RuleSuggestion> = HashMap::new();
    for suggestion in by_key.into_values() {
        match by_coverage.get(&suggestion.label_indices) {
            Some(previous) if !better(&suggestion, previous) => {}
            _ => {
                by_coverage.insert(suggestion.label_indices.clone(), suggestion);
            }
        }
    }
    let mut result: Vec<RuleSuggestion> = by_coverage.into_values().collect();
    result.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(b.support.cmp(&a.support))
            .then(b.pattern.len().cmp(&a.pattern.len()))
            .then(a.pattern.cmp(&b.pattern))
    });
    result
}

/// Higher score; on a tie, a deterministic order (longer pattern, then alphabetical).
fn better(a: &RuleSuggestion, b: &RuleSuggestion) -> bool {
    a.score
        .total_cmp(&b.score)
        .then(a.pattern.len().cmp(&b.pattern.len()))
        .then(b.pattern.cmp(&a.pattern))
        .is_gt()
}

/// The `top_k_per_type` best patterns seen at least `min_support` times.
fn top_k(
    counts: &HashMap<&str, usize>,
    config: &SuggestConfig,
    min_support: usize,
    score: impl Fn(f64, f64) -> f64,
) -> Vec<Candidate> {
    let mut candidates: Vec<Candidate> = counts
        .iter()
        .filter(|(pattern, count)| **count >= min_support && pattern.len() >= config.min_len)
        .map(|(pattern, count)| Candidate {
            pattern: pattern.to_string(),
            score: score(pattern.len() as f64, *count as f64),
        })
        .collect();
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.pattern.cmp(&b.pattern)));
    candidates.truncate(config.top_k_per_type);
    candidates
}

/// Labels matched by each candidate; kept if they are at least `min_support`.
fn build(
    labels: &[String],
    candidates: Vec<Candidate>,
    match_type: MatchType,
    config: &SuggestConfig,
    min_support: usize,
) -> Vec<RuleSuggestion> {
    candidates
        .into_iter()
        .filter_map(|candidate| {
            let label_indices: Vec<usize> = labels
                .iter()
                .enumerate()
                .filter(|(_, label)| matches(match_type, &candidate.pattern, label))
                .map(|(index, _)| index)
                .collect();
            if label_indices.len() < min_support {
                return None;
            }
            let examples = label_indices
                .iter()
                .take(config.example_count)
                .map(|index| labels[*index].clone())
                .collect();
            Some(RuleSuggestion {
                match_type,
                support: label_indices.len(),
                pattern: candidate.pattern,
                label_indices,
                score: candidate.score,
                examples,
            })
        })
        .collect()
}

/// CONTAINS words: split on what is not a letter or digit; numbers, dates and words of one
/// character dropped; digits inside a word removed ("STARBUCKS123" -> "STARBUCKS").
fn tokens(label: &str, config: &SuggestConfig) -> Vec<String> {
    label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .filter(|word| {
            !word
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '.' | '/' | '-'))
        })
        .map(|word| {
            word.chars()
                .filter(|c| !c.is_ascii_digit())
                .collect::<String>()
        })
        .filter(|word| word.len() >= 2)
        .filter(|word| !config.contains_stopwords.iter().any(|stop| stop == word))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn best_suggestions_first() {
        let labels = labels(&[
            "CB CARREFOUR MARKET",
            "CB CARREFOUR MARKET",
            "CB CARREFOUR CITY",
            "CB CARREFOUR DRIVE",
            "CB CARREFOUR EXPRESS",
            "PRLV SEPA FREE MOBILE",
            "PRLV SEPA FREE MOBILE",
            "PRLV SEPA FREE MOBILE",
            "CB AMAZON PAYMENTS",
            "PAYPAL AMAZON",
            "CB LE BISTROT",
            "VIR SALAIRE ACME",
            "CB BOULANGERIE PAUL",
            "CB PHARMACIE CENTRALE",
            "CB STARBUCKS123",
        ]);
        let suggestions = suggest(&labels, &SuggestConfig::default());
        assert!(!suggestions.is_empty());
        let carrefour = suggestions
            .iter()
            .find(|s| s.match_type == MatchType::Prefix && s.pattern == "CB CARREFOUR")
            .expect("CB CARREFOUR suggested");
        assert_eq!(carrefour.support, 5);
        assert_eq!(carrefour.examples.len(), 4);
        // Sorted by score.
        assert!(
            suggestions
                .windows(2)
                .all(|pair| pair[0].score >= pair[1].score)
        );
        // Every suggestion matches at least min_support labels, and no two cover the same ones.
        let mut coverages = HashSet::new();
        for suggestion in &suggestions {
            assert!(suggestion.support >= 3);
            assert!(coverages.insert(suggestion.label_indices.clone()));
            assert_eq!(suggestion.pattern.trim(), suggestion.pattern);
        }
        // "AMAZON" appears twice only: below min_support.
        assert!(!suggestions.iter().any(|s| s.pattern == "AMAZON"));
        let two = suggest(
            &labels,
            &SuggestConfig {
                min_support: 2,
                ..SuggestConfig::default()
            },
        );
        assert!(
            two.iter()
                .any(|s| s.match_type == MatchType::Contains && s.pattern == "AMAZON")
        );
    }

    #[test]
    fn contains_words_drop_numbers_and_stopwords() {
        let config = SuggestConfig::default();
        assert_eq!(
            tokens("CB STARBUCKS123 12/03 A PARIS", &config),
            ["STARBUCKS", "PARIS"]
        );
        assert!(suggest(&[], &config).is_empty());
    }
}
