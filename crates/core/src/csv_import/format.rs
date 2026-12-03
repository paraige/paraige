//! A bank's CSV format: same JSON schema as the Kotlin app (the stored definitions load as
//! they are), plus `balanceMode`. `CompiledFormat` validates it and compiles its regexes once.

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::dates;
use super::java_compat::{compile_regex, java_replacement};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CsvFormat {
    /// E.g. "BOURSOBANK_ACCOUNT_V1".
    pub id: String,
    /// Informative only: the `bank_id` link in the database is what counts.
    #[serde(default)]
    pub bank: String,
    #[serde(default)]
    pub csv: CsvConfig,
    #[serde(default)]
    pub fixed_currency: Option<String>,
    pub columns: Columns,
    #[serde(default)]
    pub rules: ParseRules,
    #[serde(default)]
    pub filters: Vec<RowFilter>,
    #[serde(default)]
    pub transforms: Vec<RowTransform>,
    #[serde(default)]
    pub hints: FormatHints,
    /// New in Rust (fiche 21).
    #[serde(default)]
    pub balance_mode: BalanceMode,
}

/// How lines and cells are read. The Kotlin field "balanceFetcher" is ignored (unknown field).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CsvConfig {
    pub delimiter: char,
    pub quote: char,
    pub has_header: bool,
    pub trim_cells: bool,
    pub skip_empty_lines: bool,
    pub allow_variable_columns: bool,
    pub skip_first_lines: usize,
}

impl Default for CsvConfig {
    fn default() -> CsvConfig {
        CsvConfig {
            delimiter: ';',
            quote: '"',
            has_header: true,
            trim_cells: true,
            skip_empty_lines: true,
            allow_variable_columns: true,
            skip_first_lines: 0,
        }
    }
}

/// Column indexes (starting at 0).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Columns {
    pub booking_date_idx: usize,
    pub description_idx: usize,
    #[serde(default)]
    pub value_date_idx: Option<usize>,
    #[serde(default)]
    pub currency_idx: Option<usize>,
    #[serde(default)]
    pub amount_idx: Option<usize>,
    #[serde(default)]
    pub credit_idx: Option<usize>,
    #[serde(default)]
    pub debit_idx: Option<usize>,
    #[serde(default)]
    pub balance_idx: Option<usize>,
    #[serde(default)]
    pub operation_type_idx: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ParseRules {
    /// Java patterns ("dd/MM/yyyy"), tried in order.
    pub date_patterns: Vec<String>,
    pub decimal_separator: char,
    pub thousands_separator: Option<char>,
    pub amount_sign_policy: AmountSignPolicy,
    pub credit_debit_policy: CreditDebitPolicy,
    pub default_value_date_from_booking: bool,
    pub description_cleanup: DescriptionCleanup,
    pub booking_date_override_from_description: Option<DateOverride>,
}

