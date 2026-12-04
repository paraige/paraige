//! A format + a CSV text -> analysed rows (port of the Kotlin `TransactionParser`).

use std::sync::LazyLock;

use regex::Regex;

use super::amount::parse_amount;
use super::dates::{self, parse_date, parse_with_pattern};
use super::encoding::decode;
use super::format::{
    CompiledFormat, CreditDebitPolicy, CsvFormat, DateOverride, DescriptionCleanup, RowFilter,
    RowTransform,
};
use super::java_compat::{JAVA_SPACE_CLASS, kotlin_trim};
use super::reader::{RawRow, read_rows};
use crate::{Date, Decimal, Money};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRow {
    /// Physical line in the file (from 1).
    pub line: usize,
    pub booking_date: Date,
    pub value_date: Option<Date>,
    pub description: String,
    pub currency: String,
    pub amount: Money,
    pub balance: Option<Money>,
    pub operation_type: Option<String>,
    /// Bank identifier of the transaction (OFX `FITID`): a sure duplicate when already stored.
    /// Never set for a CSV row.
    pub external_id: Option<String>,
    /// The label as written in the file when it was rebuilt from two fields (OFX, QIF).
    pub raw_description: Option<String>,
    /// Category written in the file (QIF `L`): offered when a category has this name.
    pub category_hint: Option<String>,
}

/// Why a data row gives no transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// Too few columns (or too many, when variable columns are not allowed).
    Hints,
    Filtered,
    InvalidDate,
    EmptyDescription,
    InvalidAmount,
    /// Both the credit and the debit cells are filled.
    AmbiguousCreditDebit,
}

