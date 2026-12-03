//! CSV statements -> transaction rows (RUST/19-csv-moteur.md): encoding, reading, format
//! rules, format detection. Pure functions, no UI nor database.
//!
//! Strict compatibility with the Kotlin app: the same file must give the same dates, amounts
//! and labels, otherwise fingerprints differ and duplicates would be imported. Hence the JVM
//! helpers of `java_compat`.

mod amount;
mod dates;
mod detect;
mod encoding;
mod format;
mod guess;
mod java_compat;
mod parser;
mod reader;

pub use amount::parse_amount;
pub use dates::{DateFields, is_supported_date_pattern, parse_date, parse_with_pattern};
pub use detect::{Detection, detect_format, detect_in_text};
pub use encoding::decode;
pub use format::{
    AmountSignPolicy, BalanceMode, Columns, CompiledFormat, CreditDebitPolicy, CsvConfig,
    CsvFormat, DateOverride, DescriptionCleanup, FormatError, FormatHints, MAX_COLUMN_INDEX,
    ParseRules, RegexPlace, RowFilter, RowTransform,
};
pub use guess::{
    ColumnRole, DATE_CANDIDATES, DELIMITERS, Guess, RoleError, columns_from_roles, copy_format_id,
    fill_hints, guess_column_roles, guess_date_pattern, guess_delimiter, guess_format,
    guess_has_header, guess_number_format, guess_rules, roles_from_columns, suggest_format_id,
};
pub use parser::{ParseOutput, ParsedRow, SkipReason, SkippedRow, parse_bytes, parse_text};
pub use reader::{RawRow, RawTable, header_map, read_rows, read_sample};
