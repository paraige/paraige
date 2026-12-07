//! Table `tx_category_rule`: categorization rules.

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::{CategoryId, RuleId};
use paraige_core::model::{CategoryRule, MatchType};
use rusqlite::{Connection, OptionalExtension as _, params};

use crate::convert::{get_code, get_ts, ts_to_sql};
use crate::db::expect_one_row;

/// All rules, by increasing id: the order matters for CONTAINS rules (RUST/18).
pub fn list(conn: &Connection) -> anyhow::Result<Vec<CategoryRule>> {
    let mut statement = conn.prepare(
        "SELECT id, category_id, pattern, match_type, created_at FROM tx_category_rule ORDER BY id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(CategoryRule {
            id: row.get(0)?,
            category_id: row.get(1)?,
            pattern: row.get(2)?,
            match_type: get_code(row, 3, MatchType::from_code)?,
            created_at: get_ts(row, 4)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading categorization rules")
}

pub fn insert(
    conn: &Connection,
    category_id: CategoryId,
    pattern: &str,
    match_type: MatchType,
) -> anyhow::Result<RuleId> {
    conn.execute(
        "INSERT INTO tx_category_rule (category_id, pattern, match_type, created_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            category_id,
            pattern,
            match_type.code(),
            ts_to_sql(Timestamp::now())
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// What `save` did with a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleSaved {
    Created(RuleId),
    /// The same rule (type and pattern) already existed, for another category: it now puts
    /// transactions in the new one.
    Moved {
        id: RuleId,
        from: CategoryId,
    },
    /// The same rule already existed, for this very category.
    Unchanged(RuleId),
}

/// Creates a rule, or, when a rule with the same type and pattern exists (they are unique),
/// moves it to `category_id`: creating a rule again means "this label goes there now".
pub fn save(
    conn: &Connection,
    category_id: CategoryId,
    pattern: &str,
    match_type: MatchType,
) -> anyhow::Result<RuleSaved> {
    let existing: Option<(RuleId, CategoryId)> = conn
        .query_row(
            "SELECT id, category_id FROM tx_category_rule WHERE match_type = ?1 AND pattern = ?2",
            params![match_type.code(), pattern],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(match existing {
        None => RuleSaved::Created(insert(conn, category_id, pattern, match_type)?),
        Some((id, from)) if from == category_id => RuleSaved::Unchanged(id),
        Some((id, from)) => {
            conn.execute(
                "UPDATE tx_category_rule SET category_id = ?2 WHERE id = ?1",
                params![id, category_id],
            )?;
            RuleSaved::Moved { id, from }
        }
    })
}

pub fn update(conn: &Connection, rule: &CategoryRule) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE tx_category_rule SET category_id = ?2, pattern = ?3, match_type = ?4 WHERE id = ?1",
        params![
            rule.id,
            rule.category_id,
            rule.pattern,
            rule.match_type.code()
        ],
    )?;
    expect_one_row(changed, "rule", rule.id)
}

pub fn delete(conn: &Connection, id: RuleId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM tx_category_rule WHERE id = ?1", [id])?;
    expect_one_row(changed, "rule", id)
}
