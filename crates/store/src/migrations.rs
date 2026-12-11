//! Schema migrations, tracked with `PRAGMA user_version`.
//!
//! Rule: never modify a migration that has been released; add a new file instead.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use paraige_core::Timestamp;
use rusqlite::Connection;

/// (version, SQL), in order.
const MIGRATIONS: &[(i32, &str)] = &[
    (1, include_str!("../migrations/0001_init.sql")),
    (2, include_str!("../migrations/0002_price_sources.sql")),
    (3, include_str!("../migrations/0003_savings_category.sql")),
    (4, include_str!("../migrations/0004_statement_sources.sql")),
    (5, include_str!("../migrations/0005_fx_rates.sql")),
    (6, include_str!("../migrations/0006_enable_banking.sql")),
    (7, include_str!("../migrations/0007_asset_account.sql")),
    (8, include_str!("../migrations/0008_owner_groups.sql")),
    (9, include_str!("../migrations/0009_dividends.sql")),
];

/// Schema version this build knows.
pub fn latest_version() -> i32 {
    MIGRATIONS.last().map_or(0, |(version, _)| *version)
}

/// Brings the schema up to date. An existing database (`db_path`) is backed up first.
pub fn migrate(conn: &mut Connection, db_path: Option<&Path>) -> anyhow::Result<()> {
    apply(conn, db_path, MIGRATIONS)
}

fn apply(
    conn: &mut Connection,
    db_path: Option<&Path>,
    migrations: &[(i32, &str)],
) -> anyhow::Result<()> {
    let current: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let latest = migrations.last().map_or(0, |(version, _)| *version);
    if current > latest {
        bail!(
            "this database was created by a newer version of Paraige \
             (schema v{current}, this version knows up to v{latest})"
        );
    }
    if current == latest {
        return Ok(());
    }

    if current > 0
        && let Some(db_path) = db_path
    {
        let backup = backup_path(db_path, latest)?;
        crate::backup::backup_to(conn, &backup)?;
        log::info!("database backed up before migration: {}", backup.display());
    }

    // Foreign keys are off while migrating (SQLite's procedure to rebuild a table: dropping a
    // referenced table must not delete nor null anything), then checked before each commit.
    // The pragma has no effect inside a transaction, hence here.
    let foreign_keys: bool = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    conn.pragma_update(None, "foreign_keys", false)?;
    let result = run(conn, current, migrations);
    conn.pragma_update(None, "foreign_keys", foreign_keys)?;
    result
}

fn run(conn: &mut Connection, current: i32, migrations: &[(i32, &str)]) -> anyhow::Result<()> {
    for (version, sql) in migrations.iter().filter(|(version, _)| *version > current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)
            .with_context(|| format!("migration {version} failed"))?;
        let broken: i64 =
            tx.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
                row.get(0)
            })?;
        if broken > 0 {
            bail!("migration {version} failed: {broken} broken reference(s)");
        }
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
        log::info!("migration {version} applied");
    }
    Ok(())
}

