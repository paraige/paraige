//! OFX and QIF statements (RUST/28-import-ofx-qif.md), on synthetic files
//! (`tests/fixtures/statements`): reading, then planning the import.

use jiff::civil::date;
use paraige_core::Money;
use paraige_core::categorize::Reason;
use paraige_core::csv_import::SkipReason;
use paraige_core::import::plan_statement;
use paraige_core::model::AccountType;
use paraige_core::statement::{DateOrder, StatementKind, detect, parse};
use paraige_core::test_support::SnapshotBuilder;

fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/tests/fixtures/statements/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn cents(amount: Money) -> i64 {
    amount.cents()
}

#[test]
fn ofx_1_sgml_in_windows_1252() {
    let bytes = fixture("bank_v1_sgml.ofx");
    assert_eq!(detect(&bytes), Some(StatementKind::Ofx));
    let file = parse(&bytes, None, DateOrder::DayMonth).unwrap();
    assert_eq!(file.version.as_deref(), Some("1.02"));
    assert_eq!(file.statements.len(), 1);
    let statement = &file.statements[0];
    assert_eq!(statement.account_number.as_deref(), Some("00012345678"));
    assert_eq!(statement.currency.as_deref(), Some("EUR"));
    assert_eq!(
        statement.period,
        Some((date(2026, 11, 1), date(2026, 11, 30)))
    );
    assert_eq!(
        statement.ledger_balance,
        Some((date(2026, 11, 30), Money::from_cents(123_456)))
    );
    let rows = &statement.output.rows;
    let labels: Vec<&str> = rows.iter().map(|row| row.description.as_str()).collect();
    assert_eq!(
        labels,
        [
            "PRLV SEPA FIBRE ET MOBILE",
            "CB BOULANGERIE DU PORT 06/11",
            "VIR SEPA SALAIRE ATELIER NORD",
            "CB CAFÉ DES ARTS",
        ]
    );
    let amounts: Vec<i64> = rows.iter().map(|row| cents(row.amount)).collect();
    assert_eq!(amounts, [-5498, -420, 315_000, -1200]);
    assert_eq!(rows[1].booking_date, date(2026, 11, 6));
    assert_eq!(rows[0].external_id.as_deref(), Some("DEMO0001"));
    assert_eq!(rows[0].operation_type.as_deref(), Some("DEBIT"));
    assert_eq!(
        rows[1].raw_description.as_deref(),
        Some("CB BOULANGERIE DU | CB BOULANGERIE DU PORT 06/11")
    );
    assert_eq!(statement.output.skipped.len(), 1);
    assert_eq!(statement.output.skipped[0].reason, SkipReason::InvalidDate);
}

#[test]
fn ofx_2_xml_with_a_bank_account_and_a_card() {
    let file = parse(&fixture("two_accounts_v2.ofx"), None, DateOrder::DayMonth).unwrap();
    assert_eq!(file.version.as_deref(), Some("2.20"));
    assert_eq!(file.statements.len(), 2);
    let savings = &file.statements[0];
    assert_eq!(
        savings.account_number.as_deref(),
        Some("FR7699999000010001234567890")
    );
    assert_eq!(savings.output.rows.len(), 2);
    assert_eq!(savings.output.rows[1].description, "INTERETS R&D");
    let card = &file.statements[1];
    assert_eq!(card.account_number.as_deref(), Some("4970XXXXXXXX1234"));
    assert_eq!(cents(card.output.rows[0].amount), -4590);
    assert_eq!(card.period, None);
}

#[test]
fn ofx_investments_are_counted_not_read() {
    let file = parse(&fixture("investments.ofx"), None, DateOrder::DayMonth).unwrap();
    assert!(file.statements.is_empty());
    assert_eq!(file.unsupported, 1);
    assert!(parse(b"OFXHEADER:100\n<OFX></OFX>", None, DateOrder::DayMonth).is_err());
}

#[test]
fn qif_day_month() {
    let bytes = fixture("bank_day_month.qif");
    assert_eq!(detect(&bytes), Some(StatementKind::Qif));
    let file = parse(&bytes, None, DateOrder::MonthDay).unwrap();
    assert_eq!(file.date_order, Some(DateOrder::DayMonth));
    assert!(!file.ambiguous_dates);
    let statement = &file.statements[0];
    let rows = &statement.output.rows;
    let amounts: Vec<i64> = rows.iter().map(|row| cents(row.amount)).collect();
    assert_eq!(amounts, [-5498, -123_450, 315_000, -8000]);
    assert_eq!(rows[0].booking_date, date(2026, 11, 5));
    assert_eq!(rows[0].description, "PRLV SEPA FIBRE ET MOBILE");
    assert_eq!(rows[0].category_hint.as_deref(), Some("Internet & mobile"));
    // A transfer to another account is not a category.
    assert_eq!(rows[2].category_hint, None);
    assert_eq!(statement.split_count, 1);
    let reasons: Vec<SkipReason> = statement.output.skipped.iter().map(|s| s.reason).collect();
    assert_eq!(
        reasons,
        [SkipReason::InvalidDate, SkipReason::EmptyDescription]
    );
}

