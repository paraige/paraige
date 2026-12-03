//! Guesses for the format wizard (RUST/20): delimiter, header, column roles, date pattern,
//! number format. Every guess can be corrected by the user.

use std::collections::HashMap;

use super::dates::{parse_with_pattern, resolve};
use super::format::{Columns, CsvConfig, CsvFormat, RowFilter, RowTransform};
use super::java_compat::{is_blank, kotlin_trim};
use super::reader::{RawTable, java_lines, parse_line, read_sample};
use crate::text::search_key;

/// Delimiters tried, in order of preference.
pub const DELIMITERS: [char; 4] = [';', ',', '\t', '|'];

/// Date patterns tried, in order of preference.
pub const DATE_CANDIDATES: [&str; 8] = [
    "dd/MM/yyyy",
    "yyyy-MM-dd",
    "dd-MM-yyyy",
    "dd.MM.yyyy",
    "dd/MM/yy",
    "yyyy-MM-dd HH:mm:ss",
    "dd/MM/yyyy HH:mm",
    "MM/dd/yyyy",
];

/// Rows looked at by the guesses.
const SAMPLE_ROWS: usize = 50;

/// Among ';' ',' '\t' '|': the delimiter giving the most consistent column count (> 1) over
/// the first 20 non-empty lines; ties -> more columns, then this order. ';' if none.
pub fn guess_delimiter(text: &str) -> char {
    let lines: Vec<&str> = java_lines(text)
        .filter(|line| !is_blank(line))
        .take(20)
        .collect();
    let mut best = (';', 0usize, 0usize); // (delimiter, lines with the usual count, columns)
    for delimiter in DELIMITERS {
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for line in &lines {
            *counts
                .entry(parse_line(line, delimiter, '"').len())
                .or_default() += 1;
        }
        let usual = counts
            .into_iter()
            .filter(|(columns, _)| *columns > 1)
            .map(|(columns, lines)| (lines, columns))
            .max();
        if let Some((lines, columns)) = usual
            && (lines, columns) > (best.1, best.2)
        {
            best = (delimiter, lines, columns);
        }
    }
    best.0
}

/// True if the cell reads with one of the candidate date patterns.
fn is_date(cell: &str) -> bool {
    let cell = kotlin_trim(cell);
    DATE_CANDIDATES.iter().any(|pattern| {
        parse_with_pattern(cell, pattern)
            .and_then(resolve)
            .is_some()
    })
}

/// "-1 234,56 €", "(12.5)", "+3": digits, signs, separators, an optional currency.
fn is_amount(cell: &str) -> bool {
    let cell = kotlin_trim(cell);
    let cell = cell
        .strip_suffix("EUR")
        .or_else(|| cell.strip_suffix('€'))
        .or_else(|| cell.strip_suffix('$'))
        .unwrap_or(cell);
    cell.chars().any(|c| c.is_ascii_digit())
        && cell
            .chars()
            .all(|c| c.is_ascii_digit() || "+-.,'() \u{A0}\u{202F}".contains(c))
        && !is_date(cell)
}

fn is_typed(cell: &str) -> bool {
    is_date(cell) || is_amount(cell)
}

/// `table` read without header. True if the first row looks like column names: none of its
/// cells is a date or an amount, while the same columns are in most following rows.
pub fn guess_has_header(table: &RawTable) -> bool {
    let Some((first, rest)) = table.rows.split_first() else {
        return false;
    };
    let first_is_typed = |column: usize| first.cell(column).is_some_and(is_typed);
    let width = table
        .rows
        .iter()
        .map(|row| row.cells.len())
        .max()
        .unwrap_or(0);
    let typed_columns: Vec<usize> = (0..width)
        .filter(|&column| {
            let typed = rest
                .iter()
                .filter(|row| row.cell(column).is_some_and(is_typed))
                .count();
            typed * 2 > rest.len()
        })
        .collect();
    if typed_columns.is_empty() {
        return !(0..first.cells.len()).any(first_is_typed);
    }
    !typed_columns.into_iter().any(first_is_typed)
}

