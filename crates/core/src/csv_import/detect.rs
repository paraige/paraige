//! Which format reads a file (port of the Kotlin `DefaultFormatDetector`, plus a check that
//! the chosen format really reads the file).

use std::collections::HashSet;

use super::dates::parse_date;
use super::encoding::decode;
use super::format::{CompiledFormat, CsvConfig};
use super::java_compat::{is_blank, kotlin_trim};
use super::reader::{RawRow, RawTable, read_sample};
use crate::ids::CsvFormatRowId;

/// Rows read per CSV configuration.
const SAMPLE_SIZE: usize = 25;
/// Rows used to measure how well a format reads the file.
const PARSEABILITY_ROWS: usize = 20;
/// Rows a format must read, at least (or every row of a smaller sample).
const MIN_PARSEABLE: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    pub encoding: &'static str,
    pub best: Option<CsvFormatRowId>,
    pub candidates_tried: usize,
}

/// `formats`: the enabled formats only (all of them for the file list, or those of one bank).
pub fn detect_format(bytes: &[u8], formats: &[(CsvFormatRowId, &CompiledFormat)]) -> Detection {
    let (text, encoding) = decode(bytes);
    Detection {
        encoding,
        best: detect_in_text(&text, formats),
        candidates_tried: formats.len(),
    }
}

/// Same as [`detect_format`] on an already decoded text.
pub fn detect_in_text(
    text: &str,
    formats: &[(CsvFormatRowId, &CompiledFormat)],
) -> Option<CsvFormatRowId> {
    // Formats grouped by identical CSV configuration, in order of appearance: the file is read
    // once per group.
    let mut groups: Vec<(&CsvConfig, Vec<(CsvFormatRowId, &CompiledFormat)>)> = Vec::new();
    for &(id, format) in formats {
        let config = &format.format.csv;
        match groups.iter_mut().find(|(c, _)| *c == config) {
            Some((_, members)) => members.push((id, format)),
            None => groups.push((config, vec![(id, format)])),
        }
    }

    // The group whose configuration reads the most rows wins (the first one on a tie).
    let mut best: Option<(usize, CsvFormatRowId)> = None;
    for (config, members) in groups {
        let sample = read_sample(text, config, SAMPLE_SIZE);
        if sample.rows.is_empty() {
            continue;
        }
        let Some(found) = detect_in_group(&sample, &members) else {
            continue;
        };
        let score = sample.rows.len();
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, found));
        }
    }
    best.map(|(_, id)| id)
}

fn detect_in_group(
    sample: &RawTable,
    members: &[(CsvFormatRowId, &CompiledFormat)],
) -> Option<CsvFormatRowId> {
    // Added in Rust: the chosen format must read the file. The Kotlin app accepted a format
    // alone in its group even if it did not read the file at all.
    let needed = MIN_PARSEABLE.min(sample.rows.len().min(PARSEABILITY_ROWS));
    let reads =
        |member: &(CsvFormatRowId, &CompiledFormat)| parseability(&sample.rows, member.1) >= needed;
    if members.len() == 1 {
        return reads(&members[0]).then_some(members[0].0);
    }
    if let Some(chosen) = by_header(sample, members)
        && reads(&chosen)
    {
        return Some(chosen.0);
    }
    // Added in Rust: when the header points to formats that do not read the file (a bank
    // renamed its columns), the format reading the most rows wins.
    by_parseability(&sample.rows, members)
        .filter(reads)
        .map(|(id, _)| id)
}

/// The format whose header signature has the most column names of the file; on a tie,
/// the best parseability among the tied formats. `None` if no signature matches.
fn by_header<'a>(
    sample: &RawTable,
    members: &[(CsvFormatRowId, &'a CompiledFormat)],
) -> Option<(CsvFormatRowId, &'a CompiledFormat)> {
    let header = sample.header.as_ref()?;
    let names: HashSet<String> = header
        .iter()
        .map(|name| kotlin_trim(name).to_lowercase())
        .filter(|name| !name.is_empty())
        .collect();
    let scored: Vec<(usize, (CsvFormatRowId, &CompiledFormat))> = members
        .iter()
        .map(|&member| {
            let signature = &member.1.format.hints.header_signature_any_of;
            let score = signature
                .iter()
                .filter(|token| names.contains(&token.to_lowercase()))
                .count();
            (score, member)
        })
        .collect();
    let best_score = scored.iter().map(|(score, _)| *score).max()?;
    if best_score == 0 {
        return None;
    }
    let tied: Vec<_> = scored
        .into_iter()
        .filter(|(score, _)| *score == best_score)
        .map(|(_, member)| member)
        .collect();
    if tied.len() == 1 {
        return Some(tied[0]);
    }
    by_parseability(&sample.rows, &tied)
}

/// The format reading the most rows (the first one on a tie).
fn by_parseability<'a>(
    rows: &[RawRow],
    members: &[(CsvFormatRowId, &'a CompiledFormat)],
) -> Option<(CsvFormatRowId, &'a CompiledFormat)> {
    let mut best: Option<(usize, (CsvFormatRowId, &CompiledFormat))> = None;
    for &member in members {
        let score = parseability(rows, member.1);
        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, member));
        }
    }
    best.map(|(_, member)| member)
}

