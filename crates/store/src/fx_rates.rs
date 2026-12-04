//! Table `fx_rate`: what one unit of a currency is worth in euros, per day.

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::model::FxRate;
use rusqlite::{Connection, params};

use crate::convert::{date_to_sql, decimal_to_sql, get_date, get_decimal, ts_to_sql};

/// Every rate, sorted by currency and date.
pub fn list_all(conn: &Connection) -> anyhow::Result<Vec<FxRate>> {
    let mut statement = conn.prepare(
        "SELECT currency_code, rate_date, eur_per_unit, source
         FROM fx_rate ORDER BY currency_code, rate_date",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(FxRate {
            currency: row.get(0)?,
            date: get_date(row, 1)?,
            eur_per_unit: get_decimal(row, 2)?,
            source: row.get(3)?,
        })
    })?;
    rows.collect::<Result<_, _>>()
        .context("reading exchange rates")
}

/// Inserts the rates, or replaces those of the same currency and day.
pub fn upsert_many(conn: &Connection, rates: &[FxRate]) -> anyhow::Result<()> {
    let mut statement = conn.prepare_cached(
        "INSERT INTO fx_rate (currency_code, rate_date, eur_per_unit, source, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (currency_code, rate_date) DO UPDATE
         SET eur_per_unit = excluded.eur_per_unit, source = excluded.source",
    )?;
    let now = ts_to_sql(Timestamp::now());
    for rate in rates {
        statement.execute(params![
            rate.currency,
            date_to_sql(rate.date),
            decimal_to_sql(rate.eur_per_unit),
            rate.source,
            now,
        ])?;
    }
    Ok(())
}
