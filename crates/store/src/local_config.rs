//! `local.json`: settings that must never be in the database, because a database can be shared
//! or restored on another computer: API keys of the price providers (RUST/17), the external
//! price programs (RUST/17b: a database must never be able to run a program) and the Enable
//! Banking application (RUST/27). Readable by the user only (mode 0600). The user's Lua scripts
//! are in `scripts/`, in the same folder.
//!
//! The secrets (API keys, Enable Banking key) are kept in the system keyring (RUST/32): the file
//! holds them sealed (XChaCha20-Poly1305) with a random key, and only that key is in the keyring.
//! One entry whatever the number of secrets, and no size limit (an RSA 4096 key in PEM does not
//! fit in a Windows credential). Without a keyring, or when the user chooses so, they are in
//! clear in the file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context as _, anyhow, bail};
use data_encoding::HEXLOWER;
use paraige_core::price_fetch::{ApiKeys, CommandSpec, DEFAULT_COMMAND_TIMEOUT_S};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::encryption::{self, DataKey, KeyStore, SystemKeyStore};

/// API key providers, as stored in `api_keys`.
pub const EODHD: &str = "eodhd";
pub const COINGECKO: &str = "coingecko";

#[derive(Debug, Default, Clone, PartialEq)]
pub struct LocalConfig {
    /// Provider -> key. Never logged (`Debug` is only used in tests).
    pub api_keys: BTreeMap<String, String>,
    /// External price programs, by name.
    pub commands: BTreeMap<String, StoredCommand>,
    /// The user's own Enable Banking application (RUST/27). Never logged.
    pub enable_banking: Option<EbCredentials>,
    /// The user chose to keep the secrets in clear in the file rather than in the keyring.
    pub secrets_in_file: bool,
    /// Keyring entry of the key the secrets are sealed with, kept from one save to the next.
    keyring_id: Option<String>,
    /// Sealed secrets that could not be opened, and why. Written back unchanged as long as no
    /// secret is entered: a locked keyring or a refused access loses nothing.
    unreadable: Option<(Sealed, Unreadable)>,
}

/// Where the secrets are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretsPlace {
    /// No secret saved.
    Nowhere,
    /// Sealed in the file, with a key kept in the system keyring.
    Keyring,
    /// In clear in the file: chosen by the user, or no keyring on this computer.
    File,
    /// Sealed, but they cannot be opened.
    Unreadable(Unreadable),
}

/// Why sealed secrets cannot be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadable {
    /// This computer has no keyring (Linux without Secret Service), or it is not used
    /// (`PARAIGE_NO_KEYRING`).
    NoKeyring,
    /// The keyring has no such entry: another computer, or a keyring reset.
    KeyMissing,
    /// The keyring answered with an error (access refused, keyring locked).
    Refused(String),
    /// The key does not open them: the file was changed or damaged.
    Damaged,
}

/// The file as written. The secrets are either in clear (`api_keys`, `enable_banking`) or in
/// `sealed`.
#[derive(Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    api_keys: BTreeMap<String, String>,
    #[serde(default)]
    commands: BTreeMap<String, StoredCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enable_banking: Option<EbCredentials>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sealed: Option<Sealed>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    secrets_in_file: bool,
}

/// The secrets sealed with the key of the keyring entry `keyring_id` (Base64).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Sealed {
    keyring_id: String,
    nonce: String,
    data: String,
}

/// What `Sealed` holds.
#[derive(Default, Serialize, Deserialize)]
struct Secrets {
    #[serde(default)]
    api_keys: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enable_banking: Option<EbCredentials>,
}

