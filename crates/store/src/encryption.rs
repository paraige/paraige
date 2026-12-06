//! Encryption of the database (RUST/30-chiffrement-base.md), with SQLCipher.
//!
//! The database is encrypted with a random 256-bit **data key**. That key is never derived from
//! a password: it is either kept in the system keyring (macOS Keychain, Windows Credential
//! Manager, Linux Secret Service), or sealed with a key derived from the user's password
//! (Argon2id + XChaCha20-Poly1305) in `paraige.key`, next to the database. Changing the password
//! only seals the data key again. The data key itself, written in groups of letters, is the
//! **recovery key**.
//!
//! `paraige.key` (JSON) tells how the database is opened: absent = not encrypted.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context as _, anyhow, bail};
use chacha20poly1305::aead::{Aead as _, KeyInit as _};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use data_encoding::{BASE32_NOPAD, BASE64, HEXLOWER};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Keyring service under which data keys are kept.
const KEYRING_SERVICE: &str = "me.grison.paraige";

/// Argon2id parameters of new envelopes: 64 MiB, 3 passes (about half a second). Light in
/// tests only (the parameters are stored in each envelope).
#[cfg(not(test))]
const ARGON2_MEMORY_KIB: u32 = 64 * 1024;
#[cfg(test)]
const ARGON2_MEMORY_KIB: u32 = 64;
const ARGON2_PASSES: u32 = 3;

// ---------------------------------------------------------------------------------------------
// The data key

/// The key the database is encrypted with. Wiped from memory when dropped.
#[derive(Clone)]
pub struct DataKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for DataKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never printed, even in debug logs.
        f.write_str("DataKey(…)")
    }
}

impl PartialEq for DataKey {
    fn eq(&self, other: &DataKey) -> bool {
        *self.0 == *other.0
    }
}

impl DataKey {
    /// A new random key.
    pub fn generate() -> anyhow::Result<DataKey> {
        let mut bytes = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(bytes.as_mut())
            .map_err(|error| anyhow!("no random source: {error}"))?;
        Ok(DataKey(bytes))
    }

    fn from_slice(bytes: &[u8]) -> anyhow::Result<DataKey> {
        let array: [u8; 32] = bytes.try_into().map_err(|_| anyhow!("not a 256-bit key"))?;
        Ok(DataKey(Zeroizing::new(array)))
    }

    /// `x'…'`: the raw key given to SQLCipher (no key derivation on its side).
    fn sqlcipher_literal(&self) -> Zeroizing<String> {
        Zeroizing::new(format!("x'{}'", HEXLOWER.encode(self.0.as_ref())))
    }

    /// The recovery key: the data key in Base32, in groups of four (`ABCD-EFGH-…`).
    pub fn recovery_code(&self) -> Zeroizing<String> {
        let text = BASE32_NOPAD.encode(self.0.as_ref());
        let groups: Vec<&str> = text
            .as_bytes()
            .chunks(4)
            .map(|chunk| std::str::from_utf8(chunk).expect("ASCII"))
            .collect();
        Zeroizing::new(groups.join("-"))
    }

    /// A recovery key as typed: case, spaces and dashes ignored; 0, 1 and 8 (not in Base32) read
    /// as the letters O, I and B they look like.
    pub fn from_recovery_code(text: &str) -> anyhow::Result<DataKey> {
        let cleaned: String = text
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| match c.to_ascii_uppercase() {
                '0' => 'O',
                '1' => 'I',
                '8' => 'B',
                c => c,
            })
            .collect();
        let bytes = Zeroizing::new(
            BASE32_NOPAD
                .decode(cleaned.as_bytes())
                .map_err(|_| anyhow!("this is not a recovery key"))?,
        );
        DataKey::from_slice(&bytes)
    }

    fn to_base64(&self) -> Zeroizing<String> {
        Zeroizing::new(BASE64.encode(self.0.as_ref()))
    }

    fn from_base64(text: &str) -> anyhow::Result<DataKey> {
        let bytes = Zeroizing::new(BASE64.decode(text.as_bytes()).context("bad key encoding")?);
        DataKey::from_slice(&bytes)
    }
}

