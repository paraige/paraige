//! Table `asset`.

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::AssetId;
use paraige_core::model::{Asset, AssetType, NewAsset, PriceSource};
use rusqlite::{Connection, params};

use crate::convert::{decimal_to_sql, get_code, get_opt_decimal, get_ts, ts_to_sql};
use crate::db::expect_one_row;

/// All assets, sorted by label.
pub fn list(conn: &Connection) -> anyhow::Result<Vec<Asset>> {
    let mut statement = conn.prepare(
        "SELECT id, code, label, type_code, image_url, price_source, source_code, fine_weight_g,
                created_at, account_id
         FROM asset ORDER BY label COLLATE NOCASE, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Asset {
            id: row.get(0)?,
            code: row.get(1)?,
            label: row.get(2)?,
            asset_type: get_code(row, 3, AssetType::from_code)?,
            image_url: row.get(4)?,
            price_source: get_code(row, 5, PriceSource::from_code)?,
            source_code: row.get(6)?,
            fine_weight_g: get_opt_decimal(row, 7)?,
            created_at: get_ts(row, 8)?,
            account_id: row.get(9)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading assets")
}

pub fn insert(conn: &Connection, asset: &NewAsset) -> anyhow::Result<AssetId> {
    conn.execute(
        "INSERT INTO asset (code, label, type_code, image_url, price_source, source_code,
                            fine_weight_g, created_at, account_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            asset.code,
            asset.label,
            asset.asset_type.code(),
            asset.image_url,
            asset.price_source.code(),
            asset.source_code,
            asset.fine_weight_g.map(decimal_to_sql),
            ts_to_sql(Timestamp::now()),
            asset.account_id,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn update(conn: &Connection, asset: &Asset) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE asset SET code = ?2, label = ?3, type_code = ?4, image_url = ?5,
                          price_source = ?6, source_code = ?7, fine_weight_g = ?8,
                          account_id = ?9
         WHERE id = ?1",
        params![
            asset.id,
            asset.code,
            asset.label,
            asset.asset_type.code(),
            asset.image_url,
            asset.price_source.code(),
            asset.source_code,
            asset.fine_weight_g.map(decimal_to_sql),
            asset.account_id,
        ],
    )?;
    expect_one_row(changed, "asset", asset.id)
}

/// Saves the code found by the price source (e.g. CoinGecko id "bitcoin" for "BTC").
pub fn set_source_code(conn: &Connection, id: AssetId, source_code: &str) -> anyhow::Result<()> {
    let changed = conn.execute(
        "UPDATE asset SET source_code = ?2 WHERE id = ?1",
        params![id, source_code],
    )?;
    expect_one_row(changed, "asset", id)
}

/// Deletes the asset and its prices. Refused (foreign key) while it has trades.
pub fn delete(conn: &Connection, id: AssetId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM asset WHERE id = ?1", [id])?;
    expect_one_row(changed, "asset", id)
}
