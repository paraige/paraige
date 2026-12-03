//! Rule engine, same behaviour as the Kotlin `Categorizer`: on the normalized label, EXACT
//! first, then the longest PREFIX, then the longest SUFFIX, then the first CONTAINS (by id).

use std::collections::HashMap;

use super::normalize::normalize;
use super::trie::PrefixTrie;
use crate::ids::{CategoryId, RuleId};
use crate::model::{CategoryRule, MatchType};

/// The rule that categorized a label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleMatch {
    pub rule_id: RuleId,
    pub category_id: CategoryId,
    pub match_type: MatchType,
}

/// Built from the rules; cheap (under a millisecond for 1,000 rules): build one when needed.
#[derive(Debug, Default)]
pub struct Categorizer {
    exact: HashMap<String, (CategoryId, RuleId)>,
    prefix: PrefixTrie<(CategoryId, RuleId)>,
    suffix: PrefixTrie<(CategoryId, RuleId)>,
    contains: Vec<(String, CategoryId, RuleId)>,
}

impl Categorizer {
    /// `rules` in id order (as in the snapshot): for EXACT, PREFIX and SUFFIX the last rule of
    /// a pattern wins; for CONTAINS the first one. Rules whose normalized pattern is empty are
    /// skipped.
    pub fn new(rules: &[CategoryRule]) -> Categorizer {
        let mut categorizer = Categorizer::default();
        for rule in rules {
            categorizer.add(rule.id, rule.category_id, &rule.pattern, rule.match_type);
        }
        categorizer
    }

    /// Adds a rule after the others (used to preview a new rule).
    pub fn add(
        &mut self,
        rule_id: RuleId,
        category_id: CategoryId,
        pattern: &str,
        match_type: MatchType,
    ) {
        let pattern = normalize(pattern);
        if pattern.is_empty() {
            log::warn!("rule {rule_id}: empty pattern once normalized, skipped");
            return;
        }
        let value = (category_id, rule_id);
        match match_type {
            MatchType::Exact => {
                self.exact.insert(pattern, value);
            }
            MatchType::Prefix => self.prefix.insert(pattern.chars(), value),
            MatchType::Suffix => self.suffix.insert(pattern.chars().rev(), value),
            MatchType::Contains => self.contains.push((pattern, category_id, rule_id)),
        }
    }

    /// The rule matching `description` (raw label), if any.
    pub fn categorize(&self, description: &str) -> Option<RuleMatch> {
        self.categorize_normalized(&normalize(description))
    }

    /// Same as `categorize`, for a label already normalized.
    pub fn categorize_normalized(&self, label: &str) -> Option<RuleMatch> {
        let found = |(category_id, rule_id): (CategoryId, RuleId), match_type| RuleMatch {
            rule_id,
            category_id,
            match_type,
        };
        if let Some(value) = self.exact.get(label) {
            return Some(found(*value, MatchType::Exact));
        }
        if let Some(value) = self.prefix.longest_prefix(label.chars()) {
            return Some(found(value, MatchType::Prefix));
        }
        if let Some(value) = self.suffix.longest_prefix(label.chars().rev()) {
            return Some(found(value, MatchType::Suffix));
        }
        self.contains
            .iter()
            .find(|(pattern, _, _)| label.contains(pattern.as_str()))
            .map(|(_, category_id, rule_id)| found((*category_id, *rule_id), MatchType::Contains))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Timestamp;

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

    fn category(categorizer: &Categorizer, label: &str) -> Option<CategoryId> {
        categorizer.categorize(label).map(|found| found.category_id)
    }

    #[test]
    fn priority_exact_prefix_suffix_contains() {
        let rules = [
            rule(1, 10, "CARREFOUR", MatchType::Contains),
            rule(2, 20, "CB", MatchType::Prefix),
            rule(3, 30, "CB CARREFOUR", MatchType::Exact),
            rule(4, 40, "MARKET", MatchType::Suffix),
        ];
        let categorizer = Categorizer::new(&rules);
        assert_eq!(category(&categorizer, "CB CARREFOUR 13/03"), Some(30));
        assert_eq!(category(&categorizer, "CB CARREFOUR MARKET"), Some(20));
        assert_eq!(category(&categorizer, "PRLV CARREFOUR MARKET"), Some(40));
        assert_eq!(category(&categorizer, "PRLV CARREFOUR BANQUE"), Some(10));
        assert_eq!(category(&categorizer, "PRLV EDF"), None);
        assert_eq!(
            categorizer
                .categorize("CB CARREFOUR 13/03")
                .unwrap()
                .match_type,
            MatchType::Exact
        );
    }

    #[test]
    fn longest_prefix_and_suffix() {
        let rules = [
            rule(1, 1, "CB", MatchType::Prefix),
            rule(2, 2, "CB CARREFOUR", MatchType::Prefix),
            rule(3, 3, "MOBILE", MatchType::Suffix),
            rule(4, 4, "FREE MOBILE", MatchType::Suffix),
        ];
        let categorizer = Categorizer::new(&rules);
        assert_eq!(category(&categorizer, "CB CARREFOUR MARKET"), Some(2));
        assert_eq!(category(&categorizer, "PRLV FREE MOBILE"), Some(4));
        assert_eq!(category(&categorizer, "PRLV SFR MOBILE"), Some(3));
    }

    #[test]
    fn duplicates_and_empty_patterns() {
        let rules = [
            rule(1, 1, "EDF", MatchType::Contains),
            rule(2, 2, "EDF", MatchType::Contains),
            rule(3, 3, "PRLV SEPA EDF", MatchType::Exact),
            rule(4, 4, "prlv sepa edf", MatchType::Exact),
            rule(5, 5, "12.50 ", MatchType::Prefix),
        ];
        let categorizer = Categorizer::new(&rules);
        // CONTAINS: the first one; EXACT: the last one.
        assert_eq!(category(&categorizer, "FACTURE EDF"), Some(1));
        assert_eq!(category(&categorizer, "PRLV SEPA EDF 20.09"), Some(4));
        // "12.50" is empty once normalized: never matches everything.
        assert_eq!(category(&categorizer, "VIR"), None);
    }
}
