//! OFX (and QFX) statements: bank accounts (`STMTRS`) and cards (`CCSTMTRS`).
//! Investment statements (`INVSTMTRS`) are counted, not read.

use super::tags::{self, Node};
use super::{Statement, StatementFile, StatementKind, merge_label, parse_amount};
use crate::Date;
use crate::csv_import::{ParseOutput, ParsedRow, SkipReason, SkippedRow, decode};

pub fn parse(bytes: &[u8]) -> Result<StatementFile, String> {
    let (text, encoding) = decode(bytes);
    let root = tags::read(&text);
    let mut statements = Vec::new();
    for name in ["STMTRS", "CCSTMTRS"] {
        let mut found = Vec::new();
        root.find_all(name, &mut found);
        statements.extend(found.into_iter().map(|node| statement(node, encoding)));
    }
    let mut investments = Vec::new();
    root.find_all("INVSTMTRS", &mut investments);
    if statements.is_empty() && investments.is_empty() {
        return Err("no statement in this OFX file".to_string());
    }
    Ok(StatementFile {
        kind: StatementKind::Ofx,
        version: version(&text),
        statements,
        unsupported: investments.len(),
        date_order: None,
        ambiguous_dates: false,
    })
}

/// "1.02" from `VERSION:102` (OFX 1.x header) or `VERSION="220"` (OFX 2.x).
fn version(text: &str) -> Option<String> {
    let head = &text[..text.len().min(2048)];
    let start = head.find("VERSION")? + "VERSION".len();
    let digits: String = head[start..]
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    (digits.len() == 3).then(|| format!("{}.{}", &digits[..1], &digits[1..]))
}

fn statement(node: &Node, encoding: &'static str) -> Statement {
    let account = node
        .child("BANKACCTFROM")
        .or_else(|| node.child("CCACCTFROM"));
    let currency = node.value("CURDEF").map(str::to_ascii_uppercase);
    let list = node.child("BANKTRANLIST");
    let period = list.and_then(|list| {
        let start = list.value("DTSTART").and_then(parse_date)?;
        let end = list.value("DTEND").and_then(parse_date)?;
        Some((start, end))
    });
    let ledger_balance = node.child("LEDGERBAL").and_then(|balance| {
        let date = balance.value("DTASOF").and_then(parse_date)?;
        let amount = balance.value("BALAMT").and_then(parse_amount)?;
        Some((date, amount))
    });
    let mut rows = Vec::new();
    let mut skipped = Vec::new();
    let default_currency = currency.clone().unwrap_or_else(|| "EUR".to_string());
    for trn in list
        .into_iter()
        .flat_map(|list| list.children.iter())
        .filter(|child| child.name == "STMTTRN")
    {
        match transaction(trn, &default_currency) {
            Ok(row) => rows.push(row),
            Err(reason) => skipped.push(SkippedRow {
                line: trn.line,
                reason,
            }),
        }
    }
    Statement {
        account_number: account.and_then(|account| account.value("ACCTID").map(str::to_string)),
        account_name: None,
        currency,
        period,
        ledger_balance,
        output: ParseOutput {
            encoding,
            header: None,
            rows,
            skipped,
        },
        split_count: 0,
    }
}

fn transaction(trn: &Node, currency: &str) -> Result<ParsedRow, SkipReason> {
    let booking_date = trn
        .value("DTPOSTED")
        .or_else(|| trn.value("DTUSER"))
        .and_then(parse_date)
        .ok_or(SkipReason::InvalidDate)?;
    let amount = trn
        .value("TRNAMT")
        .and_then(parse_amount)
        .ok_or(SkipReason::InvalidAmount)?;
    let name = trn
        .value("NAME")
        .or_else(|| trn.child("PAYEE").and_then(|payee| payee.value("NAME")))
        .unwrap_or("");
    let (description, raw_description) = merge_label(name, trn.value("MEMO").unwrap_or(""));
    if description.is_empty() {
        return Err(SkipReason::EmptyDescription);
    }
    let currency = trn
        .child("CURRENCY")
        .and_then(|node| node.value("CURSYM"))
        .unwrap_or(currency)
        .to_ascii_uppercase();
    Ok(ParsedRow {
        line: trn.line,
        booking_date,
        value_date: trn
            .value("DTAVAIL")
            .and_then(parse_date)
            .filter(|date| *date != booking_date),
        description,
        currency,
        amount,
        balance: None,
        operation_type: trn.value("TRNTYPE").map(str::to_string),
        external_id: trn.value("FITID").map(str::to_string),
        raw_description,
        category_hint: None,
    })
}

/// `AAAAMMJJ[HHMMSS[.XXX]][[±h:TZ]]`: only the date counts.
fn parse_date(text: &str) -> Option<Date> {
    let digits = text.get(..8)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i16 = digits[..4].parse().ok()?;
    let month: i8 = digits[4..6].parse().ok()?;
    let day: i8 = digits[6..8].parse().ok()?;
    Date::new(year, month, day).ok()
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn dates_and_version() {
        assert_eq!(parse_date("20261105"), Some(date(2026, 11, 5)));
        assert_eq!(
            parse_date("20261105120000.000[+1:CET]"),
            Some(date(2026, 11, 5))
        );
        assert_eq!(parse_date("2026-11-05"), None);
        assert_eq!(
            version("OFXHEADER:100\nVERSION:102\n"),
            Some("1.02".to_string())
        );
        assert_eq!(
            version("<?OFX OFXHEADER=\"200\" VERSION=\"220\"?>"),
            Some("2.20".to_string())
        );
    }
}