/// The candidate pattern reading the most non-empty cells, if it reads at least 80 % of
/// them (the first candidate on a tie: "dd/MM/yyyy" before "MM/dd/yyyy").
pub fn guess_date_pattern(cells: &[&str]) -> Option<String> {
    let cells: Vec<&str> = cells
        .iter()
        .map(|cell| kotlin_trim(cell))
        .filter(|cell| !cell.is_empty())
        .collect();
    if cells.is_empty() {
        return None;
    }
    let mut best: Option<(usize, &str)> = None;
    for pattern in DATE_CANDIDATES {
        let read = cells
            .iter()
            .filter(|cell| {
                parse_with_pattern(cell, pattern)
                    .and_then(resolve)
                    .is_some()
            })
            .count();
        if read * 5 >= cells.len() * 4 && best.is_none_or(|(best_read, _)| read > best_read) {
            best = Some((read, pattern));
        }
    }
    best.map(|(_, pattern)| pattern.to_string())
}

/// Decimal separator (',' or '.') and thousands separator (None, ' ', '.', ',', '\'') seen
/// in amount cells. Without clue: ',' and ' ' (the French way; spaces are dropped anyway).
pub fn guess_number_format(cells: &[&str]) -> (char, Option<char>) {
    let (mut comma_decimal, mut dot_decimal) = (0, 0);
    let (mut comma_thousands, mut dot_thousands, mut apostrophe, mut space) = (0, 0, 0, 0);
    for cell in cells.iter().filter(|cell| is_amount(cell)) {
        let cell = kotlin_trim(cell);
        if cell.contains('\'') {
            apostrophe += 1;
        }
        if cell.contains([' ', '\u{A0}', '\u{202F}']) {
            space += 1;
        }
        let Some(last) = cell.rfind([',', '.']) else {
            continue;
        };
        let separator = cell[last..].chars().next().expect("found above");
        let other = if separator == ',' { '.' } else { ',' };
        let digits_after = cell[last + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .count();
        let (decimal, thousands) = if cell.contains(other) {
            // "1.234,56": the last separator is the decimal one.
            (Some(separator), Some(other))
        } else if digits_after != 3 {
            (Some(separator), None)
        } else if cell.matches(separator).count() > 1 {
            // "1,234,567"
            (None, Some(separator))
        } else {
            // "1,234": ambiguous.
            (None, None)
        };
        match decimal {
            Some(',') => comma_decimal += 1,
            Some('.') => dot_decimal += 1,
            _ => {}
        }
        match thousands {
            Some(',') => comma_thousands += 1,
            Some('.') => dot_thousands += 1,
            _ => {}
        }
    }
    let decimal = if dot_decimal > comma_decimal {
        '.'
    } else {
        ','
    };
    let thousands = if decimal == '.' && comma_thousands > 0 {
        Some(',')
    } else if decimal == ',' && dot_thousands > 0 {
        Some('.')
    } else if apostrophe > 0 {
        Some('\'')
    } else if space > 0 || decimal == ',' {
        Some(' ')
    } else {
        None
    };
    (decimal, thousands)
}

/// What a column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColumnRole {
    BookingDate,
    ValueDate,
    Description,
    Amount,
    Debit,
    Credit,
    Balance,
    Currency,
    OperationType,
    Ignore,
}

impl ColumnRole {
    pub const ALL: [ColumnRole; 10] = [
        ColumnRole::BookingDate,
        ColumnRole::ValueDate,
        ColumnRole::Description,
        ColumnRole::Amount,
        ColumnRole::Debit,
        ColumnRole::Credit,
        ColumnRole::Balance,
        ColumnRole::Currency,
        ColumnRole::OperationType,
        ColumnRole::Ignore,
    ];

