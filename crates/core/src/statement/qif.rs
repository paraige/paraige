//! QIF statements: `!Type:Bank`, `CCard`, `Cash`, `Oth A`, `Oth L`. One statement per account
//! (`!Account` blocks), or a single one. Investment sections are counted, not read; category
//! and memorized lists are skipped.

use super::{Statement, StatementFile, StatementKind, merge_label, parse_amount};
use crate::Date;
use crate::csv_import::{ParseOutput, ParsedRow, SkipReason, SkippedRow, decode};

/// Order of day and month in a date such as 05/11/2026.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
    DayMonth,
    MonthDay,
}

/// A transaction as written in the file.
#[derive(Default)]
struct Record {
    line: usize,
    date: Option<String>,
    amount: Option<String>,
    payee: String,
    memo: String,
    category: Option<String>,
    split: bool,
}

#[derive(Default)]
struct Section {
    account: Option<String>,
    records: Vec<Record>,
}

pub fn parse(bytes: &[u8], order: Option<DateOrder>, fallback: DateOrder) -> StatementFile {
    let (text, encoding) = decode(bytes);
    let (sections, unsupported) = read_sections(&text);
    let dates: Vec<&str> = sections
        .iter()
        .flat_map(|section| section.records.iter())
        .filter_map(|record| record.date.as_deref())
        .collect();
    let guessed = guess_order(&dates);
    let ambiguous_dates = guessed.is_none() && !dates.is_empty();
    let date_order = order.or(guessed).unwrap_or(fallback);
    let statements = sections
        .into_iter()
        .filter(|section| !section.records.is_empty())
        .map(|section| statement(section, date_order, encoding))
        .collect();
    StatementFile {
        kind: StatementKind::Qif,
        version: None,
        statements,
        unsupported,
        date_order: Some(date_order),
        ambiguous_dates,
    }
}

/// The transaction sections, and the number of investment sections.
fn read_sections(text: &str) -> (Vec<Section>, usize) {
    let mut sections: Vec<Section> = Vec::new();
    let mut unsupported = 0;
    // Name of the account being described (`!Account` … `^`), then used by its `!Type`.
    let mut in_account_block = false;
    let mut account: Option<String> = None;
    let mut reading = false;
    let mut record = Record::default();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix('!') {
            let header = header.trim().to_ascii_lowercase();
            reading = false;
            if header == "account" {
                in_account_block = true;
                account = None;
            } else if let Some(kind) = header.strip_prefix("type:") {
                match kind.trim() {
                    "bank" | "ccard" | "cash" | "oth a" | "oth l" => {
                        reading = true;
                        sections.push(Section {
                            account: account.clone(),
                            records: Vec::new(),
                        });
                    }
                    "invst" => unsupported += 1,
                    _ => {} // Cat, Class, Memorized, Prices…: not transactions.
                }
            }
            continue;
        }
        if in_account_block {
            if line.starts_with('^') {
                in_account_block = false;
            } else if let Some(name) = line.strip_prefix('N') {
                account = Some(name.trim().to_string());
            }
            continue;
        }
        if !reading {
            continue;
        }
        if record.line == 0 {
            record.line = index + 1;
        }
        let (code, value) =
            line.split_at(line.char_indices().nth(1).map_or(line.len(), |(i, _)| i));
        match code {
            "^" => {
                let done = std::mem::take(&mut record);
                if done.date.is_some() || done.amount.is_some() {
                    sections
                        .last_mut()
                        .expect("reading a section")
                        .records
                        .push(done);
                }
            }
            "D" => record.date = Some(value.trim().to_string()),
            "T" | "U" => {
                if record.amount.is_none() {
                    record.amount = Some(value.trim().to_string());
                }
            }
            "P" => record.payee = value.to_string(),
            "M" => record.memo = value.to_string(),
            "L" => record.category = category(value),
            "S" | "E" | "$" => record.split = true,
            _ => {} // N (number), C (cleared), A (address)…
        }
    }
    (sections, unsupported)
}

