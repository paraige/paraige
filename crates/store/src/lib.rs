//! Paraige persistence: one SQLite file, schema migrations, one repository module per table.
//!
//! No business logic: repository functions read and write the types of `paraige-core`.
//! They all take `conn: &Connection`; writes run inside `Db::write` (one transaction).
//! See `RUST/03-database.md`.

mod convert;
mod db;
mod migrations;
mod shares;

pub mod accounts;
pub mod assets;
pub mod backup;
pub mod balances;
pub mod banks;
pub mod budgets;
pub mod categories;
pub mod csv_formats;
pub mod enable_banking;
pub mod encryption;
pub mod fetch_status;
pub mod fx_rates;
pub mod holidays;
pub mod imports;
pub mod loan_payments;
pub mod loans;
pub mod local_config;
pub mod owners;
pub mod prices;
pub mod rules;
pub mod settings;
pub mod snapshot;
pub mod trades;
pub mod txs;

pub use db::{Db, app_data_dir, default_db_path};
pub use rusqlite::{Connection, Transaction};

#[cfg(test)]
mod tests;
