//! Import of a CSV statement (RUST/21-import.md): which rows are new, their proposed category,
//! the balance points to store. Pure functions over the snapshot.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use sha1::{Digest, Sha1};

use crate::categorize::{Categorizer, History, LabelIndex, Proposal, Reason};
use crate::csv_import::{BalanceMode, ParseOutput, ParsedRow, SkippedRow};
use crate::fingerprint::tx_fingerprint;
use crate::ids::{AccountId, TxId};
use crate::model::ImportBatch;
use crate::snapshot::Snapshot;
use crate::statement::Statement;
use crate::text::search_key;
use crate::{Date, Money};

/// SHA-1 of the file content (lower-case hex): a renamed file is still recognized.
pub fn file_sha1(bytes: &[u8]) -> String {
    let digest = Sha1::digest(bytes);
    let mut hex = String::with_capacity(40);
    for byte in digest.iter() {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

/// The import that already brought this file: same content, or (batches of the Kotlin app,
/// without content hash) same file name.
pub fn already_imported<'a>(
    s: &'a Snapshot,
    sha1: &str,
    file_name: &str,
) -> Option<&'a ImportBatch> {
    s.import_batches
        .iter()
        .find(|batch| match &batch.file_sha1 {
            Some(hash) => hash == sha1,
            None => batch.file_name.as_deref() == Some(file_name),
        })
}

/// A row of the file, ready to import.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportCandidate {
    pub row: ParsedRow,
    pub fingerprint: String,
    /// Already in the database (not imported again).
    pub duplicate: bool,
    /// Not the same transaction for sure (another label), but the database has one on the
    /// same account, date and amount that nothing else in the file matches: probably the same
    /// one, written differently (another statement format, OFX after CSV, bank sync). Left
    /// out by default; the user decides.
    pub probable_duplicate_of: Option<TxId>,
    /// Category proposed by a rule or by the history (RUST/18), for new rows.
    pub proposal: Option<Proposal>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportPlan {
    /// In the order of the file.
    pub candidates: Vec<ImportCandidate>,
    /// How the balances are read (`Auto` resolved).
    pub balance_mode: BalanceMode,
    pub balance_points: Vec<(Date, Money)>,
    pub skipped: Vec<SkippedRow>,
}

impl ImportPlan {
    pub fn new_count(&self) -> usize {
        self.candidates.iter().filter(|c| !c.duplicate).count()
    }

    pub fn duplicate_count(&self) -> usize {
        self.candidates.len() - self.new_count()
    }

    /// Currencies of the new rows other than `account_currency`, with how many rows have each
    /// (sorted by currency). They are kept in their currency and converted like the others, but
    /// a whole statement in another currency is likely the wrong account: the import screen
    /// says so.
    pub fn other_currencies(&self, account_currency: &str) -> Vec<(String, usize)> {
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        for candidate in self.candidates.iter().filter(|c| !c.duplicate) {
            if !candidate
                .row
                .currency
                .eq_ignore_ascii_case(account_currency)
            {
                *counts.entry(candidate.row.currency.as_str()).or_default() += 1;
            }
        }
        counts
            .into_iter()
            .map(|(currency, count)| (currency.to_string(), count))
            .collect()
    }

    /// Among the new rows, the probable duplicates.
    pub fn probable_duplicate_count(&self) -> usize {
        self.candidates
            .iter()
            .filter(|c| c.probable_duplicate_of.is_some())
            .count()
    }
}

/// A transaction already stored: id, fingerprint, bank id.
type Existing<'a> = (TxId, &'a str, Option<&'a str>);

/// What importing `output` into `account_id` would do.
///
/// Duplicates are counted occurrence by occurrence: if the file has the same transaction
/// twice and the database once, one of the two is new (the Kotlin app dropped both).
pub fn plan_import(
    s: &Snapshot,
    account_id: AccountId,
    output: &ParseOutput,
    mode: BalanceMode,
) -> ImportPlan {
    plan_with_tolerance(s, account_id, output, mode, 0)
}