    pub fn i18n_key(self) -> &'static str {
        match self {
            ColumnRole::BookingDate => "csv_role.booking_date",
            ColumnRole::ValueDate => "csv_role.value_date",
            ColumnRole::Description => "csv_role.description",
            ColumnRole::Amount => "csv_role.amount",
            ColumnRole::Debit => "csv_role.debit",
            ColumnRole::Credit => "csv_role.credit",
            ColumnRole::Balance => "csv_role.balance",
            ColumnRole::Currency => "csv_role.currency",
            ColumnRole::OperationType => "csv_role.operation_type",
            ColumnRole::Ignore => "csv_role.ignore",
        }
    }
}

/// Role suggested by a column name ("Date de valeur", "dateOp", "Libellé"…).
fn header_role(name: &str) -> ColumnRole {
    let key: String = search_key(name)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let has = |word: &str| key.contains(word);
    if has("valeur") || has("dateval") || has("valuedate") {
        ColumnRole::ValueDate
    } else if key.starts_with("date") || has("bookingdate") {
        ColumnRole::BookingDate
    } else if has("libelle") || has("label") || has("description") {
        ColumnRole::Description
    } else if has("debit") {
        ColumnRole::Debit
    } else if has("credit") {
        ColumnRole::Credit
    } else if has("montant") || has("amount") {
        ColumnRole::Amount
    } else if has("solde") || has("balance") {
        ColumnRole::Balance
    } else if has("devise") || has("currency") {
        ColumnRole::Currency
    } else if key == "type" || has("operation") {
        ColumnRole::OperationType
    } else {
        ColumnRole::Ignore
    }
}

/// The first rows' cells of a column.
fn column_cells(table: &RawTable, column: usize) -> Vec<&str> {
    table
        .rows
        .iter()
        .take(SAMPLE_ROWS)
        .filter_map(|row| row.cell(column))
        .collect()
}

/// Share of the non-empty cells of a column for which `test` holds.
fn share(cells: &[&str], test: impl Fn(&str) -> bool) -> f64 {
    let filled: Vec<&&str> = cells.iter().filter(|cell| !is_blank(cell)).collect();
    if filled.is_empty() {
        return 0.0;
    }
    filled.iter().filter(|cell| test(cell)).count() as f64 / filled.len() as f64
}

