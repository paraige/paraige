//! Table `bank_csv_format`: CSV formats of each bank (JSON definition, RUST/19).

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::{BankId, CsvFormatRowId};
use paraige_core::model::CsvFormatRecord;
use rusqlite::{Connection, params};

use crate::convert::{bool_to_sql, get_bool, get_ts, ts_to_sql};
use crate::db::expect_one_row;

/// All formats, sorted by bank then format id.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<CsvFormatRecord>> {
    let mut statement = conn.prepare(
        "SELECT id, bank_id, format_id, definition, enabled, updated_at
         FROM bank_csv_format ORDER BY bank_id, format_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(CsvFormatRecord {
            id: row.get(0)?,
            bank_id: row.get(1)?,
            format_id: row.get(2)?,
            definition_json: row.get(3)?,
            enabled: get_bool(row, 4)?,
            updated_at: get_ts(row, 5)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading CSV formats")
}

/// New format, enabled.
pub fn insert(
    conn: &Connection,
    bank_id: BankId,
    format_id: &str,
    definition_json: &str,
) -> anyhow::Result<CsvFormatRowId> {
    conn.execute(
        "INSERT INTO bank_csv_format (bank_id, format_id, definition, enabled, updated_at)
         VALUES (?1, ?2, ?3, 1, ?4)",
        params![
            bank_id,
            format_id,
            definition_json,
            ts_to_sql(Timestamp::now())
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn update(conn: &Connection, format: &CsvFormatRecord) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE bank_csv_format
         SET bank_id = ?2, format_id = ?3, definition = ?4, enabled = ?5, updated_at = ?6
         WHERE id = ?1",
        params![
            format.id,
            format.bank_id,
            format.format_id,
            format.definition_json,
            bool_to_sql(format.enabled),
            ts_to_sql(Timestamp::now()),
        ],
    )?;
    expect_one_row(changed, "CSV format", format.id)
}

pub fn set_enabled(conn: &Connection, id: CsvFormatRowId, enabled: bool) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE bank_csv_format SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, bool_to_sql(enabled), ts_to_sql(Timestamp::now())],
    )?;
    expect_one_row(changed, "CSV format", id)
}

pub fn delete(conn: &Connection, id: CsvFormatRowId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM bank_csv_format WHERE id = ?1", [id])?;
    expect_one_row(changed, "CSV format", id)
}
