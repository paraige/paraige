//! Tables `asset_trade` (purchases and sales) and `asset_trade_owner` (owners and their shares).

use anyhow::Context as _;
use paraige_core::Timestamp;
use paraige_core::ids::TradeId;
use paraige_core::model::{NewTrade, Trade, TradeSide};
use paraige_core::ownership;
use rusqlite::{Connection, params};

use crate::convert::{
    date_to_sql, decimal_to_sql, get_code, get_date, get_decimal, get_money, get_ts, ts_to_sql,
};
use crate::db::expect_one_row;
use crate::shares::{self, TRADE_OWNERS};

/// Every trade with its owners, sorted by asset, date and id.
pub fn list_all(conn: &Connection) -> anyhow::Result<Vec<Trade>> {
    let mut owners = shares::load_all(conn, &TRADE_OWNERS)?;
    let mut statement = conn.prepare(
        "SELECT id, asset_id, trade_date, side, quantity, price, currency_code, fees_cents, created_at
         FROM asset_trade ORDER BY asset_id, trade_date, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Trade {
            id: row.get(0)?,
            owners: Vec::new(), // filled below
            asset_id: row.get(1)?,
            date: get_date(row, 2)?,
            side: get_code(row, 3, TradeSide::from_code)?,
            quantity: get_decimal(row, 4)?,
            price: get_decimal(row, 5)?,
            currency: row.get(6)?,
            fees: get_money(row, 7)?,
            created_at: get_ts(row, 8)?,
        })
    })?;

    let mut trades = Vec::new();
    for row in rows {
        let mut trade = row.context("reading trades")?;
        trade.owners = shares::take(&mut owners, "trade", trade.id)?;
        trades.push(trade);
    }
    Ok(trades)
}

/// Inserts the trade and its owners. Refused if the owners are invalid.
pub fn insert(conn: &Connection, trade: &NewTrade) -> anyhow::Result<TradeId> {
    ownership::validate(&trade.owners)?;
    conn.execute(
        "INSERT INTO asset_trade
             (asset_id, trade_date, side, quantity, price, currency_code, fees_cents, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            trade.asset_id,
            date_to_sql(trade.date),
            trade.side.code(),
            decimal_to_sql(trade.quantity),
            decimal_to_sql(trade.price),
            trade.currency,
            trade.fees.cents(),
            ts_to_sql(Timestamp::now()),
        ],
    )?;
    let id = conn.last_insert_rowid();
    shares::replace(conn, &TRADE_OWNERS, id, &trade.owners)?;
    Ok(id)
}

/// Updates the trade and replaces its owners. Refused if the owners are invalid.
pub fn update(conn: &Connection, trade: &Trade) -> anyhow::Result<()> {
    ownership::validate(&trade.owners)?;
    let changed = conn.execute(
        "UPDATE asset_trade
         SET asset_id = ?2, trade_date = ?3, side = ?4, quantity = ?5, price = ?6,
             currency_code = ?7, fees_cents = ?8
         WHERE id = ?1",
        params![
            trade.id,
            trade.asset_id,
            date_to_sql(trade.date),
            trade.side.code(),
            decimal_to_sql(trade.quantity),
            decimal_to_sql(trade.price),
            trade.currency,
            trade.fees.cents(),
        ],
    )?;
    expect_one_row(changed, "trade", trade.id)?;
    shares::replace(conn, &TRADE_OWNERS, trade.id, &trade.owners)
}

/// Deletes the trade and its owner shares.
pub fn delete(conn: &Connection, id: TradeId) -> anyhow::Result<()> {
    let changed = conn.execute("DELETE FROM asset_trade WHERE id = ?1", [id])?;
    expect_one_row(changed, "trade", id)
}