/// Role suggestion per column, from the column names, then from the content for the roles
/// still missing: first date column -> booking date (second -> value date), first signed
/// number column -> amount, longest text column -> label.
pub fn guess_column_roles(table: &RawTable) -> Vec<ColumnRole> {
    let width = table
        .rows
        .iter()
        .take(SAMPLE_ROWS)
        .map(|row| row.cells.len())
        .chain(table.header.as_ref().map(Vec::len))
        .max()
        .unwrap_or(0);
    let mut roles = vec![ColumnRole::Ignore; width];

    if let Some(header) = &table.header {
        // Several "montant" columns: the one in euros (Spuerkeess cards).
        let amounts: Vec<usize> = (0..header.len())
            .filter(|&i| header_role(&header[i]) == ColumnRole::Amount)
            .collect();
        let amount = amounts
            .iter()
            .copied()
            .find(|&i| search_key(&header[i]).contains("eur"))
            .or(amounts.first().copied());
        for (index, name) in header.iter().enumerate() {
            let role = header_role(name);
            let taken = roles.contains(&role);
            roles[index] = match role {
                ColumnRole::Amount if Some(index) != amount => ColumnRole::Ignore,
                _ if taken => ColumnRole::Ignore,
                _ => role,
            };
        }
        if roles.contains(&ColumnRole::Amount) {
            for role in roles.iter_mut() {
                if matches!(role, ColumnRole::Debit | ColumnRole::Credit) {
                    *role = ColumnRole::Ignore;
                }
            }
        }
    }

    let free = |roles: &[ColumnRole]| -> Vec<usize> {
        (0..width)
            .filter(|&i| roles[i] == ColumnRole::Ignore)
            .collect()
    };
    if !roles.contains(&ColumnRole::BookingDate) {
        let dates: Vec<usize> = free(&roles)
            .into_iter()
            .filter(|&i| share(&column_cells(table, i), is_date) >= 0.8)
            .collect();
        if let Some(&first) = dates.first() {
            roles[first] = ColumnRole::BookingDate;
            if let Some(&second) = dates.get(1)
                && !roles.contains(&ColumnRole::ValueDate)
            {
                roles[second] = ColumnRole::ValueDate;
            }
        }
    }
    let has_amount = roles.iter().any(|role| {
        matches!(
            role,
            ColumnRole::Amount | ColumnRole::Debit | ColumnRole::Credit
        )
    });
    if !has_amount {
        // Amount-like columns with a sign or decimals somewhere (not an account number).
        let numbers: Vec<usize> = free(&roles)
            .into_iter()
            .filter(|&i| {
                let cells = column_cells(table, i);
                share(&cells, is_amount) >= 0.8
                    && cells
                        .iter()
                        .any(|cell| kotlin_trim(cell).contains(['-', '+', ',', '.']))
            })
            .collect();
        let signed = numbers.iter().copied().find(|&i| {
            column_cells(table, i)
                .iter()
                .any(|cell| kotlin_trim(cell).starts_with('-'))
        });
        if let Some(column) = signed.or(numbers.first().copied()) {
            roles[column] = ColumnRole::Amount;
        }
    }
    if !roles.contains(&ColumnRole::Description) {
        let longest = free(&roles)
            .into_iter()
            .map(|i| {
                let cells = column_cells(table, i);
                let text = share(&cells, |cell| !is_typed(cell));
                let length: usize = cells.iter().map(|cell| cell.chars().count()).sum();
                (i, text, length)
            })
            .filter(|(_, text, _)| *text >= 0.8)
            .max_by_key(|(i, _, length)| (*length, std::cmp::Reverse(*i)));
        if let Some((column, _, _)) = longest {
            roles[column] = ColumnRole::Description;
        }
    }
    roles
}

/// Why roles do not make a format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleError {
    MissingDate,
    MissingDescription,
    MissingAmount,
    /// An amount column and a debit / credit column.
    AmountAndDebitCredit,
    /// Two columns with the same role.
    Duplicate(ColumnRole),
}

impl RoleError {
    pub fn i18n_key(self) -> &'static str {
        match self {
            RoleError::MissingDate => "csv_role.error.date",
            RoleError::MissingDescription => "csv_role.error.description",
            RoleError::MissingAmount => "csv_role.error.amount",
            RoleError::AmountAndDebitCredit => "csv_role.error.amount_and_debit_credit",
            RoleError::Duplicate(_) => "csv_role.error.duplicate",
        }
    }
}

/// Turns roles into `Columns`: exactly one booking date, one label, and an amount or a
/// debit / credit column.
pub fn columns_from_roles(roles: &[ColumnRole]) -> Result<Columns, RoleError> {
    let mut found: HashMap<ColumnRole, usize> = HashMap::new();
    for (index, role) in roles.iter().enumerate() {
        if *role == ColumnRole::Ignore {
            continue;
        }
        if found.insert(*role, index).is_some() {
            return Err(RoleError::Duplicate(*role));
        }
    }
    let get = |role| found.get(&role).copied();
    let booking_date_idx = get(ColumnRole::BookingDate).ok_or(RoleError::MissingDate)?;
    let description_idx = get(ColumnRole::Description).ok_or(RoleError::MissingDescription)?;
    let (amount, debit, credit) = (
        get(ColumnRole::Amount),
        get(ColumnRole::Debit),
        get(ColumnRole::Credit),
    );
    if amount.is_some() && (debit.is_some() || credit.is_some()) {
        return Err(RoleError::AmountAndDebitCredit);
    }
    if amount.is_none() && debit.is_none() && credit.is_none() {
        return Err(RoleError::MissingAmount);
    }
    Ok(Columns {
        booking_date_idx,
        description_idx,
        value_date_idx: get(ColumnRole::ValueDate),
        currency_idx: get(ColumnRole::Currency),
        amount_idx: amount,
        credit_idx: credit,
        debit_idx: debit,
        balance_idx: get(ColumnRole::Balance),
        operation_type_idx: get(ColumnRole::OperationType),
    })
}