impl SkipReason {
    pub fn i18n_key(self) -> &'static str {
        match self {
            SkipReason::Hints => "csv_import.skip.hints",
            SkipReason::Filtered => "csv_import.skip.filtered",
            SkipReason::InvalidDate => "csv_import.skip.invalid_date",
            SkipReason::EmptyDescription => "csv_import.skip.empty_description",
            SkipReason::InvalidAmount => "csv_import.skip.invalid_amount",
            SkipReason::AmbiguousCreditDebit => "csv_import.skip.ambiguous_credit_debit",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkippedRow {
    pub line: usize,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseOutput {
    pub encoding: &'static str,
    pub header: Option<Vec<String>>,
    pub rows: Vec<ParsedRow>,
    pub skipped: Vec<SkippedRow>,
}

/// Java `\s+` (ASCII), used by the "normalize whitespace" clean-up and transform.
static JAVA_SPACES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("{JAVA_SPACE_CLASS}+")).expect("valid regex"));

/// Decodes the file (encoding detection) then parses it.
pub fn parse_bytes(bytes: &[u8], format: &CompiledFormat) -> ParseOutput {
    let (text, encoding) = decode(bytes);
    parse_text(&text, encoding, format)
}

pub fn parse_text(text: &str, encoding: &'static str, format: &CompiledFormat) -> ParseOutput {
    let table = read_rows(text, &format.format.csv);
    let mut rows = Vec::with_capacity(table.rows.len());
    let mut skipped = Vec::new();
    for raw in &table.rows {
        match parse_row(raw, format) {
            Ok(row) => rows.push(row),
            Err(reason) => skipped.push(SkippedRow {
                line: raw.line,
                reason,
            }),
        }
    }
    ParseOutput {
        encoding,
        header: table.header,
        rows,
        skipped,
    }
}

fn parse_row(raw: &RawRow, compiled: &CompiledFormat) -> Result<ParsedRow, SkipReason> {
    let format = &compiled.format;
    let columns = &format.columns;
    let rules = &format.rules;
    let cell = |index: Option<usize>| index.and_then(|i| raw.cell(i));

    // 1. Hints.
    if let Some(min) = format.hints.min_columns
        && raw.cells.len() < min
    {
        return Err(SkipReason::Hints);
    }
    if let Some(max) = format.hints.max_columns
        && raw.cells.len() > max
        && !format.csv.allow_variable_columns
    {
        return Err(SkipReason::Hints);
    }

    // 2. Filters.
    let all_pass = format
        .filters
        .iter()
        .zip(&compiled.filter_regexes)
        .all(|(filter, regex)| passes(filter, regex.as_ref(), raw, format));
    if !all_pass {
        return Err(SkipReason::Filtered);
    }

    // 3. Booking date.
    let csv_booking_date = cell(Some(columns.booking_date_idx))
        .and_then(|text| parse_date(text, &rules.date_patterns))
        .ok_or(SkipReason::InvalidDate)?;

    // 4. Label.
    let raw_description = cell(Some(columns.description_idx)).unwrap_or("");
    let description = match &rules.description_cleanup {
        DescriptionCleanup::None => raw_description.to_string(),
        DescriptionCleanup::Trim => kotlin_trim(raw_description).to_string(),
        DescriptionCleanup::NormalizeWhitespace => normalize_whitespace(raw_description),
        DescriptionCleanup::RegexReplace { .. } => match &compiled.cleanup {
            Some(replace) => kotlin_trim(&replace.apply(raw_description)).to_string(),
            None => kotlin_trim(raw_description).to_string(),
        },
    };
    if description.is_empty() {
        return Err(SkipReason::EmptyDescription);
    }

    // 5. Date read in the label.
    let booking_date = match (
        &rules.booking_date_override_from_description,
        &compiled.date_override,
    ) {
        (Some(spec), Some(regex)) => {
            date_from_description(csv_booking_date, &description, spec, regex)
        }
        _ => csv_booking_date,
    };

    // 6. Value date.
    let value_date = cell(columns.value_date_idx)
        .and_then(|text| parse_date(text, &rules.date_patterns))
        .or(rules
            .default_value_date_from_booking
            .then_some(booking_date));

    // 7. Currency.
    let currency = cell(columns.currency_idx)
        .map(kotlin_trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .or_else(|| format.fixed_currency.clone())
        // Empty: the account's currency, given when importing (`import::plan_import`).
        .unwrap_or_default();

    // 8. Amount.
    let amount = if let Some(index) = columns.amount_idx {
        cell(Some(index))
            .and_then(|text| parse_amount(text, rules, false))
            .ok_or(SkipReason::InvalidAmount)?
    } else {
        credit_debit_amount(cell(columns.credit_idx), cell(columns.debit_idx), format)?
    };
    let amount = Money::try_from_decimal(amount).map_err(|_| SkipReason::InvalidAmount)?;

    // 9. Balance.
    let balance = cell(columns.balance_idx)
        .and_then(|text| parse_amount(text, rules, true))
        .and_then(|value| Money::try_from_decimal(value).ok());

    // 10. Operation type.
    let operation_type = cell(columns.operation_type_idx)
        .map(kotlin_trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string);

    // 11. Transforms.
    let mut description = description;
    for (transform, replace) in format.transforms.iter().zip(&compiled.transform_regexes) {
        description = match (transform, replace) {
            (RowTransform::NormalizeWhitespace, _) => normalize_whitespace(&description),
            // No trim here, like the Kotlin app.
            (RowTransform::RegexReplace { .. }, Some(replace)) => replace.apply(&description),
            (RowTransform::RegexReplace { .. }, None) => description,
        };
    }

    Ok(ParsedRow {
        line: raw.line,
        booking_date,
        value_date,
        description,
        currency,
        amount,
        balance,
        operation_type,
        external_id: None,
        raw_description: None,
        category_hint: None,
    })
}

fn normalize_whitespace(text: &str) -> String {
    kotlin_trim(&JAVA_SPACES.replace_all(text, " ")).to_string()
}

fn has_digit(text: Option<&str>) -> bool {
    text.is_some_and(|text| text.bytes().any(|b| b.is_ascii_digit()))
}

fn passes(filter: &RowFilter, regex: Option<&Regex>, raw: &RawRow, format: &CsvFormat) -> bool {
    let columns = &format.columns;
    let operation = || {
        columns
            .operation_type_idx
            .map(|index| kotlin_trim(raw.cell(index).unwrap_or("")))
    };
    let same = |a: &str, b: &str, ignore_case: bool| {
        if ignore_case {
            a.to_lowercase() == b.to_lowercase()
        } else {
            a == b
        }
    };
    match filter {
        RowFilter::OpInclude {
            allowed,
            ignore_case,
        } => match operation() {
            None => true,
            Some("") => false,
            Some(op) => allowed.iter().any(|value| same(value, op, *ignore_case)),
        },
        RowFilter::OpExclude {
            blocked,
            ignore_case,
        } => match operation() {
            None | Some("") => true,
            Some(op) => !blocked.iter().any(|value| same(value, op, *ignore_case)),
        },
        RowFilter::AmountNonZero => [columns.amount_idx, columns.credit_idx, columns.debit_idx]
            .into_iter()
            .any(|index| has_digit(index.and_then(|i| raw.cell(i)))),
        RowFilter::DescRegexExclude { .. } => {
            let description = raw.cell(columns.description_idx).unwrap_or("");
            regex.is_none_or(|regex| !regex.is_match(description))
        }
    }
}

/// Amount from separate credit / debit columns.
fn credit_debit_amount(
    credit: Option<&str>,
    debit: Option<&str>,
    format: &CsvFormat,
) -> Result<Decimal, SkipReason> {
    let rules = &format.rules;
    let parse = |text: Option<&str>| {
        text.map(kotlin_trim)
            .filter(|text| !text.is_empty())
            .and_then(|text| parse_amount(text, rules, false))
    };
    let (credit, debit) = (parse(credit), parse(debit));
    if credit.is_none() && debit.is_none() {
        return Err(SkipReason::InvalidAmount);
    }
    let credit = credit.filter(|value| !value.is_zero());
    let debit = debit.filter(|value| !value.is_zero());
    let policy = rules.credit_debit_policy;
    match (credit, debit) {
        (Some(_), Some(_)) => Err(SkipReason::AmbiguousCreditDebit),
        (Some(credit), None) => Ok(match policy {
            CreditDebitPolicy::CreditPositiveDebitNegative => credit.abs(),
            CreditDebitPolicy::CreditPositiveDebitPositive => credit,
            CreditDebitPolicy::CreditNegativeDebitPositive => -credit.abs(),
        }),
        (None, Some(debit)) => Ok(match policy {
            CreditDebitPolicy::CreditPositiveDebitNegative => -debit.abs(),
            CreditDebitPolicy::CreditPositiveDebitPositive => debit,
            CreditDebitPolicy::CreditNegativeDebitPositive => debit.abs(),
        }),
        (None, None) => Ok(Decimal::ZERO),
    }
}

/// Booking date read in the label ("CB SHOP 30.12"). Port of the Kotlin code, except that an
/// impossible date (31.02) keeps the booking date instead of crashing.
fn date_from_description(
    booking_date: Date,
    description: &str,
    spec: &DateOverride,
    regex: &Regex,
) -> Date {
    let Some(captures) = regex.captures(description) else {
        return booking_date;
    };
    let token = captures
        .get(1)
        .or_else(|| captures.get(0))
        .map_or("", |m| m.as_str());
    let token = kotlin_trim(token);
    if token.is_empty() {
        return booking_date;
    }
    let Some(mut fields) = parse_with_pattern(token, &spec.token_date_pattern) else {
        return booking_date;
    };
    // With a year in the token, Java resolves the date first (31.02.25 -> 28.02); the year
    // itself is then ignored.
    if fields.year.is_some() {
        let Some(date) = dates::resolve(fields) else {
            return booking_date;
        };
        fields.month = Some(date.month() as u8);
        fields.day = Some(date.day() as u8);
    }
    let (Some(month), Some(day)) = (fields.month, fields.day) else {
        return booking_date;
    };
    let Ok(mut candidate) = Date::new(booking_date.year(), month as i8, day as i8) else {
        return booking_date;
    };
    if spec.always_before_booking_date && candidate > booking_date {
        // Java `minusYears(1)`: 29/02 becomes 28/02.
        let year = candidate.year() - 1;
        let first = Date::new(year, month as i8, 1).expect("valid month");
        candidate = Date::new(year, month as i8, (day as i8).min(first.days_in_month()))
            .expect("day clamped to the month");
    }
    if spec.always_before_booking_date && candidate > booking_date {
        return booking_date;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn compiled(json_rules: &str, extra: &str) -> CompiledFormat {
        let json = format!(
            r#"{{"id": "T", "columns": {{"bookingDateIdx": 0, "descriptionIdx": 1, "amountIdx": 2,
                "operationTypeIdx": 3}}, "rules": {{{json_rules}}} {extra}}}"#
        );
        CompiledFormat::new(CsvFormat::from_json(&json).unwrap()).unwrap()
    }

    fn parse(format: &CompiledFormat, text: &str) -> ParseOutput {
        parse_text(text, "UTF-8", format)
    }

    #[test]
    fn credit_debit_policies() {
        let json = |policy: &str| {
            format!(
                r#"{{"id": "T", "columns": {{"bookingDateIdx": 0, "descriptionIdx": 1,
                    "debitIdx": 2, "creditIdx": 3}}, "rules": {{"creditDebitPolicy": "{policy}"}}}}"#
            )
        };
        let text = "h\n01/02/2025;A;12,50;\n01/02/2025;B;;-3,00\n01/02/2025;C;1;2\n01/02/2025;D;;\n01/02/2025;E;0;0,00";
        let cents = |policy: &str| -> Vec<i64> {
            let format = CompiledFormat::new(CsvFormat::from_json(&json(policy)).unwrap()).unwrap();
            parse(&format, text)
                .rows
                .iter()
                .map(|r| r.amount.cents())
                .collect()
        };
        assert_eq!(cents("CREDIT_POSITIVE_DEBIT_NEGATIVE"), [-1250, 300, 0]);
        assert_eq!(cents("CREDIT_POSITIVE_DEBIT_POSITIVE"), [1250, -300, 0]);
        assert_eq!(cents("CREDIT_NEGATIVE_DEBIT_POSITIVE"), [1250, -300, 0]);
        let format = CompiledFormat::new(
            CsvFormat::from_json(&json("CREDIT_POSITIVE_DEBIT_NEGATIVE")).unwrap(),
        )
        .unwrap();
        let skipped = parse(&format, text).skipped;
        assert_eq!(
            skipped,
            [
                SkippedRow {
                    line: 4,
                    reason: SkipReason::AmbiguousCreditDebit
                },
                SkippedRow {
                    line: 5,
                    reason: SkipReason::InvalidAmount
                },
            ]
        );
    }

    #[test]
    fn filters() {
        let text =
            "h\n01/02/2025;A;1;dom\n01/02/2025;B;1;\n01/02/2025;C;x;CB\n01/02/2025;Frais X;1;CB";
        let labels = |filters: &str| -> Vec<String> {
            let format = compiled("", &format!(r#", "filters": [{filters}]"#));
            parse(&format, text)
                .rows
                .into_iter()
                .map(|r| r.description)
                .collect()
        };
        assert_eq!(
            labels(r#"{"type": "op_exclude", "blocked": ["DOM"]}"#),
            ["B", "Frais X"]
        );
        assert_eq!(
            labels(r#"{"type": "op_exclude", "blocked": ["DOM"], "ignoreCase": false}"#),
            ["A", "B", "Frais X"]
        );
        assert_eq!(
            labels(r#"{"type": "op_include", "allowed": ["cb"]}"#),
            ["Frais X"]
        );
        assert_eq!(
            labels(r#"{"type": "amount_non_zero"}"#),
            ["A", "B", "Frais X"]
        );
        assert_eq!(
            labels(r#"{"type": "desc_regex_exclude", "pattern": "^frais"}"#),
            ["A", "B"]
        );
        assert_eq!(
            labels(r#"{"type": "desc_regex_exclude", "pattern": "^frais", "ignoreCase": false}"#),
            ["A", "B", "Frais X"]
        );
        let format = compiled("", r#", "filters": [{"type": "amount_non_zero"}]"#);
        assert_eq!(
            parse(&format, text).skipped,
            [SkippedRow {
                line: 4,
                reason: SkipReason::Filtered
            }]
        );
    }

    #[test]
    fn cleanup_and_transforms() {
        let text = "h\n01/02/2025;  CB\u{A0} SHOP\t 12  ;1";
        let label = |rules: &str, extra: &str| {
            parse(&compiled(rules, extra), text).rows[0]
                .description
                .clone()
        };
        assert_eq!(label("", ""), "CB\u{A0} SHOP\t 12");
        assert_eq!(
            label(
                r#""descriptionCleanup": {"type": "none"}"#,
                r#", "csv": {"trimCells": false}"#
            ),
            "  CB\u{A0} SHOP\t 12  "
        );
        // Java `\s` is ASCII: the non-breaking space stays.
        assert_eq!(
            label(r#""descriptionCleanup": {"type": "normalize_ws"}"#, ""),
            "CB\u{A0} SHOP 12"
        );
        assert_eq!(
            label(
                r#""descriptionCleanup": {"type": "regex_replace", "pattern": "\\d+", "replacement": "<$0>"}"#,
                ""
            ),
            "CB\u{A0} SHOP\t <12>"
        );
        // A regex transform does not trim.
        assert_eq!(
            label(
                "",
                r#", "transforms": [{"type": "normalize_ws_desc"},
                    {"type": "regex_replace_desc", "pattern": "^CB", "replacement": " "}]"#
            ),
            " \u{A0} SHOP 12"
        );
    }

    #[test]
    fn date_in_the_label() {
        let spec = |regex: &str, pattern: &str| {
            format!(
                r#""bookingDateOverrideFromDescription": {{"enabled": true, "regex": "{regex}",
                    "tokenDatePattern": "{pattern}"}}"#
            )
        };
        let format = compiled(&spec(r"(\\d{2}\\.\\d{2})$", "dd.MM"), "");
        let dates: Vec<Date> = parse(
            &format,
            "h\n03/01/2026;TPV SHOP 30.12;1\n03/01/2026;TPV 02.01;1\n03/01/2026;TPV 31.02;1\n03/01/2026;NO DATE;1\n01/03/2025;X 29.02;1",
        )
        .rows
        .iter()
        .map(|row| row.booking_date)
        .collect();
        assert_eq!(
            dates,
            [
                date(2025, 12, 30),
                date(2026, 1, 2),
                date(2026, 1, 3),
                date(2026, 1, 3),
                date(2025, 3, 1),
            ]
        );
        // With a year in the token: the year is ignored, the day is clamped by Java.
        let format = compiled(&spec(r"(\\d{2}\\.\\d{2}\\.\\d{2})", "dd.MM.yy"), "");
        let rows = parse(
            &format,
            "h\n14/03/2025;CB 12.03.19;1\n14/03/2025;CB 31.02.25;1",
        )
        .rows;
        assert_eq!(rows[0].booking_date, date(2025, 3, 12));
        assert_eq!(rows[1].booking_date, date(2025, 2, 28));
        // Disabled.
        let format = compiled(
            r#""bookingDateOverrideFromDescription": {"enabled": false, "regex": "(\\d{2}\\.\\d{2})"}"#,
            "",
        );
        assert_eq!(
            parse(&format, "h\n03/01/2026;TPV 30.12;1").rows[0].booking_date,
            date(2026, 1, 3)
        );
        // 29/02 moved to the previous (non-leap) year becomes 28/02, like Java `minusYears`.
        let format = compiled(&spec(r"(\\d{2}\\.\\d{2})$", "dd.MM"), "");
        assert_eq!(
            parse(&format, "h\n05/01/2024;X 29.02;1").rows[0].booking_date,
            date(2023, 2, 28)
        );
    }

    #[test]
    fn skip_reasons_with_line_numbers() {
        let format = compiled("", r#", "hints": {"minColumns": 3}"#);
        let output = parse(
            &format,
            "h\n01/02/2025;A\n\nxx/02/2025;B;1\n01/02/2025; ;1\n01/02/2025;C;abc\n01/02/2025;D;1,5",
        );
        let reasons: Vec<(usize, SkipReason)> =
            output.skipped.iter().map(|s| (s.line, s.reason)).collect();
        assert_eq!(
            reasons,
            [
                (2, SkipReason::Hints),
                (4, SkipReason::InvalidDate),
                (5, SkipReason::EmptyDescription),
                (6, SkipReason::InvalidAmount),
            ]
        );
        assert_eq!(output.rows.len(), 1);
        assert_eq!(output.rows[0].line, 7);
        assert_eq!(output.rows[0].amount.cents(), 150);
        assert_eq!(output.rows[0].operation_type, None);
        assert_eq!(
            output.rows[0].currency, "",
            "the account's, given at import"
        );
    }

    #[test]
    fn value_date_and_rounding() {
        let format = compiled(r#""defaultValueDateFromBooking": true"#, "");
        let row = &parse(&format, "h\n01/02/2025;A;0,005;OP").rows[0];
        assert_eq!(row.value_date, Some(date(2025, 2, 1)));
        assert_eq!(row.amount.cents(), 1);
        assert_eq!(row.operation_type.as_deref(), Some("OP"));
    }
}
