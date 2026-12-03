//! Table `asset_fetch_status`: result of the last automatic price update of each asset.

use anyhow::Context as _;
use paraige_core::model::FetchStatus;
use rusqlite::{Connection, params};

use crate::convert::{get_opt_ts, get_ts, ts_to_sql};

pub fn list(conn: &Connection) -> anyhow::Result<Vec<FetchStatus>> {
    let mut statement = conn.prepare(
        "SELECT asset_id, last_attempt_at, last_ok_at, last_error FROM asset_fetch_status",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(FetchStatus {
            asset_id: row.get(0)?,
            last_attempt_at: get_ts(row, 1)?,
            last_ok_at: get_opt_ts(row, 2)?,
            last_error: row.get(3)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading fetch statuses")
}

/// Inserts or replaces the status of each asset.
pub fn upsert_many(conn: &Connection, statuses: &[FetchStatus]) -> anyhow::Result<()> {
    let mut statement = conn.prepare_cached(
        "INSERT INTO asset_fetch_status (asset_id, last_attempt_at, last_ok_at, last_error)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (asset_id) DO UPDATE SET last_attempt_at = excluded.last_attempt_at,
             last_ok_at = excluded.last_ok_at, last_error = excluded.last_error",
    )?;
    for status in statuses {
        statement.execute(params![
            status.asset_id,
            ts_to_sql(status.last_attempt_at),
            status.last_ok_at.map(ts_to_sql),
            status.last_error,
        ])?;
    }
    Ok(())
}
