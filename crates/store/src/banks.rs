//! Table `bank`.

use anyhow::Context as _;
use paraige_core::ids::BankId;
use paraige_core::model::Bank;
use rusqlite::{Connection, params};

use crate::db::expect_one_row;

/// All banks, sorted by name.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<Bank>> {
    let mut statement =
        conn.prepare("SELECT id, name, country_code FROM bank ORDER BY name COLLATE NOCASE, id")?;
    let rows = statement.query_map([], |row| {
        Ok(Bank {
            id: row.get(0)?,
            name: row.get(1)?,
            country_code: row.get(2)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading banks")
}

pub fn insert(conn: &Connection, name: &str, country_code: Option<&str>) -> anyhow::Result<BankId> {
    conn.execute(
        "INSERT INTO bank (name, country_code) VALUES (?1, ?2)",
        params![name, country_code],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn update(conn: &Connection, bank: &Bank) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE bank SET name = ?2, country_code = ?3 WHERE id = ?1",
        params![bank.id, bank.name, bank.country_code],
    )?;
    expect_one_row(changed, "bank", bank.id)
}

/// Refused (foreign key) while accounts or CSV formats use the bank.
pub fn delete(conn: &Connection, id: BankId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM bank WHERE id = ?1", [id])?;
    expect_one_row(changed, "bank", id)
}
