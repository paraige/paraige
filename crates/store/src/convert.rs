//! Conversions between `paraige-core` types and SQLite values.
//!
//! Storage: dates as `TEXT` 'YYYY-MM-DD', timestamps as `TEXT` RFC 3339 UTC, money as `INTEGER`
//! cents, decimals as `TEXT`, booleans as 0/1, enums as their `code()`, shares as basis points.
//!
//! The `get_*` functions read one column of a row and return `rusqlite::Result`, so that they
//! can be used with `?` inside `query_map` closures.

use std::error::Error;
use std::fmt;

use paraige_core::ownership::Share;
use paraige_core::{Date, Decimal, Money, Timestamp};
use rusqlite::Row;
use rusqlite::types::Type;

pub fn date_to_sql(date: Date) -> String {
    date.to_string()
}

pub fn ts_to_sql(timestamp: Timestamp) -> String {
    timestamp.to_string()
}

/// Trailing zeros removed: "0.0325", "12.5".
pub fn decimal_to_sql(value: Decimal) -> String {
    value.normalize().to_string()
}

pub fn bool_to_sql(value: bool) -> i64 {
    i64::from(value)
}

pub fn get_date(row: &Row, index: usize) -> rusqlite::Result<Date> {
    parse_text(row, index, |text| text.parse::<Date>())
}

pub fn get_opt_date(row: &Row, index: usize) -> rusqlite::Result<Option<Date>> {
    if row.get_ref(index)?.data_type() == Type::Null {
        return Ok(None);
    }
    get_date(row, index).map(Some)
}

pub fn get_ts(row: &Row, index: usize) -> rusqlite::Result<Timestamp> {
    parse_text(row, index, |text| text.parse::<Timestamp>())
}

pub fn get_decimal(row: &Row, index: usize) -> rusqlite::Result<Decimal> {
    parse_text(row, index, |text| text.parse::<Decimal>())
}

pub fn get_opt_decimal(row: &Row, index: usize) -> rusqlite::Result<Option<Decimal>> {
    if row.get_ref(index)?.data_type() == Type::Null {
        return Ok(None);
    }
    get_decimal(row, index).map(Some)
}

pub fn get_opt_ts(row: &Row, index: usize) -> rusqlite::Result<Option<Timestamp>> {
    if row.get_ref(index)?.data_type() == Type::Null {
        return Ok(None);
    }
    get_ts(row, index).map(Some)
}

pub fn get_money(row: &Row, index: usize) -> rusqlite::Result<Money> {
    row.get::<_, i64>(index).map(Money::from_cents)
}

pub fn get_opt_money(row: &Row, index: usize) -> rusqlite::Result<Option<Money>> {
    row.get::<_, Option<i64>>(index)
        .map(|cents| cents.map(Money::from_cents))
}

pub fn get_bool(row: &Row, index: usize) -> rusqlite::Result<bool> {
    row.get::<_, i64>(index).map(|value| value != 0)
}

/// Reads an enum stored as its code, e.g. `get_code(row, 3, AccountType::from_code)`.
pub fn get_code<T>(
    row: &Row,
    index: usize,
    from_code: fn(&str) -> Option<T>,
) -> rusqlite::Result<T> {
    parse_text(row, index, |text| {
        from_code(text).ok_or_else(|| BadValue(text.to_string()))
    })
}

/// Reads a share stored in basis points.
pub fn get_share(row: &Row, index: usize) -> rusqlite::Result<Share> {
    let basis_points: i64 = row.get(index)?;
    u16::try_from(basis_points)
        .ok()
        .and_then(Share::from_basis_points)
        .ok_or_else(|| conversion_error(index, Type::Integer, BadValue(basis_points.to_string())))
}

fn parse_text<T, E>(
    row: &Row,
    index: usize,
    parse: impl FnOnce(&str) -> Result<T, E>,
) -> rusqlite::Result<T>
where
    E: Error + Send + Sync + 'static,
{
    let text = row.get_ref(index)?.as_str()?;
    parse(text).map_err(|error| conversion_error(index, Type::Text, error))
}

fn conversion_error(
    index: usize,
    data_type: Type,
    error: impl Error + Send + Sync + 'static,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(index, data_type, Box::new(error))
}

/// A stored value that cannot be decoded (unknown enum code, invalid share).
#[derive(Debug)]
struct BadValue(String);

impl fmt::Display for BadValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unexpected value {:?}", self.0)
    }
}

impl Error for BadValue {}
