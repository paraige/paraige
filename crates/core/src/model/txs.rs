//! Transactions, their categories, categorization rules, budgets and import batches.

use crate::ids::{AccountId, CategoryId, ImportBatchId, RuleId, TxId};
use crate::{Date, Money, Timestamp};

#[derive(Debug, Clone, PartialEq)]
pub struct Category {
    pub id: CategoryId,
    pub name: String,
    /// Fixed charge: "Frais fixes" page, "Dépenses fixes" pie chart of the cash flow.
    pub fixed_charge: bool,
    /// Income: inflows of the recap, salary of the forecast.
    pub income: bool,
    /// Internal transfer between own accounts (excluded from holidays).
    pub transfer: bool,
    /// Savings / investment ("Épargne"): money put aside, not spending (recap).
    pub investment: bool,
}

/// How a rule's pattern is compared to a transaction's label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchType {
    Exact,
    Prefix,
    Suffix,
    Contains,
}

impl MatchType {
    pub const ALL: [MatchType; 4] = [
        MatchType::Exact,
        MatchType::Prefix,
        MatchType::Suffix,
        MatchType::Contains,
    ];

    pub fn code(self) -> &'static str {
        match self {
            MatchType::Exact => "EXACT",
            MatchType::Prefix => "PREFIX",
            MatchType::Suffix => "SUFFIX",
            MatchType::Contains => "CONTAINS",
        }
    }

    pub fn from_code(code: &str) -> Option<MatchType> {
        MatchType::ALL
            .into_iter()
            .find(|value| value.code() == code)
    }

    pub fn i18n_key(self) -> &'static str {
        match self {
            MatchType::Exact => "match_type.EXACT",
            MatchType::Prefix => "match_type.PREFIX",
            MatchType::Suffix => "match_type.SUFFIX",
            MatchType::Contains => "match_type.CONTAINS",
        }
    }
}

/// "Labels matching `pattern` belong to `category_id`."
#[derive(Debug, Clone, PartialEq)]
pub struct CategoryRule {
    pub id: RuleId,
    pub category_id: CategoryId,
    pub pattern: String,
    pub match_type: MatchType,
    pub created_at: Timestamp,
}

/// Monthly budget target of a category.
#[derive(Debug, Clone, PartialEq)]
pub struct Budget {
    pub category_id: CategoryId,
    pub monthly: Money,
}

/// A bank transaction ("mouvement").
#[derive(Debug, Clone, PartialEq)]
pub struct Tx {
    pub id: TxId,
    pub account_id: AccountId,
    pub booking_date: Date,
    pub value_date: Option<Date>,
    /// Negative for a debit.
    pub amount: Money,
    pub currency: String,
    /// `None` = not categorized.
    pub category_id: Option<CategoryId>,
    /// Cleaned label.
    pub description: String,
    /// Label as found in the bank file, before cleaning.
    pub raw_description: Option<String>,
    /// Identifier given by the bank (Enable Banking), if any.
    pub external_id: Option<String>,
    /// See `fingerprint::tx_fingerprint`.
    pub fingerprint: String,
    pub import_batch_id: Option<ImportBatchId>,
    pub created_at: Timestamp,
    /// `text::search_key(description)`, computed when loading, not stored.
    pub search_key: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewTx {
    pub account_id: AccountId,
    pub booking_date: Date,
    pub value_date: Option<Date>,
    pub amount: Money,
    pub currency: String,
    pub category_id: Option<CategoryId>,
    pub description: String,
    pub raw_description: Option<String>,
    pub external_id: Option<String>,
    pub fingerprint: String,
    pub import_batch_id: Option<ImportBatchId>,
}

/// One import (CSV file, Enable Banking sync, legacy migration), for traceability.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportBatch {
    pub id: ImportBatchId,
    /// "csv" | "enablebanking" | "legacy".
    pub source: String,
    pub format_id: Option<String>,
    pub file_name: Option<String>,
    pub file_sha1: Option<String>,
    pub account_id: Option<AccountId>,
    pub tx_count: i64,
    pub imported_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewImportBatch {
    pub source: String,
    pub format_id: Option<String>,
    pub file_name: Option<String>,
    pub file_sha1: Option<String>,
    pub account_id: Option<AccountId>,
    pub tx_count: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for value in MatchType::ALL {
            assert_eq!(MatchType::from_code(value.code()), Some(value));
            assert!(value.i18n_key().ends_with(value.code()));
        }
        assert_eq!(MatchType::from_code("REGEX"), None);
    }
}