impl Default for ParseRules {
    fn default() -> ParseRules {
        ParseRules {
            date_patterns: vec!["dd/MM/yyyy".to_string(), "yyyy-MM-dd".to_string()],
            decimal_separator: ',',
            thousands_separator: Some(' '),
            amount_sign_policy: AmountSignPolicy::AsIs,
            credit_debit_policy: CreditDebitPolicy::CreditPositiveDebitNegative,
            default_value_date_from_booking: false,
            description_cleanup: DescriptionCleanup::Trim,
            booking_date_override_from_description: Some(DateOverride::default()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AmountSignPolicy {
    #[default]
    AsIs,
    /// "(12,34)" -> -12.34
    NegativeIfParenthesis,
    /// Multiplied by -1.
    Invert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreditDebitPolicy {
    #[default]
    CreditPositiveDebitNegative,
    /// The debit column is already negative.
    CreditPositiveDebitPositive,
    CreditNegativeDebitPositive,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DescriptionCleanup {
    #[serde(rename = "none")]
    None,
    #[default]
    #[serde(rename = "trim")]
    Trim,
    #[serde(rename = "normalize_ws")]
    NormalizeWhitespace,
    #[serde(rename = "regex_replace")]
    RegexReplace {
        pattern: String,
        replacement: String,
    },
}

/// Booking date taken from the label ("CB SHOP 30.12"), when the bank books card payments
/// a few days later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DateOverride {
    pub enabled: bool,
    /// Group 1 (or the whole match) is the date token.
    pub regex: String,
    /// Java pattern of the token ("dd.MM"); a year in the token is ignored.
    pub token_date_pattern: String,
    /// A token after the booking date is moved to the previous year ("30.12" on 2026-01-02).
    pub always_before_booking_date: bool,
}

impl Default for DateOverride {
    fn default() -> DateOverride {
        DateOverride {
            enabled: false,
            regex: String::new(),
            token_date_pattern: String::new(),
            always_before_booking_date: true,
        }
    }
}

fn yes() -> bool {
    true
}

/// A row is kept only if it passes every filter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
pub enum RowFilter {
    /// Keep rows whose operation type is one of `allowed`.
    #[serde(rename = "op_include")]
    OpInclude {
        allowed: Vec<String>,
        #[serde(default = "yes")]
        ignore_case: bool,
    },
    /// Drop rows whose operation type is one of `blocked`.
    #[serde(rename = "op_exclude")]
    OpExclude {
        blocked: Vec<String>,
        #[serde(default = "yes")]
        ignore_case: bool,
    },
    /// Drop rows whose amount cells contain no digit.
    #[serde(rename = "amount_non_zero")]
    AmountNonZero,
    /// Drop rows whose raw label matches the regex.
    #[serde(rename = "desc_regex_exclude")]
    DescRegexExclude {
        pattern: String,
        #[serde(default = "yes")]
        ignore_case: bool,
    },
}

/// Applied to the label, in order, after the row has been read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum RowTransform {
    #[serde(rename = "normalize_ws_desc")]
    NormalizeWhitespace,
    #[serde(rename = "regex_replace_desc")]
    RegexReplace {
        pattern: String,
        replacement: String,
    },
}

/// Used by the format detection and to drop rows that do not look like transactions.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FormatHints {
    pub min_columns: Option<usize>,
    pub max_columns: Option<usize>,
    /// Column names; the format whose header contains the most of them wins.
    pub header_signature_any_of: Vec<String>,
}

/// How balance cells become balance snapshots (fiche 21).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BalanceMode {
    #[default]
    Auto,
    PerRow,
    LatestOnly,
}

impl CsvFormat {
    pub fn from_json(json: &str) -> anyhow::Result<CsvFormat> {
        Ok(serde_json::from_str(json)?)
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("a CSV format always serializes")
    }
}

/// Where a regex of the format is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegexPlace {
    Cleanup,
    DateOverride,
    /// Index in `filters`, starting at 1.
    Filter(usize),
    /// Index in `transforms`, starting at 1.
    Transform(usize),
}

/// A validation error. `i18n_key` + `detail` are what the format editor shows (fiche 20).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    InvalidId,
    NoAmountColumn,
    NoDatePattern,
    InvalidDatePattern(String),
    IndexTooLarge(usize),
    SameSeparators,
    OverrideIncomplete,
    InvalidOverridePattern(String),
    InvalidRegex { place: RegexPlace, message: String },
    InvalidReplacement { place: RegexPlace, message: String },
}

impl FormatError {
    pub fn i18n_key(&self) -> &'static str {
        match self {
            FormatError::InvalidId => "csv_format.error.id",
            FormatError::NoAmountColumn => "csv_format.error.amount_column",
            FormatError::NoDatePattern => "csv_format.error.no_date_pattern",
            FormatError::InvalidDatePattern(_) => "csv_format.error.date_pattern",
            FormatError::IndexTooLarge(_) => "csv_format.error.index",
            FormatError::SameSeparators => "csv_format.error.separators",
            FormatError::OverrideIncomplete => "csv_format.error.override",
            FormatError::InvalidOverridePattern(_) => "csv_format.error.override_pattern",
            FormatError::InvalidRegex { .. } => "csv_format.error.regex",
            FormatError::InvalidReplacement { .. } => "csv_format.error.replacement",
        }
    }
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FormatError::InvalidId => write!(f, "the id must be made of A-Z, 0-9 and _"),
            FormatError::NoAmountColumn => {
                write!(f, "an amount column, or a credit / debit column, is needed")
            }
            FormatError::NoDatePattern => write!(f, "at least one date pattern is needed"),
            FormatError::InvalidDatePattern(p) => write!(f, "unsupported date pattern: {p}"),
            FormatError::IndexTooLarge(i) => write!(f, "column index too large: {i}"),
            FormatError::SameSeparators => {
                write!(f, "the decimal and thousands separators are the same")
            }
            FormatError::OverrideIncomplete => {
                write!(
                    f,
                    "the date from the label needs a regex and a token pattern"
                )
            }
            FormatError::InvalidOverridePattern(p) => write!(f, "unsupported token pattern: {p}"),
            FormatError::InvalidRegex { place, message } => {
                write!(f, "invalid regex ({place:?}): {message}")
            }
            FormatError::InvalidReplacement { place, message } => {
                write!(f, "invalid replacement ({place:?}): {message}")
            }
        }
    }
}

