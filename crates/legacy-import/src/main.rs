//! One-shot copy of the Kotlin app's PostgreSQL database into a Paraige SQLite file
//! (RUST/05-legacy-import.md). PostgreSQL is only ever **read**.
//!
//! ```text
//! PGPASSWORD=… cargo run -p paraige-legacy-import --release -- \
//!     --pg "host=localhost port=5432 user=alex dbname=bonum_dev" [--sqlite PATH] [--force]
//! ```

mod checks;
mod copy;
mod legacy;
mod pg;

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context as _, bail};
use paraige_core::Timestamp;
use paraige_store::Db;

struct Options {
    pg: String,
    sqlite: PathBuf,
    force: bool,
}

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let options = parse_args()?;
    let started = Instant::now();

    prepare_target(&options.sqlite, options.force)?;
    let mut postgres = pg::Postgres::connect(&options.pg)?;
    let db = Db::open(&options.sqlite)?;

    let result = postgres.read(|pg| {
        db.write(|sqlite| {
            let copied = copy::copy_all(pg, sqlite)?;
            checks::run(pg, sqlite, &copied)
        })
    });
    let report = match result {
        Ok(report) => report,
        Err(error) => {
            drop(db);
            remove_database(&options.sqlite)?;
            return Err(error.context("import failed, the SQLite file was removed"));
        }
    };
    drop(db);

    for line in report {
        println!("{line}");
    }
    let size = std::fs::metadata(&options.sqlite)
        .map(|m| m.len())
        .unwrap_or(0);
    println!();
    println!("file: {} ({} KB)", options.sqlite.display(), size / 1024);
    println!("done in {:.1}s", started.elapsed().as_secs_f64());
    println!("Until milestone M3, this SQLite database is disposable: re-run the import at will.");
    Ok(())
}

/// Refuses to overwrite a database holding data unless `--force` is given; with `--force`,
/// backs it up next to it (`.bak-YYYYMMDD-HHMMSS`) then removes it.
fn prepare_target(path: &Path, force: bool) -> anyhow::Result<()> {
    if !path.exists() {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        return Ok(());
    }
    let db = Db::open(path)?;
    let owners = db.read(paraige_store::owners::list)?.len();
    if owners == 0 {
        drop(db);
        return remove_database(path); // nothing worth keeping (at most the UI preferences)
    }
    if !force {
        bail!(
            "{} already contains data ({owners} owners). Close Paraige and re-run with --force \
             to replace it (a backup is made first).",
            path.display()
        );
    }
    let backup = PathBuf::from(format!("{}.bak-{}", path.display(), stamp()));
    db.read(|conn| paraige_store::backup::backup_to(conn, &backup))?;
    drop(db);
    println!("previous database backed up to {}", backup.display());
    remove_database(path)
}

/// Removes the SQLite file and its WAL companions.
fn remove_database(path: &Path) -> anyhow::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let file = PathBuf::from(format!("{}{suffix}", path.display()));
        if file.exists() {
            std::fs::remove_file(&file)
                .with_context(|| format!("cannot remove {}", file.display()))?;
        }
    }
    Ok(())
}

/// "20261201-143005" (UTC).
fn stamp() -> String {
    let now = Timestamp::now().to_string(); // 2026-12-01T14:30:05.123Z
    now.get(..19)
        .unwrap_or(&now)
        .replace(['-', ':'], "")
        .replace('T', "-")
}

fn parse_args() -> anyhow::Result<Options> {
    let mut pg = None;
    let mut sqlite = None;
    let mut force = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--force" => force = true,
            "--pg" => pg = Some(args.next().context("missing value after --pg")?),
            "--sqlite" => {
                sqlite = Some(expand_home(
                    &args.next().context("missing value after --sqlite")?,
                ))
            }
            _ => bail!("unknown option {arg} (expected --pg, --sqlite, --force)"),
        }
    }
    let sqlite = match sqlite {
        Some(path) => path,
        None => paraige_store::default_db_path()?,
    };
    Ok(Options {
        pg: pg
            .context("--pg is required, e.g. --pg \"host=localhost user=alex dbname=bonum_dev\"")?,
        sqlite,
        force,
    })
}

/// "~/x" -> "$HOME/x" (useful when the path is quoted and the shell did not expand it).
fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(path),
    }
}
