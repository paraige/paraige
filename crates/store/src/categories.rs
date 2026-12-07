//! Table `tx_category`.

use anyhow::Context as _;
use paraige_core::ids::CategoryId;
use paraige_core::model::Category;
use rusqlite::{Connection, params};

use crate::convert::{bool_to_sql, get_bool};
use crate::db::expect_one_row;

/// All categories, sorted by name.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<Category>> {
    let mut statement = conn.prepare(
        "SELECT id, name, fixed_charge, income, transfer, investment
         FROM tx_category ORDER BY name COLLATE NOCASE, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Category {
            id: row.get(0)?,
            name: row.get(1)?,
            fixed_charge: get_bool(row, 2)?,
            income: get_bool(row, 3)?,
            transfer: get_bool(row, 4)?,
            investment: get_bool(row, 5)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading categories")
}

/// New category without any flag.
pub fn insert(conn: &Connection, name: &str) -> anyhow::Result<CategoryId> {
    conn.execute("INSERT INTO tx_category (name) VALUES (?1)", [name])?;
    Ok(conn.last_insert_rowid())
}

/// New category with its flags (`category.id` is ignored).
pub fn insert_with_flags(conn: &Connection, category: &Category) -> anyhow::Result<CategoryId> {
    let id = insert(conn, &category.name)?;
    update(
        conn,
        &Category {
            id,
            ..category.clone()
        },
    )?;
    Ok(id)
}

pub fn update(conn: &Connection, category: &Category) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE tx_category
         SET name = ?2, fixed_charge = ?3, income = ?4, transfer = ?5, investment = ?6
         WHERE id = ?1",
        params![
            category.id,
            category.name,
            bool_to_sql(category.fixed_charge),
            bool_to_sql(category.income),
            bool_to_sql(category.transfer),
            bool_to_sql(category.investment),
        ],
    )?;
    expect_one_row(changed, "category", category.id)
}

/// Deletes a category. Its transactions move to `target` (or become uncategorized when
/// `None`); its rules move to `target` (or are deleted); its budget is deleted.
pub fn delete_with_reassign(
    conn: &Connection,
    id: CategoryId,
    target: Option<CategoryId>,
) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE tx SET category_id = ?2 WHERE category_id = ?1",
        params![id, target],
    )?;
    if let Some(target) = target {
        // Rules are unique on (match_type, pattern), not on the category: moving never conflicts.
        conn.execute(
            "UPDATE tx_category_rule SET category_id = ?2 WHERE category_id = ?1",
            params![id, target],
        )?;
    }
    // Remaining rules and the budget go away with the category (ON DELETE CASCADE).
    let changed = conn.execute("DELETE FROM tx_category WHERE id = ?1", [id])?;
    expect_one_row(changed, "category", id)
}