/// Identifier and private key (PEM content) of an Enable Banking application.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct EbCredentials {
    pub application_id: String,
    pub private_key_pem: String,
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
    /// An API key or the Enable Banking application is saved.
    pub fn has_secrets(&self) -> bool {
        !self.api_keys.is_empty() || self.enable_banking.is_some()
    }

    pub fn secrets_place(&self) -> SecretsPlace {
        if let Some((_, why)) = &self.unreadable
            && !self.has_secrets()
        {
            return SecretsPlace::Unreadable(why.clone());
        }
        match (self.has_secrets(), &self.keyring_id) {
            (false, _) => SecretsPlace::Nowhere,
            (true, Some(_)) => SecretsPlace::Keyring,
            (true, None) => SecretsPlace::File,
        }
    }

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

// --- Keyring -------------------------------------------------------------------------------

/// The system keyring for the secrets, or None: no keyring on this computer, or
/// `PARAIGE_NO_KEYRING` set (synthetic data: screenshots, demos). Never in the tests.
pub fn system_keyring() -> Option<&'static dyn KeyStore> {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    static STORE: CachedKeyStore = CachedKeyStore(Mutex::new(BTreeMap::new()));
    if cfg!(test) {
        return None;
    }
    let available = *AVAILABLE.get_or_init(|| {
        std::env::var_os("PARAIGE_NO_KEYRING").is_none() && SystemKeyStore::available()
    });
    available.then_some(&STORE as &dyn KeyStore)
}

/// The system keyring, each key read once per run: `local.json` is read often (each price
/// update, each bank synchronisation), and on macOS a read may ask the user.
struct CachedKeyStore(Mutex<BTreeMap<String, DataKey>>);

impl KeyStore for CachedKeyStore {
    fn get(&self, id: &str) -> anyhow::Result<Option<DataKey>> {
        if let Some(key) = self.0.lock().expect("lock").get(id) {
            return Ok(Some(key.clone()));
        }
        let key = SystemKeyStore.get(id)?;
        if let Some(key) = &key {
            self.0
                .lock()
                .expect("lock")
                .insert(id.to_string(), key.clone());
        }
        Ok(key)
    }

    /// Written, then read back from the keyring itself: one that accepts a key without keeping
    /// it must not take the secrets with it.
    fn set(&self, id: &str, key: &DataKey) -> anyhow::Result<()> {
        SystemKeyStore.set(id, key)?;
        if SystemKeyStore.get(id)?.as_ref() != Some(key) {
            bail!("the keyring did not keep the key");
        }
        self.0
            .lock()
            .expect("lock")
            .insert(id.to_string(), key.clone());
        Ok(())
    }

    fn delete(&self, id: &str) -> anyhow::Result<()> {
        self.0.lock().expect("lock").remove(id);
        SystemKeyStore.delete(id)
    }
}

/// A new keyring entry name: `secrets-` and 32 hex digits (several data folders apart).
fn new_keyring_id() -> anyhow::Result<String> {
    let mut id = [0u8; 16];
    getrandom::getrandom(&mut id).map_err(|error| anyhow!("no random source: {error}"))?;
    Ok(format!("secrets-{}", HEXLOWER.encode(&id)))
}

fn open_sealed(sealed: &Sealed, keyring: Option<&dyn KeyStore>) -> Result<Secrets, Unreadable> {
    let keyring = keyring.ok_or(Unreadable::NoKeyring)?;
    let key = keyring
        .get(&sealed.keyring_id)
        .map_err(|error| Unreadable::Refused(format!("{error:#}")))?
        .ok_or(Unreadable::KeyMissing)?;
    let plain = encryption::open_bytes(&key, &sealed.nonce, &sealed.data)
        .map_err(|_| Unreadable::Damaged)?;
    serde_json::from_slice(&plain).map_err(|_| Unreadable::Damaged)
}