/// Largest accepted column index.
pub const MAX_COLUMN_INDEX: usize = 199;

/// A regex with its replacement converted to the Rust syntax.
#[derive(Debug, Clone)]
pub(super) struct Replace {
    pub regex: Regex,
    pub replacement: String,
}

impl Replace {
    pub fn apply(&self, text: &str) -> String {
        self.regex
            .replace_all(text, self.replacement.as_str())
            .into_owned()
    }
}

/// A format with its regexes compiled once. Building it validates the format.
#[derive(Debug, Clone)]
pub struct CompiledFormat {
    pub format: CsvFormat,
    pub(super) cleanup: Option<Replace>,
    /// Present only when the override is enabled.
    pub(super) date_override: Option<Regex>,
    /// Same order as `format.filters` (`Some` for `DescRegexExclude`).
    pub(super) filter_regexes: Vec<Option<Regex>>,
    /// Same order as `format.transforms` (`Some` for `RegexReplace`).
    pub(super) transform_regexes: Vec<Option<Replace>>,
}

impl CompiledFormat {
    /// Validates the format; returns every error found.
    pub fn new(format: CsvFormat) -> Result<CompiledFormat, Vec<FormatError>> {
        let mut errors = Vec::new();
        let id_ok = !format.id.is_empty()
            && format
                .id
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if !id_ok {
            errors.push(FormatError::InvalidId);
        }
        let c = &format.columns;
        if c.amount_idx.is_none() && c.credit_idx.is_none() && c.debit_idx.is_none() {
            errors.push(FormatError::NoAmountColumn);
        }
        let indexes = [
            Some(c.booking_date_idx),
            Some(c.description_idx),
            c.value_date_idx,
            c.currency_idx,
            c.amount_idx,
            c.credit_idx,
            c.debit_idx,
            c.balance_idx,
            c.operation_type_idx,
        ];
        if let Some(index) = indexes.into_iter().flatten().max()
            && index > MAX_COLUMN_INDEX
        {
            errors.push(FormatError::IndexTooLarge(index));
        }
        let rules = &format.rules;
        if rules.date_patterns.is_empty() {
            errors.push(FormatError::NoDatePattern);
        }
        for pattern in &rules.date_patterns {
            if !dates::is_supported_date_pattern(pattern) {
                errors.push(FormatError::InvalidDatePattern(pattern.clone()));
            }
        }
        if rules.thousands_separator == Some(rules.decimal_separator) {
            errors.push(FormatError::SameSeparators);
        }

        let cleanup = match &rules.description_cleanup {
            DescriptionCleanup::RegexReplace {
                pattern,
                replacement,
            } => replace(pattern, replacement, RegexPlace::Cleanup, &mut errors),
            _ => None,
        };

        let mut date_override = None;
        if let Some(spec) = &rules.booking_date_override_from_description
            && spec.enabled
        {
            if spec.regex.is_empty() || spec.token_date_pattern.is_empty() {
                errors.push(FormatError::OverrideIncomplete);
            } else {
                if !dates::is_supported_token_pattern(&spec.token_date_pattern) {
                    errors.push(FormatError::InvalidOverridePattern(
                        spec.token_date_pattern.clone(),
                    ));
                }
                match compile_regex(&spec.regex, false) {
                    Ok(regex) => date_override = Some(regex),
                    Err(message) => errors.push(FormatError::InvalidRegex {
                        place: RegexPlace::DateOverride,
                        message,
                    }),
                }
            }
        }

        let mut filter_regexes = Vec::with_capacity(format.filters.len());
        for (index, filter) in format.filters.iter().enumerate() {
            let regex = match filter {
                RowFilter::DescRegexExclude {
                    pattern,
                    ignore_case,
                } => match compile_regex(pattern, *ignore_case) {
                    Ok(regex) => Some(regex),
                    Err(message) => {
                        errors.push(FormatError::InvalidRegex {
                            place: RegexPlace::Filter(index + 1),
                            message,
                        });
                        None
                    }
                },
                _ => None,
            };
            filter_regexes.push(regex);
        }

        let mut transform_regexes = Vec::with_capacity(format.transforms.len());
        for (index, transform) in format.transforms.iter().enumerate() {
            let compiled = match transform {
                RowTransform::RegexReplace {
                    pattern,
                    replacement,
                } => replace(
                    pattern,
                    replacement,
                    RegexPlace::Transform(index + 1),
                    &mut errors,
                ),
                RowTransform::NormalizeWhitespace => None,
            };
            transform_regexes.push(compiled);
        }

        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(CompiledFormat {
            format,
            cleanup,
            date_override,
            filter_regexes,
            transform_regexes,
        })
    }
}

