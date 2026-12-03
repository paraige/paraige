//! Table `tx`: bank transactions.

use anyhow::Context as _;
use paraige_core::ids::{CategoryId, ImportBatchId, TxId};
use paraige_core::model::{NewTx, Tx};
use paraige_core::{Timestamp, text};
use rusqlite::{Connection, params};

use crate::convert::{date_to_sql, get_date, get_money, get_opt_date, get_ts, ts_to_sql};

/// Every transaction, in storage order (`Snapshot` sorts them): reading in index order would
/// cost one random lookup per row (1M rows: 1.3 s instead of 0.36 s). `search_key` is computed here.
pub fn list_all(conn: &Connection) -> anyhow::Result<Vec<Tx>> {
    let mut statement = conn.prepare(
        "SELECT id, bank_account_id, booking_date, value_date, amount_cents, currency_code,
                category_id, description, raw_description, external_id, fingerprint,
                import_batch_id, created_at
         FROM tx",
    )?;
    let rows = statement.query_map([], |row| {
        let description: String = row.get(7)?;
        Ok(Tx {
            id: row.get(0)?,
            account_id: row.get(1)?,
            booking_date: get_date(row, 2)?,
            value_date: get_opt_date(row, 3)?,
            amount: get_money(row, 4)?,
            currency: row.get(5)?,
            category_id: row.get(6)?,
            search_key: text::search_key(&description),
            description,
            raw_description: row.get(8)?,
            external_id: row.get(9)?,
            fingerprint: row.get(10)?,
            import_batch_id: row.get(11)?,
            created_at: get_ts(row, 12)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading transactions")
}

/// Inserts transactions; returns how many were inserted.
pub fn insert_many(conn: &Connection, txs: &[NewTx]) -> anyhow::Result<usize> {
    let created_at = ts_to_sql(Timestamp::now());
    let mut statement = conn.prepare_cached(
        "INSERT INTO tx (bank_account_id, booking_date, value_date, amount_cents, currency_code,
                         category_id, description, raw_description, external_id, fingerprint,
                         import_batch_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for tx in txs {
        statement.execute(params![
            tx.account_id,
            date_to_sql(tx.booking_date),
            tx.value_date.map(date_to_sql),
            tx.amount.cents(),
            tx.currency,
            tx.category_id,
            tx.description,
            tx.raw_description,
            tx.external_id,
            tx.fingerprint,
            tx.import_batch_id,
            created_at,
        ])?;
    }
    Ok(txs.len())
}

/// Sets (or clears, with `None`) the category of transactions; returns how many changed.
pub fn set_category(
    conn: &Connection,
    tx_ids: &[TxId],
    category_id: Option<CategoryId>,
) -> anyhow::Result<usize> {
    let mut statement = conn.prepare_cached("UPDATE tx SET category_id = ?2 WHERE id = ?1")?;
    let mut changed = 0;
    for tx_id in tx_ids {
        changed += statement.execute(params![tx_id, category_id])?;
    }
    Ok(changed)
}

/// Deletes the transactions of an import (undo); returns how many were deleted.
pub fn delete_by_batch(conn: &Connection, batch_id: ImportBatchId) -> anyhow::Result<usize> {
    Ok(conn.execute("DELETE FROM tx WHERE import_batch_id = ?1", [batch_id])?)
}
