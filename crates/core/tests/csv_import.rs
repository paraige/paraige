//! The 8 stored formats on synthetic CSV files (RUST/19-csv-moteur.md §9).

use std::path::PathBuf;

use jiff::civil::date;
use paraige_core::Date;
use paraige_core::csv_import::{
    CompiledFormat, CsvFormat, ParsedRow, SkipReason, SkippedRow, detect_format, parse_bytes,
};

/// (format file, CSV fixture), in the order of the database ids (1..=8).
const FIXTURES: [(&str, &str); 8] = [
    ("spuerkeess_account_v1", "spuerkeess_account"),
    ("spuerkeess_card_v1", "spuerkeess_card"),
    ("ccf_account_v1", "ccf"),
    ("boursobank_account_v1", "boursobank"),
    ("credit_mutuel_v1", "credit_mutuel"),
    (
        "credit_mutuel_credit_debit_v1",
        "credit_mutuel_credit_debit",
    ),
    ("laposte_account_v1", "laposte"),
    ("revolut_v1", "revolut"),
];

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/csv")
}

fn load_format(name: &str) -> CompiledFormat {
    let path = fixtures_dir().join("formats").join(format!("{name}.json"));
    let json = std::fs::read_to_string(&path).unwrap();
    let format = CsvFormat::from_json(&json).unwrap();
    CompiledFormat::new(format).unwrap_or_else(|errors| panic!("{name}: {errors:?}"))
}

fn csv(name: &str) -> Vec<u8> {
    std::fs::read(fixtures_dir().join(format!("{name}.csv"))).unwrap()
}

fn all_formats() -> Vec<CompiledFormat> {
    FIXTURES
        .iter()
        .map(|(format, _)| load_format(format))
        .collect()
}

/// A row as (line, booking date, value date, label, currency, cents, balance, operation).
type Expected<'a> = (
    usize,
    Date,
    Option<Date>,
    &'a str,
    &'a str,
    i64,
    Option<i64>,
    Option<&'a str>,
);

fn rows(parsed: &[ParsedRow]) -> Vec<Expected<'_>> {
    parsed
        .iter()
        .map(|row| {
            (
                row.line,
                row.booking_date,
                row.value_date,
                row.description.as_str(),
                row.currency.as_str(),
                row.amount.cents(),
                row.balance.map(|b| b.cents()),
                row.operation_type.as_deref(),
            )
        })
        .collect()
}

#[test]
fn csv_formats_load_and_round_trip() {
    for (name, _) in FIXTURES {
        let path = fixtures_dir().join("formats").join(format!("{name}.json"));
        let format = CsvFormat::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        let again = CsvFormat::from_json(&format.to_json_pretty()).unwrap();
        assert_eq!(again, format, "{name}");
        assert_eq!(format.id.to_lowercase(), name);
        assert!(CompiledFormat::new(again).is_ok(), "{name}");
    }
}

