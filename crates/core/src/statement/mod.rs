//! Standard bank statements: OFX (and QFX, the same thing) and QIF (RUST/28-import-ofx-qif.md).
//! Unlike CSV, there is no format to describe. Each file gives one statement per account, read
//! into the same rows as a CSV file: the import preview, duplicates, proposals and undo are
//! shared.

mod ofx;
mod qif;
mod tags;

use rust_decimal::Decimal;

use crate::csv_import::ParseOutput;
use crate::{Date, Money};

pub use qif::DateOrder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    Ofx,
    Qif,
}

impl StatementKind {
    /// Source of the import batch, and pseudo format id ("ofx", "qif").
    pub fn code(self) -> &'static str {
        match self {
            StatementKind::Ofx => "ofx",
            StatementKind::Qif => "qif",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            StatementKind::Ofx => "OFX",
            StatementKind::Qif => "QIF",
        }
    }

    pub fn from_code(code: &str) -> Option<StatementKind> {
        match code {
            "ofx" => Some(StatementKind::Ofx),
            "qif" => Some(StatementKind::Qif),
            _ => None,
        }
    }
}

/// The statement of one account.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    /// OFX `ACCTID` (account number).
    pub account_number: Option<String>,
    /// QIF `!Account` name.
    pub account_name: Option<String>,
    pub currency: Option<String>,
    /// OFX `DTSTART` / `DTEND`.
    pub period: Option<(Date, Date)>,
    /// OFX `LEDGERBAL`: the booked balance at a date.
    pub ledger_balance: Option<(Date, Money)>,
    pub output: ParseOutput,
    /// QIF transactions split over several categories, imported with their total.
    pub split_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatementFile {
    pub kind: StatementKind,
    /// OFX version ("1.02", "2.20").
    pub version: Option<String>,
    pub statements: Vec<Statement>,
    /// Investment statements found in the file (not supported).
    pub unsupported: usize,
    /// QIF: the order of day and month used, and whether the file left it open.
    pub date_order: Option<DateOrder>,
    pub ambiguous_dates: bool,
}

/// What the content looks like (not the extension).
pub fn detect(bytes: &[u8]) -> Option<StatementKind> {
    let head = &bytes[..bytes.len().min(4096)];
    let head = String::from_utf8_lossy(head);
    let head = head.trim_start_matches('\u{feff}').trim_start();
    let upper = head.to_ascii_uppercase();
    if upper.starts_with("OFXHEADER") || upper.contains("<?OFX") || upper.contains("<OFX>") {
        return Some(StatementKind::Ofx);
    }
    let first_line = head
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if ["!type:", "!account", "!option", "!clear"]
        .iter()
        .any(|start| first_line.starts_with(start))
    {
        return Some(StatementKind::Qif);
    }
    None
}

/// Reads a statement file. `order`: day and month order for QIF (`None`: guessed from the
/// dates, `fallback` when they allow both).
pub fn parse(
    bytes: &[u8],
    order: Option<DateOrder>,
    fallback: DateOrder,
) -> Result<StatementFile, String> {
    match detect(bytes) {
        Some(StatementKind::Ofx) => ofx::parse(bytes),
        Some(StatementKind::Qif) => Ok(qif::parse(bytes, order, fallback)),
        None => Err("not an OFX or QIF file".to_string()),
    }
}

/// "-1,234.56", "-1234,56", "1 234,56", "+12.5" → money. The last of `.` and `,` is the decimal
/// separator; a lone `,` followed by three digits is a thousands separator ("1,234").
pub(crate) fn parse_amount(text: &str) -> Option<Money> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{a0}' && *c != '+')
        .collect();
    let last_dot = cleaned.rfind('.');
    let last_comma = cleaned.rfind(',');
    let normalized = match (last_dot, last_comma) {
        (Some(dot), Some(comma)) if comma > dot => cleaned.replace('.', "").replace(',', "."),
        (Some(_), Some(_)) => cleaned.replace(',', ""),
        (None, Some(comma)) => {
            let decimals = cleaned.len() - comma - 1;
            if decimals == 3 && cleaned.matches(',').count() == 1 && cleaned.len() > 4 {
                cleaned.replace(',', "")
            } else {
                cleaned.replace(',', ".")
            }
        }
        _ => cleaned,
    };
    let value: Decimal = normalized.parse().ok()?;
    Money::try_from_decimal(value.round_dp(2)).ok()
}

/// The label of a transaction from its two text fields (OFX `NAME` / `MEMO`, QIF `P` / `M`).
/// Banks often cut the first one and put the rest, or the whole label, in the second: when one
/// contains the other, the longer one is kept; otherwise both, in order. Also returns the
/// original text when both were filled and different ("NAME | MEMO").
pub(crate) fn merge_label(name: &str, memo: &str) -> (String, Option<String>) {
    let name = collapse_spaces(name);
    let memo = collapse_spaces(memo);
    let raw =
        (!name.is_empty() && !memo.is_empty() && name != memo).then(|| format!("{name} | {memo}"));
    let label = if name.is_empty() {
        memo
    } else if memo.is_empty() || name.contains(&memo) {
        name
    } else if memo.contains(&name) {
        memo
    } else {
        format!("{name} {memo}")
    };
    (label, raw)
}

fn collapse_spaces(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_by_content() {
        assert_eq!(
            detect(b"OFXHEADER:100\r\nDATA:OFXSGML"),
            Some(StatementKind::Ofx)
        );
        assert_eq!(
            detect(b"<?xml version=\"1.0\"?>\n<?OFX OFXHEADER=\"200\"?><OFX>"),
            Some(StatementKind::Ofx)
        );
        assert_eq!(
            detect(b"\xef\xbb\xbf!Type:Bank\nD01/02/2026"),
            Some(StatementKind::Qif)
        );
        assert_eq!(detect(b"!Account\nNCompte\n^"), Some(StatementKind::Qif));
        assert_eq!(detect(b"Date;Libelle;Montant\n"), None);
    }

    #[test]
    fn amounts_with_either_separator() {
        let cents = |text: &str| parse_amount(text).map(Money::cents);
        assert_eq!(cents("-54.98"), Some(-5498));
        assert_eq!(cents("-54,98"), Some(-5498));
        assert_eq!(cents("+1 234,5"), Some(123_450));
        assert_eq!(cents("-1,234.56"), Some(-123_456));
        assert_eq!(cents("1.234,56"), Some(123_456));
        assert_eq!(cents("1,234"), Some(123_400));
        assert_eq!(cents("12"), Some(1200));
        assert_eq!(cents("abc"), None);
    }

    #[test]
    fn labels_from_two_fields() {
        assert_eq!(merge_label("PRLV SEPA FIBRE", "").0, "PRLV SEPA FIBRE");
        assert_eq!(merge_label("", "CB CAFE").0, "CB CAFE");
        // Cut name, full label in the memo.
        let (label, raw) = merge_label("CB BOULANGERIE DU", "CB BOULANGERIE DU PORT 05/11");
        assert_eq!(label, "CB BOULANGERIE DU PORT 05/11");
        assert_eq!(
            raw.as_deref(),
            Some("CB BOULANGERIE DU | CB BOULANGERIE DU PORT 05/11")
        );
        // Two parts of one label.
        assert_eq!(
            merge_label("PRLV SEPA FIBRE", "ET  MOBILE").0,
            "PRLV SEPA FIBRE ET MOBILE"
        );
        assert_eq!(merge_label("SAME", "SAME"), ("SAME".to_string(), None));
    }
}
