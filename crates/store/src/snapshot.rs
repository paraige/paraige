//! Loading the whole database into a `Snapshot`.

use std::time::Instant;

use paraige_core::settings::Settings;
use paraige_core::snapshot::{Snapshot, SnapshotParts};

use crate::{
    Db, accounts, assets, balances, banks, budgets, categories, csv_formats, enable_banking,
    fetch_status, fx_rates, holidays, imports, loan_payments, loans, owners, prices, rules,
    settings, trades, txs,
};

/// Loads every table into memory, in one read. Logs per-table timings at debug level.
pub fn load(db: &Db) -> anyhow::Result<Snapshot> {
    let started = Instant::now();
    let parts = db.read(|conn| {
        let mut timer = Timer::new();
        let parts = SnapshotParts {
            owners: timer.time("owner", owners::list(conn))?,
            owner_groups: timer.time("owner_group", owners::list_groups(conn))?,
            banks: timer.time("bank", banks::list(conn))?,
            accounts: timer.time("bank_account", accounts::list(conn))?,
            balances: timer.time("bank_account_balance", balances::list_all(conn))?,
            categories: timer.time("tx_category", categories::list(conn))?,
            rules: timer.time("tx_category_rule", rules::list(conn))?,
            budgets: timer.time("tx_category_budget", budgets::list(conn))?,
            txs: timer.time("tx", txs::list_all(conn))?,
            assets: timer.time("asset", assets::list(conn))?,
            prices: timer.time("asset_price", prices::list_all(conn))?,
            trades: timer.time("asset_trade", trades::list_all(conn))?,
            loans: timer.time("loan", loans::list(conn))?,
            loan_payments: timer.time("loan_payment", loan_payments::list_all(conn))?,
            holidays: timer.time("holiday", holidays::list(conn))?,
            holiday_links: timer.time("holiday_tx_link", holidays::list_links(conn))?,
            csv_formats: timer.time("bank_csv_format", csv_formats::list(conn))?,
            import_batches: timer.time("tx_import_batch", imports::list(conn))?,
            fetch_statuses: timer.time("asset_fetch_status", fetch_status::list(conn))?,
            fx_rates: timer.time("fx_rate", fx_rates::list_all(conn))?,
            eb_banks: timer.time("eb_bank", enable_banking::list_banks(conn))?,
            eb_links: timer.time("eb_link", enable_banking::list_links(conn))?,
            settings: Settings::from_pairs(&timer.time("setting", settings::load_all(conn))?),
        };
        Ok(parts)
    })?;

    let (tx_count, balance_count, price_count) =
        (parts.txs.len(), parts.balances.len(), parts.prices.len());
    let snapshot = Snapshot::new(parts);
    log::info!(
        "snapshot loaded: {tx_count} tx, {balance_count} balances, {price_count} prices in {}ms",
        started.elapsed().as_millis()
    );
    Ok(snapshot)
}

/// Logs how long each table took to read.
struct Timer {
    last: Instant,
}

impl Timer {
    fn new() -> Timer {
        Timer {
            last: Instant::now(),
        }
    }

    fn time<T>(&mut self, table: &str, result: anyhow::Result<T>) -> anyhow::Result<T> {
        log::debug!("read {table} in {}ms", self.last.elapsed().as_millis());
        self.last = Instant::now();
        result
    }
}