/// The secrets of `config` sealed: with the key already used when it can be read, otherwise
/// with a new key under a new entry (an entry that cannot be read is left alone).
fn seal_secrets(config: &LocalConfig, keyring: &dyn KeyStore) -> anyhow::Result<Sealed> {
    let current = match (&config.keyring_id, &config.unreadable) {
        (Some(id), None) => keyring.get(id)?.map(|key| (id.clone(), key)),
        _ => None,
    };
    let (keyring_id, key) = match current {
        Some(current) => current,
        None => {
            let id = new_keyring_id()?;
            let key = DataKey::generate()?;
            keyring
                .set(&id, &key)
                .context("cannot write in the keyring")?;
            (id, key)
        }
    };
    let secrets = Secrets {
        api_keys: config.api_keys.clone(),
        enable_banking: config.enable_banking.clone(),
    };
    let plain = Zeroizing::new(serde_json::to_vec(&secrets)?);
    let (nonce, data) = encryption::seal_bytes(&key, &plain)?;
    Ok(Sealed {
        keyring_id,
        nonce,
        data,
    })
}

// --- Reading and writing ---------------------------------------------------------------------

/// Reads the file, the secrets opened with the system keyring. Missing file: empty
/// configuration. Secrets that cannot be opened do not make it fail (`secrets_place`).
pub fn load(path: &Path) -> anyhow::Result<LocalConfig> {
    load_with(path, system_keyring())
}

/// Writes the file, the secrets sealed with a key in the system keyring (or in clear: no
/// keyring, or `secrets_in_file`).
pub fn save(path: &Path, config: &LocalConfig) -> anyhow::Result<()> {
    save_with(path, config, system_keyring())
}

/// Secrets still in clear go to the keyring: first start of this version, or a keyring that
/// became available. Not when the user chose the file. Ok(true): moved.
pub fn move_secrets_to_keyring(path: &Path) -> anyhow::Result<bool> {
    move_with(path, system_keyring())
}

/// `load` with a given keyring (None: no keyring).
pub fn load_with(path: &Path, keyring: Option<&dyn KeyStore>) -> anyhow::Result<LocalConfig> {
    let stored: Stored = match std::fs::read_to_string(path) {
        Ok(text) => {
            serde_json::from_str(&text).with_context(|| format!("invalid {}", path.display()))?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LocalConfig::default());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("cannot read {}", path.display()));
        }
    };
    let mut config = LocalConfig {
        api_keys: stored.api_keys,
        commands: stored.commands,
        enable_banking: stored.enable_banking,
        secrets_in_file: stored.secrets_in_file,
        keyring_id: None,
        unreadable: None,
    };
    if let Some(sealed) = stored.sealed {
        match open_sealed(&sealed, keyring) {
            Ok(secrets) => {
                config.api_keys = secrets.api_keys;
                config.enable_banking = secrets.enable_banking;
                config.keyring_id = Some(sealed.keyring_id);
            }
            Err(why) => {
                log::warn!(
                    "the secrets of {} cannot be opened: {why:?}",
                    path.display()
                );
                config.unreadable = Some((sealed, why));
            }
        }
    }
    Ok(config)
}

/// `save` with a given keyring (None: no keyring).
pub fn save_with(
    path: &Path,
    config: &LocalConfig,
    keyring: Option<&dyn KeyStore>,
) -> anyhow::Result<()> {
    let mut stored = Stored {
        commands: config.commands.clone(),
        secrets_in_file: config.secrets_in_file,
        ..Stored::default()
    };
    // Entry no longer used once the file is written (secrets removed, or put in clear).
    let mut unused_entry = None;
    if !config.has_secrets() {
        match &config.unreadable {
            Some((sealed, _)) => stored.sealed = Some(sealed.clone()),
            None => unused_entry = config.keyring_id.clone(),
        }
    } else if let (Some(keyring), false) = (keyring, config.secrets_in_file) {
        stored.sealed = Some(seal_secrets(config, keyring)?);
    } else {
        stored.api_keys = config.api_keys.clone();
        stored.enable_banking = config.enable_banking.clone();
        if config.secrets_in_file {
            unused_entry = config.keyring_id.clone();
        }
    }
    write_file(path, &stored)?;
    if let (Some(id), Some(keyring)) = (unused_entry, keyring)
        && let Err(error) = keyring.delete(&id)
    {
        log::warn!("cannot remove the keyring entry of the secrets: {error:#}");
    }
    Ok(())
}

