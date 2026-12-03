//! Table `asset_price`: price of one unit of an asset on a day.

use anyhow::Context as _;
use paraige_core::ids::AssetId;
use paraige_core::model::PricePoint;
use paraige_core::{Date, Timestamp};
use rusqlite::{Connection, params};

use crate::convert::{date_to_sql, decimal_to_sql, get_date, get_decimal, ts_to_sql};

/// Every price, sorted by asset, date and currency.
pub fn list_all(conn: &Connection) -> anyhow::Result<Vec<PricePoint>> {
    let mut statement = conn.prepare(
        "SELECT asset_id, price_date, currency_code, price, source
         FROM asset_price ORDER BY asset_id, price_date, currency_code",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(PricePoint {
            asset_id: row.get(0)?,
            date: get_date(row, 1)?,
            currency: row.get(2)?,
            price: get_decimal(row, 3)?,
            source: row.get(4)?,
        })
    })?;
    rows.collect::<Result<_, _>>().context("reading prices")
}

/// Inserts the price, or replaces the one of the same asset, date and currency.
pub fn upsert(conn: &Connection, price: &PricePoint) -> anyhow::Result<()> {
    conn.prepare_cached(
        "INSERT INTO asset_price (asset_id, price_date, currency_code, price, source, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (asset_id, price_date, currency_code) DO UPDATE
         SET price = excluded.price, source = excluded.source",
    )?
    .execute(params![
        price.asset_id,
        date_to_sql(price.date),
        price.currency,
        decimal_to_sql(price.price),
        price.source,
        ts_to_sql(Timestamp::now()),
    ])?;
    Ok(())
}

pub fn upsert_many(conn: &Connection, prices: &[PricePoint]) -> anyhow::Result<()> {
    for price in prices {
        upsert(conn, price)?;
    }
    Ok(())
}

/// Returns whether a price was deleted.
pub fn delete(
    conn: &Connection,
    asset_id: AssetId,
    date: Date,
    currency: &str,
) -> anyhow::Result<bool> {
    let deleted = conn.execute(
        "DELETE FROM asset_price WHERE asset_id = ?1 AND price_date = ?2 AND currency_code = ?3",
        params![asset_id, date_to_sql(date), currency],
    )?;
    Ok(deleted > 0)
}
