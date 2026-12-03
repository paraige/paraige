//! The database, read-only, and its data in memory: loaded on the first call, loaded again when
//! Paraige has written since (SQLite `data_version`). Each call is checked against the
//! settings (`mcp.enabled`) and noted in `logs/paraige-mcp.last` for the Settings page.

use std::path::{Path, PathBuf};

use paraige_core::settings::Settings;
use paraige_core::snapshot::Snapshot;
use paraige_store::Db;
use serde_json::{Value, json};

use crate::tools::{self, Context};

/// `logs/` next to the database.
pub fn logs_dir(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
        .join("logs")
}

pub struct Server {
    db_path: PathBuf,
    db: Option<Db>,
    loaded: Option<Loaded>,
}

struct Loaded {
    data_version: i64,
    snapshot: Snapshot,
    settings: Settings,
}

impl Server {
    pub fn new(db_path: PathBuf) -> Server {
        Server {
            db_path,
            db: None,
            loaded: None,
        }
    }

    /// Runs a tool. `Err`: a message for the assistant (disabled, database missing, bad
    /// arguments…).
    pub fn call(&mut self, name: &str, arguments: &Value) -> Result<Value, String> {
        let loaded = self.load().map_err(|error| format!("{error:#}"))?;
        if !loaded.settings.mcp_enabled {
            return Err("The assistant is turned off in Paraige: Settings › Assistant.".into());
        }
        let context = Context {
            s: &loaded.snapshot,
            settings: &loaded.settings,
            today: paraige_core::dates::today(),
            aggregates_only: loaded.settings.mcp_aggregates_only,
        };
        let result = tools::call(name, arguments, &context);
        log::info!(
            "tool {name}: {}",
            if result.is_ok() { "ok" } else { "error" }
        );
        self.note_access(name);
        result
    }

    /// The data, loaded again when another connection (Paraige) has committed since.
    fn load(&mut self) -> anyhow::Result<&Loaded> {
        if self.db.is_none() {
            // An encrypted database (RUST/30) opens with the key of the system keyring; one
            // protected by a password cannot be opened here.
            use paraige_store::encryption::{SystemKeyStore, Unlock, how_to_open};
            let key = match how_to_open(&self.db_path, &SystemKeyStore)? {
                Unlock::Plain => None,
                Unlock::Key(key) => Some(key),
                Unlock::NeedPassword(_) => anyhow::bail!(
                    "The Paraige database is protected by a password: the assistant is not \
                     available in this mode (Paraige › Settings › Data)."
                ),
                Unlock::NeedRecovery(_) => anyhow::bail!(
                    "The key of the encrypted Paraige database is not in this computer's \
                     keyring: open Paraige once and enter the recovery key."
                ),
            };
            self.db = Some(Db::open_read_only(&self.db_path, key)?);
        }
        let db = self.db.as_ref().expect("opened above");
        let version = db.data_version()?;
        let stale = self
            .loaded
            .as_ref()
            .is_none_or(|loaded| loaded.data_version != version);
        if stale {
            let snapshot = paraige_store::snapshot::load(db)?;
            let pairs = db.read(paraige_store::settings::load_all)?;
            self.loaded = Some(Loaded {
                data_version: version,
                snapshot,
                settings: Settings::from_pairs(&pairs),
            });
        }
        Ok(self.loaded.as_ref().expect("loaded above"))
    }

    /// When and which tool: shown in Settings › Assistant ("Dernier accès"). Best effort.
    fn note_access(&self, tool: &str) {
        let note = json!({ "at": jiff::Timestamp::now().to_string(), "tool": tool });
        let _ = std::fs::write(
            logs_dir(&self.db_path).join("paraige-mcp.last"),
            note.to_string(),
        );
    }
}
