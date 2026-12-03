//! Opening the database file and running reads and writes on it.

use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::{Context as _, bail};
use rusqlite::{Connection, Transaction};

use crate::migrations;

/// The database: one SQLite connection, shared behind a mutex. Enough for a desktop app:
/// writes are short, and heavy reads are done in memory on the snapshot (RUST/04).
pub struct Db {
    path: PathBuf,
    conn: Mutex<Connection>,
    /// The key of an encrypted database (RUST/30), kept for the actions that need it
    /// (encrypt the backups, show the recovery key, decrypt).
    key: Option<crate::encryption::DataKey>,
}

impl Db {
    /// Opens (or creates) the database, configures it and applies pending migrations.
    /// An existing database is backed up before being migrated.
    pub fn open(path: &Path) -> anyhow::Result<Db> {
        Db::open_with_key(path, None)
    }

    /// Like [`Db::open`], for an encrypted database (`key`) or a plain one (`None`).
    pub fn open_with_key(
        path: &Path,
        key: Option<crate::encryption::DataKey>,
    ) -> anyhow::Result<Db> {
        let mut conn = Connection::open(path)
            .with_context(|| format!("cannot open the database {}", path.display()))?;
        if let Some(key) = &key {
            crate::encryption::apply_key(&conn, key)?;
        }
        configure(&conn)?;
        migrations::migrate(&mut conn, Some(path))?;
        log::info!(
            "database opened: {}{}",
            path.display(),
            if key.is_some() { " (encrypted)" } else { "" }
        );
        Ok(Db {
            path: path.to_path_buf(),
            conn: Mutex::new(conn),
            key,
        })
    }

    /// The key of an encrypted database.
    pub fn key(&self) -> Option<&crate::encryption::DataKey> {
        self.key.as_ref()
    }