// ---------------------------------------------------------------------------------------------
// SQLCipher

/// Gives the key to a connection just opened, then checks it opens the file.
pub fn apply_key(conn: &Connection, key: &DataKey) -> anyhow::Result<()> {
    conn.execute_batch(&format!(
        "PRAGMA key = \"{}\";",
        key.sqlcipher_literal().as_str()
    ))?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        .map_err(|_| anyhow!("wrong key, or not a Paraige database"))
}

/// An existing, non-empty file that is not a plain SQLite database: encrypted (SQLCipher).
pub fn is_encrypted(path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    !bytes.is_empty() && !bytes.starts_with(b"SQLite format 3\0")
}

/// Copies the database of `conn` into a new file `dest`, encrypted with `key`, or plain with
/// `None` (`sqlcipher_export`). The schema version is copied too (`sqlcipher_export` does not).
pub fn export(conn: &Connection, dest: &Path, key: Option<&DataKey>) -> anyhow::Result<()> {
    if dest.exists() {
        bail!("{} already exists", dest.display());
    }
    let dest_text = dest
        .to_str()
        .ok_or_else(|| anyhow!("non UTF-8 path: {}", dest.display()))?
        .replace('\'', "''");
    // `KEY "x'…'"`: a raw key; `KEY ''`: no encryption.
    let key_clause = match key {
        Some(key) => Zeroizing::new(format!("\"{}\"", key.sqlcipher_literal().as_str())),
        None => Zeroizing::new("''".to_string()),
    };
    let version: i32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    conn.execute_batch(&format!(
        "ATTACH DATABASE '{dest_text}' AS paraige_export KEY {};",
        key_clause.as_str()
    ))?;
    let result = conn
        .execute_batch(&format!(
            "SELECT sqlcipher_export('paraige_export');
             PRAGMA paraige_export.user_version = {version};"
        ))
        .context("export failed");
    conn.execute_batch("DETACH DATABASE paraige_export;")?;
    result
}

/// Opens `path` with `key` (or plain) and returns (`integrity_check` ok, number of transactions).
fn inspect(path: &Path, key: Option<&DataKey>) -> anyhow::Result<i64> {
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if let Some(key) = key {
        apply_key(&conn, key)?;
    }
    let check: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if check != "ok" {
        bail!("integrity check failed: {check}");
    }
    Ok(conn.query_row("SELECT count(*) FROM tx", [], |row| row.get(0))?)
}

// ---------------------------------------------------------------------------------------------
// paraige.key

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The data key is in the system keyring: nothing to type.
    Keyring,
    /// The data key is sealed with the user's password, in this file.
    Password,
}

/// The data key sealed with a password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub kdf: String,
    pub memory_kib: u32,
    pub passes: u32,
    pub salt: String,
    pub nonce: String,
    pub sealed_key: String,
}

/// Contents of `paraige.key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyFile {
    pub version: u32,
    /// Identifies the database in the keyring (a demo database and the real one apart).
    pub db_id: String,
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<Envelope>,
    /// Language and theme of the unlock screen, shown before the database (where the
    /// preferences are) can be read. Updated at each start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

/// `paraige.key` next to `paraige.db`.
pub fn key_file_path(db_path: &Path) -> PathBuf {
    db_path.with_extension("key")
}

impl KeyFile {
    pub fn read(path: &Path) -> anyhow::Result<Option<KeyFile>> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                Ok(Some(serde_json::from_str(&text).with_context(|| {
                    format!("{} is damaged", path.display())
                })?))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Writes the file (owner-only on Unix), through a temporary file.
    pub fn write(&self, path: &Path) -> anyhow::Result<()> {
        let temporary = path.with_extension("key.tmp");
        std::fs::write(&temporary, serde_json::to_string_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&temporary, path)?;
        Ok(())
    }

