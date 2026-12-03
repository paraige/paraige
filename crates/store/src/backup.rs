//! Copy of the whole database to another file.

use std::path::Path;

use anyhow::{Context as _, bail};
use rusqlite::Connection;

/// Writes a consistent copy of the database to `dest` (`VACUUM INTO`). `dest` must not exist.
/// Must not be called inside a transaction: use `Db::read`, not `Db::write`.
pub fn backup_to(conn: &Connection, dest: &Path) -> anyhow::Result<()> {
    if dest.exists() {
        bail!("backup file already exists: {}", dest.display());
    }
    let dest_text = dest
        .to_str()
        .with_context(|| format!("backup path is not valid UTF-8: {}", dest.display()))?;
    conn.execute("VACUUM INTO ?1", [dest_text])
        .with_context(|| format!("cannot back up the database to {}", dest.display()))?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Automatic backups and restore (RUST/25-distribution.md §2)
// ---------------------------------------------------------------------------------------------

use std::path::PathBuf;

use paraige_core::Date;
use rusqlite::OpenFlags;

/// File waiting to replace the database at the next start (see `apply_pending_restore`).
pub const RESTORE_PENDING: &str = "restore-pending.db";

/// Folder of the backups: `backups/` next to the database.
pub fn backups_dir(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .map_or_else(|| PathBuf::from("backups"), |dir| dir.join("backups"))
}

/// "paraige-2026-12-02.db": name of the automatic backup of a day.
pub fn auto_backup_name(date: Date) -> String {
    format!("paraige-{date}.db")
}

/// Whether `name` is an automatic backup ("paraige-AAAA-MM-JJ.db"): only those are pruned.
fn is_auto_backup(name: &str) -> bool {
    name.strip_prefix("paraige-")
        .and_then(|rest| rest.strip_suffix(".db"))
        .is_some_and(|date| date.parse::<Date>().is_ok())
}

/// A backup file of the `backups/` folder.
#[derive(Debug, Clone, PartialEq)]
pub struct BackupFile {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub modified: Option<std::time::SystemTime>,
}

/// Every `.db` file of the folder, most recent first.
pub fn list_backups(dir: &Path) -> Vec<BackupFile> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<BackupFile> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".db") {
                return None;
            }
            let meta = entry.metadata().ok()?;
            Some(BackupFile {
                path: entry.path(),
                name,
                bytes: meta.len(),
                modified: meta.modified().ok(),
            })
        })
        .collect();
    files.sort_by(|a, b| b.modified.cmp(&a.modified).then(b.name.cmp(&a.name)));
    files
}

/// Makes today's automatic backup if it does not exist yet, then keeps only the `keep` most
/// recent automatic backups (other backups — before a migration, before a restore, saved by
/// hand — are never deleted). Returns the new file, if one was made.
pub fn auto_backup(
    conn: &Connection,
    db_path: &Path,
    today: Date,
    keep: usize,
) -> anyhow::Result<Option<PathBuf>> {
    let dir = backups_dir(db_path);
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let path = dir.join(auto_backup_name(today));
    let made = if path.exists() {
        None
    } else {
        backup_to(conn, &path)?;
        Some(path)
    };
    prune(&dir, keep)?;
    Ok(made)
}

/// Deletes the oldest automatic backups beyond `keep` (by date in the name).
pub fn prune(dir: &Path, keep: usize) -> anyhow::Result<usize> {
    let mut autos: Vec<String> = list_backups(dir)
        .into_iter()
        .map(|file| file.name)
        .filter(|name| is_auto_backup(name))
        .collect();
    // The date is in the name: newest first.
    autos.sort_by(|a, b| b.cmp(a));
    let mut deleted = 0;
    for name in autos.iter().skip(keep.max(1)) {
        std::fs::remove_file(dir.join(name))
            .with_context(|| format!("cannot delete the old backup {name}"))?;
        deleted += 1;
    }
    Ok(deleted)
}

/// Checks that `path` is a Paraige database this version can open: SQLite, schema not newer,
/// `integrity_check` ok.
pub fn check_backup_file(
    path: &Path,
    key: Option<&crate::encryption::DataKey>,
) -> anyhow::Result<()> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("cannot open {}", path.display()))?;
    // An encrypted backup opens with the key of the current database only (RUST/30).
    if crate::encryption::is_encrypted(path) {
        let key = key.ok_or_else(|| {
            anyhow::anyhow!("encrypted backup: it can only be restored into an encrypted database")
        })?;
        crate::encryption::apply_key(&conn, key)
            .map_err(|_| anyhow::anyhow!("encrypted with another key (from another computer?)"))?;
    }
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .context("not a database")?;
    if version == 0 {
        bail!("not a Paraige database (no schema version)");
    }
    let latest = crate::migrations::latest_version();
    if version > latest {
        bail!("made by a newer version of Paraige (schema v{version}, this one knows v{latest})");
    }
    let integrity: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        bail!("damaged database: {integrity}");
    }
    let has_tx: bool = conn
        .query_row(
            "SELECT COUNT(*) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'tx'",
            [],
            |row| row.get(0),
        )
        .context("not a database")?;
    if !has_tx {
        bail!("not a Paraige database");
    }
    Ok(())
}

