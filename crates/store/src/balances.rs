//! Table `bank_account_balance`: balance of an account at the end of a day.

use anyhow::Context as _;
use paraige_core::ids::AccountId;
use paraige_core::model::{BalancePoint, BalanceSource};
use paraige_core::{Date, Timestamp};
use rusqlite::{Connection, params};

use crate::convert::{date_to_sql, get_code, get_date, get_money, ts_to_sql};

/// Every balance, sorted by account then date.
pub fn list_all(conn: &Connection) -> anyhow::Result<Vec<BalancePoint>> {
    let mut statement = conn.prepare(
        "SELECT bank_account_id, as_of_date, amount_cents, source, import_batch_id
         FROM bank_account_balance ORDER BY bank_account_id, as_of_date",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(BalancePoint {
            account_id: row.get(0)?,
            date: get_date(row, 1)?,
            amount: get_money(row, 2)?,
            source: get_code(row, 3, BalanceSource::from_code)?,
            import_batch_id: row.get(4)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading balances")
}

/// Inserts the balance, or replaces the one of the same account and date.
pub fn upsert(conn: &Connection, balance: &BalancePoint) -> anyhow::Result<()> {
    conn.prepare_cached(
        "INSERT INTO bank_account_balance
             (bank_account_id, as_of_date, amount_cents, source, import_batch_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (bank_account_id, as_of_date) DO UPDATE
         SET amount_cents = excluded.amount_cents,
             source = excluded.source,
             import_batch_id = excluded.import_batch_id",
    )?
    .execute(params![
        balance.account_id,
        date_to_sql(balance.date),
        balance.amount.cents(),
        balance.source.code(),
        balance.import_batch_id,
        ts_to_sql(Timestamp::now()),
    ])?;
    Ok(())
}

pub fn delete(conn: &Connection, account_id: AccountId, date: Date) -> anyhow::Result<()> {
    delete_many(conn, account_id, &[date]).map(|_| ())
}

/// Returns the number of deleted balances.
pub fn delete_many(
    conn: &Connection,
    account_id: AccountId,
    dates: &[Date],
) -> anyhow::Result<usize> {
    let mut statement = conn.prepare_cached(
        "DELETE FROM bank_account_balance WHERE bank_account_id = ?1 AND as_of_date = ?2",
    )?;
    let mut deleted = 0;
    for date in dates {
        deleted += statement.execute(params![account_id, date_to_sql(*date)])?;
    }
    Ok(deleted)
}