    fn new(mode: Mode) -> anyhow::Result<KeyFile> {
        let mut id = [0u8; 16];
        getrandom::getrandom(&mut id).map_err(|error| anyhow!("no random source: {error}"))?;
        Ok(KeyFile {
            version: 1,
            db_id: HEXLOWER.encode(&id),
            mode,
            envelope: None,
            locale: None,
            theme: None,
        })
    }
}

fn password_key(
    password: &str,
    salt: &[u8],
    memory_kib: u32,
    passes: u32,
) -> anyhow::Result<Zeroizing<[u8; 32]>> {
    let params = argon2::Params::new(memory_kib, passes, 1, Some(32))
        .map_err(|error| anyhow!("argon2: {error}"))?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(password.as_bytes(), salt, out.as_mut())
        .map_err(|error| anyhow!("argon2: {error}"))?;
    Ok(out)
}

/// Seals the data key with a password.
pub fn seal(key: &DataKey, password: &str) -> anyhow::Result<Envelope> {
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 24];
    getrandom::getrandom(&mut salt).map_err(|error| anyhow!("no random source: {error}"))?;
    getrandom::getrandom(&mut nonce).map_err(|error| anyhow!("no random source: {error}"))?;
    let wrapping = password_key(password, &salt, ARGON2_MEMORY_KIB, ARGON2_PASSES)?;
    let cipher = XChaCha20Poly1305::new(wrapping.as_ref().into());
    let sealed = cipher
        .encrypt(XNonce::from_slice(&nonce), &key.0[..])
        .map_err(|_| anyhow!("sealing failed"))?;
    Ok(Envelope {
        kdf: "argon2id".into(),
        memory_kib: ARGON2_MEMORY_KIB,
        passes: ARGON2_PASSES,
        salt: BASE64.encode(&salt),
        nonce: BASE64.encode(&nonce),
        sealed_key: BASE64.encode(&sealed),
    })
}

/// The data key, if the password is the right one.
pub fn unseal(envelope: &Envelope, password: &str) -> Result<DataKey, UnsealError> {
    if envelope.kdf != "argon2id" {
        return Err(UnsealError::Damaged);
    }
    let decode = |text: &str| {
        BASE64
            .decode(text.as_bytes())
            .map_err(|_| UnsealError::Damaged)
    };
    let (salt, nonce, sealed) = (
        decode(&envelope.salt)?,
        decode(&envelope.nonce)?,
        decode(&envelope.sealed_key)?,
    );
    if nonce.len() != 24 {
        return Err(UnsealError::Damaged);
    }
    let wrapping = password_key(password, &salt, envelope.memory_kib, envelope.passes)
        .map_err(|_| UnsealError::Damaged)?;
    let cipher = XChaCha20Poly1305::new(wrapping.as_ref().into());
    let bytes = Zeroizing::new(
        cipher
            .decrypt(XNonce::from_slice(&nonce), sealed.as_slice())
            .map_err(|_| UnsealError::WrongPassword)?,
    );
    DataKey::from_slice(&bytes).map_err(|_| UnsealError::Damaged)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsealError {
    WrongPassword,
    Damaged,
}

impl std::fmt::Display for UnsealError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            UnsealError::WrongPassword => "wrong password",
            UnsealError::Damaged => "paraige.key is damaged",
        })
    }
}

impl std::error::Error for UnsealError {}

/// Seals bytes with a key (the secrets of `local.json`): nonce and sealed data, in Base64.
pub(crate) fn seal_bytes(key: &DataKey, plain: &[u8]) -> anyhow::Result<(String, String)> {
    let mut nonce = [0u8; 24];
    getrandom::getrandom(&mut nonce).map_err(|error| anyhow!("no random source: {error}"))?;
    let cipher = XChaCha20Poly1305::new(key.0.as_ref().into());
    let sealed = cipher
        .encrypt(XNonce::from_slice(&nonce), plain)
        .map_err(|_| anyhow!("sealing failed"))?;
    Ok((BASE64.encode(&nonce), BASE64.encode(&sealed)))
}