/// The role of each of `width` columns in an existing format (colours of the preview).
pub fn roles_from_columns(columns: &Columns, width: usize) -> Vec<ColumnRole> {
    let mut roles = vec![ColumnRole::Ignore; width];
    let assigned = [
        (Some(columns.booking_date_idx), ColumnRole::BookingDate),
        (columns.value_date_idx, ColumnRole::ValueDate),
        (Some(columns.description_idx), ColumnRole::Description),
        (columns.amount_idx, ColumnRole::Amount),
        (columns.debit_idx, ColumnRole::Debit),
        (columns.credit_idx, ColumnRole::Credit),
        (columns.balance_idx, ColumnRole::Balance),
        (columns.currency_idx, ColumnRole::Currency),
        (columns.operation_type_idx, ColumnRole::OperationType),
    ];
    for (index, role) in assigned {
        if let Some(index) = index
            && index < width
        {
            roles[index] = role;
        }
    }
    roles
}

/// Date patterns and number format read from the cells of the chosen columns.
pub fn guess_rules(table: &RawTable, columns: &Columns, format: &mut CsvFormat) {
    let mut patterns = Vec::new();
    let date_columns = [Some(columns.booking_date_idx), columns.value_date_idx];
    for column in date_columns.into_iter().flatten() {
        if let Some(pattern) = guess_date_pattern(&column_cells(table, column))
            && !patterns.contains(&pattern)
        {
            patterns.push(pattern);
        }
    }
    if !patterns.is_empty() {
        format.rules.date_patterns = patterns;
    }
    let amount_columns = [columns.amount_idx, columns.debit_idx, columns.credit_idx];
    let cells: Vec<&str> = amount_columns
        .into_iter()
        .flatten()
        .flat_map(|column| column_cells(table, column))
        .collect();
    let (decimal, thousands) = guess_number_format(&cells);
    format.rules.decimal_separator = decimal;
    format.rules.thousands_separator = thousands;
}

/// A format guessed from a file, with the roles of its columns.
#[derive(Debug, Clone, PartialEq)]
pub struct Guess {
    pub format: CsvFormat,
    pub roles: Vec<ColumnRole>,
    /// The roles found do not make a format yet (the columns are then 0, 1, 2).
    pub columns_error: Option<RoleError>,
}

/// Every guess at once: delimiter, header, roles, columns, dates, numbers. The filters and
/// transforms of all existing formats are added ("amount_non_zero", "normalize_ws_desc"),
/// and the header signature is the list of column names.
pub fn guess_format(text: &str, id: &str, bank: &str) -> Guess {
    let delimiter = guess_delimiter(text);
    let without_header = CsvConfig {
        delimiter,
        has_header: false,
        ..CsvConfig::default()
    };
    let has_header = guess_has_header(&read_sample(text, &without_header, SAMPLE_ROWS));
    let csv = CsvConfig {
        delimiter,
        has_header,
        ..CsvConfig::default()
    };
    let table = read_sample(text, &csv, SAMPLE_ROWS);
    let roles = guess_column_roles(&table);
    let columns = columns_from_roles(&roles);
    let mut format = CsvFormat {
        id: id.to_string(),
        bank: bank.to_string(),
        csv,
        fixed_currency: Some("EUR".to_string()),
        columns: Columns {
            booking_date_idx: 0,
            description_idx: 1,
            value_date_idx: None,
            currency_idx: None,
            amount_idx: Some(2),
            credit_idx: None,
            debit_idx: None,
            balance_idx: None,
            operation_type_idx: None,
        },
        rules: Default::default(),
        filters: vec![RowFilter::AmountNonZero],
        transforms: vec![RowTransform::NormalizeWhitespace],
        hints: Default::default(),
        balance_mode: Default::default(),
    };
    if let Ok(columns) = &columns {
        format.columns = columns.clone();
        guess_rules(&table, columns, &mut format);
    }
    fill_hints(&table, &mut format);
    Guess {
        format,
        roles,
        columns_error: columns.err(),
    }
}

