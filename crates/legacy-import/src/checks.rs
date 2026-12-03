//! Checks run on the SQLite copy before committing it. Any integrity problem aborts the import.
//! The report shows counts, ids and account names, never transaction labels nor amounts.

use anyhow::bail;
use paraige_core::fingerprint::tx_fingerprint;
use paraige_core::model::BalancePoint;
use postgres::Transaction as PgTransaction;
use rusqlite::Connection;

use crate::copy::Copied;
use crate::legacy::{cents, identical_runs};
use crate::pg::{opt_text, select};

/// A run of at least this many identical balances is reported as suspicious.
const SUSPICIOUS_RUN: usize = 5;

/// Runs every check; returns the report lines.
pub fn run(
    pg: &mut PgTransaction,
    sqlite: &Connection,
    copied: &Copied,
) -> anyhow::Result<Vec<String>> {
    let mut report = Vec::new();
    check_integrity(sqlite)?;
    report.push("integrity: ok (integrity_check, foreign_key_check)".to_string());

    report.push(String::new());
    report.push(format!(
        "{:<22} {:>10} {:>10}  notes",
        "table", "postgres", "sqlite"
    ));
    for table in &copied.tables {
        let stored: i64 = sqlite.query_row(
            &format!("SELECT COUNT(*) FROM {}", table.table),
            [],
            |row| row.get(0),
        )?;
        if stored as usize != table.sqlite {
            bail!(
                "{}: {} rows written but {stored} found",
                table.table,
                table.sqlite
            );
        }
        report.push(format!(
            "{:<22} {:>10} {:>10}  {}",
            table.table,
            table.postgres,
            table.sqlite,
            table.note.as_deref().unwrap_or("")
        ));
    }

    report.push(String::new());
    for (table, pg_column, sqlite_column) in [
        ("tx", "amount", "amount_cents"),
        ("bank_account_balance", "amount", "amount_cents"),
    ] {
        compare_sums(pg, sqlite, table, pg_column, sqlite_column)?;
        report.push(format!("sum of {table} amounts: identical"));
    }

    let mismatches = fingerprint_mismatches(sqlite)?;
    report.push(format!(
        "fingerprints recomputed: {} different (expected 1){}",
        mismatches.len(),
        if mismatches.is_empty() {
            String::new()
        } else {
            format!(", transaction ids: {mismatches:?}")
        }
    ));

    let runs = suspicious_balances(sqlite)?;
    if runs.is_empty() {
        report.push("balances: no suspicious run of identical amounts".to_string());
    } else {
        report.push(format!(
            "balances: runs of {SUSPICIOUS_RUN}+ identical amounts (Kotlin import bug?), to check in Admin › Accounts:"
        ));
        report.extend(runs.into_iter().map(|run| format!("  - {run}")));
    }

    if !copied.notes.is_empty() {
        report.push(String::new());
        report.extend(copied.notes.iter().map(|note| format!("note: {note}")));
    }
    Ok(report)
}

fn check_integrity(sqlite: &Connection) -> anyhow::Result<()> {
    let integrity: String = sqlite.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        bail!("integrity_check failed: {integrity}");
    }
    let mut statement = sqlite.prepare("PRAGMA foreign_key_check")?;
    let broken: Vec<String> = statement
        .query_map([], |row| {
            Ok(format!(
                "{} row {}",
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?
            ))
        })?
        .collect::<Result<_, _>>()?;
    if !broken.is_empty() {
        bail!("broken foreign keys: {}", broken.join(", "));
    }
    Ok(())
}

/// PostgreSQL `sum(amount)` × 100 must equal SQLite `sum(amount_cents)`.
fn compare_sums(
    pg: &mut PgTransaction,
    sqlite: &Connection,
    table: &str,
    pg_column: &str,
    sqlite_column: &str,
) -> anyhow::Result<()> {
    let rows = select(
        pg,
        &format!("SELECT coalesce(sum({pg_column}), 0)::text FROM {table}"),
    )?;
    let pg_sum = cents(&opt_text(&rows[0], 0)?.unwrap_or_default())?
        .0
        .cents();
    let sqlite_sum: i64 = sqlite.query_row(
        &format!("SELECT coalesce(sum({sqlite_column}), 0) FROM {table}"),
        [],
        |row| row.get(0),
    )?;
    if pg_sum != sqlite_sum {
        bail!("sum of {table} differs between PostgreSQL and SQLite");
    }
    Ok(())
}

/// Ids of the transactions whose stored fingerprint differs from the recomputed one.
fn fingerprint_mismatches(sqlite: &Connection) -> anyhow::Result<Vec<i64>> {
    let txs = paraige_store::txs::list_all(sqlite)?;
    let mut ids: Vec<i64> = txs
        .iter()
        .filter(|tx| {
            tx.fingerprint
                != tx_fingerprint(
                    tx.account_id,
                    tx.booking_date,
                    tx.amount,
                    &tx.currency,
                    &tx.description,
                )
        })
        .map(|tx| tx.id)
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

/// "Account name (#id): 2024-01-02 → 2024-01-09, 6 points".
fn suspicious_balances(sqlite: &Connection) -> anyhow::Result<Vec<String>> {
    let accounts = paraige_store::accounts::list(sqlite)?;
    let balances = paraige_store::balances::list_all(sqlite)?;
    let mut lines = Vec::new();
    for account in &accounts {
        let points: Vec<_> = balances
            .iter()
            .filter(|balance: &&BalancePoint| balance.account_id == account.id)
            .map(|balance| (balance.date, balance.amount.cents()))
            .collect();
        for run in identical_runs(&points, SUSPICIOUS_RUN) {
            lines.push(format!(
                "{} (#{}): {} → {}, {} points",
                account.name, account.id, run.from, run.to, run.points
            ));
        }
    }
    Ok(lines)
}