/// The bytes sealed by `seal_bytes`, if `key` is the one they were sealed with.
pub(crate) fn open_bytes(
    key: &DataKey,
    nonce: &str,
    sealed: &str,
) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    let nonce = BASE64.decode(nonce.as_bytes()).context("bad nonce")?;
    let sealed = BASE64.decode(sealed.as_bytes()).context("bad data")?;
    if nonce.len() != 24 {
        bail!("bad nonce");
    }
    let cipher = XChaCha20Poly1305::new(key.0.as_ref().into());
    cipher
        .decrypt(XNonce::from_slice(&nonce), sealed.as_slice())
        .map(Zeroizing::new)
        .map_err(|_| anyhow!("wrong key or damaged data"))
}

// ---------------------------------------------------------------------------------------------
// Keyring

/// Where data keys are kept in keyring mode. The system keyring in the app; a map in tests.
pub trait KeyStore {
    fn get(&self, db_id: &str) -> anyhow::Result<Option<DataKey>>;
    fn set(&self, db_id: &str, key: &DataKey) -> anyhow::Result<()>;
    fn delete(&self, db_id: &str) -> anyhow::Result<()>;
}

/// The system keyring (crate `keyring`).
pub struct SystemKeyStore;

impl SystemKeyStore {
    /// Whether this computer has a keyring Paraige can use (on Linux: a Secret Service such as
    /// GNOME Keyring or KWallet). Reading an entry that does not exist answers without asking
    /// anything to the user.
    pub fn available() -> bool {
        match keyring::Entry::new(KEYRING_SERVICE, "availability-check") {
            Ok(entry) => matches!(entry.get_password(), Ok(_) | Err(keyring::Error::NoEntry)),
            Err(_) => false,
        }
    }
}

impl KeyStore for SystemKeyStore {
    fn get(&self, db_id: &str) -> anyhow::Result<Option<DataKey>> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, db_id)?;
        match entry.get_password() {
            Ok(text) => Ok(Some(DataKey::from_base64(&Zeroizing::new(text))?)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(anyhow!("keyring: {error}")),
        }
    }

    fn set(&self, db_id: &str, key: &DataKey) -> anyhow::Result<()> {
        keyring::Entry::new(KEYRING_SERVICE, db_id)?
            .set_password(&key.to_base64())
            .map_err(|error| anyhow!("keyring: {error}"))
    }

    fn delete(&self, db_id: &str) -> anyhow::Result<()> {
        match keyring::Entry::new(KEYRING_SERVICE, db_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(anyhow!("keyring: {error}")),
        }
    }
}

/// A keyring in memory, for tests.
#[derive(Default)]
pub struct MemoryKeyStore(Mutex<HashMap<String, DataKey>>);

impl KeyStore for MemoryKeyStore {
    fn get(&self, db_id: &str) -> anyhow::Result<Option<DataKey>> {
        Ok(self.0.lock().expect("lock").get(db_id).cloned())
    }

    fn set(&self, db_id: &str, key: &DataKey) -> anyhow::Result<()> {
        self.0
            .lock()
            .expect("lock")
            .insert(db_id.to_string(), key.clone());
        Ok(())
    }

