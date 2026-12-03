//! Table `owner`.

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::OwnerId;
use paraige_core::model::Owner;
use rusqlite::{Connection, params};

use crate::convert::{get_ts, ts_to_sql};
use crate::db::expect_one_row;

/// All owners, sorted by name.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<Owner>> {
    let mut statement = conn.prepare(
        "SELECT id, display_name, created_at FROM owner ORDER BY display_name COLLATE NOCASE, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Owner {
            id: row.get(0)?,
            display_name: row.get(1)?,
            created_at: get_ts(row, 2)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading owners")
}

pub fn insert(conn: &Connection, display_name: &str) -> anyhow::Result<OwnerId> {
    conn.execute(
        "INSERT INTO owner (display_name, created_at) VALUES (?1, ?2)",
        params![display_name, ts_to_sql(Timestamp::now())],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn rename(conn: &Connection, id: OwnerId, display_name: &str) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE owner SET display_name = ?2 WHERE id = ?1",
        params![id, display_name],
    )?;
    expect_one_row(changed, "owner", id)
}

/// Refused (foreign key) while the owner holds a share of an account, a loan or a trade.
pub fn delete(conn: &Connection, id: OwnerId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM owner WHERE id = ?1", [id])?;
    expect_one_row(changed, "owner", id)
}