fn replace(
    pattern: &str,
    replacement: &str,
    place: RegexPlace,
    errors: &mut Vec<FormatError>,
) -> Option<Replace> {
    let regex = match compile_regex(pattern, false) {
        Ok(regex) => regex,
        Err(message) => {
            errors.push(FormatError::InvalidRegex { place, message });
            return None;
        }
    };
    match java_replacement(replacement, &regex) {
        Ok(replacement) => Some(Replace { regex, replacement }),
        Err(message) => {
            errors.push(FormatError::InvalidReplacement { place, message });
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal() -> CsvFormat {
        CsvFormat::from_json(
            r#"{"id": "TEST_V1", "columns": {"bookingDateIdx": 0, "descriptionIdx": 1, "amountIdx": 2}}"#,
        )
        .unwrap()
    }

    #[test]
    fn defaults_match_kotlin() {
        let format = minimal();
        assert_eq!(format.csv, CsvConfig::default());
        assert_eq!(format.rules, ParseRules::default());
        assert_eq!(format.balance_mode, BalanceMode::Auto);
        assert!(CompiledFormat::new(format).is_ok());
    }

    #[test]
    fn filters_and_transforms_deserialize() {
        let json = r#"{"id": "T", "columns": {"bookingDateIdx": 0, "descriptionIdx": 1, "amountIdx": 2},
            "filters": [{"type": "op_exclude", "blocked": ["DOM"]},
                        {"type": "desc_regex_exclude", "pattern": "x", "ignoreCase": false}],
            "transforms": [{"type": "regex_replace_desc", "pattern": "a", "replacement": "b"}],
            "rules": {"descriptionCleanup": {"type": "normalize_ws"}, "thousandsSeparator": null}}"#;
        let format = CsvFormat::from_json(json).unwrap();
        assert_eq!(
            format.filters,
            vec![
                RowFilter::OpExclude {
                    blocked: vec!["DOM".into()],
                    ignore_case: true
                },
                RowFilter::DescRegexExclude {
                    pattern: "x".into(),
                    ignore_case: false
                },
            ]
        );
        assert_eq!(
            format.rules.description_cleanup,
            DescriptionCleanup::NormalizeWhitespace
        );
        assert_eq!(format.rules.thousands_separator, None);
        let again = CsvFormat::from_json(&format.to_json_pretty()).unwrap();
        assert_eq!(again, format);
    }

    #[test]
    fn validation_lists_every_error() {
        let mut format = minimal();
        format.id = "bad id".into();
        format.columns.amount_idx = None;
        format.columns.balance_idx = Some(500);
        format.rules.date_patterns = vec!["dd/MMM/yyyy".into()];
        format.rules.thousands_separator = Some(',');
        format.filters = vec![
            RowFilter::AmountNonZero,
            RowFilter::DescRegexExclude {
                pattern: "(".into(),
                ignore_case: true,
            },
        ];
        format.transforms = vec![RowTransform::RegexReplace {
            pattern: "(a)".into(),
            replacement: "$2".into(),
        }];
        format.rules.booking_date_override_from_description = Some(DateOverride {
            enabled: true,
            ..DateOverride::default()
        });
        let errors = CompiledFormat::new(format).unwrap_err();
        let keys: Vec<&str> = errors.iter().map(FormatError::i18n_key).collect();
        assert_eq!(
            keys,
            [
                "csv_format.error.id",
                "csv_format.error.amount_column",
                "csv_format.error.index",
                "csv_format.error.date_pattern",
                "csv_format.error.separators",
                "csv_format.error.override",
                "csv_format.error.regex",
                "csv_format.error.replacement",
            ]
        );
        assert!(matches!(
            errors[6],
            FormatError::InvalidRegex {
                place: RegexPlace::Filter(2),
                ..
            }
        ));
    }
}