/// `<db dir>/backups/paraige-before-v<version>-<UTC date and time>.db`.
fn backup_path(db_path: &Path, version: i32) -> anyhow::Result<PathBuf> {
    let dir = db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("backups");
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    // "2026-12-01T10:11:12.123Z" -> "2026-12-01T10-11-12"
    let now = Timestamp::now().to_string();
    let stamp = now.get(..19).unwrap_or(&now).replace(':', "-");
    Ok(dir.join(format!("paraige-before-v{version}-{stamp}.db")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backs_up_an_existing_database_before_migrating_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("paraige.db");
        let v1: &[(i32, &str)] = &[(1, "CREATE TABLE a (x INTEGER);")];
        let v2: &[(i32, &str)] = &[
            (1, "CREATE TABLE a (x INTEGER);"),
            (2, "CREATE TABLE b (y INTEGER);"),
        ];

        let mut conn = Connection::open(&path).unwrap();
        apply(&mut conn, Some(&path), v1).unwrap();
        conn.execute("INSERT INTO a VALUES (42)", []).unwrap();
        // A new database is not backed up.
        assert!(!dir.path().join("backups").exists());

        apply(&mut conn, Some(&path), v2).unwrap();
        let backups: Vec<_> = std::fs::read_dir(dir.path().join("backups"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(backups.len(), 1);
        assert!(backups[0].starts_with("paraige-before-v2-"), "{backups:?}");

        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 2);
    }

    #[test]
    fn migration_4_accepts_ofx_and_qif_and_keeps_the_imports() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        apply(&mut conn, None, &MIGRATIONS[..3]).unwrap();
        conn.execute_batch(
            "INSERT INTO owner (id, display_name, created_at) VALUES (1, 'A', 't');
             INSERT INTO bank_account (id, name, type_code, currency_code, created_at)
                 VALUES (1, 'Compte', 'CHECKING', 'EUR', 't');
             INSERT INTO tx_import_batch (id, source, format_id, file_name, file_sha1,
                 bank_account_id, tx_count, imported_at)
                 VALUES (7, 'csv', 'F', 'a.csv', 'abc', 1, 1, 't');
             INSERT INTO tx (bank_account_id, booking_date, amount_cents, description,
                 fingerprint, import_batch_id, created_at)
                 VALUES (1, '2026-11-02', -500, 'X', 'fp', 7, 't');
             INSERT INTO bank_account_balance (bank_account_id, as_of_date, amount_cents,
                 source, import_batch_id, created_at)
                 VALUES (1, '2026-11-02', 1000, 'csv', 7, 't');",
        )
        .unwrap();
        apply(&mut conn, None, MIGRATIONS).unwrap();

        // Data and links kept (nothing nulled nor deleted by the rebuild).
        let links: (i64, i64) = conn
            .query_row(
                "SELECT (SELECT import_batch_id FROM tx),
                        (SELECT import_batch_id FROM bank_account_balance)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(links, (7, 7));
        let foreign_keys: bool = conn
            .pragma_query_value(None, "foreign_keys", |row| row.get(0))
            .unwrap();
        assert!(foreign_keys, "foreign keys are back on");
        // The new sources are accepted, unknown ones still refused.
        conn.execute_batch(
            "INSERT INTO tx_import_batch (source, imported_at) VALUES ('ofx', 't'), ('qif', 't');
             INSERT INTO bank_account_balance (bank_account_id, as_of_date, amount_cents, source,
                 created_at) VALUES (1, '2026-11-03', 1, 'ofx', 't');",
        )
        .unwrap();
        assert!(
            conn.execute(
                "INSERT INTO tx_import_batch (source, imported_at) VALUES ('pdf', 't')",
                []
            )
            .is_err()
        );
        // The batch is still referenced: it cannot be deleted while its transaction exists.
        assert!(
            conn.execute("DELETE FROM tx_import_batch WHERE id = 7", [])
                .is_err()
        );
    }

    #[test]
    fn migration_9_accepts_dividends_and_keeps_the_trades_and_their_owners() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        apply(&mut conn, None, &MIGRATIONS[..8]).unwrap();
        conn.execute_batch(
            "INSERT INTO owner (id, display_name, created_at) VALUES (1, 'A', 't');
             INSERT INTO asset (id, code, label, type_code, created_at)
                 VALUES (1, 'IE00B4L5Y983', 'MSCI World', 'ETF', 't');
             INSERT INTO asset_trade (id, asset_id, trade_date, side, quantity, price,
                 fees_cents, created_at)
                 VALUES (5, 1, '2024-01-02', 'BUY', '10', '80.5', 199, 't');
             INSERT INTO asset_trade_owner (asset_trade_id, owner_id, share_bp)
                 VALUES (5, 1, 10000);",
        )
        .unwrap();
        assert!(
            conn.execute(
                "INSERT INTO asset_trade (asset_id, trade_date, side, quantity, price, created_at)
                 VALUES (1, '2025-01-02', 'DIVIDEND', '1', '12', 't')",
                []
            )
            .is_err()
        );
        apply(&mut conn, None, MIGRATIONS).unwrap();

        let kept: (String, String, i64, i64) = conn
            .query_row(
                "SELECT t.side, t.price, t.fees_cents, o.share_bp
                 FROM asset_trade t JOIN asset_trade_owner o ON o.asset_trade_id = t.id
                 WHERE t.id = 5",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(kept, ("BUY".into(), "80.5".into(), 199, 10_000));
        conn.execute(
            "INSERT INTO asset_trade (asset_id, trade_date, side, quantity, price, created_at)
             VALUES (1, '2025-01-02', 'DIVIDEND', '1', '12', 't')",
            [],
        )
        .unwrap();
        assert!(
            conn.execute(
                "INSERT INTO asset_trade (asset_id, trade_date, side, quantity, price, created_at)
                 VALUES (1, '2025-01-02', 'SPLIT', '1', '12', 't')",
                []
            )
            .is_err()
        );
        // Owners still cascade with their trade.
        conn.execute("DELETE FROM asset_trade WHERE id = 5", [])
            .unwrap();
        let owners: i64 = conn
            .query_row("SELECT count(*) FROM asset_trade_owner", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(owners, 0);
    }

    #[test]
    fn migration_3_flags_the_investment_category() {
        let mut conn = Connection::open_in_memory().unwrap();
        apply(&mut conn, None, &MIGRATIONS[..2]).unwrap();
        conn.execute_batch(
            "INSERT INTO tx_category (id, name) VALUES (1, 'Investissement'), (2, 'Courses');",
        )
        .unwrap();
        apply(&mut conn, None, MIGRATIONS).unwrap();
        let flags: Vec<(i64, bool)> = conn
            .prepare("SELECT id, investment FROM tx_category ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(flags, [(1, true), (2, false)]);
    }

    #[test]
    fn migration_2_derives_the_price_sources() {
        let mut conn = Connection::open_in_memory().unwrap();
        apply(&mut conn, None, &MIGRATIONS[..1]).unwrap();
        conn.execute_batch(
            "INSERT INTO asset (id, code, label, type_code, auto_fetch, created_at) VALUES
                (1, 'LU1681043599', 'World', 'ETF', 1, 't'),
                (2, 'napoleon', 'Napoléon', 'GOLD', 1, 't'),
                (3, 'BTC', 'Bitcoin', 'CRYPTO', 0, 't'),
                (4, 'Rolex', 'Rolex', 'WATCH', 0, 't');",
        )
        .unwrap();
        migrate(&mut conn, None).unwrap();
        let sources: Vec<String> = conn
            .prepare("SELECT price_source FROM asset ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(sources, ["justetf", "script:goldfr", "manual", "manual"]);
    }

    #[test]
    fn refuses_a_database_from_a_newer_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        let error = migrate(&mut conn, None).unwrap_err();
        assert!(error.to_string().contains("newer version"), "{error}");
    }
}