/// `plan_import`, with probable duplicates looked for up to `tolerance_days` away (closest
/// date first).
fn plan_with_tolerance(
    s: &Snapshot,
    account_id: AccountId,
    output: &ParseOutput,
    mode: BalanceMode,
    tolerance_days: i64,
) -> ImportPlan {
    // Bank ids of the account (OFX FITID, Enable Banking entry_reference), with their amount.
    let known_ids: HashMap<&str, i64> = s
        .txs
        .all()
        .iter()
        .filter(|tx| tx.account_id == account_id)
        .filter_map(|tx| Some((tx.external_id.as_deref()?, tx.amount.cents())))
        .collect();
    // A bank id given twice in the file (a bank's mistake): only the first one keeps it (it is
    // unique per account in the database); the other is compared by its fingerprint. An id
    // already stored for another amount is another transaction (a bank reusing its ids): it is
    // dropped too.
    let mut seen_ids: HashSet<&str> = HashSet::new();
    // A row without currency (no column, no default in the format) is in the account's.
    let account_currency = s
        .account(account_id)
        .map_or(crate::fx::EUR, |account| account.currency.as_str());
    let rows: Vec<ParsedRow> = output
        .rows
        .iter()
        .map(|row| {
            let reused = |id: &str| known_ids.get(id).is_some_and(|&c| c != row.amount.cents());
            let mut row = match row.external_id.as_deref() {
                Some(id) if !seen_ids.insert(id) || reused(id) => ParsedRow {
                    external_id: None,
                    ..row.clone()
                },
                _ => row.clone(),
            };
            if row.currency.is_empty() {
                row.currency = account_currency.to_string();
            }
            row
        })
        .collect();
    let rows = &rows;
    // Transactions of the account over the dates of the file (plus the tolerance), by (date,
    // amount).
    let mut existing: HashMap<(Date, i64), Vec<Existing>> = HashMap::new();
    let days = |n: i64| jiff::Span::new().days(n);
    let first = rows.iter().map(|row| row.booking_date).min();
    let last = rows.iter().map(|row| row.booking_date).max();
    if let (Some(first), Some(last)) = (first, last) {
        let first = first.checked_sub(days(tolerance_days)).unwrap_or(first);
        let last = last.checked_add(days(tolerance_days)).unwrap_or(last);
        let end = last.tomorrow().unwrap_or(last);
        for tx in s.txs.range(first, end) {
            if tx.account_id == account_id {
                existing
                    .entry((tx.booking_date, tx.amount.cents()))
                    .or_default()
                    .push((tx.id, tx.fingerprint.as_str(), tx.external_id.as_deref()));
            }
        }
    }
    let fingerprints: Vec<String> = rows
        .iter()
        .map(|row| {
            tx_fingerprint(
                account_id,
                row.booking_date,
                row.amount,
                &row.currency,
                &row.description,
            )
        })
        .collect();

    // 1. Same bank id, or same fingerprint: the same transaction. Each one in the database
    //    matches one row.
    let duplicates: Vec<bool> = rows
        .iter()
        .zip(&fingerprints)
        .map(|(row, fingerprint)| {
            // Ids stored for another amount were dropped above: a known id is the same
            // transaction, whatever its date or label.
            let id = row.external_id.as_deref();
            let known_id = id.is_some_and(|id| known_ids.contains_key(id));
            let same_day = existing.get_mut(&(row.booking_date, row.amount.cents()));
            let position = same_day.as_ref().and_then(|txs| {
                txs.iter()
                    .position(|(_, f, e)| (known_id && *e == id) || f == fingerprint)
            });
            if let (Some(txs), Some(position)) = (same_day, position) {
                txs.remove(position);
                true
            } else {
                known_id
            }
        })
        .collect();
    // 2. The others: same amount as a transaction left over (another label), the same day or
    //    up to `tolerance_days` away, the closest first.
    let offsets: Vec<i64> = std::iter::once(0)
        .chain((1..=tolerance_days).flat_map(|n| [-n, n]))
        .collect();
    let probable: Vec<Option<TxId>> = rows
        .iter()
        .zip(&duplicates)
        .map(|(row, &duplicate)| {
            if duplicate {
                return None;
            }
            offsets.iter().find_map(|&offset| {
                let date = row.booking_date.checked_add(days(offset)).ok()?;
                existing
                    .get_mut(&(date, row.amount.cents()))
                    .filter(|txs| !txs.is_empty())
                    .map(|txs| txs.remove(0).0)
            })
        })
        .collect();

    let categorizer = Categorizer::new(&s.rules);
    let history = History::new(&LabelIndex::new(s));
    // A category named in the file, when one has this name (case and accents ignored).
    let from_file = |row: &ParsedRow| {
        let hint = search_key(row.category_hint.as_deref()?);
        let category = s.categories.iter().find(|c| search_key(&c.name) == hint)?;
        Some(Proposal {
            category_id: category.id,
            reason: Reason::FromFile,
            sure: false,
        })
    };
    let candidates = rows
        .iter()
        .zip(fingerprints)
        .zip(duplicates.into_iter().zip(probable))
        .map(|((row, fingerprint), (duplicate, probable_duplicate_of))| {
            let proposal = if duplicate {
                None
            } else {
                history
                    .propose(&categorizer, &row.description)
                    .or_else(|| from_file(row))
            };
            ImportCandidate {
                row: row.clone(),
                fingerprint,
                duplicate,
                probable_duplicate_of,
                proposal,
            }
        })
        .collect();
    let (balance_mode, balance_points) = balance_points(rows, mode);
    ImportPlan {
        candidates,
        balance_mode,
        balance_points,
        skipped: output.skipped.clone(),
    }
}

