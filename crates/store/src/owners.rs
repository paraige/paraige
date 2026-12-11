//! Tables `owner`, `owner_group` and `owner_group_member`.

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::{OwnerGroupId, OwnerId};
use paraige_core::model::{Owner, OwnerGroup};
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

/// All groups with their members (sorted by id), sorted by name.
pub fn list_groups(conn: &Connection) -> anyhow::Result<Vec<OwnerGroup>> {
    let mut statement =
        conn.prepare("SELECT id, name FROM owner_group ORDER BY name COLLATE NOCASE, id")?;
    let mut groups = statement
        .query_map([], |row| {
            Ok(OwnerGroup {
                id: row.get(0)?,
                name: row.get(1)?,
                members: Vec::new(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()
        .context("reading owner groups")?;
    let mut statement = conn
        .prepare("SELECT group_id, owner_id FROM owner_group_member ORDER BY group_id, owner_id")?;
    let members = statement
        .query_map([], |row| Ok((row.get::<_, OwnerGroupId>(0)?, row.get(1)?)))?
        .collect::<Result<Vec<(OwnerGroupId, OwnerId)>, _>>()
        .context("reading owner group members")?;
    for (group_id, owner_id) in members {
        if let Some(group) = groups.iter_mut().find(|group| group.id == group_id) {
            group.members.push(owner_id);
        }
    }
    Ok(groups)
}

pub fn insert_group(
    conn: &Connection,
    name: &str,
    members: &[OwnerId],
) -> anyhow::Result<OwnerGroupId> {
    conn.execute(
        "INSERT INTO owner_group (name, created_at) VALUES (?1, ?2)",
        params![name, ts_to_sql(Timestamp::now())],
    )?;
    let id = conn.last_insert_rowid();
    set_members(conn, id, members)?;
    Ok(id)
}

/// Renames the group and replaces its members.
pub fn update_group(
    conn: &Connection,
    id: OwnerGroupId,
    name: &str,
    members: &[OwnerId],
) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE owner_group SET name = ?2 WHERE id = ?1",
        params![id, name],
    )?;
    expect_one_row(changed, "owner_group", id)?;
    set_members(conn, id, members)
}

pub fn delete_group(conn: &Connection, id: OwnerGroupId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM owner_group WHERE id = ?1", [id])?;
    expect_one_row(changed, "owner_group", id)
}

fn set_members(conn: &Connection, id: OwnerGroupId, members: &[OwnerId]) -> anyhow::Result<()> {
    conn.execute("DELETE FROM owner_group_member WHERE group_id = ?1", [id])?;
    let mut statement = conn
        .prepare("INSERT OR IGNORE INTO owner_group_member (group_id, owner_id) VALUES (?1, ?2)")?;
    for owner_id in members {
        statement.execute(params![id, owner_id])?;
    }
    Ok(())
}