/// `move_secrets_to_keyring` with a given keyring. Read back after writing: if the secrets do
/// not come back the same, the file in clear is written again.
pub fn move_with(path: &Path, keyring: Option<&dyn KeyStore>) -> anyhow::Result<bool> {
    let Some(keyring) = keyring else {
        return Ok(false);
    };
    let config = load_with(path, Some(keyring))?;
    if config.secrets_in_file || config.secrets_place() != SecretsPlace::File {
        return Ok(false);
    }
    save_with(path, &config, Some(keyring))?;
    let back = load_with(path, Some(keyring))?;
    if back.api_keys != config.api_keys || back.enable_banking != config.enable_banking {
        save_with(path, &config, None)?;
        bail!("the secrets read back from the keyring differ: left in the file");
    }
    Ok(true)
}

/// Writes the file (through a temporary file, then renamed), readable by the user only.
fn write_file(path: &Path, config: &Stored) -> anyhow::Result<()> {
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
    use crate::encryption::MemoryKeyStore;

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

    fn with_secrets() -> LocalConfig {
        let mut config = LocalConfig::default();
        config.set_api_key(EODHD, Some("eod-secret"));
        config.enable_banking = Some(EbCredentials {
            application_id: "app-1".into(),
            private_key_pem: "-----BEGIN PRIVATE KEY-----\npem-secret\n".into(),
        });
        config.commands.insert(
            "argus".into(),
            StoredCommand {
                program: "/usr/bin/ruby".into(),
                ..StoredCommand::default()
            },
        );
        config
    }

    fn file_text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn secrets_are_sealed_with_a_key_in_the_keyring() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.json");
        let keyring = MemoryKeyStore::default();
        let config = with_secrets();
        save_with(&path, &config, Some(&keyring)).unwrap();

        let text = file_text(&path);
        assert!(!text.contains("eod-secret") && !text.contains("pem-secret"));
        assert!(text.contains("sealed") && text.contains("/usr/bin/ruby"));
        let loaded = load_with(&path, Some(&keyring)).unwrap();
        assert_eq!(loaded.api_keys, config.api_keys);
        assert_eq!(loaded.enable_banking, config.enable_banking);
        assert_eq!(loaded.secrets_place(), SecretsPlace::Keyring);

        // Saved again: same entry, same key.
        let id = loaded.keyring_id.clone().unwrap();
        save_with(&path, &loaded, Some(&keyring)).unwrap();
        assert_eq!(
            load_with(&path, Some(&keyring)).unwrap().keyring_id,
            Some(id.clone())
        );

        // All secrets removed: nothing sealed, entry removed.
        let mut emptied = loaded;
        emptied.api_keys.clear();
        emptied.enable_banking = None;
        save_with(&path, &emptied, Some(&keyring)).unwrap();
        assert!(!file_text(&path).contains("sealed"));
        assert_eq!(keyring.get(&id).unwrap(), None);
        assert_eq!(
            load_with(&path, Some(&keyring)).unwrap().secrets_place(),
            SecretsPlace::Nowhere
        );
    }

    #[test]
    fn without_keyring_or_by_choice_the_secrets_stay_in_clear() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.json");
        save_with(&path, &with_secrets(), None).unwrap();
        assert!(file_text(&path).contains("eod-secret"));
        assert_eq!(
            load_with(&path, None).unwrap().secrets_place(),
            SecretsPlace::File
        );

        // In the keyring, then back to the file by choice: the entry is removed.
        let keyring = MemoryKeyStore::default();
        save_with(&path, &with_secrets(), Some(&keyring)).unwrap();
        let mut config = load_with(&path, Some(&keyring)).unwrap();
        let id = config.keyring_id.clone().unwrap();
        config.secrets_in_file = true;
        save_with(&path, &config, Some(&keyring)).unwrap();
        assert!(file_text(&path).contains("pem-secret"));
        assert_eq!(keyring.get(&id).unwrap(), None);
        let config = load_with(&path, Some(&keyring)).unwrap();
        assert!(config.secrets_in_file);
        assert_eq!(config.secrets_place(), SecretsPlace::File);
        assert!(!move_with(&path, Some(&keyring)).unwrap());
    }

    #[test]
    fn secrets_that_cannot_be_opened_are_kept_until_new_ones_are_entered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.json");
        let keyring = MemoryKeyStore::default();
        save_with(&path, &with_secrets(), Some(&keyring)).unwrap();
        let sealed = file_text(&path);

        // Another computer: no entry. The programs are still read.
        let other = MemoryKeyStore::default();
        let config = load_with(&path, Some(&other)).unwrap();
        assert_eq!(
            config.secrets_place(),
            SecretsPlace::Unreadable(Unreadable::KeyMissing)
        );
        assert!(config.api_keys.is_empty() && config.commands.contains_key("argus"));
        assert_eq!(
            load_with(&path, None).unwrap().secrets_place(),
            SecretsPlace::Unreadable(Unreadable::NoKeyring)
        );

        // A program added meanwhile: the sealed secrets are written back as they were.
        let mut config = config;
        config.commands.remove("argus");
        save_with(&path, &config, Some(&other)).unwrap();
        let back = load_with(&path, Some(&keyring)).unwrap();
        assert_eq!(back.api_keys, with_secrets().api_keys);
        assert!(back.commands.is_empty());

        // A key entered again: it replaces them, under a new entry.
        let mut config = load_with(&path, Some(&other)).unwrap();
        config.set_api_key(COINGECKO, Some("cg-new"));
        save_with(&path, &config, Some(&other)).unwrap();
        let back = load_with(&path, Some(&other)).unwrap();
        assert_eq!(back.api_keys().coingecko.as_deref(), Some("cg-new"));
        assert_eq!(back.api_keys().eodhd, None);
        assert_ne!(file_text(&path), sealed);
    }

    #[test]
    fn a_changed_file_is_damaged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.json");
        let keyring = MemoryKeyStore::default();
        save_with(&path, &with_secrets(), Some(&keyring)).unwrap();
        let mut stored: serde_json::Value = serde_json::from_str(&file_text(&path)).unwrap();
        let data = stored["sealed"]["data"].as_str().unwrap().to_string();
        let changed = if data.starts_with('A') { "B" } else { "A" };
        stored["sealed"]["data"] = format!("{changed}{}", &data[1..]).into();
        std::fs::write(&path, stored.to_string()).unwrap();
        assert_eq!(
            load_with(&path, Some(&keyring)).unwrap().secrets_place(),
            SecretsPlace::Unreadable(Unreadable::Damaged)
        );
    }

    #[test]
    fn clear_secrets_move_to_the_keyring() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.json");
        // A file of an earlier version.
        std::fs::write(
            &path,
            r#"{"api_keys":{"eodhd":"eod-secret"},"commands":{},"enable_banking":{"application_id":"app-1","private_key_pem":"pem-secret"}}"#,
        )
        .unwrap();
        let keyring = MemoryKeyStore::default();
        assert!(!move_with(&path, None).unwrap());
        assert!(move_with(&path, Some(&keyring)).unwrap());
        let text = file_text(&path);
        assert!(!text.contains("eod-secret") && !text.contains("pem-secret"));
        let config = load_with(&path, Some(&keyring)).unwrap();
        assert_eq!(config.api_keys().eodhd.as_deref(), Some("eod-secret"));
        assert_eq!(config.enable_banking.unwrap().private_key_pem, "pem-secret");
        assert!(!move_with(&path, Some(&keyring)).unwrap());
    }

    #[test]
    fn an_invalid_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(&path).is_err());
    }
}