#[test]
fn csv_fixtures_give_the_expected_rows() {
    let d = |y, m, day| date(y, m, day);
    let cases: [(&str, Vec<Expected>); 8] = [
        (
            "spuerkeess_account",
            vec![(
                2,
                // 30.12 is after 03/01/2026: previous year.
                d(2025, 12, 30),
                Some(d(2026, 1, 3)),
                "TPV BOULANGERIE DU PORT 30.12",
                "EUR",
                -2540,
                Some(100000),
                Some("TPV"),
            )],
        ),
        (
            "spuerkeess_card",
            vec![
                (
                    2,
                    d(2025, 3, 14),
                    None,
                    "LIBRAIRIE CENTRALE",
                    "",
                    -1250,
                    None,
                    None,
                ),
                // Paid in CHF, but the amount read is "Montant en EUR": the row is in the
                // account's currency (empty here), not in the "Devise" of the payment.
                (
                    3,
                    d(2025, 3, 13),
                    None,
                    "HOTEL DU LAC",
                    "",
                    -12530,
                    None,
                    None,
                ),
            ],
        ),
        (
            "ccf",
            vec![
                (
                    2,
                    d(2025, 3, 14),
                    Some(d(2025, 3, 14)),
                    "PAIEMENT CB CARREFOUR",
                    "EUR",
                    -1250,
                    None,
                    None,
                ),
                (
                    3,
                    d(2025, 3, 13),
                    Some(d(2025, 3, 13)),
                    "VIREMENT SALAIRE",
                    "EUR",
                    250000,
                    None,
                    None,
                ),
            ],
        ),
        (
            "boursobank",
            vec![
                (
                    2,
                    d(2025, 3, 14),
                    Some(d(2025, 3, 14)),
                    "CB CARREFOUR 13/03",
                    "EUR",
                    -1250,
                    Some(123456),
                    None,
                ),
                (
                    3,
                    d(2025, 3, 13),
                    Some(d(2025, 3, 13)),
                    "VIR SEPA SALAIRE",
                    "EUR",
                    250000,
                    Some(123456),
                    None,
                ),
            ],
        ),
        ("credit_mutuel", credit_mutuel_rows()),
        (
            "credit_mutuel_credit_debit",
            vec![
                (
                    2,
                    d(2025, 3, 14),
                    Some(d(2025, 3, 14)),
                    "PAIEMENT CB BOULANGERIE",
                    "EUR",
                    -1250,
                    Some(123456),
                    None,
                ),
                (
                    3,
                    d(2025, 3, 13),
                    Some(d(2025, 3, 13)),
                    "VIR SALAIRE",
                    "EUR",
                    250000,
                    Some(124706),
                    None,
                ),
            ],
        ),
        (
            "laposte",
            vec![
                (
                    2,
                    d(2025, 3, 12),
                    None,
                    "ACHAT CB CARREFOUR 12.03.25",
                    "EUR",
                    -1250,
                    None,
                    None,
                ),
                (
                    3,
                    d(2025, 3, 13),
                    None,
                    "VIREMENT RECU",
                    "EUR",
                    10000,
                    None,
                    None,
                ),
            ],
        ),
        (
            "revolut",
            vec![
                (
                    2,
                    d(2025, 3, 14),
                    None,
                    "Carrefour",
                    "EUR",
                    -1250,
                    Some(123456),
                    Some("Paiement par carte"),
                ),
                (
                    3,
                    d(2025, 3, 12),
                    None,
                    "Remboursement",
                    "EUR",
                    2000,
                    Some(124706),
                    Some("Virement"),
                ),
            ],
        ),
    ];
    for ((format_name, fixture), (case_fixture, expected)) in FIXTURES.iter().zip(cases) {
        assert_eq!(*fixture, case_fixture);
        let output = parse_bytes(&csv(fixture), &load_format(format_name));
        assert_eq!(output.encoding, "UTF-8");
        assert_eq!(rows(&output.rows), expected, "{fixture}");
    }
}

fn credit_mutuel_rows() -> Vec<Expected<'static>> {
    let d = |y, m, day| date(y, m, day);
    vec![
        (
            2,
            d(2025, 3, 14),
            Some(d(2025, 3, 14)),
            "CB CARREFOUR 13/03",
            "EUR",
            -1250,
            Some(123456),
            None,
        ),
        (
            3,
            d(2025, 3, 13),
            Some(d(2025, 3, 13)),
            "VIR SALAIRE",
            "EUR",
            250000,
            Some(124706),
            None,
        ),
        (
            4,
            d(2025, 3, 12),
            Some(d(2025, 3, 12)),
            "PRÉLÈVEMENT ÉNERGIE",
            "EUR",
            -4500,
            Some(-125294),
            None,
        ),
    ]
}

#[test]
fn csv_skipped_rows_have_their_line() {
    let output = parse_bytes(
        &csv("spuerkeess_account"),
        &load_format("spuerkeess_account_v1"),
    );
    assert_eq!(
        output.skipped,
        [SkippedRow {
            line: 3,
            reason: SkipReason::Filtered
        }]
    );
}