    fn delete(&self, db_id: &str) -> anyhow::Result<()> {
        self.0.lock().expect("lock").remove(db_id);
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Opening

/// How the database must be opened.
#[derive(Debug)]
pub enum Unlock {
    /// Not encrypted.
    Plain,
    /// Encrypted, key found in the keyring.
    Key(DataKey),
    /// Encrypted, sealed with a password: ask it (or the recovery key).
    NeedPassword(KeyFile),
    /// Encrypted, key not found (keyring emptied, another computer, `paraige.key` lost): ask
    /// the recovery key. `None` when `paraige.key` itself is missing.
    NeedRecovery(Option<KeyFile>),
}

pub fn how_to_open(db_path: &Path, store: &dyn KeyStore) -> anyhow::Result<Unlock> {
    match KeyFile::read(&key_file_path(db_path))? {
        None if is_encrypted(db_path) => Ok(Unlock::NeedRecovery(None)),
        None => Ok(Unlock::Plain),
        Some(file) => match file.mode {
            Mode::Password => Ok(Unlock::NeedPassword(file)),
            Mode::Keyring => match store.get(&file.db_id)? {
                Some(key) => Ok(Unlock::Key(key)),
                None => Ok(Unlock::NeedRecovery(Some(file))),
            },
        },
    }
}

/// A recovery key typed at the unlock screen: opens the database? In keyring mode the key is
/// put back in the keyring (next start without anything to type).
pub fn recover(
    db_path: &Path,
    code: &str,
    file: Option<&KeyFile>,
    store: &dyn KeyStore,
) -> anyhow::Result<DataKey> {
    let key = DataKey::from_recovery_code(code)?;
    let conn = Connection::open_with_flags(db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    apply_key(&conn, &key).map_err(|_| anyhow!("this recovery key does not open this database"))?;
    match file {
        Some(file) if file.mode == Mode::Keyring => store.set(&file.db_id, &key)?,
        Some(_) => {}
        // paraige.key lost: a new one, keyring mode.
        None => {
            let file = KeyFile::new(Mode::Keyring)?;
            store.set(&file.db_id, &key)?;
            file.write(&key_file_path(db_path))?;
        }
    }
    Ok(key)
}

// ---------------------------------------------------------------------------------------------
// Turning encryption on and off

fn pending_path(db_path: &Path) -> PathBuf {
    db_path.with_extension("db.converted-pending")
}

fn pending_key_path(db_path: &Path) -> PathBuf {
    db_path.with_extension("key.pending")
}

/// What turning encryption on needs.
pub struct EncryptionRequest<'a> {
    pub key: &'a DataKey,
    pub mode: Mode,
    /// Required in password mode.
    pub password: Option<&'a str>,
    /// Encrypt the existing backups too (otherwise they stay readable).
    pub encrypt_backups: bool,
}

/// Prepares the encryption of the open database (`conn`): an encrypted copy, checked, and the
/// new `paraige.key`, both pending; the existing backups encrypted if asked. Applied at the
/// next start (`apply_pending_conversion`), before the database is opened: the file in use is
/// never replaced.
pub fn prepare_encryption(
    conn: &Connection,
    db_path: &Path,
    request: &EncryptionRequest,
    store: &dyn KeyStore,
) -> anyhow::Result<()> {
    let pending = pending_path(db_path);
    let _ = std::fs::remove_file(&pending);
    export(conn, &pending, Some(request.key))?;
    let expected: i64 = conn.query_row("SELECT count(*) FROM tx", [], |row| row.get(0))?;
    let found = inspect(&pending, Some(request.key))?;
    if found != expected {
        let _ = std::fs::remove_file(&pending);
        bail!("the encrypted copy differs ({found} transactions instead of {expected})");
    }
    let mut file = KeyFile::new(request.mode)?;
    match request.mode {
        Mode::Keyring => store.set(&file.db_id, request.key)?,
        Mode::Password => {
            let password = request
                .password
                .ok_or_else(|| anyhow!("password required"))?;
            file.envelope = Some(seal(request.key, password)?);
        }
    }
    file.write(&pending_key_path(db_path))?;
    if request.encrypt_backups {
        convert_backups(db_path, None, Some(request.key))?;
    }
    Ok(())
}

/// Prepares the decryption of the open (encrypted) database: a plain copy, checked, pending;
/// the encrypted backups decrypted too (they could not be read any more). The keyring entry
/// and `paraige.key` are removed when the plain copy is applied.
pub fn prepare_decryption(conn: &Connection, db_path: &Path, key: &DataKey) -> anyhow::Result<()> {
    let pending = pending_path(db_path);
    let _ = std::fs::remove_file(&pending);
    export(conn, &pending, None)?;
    let expected: i64 = conn.query_row("SELECT count(*) FROM tx", [], |row| row.get(0))?;
    if inspect(&pending, None)? != expected {
        let _ = std::fs::remove_file(&pending);
        bail!("the plain copy differs");
    }
    // No pending key file: its absence means "plain" once applied.
    let _ = std::fs::remove_file(pending_key_path(db_path));
    std::fs::write(db_path.with_extension("key.remove"), b"")?;
    convert_backups(db_path, Some(key), None)
}

/// Encrypts (`to` = Some) or decrypts (`from` = Some) every backup of the folder that is not in
/// the wanted state yet. Each one through a temporary file, replaced only once written.
fn convert_backups(
    db_path: &Path,
    from: Option<&DataKey>,
    to: Option<&DataKey>,
) -> anyhow::Result<()> {
    let dir = crate::backup::backups_dir(db_path);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "db") {
            continue;
        }
        let encrypted = is_encrypted(&path);
        if encrypted == to.is_some() {
            continue;
        }
        // A backup encrypted with another key (from another computer) is left as it is.
        // Opened read-write: a read-only connection cannot attach the new file.
        let source = Connection::open(&path)?;
        if let Some(key) = from.filter(|_| encrypted)
            && apply_key(&source, key).is_err()
        {
            continue;
        }
        let temporary = path.with_extension("db.converting");
        let _ = std::fs::remove_file(&temporary);
        export(&source, &temporary, to)?;
        drop(source);
        std::fs::rename(&temporary, &path)?;
    }
    Ok(())
}

