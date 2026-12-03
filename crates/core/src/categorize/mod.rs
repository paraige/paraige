//! Categorization of transactions (RUST/18-categorisation.md): the rule engine ported from the
//! Kotlin app, proposals learned from the history, rule suggestions, rule preview.
//!
//! The engine only reads a text: CSV imports give the label, Enable Banking (RUST/27) will give
//! a text built from its fields. Uncategorized = `category_id` None.

mod engine;
mod learn;
mod normalize;
mod preview;
mod suggest;
mod trie;

pub use engine::{Categorizer, RuleMatch};
pub use learn::{History, Proposal, Reason, significant_words};
pub use normalize::normalize;
pub use preview::{
    LabelEntry, LabelGroup, LabelIndex, RulePreview, apply_rules_to_uncategorized, matches,
    preview_rule, rule_hit_counts, uncategorized_groups,
};
pub use suggest::{RuleSuggestion, SuggestConfig, suggest};

/// Words ignored when looking for what identifies a label: payment means, connectors.
pub const STOPWORDS: &[&str] = &[
    "CB",
    "CARTE",
    "PAIEMENT",
    "PRLV",
    "PRELEVEMENT",
    "SEPA",
    "VIR",
    "VIREMENT",
    "INST",
    "TPV",
    "FACTURE",
    "DU",
    "DE",
    "LA",
    "LE",
    "LES",
    "ET",
    "EN",
    "DES",
    "AU",
    "AUX",
    "PAR",
    "POUR",
];