/// What importing one statement of an OFX or QIF file into `account_id` would do: as for a CSV,
/// with the statement's own balance (OFX `LEDGERBAL`; QIF has none). QIF has no currency: its
/// rows take the account's.
pub fn plan_statement(s: &Snapshot, account_id: AccountId, statement: &Statement) -> ImportPlan {
    let mut output = statement.output.clone();
    if statement.currency.is_none()
        && let Some(account) = s.account(account_id)
    {
        for row in &mut output.rows {
            row.currency = account.currency.clone();
        }
    }
    let mut plan = plan_import(s, account_id, &output, BalanceMode::LatestOnly);
    plan.balance_points = statement.ledger_balance.into_iter().collect();
    plan
}

/// What importing the transactions read through Enable Banking (RUST/27) would do: as for an OFX
/// statement, with probable duplicates looked for up to 3 days away (a CSV may have stored the
/// value date or a date taken from the label, the API gives the booking date).
pub fn plan_bank_statement(
    s: &Snapshot,
    account_id: AccountId,
    statement: &Statement,
) -> ImportPlan {
    let mut plan = plan_with_tolerance(
        s,
        account_id,
        &statement.output,
        BalanceMode::LatestOnly,
        crate::enable_banking::DATE_TOLERANCE_DAYS,
    );
    plan.balance_points = statement.ledger_balance.into_iter().collect();
    plan
}

/// A balance given by the bank compared with what the transactions give.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BalanceGap {
    /// Date of the previous balance the transactions are added to.
    pub since: Date,
    /// Previous balance + the transactions booked after it, up to the new balance's date.
    pub expected: Money,
    /// New balance - expected (zero: consistent).
    pub gap: Money,
}