/// At start, before opening: applies a pending encryption or decryption. The previous file is
/// kept as `backups/before-<encryption|decryption>-<now>.db` until the new one has opened
/// (`finish_conversion`). Returns true when something was applied.
pub fn apply_pending_conversion(
    db_path: &Path,
    now: &str,
    store: &dyn KeyStore,
) -> anyhow::Result<bool> {
    let pending = pending_path(db_path);
    if !pending.exists() {
        return Ok(false);
    }
    let remove_key = db_path.with_extension("key.remove");
    let decrypting = remove_key.exists();
    let dir = crate::backup::backups_dir(db_path);
    std::fs::create_dir_all(&dir)?;
    let kind = if decrypting {
        "decryption"
    } else {
        "encryption"
    };
    let previous = dir.join(format!("before-{kind}-{now}.db"));
    std::fs::rename(db_path, &previous)?;
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{suffix}", db_path.display()));
        let _ = std::fs::remove_file(side);
    }
    std::fs::rename(&pending, db_path)?;
    let key_path = key_file_path(db_path);
    if decrypting {
        if let Some(file) = KeyFile::read(&key_path)?
            && file.mode == Mode::Keyring
        {
            store.delete(&file.db_id)?;
        }
        let _ = std::fs::remove_file(&key_path);
        std::fs::remove_file(&remove_key)?;
    } else {
        std::fs::rename(pending_key_path(db_path), &key_path)?;
    }
    Ok(true)
}