/// Number of rows, among the first 20, whose key cells look right: they exist, the date
/// reads, the amount has a digit, the label is not blank.
fn parseability(rows: &[RawRow], compiled: &CompiledFormat) -> usize {
    let format = &compiled.format;
    let c = &format.columns;
    let key_columns = [
        Some(c.booking_date_idx),
        Some(c.description_idx),
        c.amount_idx,
        c.credit_idx,
        c.debit_idx,
    ];
    let last_key = key_columns.into_iter().flatten().max().unwrap_or(0);
    let has_digit = |row: &RawRow, index: Option<usize>| {
        index
            .and_then(|i| row.cell(i))
            .is_some_and(|text| text.bytes().any(|b| b.is_ascii_digit()))
    };
    rows.iter()
        .take(PARSEABILITY_ROWS)
        .filter(|row| {
            if row.cells.len() <= last_key {
                return false;
            }
            let date_ok = row
                .cell(c.booking_date_idx)
                .and_then(|text| parse_date(text, &format.rules.date_patterns))
                .is_some();
            let amount_ok = if c.amount_idx.is_some() {
                has_digit(row, c.amount_idx)
            } else {
                has_digit(row, c.credit_idx) || has_digit(row, c.debit_idx)
            };
            let description_ok = row
                .cell(c.description_idx)
                .is_some_and(|text| !is_blank(text));
            date_ok && amount_ok && description_ok
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv_import::format::CsvFormat;

    fn format(id: &str, columns: &str, signature: &str) -> CompiledFormat {
        let json = format!(
            r#"{{"id": "{id}", "columns": {{{columns}}}, "hints": {{"headerSignatureAnyOf": [{signature}]}}}}"#
        );
        CompiledFormat::new(CsvFormat::from_json(&json).unwrap()).unwrap()
    }

    #[test]
    fn alone_in_its_group_but_must_read_the_file() {
        let only = format(
            "A",
            r#""bookingDateIdx": 0, "descriptionIdx": 1, "amountIdx": 2"#,
            "",
        );
        let formats = [(1, &only)];
        assert_eq!(
            detect_in_text("Date;Label;Amount\n01/02/2025;X;1\n", &formats),
            Some(1)
        );
        assert_eq!(
            detect_in_text("Name;Age\nBob;12\nAlice;13\n", &formats),
            None
        );
        assert_eq!(detect_in_text("", &formats), None);
    }

    #[test]
    fn header_then_parseability() {
        let a = format(
            "A",
            r#""bookingDateIdx": 0, "descriptionIdx": 1, "amountIdx": 2"#,
            r#""Date", "Amount""#,
        );
        let b = format(
            "B",
            r#""bookingDateIdx": 0, "descriptionIdx": 2, "amountIdx": 1"#,
            r#""Date", "Montant""#,
        );
        let formats = [(1, &a), (2, &b)];
        assert_eq!(
            detect_in_text("Date;Montant;Label\n01/02/2025;1;X", &formats),
            Some(2)
        );
        // Tie on the header (one column each): parseability decides.
        assert_eq!(
            detect_in_text("Date;Montant;Amount\n01/02/2025;1;X", &formats),
            Some(2)
        );
        // No header signature at all: parseability over the whole group.
        assert_eq!(detect_in_text("D;L;M\n01/02/2025;X;1", &formats), Some(1));
        // The header points to B, which does not read the file: parseability decides.
        assert_eq!(
            detect_in_text("Date;Libellé;Montant\n01/02/2025;X;1", &formats),
            Some(1)
        );
    }

    #[test]
    fn the_group_reading_the_most_rows_wins() {
        let semicolon = format(
            "A",
            r#""bookingDateIdx": 0, "descriptionIdx": 1, "amountIdx": 2"#,
            "",
        );
        let comma = CompiledFormat::new(
            CsvFormat::from_json(
                r#"{"id": "B", "csv": {"delimiter": ",", "hasHeader": false},
                    "columns": {"bookingDateIdx": 0, "descriptionIdx": 1, "amountIdx": 2}}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let formats = [(1, &semicolon), (2, &comma)];
        // Without header, the comma configuration reads 3 rows instead of 2.
        let text = "01/02/2025,X,1\n02/02/2025,Y,2\n03/02/2025,Z,3";
        assert_eq!(detect_in_text(text, &formats), Some(2));
    }
}