/// Compares a balance read from the bank (statement, CSV, Enable Banking) with the previous
/// balance of the account plus the transactions booked after it, up to the balance's date
/// (`new_rows`: those about to be imported). Only informative: the balance given by the bank
/// stays the truth (the balances of an account are its balance points, never a sum of its
/// transactions), and a gap often only means that some transactions were not imported. None
/// without an earlier balance, or when a transaction is in another currency than the account.
pub fn balance_gap<'a>(
    s: &Snapshot,
    account_id: AccountId,
    balance: (Date, Money),
    new_rows: impl IntoIterator<Item = &'a ParsedRow>,
) -> Option<BalanceGap> {
    let (date, amount) = balance;
    let currency = &s.account(account_id)?.currency;
    let previous = s
        .balances_of(account_id)
        .iter()
        .rev()
        .find(|point| point.date < date)?;
    let after = |day: Date| day > previous.date && day <= date;
    let mut expected = previous.amount;
    let stored = s
        .txs
        .range(previous.date, crate::dates::add_days(date, 1))
        .iter()
        .filter(|tx| tx.account_id == account_id && after(tx.booking_date))
        .map(|tx| (&tx.currency, tx.amount));
    let new = new_rows
        .into_iter()
        .filter(|row| after(row.booking_date))
        .map(|row| (&row.currency, row.amount));
    for (tx_currency, tx_amount) in stored.chain(new) {
        if tx_currency != currency {
            return None;
        }
        expected += tx_amount;
    }
    Some(BalanceGap {
        since: previous.date,
        expected,
        gap: amount - expected,
    })
}

/// Balance points to store for a file, and the mode actually used (`Auto` resolved).
///
/// - `Auto`: `LatestOnly` when every balance is the same over at least 2 dates (the balance
///   at the export date, written on every row: Boursobank), `PerRow` otherwise;
/// - `LatestOnly`: one point, at the latest booking date;
/// - `PerRow`: one point per date, the end-of-day balance: for a file sorted from the most
///   recent row, the first row of each date; otherwise the last one.
pub fn balance_points(rows: &[ParsedRow], mode: BalanceMode) -> (BalanceMode, Vec<(Date, Money)>) {
    let with_balance: Vec<(Date, Money)> = rows
        .iter()
        .filter_map(|row| row.balance.map(|balance| (row.booking_date, balance)))
        .collect();
    let Some(&(first_date, first_balance)) = with_balance.first() else {
        return (resolve_empty(mode), Vec::new());
    };
    let mode = match mode {
        BalanceMode::Auto => {
            let same_balance = with_balance.iter().all(|(_, b)| *b == first_balance);
            let several_dates = with_balance.iter().any(|(d, _)| *d != first_date);
            if same_balance && several_dates {
                BalanceMode::LatestOnly
            } else {
                BalanceMode::PerRow
            }
        }
        other => other,
    };
    let points = match mode {
        BalanceMode::LatestOnly => {
            let latest = with_balance
                .iter()
                .map(|(date, _)| *date)
                .max()
                .expect("not empty");
            let balance = with_balance
                .iter()
                .rev()
                .find(|(date, _)| *date == latest)
                .map(|(_, b)| *b)
                .expect("not empty");
            vec![(latest, balance)]
        }
        _ => {
            let newest_first = first_date > with_balance.last().expect("not empty").0;
            let mut per_date: Vec<(Date, Money)> = Vec::new();
            for &(date, balance) in &with_balance {
                match per_date.iter_mut().find(|(d, _)| *d == date) {
                    // Oldest first: the last row of the day is its closing balance.
                    Some(point) if !newest_first => point.1 = balance,
                    Some(_) => {}
                    None => per_date.push((date, balance)),
                }
            }
            per_date.sort_by_key(|(date, _)| *date);
            per_date
        }
    };
    (mode, points)
}

