//! The three tables listing the owners of an item with their shares (`bank_account_owner`,
//! `loan_owner`, `asset_trade_owner`). See RUST/00-architecture.md §4.1.

use std::collections::HashMap;

use anyhow::Context as _;
use paraige_core::ownership::{self, OwnerShare};
use rusqlite::{Connection, params};

use crate::convert::get_share;

/// A share table: its name and the column holding the item id.
pub struct ShareTable {
    table: &'static str,
    item_column: &'static str,
}

pub const ACCOUNT_OWNERS: ShareTable = ShareTable {
    table: "bank_account_owner",
    item_column: "bank_account_id",
};

pub const LOAN_OWNERS: ShareTable = ShareTable {
    table: "loan_owner",
    item_column: "loan_id",
};

pub const TRADE_OWNERS: ShareTable = ShareTable {
    table: "asset_trade_owner",
    item_column: "asset_trade_id",
};

/// Replaces the owners of `item_id` after checking them (at least one, no duplicate,
/// shares adding up to 100 %).
pub fn replace(
    conn: &Connection,
    table: &ShareTable,
    item_id: i64,
    owners: &[OwnerShare],
) -> anyhow::Result<()> {
    ownership::validate(owners)?;
    let ShareTable { table, item_column } = table;
    conn.execute(
        &format!("DELETE FROM {table} WHERE {item_column} = ?1"),
        [item_id],
    )?;
    let mut insert = conn.prepare_cached(&format!(
        "INSERT INTO {table} ({item_column}, owner_id, share_bp) VALUES (?1, ?2, ?3)"
    ))?;
    for owner in owners {
        insert.execute(params![item_id, owner.owner_id, owner.share.basis_points()])?;
    }
    Ok(())
}

/// Owners of every item, by item id, sorted for display (largest share first).
pub fn load_all(
    conn: &Connection,
    table: &ShareTable,
) -> anyhow::Result<HashMap<i64, Vec<OwnerShare>>> {
    let ShareTable { table, item_column } = table;
    let mut statement = conn.prepare(&format!(
        "SELECT {item_column}, owner_id, share_bp FROM {table}"
    ))?;
    let rows = statement.query_map([], |row| {
        let owner = OwnerShare {
            owner_id: row.get(1)?,
            share: get_share(row, 2)?,
        };
        Ok((row.get::<_, i64>(0)?, owner))
    })?;

    let mut by_item: HashMap<i64, Vec<OwnerShare>> = HashMap::new();
    for row in rows {
        let (item_id, owner) = row.with_context(|| format!("reading {table}"))?;
        by_item.entry(item_id).or_default().push(owner);
    }
    for owners in by_item.values_mut() {
        ownership::sort(owners);
    }
    Ok(by_item)
}

/// Takes the owners of `item_id` out of `load_all`'s result. An item without owners breaks
/// the invariant: explicit error.
pub fn take(
    by_item: &mut HashMap<i64, Vec<OwnerShare>>,
    what: &str,
    item_id: i64,
) -> anyhow::Result<Vec<OwnerShare>> {
    by_item
        .remove(&item_id)
        .with_context(|| format!("{what} {item_id} has no owner"))
}
