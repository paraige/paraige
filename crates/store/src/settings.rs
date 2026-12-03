//! Table `setting`: user settings as key/value strings.

use std::collections::HashMap;

use anyhow::Context as _;
use paraige_core::settings::Settings;
use rusqlite::{Connection, params};

/// Every stored pair. Decode with `Settings::from_pairs`.
pub fn load_all(conn: &Connection) -> anyhow::Result<HashMap<String, String>> {
    let mut statement = conn.prepare("SELECT key, value FROM setting")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect::<Result<_, _>>().context("reading settings")
}

/// Stores every setting (insert or replace each pair).
pub fn save(conn: &Connection, settings: &Settings) -> anyhow::Result<()> {
    let mut statement = conn.prepare_cached(
        "INSERT INTO setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )?;
    for (key, value) in settings.to_pairs() {
        statement.execute(params![key, value])?;
    }
    Ok(())
}