fn resolve_empty(mode: BalanceMode) -> BalanceMode {
    match mode {
        BalanceMode::Auto => BalanceMode::PerRow,
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;
    use crate::categorize::Reason;
    use crate::model::{AccountType, MatchType};
    use crate::test_support::SnapshotBuilder;

    #[test]
    fn balance_gap_is_only_informative() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, AccountType::Checking)
            .balance(1, date(2025, 3, 1), 100_000)
            .tx(1, date(2025, 3, 1), -5_000, None)
            .tx(1, date(2025, 3, 4), -2_000, None)
            .tx(1, date(2025, 3, 12), -9_999, None)
            .build();
        let new = [row(6, 30_000, "Salaire", None)];
        // 1 000 - 20 + 300 (the transaction of the 1st is in the previous balance).
        let gap = balance_gap(&s, 1, (date(2025, 3, 10), Money::from_cents(128_000)), &new);
        assert_eq!(
            gap,
            Some(BalanceGap {
                since: date(2025, 3, 1),
                expected: Money::from_cents(128_000),
                gap: Money::ZERO,
            })
        );
        // A transaction missing: 15 € more at the bank.
        let gap = balance_gap(&s, 1, (date(2025, 3, 10), Money::from_cents(129_500)), &new);
        assert_eq!(gap.map(|g| g.gap), Some(Money::from_cents(1_500)));
        // No earlier balance: nothing to compare with.
        assert_eq!(
            balance_gap(&s, 1, (date(2025, 3, 1), Money::ZERO), &new),
            None
        );
    }

    fn row(day: i8, amount: i64, label: &str, balance: Option<i64>) -> ParsedRow {
        ParsedRow {
            line: 1,
            booking_date: date(2025, 3, day),
            value_date: None,
            description: label.to_string(),
            currency: "EUR".to_string(),
            amount: Money::from_cents(amount),
            balance: balance.map(Money::from_cents),
            operation_type: None,
            external_id: None,
            raw_description: None,
            category_hint: None,
        }
    }

    fn output(rows: Vec<ParsedRow>) -> ParseOutput {
        ParseOutput {
            encoding: "UTF-8",
            header: None,
            rows,
            skipped: Vec::new(),
        }
    }

    /// A database holding `count` times the transaction "A" of 2025-03-`day` on `account`.
    fn with_a(account: AccountId, day: i8, count: usize) -> Snapshot {
        let mut builder = SnapshotBuilder::new();
        for _ in 0..count {
            builder = builder.tx_desc(account, date(2025, 3, day), -1250, None, "A");
        }
        builder.build()
    }

    fn new_rows(s: &Snapshot, rows: Vec<ParsedRow>) -> usize {
        plan_import(s, 1, &output(rows), BalanceMode::Auto).new_count()
    }

    #[test]
    fn rows_without_currency_take_the_account_one() {
        let s = SnapshotBuilder::new()
            .owner(1, "Alex")
            .account(1, 1, crate::model::AccountType::Checking)
            .account_currency(1, "USD")
            .build();
        let plan = plan_import(
            &s,
            1,
            &output(vec![ParsedRow {
                currency: String::new(),
                ..row(10, -1_000, "Coffee", None)
            }]),
            BalanceMode::Auto,
        );
        assert_eq!(plan.candidates[0].row.currency, "USD");
        assert!(plan.other_currencies("USD").is_empty());
    }

    #[test]
    fn rows_in_another_currency_than_the_account() {
        let s = with_a(1, 14, 1);
        let in_usd = |day, amount| ParsedRow {
            currency: "USD".to_string(),
            ..row(day, amount, "Shop", None)
        };
        let plan = plan_import(
            &s,
            1,
            &output(vec![
                row(10, -100, "Bakery", None),
                in_usd(11, -200),
                in_usd(12, -300),
                ParsedRow {
                    currency: "GBP".to_string(),
                    ..row(13, -400, "Pub", None)
                },
            ]),
            BalanceMode::Auto,
        );
        assert_eq!(
            plan.other_currencies("EUR"),
            [("GBP".to_string(), 1), ("USD".to_string(), 2)]
        );
        assert_eq!(
            plan.other_currencies("usd"),
            [("EUR".to_string(), 1), ("GBP".to_string(), 1)]
        );
    }

    #[test]
    fn an_id_reused_for_another_amount_is_another_transaction() {
        // The database has "A" (-12.50), bank id "X1".
        let s = SnapshotBuilder::new()
            .tx_desc(1, date(2025, 3, 14), -1250, None, "A")
            .with_external_id("X1")
            .build();
        let with_id = |day, amount, label: &str| ParsedRow {
            external_id: Some("X1".to_string()),
            ..row(day, amount, label, None)
        };
        // Same id, same amount, another label and date: the same transaction.
        let plan = plan_import(
            &s,
            1,
            &output(vec![with_id(16, -1250, "A bis")]),
            BalanceMode::Auto,
        );
        assert!(plan.candidates[0].duplicate);
        // Same id, another amount: a bank reusing its ids. New, and without the id (unique
        // per account in the database).
        let plan = plan_import(
            &s,
            1,
            &output(vec![with_id(20, -999, "B")]),
            BalanceMode::Auto,
        );
        assert!(!plan.candidates[0].duplicate);
        assert_eq!(plan.candidates[0].row.external_id, None);
    }

    #[test]
    fn bank_statements_find_probable_duplicates_a_few_days_away() {
        // "A" stored on the 14th (a CSV took the date from the label); the API says the 16th.
        let s = with_a(1, 14, 1);
        let statement = |day| Statement {
            account_number: None,
            account_name: None,
            currency: None,
            period: None,
            ledger_balance: Some((date(2025, 3, 20), Money::from_cents(100))),
            output: output(vec![row(day, -1250, "CARREFOUR", None)]),
            split_count: 0,
        };
        let plan = plan_bank_statement(&s, 1, &statement(16));
        assert!(plan.candidates[0].probable_duplicate_of.is_some());
        assert_eq!(
            plan.balance_points,
            [(date(2025, 3, 20), Money::from_cents(100))]
        );
        // 4 days away: new.
        let plan = plan_bank_statement(&s, 1, &statement(18));
        assert!(plan.candidates[0].probable_duplicate_of.is_none());
        // A file keeps the exact day.
        let plan = plan_import(&s, 1, &statement(16).output, BalanceMode::Auto);
        assert!(plan.candidates[0].probable_duplicate_of.is_none());
    }

    #[test]
    fn probable_duplicates_same_day_and_amount_other_label() {
        // The database has "A" (-12.50 on the 14th), imported from another format.
        let s = with_a(1, 14, 1);
        let plan = plan_import(
            &s,
            1,
            &output(vec![
                row(14, -1250, "CB A 14/03", None), // same day and amount: probable
                row(14, -1250, "CB A 14/03", None), // nothing left in the database: new
                row(15, -1250, "CB A 15/03", None), // another day: new
                row(14, -999, "B", None),           // another amount: new
            ]),
            BalanceMode::Auto,
        );
        let probable: Vec<bool> = plan
            .candidates
            .iter()
            .map(|c| c.probable_duplicate_of.is_some())
            .collect();
        assert_eq!(probable, [true, false, false, false]);
        assert_eq!(plan.new_count(), 4);
        assert_eq!(plan.probable_duplicate_count(), 1);
        assert_eq!(
            plan.candidates[0].probable_duplicate_of,
            Some(s.txs.all()[0].id)
        );
        // On another account: nothing.
        let plan = plan_import(
            &s,
            2,
            &output(vec![row(14, -1250, "X", None)]),
            BalanceMode::Auto,
        );
        assert_eq!(plan.probable_duplicate_count(), 0);
    }

    #[test]
    fn a_sure_duplicate_is_matched_before_a_probable_one() {
        // The database has "A" and "B", same day and amount. The file has "X" then "A":
        // "A" is the same as "A", so "X" can only be "B".
        let s = SnapshotBuilder::new()
            .tx_desc(1, date(2025, 3, 14), -1250, None, "A")
            .tx_desc(1, date(2025, 3, 14), -1250, None, "B")
            .build();
        let plan = plan_import(
            &s,
            1,
            &output(vec![row(14, -1250, "X", None), row(14, -1250, "A", None)]),
            BalanceMode::Auto,
        );
        assert!(plan.candidates[1].duplicate);
        let b = s
            .txs
            .all()
            .iter()
            .find(|tx| tx.description == "B")
            .unwrap()
            .id;
        assert_eq!(plan.candidates[0].probable_duplicate_of, Some(b));
    }

    #[test]
    fn duplicates_are_counted() {
        let twice = || vec![row(14, -1250, "A", None), row(14, -1250, "A", None)];
        assert_eq!(new_rows(&with_a(1, 14, 0), twice()), 2);
        assert_eq!(new_rows(&with_a(1, 14, 1), twice()), 1);
        assert_eq!(new_rows(&with_a(1, 14, 2), twice()), 0);
        // Outside the dates of the file.
        assert_eq!(
            new_rows(&with_a(1, 10, 1), vec![row(14, -1250, "A", None)]),
            1
        );
        // On another account.
        assert_eq!(
            new_rows(&with_a(2, 14, 1), vec![row(14, -1250, "A", None)]),
            1
        );
    }

    #[test]
    fn plan_fingerprints_and_proposals() {
        let s = SnapshotBuilder::new()
            .category(5, "Courses")
            .rule(1, 5, "CARREFOUR", MatchType::Contains)
            .build();
        let plan = plan_import(
            &s,
            3,
            &output(vec![
                row(14, -1250, "CB CARREFOUR 13/03", None),
                row(15, 100, "VIR", None),
            ]),
            BalanceMode::Auto,
        );
        let first = &plan.candidates[0];
        assert_eq!(
            first.fingerprint,
            tx_fingerprint(
                3,
                date(2025, 3, 14),
                Money::from_cents(-1250),
                "EUR",
                "CB CARREFOUR 13/03"
            )
        );
        let proposal = first.proposal.as_ref().unwrap();
        assert_eq!(proposal.category_id, 5);
        assert!(matches!(proposal.reason, Reason::Rule { rule_id: 1 }));
        assert!(plan.candidates[1].proposal.is_none());
    }

    #[test]
    fn balance_points_modes() {
        // Same balance on 3 dates: the export-date balance, once.
        let same = vec![
            row(14, 1, "a", Some(500)),
            row(13, 1, "b", Some(500)),
            row(12, 1, "c", Some(500)),
        ];
        assert_eq!(
            balance_points(&same, BalanceMode::Auto),
            (
                BalanceMode::LatestOnly,
                vec![(date(2025, 3, 14), Money::from_cents(500))]
            )
        );
        // Newest first: the first row of each date closes the day.
        let newest_first = vec![
            row(14, 1, "a", Some(300)),
            row(14, 1, "b", Some(200)),
            row(13, 1, "c", Some(100)),
        ];
        assert_eq!(
            balance_points(&newest_first, BalanceMode::Auto),
            (
                BalanceMode::PerRow,
                vec![
                    (date(2025, 3, 13), Money::from_cents(100)),
                    (date(2025, 3, 14), Money::from_cents(300)),
                ]
            )
        );
        // Oldest first: the last row of each date.
        let oldest_first = vec![
            row(13, 1, "c", Some(100)),
            row(14, 1, "b", Some(200)),
            row(14, 1, "a", Some(300)),
        ];
        assert_eq!(
            balance_points(&oldest_first, BalanceMode::PerRow).1,
            vec![
                (date(2025, 3, 13), Money::from_cents(100)),
                (date(2025, 3, 14), Money::from_cents(300)),
            ]
        );
        // Forced latest only.
        assert_eq!(
            balance_points(&oldest_first, BalanceMode::LatestOnly).1,
            vec![(date(2025, 3, 14), Money::from_cents(300))]
        );
        // No balance cell.
        let none = vec![row(14, 1, "a", None)];
        assert_eq!(balance_points(&none, BalanceMode::Auto).1, Vec::new());
        // One date only, same balance: per row.
        let one_day = vec![row(14, 1, "a", Some(5)), row(14, 1, "b", Some(5))];
        assert_eq!(
            balance_points(&one_day, BalanceMode::Auto).0,
            BalanceMode::PerRow
        );
    }

    #[test]
    fn already_imported_by_content_or_legacy_name() {
        let s = SnapshotBuilder::new()
            .import_batch(1, Some("abc"), Some("releve.csv"))
            .import_batch(2, None, Some("ancien.csv"))
            .build();
        assert_eq!(
            already_imported(&s, "abc", "renamed.csv").map(|b| b.id),
            Some(1)
        );
        assert_eq!(
            already_imported(&s, "zzz", "releve.csv").map(|b| b.id),
            None
        );
        assert_eq!(
            already_imported(&s, "zzz", "ancien.csv").map(|b| b.id),
            Some(2)
        );
        assert_eq!(
            file_sha1(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }
}
