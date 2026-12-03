//! Logs (RUST/25-distribution.md §3): to the terminal in debug builds, to
//! `<data folder>/logs/paraige.log` in release builds (or when `PARAIGE_LOG_FILE` is set).
//! Never an amount or a label at the `info` level (RUST/00).

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

/// Size above which the log is rotated at start: `paraige.log` → `.1` → `.2` (dropped after).
const MAX_BYTES: u64 = 5 * 1024 * 1024;
const FILE: &str = "paraige.log";

/// The logs folder: `logs/` next to the database.
pub fn logs_dir(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
        .join("logs")
}

pub fn init() {
    let mut builder = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info,paraige=debug"),
    );
    let to_file = !cfg!(debug_assertions) || std::env::var_os("PARAIGE_LOG_FILE").is_some();
    if to_file && let Some(file) = open_log_file() {
        builder.target(env_logger::Target::Pipe(Box::new(file)));
    }
    builder.init();
    // A crash leaves a trace in the log, not only on a terminal nobody sees.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {info}");
        default_hook(info);
    }));
    log::info!("Paraige {} starting", env!("CARGO_PKG_VERSION"));
}

fn open_log_file() -> Option<fs::File> {
    let dir = logs_dir(&paraige_store::default_db_path().ok()?);
    fs::create_dir_all(&dir).ok()?;
    rotate(&dir, MAX_BYTES);
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(FILE))
        .ok()
}

/// Above `max` bytes: `.1` becomes `.2`, the log becomes `.1`; a new log starts empty.
fn rotate(dir: &Path, max: u64) {
    let log = dir.join(FILE);
    let too_big = fs::metadata(&log).map(|m| m.len() > max).unwrap_or(false);
    if !too_big {
        return;
    }
    let first = dir.join(format!("{FILE}.1"));
    let second = dir.join(format!("{FILE}.2"));
    if first.exists() {
        let _ = fs::rename(&first, &second);
    }
    let _ = fs::rename(&log, &first);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_log_is_rotated_and_two_old_ones_are_kept() {
        let dir = std::env::temp_dir().join(format!("paraige-logs-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, text: &str| fs::write(dir.join(name), text).unwrap();
        let read = |name: &str| fs::read_to_string(dir.join(name)).ok();

        write(FILE, "small");
        rotate(&dir, 10);
        assert_eq!(read(FILE).as_deref(), Some("small"));

        write(FILE, "first big log");
        rotate(&dir, 10);
        write(FILE, "second big log");
        rotate(&dir, 10);
        write(FILE, "third big log");
        rotate(&dir, 10);
        assert_eq!(read(FILE), None);
        assert_eq!(read("paraige.log.1").as_deref(), Some("third big log"));
        assert_eq!(read("paraige.log.2").as_deref(), Some("second big log"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
