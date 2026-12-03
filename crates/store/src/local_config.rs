//! `local.json`: settings that must never be in the database, because a database can be shared
//! or restored on another computer: API keys of the price providers (RUST/17) and the external
//! price programs (RUST/17b: a database must never be able to run a program). Readable by the
//! user only (mode 0600). The user's Lua scripts are in `scripts/`, in the same folder.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use paraige_core::price_fetch::{ApiKeys, CommandSpec, DEFAULT_COMMAND_TIMEOUT_S};
use serde::{Deserialize, Serialize};

/// API key providers, as stored in `api_keys`.
pub const EODHD: &str = "eodhd";
pub const COINGECKO: &str = "coingecko";

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocalConfig {
    /// Provider -> key. Never logged (`Debug` is only used in tests).
    #[serde(default)]
    pub api_keys: BTreeMap<String, String>,
    /// External price programs, by name.
    #[serde(default)]
    pub commands: BTreeMap<String, StoredCommand>,
}

/// An external price program, as written in `local.json`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredCommand {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Seconds; missing: 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_s: Option<u64>,
}

impl StoredCommand {
    pub fn spec(&self) -> CommandSpec {
        CommandSpec {
            program: self.program.clone(),
            args: self.args.clone(),
            timeout_s: self.timeout_s.unwrap_or(DEFAULT_COMMAND_TIMEOUT_S),
        }
    }
}

impl LocalConfig {
    pub fn api_keys(&self) -> ApiKeys {
        let key = |provider: &str| {
            self.api_keys
                .get(provider)
                .map(|key| key.trim().to_string())
                .filter(|key| !key.is_empty())
        };
        ApiKeys {
            eodhd: key(EODHD),
            coingecko: key(COINGECKO),
        }
    }

    pub fn command_specs(&self) -> BTreeMap<String, CommandSpec> {
        self.commands
            .iter()
            .map(|(name, command)| (name.clone(), command.spec()))
            .collect()
    }

    /// Sets (or removes, with `None` or an empty key) the key of a provider.
    pub fn set_api_key(&mut self, provider: &str, key: Option<&str>) {
        match key.map(str::trim).filter(|key| !key.is_empty()) {
            Some(key) => {
                self.api_keys.insert(provider.to_string(), key.to_string());
            }
            None => {
                self.api_keys.remove(provider);
            }
        }
    }
}

/// `PARAIGE_LOCAL_CONFIG` if set, otherwise `local.json` in the user's data directory
/// (macOS: `~/Library/Application Support/Paraige/local.json`).
pub fn default_path() -> anyhow::Result<PathBuf> {
    match std::env::var_os("PARAIGE_LOCAL_CONFIG") {
        Some(path) => Ok(PathBuf::from(path)),
        None => Ok(crate::db::app_data_dir()?.join("local.json")),
    }
}

/// Folder of the user's Lua scripts: `scripts/` next to `local.json`.
pub fn scripts_dir(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("scripts")
}

/// A program name: letters, digits, `-` and `_` (it is stored in the database as
/// `command:<name>`).
pub fn is_valid_command_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Arguments typed on one line: separated by spaces, `"…"` for one with spaces.
/// `/Users/me/argus.rb --fast "Ma voiture"` -> 3 arguments.
pub fn split_args(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    args
}

/// The reverse of `split_args`, to show arguments on one line.
pub fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.contains(char::is_whitespace) {
                format!("\"{arg}\"")
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Reads the file. Missing file: empty configuration.
pub fn load(path: &Path) -> anyhow::Result<LocalConfig> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            serde_json::from_str(&text).with_context(|| format!("invalid {}", path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(LocalConfig::default()),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// Writes the file (through a temporary file, then renamed), readable by the user only.
pub fn save(path: &Path, config: &LocalConfig) -> anyhow::Result<()> {
    use std::io::Write as _;

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    }
    let temporary = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(config)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // Owner only on macOS and Linux. On Windows, files in the user's profile are already
    // private to them.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .with_context(|| format!("cannot write {}", temporary.display()))?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn keys_round_trip_in_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Paraige").join("local.json");
        assert_eq!(load(&path).unwrap(), LocalConfig::default());

        let mut config = LocalConfig::default();
        config.set_api_key(EODHD, Some(" abc123 "));
        config.set_api_key(COINGECKO, Some("   "));
        save(&path, &config).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let loaded = load(&path).unwrap();
        assert_eq!(loaded.api_keys().eodhd.as_deref(), Some("abc123"));
        assert_eq!(loaded.api_keys().coingecko, None);

        let mut loaded = loaded;
        loaded.set_api_key(EODHD, None);
        assert!(loaded.api_keys.is_empty());
    }

    #[test]
    fn commands_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.json");
        std::fs::write(
            &path,
            r#"{"commands":{"argus":{"program":"/usr/bin/ruby","args":["argus.rb"]}}}"#,
        )
        .unwrap();
        let config = load(&path).unwrap();
        let specs = config.command_specs();
        assert_eq!(specs["argus"].args, ["argus.rb"]);
        assert_eq!(specs["argus"].timeout_s, 60);
        save(&path, &config).unwrap();
        assert_eq!(load(&path).unwrap(), config);
        assert_eq!(scripts_dir(&path), dir.path().join("scripts"));
        assert!(is_valid_command_name("argus-v2"));
        assert!(!is_valid_command_name("../x"));
        assert!(!is_valid_command_name(""));
    }

    #[test]
    fn arguments_on_one_line() {
        let args = split_args(r#"  /Users/me/argus.rb --fast "Ma voiture"  "" "#);
        assert_eq!(args, ["/Users/me/argus.rb", "--fast", "Ma voiture", ""]);
        assert_eq!(split_args(&join_args(&args)), args);
        assert!(split_args("   ").is_empty());
    }

    #[test]
    fn an_invalid_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(&path).is_err());
    }
}