/// Once the converted database has opened: the plain copy kept by an encryption is deleted
/// (an encrypted one, kept by a decryption, stays as a backup).
pub fn finish_conversion(db_path: &Path) {
    let dir = crate::backup::backups_dir(db_path);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("before-encryption-") && !is_encrypted(&entry.path()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Notes the language and theme for the next unlock screen (when they changed).
pub fn remember_appearance(db_path: &Path, locale: &str, theme: &str) -> anyhow::Result<()> {
    let path = key_file_path(db_path);
    let Some(mut file) = KeyFile::read(&path)? else {
        return Ok(());
    };
    if file.locale.as_deref() == Some(locale) && file.theme.as_deref() == Some(theme) {
        return Ok(());
    }
    file.locale = Some(locale.to_string());
    file.theme = Some(theme.to_string());
    file.write(&path)
}

/// Changes how the data key is protected (keyring ↔ password, or a new password): only
/// `paraige.key` and the keyring entry change, the database does not.
pub fn change_protection(
    db_path: &Path,
    key: &DataKey,
    mode: Mode,
    password: Option<&str>,
    store: &dyn KeyStore,
) -> anyhow::Result<()> {
    let path = key_file_path(db_path);
    let mut file = KeyFile::read(&path)?.ok_or_else(|| anyhow!("the database is not encrypted"))?;
    match mode {
        Mode::Keyring => {
            store.set(&file.db_id, key)?;
            file.envelope = None;
        }
        Mode::Password => {
            let password = password.ok_or_else(|| anyhow!("password required"))?;
            file.envelope = Some(seal(key, password)?);
        }
    }
    let previous = file.mode;
    file.mode = mode;
    file.write(&path)?;
    if previous == Mode::Keyring && mode == Mode::Password {
        store.delete(&file.db_id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Db, backup, owners};

    /// A plain database with one owner, in a temporary folder.
    fn plain_database(dir: &Path) -> PathBuf {
        let path = dir.join("paraige.db");
        let db = Db::open(&path).unwrap();
        db.write(|conn| owners::insert(conn, "Camille").map(|_| ()))
            .unwrap();
        path
    }

    fn owner_names(db: &Db) -> Vec<String> {
        db.read(|conn| {
            let mut statement = conn.prepare("SELECT display_name FROM owner")?;
            let names = statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?;
            Ok(names)
        })
        .unwrap()
    }

    /// Encrypts the database at `path` (keyring or password), as Settings does, then applies it
    /// as the next start does.
    fn encrypt(path: &Path, key: &DataKey, mode: Mode, store: &MemoryKeyStore) {
        let db = Db::open(path).unwrap();
        db.read(|conn| {
            prepare_encryption(
                conn,
                path,
                &EncryptionRequest {
                    key,
                    mode,
                    password: Some("correct horse"),
                    encrypt_backups: true,
                },
                store,
            )
        })
        .unwrap();
        drop(db);
        assert!(apply_pending_conversion(path, "20261203-1000", store).unwrap());
    }

    #[test]
    fn the_file_is_really_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let path = plain_database(dir.path());
        let store = MemoryKeyStore::default();
        let key = DataKey::generate().unwrap();
        encrypt(&path, &key, Mode::Keyring, &store);

        // Not a plain SQLite file; no key, a wrong key: refused.
        assert!(is_encrypted(&path));
        assert!(Db::open(&path).is_err());
        assert!(Db::open_with_key(&path, Some(DataKey::generate().unwrap())).is_err());
        // The right key, found in the keyring: the data, at the latest schema version.
        let Unlock::Key(found) = how_to_open(&path, &store).unwrap() else {
            panic!("the key should come from the keyring");
        };
        assert_eq!(found, key);
        let db = Db::open_with_key(&path, Some(found)).unwrap();
        assert_eq!(owner_names(&db), ["Camille"]);
        let version: i32 = db
            .read(|conn| Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?))
            .unwrap();
        assert_eq!(version, crate::migrations::latest_version());

        // The plain copy kept during the conversion is deleted once the database has opened.
        let backups = backup::backups_dir(&path);
        let plain_copies = || {
            std::fs::read_dir(&backups)
                .unwrap()
                .flatten()
                .filter(|entry| !is_encrypted(&entry.path()))
                .count()
        };
        assert_eq!(plain_copies(), 1);
        finish_conversion(&path);
        assert_eq!(plain_copies(), 0);
    }

    #[test]
    fn backups_of_an_encrypted_database_are_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let path = plain_database(dir.path());
        // A plain backup made before the encryption.
        let db = Db::open(&path).unwrap();
        let old = db
            .read(|conn| {
                backup::auto_backup(
                    conn,
                    &path,
                    paraige_core::Date::new(2026, 12, 1).unwrap(),
                    14,
                )
            })
            .unwrap()
            .unwrap();
        drop(db);
        assert!(!is_encrypted(&old));

        let store = MemoryKeyStore::default();
        let key = DataKey::generate().unwrap();
        encrypt(&path, &key, Mode::Keyring, &store);
        // Encrypted at the activation (asked).
        assert!(is_encrypted(&old));
        assert!(backup::check_backup_file(&old, None).is_err());
        backup::check_backup_file(&old, Some(&key)).unwrap();

        // A new automatic backup is encrypted too (VACUUM INTO keeps the key).
        let db = Db::open_with_key(&path, Some(key.clone())).unwrap();
        let new = db
            .read(|conn| {
                backup::auto_backup(
                    conn,
                    &path,
                    paraige_core::Date::new(2026, 12, 3).unwrap(),
                    14,
                )
            })
            .unwrap()
            .unwrap();
        assert!(is_encrypted(&new));
        drop(db);

        // A plain backup restored into the encrypted database is encrypted on the way.
        let plain_dir = tempfile::tempdir().unwrap();
        let plain = plain_database(plain_dir.path());
        backup::stage_restore(&path, &plain, Some(&key)).unwrap();
        assert!(backup::apply_pending_restore(&path, "x", Some(&key)).unwrap());
        assert!(is_encrypted(&path));
        let db = Db::open_with_key(&path, Some(key)).unwrap();
        assert_eq!(owner_names(&db), ["Camille"]);
    }

    #[test]
    fn password_mode_recovery_and_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = plain_database(dir.path());
        let store = MemoryKeyStore::default();
        let key = DataKey::generate().unwrap();
        encrypt(&path, &key, Mode::Password, &store);

        // Nothing in the keyring; the password opens it, a wrong one does not.
        let Unlock::NeedPassword(file) = how_to_open(&path, &store).unwrap() else {
            panic!("a password is needed");
        };
        let envelope = file.envelope.clone().unwrap();
        assert_eq!(
            unseal(&envelope, "wrong").unwrap_err(),
            UnsealError::WrongPassword
        );
        assert_eq!(unseal(&envelope, "correct horse").unwrap(), key);

        // The recovery key, typed loosely, opens it too.
        let typed = key
            .recovery_code()
            .to_lowercase()
            .replace('-', " ")
            .replace('o', "0")
            .replace('i', "1");
        assert_eq!(recover(&path, &typed, Some(&file), &store).unwrap(), key);
        assert!(recover(&path, "AAAA-BBBB", Some(&file), &store).is_err());

        // A new password: the database is unchanged, the old password no longer works.
        let before = std::fs::read(&path).unwrap();
        change_protection(&path, &key, Mode::Password, Some("new one"), &store).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let Unlock::NeedPassword(file) = how_to_open(&path, &store).unwrap() else {
            panic!();
        };
        assert!(unseal(file.envelope.as_ref().unwrap(), "correct horse").is_err());
        // To the keyring, and back to a password.
        change_protection(&path, &key, Mode::Keyring, None, &store).unwrap();
        assert!(matches!(
            how_to_open(&path, &store).unwrap(),
            Unlock::Key(_)
        ));
        change_protection(&path, &key, Mode::Password, Some("again"), &store).unwrap();
        assert!(matches!(
            how_to_open(&path, &store).unwrap(),
            Unlock::NeedPassword(_)
        ));
        assert!(
            store.get(&file.db_id).unwrap().is_none(),
            "removed from the keyring"
        );
    }

    #[test]
    fn lost_key_file_and_decryption() {
        let dir = tempfile::tempdir().unwrap();
        let path = plain_database(dir.path());
        let store = MemoryKeyStore::default();
        let key = DataKey::generate().unwrap();
        encrypt(&path, &key, Mode::Keyring, &store);

        // paraige.key lost: the recovery key, and a new paraige.key in keyring mode.
        std::fs::remove_file(key_file_path(&path)).unwrap();
        assert!(matches!(
            how_to_open(&path, &store).unwrap(),
            Unlock::NeedRecovery(None)
        ));
        recover(&path, &key.recovery_code(), None, &store).unwrap();
        assert!(matches!(
            how_to_open(&path, &store).unwrap(),
            Unlock::Key(_)
        ));

        // Decryption: plain again, keyring entry and paraige.key removed, data kept.
        let db = Db::open_with_key(&path, Some(key.clone())).unwrap();
        db.read(|conn| prepare_decryption(conn, &path, &key))
            .unwrap();
        drop(db);
        assert!(apply_pending_conversion(&path, "y", &store).unwrap());
        assert!(!is_encrypted(&path));
        assert!(!key_file_path(&path).exists());
        assert!(matches!(how_to_open(&path, &store).unwrap(), Unlock::Plain));
        assert_eq!(owner_names(&Db::open(&path).unwrap()), ["Camille"]);
    }
}
