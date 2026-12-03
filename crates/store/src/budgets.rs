//! Table `tx_category_budget`: monthly budget target per category.

use anyhow::Context as _;
use paraige_core::ids::CategoryId;
use paraige_core::model::Budget;
use paraige_core::{Money, Timestamp};
use rusqlite::{Connection, params};

use crate::convert::{get_money, ts_to_sql};
use crate::db::expect_one_row;

/// All budgets, by category id.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<Budget>> {
    let mut statement = conn.prepare(
        "SELECT category_id, monthly_cents FROM tx_category_budget ORDER BY category_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Budget {
            category_id: row.get(0)?,
            monthly: get_money(row, 1)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading budgets")
}

/// Sets the monthly budget of a category (must be > 0).
pub fn upsert(conn: &Connection, category_id: CategoryId, monthly: Money) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO tx_category_budget (category_id, monthly_cents, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (category_id) DO UPDATE SET monthly_cents = excluded.monthly_cents",
        params![category_id, monthly.cents(), ts_to_sql(Timestamp::now())],
    )?;
    Ok(())
}

pub fn delete(conn: &Connection, category_id: CategoryId) -> anyhow::Result<()> {
    let changed = conn.execute(
        "DELETE FROM tx_category_budget WHERE category_id = ?1",
        [category_id],
    )?;
    expect_one_row(changed, "budget of category", category_id)
}
