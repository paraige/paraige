//! Tables `holiday` and `holiday_tx_link`.

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::{HolidayId, TxId};
use paraige_core::model::{Holiday, HolidayLink, LinkMode, NewHoliday};
use rusqlite::{Connection, params};

use crate::convert::{date_to_sql, get_code, get_date, get_opt_money, get_ts, ts_to_sql};
use crate::db::expect_one_row;

/// All holidays, most recent first.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<Holiday>> {
    let mut statement = conn.prepare(
        "SELECT id, owner_id, title, date_from, date_to, description, budget_cents, created_at
         FROM holiday ORDER BY date_from DESC, id DESC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Holiday {
            id: row.get(0)?,
            owner_id: row.get(1)?,
            title: row.get(2)?,
            date_from: get_date(row, 3)?,
            date_to: get_date(row, 4)?,
            description: row.get(5)?,
            budget: get_opt_money(row, 6)?,
            created_at: get_ts(row, 7)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading holidays")
}

pub fn insert(conn: &Connection, holiday: &NewHoliday) -> anyhow::Result<HolidayId> {
    conn.execute(
        "INSERT INTO holiday (owner_id, title, date_from, date_to, description, budget_cents,
                              created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            holiday.owner_id,
            holiday.title,
            date_to_sql(holiday.date_from),
            date_to_sql(holiday.date_to),
            holiday.description,
            holiday.budget.map(|budget| budget.cents()),
            ts_to_sql(Timestamp::now()),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn update(conn: &Connection, holiday: &Holiday) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE holiday SET owner_id = ?2, title = ?3, date_from = ?4, date_to = ?5,
                            description = ?6, budget_cents = ?7
         WHERE id = ?1",
        params![
            holiday.id,
            holiday.owner_id,
            holiday.title,
            date_to_sql(holiday.date_from),
            date_to_sql(holiday.date_to),
            holiday.description,
            holiday.budget.map(|budget| budget.cents()),
        ],
    )?;
    expect_one_row(changed, "holiday", holiday.id)
}

/// Deletes the holiday and its links.
pub fn delete(conn: &Connection, id: HolidayId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM holiday WHERE id = ?1", [id])?;
    expect_one_row(changed, "holiday", id)
}

/// Every link, sorted by holiday then transaction.
pub fn list_links(conn: &Connection) -> anyhow::Result<Vec<HolidayLink>> {
    let mut statement = conn.prepare(
        "SELECT holiday_id, tx_id, mode, note FROM holiday_tx_link ORDER BY holiday_id, tx_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(HolidayLink {
            holiday_id: row.get(0)?,
            tx_id: row.get(1)?,
            mode: get_code(row, 2, LinkMode::from_code)?,
            note: row.get(3)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading holiday links")
}

/// Forces a transaction into (or out of) a holiday, replacing any previous link.
pub fn upsert_link(conn: &Connection, link: &HolidayLink) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO holiday_tx_link (holiday_id, tx_id, mode, note, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (holiday_id, tx_id) DO UPDATE SET mode = excluded.mode, note = excluded.note",
        params![
            link.holiday_id,
            link.tx_id,
            link.mode.code(),
            link.note,
            ts_to_sql(Timestamp::now()),
        ],
    )?;
    Ok(())
}

/// Returns whether a link was deleted.
pub fn delete_link(conn: &Connection, holiday_id: HolidayId, tx_id: TxId) -> anyhow::Result<bool> {
    let deleted = conn.execute(
        "DELETE FROM holiday_tx_link WHERE holiday_id = ?1 AND tx_id = ?2",
        params![holiday_id, tx_id],
    )?;
    Ok(deleted > 0)
}
