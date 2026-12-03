//! Read-only access to the Kotlin app's PostgreSQL database.
//!
//! Three safeguards make sure nothing can ever be written there:
//! 1. the session is opened with `default_transaction_read_only = on`;
//! 2. everything is read inside one `READ ONLY` transaction (also a consistent snapshot);
//! 3. queries go through `select`, which refuses anything but SELECT; the transaction is
//!    rolled back at the end.

use std::str::FromStr;

use anyhow::{Context as _, bail};
use postgres::{Client, Config, IsolationLevel, NoTls, Row, Transaction};

pub struct Postgres {
    client: Client,
}

impl Postgres {
    /// Connects with `conninfo` ("host=localhost user=alex dbname=bonum_dev"); the password
    /// comes from `PGPASSWORD` or `DB_PASSWORD`, never from the command line.
    pub fn connect(conninfo: &str) -> anyhow::Result<Postgres> {
        let mut config = Config::from_str(conninfo).context("invalid --pg connection string")?;
        if let Some(password) = std::env::var("PGPASSWORD")
            .ok()
            .or_else(|| std::env::var("DB_PASSWORD").ok())
        {
            config.password(password);
        }
        config.options("-c default_transaction_read_only=on");
        let client = config
            .connect(NoTls)
            .context("cannot connect to PostgreSQL")?;
        Ok(Postgres { client })
    }

    /// Runs `read` inside a READ ONLY, REPEATABLE READ transaction, then rolls it back.
    pub fn read<T>(
        &mut self,
        read: impl FnOnce(&mut Transaction) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut transaction = self
            .client
            .build_transaction()
            .isolation_level(IsolationLevel::RepeatableRead)
            .read_only(true)
            .start()?;
        let read_only: String = transaction
            .query_one("SHOW transaction_read_only", &[])?
            .get(0);
        if read_only != "on" {
            bail!("PostgreSQL transaction is not read-only: refusing to continue");
        }
        let result = read(&mut transaction);
        transaction.rollback()?;
        result
    }
}

/// Runs a SELECT. Anything else is refused before reaching PostgreSQL.
pub fn select(transaction: &mut Transaction, sql: &str) -> anyhow::Result<Vec<Row>> {
    if !sql.trim_start().to_ascii_uppercase().starts_with("SELECT") {
        bail!("only SELECT queries are allowed on PostgreSQL");
    }
    transaction
        .query(sql, &[])
        .with_context(|| format!("PostgreSQL query failed: {sql}"))
}

/// Column `index` of a row as text (the queries cast every value to text).
pub fn text(row: &Row, index: usize) -> anyhow::Result<String> {
    opt_text(row, index)?.with_context(|| format!("unexpected NULL in column {index}"))
}

pub fn opt_text(row: &Row, index: usize) -> anyhow::Result<Option<String>> {
    Ok(row.try_get(index)?)
}

/// Column `index` of a row as an id (bigint).
pub fn id(row: &Row, index: usize) -> anyhow::Result<i64> {
    Ok(row.try_get(index)?)
}

pub fn opt_id(row: &Row, index: usize) -> anyhow::Result<Option<i64>> {
    Ok(row.try_get(index)?)
}

/// SQL for an RFC 3339 UTC timestamp, the format stored in SQLite.
pub fn ts(column: &str) -> String {
    format!("to_char({column} AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
}