/// Prepares a restore: `from` is checked, then copied next to the database as
/// `restore-pending.db`. It replaces the database at the next start.
pub fn stage_restore(
    db_path: &Path,
    from: &Path,
    key: Option<&crate::encryption::DataKey>,
) -> anyhow::Result<()> {
    check_backup_file(from, key)?;
    let pending = pending_path(db_path);
    std::fs::copy(from, &pending)
        .with_context(|| format!("cannot copy {} to {}", from.display(), pending.display()))?;
    Ok(())
}

fn pending_path(db_path: &Path) -> PathBuf {
    db_path.parent().map_or_else(
        || PathBuf::from(RESTORE_PENDING),
        |dir| dir.join(RESTORE_PENDING),
    )
}

/// At start, before the database is opened: if a restore is pending, the current database is
/// backed up (`backups/before-restore-<time>.db`), then replaced. Returns whether a restore
/// was applied. `key`: the current database is encrypted; a plain backup is then encrypted
/// before it replaces it (RUST/30).
pub fn apply_pending_restore(
    db_path: &Path,
    now: &str,
    key: Option<&crate::encryption::DataKey>,
) -> anyhow::Result<bool> {
    let pending = pending_path(db_path);
    if !pending.exists() {
        return Ok(false);
    }
    check_backup_file(&pending, key)?;
    if let Some(key) = key.filter(|_| !crate::encryption::is_encrypted(&pending)) {
        let encrypted = pending.with_extension("db.encrypting");
        let _ = std::fs::remove_file(&encrypted);
        let plain = Connection::open(&pending)?;
        crate::encryption::export(&plain, &encrypted, Some(key))?;
        drop(plain);
        std::fs::rename(&encrypted, &pending)?;
    }
    if db_path.exists() {
        let dir = backups_dir(db_path);
        std::fs::create_dir_all(&dir)?;
        let safety = dir.join(format!("before-restore-{now}.db"));
        // A consistent copy, write-ahead log included (encrypted like the database).
        let conn = Connection::open(db_path)?;
        if let Some(key) = key {
            crate::encryption::apply_key(&conn, key)?;
        }
        backup_to(&conn, &safety)?;
        drop(conn);
        for suffix in ["-wal", "-shm"] {
            let file = PathBuf::from(format!("{}{suffix}", db_path.display()));
            if file.exists() {
                std::fs::remove_file(&file)?;
            }
        }
    }
    std::fs::rename(&pending, db_path)
        .with_context(|| format!("cannot move {} to {}", pending.display(), db_path.display()))?;
    log::info!("database restored from a backup");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Db;

    fn date(y: i16, m: i8, d: i8) -> Date {
        Date::new(y, m, d).unwrap()
    }

    fn new_db(dir: &Path) -> (Db, PathBuf) {
        let path = dir.join("paraige.db");
        let db = Db::open(&path).unwrap();
        (db, path)
    }

    #[test]
    fn daily_backup_and_pruning() {
        let dir = tempfile::tempdir().unwrap();
        let (db, path) = new_db(dir.path());
        let backups = backups_dir(&path);
        // A manual backup and a migration backup: never pruned.
        std::fs::create_dir_all(&backups).unwrap();
        std::fs::write(backups.join("paraige-before-v3-x.db"), "x").unwrap();
        std::fs::write(backups.join("mine.db"), "x").unwrap();
        for day in 1..=5 {
            let made = db
                .read(|conn| auto_backup(conn, &path, date(2026, 12, day), 3))
                .unwrap();
            assert!(made.is_some());
        }
        // Same day again: nothing new.
        let again = db
            .read(|conn| auto_backup(conn, &path, date(2026, 12, 5), 3))
            .unwrap();
        assert!(again.is_none());
        let mut names: Vec<String> = list_backups(&backups).into_iter().map(|f| f.name).collect();
        names.sort();
        assert_eq!(
            names,
            [
                "mine.db",
                "paraige-2026-12-03.db",
                "paraige-2026-12-04.db",
                "paraige-2026-12-05.db",
                "paraige-before-v3-x.db",
            ]
        );
        check_backup_file(&backups.join("paraige-2026-12-05.db"), None).unwrap();
        assert!(check_backup_file(&backups.join("mine.db"), None).is_err());
    }

    #[test]
    fn restore_replaces_the_database_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let (db, path) = new_db(dir.path());
        db.write(|conn| crate::owners::insert(conn, "Alex").map(|_| ()))
            .unwrap();
        let saved = dir.path().join("saved.db");
        db.read(|conn| backup_to(conn, &saved)).unwrap();
        db.write(|conn| crate::owners::insert(conn, "Eva").map(|_| ()))
            .unwrap();
        drop(db);

        stage_restore(&path, &saved, None).unwrap();
        assert!(apply_pending_restore(&path, "20261202-1200", None).unwrap());
        assert!(
            !apply_pending_restore(&path, "x", None).unwrap(),
            "only once"
        );
        let db = Db::open(&path).unwrap();
        let owners = db.read(crate::owners::list).unwrap();
        assert_eq!(owners.len(), 1, "back to the saved state");
        // The replaced database was kept.
        let safety = backups_dir(&path).join("before-restore-20261202-1200.db");
        let kept = Db::open(&safety).unwrap();
        assert_eq!(kept.read(crate::owners::list).unwrap().len(), 2);
    }

    #[test]
    fn a_wrong_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = new_db(dir.path());
        let text = dir.path().join("notes.db");
        std::fs::write(&text, "hello").unwrap();
        assert!(stage_restore(&path, &text, None).is_err());
        assert!(!pending_path(&path).exists());
    }
}