#[test]
fn qif_month_day_with_apostrophe_years() {
    let file = parse(&fixture("card_month_day.qif"), None, DateOrder::DayMonth).unwrap();
    assert_eq!(file.date_order, Some(DateOrder::MonthDay));
    let rows = &file.statements[0].output.rows;
    assert_eq!(rows[0].booking_date, date(2026, 11, 5));
    assert_eq!(cents(rows[0].amount), -4590);
    assert_eq!(rows[1].booking_date, date(2026, 11, 25));
}

#[test]
fn qif_ambiguous_dates_follow_the_choice() {
    let bytes = fixture("ambiguous.qif");
    let guessed = parse(&bytes, None, DateOrder::DayMonth).unwrap();
    assert!(guessed.ambiguous_dates);
    assert_eq!(
        guessed.statements[0].output.rows[0].booking_date,
        date(2026, 11, 5)
    );
    let chosen = parse(&bytes, Some(DateOrder::MonthDay), DateOrder::DayMonth).unwrap();
    assert!(chosen.ambiguous_dates);
    assert_eq!(
        chosen.statements[0].output.rows[0].booking_date,
        date(2026, 5, 11)
    );
}

#[test]
fn qif_one_statement_per_account() {
    let file = parse(&fixture("multi_accounts.qif"), None, DateOrder::DayMonth).unwrap();
    let names: Vec<Option<&str>> = file
        .statements
        .iter()
        .map(|statement| statement.account_name.as_deref())
        .collect();
    assert_eq!(names, [Some("Compte joint"), Some("Livret A")]);
    assert_eq!(file.unsupported, 1);
    assert_eq!(
        file.statements[1].output.rows[0].booking_date,
        date(2026, 11, 3)
    );
}

#[test]
fn planning_an_ofx_statement() {
    let file = parse(&fixture("bank_v1_sgml.ofx"), None, DateOrder::DayMonth).unwrap();
    let statement = &file.statements[0];
    // Already stored: DEMO0001 (other label, other day: still the same transaction), and the
    // salary imported from a CSV (other label, same day and amount: probable).
    let s = SnapshotBuilder::new()
        .owner(1, "Alex")
        .account(1, 1, AccountType::Checking)
        .tx_desc(1, date(2026, 11, 4), -5498, None, "PRELEVEMENT FIBRE")
        .with_external_id("DEMO0001")
        .tx_desc(1, date(2026, 11, 27), 315_000, None, "VIR SALAIRE")
        .build();
    let plan = plan_statement(&s, 1, statement);
    let duplicate: Vec<bool> = plan.candidates.iter().map(|c| c.duplicate).collect();
    assert_eq!(duplicate, [true, false, false, false]);
    assert!(plan.candidates[2].probable_duplicate_of.is_some());
    // DEMO0003 twice in the file: the second one loses it (unique per account).
    assert_eq!(
        plan.candidates[2].row.external_id.as_deref(),
        Some("DEMO0003")
    );
    assert_eq!(plan.candidates[3].row.external_id, None);
    assert_eq!(
        plan.balance_points,
        [(date(2026, 11, 30), Money::from_cents(123_456))]
    );
}

#[test]
fn planning_a_qif_statement() {
    let file = parse(&fixture("bank_day_month.qif"), None, DateOrder::DayMonth).unwrap();
    let s = SnapshotBuilder::new()
        .owner(1, "Alex")
        .account(1, 1, AccountType::Checking)
        .category(7, "Internet & Mobile")
        .build();
    let plan = plan_statement(&s, 1, &file.statements[0]);
    let proposal = plan.candidates[0].proposal.as_ref().unwrap();
    assert_eq!(proposal.category_id, 7);
    assert_eq!(proposal.reason, Reason::FromFile);
    assert!(!proposal.sure);
    // "Maison" is not a category of this database.
    assert!(plan.candidates[1].proposal.is_none());
    assert!(plan.balance_points.is_empty());
    assert!(plan.candidates.iter().all(|c| c.row.currency == "EUR"));
}
