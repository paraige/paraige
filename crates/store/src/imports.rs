//! Table `tx_import_batch`: one row per import, for traceability and undo.

use anyhow::Context as _;
use paraige_core::ids::ImportBatchId;
use paraige_core::model::{BalanceSource, ImportBatch, NewImportBatch, NewTx};
use paraige_core::{Date, Money, Timestamp};
use rusqlite::{Connection, params};

use crate::convert::{get_ts, ts_to_sql};
use crate::db::expect_one_row;

/// All imports, most recent first.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<ImportBatch>> {
    let mut statement = conn.prepare(
        "SELECT id, source, format_id, file_name, file_sha1, bank_account_id, tx_count, imported_at
         FROM tx_import_batch ORDER BY imported_at DESC, id DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(ImportBatch {
            id: row.get(0)?,
            source: row.get(1)?,
            format_id: row.get(2)?,
            file_name: row.get(3)?,
            file_sha1: row.get(4)?,
            account_id: row.get(5)?,
            tx_count: row.get(6)?,
            imported_at: get_ts(row, 7)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading imports")
}

pub fn insert(conn: &Connection, batch: &NewImportBatch) -> anyhow::Result<ImportBatchId> {
    conn.execute(
        "INSERT INTO tx_import_batch
             (source, format_id, file_name, file_sha1, bank_account_id, tx_count, imported_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            batch.source,
            batch.format_id,
            batch.file_name,
            batch.file_sha1,
            batch.account_id,
            batch.tx_count,
            ts_to_sql(Timestamp::now()),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Refused (foreign key) while transactions still reference the import.
pub fn delete(conn: &Connection, id: ImportBatchId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM tx_import_batch WHERE id = ?1", [id])?;
    expect_one_row(changed, "import", id)
}

/// Imports a file in one go (call it inside `Db::write`): the batch, its transactions (linked
/// to it), its balances (same source as the batch: "csv", "ofx" or "qif"). A balance already stored for the same date is kept:
/// undoing the import must give back exactly the previous state. Returns the batch id and the
/// number of transactions.
pub fn commit_import(
    conn: &Connection,
    batch: &NewImportBatch,
    txs: &[NewTx],
    balances: &[(Date, Money)],
) -> anyhow::Result<(ImportBatchId, usize)> {
    let batch_id = insert(conn, batch)?;
    let linked: Vec<NewTx> = txs
        .iter()
        .map(|tx| NewTx {
            import_batch_id: Some(batch_id),
            ..tx.clone()
        })
        .collect();
    let count = crate::txs::insert_many(conn, &linked)?;
    if let Some(account_id) = batch.account_id {
        let mut statement = conn.prepare_cached(
            "INSERT INTO bank_account_balance
                 (bank_account_id, as_of_date, amount_cents, source, import_batch_id, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (bank_account_id, as_of_date) DO NOTHING",
        )?;
        let created_at = ts_to_sql(Timestamp::now());
        for &(date, amount) in balances {
            statement.execute(params![
                account_id,
                crate::convert::date_to_sql(date),
                amount.cents(),
                BalanceSource::from_code(&batch.source)
                    .unwrap_or(BalanceSource::Csv)
                    .code(),
                batch_id,
                created_at,
            ])?;
        }
    }
    conn.execute(
        "UPDATE tx_import_batch SET tx_count = ?2 WHERE id = ?1",
        params![batch_id, count as i64],
    )?;
    Ok((batch_id, count))
}

/// Undoes an import (call it inside `Db::write`): its transactions (holiday links follow),
/// the balances it wrote that were not replaced since, the batch. Returns the number of
/// deleted transactions.
pub fn undo_import(conn: &Connection, batch_id: ImportBatchId) -> anyhow::Result<usize> {
    let deleted = crate::txs::delete_by_batch(conn, batch_id)?;
    conn.execute(
        "DELETE FROM bank_account_balance WHERE import_batch_id = ?1",
        [batch_id],
    )?;
    delete(conn, batch_id)?;
    Ok(deleted)
}