/// `Internet:Box` → "Internet"; a transfer (`[Livret A]`) is not a category.
fn category(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.starts_with('[') {
        return None;
    }
    let name = value.split([':', '/']).next().unwrap_or(value).trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn statement(section: Section, order: DateOrder, encoding: &'static str) -> Statement {
    let mut rows = Vec::new();
    let mut skipped = Vec::new();
    let mut split_count = 0;
    for record in section.records {
        match row(&record, order) {
            Ok(row) => {
                split_count += usize::from(record.split);
                rows.push(row);
            }
            Err(reason) => skipped.push(SkippedRow {
                line: record.line,
                reason,
            }),
        }
    }
    Statement {
        account_number: None,
        account_name: section.account,
        currency: None,
        period: None,
        ledger_balance: None,
        output: ParseOutput {
            encoding,
            header: None,
            rows,
            skipped,
        },
        split_count,
    }
}

fn row(record: &Record, order: DateOrder) -> Result<ParsedRow, SkipReason> {
    let booking_date = record
        .date
        .as_deref()
        .and_then(|text| parse_date(text, order))
        .ok_or(SkipReason::InvalidDate)?;
    let amount = record
        .amount
        .as_deref()
        .and_then(parse_amount)
        .ok_or(SkipReason::InvalidAmount)?;
    let (description, raw_description) = merge_label(&record.payee, &record.memo);
    if description.is_empty() {
        return Err(SkipReason::EmptyDescription);
    }
    Ok(ParsedRow {
        line: record.line,
        booking_date,
        value_date: None,
        description,
        // QIF has no currency: the account's is used.
        currency: "EUR".to_string(),
        amount,
        balance: None,
        operation_type: None,
        external_id: None,
        raw_description,
        category_hint: record.category.clone(),
    })
}

/// The three numbers of a date and whether the year comes first (2026-11-05).
fn numbers(text: &str) -> Option<(bool, [u32; 3], bool)> {
    let parts: Vec<&str> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .collect();
    let [a, b, c] = parts.as_slice() else {
        return None;
    };
    let year_first = a.len() == 4;
    // Quicken writes 2000s years with an apostrophe: 11/05'26.
    let apostrophe = text.contains('\'');
    Some((
        year_first,
        [a.parse().ok()?, b.parse().ok()?, c.parse().ok()?],
        apostrophe,
    ))
}

/// Day/month when a first number is over 12, month/day when a second one is, `None` when every
/// date allows both (or when they contradict each other).
fn guess_order(dates: &[&str]) -> Option<DateOrder> {
    let (mut day_month, mut month_day) = (false, false);
    for (year_first, [a, b, _], _) in dates.iter().filter_map(|text| numbers(text)) {
        if year_first {
            continue;
        }
        day_month |= a > 12;
        month_day |= b > 12;
    }
    match (day_month, month_day) {
        (true, false) => Some(DateOrder::DayMonth),
        (false, true) => Some(DateOrder::MonthDay),
        _ => None,
    }
}

fn parse_date(text: &str, order: DateOrder) -> Option<Date> {
    let (year_first, [a, b, c], apostrophe) = numbers(text)?;
    let (year, month, day) = if year_first {
        (a, b, c)
    } else {
        let (day, month) = match order {
            DateOrder::DayMonth => (a, b),
            DateOrder::MonthDay => (b, a),
        };
        let year = match c {
            0..=99 if apostrophe => 2000 + c,
            0..=69 => 2000 + c,
            70..=99 => 1900 + c,
            _ => c,
        };
        (year, month, day)
    };
    Date::new(
        i16::try_from(year).ok()?,
        i8::try_from(month).ok()?,
        i8::try_from(day).ok()?,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn date_forms() {
        let dm = DateOrder::DayMonth;
        assert_eq!(parse_date("05/11/2026", dm), Some(date(2026, 11, 5)));
        assert_eq!(
            parse_date("05/11/2026", DateOrder::MonthDay),
            Some(date(2026, 5, 11))
        );
        assert_eq!(
            parse_date("11/ 5'26", DateOrder::MonthDay),
            Some(date(2026, 11, 5))
        );
        assert_eq!(parse_date("5.11.98", dm), Some(date(1998, 11, 5)));
        assert_eq!(
            parse_date("2026-11-05", DateOrder::MonthDay),
            Some(date(2026, 11, 5))
        );
        assert_eq!(parse_date("31/02/2026", dm), None);
    }

    #[test]
    fn order_is_guessed_from_the_dates() {
        assert_eq!(
            guess_order(&["05/11/2026", "25/11/2026"]),
            Some(DateOrder::DayMonth)
        );
        assert_eq!(
            guess_order(&["11/05/2026", "11/25/2026"]),
            Some(DateOrder::MonthDay)
        );
        assert_eq!(guess_order(&["05/11/2026", "01/02/2026"]), None);
        assert_eq!(guess_order(&["2026-11-25"]), None);
    }

    #[test]
    fn categories() {
        assert_eq!(category("Internet:Box"), Some("Internet".to_string()));
        assert_eq!(category("Courses/Maison"), Some("Courses".to_string()));
        assert_eq!(category("[Livret A]"), None);
        assert_eq!(category(""), None);
    }
}