#[test]
fn csv_encodings_give_the_same_rows() {
    let format = load_format("credit_mutuel_v1");
    let text = String::from_utf8(csv("credit_mutuel")).unwrap();

    let (windows_1252, _, _) = encoding_rs::WINDOWS_1252.encode(&text);
    let output = parse_bytes(&windows_1252, &format);
    assert_eq!(output.encoding, "windows-1252");
    assert_eq!(rows(&output.rows), credit_mutuel_rows());

    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let output = parse_bytes(&utf16, &format);
    assert_eq!(output.encoding, "UTF-16LE");
    assert_eq!(rows(&output.rows), credit_mutuel_rows());
    assert_eq!(output.header.unwrap()[3], "Libellé");
}

#[test]
fn csv_detection_finds_each_format() {
    let formats = all_formats();
    let candidates: Vec<(i64, &CompiledFormat)> = formats
        .iter()
        .enumerate()
        .map(|(index, format)| (index as i64 + 1, format))
        .collect();
    for (index, (_, fixture)) in FIXTURES.iter().enumerate() {
        let detection = detect_format(&csv(fixture), &candidates);
        assert_eq!(detection.best, Some(index as i64 + 1), "{fixture}");
        assert_eq!(detection.candidates_tried, 8);
    }
    let unrelated = b"name;age;city\nBob;12;Paris\nAlice;13;Lyon\nEve;14;Nice\n";
    assert_eq!(detect_format(unrelated, &candidates).best, None);

    // Limited to one bank: the Credit Mutuel formats only (ids 5 and 6).
    let credit_mutuel = &candidates[4..6];
    let file = csv("credit_mutuel_credit_debit");
    assert_eq!(detect_format(&file, credit_mutuel).best, Some(6));
    // The Spuerkeess formats (ids 1 and 2) do not read a Revolut file.
    assert_eq!(detect_format(&csv("revolut"), &candidates[0..2]).best, None);
}

#[test]
fn csv_guessed_roles_match_the_existing_formats() {
    use paraige_core::csv_import::{columns_from_roles, guess_format};
    for (format_name, fixture) in [
        ("boursobank_account_v1", "boursobank"),
        ("credit_mutuel_v1", "credit_mutuel"),
        ("ccf_account_v1", "ccf"),
        (
            "credit_mutuel_credit_debit_v1",
            "credit_mutuel_credit_debit",
        ),
    ] {
        let text = String::from_utf8(csv(fixture)).unwrap();
        let guess = guess_format(&text, "TEST_V1", "Test");
        let existing = load_format(format_name).format;
        assert_eq!(guess.columns_error, None, "{fixture}");
        assert_eq!(
            columns_from_roles(&guess.roles).unwrap(),
            existing.columns,
            "{fixture}"
        );
        assert_eq!(guess.format.csv, existing.csv, "{fixture}");
    }
}

/// A format made by the wizard from each fixture gives exactly the expected rows (when the
/// file needs nothing the wizard cannot guess: date in the label, filter on the operation).
#[test]
fn csv_guessed_formats_read_the_fixtures() {
    use paraige_core::csv_import::guess_format;
    for (format_name, fixture) in [
        ("boursobank_account_v1", "boursobank"),
        ("credit_mutuel_v1", "credit_mutuel"),
        ("ccf_account_v1", "ccf"),
        (
            "credit_mutuel_credit_debit_v1",
            "credit_mutuel_credit_debit",
        ),
    ] {
        let bytes = csv(fixture);
        let guess = guess_format(std::str::from_utf8(&bytes).unwrap(), "TEST_V1", "Test");
        let guessed = CompiledFormat::new(guess.format).unwrap();
        let expected = parse_bytes(&bytes, &load_format(format_name));
        let mut actual = parse_bytes(&bytes, &guessed);
        // A guessed format leaves the currency to the account's (given at import); the
        // bundled ones say EUR.
        for row in &mut actual.rows {
            assert_eq!(row.currency, "");
            row.currency = "EUR".into();
        }
        assert_eq!(actual.rows, expected.rows, "{fixture}");
        assert!(!actual.rows.is_empty());
    }
}
