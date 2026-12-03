//! Lines and cells of a CSV text: exact port of the Kotlin `SimpleCsvReader`.
//! Multi-line quoted cells are not supported (same limit as the Kotlin app).

use std::collections::HashMap;

use super::format::CsvConfig;
use super::java_compat::{is_blank, kotlin_trim};

/// A data row and its physical line number (from 1, as shown in a text editor).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRow {
    pub line: usize,
    pub cells: Vec<String>,
}

impl RawRow {
    /// The cell at `index`, if the row has it.
    pub fn cell(&self, index: usize) -> Option<&str> {
        self.cells.get(index).map(String::as_str)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawTable {
    pub header: Option<Vec<String>>,
    pub rows: Vec<RawRow>,
}

/// Reads every row.
pub fn read_rows(text: &str, cfg: &CsvConfig) -> RawTable {
    read(text, cfg, usize::MAX)
}

/// Reads the header and the first `limit` data rows (format detection).
pub fn read_sample(text: &str, cfg: &CsvConfig, limit: usize) -> RawTable {
    read(text, cfg, limit)
}

fn read(text: &str, cfg: &CsvConfig, limit: usize) -> RawTable {
    let mut table = RawTable::default();
    for (index, line) in java_lines(text).enumerate() {
        if table.rows.len() >= limit {
            break;
        }
        let number = index + 1;
        if cfg.skip_empty_lines && is_blank(line) {
            continue;
        }
        if number <= cfg.skip_first_lines {
            continue;
        }
        let mut cells = parse_line(line, cfg.delimiter, cfg.quote);
        if cfg.trim_cells {
            for cell in &mut cells {
                let trimmed = kotlin_trim(cell);
                if trimmed.len() != cell.len() {
                    *cell = trimmed.to_string();
                }
            }
        }
        if cfg.has_header && table.header.is_none() {
            table.header = Some(cells);
            continue;
        }
        if cfg.skip_empty_lines && cells.iter().all(|cell| is_blank(cell)) {
            continue;
        }
        table.rows.push(RawRow {
            line: number,
            cells,
        });
    }
    table
}

/// Lines like Java's `BufferedReader.readLine`: "\n", "\r" and "\r\n" end a line; a final
/// line ending does not make an extra empty line.
pub(super) fn java_lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        match rest.find(['\n', '\r']) {
            Some(end) => {
                let line = &rest[..end];
                let skip = if rest[end..].starts_with("\r\n") {
                    2
                } else {
                    1
                };
                rest = &rest[end + skip..];
                Some(line)
            }
            None => {
                let line = rest;
                rest = "";
                Some(line)
            }
        }
    })
}

/// Column names (trimmed, lower case) -> index. Empty names are ignored; the last one wins.
pub fn header_map(header: &[String]) -> HashMap<String, usize> {
    header
        .iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let key = kotlin_trim(name).to_lowercase();
            (!key.is_empty()).then_some((key, index))
        })
        .collect()
}

/// Splits a line into cells. A quote toggles the "quoted" mode, except a doubled quote inside
/// quotes, which is a literal quote. The delimiter outside quotes ends a cell. The last cell
/// is always added ("a;b;" -> 3 cells).
pub(super) fn parse_line(line: &str, delimiter: char, quote: char) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == quote {
            if in_quotes && chars.peek() == Some(&quote) {
                cell.push(quote);
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delimiter && !in_quotes {
            cells.push(std::mem::take(&mut cell));
        } else {
            cell.push(c);
        }
    }
    cells.push(cell);
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(cells: &[&str]) -> Vec<String> {
        cells.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn quotes_and_delimiters() {
        assert_eq!(parse_line(r#""a;b";c"#, ';', '"'), strings(&["a;b", "c"]));
        assert_eq!(
            parse_line(r#""say ""hi""";x"#, ';', '"'),
            strings(&[r#"say "hi""#, "x"])
        );
        assert_eq!(parse_line("a;b;", ';', '"'), strings(&["a", "b", ""]));
        assert_eq!(parse_line("", ';', '"'), strings(&[""]));
        assert_eq!(parse_line("a,b", ',', '\''), strings(&["a", "b"]));
    }

    #[test]
    fn header_empty_lines_and_skipped_lines() {
        let text = "Bank export\r\n\r\nDate;Label\r\n14/03/2025; A \r\n ; \r\n\r\n15/03/2025;B";
        let cfg = CsvConfig {
            skip_first_lines: 1,
            ..CsvConfig::default()
        };
        let table = read_rows(text, &cfg);
        assert_eq!(table.header, Some(strings(&["Date", "Label"])));
        assert_eq!(
            table.rows,
            vec![
                RawRow {
                    line: 4,
                    cells: strings(&["14/03/2025", "A"])
                },
                RawRow {
                    line: 7,
                    cells: strings(&["15/03/2025", "B"])
                },
            ]
        );
        let no_header = CsvConfig {
            has_header: false,
            trim_cells: false,
            skip_empty_lines: false,
            ..CsvConfig::default()
        };
        let table = read_rows("a; b\n\n", &no_header);
        assert_eq!(table.header, None);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0].cells, strings(&["a", " b"]));
        assert_eq!(table.rows[1].cells, strings(&[""]));
    }

    #[test]
    fn line_endings_like_java() {
        let lines: Vec<&str> = java_lines("a\rb\r\nc\n\nd\n").collect();
        assert_eq!(lines, ["a", "b", "c", "", "d"]);
        assert_eq!(java_lines("").count(), 0);
    }

    #[test]
    fn sample_and_header_map() {
        let table = read_sample("H1;h1; ;H2\n1\n2\n3", &CsvConfig::default(), 2);
        assert_eq!(table.rows.len(), 2);
        let map = header_map(table.header.as_ref().unwrap());
        assert_eq!(map.get("h1"), Some(&1));
        assert_eq!(map.get("h2"), Some(&3));
        assert_eq!(map.len(), 2);
    }
}