/// Header signature = the column names; minimum columns = the usual column count.
pub fn fill_hints(table: &RawTable, format: &mut CsvFormat) {
    if let Some(header) = &table.header {
        format.hints.header_signature_any_of = header
            .iter()
            .map(|name| kotlin_trim(name).to_string())
            .filter(|name| !name.is_empty())
            .collect();
    }
    let mut counts: HashMap<usize, usize> = HashMap::new();
    for row in table.rows.iter().take(SAMPLE_ROWS) {
        *counts.entry(row.cells.len()).or_default() += 1;
    }
    format.hints.min_columns = counts
        .into_iter()
        .max_by_key(|(columns, rows)| (*rows, *columns))
        .map(|(columns, _)| columns);
}

/// "Crédit Mutuel" -> "CREDIT_MUTUEL".
fn id_base(text: &str) -> String {
    let mut base = String::new();
    for c in search_key(text).chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c.to_ascii_uppercase());
        } else if !base.ends_with('_') && !base.is_empty() {
            base.push('_');
        }
    }
    let base = base.trim_end_matches('_').to_string();
    if base.is_empty() {
        "FORMAT".to_string()
    } else {
        base
    }
}

/// First free id among "{BANK}_V1", "{BANK}_V2"…
pub fn suggest_format_id(bank_name: &str, taken: &[&str]) -> String {
    let base = id_base(bank_name);
    (1..)
        .map(|n| format!("{base}_V{n}"))
        .find(|id| !taken.contains(&id.as_str()))
        .expect("an id is always free")
}