    /// Opens an existing database **read-only**, without migrating it (the assistant server,
    /// RUST/29). Refused when its schema is not the one this build knows: Paraige must open it
    /// once first.
    pub fn open_read_only(
        path: &Path,
        key: Option<crate::encryption::DataKey>,
    ) -> anyhow::Result<Db> {
        use rusqlite::OpenFlags;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("cannot open the database {}", path.display()))?;
        if let Some(key) = &key {
            crate::encryption::apply_key(&conn, key)?;
        }
        conn.pragma_update(None, "busy_timeout", 5000)?;
        let version: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let latest = migrations::latest_version();
        if version != latest {
            anyhow::bail!(
                "the database is at schema v{version}, this program expects v{latest}: \
                 open Paraige once to update it"
            );
        }
        Ok(Db {
            path: path.to_path_buf(),
            conn: Mutex::new(conn),
            key,
        })
    }

    /// Changes each time another connection commits (SQLite `data_version`): tells a
    /// long-running reader when to load the data again.
    pub fn data_version(&self) -> anyhow::Result<i64> {
        self.read(|conn| Ok(conn.pragma_query_value(None, "data_version", |row| row.get(0))?))
    }

    /// A fresh database in memory, for tests.
    pub fn open_in_memory() -> anyhow::Result<Db> {
        let mut conn = Connection::open_in_memory()?;
        configure(&conn)?;
        migrations::migrate(&mut conn, None)?;
        Ok(Db {
            path: PathBuf::from(":memory:"),
            conn: Mutex::new(conn),
            key: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Runs read-only work on the connection.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let conn = self.lock();
        f(&conn)
    }

    /// Runs `f` inside a transaction: commits if `f` returns `Ok`, rolls back otherwise
    /// (nothing is written).
    pub fn write<T>(&self, f: impl FnOnce(&Transaction) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let result = f(&tx)?; // on error, `tx` is dropped, which rolls back
        tx.commit()?;
        Ok(result)
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves the connection usable: SQLite rolled back.
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Name of the app's folder in the user's data directory.
const APP_DIR: &str = "Paraige";
/// Former name of the app (renamed in 2026-12): its folder and database are moved once.
const LEGACY_DIR: &str = "Bonum";
const LEGACY_DB: &str = "bonum.db";
const DB_FILE: &str = "paraige.db";

/// The app's folder in the user's data directory (macOS: `~/Library/Application
/// Support/Paraige`), created if needed. The data of the former name is moved there once.
pub fn app_data_dir() -> anyhow::Result<PathBuf> {
    let root = dirs::data_dir().context("no data directory on this system")?;
    prepare_data_dir(&root)
}

/// `root/Paraige`: moves `root/Bonum` there if `Paraige` does not exist yet, then renames
/// `bonum.db` (and its `-wal` / `-shm` files) to `paraige.db` if needed.
pub(crate) fn prepare_data_dir(root: &Path) -> anyhow::Result<PathBuf> {
    let dir = root.join(APP_DIR);
    let legacy = root.join(LEGACY_DIR);
    if !dir.exists() && legacy.is_dir() {
        std::fs::rename(&legacy, &dir)
            .with_context(|| format!("cannot move {} to {}", legacy.display(), dir.display()))?;
        log::info!("data moved from {} to {}", legacy.display(), dir.display());
    }
    if !dir.join(DB_FILE).exists() && dir.join(LEGACY_DB).exists() {
        for suffix in ["", "-wal", "-shm"] {
            let from = dir.join(format!("{LEGACY_DB}{suffix}"));
            if from.exists() {
                std::fs::rename(&from, dir.join(format!("{DB_FILE}{suffix}")))
                    .with_context(|| format!("cannot rename {}", from.display()))?;
            }
        }
        log::info!("database renamed to {DB_FILE}");
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    Ok(dir)
}

/// Database file location: `PARAIGE_DB_PATH` if set, otherwise `paraige.db` in the app's
/// folder (see `app_data_dir`). Creates the directory.
pub fn default_db_path() -> anyhow::Result<PathBuf> {
    let path = match std::env::var_os("PARAIGE_DB_PATH") {
        Some(path) => PathBuf::from(path),
        None => app_data_dir()?.join(DB_FILE),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    Ok(path)
}

/// Settings applied each time the database is opened.
fn configure(conn: &Connection) -> anyhow::Result<()> {
    // `journal_mode` returns the new mode ("memory" for an in-memory database).
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?; // off by default in SQLite!
    conn.pragma_update(None, "busy_timeout", 5000)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    Ok(())
}

/// Fails when an UPDATE or DELETE did not touch exactly one row (unknown id).
pub(crate) fn expect_one_row(changed: usize, what: &str, id: impl Display) -> anyhow::Result<()> {
    if changed != 1 {
        bail!("{what} {id} not found");
    }
    Ok(())
}

#[cfg(test)]
mod data_dir_tests {
    use super::*;

    #[test]
    fn the_former_folder_and_database_are_moved_once() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join(LEGACY_DIR);
        std::fs::create_dir_all(legacy.join("scripts")).unwrap();
        for name in ["bonum.db", "bonum.db-wal", "local.json", "scripts/x.lua"] {
            std::fs::write(legacy.join(name), name).unwrap();
        }
        let dir = prepare_data_dir(root.path()).unwrap();
        assert_eq!(dir, root.path().join(APP_DIR));
        assert!(!legacy.exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("paraige.db")).unwrap(),
            "bonum.db"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("paraige.db-wal")).unwrap(),
            "bonum.db-wal"
        );
        assert!(dir.join("local.json").exists() && dir.join("scripts/x.lua").exists());
        assert!(!dir.join("bonum.db").exists());
        // Second launch: nothing moves; a new "Bonum" folder is left alone.
        std::fs::create_dir_all(&legacy).unwrap();
        prepare_data_dir(root.path()).unwrap();
        assert!(legacy.exists());
    }

    #[test]
    fn a_fresh_install_gets_an_empty_folder() {
        let root = tempfile::tempdir().unwrap();
        let dir = prepare_data_dir(root.path()).unwrap();
        assert!(dir.is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
}