/// Id of a copy: "{ID}_COPIE", then "{ID}_COPIE_2"…
pub fn copy_format_id(id: &str, taken: &[&str]) -> String {
    let first = format!("{id}_COPIE");
    if !taken.contains(&first.as_str()) {
        return first;
    }
    (2..)
        .map(|n| format!("{id}_COPIE_{n}"))
        .find(|id| !taken.contains(&id.as_str()))
        .expect("an id is always free")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str, has_header: bool) -> RawTable {
        let cfg = CsvConfig {
            has_header,
            ..CsvConfig::default()
        };
        read_sample(text, &cfg, 50)
    }

    #[test]
    fn delimiter() {
        assert_eq!(guess_delimiter("a;b;c\n1;2;3\n"), ';');
        assert_eq!(guess_delimiter("a,b,c\n1,2,3\n"), ',');
        assert_eq!(guess_delimiter("a\tb\n1\t2\n"), '\t');
        assert_eq!(guess_delimiter("a|b\n1|2\n"), '|');
        // Decimal commas with ';' as delimiter.
        let text = "Date;Libellé;Montant;Solde\n14/03/2025;A;-12,50;1 234,56\n13/03/2025;B;2,00;1 247,06\n";
        assert_eq!(guess_delimiter(text), ';');
        assert_eq!(guess_delimiter("one column\n"), ';');
    }

    #[test]
    fn header() {
        assert!(guess_has_header(&table(
            "Date;Libellé;Montant\n14/03/2025;A;-12,50\n13/03/2025;B;2,00",
            false
        )));
        assert!(!guess_has_header(&table(
            "14/03/2025;A;-12,50\n13/03/2025;B;2,00",
            false
        )));
        assert!(guess_has_header(&table("Date;Libellé", false)));
        assert!(!guess_has_header(&table("", false)));
    }

    #[test]
    fn date_pattern() {
        assert_eq!(
            guess_date_pattern(&["14/03/2025", "01/02/2025", ""]),
            Some("dd/MM/yyyy".into())
        );
        // Ambiguous dates: dd/MM/yyyy first.
        assert_eq!(
            guess_date_pattern(&["01/02/2025", "03/04/2025"]),
            Some("dd/MM/yyyy".into())
        );
        assert_eq!(
            guess_date_pattern(&["03/14/2025", "12/31/2025"]),
            Some("MM/dd/yyyy".into())
        );
        assert_eq!(
            guess_date_pattern(&["2025-03-14 08:00:01", "2025-03-13 10:11:12"]),
            Some("yyyy-MM-dd HH:mm:ss".into())
        );
        assert_eq!(guess_date_pattern(&["abc", "14/03/2025"]), None);
        assert_eq!(guess_date_pattern(&[]), None);
    }

    #[test]
    fn number_format() {
        assert_eq!(guess_number_format(&["1 234,56"]), (',', Some(' ')));
        assert_eq!(guess_number_format(&["1,234.56"]), ('.', Some(',')));
        assert_eq!(guess_number_format(&["-12.5"]), ('.', None));
        assert_eq!(
            guess_number_format(&["1.234,56", "-3,00"]),
            (',', Some('.'))
        );
        assert_eq!(guess_number_format(&["1'234.50"]), ('.', Some('\'')));
        assert_eq!(guess_number_format(&["", "12"]), (',', Some(' ')));
    }

    #[test]
    fn roles_from_content_without_header() {
        let roles = guess_column_roles(&table(
            "14/03/2025;15/03/2025;CB BOULANGERIE DU PORT;-12,50;1 000,00\n13/03/2025;13/03/2025;VIR;2,00;1 012,50",
            false,
        ));
        assert_eq!(
            roles,
            [
                ColumnRole::BookingDate,
                ColumnRole::ValueDate,
                ColumnRole::Description,
                ColumnRole::Amount,
                ColumnRole::Ignore,
            ]
        );
    }

    #[test]
    fn an_account_number_is_not_an_amount() {
        let roles = guess_column_roles(&table(
            "Date;Libellé;Compte\n14/03/2025;A;00012345678\n13/03/2025;B;00012345678",
            true,
        ));
        assert!(!roles.contains(&ColumnRole::Amount));
    }

    #[test]
    fn columns_from_roles_errors() {
        use ColumnRole::*;
        assert_eq!(
            columns_from_roles(&[Description, Amount]),
            Err(RoleError::MissingDate)
        );
        assert_eq!(
            columns_from_roles(&[BookingDate, Description]),
            Err(RoleError::MissingAmount)
        );
        assert_eq!(
            columns_from_roles(&[BookingDate, Amount]),
            Err(RoleError::MissingDescription)
        );
        assert_eq!(
            columns_from_roles(&[BookingDate, Description, Amount, Debit]),
            Err(RoleError::AmountAndDebitCredit)
        );
        assert_eq!(
            columns_from_roles(&[BookingDate, BookingDate]),
            Err(RoleError::Duplicate(BookingDate))
        );
        let columns =
            columns_from_roles(&[Ignore, BookingDate, Description, Debit, Credit]).unwrap();
        assert_eq!(columns.debit_idx, Some(3));
        assert_eq!(
            roles_from_columns(&columns, 5),
            [Ignore, BookingDate, Description, Debit, Credit]
        );
    }

    #[test]
    fn ids() {
        assert_eq!(suggest_format_id("Crédit Mutuel", &[]), "CREDIT_MUTUEL_V1");
        assert_eq!(
            suggest_format_id("La Poste", &["LA_POSTE_V1"]),
            "LA_POSTE_V2"
        );
        assert_eq!(suggest_format_id("  ", &[]), "FORMAT_V1");
        assert_eq!(copy_format_id("CCF_V1", &[]), "CCF_V1_COPIE");
        assert_eq!(
            copy_format_id("CCF_V1", &["CCF_V1_COPIE", "CCF_V1_COPIE_2"]),
            "CCF_V1_COPIE_3"
        );
    }
}
