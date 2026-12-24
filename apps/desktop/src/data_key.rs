//! The key to Almend's own database (ADR-0038).
//!
//! A random 256-bit **data key** encrypts the database. It is never stored as it is: it sits
//! next to the database, in `almend.keys`, **wrapped** (AES-256-GCM) by a **keychain key**
//! that lives in the system's password store as `device/main-db.<id>` (the id is made with the
//! database and written in `almend.keys`, so every data folder has a key of its own).
//! Later steps add a second
//! wrapping under a key made from a recovery key (and a third for a paired Node), so a new
//! recovery key or a new keychain entry means wrapping the data key again, never encrypting
//! the whole database again.
//!
//! At start, by what is on disk:
//!
//! | The database file | What happens |
//! |---|---|
//! | none (a new install) | a data key and a keychain key are made, and the database is created encrypted. If the password store can't keep a key (or won't give it back), it is created plain and says why ([`PlainWhy`]). **If `almend.keys` is there, nothing is made**: the keys of a database that is somewhere else are never replaced ([`DataKeyError::DatabaseMissing`]), unless they say `creating`: that first start stopped before it had a database, so there was never any data, and it starts again ([`KeysState`]). |
//! | plain (made before encryption) | if the password store works, **migrated**: copied into an encrypted file, checked, the plain file kept aside as `almend.sqlite3.plain-backup`, the copy put in its place, and the backup removed once a recovery key is saved or seven days have passed (see `backup_is_due`). If the store can't be used, or the migration can't finish, it opens plain as before and says why ([`PlainWhy`]); nothing is lost. A plain database next to keys that aren't `migrating` is refused ([`DataKeyError::PlainBesideKeys`]). |
//! | encrypted | the keychain key unwraps the data key and the database is opened with it. **Without the key the app does not start** ([`DataKeyError`]); it never makes an empty database in its place. |

use std::path::{Path, PathBuf};

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use base64::Engine as _;
use dn_secrets::{Secret, SecretId, SecretStore};
use dn_store::{Connection, DbKey, MigrationSet, StoreError};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::recovery_key::RecoveryKey;

/// The wrapped keys, beside the database.
pub const KEYS_FILE: &str = "almend.keys";

/// What a wrapping is bound to (its associated data): its purpose, the file's version, its
/// state (`creating` or `ready`: a `ready` file edited to say `creating` no longer opens, so
/// it can't be made to pass for an unfinished start), the password-store entry and the database. A wrapped key copied to another database, another
/// entry or another purpose doesn't open, and the later wrappings (recovery key, Node) get a
/// purpose of their own. Fields are length-prefixed, so they can't run into one another.
fn aad(
    purpose: &str,
    version: u32,
    state: Option<KeysState>,
    keychain_id: &str,
    database_id: &str,
) -> Vec<u8> {
    let state = match state {
        Some(KeysState::Creating) => "creating",
        Some(KeysState::Migrating) => "migrating",
        Some(KeysState::Ready) => "ready",
        None => "none",
    };
    let mut out = b"almend main database key".to_vec();
    for field in [
        purpose,
        &version.to_string(),
        state,
        keychain_id,
        database_id,
    ] {
        out.extend_from_slice(&(field.len() as u32).to_be_bytes());
        out.extend_from_slice(field.as_bytes());
    }
    out
}

/// Where one database's keychain key is kept: `device/main-db.<id>`, the id being made with
/// the database and written in its `almend.keys`. A key per database, so a second data
/// folder (a throwaway profile, a restored copy) can never replace the key of another one.
fn keychain_id(id: &str) -> SecretId {
    SecretId::device(format!("main-db.{id}"))
}

/// Only used to ask whether the password store works at all: nothing is ever stored here.
fn probe_id() -> SecretId {
    SecretId::device("main-db-probe")
}

/// How the database was opened, for the screen that says so (Settings › About).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Protection {
    Encrypted,
    Plain(PlainWhy),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlainWhy {
    /// A database made before encryption; it is encrypted by the one-time migration.
    NotYetEncrypted,
    /// The password store can't keep a key, or didn't give back what was stored (its own
    /// words). Trying again, or the next start, encrypts the data.
    NoKeychain(String),
    /// The password store is there but said no (locked, or the person refused). Trying
    /// again, and allowing it, encrypts the data.
    KeychainRefused(String),
    /// The one-time encryption didn't finish (its own words); the plain database is as it
    /// was and nothing was lost. The next start, or Try again, runs it again.
    EncryptionFailed(String),
}

impl PlainWhy {
    /// The reason in its own words.
    fn words(&self) -> &str {
        match self {
            Self::NotYetEncrypted => "the data isn't encrypted yet",
            Self::NoKeychain(m) | Self::KeychainRefused(m) | Self::EncryptionFailed(m) => m,
        }
    }

    fn from_store(e: &dn_secrets::SecretError) -> Self {
        match e {
            dn_secrets::SecretError::Denied(_) | dn_secrets::SecretError::Locked => {
                Self::KeychainRefused(e.to_string())
            }
            _ => Self::NoKeychain(e.to_string()),
        }
    }
}

/// Why an encrypted database can't be opened. Nothing falls back to anything else.
#[derive(Debug, thiserror::Error)]
pub enum DataKeyError {
    /// The password store can't be reached (locked, denied, none on this computer). The data
    /// is fine; trying again may work.
    #[error("Almend's data is encrypted, and this computer's password store can't be reached: {0}")]
    KeychainUnavailable(String),
    /// The key that opens the data isn't here (the store has no entry, the file is gone or
    /// damaged, or the key doesn't open the database). A recovery key is the way back.
    #[error("Almend can't open its data: the key to it is missing ({0})")]
    KeyMissing(&'static str),
    /// The data folder can't be read at all (a drive that isn't connected, no permission).
    /// Nothing is known about what is in it, so nothing is touched.
    #[error("Almend can't read its data folder: {0}")]
    FolderUnreadable(String),
    /// `almend.keys` is here and the database isn't (a drive that isn't connected, a restore,
    /// a file moved aside). The keys are the only way to open that database, so they are
    /// never replaced and no new database is made beside them.
    #[error(
        "Almend's key file is in this folder, but its database isn't: it may be on a drive that isn't connected, or was moved"
    )]
    DatabaseMissing,
    /// A plain database is next to the keys of an encrypted one: a restored copy from before
    /// encryption, or one put there by hand. Opening it plain would start a second history
    /// beside the encrypted one, so nothing is opened or changed.
    #[error(
        "Almend's data folder has a plain database ({}) next to the keys of an encrypted one, so it isn't opened. If it is an old copy, move it out of the data folder; Almend never chooses between the two, and changes neither",
        .0.display()
    )]
    PlainBesideKeys(PathBuf),
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Key(#[from] DataKeyError),
    #[error("couldn't write {0}: {1}")]
    KeysFile(PathBuf, std::io::Error),
    /// A file is already at a name the old data would be moved to; it may be an earlier copy
    /// of the data, so the person is told to move it, never to delete it.
    #[error(
        "Couldn't move your data aside: a file named {} is already in the data folder. Move it somewhere else, then open Almend again.",
        .0.display()
    )]
    AsideTaken(PathBuf),
    /// The move was undone but its marker can't be removed: the next start would carry it out.
    #[error(
        "Couldn't move your data aside. Your data is back where it was, but a leftover file ({}) would move it aside the next time Almend opens. Close Almend and delete that file first.",
        .0.display()
    )]
    MarkerStays(PathBuf),
    /// "Start with an empty Almend" was cut short and couldn't be put back: the next start
    /// finishes the move.
    #[error(
        "Almend is part-way through setting your old data aside. Choose Start with an empty Almend to finish, or close and open Almend again."
    )]
    MoveUnfinished,
}

/// What is at the database's path.
#[derive(PartialEq, Eq)]
enum Found {
    /// No file, or an empty one: a new install.
    Nothing,
    /// A SQLite file with no encryption.
    Plain,
    /// Anything else: SQLCipher's file has no readable header.
    Encrypted,
}

fn look(path: &Path) -> std::io::Result<Found> {
    use std::io::Read;
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Found::Nothing),
        Err(e) => return Err(e),
    };
    let mut head = [0u8; 16];
    let n = f.read(&mut head)?;
    Ok(if n == 0 {
        Found::Nothing
    } else if &head[..n] == b"SQLite format 3\0" {
        Found::Plain
    } else {
        Found::Encrypted
    })
}

/// The file the wrapped keys are in, next to the database.
fn keys_path(db: &Path) -> PathBuf {
    db.with_file_name(KEYS_FILE)
}

#[derive(Serialize, Deserialize)]
struct KeysFile {
    version: u32,
    /// Which password-store entry holds the keychain key (see [`keychain_id`]).
    keychain_id: String,
    /// This database's id: part of what the wrapping is bound to.
    database_id: String,
    /// `creating` until the encrypted database was opened and migrated for the first time,
    /// then `ready`. A file without it (or with another word) is neither: see
    /// [`KeysState`].
    #[serde(default)]
    state: Option<KeysState>,
    /// When the one-time migration began (seconds since 1970); bound into the wrapping, so a
    /// file edited to say "long ago" no longer opens. Only a migrated database has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    migrated_at: Option<i64>,
    /// The data key wrapped by the keychain key: nonce, ciphertext and tag, base64.
    keychain: String,
    /// The data key wrapped by a key derived from the recovery key, once one was made. Almend
    /// keeps nothing else of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery: Option<RecoveryFile>,
    /// The recovery key's dialog was offered once (after the first encrypted start or the
    /// migration), so it doesn't open by itself again. Only the page's convenience.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    recovery_offered: bool,
    /// A recovery key was just typed to open the data (the key was lost): the dialog offers a
    /// new one at the next start, because this one has now been typed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    recovery_retyped: bool,
}

#[derive(Serialize, Deserialize)]
struct RecoveryFile {
    /// Base64: nonce, ciphertext and tag.
    wrapped: String,
    /// When the key was made, in seconds since 1970.
    made_at: i64,
}

/// The recovery wrapping: the data key under the recovery key's derived key.
struct RecoveryWrap {
    wrapped: Vec<u8>,
    made_at: i64,
}

fn random_key() -> Result<DbKey, OpenError> {
    let mut k = Zeroizing::new([0u8; 32]);
    aws_lc_rs::rand::fill(&mut k[..]).map_err(|_| {
        OpenError::Store(StoreError::Invalid(
            "the system couldn't make a random key".into(),
        ))
    })?;
    Ok(DbKey::from_bytes(k))
}

fn aead(kek: &DbKey) -> LessSafeKey {
    // A 32-byte key is always the right size for AES-256, so this can't fail.
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, kek.as_bytes()).expect("a 32-byte AES key"))
}

/// `dek` wrapped by `kek`: a fresh random nonce, the ciphertext and the tag.
fn wrap(kek: &DbKey, dek: &DbKey, aad: &[u8]) -> Result<Vec<u8>, OpenError> {
    let mut nonce = [0u8; NONCE_LEN];
    aws_lc_rs::rand::fill(&mut nonce).map_err(|_| {
        OpenError::Store(StoreError::Invalid(
            "the system couldn't make a random nonce".into(),
        ))
    })?;
    // Room for the tag too, so sealing never reallocates and leaves an unwiped copy.
    let mut buf = Zeroizing::new(Vec::with_capacity(dek.as_bytes().len() + 16));
    buf.extend_from_slice(dek.as_bytes());
    aead(kek)
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(aad),
            &mut *buf,
        )
        .map_err(|_| OpenError::Store(StoreError::Invalid("the key couldn't be wrapped".into())))?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&buf);
    Ok(out)
}

/// The data key inside `wrapped`, or `None` if `kek` isn't the key it was wrapped with (or
/// the bytes were changed).
fn unwrap(kek: &DbKey, wrapped: &[u8], aad: &[u8]) -> Option<DbKey> {
    if wrapped.len() < NONCE_LEN {
        return None;
    }
    let (nonce, rest) = wrapped.split_at(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    let mut buf = Zeroizing::new(rest.to_vec());
    let plain = aead(kek)
        .open_in_place(nonce, Aad::from(aad), &mut buf)
        .ok()?;
    if plain.len() != 32 {
        return None;
    }
    // Straight into a wiped array: no plain copy on the stack.
    let mut key = Zeroizing::new([0u8; 32]);
    key.copy_from_slice(plain);
    Some(DbKey::from_bytes(key))
}

/// How far the first start got. `Creating` means the keys were written and the database may
/// not exist yet, so no data was ever in it; `Ready` means it did exist and held data, so
/// keys without it are a database that is lost somewhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum KeysState {
    Creating,
    /// A plain database is being replaced by an encrypted copy (the one-time migration). The
    /// plain database is the one with the data until the copy takes its place.
    Migrating,
    Ready,
}

/// The contents of `almend.keys`: what the data key's wrapping is bound to, and the wrapping.
struct Wrapping {
    keychain_id: String,
    database_id: String,
    wrapped: Vec<u8>,
    /// `None` if the file has none (or an unknown one).
    state: Option<KeysState>,
    /// When the migration began: see [`KeysFile::migrated_at`].
    migrated_at: Option<i64>,
    recovery: Option<RecoveryWrap>,
    recovery_offered: bool,
    recovery_retyped: bool,
}

impl Wrapping {
    const VERSION: u32 = 1;
    const PURPOSE: &'static str = "keychain";

    fn aad(&self) -> Vec<u8> {
        let mut out = aad(
            Self::PURPOSE,
            Self::VERSION,
            self.state,
            &self.keychain_id,
            &self.database_id,
        );
        // Added only where there is one, so keys of a database that was never migrated keep
        // the associated data they were made with.
        if let Some(at) = self.migrated_at {
            let at = at.to_string();
            out.extend_from_slice(&(at.len() as u32).to_be_bytes());
            out.extend_from_slice(at.as_bytes());
        }
        out
    }

    /// What the recovery wrapping is bound to: this database and its keys file's ids (not the
    /// state, which changes while the keychain wrapping is made).
    fn recovery_aad(&self) -> Vec<u8> {
        aad(
            "recovery",
            Self::VERSION,
            None,
            &self.keychain_id,
            &self.database_id,
        )
    }
}

/// Writes `almend.keys` whole or not at all (a temporary file, then a rename), readable by
/// the owner only where the system has such a thing. It replaces the file when the first
/// start's keys are flipped to `ready`; an unfinished start's keys are removed before any new
/// ones are written.
fn write_keys(path: &Path, w: &Wrapping) -> Result<(), OpenError> {
    let held = keys_edit();
    write_keys_held(&held, path, w)
}

/// [`write_keys`] for a caller that holds the lock already, because it read the file and
/// writes it back as one edit. Taking the guard makes "one edit at a time" the compiler's
/// rule, not a habit.
fn write_keys_held(
    _held: &std::sync::MutexGuard<'static, ()>,
    path: &Path,
    w: &Wrapping,
) -> Result<(), OpenError> {
    let file = KeysFile {
        version: Wrapping::VERSION,
        keychain_id: w.keychain_id.clone(),
        database_id: w.database_id.clone(),
        state: w.state,
        migrated_at: w.migrated_at,
        keychain: base64::engine::general_purpose::STANDARD.encode(&w.wrapped),
        recovery: w.recovery.as_ref().map(|r| RecoveryFile {
            wrapped: base64::engine::general_purpose::STANDARD.encode(&r.wrapped),
            made_at: r.made_at,
        }),
        recovery_offered: w.recovery_offered,
        recovery_retyped: w.recovery_retyped,
    };
    let json = serde_json::to_vec_pretty(&file).map_err(StoreError::from)?;
    let fail = |e| OpenError::KeysFile(path.to_path_buf(), e);
    let tmp = path.with_extension("keys.tmp");
    // A temporary file left by a start that was cut short: this one is made new, with the
    // mode below.
    match std::fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(fail(e)),
    }
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp).map_err(fail)?;
        f.write_all(&json).map_err(fail)?;
        f.sync_all().map_err(fail)?;
    }
    std::fs::rename(&tmp, path).map_err(fail)?;
    // The rename itself must reach the disk, or a power cut right after the first start could
    // keep the database and lose the file that opens it.
    sync_dir(path)
}

/// What `almend.keys` holds, or `None` if it is missing, damaged or of another version.
fn read_keys(path: &Path) -> Option<Wrapping> {
    let file: KeysFile = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if file.version != Wrapping::VERSION
        || file.keychain_id.is_empty()
        || file.database_id.is_empty()
    {
        return None;
    }
    let wrapped = base64::engine::general_purpose::STANDARD
        .decode(file.keychain)
        .ok()?;
    let recovery = file.recovery.and_then(|r| {
        let wrapped = base64::engine::general_purpose::STANDARD
            .decode(r.wrapped)
            .ok();
        if wrapped.is_none() {
            // Said as "not made": the person can make a new one.
            tracing::warn!("the recovery wrapping in the keys file is damaged");
        }
        Some(RecoveryWrap {
            wrapped: wrapped?,
            made_at: r.made_at,
        })
    });
    Some(Wrapping {
        keychain_id: file.keychain_id,
        database_id: file.database_id,
        wrapped,
        state: file.state,
        migrated_at: file.migrated_at,
        recovery,
        recovery_offered: file.recovery_offered,
        recovery_retyped: file.recovery_retyped,
    })
}

/// Puts `kek` in the password store and asks for it back: a key that can't be read again is
/// no key, and nothing may be encrypted under it.
fn keep_key(store: &dyn SecretStore, id: &SecretId, kek: &DbKey) -> Result<(), PlainWhy> {
    let hex = kek.hex();
    store
        .set(id, &Secret::new(hex.as_str()))
        .map_err(|e| PlainWhy::from_store(&e))?;
    let back = match store.get(id) {
        Ok(Some(s)) if s.expose() == hex.as_str() => return Ok(()),
        Ok(_) => "the password store didn't give the key back".to_string(),
        Err(e) => return Err(PlainWhy::from_store(&e)),
    };
    // Whatever it kept belongs to nothing.
    let _ = store.delete(id);
    Err(PlainWhy::NoKeychain(back))
}

/// What opening the main database gives: the connection, the key to open more connections
/// to it (`None` for a plain database) and how it is protected.
pub struct Opened {
    pub conn: Connection,
    pub key: Option<DbKey>,
    pub protection: Protection,
    /// This start encrypted a database that was plain (the one-time migration finished).
    pub migrated: bool,
}

/// Where the plain database waits, renamed, from the migration until the encrypted one has
/// been opened on a later start.
fn backup_path(db: &Path) -> PathBuf {
    sidecar(db, ".plain-backup")
}

/// The encrypted copy while it is being made and checked; it takes the database's place only
/// when it is whole.
fn copy_path(db: &Path) -> PathBuf {
    sidecar(db, ".encrypting")
}

fn plain_opened(path: &Path, sets: &[MigrationSet], why: PlainWhy) -> Result<Opened, OpenError> {
    let conn = dn_store::open(path, sets)?;
    Ok(Opened {
        conn,
        key: None,
        protection: Protection::Plain(why),
        migrated: false,
    })
}

/// Opens Almend's database at `path` as the table in the module docs says.
pub fn open_main(
    path: &Path,
    store: &dyn SecretStore,
    sets: &[MigrationSet],
) -> Result<Opened, OpenError> {
    open_main_with(path, store, sets, &|| {})
}

/// [`open_main`], calling `on_encrypting` once, as the one-time migration of a plain
/// database begins (after the password store has been found usable), so the window can say
/// what the wait is for.
pub fn open_main_with(
    path: &Path,
    store: &dyn SecretStore,
    sets: &[MigrationSet],
    on_encrypting: &dyn Fn(),
) -> Result<Opened, OpenError> {
    open_main_at(path, store, sets, on_encrypting, now_secs())
}

/// Seconds since 1970 (0 if the clock says earlier).
fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// [`open_main_with`] with the time given, so the seven days can be tested.
fn open_main_at(
    path: &Path,
    store: &dyn SecretStore,
    sets: &[MigrationSet],
    on_encrypting: &dyn Fn(),
    now: i64,
) -> Result<Opened, OpenError> {
    finish_delete_all(path, store)?;
    resume_set_aside(path)?;
    let keys = keys_path(path);
    // The database file itself can't be read: nothing can be said about it, so this stops the
    // start with the reason (a plain database that can't be read wouldn't open either).
    let found = look(path).map_err(|e| DataKeyError::FolderUnreadable(e.to_string()))?;
    // Whether there are keys is another matter: a plain database that is there is still the
    // person's data, and opens as it did before encryption, with the reason.
    let on_disk = match keys.try_exists() {
        Ok(true) => Some(read_keys(&keys)),
        Ok(false) => None,
        Err(e) if found == Found::Plain => {
            return plain_opened(path, sets, PlainWhy::EncryptionFailed(e.to_string()));
        }
        Err(e) => return Err(DataKeyError::FolderUnreadable(e.to_string()).into()),
    };
    let state = |w: &Option<Wrapping>| w.as_ref().and_then(|w| w.state);
    match (found, on_disk) {
        (Found::Nothing, None) => new_install(path, &keys, store, sets),
        // The first start never got as far as opening its database: nothing was ever in it.
        // The keys, and the entry they name if it is the app's own for these keys, belong to
        // nothing. (Otherwise the keys of a database that isn't here are not ours to replace:
        // it may be on a drive that isn't connected or put aside, and they are its only way
        // back.)
        (Found::Nothing, Some(Some(w))) if w.state == Some(KeysState::Creating) => {
            if !discard_unfinished(path, &keys, store, &w)? {
                // The entry these keys name opens something else: not theirs to delete.
                return Err(DataKeyError::DatabaseMissing.into());
            }
            new_install(path, &keys, store, sets)
        }
        // The migration stopped between putting the plain database aside and putting the
        // checked copy in its place.
        // Only keys that open with the password store's key (their state is part of what
        // they are bound to) are believed: a file edited to say `migrating` moves nothing.
        (Found::Nothing, Some(Some(w))) if w.state == Some(KeysState::Migrating) => {
            match authentic(store, &w) {
                Ok(true) => {
                    finish_switch(path)?;
                    open_encrypted(path, &keys, store, sets, now)
                }
                Ok(false) => Err(DataKeyError::DatabaseMissing.into()),
                Err(e) => Err(DataKeyError::KeychainUnavailable(e.to_string()).into()),
            }
        }
        (Found::Nothing, Some(_)) => Err(DataKeyError::DatabaseMissing.into()),
        (Found::Plain, None) => encrypt_plain(path, &keys, store, sets, None, on_encrypting, now),
        (Found::Plain, Some(w)) if state(&w) == Some(KeysState::Migrating) => {
            encrypt_plain(path, &keys, store, sets, w, on_encrypting, now)
        }
        (Found::Plain, Some(_)) => Err(DataKeyError::PlainBesideKeys(path.to_path_buf()).into()),
        (Found::Encrypted, _) => open_encrypted(path, &keys, store, sets, now),
    }
}

/// Fresh keys, made as `state` says, and the entry in the password store that holds the
/// keychain key. `Err(why)` if the store can't keep it: nothing is made then.
#[allow(clippy::type_complexity)]
fn make_keys(
    store: &dyn SecretStore,
    state: KeysState,
    migrated_at: Option<i64>,
) -> Result<Result<(Wrapping, DbKey, DbKey), PlainWhy>, OpenError> {
    let (dek, kek) = (random_key()?, random_key()?);
    let (id, database_id) = (
        dn_core::Id::new().to_string(),
        dn_core::Id::new().to_string(),
    );
    // The password store first: if it can't keep the key, nothing is encrypted.
    if let Err(why) = keep_key(store, &keychain_id(&id), &kek) {
        return Ok(Err(why));
    }
    let mut w = Wrapping {
        keychain_id: id,
        database_id,
        wrapped: Vec::new(),
        state: Some(state),
        migrated_at,
        recovery: None,
        recovery_offered: false,
        recovery_retyped: false,
    };
    w.wrapped = wrap(&kek, &dek, &w.aad())?;
    Ok(Ok((w, kek, dek)))
}

fn new_install(
    path: &Path,
    keys: &Path,
    store: &dyn SecretStore,
    sets: &[MigrationSet],
) -> Result<Opened, OpenError> {
    if let Some(dir) = path.parent() {
        dn_store::create_private_dir(dir).map_err(StoreError::from)?;
    }
    let (mut w, kek, dek) = match make_keys(store, KeysState::Creating, None)? {
        Ok(k) => k,
        Err(why) => return plain_opened(path, sets, why),
    };
    if let Err(e) = write_keys(keys, &w) {
        // The entry would belong to nothing.
        let _ = store.delete(&keychain_id(&w.keychain_id));
        return Err(e);
    }
    let conn = dn_store::open_keyed(path, &dek, sets)?;
    mark_ready(keys, &mut w, &kek, &dek)?;
    Ok(Opened {
        conn,
        key: Some(dek),
        protection: Protection::Encrypted,
        migrated: false,
    })
}

/// The files of the encrypted copy while it is made.
fn copy_files(db: &Path) -> [PathBuf; 4] {
    let copy = copy_path(db);
    [
        copy.clone(),
        sidecar(&copy, "-wal"),
        sidecar(&copy, "-shm"),
        sidecar(&copy, "-journal"),
    ]
}

/// The one-time migration: the plain database at `path` is copied into an encrypted file,
/// the copy is checked, the plain file is put aside as the backup and the copy takes its
/// place. Every step before the switch leaves the plain database exactly as it was, and
/// whatever stops it, the next start finds one good database: see [`open_main`]'s cases.
/// Failing is not an error of the start: the database opens plain and says why.
fn encrypt_plain(
    path: &Path,
    keys: &Path,
    store: &dyn SecretStore,
    sets: &[MigrationSet],
    earlier: Option<Wrapping>,
    on_encrypting: &dyn Fn(),
    now: i64,
) -> Result<Opened, OpenError> {
    // Whether the store is usable says first of all whether this can be done.
    if let Err(e) = store.get(&probe_id()) {
        return plain_opened(path, sets, PlainWhy::from_store(&e));
    }
    let failed = |why: String| plain_opened(path, sets, PlainWhy::EncryptionFailed(why));
    // What an earlier try left: its keys never held anything (the copy was never switched in),
    // and the copy may be half made. Only keys that open with the store's key are discarded.
    if let Some(w) = &earlier {
        match discard_keys(keys, store, w) {
            Ok(true) => {}
            Ok(false) => return Err(DataKeyError::PlainBesideKeys(path.to_path_buf()).into()),
            Err(e) => return failed(e.to_string()),
        }
    }
    // From here on a failure leaves the plain database as it is and opens it plain.
    on_encrypting();
    if let Err(why) = enough_room(path, dn_models::download::free_space) {
        return failed(why);
    }
    for f in copy_files(path) {
        if let Err(e) = remove_if_there(&f) {
            return failed(e.to_string());
        }
    }
    match backup_path(path).try_exists() {
        Ok(false) => {}
        Ok(true) => {
            return failed(
                "a copy from before an earlier encryption is still in the data folder".into(),
            );
        }
        Err(e) => return failed(e.to_string()),
    }
    let (mut w, kek, dek) = match make_keys(store, KeysState::Migrating, Some(now)) {
        Ok(Ok(k)) => k,
        Ok(Err(why)) => return plain_opened(path, sets, why),
        Err(e) => return failed(e.to_string()),
    };
    if let Err(e) = write_keys(keys, &w) {
        let _ = store.delete(&keychain_id(&w.keychain_id));
        return failed(e.to_string());
    }
    let copy = copy_path(path);
    if let Err(e) = dn_store::encrypt_copy(path, &copy, &dek) {
        for f in copy_files(path) {
            let _ = std::fs::remove_file(f);
        }
        return failed(e.to_string());
    }
    // The switch. The copy is whole and checked; until the first rename the plain database
    // is the one in place, and after it `finish_switch` does the second (a start that finds
    // the database gone does the same).
    // The plain database's own log was merged into it by the copy; what is left of it would
    // sit beside the encrypted file and be read with the wrong key.
    for suffix in ["-wal", "-shm", "-journal"] {
        if let Err(e) = remove_if_there(&sidecar(path, suffix)) {
            for f in copy_files(path) {
                let _ = std::fs::remove_file(f);
            }
            return failed(e.to_string());
        }
    }
    let backup = backup_path(path);
    if let Err(e) = std::fs::rename(path, &backup) {
        // The plain database is still in place: nothing happened. If it isn't, something is
        // wrong that a start can't mend, and it is not hidden behind an empty database.
        if path.exists() {
            return failed(e.to_string());
        }
        return Err(OpenError::KeysFile(backup, e));
    }
    // From here on the start only goes forward: whatever stops it, the next one finds the
    // database gone, the backup, the checked copy and `migrating` keys, and finishes.
    sync_dir(path)?;
    finish_switch(path)?;
    let conn = dn_store::open_keyed(path, &dek, sets)?;
    // The backup stays until the encrypted database has been opened on a later start.
    mark_ready(keys, &mut w, &kek, &dek)?;
    Ok(Opened {
        conn,
        key: Some(dek),
        protection: Protection::Encrypted,
        migrated: true,
    })
}

/// What the copy and the backup need beside the database: about twice its size. Not being
/// able to tell how much room there is doesn't stop the migration; being told there isn't
/// enough does, with its reason.
fn enough_room(path: &Path, free_space: impl Fn(&Path) -> Option<u64>) -> Result<(), String> {
    let size = [path.to_path_buf(), sidecar(path, "-wal")]
        .iter()
        .filter_map(|f| std::fs::metadata(f).ok())
        .map(|m| m.len())
        .sum::<u64>();
    let need = size.saturating_mul(2);
    match path.parent().and_then(free_space) {
        Some(free) if free < need => Err(format!(
            "there isn't enough free disk space: about {} MB are needed to encrypt the data and {} MB are free",
            need.div_ceil(1_000_000),
            free / 1_000_000
        )),
        _ => Ok(()),
    }
}

/// Puts the checked copy where the database is, after the plain one was put aside. Safe to
/// run again: it is what a start does when it finds the database gone, the backup and the
/// copy there.
fn finish_switch(path: &Path) -> Result<(), OpenError> {
    let (copy, backup) = (copy_path(path), backup_path(path));
    if !(copy.is_file() && backup.is_file()) {
        return Err(DataKeyError::DatabaseMissing.into());
    }
    std::fs::rename(&copy, path).map_err(|e| OpenError::KeysFile(copy.clone(), e))?;
    sync_dir(path)
}

fn open_encrypted(
    path: &Path,
    keys: &Path,
    store: &dyn SecretStore,
    sets: &[MigrationSet],
    now: i64,
) -> Result<Opened, OpenError> {
    let mut w = read_keys(keys).ok_or(DataKeyError::KeyMissing(
        "the file with the wrapped key is missing or damaged",
    ))?;
    let kek = match store.get(&keychain_id(&w.keychain_id)) {
        Ok(Some(s)) => DbKey::from_hex(s.expose()).ok_or(DataKeyError::KeyMissing(
            "the key in the password store isn't valid",
        ))?,
        Ok(None) => {
            return Err(DataKeyError::KeyMissing("the password store has no key for it").into());
        }
        Err(e) => return Err(DataKeyError::KeychainUnavailable(e.to_string()).into()),
    };
    let dek = unwrap(&kek, &w.wrapped, &w.aad()).ok_or(DataKeyError::KeyMissing(
        "the password store's key doesn't open the wrapped key",
    ))?;
    let conn = match dn_store::open_keyed(path, &dek, sets) {
        Ok(c) => c,
        Err(StoreError::KeyRefused) => {
            return Err(DataKeyError::KeyMissing("the key doesn't open the database").into());
        }
        Err(e) => return Err(e.into()),
    };
    let due = backup_is_due(w.state, w.migrated_at, w.recovery.is_some(), now);
    // A first start or a migration that was cut short after the encrypted database was in
    // place: it is ready now. Any backup stays until a later start.
    if matches!(w.state, Some(KeysState::Creating | KeysState::Migrating)) {
        mark_ready(keys, &mut w, &kek, &dek)?;
    }
    if due {
        remove_backup(path);
    }
    Ok(Opened {
        conn,
        key: Some(dek),
        protection: Protection::Encrypted,
        migrated: false,
    })
}

/// How long the plain copy from before encryption is kept.
const BACKUP_KEPT_SECS: i64 = 7 * 24 * 60 * 60;

/// When the plain copy from before encryption is deleted: at a start that opens the
/// encrypted database with its keys already `ready` (so it has been opened once, by a start
/// that went on to finish), and then once a recovery key is saved or seven days have passed
/// since the migration began, whichever is first. `migrated_at` is bound into the keys, so a
/// file can't be edited to make the copy due early; a clock that was set back only keeps it
/// longer. The one place that says so.
fn backup_is_due(
    state: Option<KeysState>,
    migrated_at: Option<i64>,
    recovery_saved: bool,
    now: i64,
) -> bool {
    state == Some(KeysState::Ready)
        && (recovery_saved
            || migrated_at.is_some_and(|at| now.saturating_sub(at) >= BACKUP_KEPT_SECS))
}

/// Deletes the plain copy that the migration left, writing zeros over it first. That is not a
/// secure erase: on an SSD, a copy-on-write filesystem, a snapshot or a backup the old
/// blocks may stay. Not finding it is the usual case. If it can't be deleted the start goes
/// on, says so in the log, and tries at the next start.
fn remove_backup(db: &Path) {
    let backup = backup_path(db);
    if !backup.exists() {
        return;
    }
    let result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let len = std::fs::metadata(&backup)?.len();
        let mut f = std::fs::OpenOptions::new().write(true).open(&backup)?;
        let zeros = vec![0u8; 1 << 20];
        let mut left = len;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            f.write_all(&zeros[..n])?;
            left -= n as u64;
        }
        f.sync_all()?;
        drop(f);
        std::fs::remove_file(&backup)
    })();
    match result {
        Ok(()) => {
            if let Err(e) = sync_dir(&backup) {
                tracing::warn!("couldn't sync the folder after removing the backup: {e}");
            }
        }
        Err(e) => tracing::warn!(
            "couldn't remove the copy from before encryption ({}): {e}",
            backup.display()
        ),
    }
}

/// The file SQLite keeps beside the database: `-wal`, `-shm` or `-journal`.
fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Removes what an unfinished first start left, in an order where every stop can be started
/// again from the top: first the write-ahead files (no data ever existed, so a log under the
/// old key must not reach the new database), then the password-store entry, and only then
/// the keys file. The keys file is the commit point: while it is there, this runs again and
/// finds the earlier steps done; once it is gone (and the folder synced), the start is a
/// plain new install with nothing of the old one beside it.
fn discard_unfinished(
    db: &Path,
    keys: &Path,
    store: &dyn SecretStore,
    w: &Wrapping,
) -> Result<bool, OpenError> {
    // Nothing is touched unless these keys are the ones the entry opens (or it is gone).
    if !owns(store, w)? {
        return Ok(false);
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        remove_if_there(&sidecar(db, suffix))?;
    }
    discard_keys(keys, store, w)
}

/// Whether these keys are the password store's own for the entry they name: the entry opens
/// the wrapping (its fields, state included, are bound to it). An entry that isn't there is
/// not a conflict (an earlier try may have deleted it and stopped before the keys file).
fn owns(store: &dyn SecretStore, w: &Wrapping) -> Result<bool, OpenError> {
    let entry = store
        .get(&keychain_id(&w.keychain_id))
        .map_err(|e| DataKeyError::KeychainUnavailable(e.to_string()))?;
    Ok(entry.is_none_or(|s| opens(s.expose(), w)))
}

/// The entry the keys name is in the store and opens their wrapping.
fn authentic(store: &dyn SecretStore, w: &Wrapping) -> Result<bool, dn_secrets::SecretError> {
    Ok(store
        .get(&keychain_id(&w.keychain_id))?
        .is_some_and(|s| opens(s.expose(), w)))
}

fn opens(entry: &str, w: &Wrapping) -> bool {
    DbKey::from_hex(entry)
        .and_then(|kek| unwrap(&kek, &w.wrapped, &w.aad()))
        .is_some()
}

/// The entry and then the keys file, the keys file being the point of no return, but only
/// for keys that are the store's own ([`owns`]); `false` deletes nothing. The keys file is
/// put aside as `almend.keys.discarded`, not deleted: if the entry was gone because the
/// password store lost it, that file is still what a recovery key opens.
fn discard_keys(keys: &Path, store: &dyn SecretStore, w: &Wrapping) -> Result<bool, OpenError> {
    // The file's fields aren't signed by anything but the wrapping, so a copied or edited
    // file could name another database's entry: it is never touched. Nor is one that holds a
    // recovery wrapping: that is the way back to a database that may be somewhere else.
    if w.recovery.is_some() || !owns(store, w)? {
        return Ok(false);
    }
    let id = keychain_id(&w.keychain_id);
    if let Err(e) = store.delete(&id) {
        tracing::warn!("couldn't remove the key of an unfinished start: {e}");
    }
    // Keys put aside earlier stay where they are: this one takes a name of its own.
    std::fs::rename(keys, free_discarded_path(keys)).or_else(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(OpenError::KeysFile(keys.to_path_buf(), e))
        }
    })?;
    sync_dir(keys)?;
    Ok(true)
}

/// Where discarded keys wait.
fn discarded_path(keys: &Path) -> PathBuf {
    sidecar(keys, ".discarded")
}

/// The first name for discarded keys that no earlier ones hold: `almend.keys.discarded`, then
/// `.discarded.1`, `.discarded.2`, … Nothing put aside is ever replaced.
fn free_discarded_path(keys: &Path) -> PathBuf {
    let first = discarded_path(keys);
    if !first.exists() {
        return first;
    }
    (1..)
        .map(|n| sidecar(&first, &format!(".{n}")))
        .find(|p| !p.exists())
        .expect("an unused name")
}

fn remove_if_there(path: &Path) -> Result<(), OpenError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(OpenError::KeysFile(path.to_path_buf(), e)),
    }
}

/// Some file systems can't sync a folder (EINVAL, "not supported"): what was renamed or removed
/// is as safe there as it can be made, and not a failure. Anything else (EIO, ENOSPC) is.
#[cfg(any(unix, test))]
fn folder_cant_be_synced(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::Unsupported
    )
}

/// Makes a rename or removal in `path`'s folder reach the disk (where the system has a way).
fn sync_dir(path: &Path) -> Result<(), OpenError> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        match std::fs::File::open(dir).and_then(|d| d.sync_all()) {
            Ok(()) => {}
            Err(e) if folder_cant_be_synced(&e) => {
                tracing::warn!("{} can't be synced as a folder: {e}", dir.display());
            }
            Err(e) => return Err(OpenError::KeysFile(path.to_path_buf(), e)),
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// `almend.keys` says `ready`: the database exists and has been opened. A hard error if it
/// can't be written, so a database never stays `creating` unnoticed.
fn mark_ready(keys: &Path, w: &mut Wrapping, kek: &DbKey, dek: &DbKey) -> Result<(), OpenError> {
    // The state is part of what the wrapping is bound to, so it is sealed again.
    w.state = Some(KeysState::Ready);
    w.wrapped = wrap(kek, dek, &w.aad())?;
    write_keys(keys, w)
}

/// When the recovery key was made (seconds since 1970), or `None` if there isn't one.
pub fn recovery_made_at(db: &Path) -> Option<i64> {
    read_keys(&keys_path(db))?.recovery.map(|r| r.made_at)
}

/// Whether the recovery key's dialog should open by itself: the data is encrypted and ready,
/// there is no recovery key, and it wasn't offered before.
pub fn recovery_offer_due(db: &Path) -> bool {
    read_keys(&keys_path(db)).is_some_and(|w| {
        w.state == Some(KeysState::Ready)
            && (w.recovery_retyped || (w.recovery.is_none() && !w.recovery_offered))
    })
}

/// Remembers that the dialog was offered, so it opens by itself once.
pub fn mark_recovery_offered(db: &Path) -> Result<(), OpenError> {
    let edit = keys_edit();
    let keys = keys_path(db);
    let mut w = read_keys(&keys).ok_or(DataKeyError::KeyMissing(
        "the keys file is missing or damaged",
    ))?;
    w.recovery_offered = true;
    w.recovery_retyped = false;
    write_keys_held(&edit, &keys, &w)
}

/// Makes `key` a way to the data key, replacing any earlier recovery key in this keys file
/// (an older copy of the file, from a backup, still holds the old wrapping). The data key is
/// read again from the password store's wrapping and goes nowhere else. Returns when it was
/// made.
pub fn add_recovery(
    db: &Path,
    store: &dyn SecretStore,
    key: &RecoveryKey,
) -> Result<i64, OpenError> {
    let edit = keys_edit();
    let keys = keys_path(db);
    let mut w = read_keys(&keys).ok_or(DataKeyError::KeyMissing(
        "the keys file is missing or damaged",
    ))?;
    if w.state != Some(KeysState::Ready) {
        return Err(DataKeyError::KeyMissing("the data isn't encrypted yet").into());
    }
    let entry = store
        .get(&keychain_id(&w.keychain_id))
        .map_err(|e| DataKeyError::KeychainUnavailable(e.to_string()))?
        .ok_or(DataKeyError::KeyMissing(
            "the password store has no key for it",
        ))?;
    let kek = DbKey::from_hex(entry.expose()).ok_or(DataKeyError::KeyMissing(
        "the password store's key is damaged",
    ))?;
    let dek = unwrap(&kek, &w.wrapped, &w.aad()).ok_or(DataKeyError::KeyMissing(
        "the password store's key doesn't open the wrapped key",
    ))?;
    let wrapped = wrap(&key.wrapping_key(&w.database_id), &dek, &w.recovery_aad())?;
    let made_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    w.recovery = Some(RecoveryWrap { wrapped, made_at });
    // A key made now is the one to keep; nothing is left to offer.
    w.recovery_retyped = false;
    write_keys_held(&edit, &keys, &w)?;
    // The plain copy from before encryption goes once a key is saved (see [`backup_is_due`]).
    if backup_is_due(w.state, w.migrated_at, true, now_secs()) {
        remove_backup(db);
    }
    Ok(made_at)
}

/// Why a recovery key didn't open the data.
#[derive(Debug, thiserror::Error)]
pub enum RecoverError {
    /// The key is well formed and doesn't open this data (or there is no recovery key for it).
    #[error("that recovery key doesn't open this data")]
    Wrong,
    /// "Start with an empty Almend" was cut short and not put back: the old data is half
    /// moved aside, and opening it now would be undone by the next start finishing the move.
    #[error(
        "Almend is part-way through setting your old data aside. Choose Start with an empty Almend to finish, or close and open Almend again"
    )]
    MoveUnfinished,
    #[error(transparent)]
    Other(#[from] OpenError),
}

/// The key to the data was lost (the password store has none for it) and the person typed
/// their recovery key: it opens the data key, the data key is checked against the database,
/// and a new key for the password store is made, kept there and used to wrap the data key
/// again. The next start opens as usual and offers a new recovery key, because this one has
/// now been typed. Nothing in the database changes.
pub fn recover(db: &Path, store: &dyn SecretStore, key: &RecoveryKey) -> Result<(), RecoverError> {
    let edit = keys_edit();
    if set_aside_marker(db).exists() {
        return Err(RecoverError::MoveUnfinished);
    }
    let keys = keys_path(db);
    let mut w = read_keys(&keys)
        .filter(|w| w.state == Some(KeysState::Ready))
        .ok_or(RecoverError::Wrong)?;
    let recovery = w.recovery.as_ref().ok_or(RecoverError::Wrong)?;
    let dek = unwrap(
        &key.wrapping_key(&w.database_id),
        &recovery.wrapped,
        &w.recovery_aad(),
    )
    .ok_or(RecoverError::Wrong)?;
    // The wrapping opened, so this is the data key the keys file holds; the database must
    // open with it too, or nothing is stored.
    match dn_store::open_connection_keyed(db, &dek) {
        Ok(_) => {}
        Err(StoreError::KeyRefused) => return Err(RecoverError::Wrong),
        Err(e) => return Err(RecoverError::Other(e.into())),
    }
    let kek = random_key()?;
    keep_key(store, &keychain_id(&w.keychain_id), &kek)
        .map_err(|why| DataKeyError::KeychainUnavailable(why.words().to_string()))
        .map_err(OpenError::from)?;
    w.wrapped = wrap(&kek, &dek, &w.aad())?;
    w.recovery_retyped = true;
    write_keys_held(&edit, &keys, &w)?;
    Ok(())
}

/// Every file of discarded keys beside `keys` (`.discarded`, `.discarded.1`, …).
fn discarded_keys(keys: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (keys.parent(), keys.file_name()) else {
        return Vec::new();
    };
    let prefix = format!("{}.discarded", name.to_string_lossy());
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with(&prefix) && !n.contains(".set-aside-")
        })
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

/// Written before "Start with an empty Almend" moves anything, and removed when it is done:
/// its content is the time the files are named with. A start that finds it finishes the job
/// before it looks at anything else, so a crash in the middle never leaves a database
/// without its log files or its keys, or keys without their database.
fn set_aside_marker(db: &Path) -> PathBuf {
    sidecar(db, ".set-aside-pending")
}

/// Every file that holds the old data, the database before its keys.
fn aside_files(db: &Path) -> Vec<PathBuf> {
    let keys = keys_path(db);
    let backup = backup_path(db);
    let mut files = vec![
        sidecar(db, "-wal"),
        sidecar(db, "-shm"),
        sidecar(db, "-journal"),
        db.to_path_buf(),
        backup.clone(),
        sidecar(&backup, "-wal"),
        sidecar(&backup, "-shm"),
        sidecar(&backup, "-journal"),
    ];
    files.extend(discarded_keys(&keys));
    files.extend(copy_files(db));
    files.push(keys);
    files
}

fn aside_name(f: &Path, stamp: i64) -> PathBuf {
    sidecar(f, &format!(".set-aside-{stamp}"))
}

/// Moves each of `files` that is there to its set-aside name, noting each one moved.
/// Nothing is overwritten.
fn move_aside(files: &[PathBuf], stamp: i64, moved: &mut Vec<PathBuf>) -> Result<(), OpenError> {
    for f in files {
        if f.exists() && aside_name(f, stamp).exists() {
            return Err(OpenError::AsideTaken(aside_name(f, stamp)));
        }
    }
    for f in files {
        match std::fs::rename(f, aside_name(f, stamp)) {
            Ok(()) => moved.push(f.clone()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(OpenError::KeysFile(f.clone(), e)),
        }
    }
    Ok(())
}

/// "Start with an empty Almend": everything that holds the old data is moved aside, whole,
/// beside where it was (`<name>.set-aside-<stamp>`): the encrypted database and its log
/// files, the plain copy from before encryption if it is still there, a half-made encrypted
/// copy, keys put aside earlier, and `almend.keys`. Nothing is deleted or overwritten, and the
/// next start is a new install, so nothing the new install does (a recovery key saved, the
/// plain copy's retention) can touch the old files. If a move fails, those already moved go
/// back and the folder is as it was; if the process ends in the middle, the next start
/// finishes the move ([`resume_set_aside`]), so the database is never apart from its log.
pub fn set_aside(db: &Path, stamp: i64) -> Result<(), OpenError> {
    set_aside_using(db, stamp, &sync_dir)
}

/// [`set_aside`] with the way the folder is synced given, so a failing one can be tried.
fn set_aside_using(
    db: &Path,
    stamp: i64,
    sync: &dyn Fn(&Path) -> Result<(), OpenError>,
) -> Result<(), OpenError> {
    // A move cut short earlier is finished first.
    resume_set_aside(db)?;
    let _edit = keys_edit();
    let marker = set_aside_marker(db);
    let fail = |e| OpenError::KeysFile(marker.clone(), e);
    // Made whole or not at all: written and synced under another name, then renamed, so
    // after a crash the marker is either not there or exactly the time and a line end. The
    // line end is last, so a marker cut short can't read as a different time.
    let tmp = sidecar(&marker, ".tmp");
    (|| {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(format!("{stamp}\n").as_bytes())?;
        f.sync_all()
    })()
    .map_err(fail)?;
    std::fs::rename(&tmp, &marker).map_err(fail)?;
    if let Err(e) = sync(db) {
        // Nothing has moved. The marker goes again, or the next start would move the data
        // aside although the person was told it couldn't be.
        take_marker_back(db, &marker, sync)?;
        return Err(e);
    }
    let mut moved = Vec::new();
    if let Err(e) = move_aside(&aside_files(db), stamp, &mut moved) {
        for m in moved.iter().rev() {
            // Best effort: a file that can't go back is still beside its old place, and the
            // marker stays, so the next start finishes the move instead.
            if let Err(back) = std::fs::rename(aside_name(m, stamp), m) {
                // Said as what it is: the next start finishes the move, not "it failed".
                tracing::warn!(
                    "couldn't put {} back after {e}: {back}; the next start finishes the move",
                    m.display()
                );
                return Err(OpenError::MoveUnfinished);
            }
        }
        // Put back: the marker goes, and its removal is made durable so it can't come back.
        take_marker_back(db, &marker, sync)?;
        return Err(e);
    }
    std::fs::remove_file(&marker).map_err(fail)?;
    sync(db)
}

/// The move didn't happen, so its marker must not stay: the next start would carry it out.
/// If it can't be removed that is said, with what will happen, not reported as a clean undo.
fn take_marker_back(
    db: &Path,
    marker: &Path,
    sync: &dyn Fn(&Path) -> Result<(), OpenError>,
) -> Result<(), OpenError> {
    remove_if_there(marker)
        .and_then(|()| sync(db))
        .map_err(|_| OpenError::MarkerStays(marker.to_path_buf()))
}

/// A start finds the marker [`set_aside`] left: the move was cut short, so it is finished
/// now, before anything is looked at. A marker that can't be read as a time was cut short
/// before anything moved, and is removed.
fn resume_set_aside(db: &Path) -> Result<(), OpenError> {
    match finish_set_aside(db) {
        // The marker is still there, so the move is still part-way: said as that (the person
        // was told to press the button that failed again), unless the error already says what
        // to do about a file in the way or a marker that stays.
        Err(e)
            if !matches!(
                e,
                OpenError::AsideTaken(_) | OpenError::MarkerStays(_) | OpenError::MoveUnfinished
            ) && set_aside_marker(db).try_exists().unwrap_or(true) =>
        {
            tracing::warn!("couldn't finish moving the data aside: {e}");
            Err(OpenError::MoveUnfinished)
        }
        other => other,
    }
}

fn finish_set_aside(db: &Path) -> Result<(), OpenError> {
    let marker = set_aside_marker(db);
    if !marker.try_exists().unwrap_or(false) {
        return Ok(());
    }
    let _edit = keys_edit();
    // Only exactly what was written: the digits and the line end that comes last.
    let stamp = std::fs::read_to_string(&marker).ok().and_then(|t| {
        t.strip_suffix('\n')
            .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|d| d.parse::<i64>().ok())
    });
    if let Some(stamp) = stamp {
        move_aside(&aside_files(db), stamp, &mut Vec::new())?;
    }
    remove_if_there(&marker)?;
    sync_dir(db)
}

/// Written by "Delete all local data" once everything else is done, removed when the files
/// and keys are gone: the running app holds the database and the keys file open, so they go
/// at the next start, which finishes the job before it looks at anything. It is only written
/// when the app is about to restart, so a start never finds one by surprise.
fn delete_marker(db: &Path) -> PathBuf {
    sidecar(db, ".delete-pending")
}

/// Whether `name` is a file Almend itself makes beside the database for older or pending
/// data: the plain copy from before encryption, a half-made encrypted copy (each with their
/// log files), discarded keys, the markers, and any of them set aside (`.set-aside-<time>`).
/// Nothing else that happens to start with the same letters.
fn is_older_file(name: &str, db_name: &str, keys_name: &str) -> bool {
    let all_digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let base = match name.rfind(".set-aside-") {
        Some(i) if all_digits(&name[i + ".set-aside-".len()..]) => &name[..i],
        _ => name,
    };
    let db_kinds = ["", ".plain-backup", ".encrypting"]
        .iter()
        .flat_map(|mid| {
            ["", "-wal", "-shm", "-journal"]
                .iter()
                .map(move |s| (*mid, *s))
        })
        .any(|(mid, s)| base == format!("{db_name}{mid}{s}"));
    let discarded = base
        .strip_prefix(&format!("{keys_name}.discarded"))
        .is_some_and(|rest| rest.is_empty() || rest.strip_prefix('.').is_some_and(all_digits));
    db_kinds
        || discarded
        || base == keys_name
        || base == format!("{keys_name}.tmp")
        || base == format!("{db_name}.delete-pending")
        || base == format!("{db_name}.set-aside-pending")
        || base == format!("{db_name}.set-aside-pending.tmp")
}

/// Everything beside the live database that holds older data (see [`is_older_file`]): files
/// and links only (a folder with such a name is not Almend's and is left alone). Never the
/// live database, its log files, `almend.keys` or the delete marker. A folder that can't be
/// listed is an error, not an empty answer.
fn older_files(db: &Path) -> std::io::Result<Vec<PathBuf>> {
    let keys = keys_path(db);
    let skip = [
        db.to_path_buf(),
        sidecar(db, "-wal"),
        sidecar(db, "-shm"),
        sidecar(db, "-journal"),
        keys.clone(),
        delete_marker(db),
    ];
    let (Some(dir), Some(db_name), Some(keys_name)) =
        (db.parent(), db.file_name(), keys.file_name())
    else {
        return Ok(Vec::new());
    };
    let (db_name, keys_name) = (
        db_name.to_string_lossy().into_owned(),
        keys_name.to_string_lossy().into_owned(),
    );
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let named = path
            .file_name()
            .is_some_and(|n| is_older_file(&n.to_string_lossy(), &db_name, &keys_name));
        let not_a_folder = std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir());
        if named && not_a_folder && !skip.contains(&path) {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// Removes `path`; the plain copy is overwritten with zeros first (a regular file only: a
/// link is removed itself, never written through).
fn erase(path: &Path) -> std::io::Result<()> {
    let plain = path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().contains(".plain-backup"));
    let before = std::fs::symlink_metadata(path)?;
    if plain && before.is_file() {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_OPEN_REPARSE_POINT: a link put there since the check is opened as
            // itself, and caught below, not followed.
            opts.custom_flags(0x0020_0000);
        }
        let mut f = opts.open(path)?;
        let opened = f.metadata()?;
        // What was opened must be the file that was checked, with no other name: a link put
        // there between the check and the open, or a file with a second name, is removed
        // without being written through.
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt;
            opened.dev() == before.dev() && opened.ino() == before.ino() && opened.nlink() == 1
        };
        // Windows: no reparse point (FILE_ATTRIBUTE_REPARSE_POINT). The number of names a file
        // has isn't readable there without `unsafe`, so a second name for the plain copy is
        // not caught on Windows.
        #[cfg(windows)]
        let same = {
            use std::os::windows::fs::MetadataExt;
            opened.is_file() && opened.file_attributes() & 0x0000_0400 == 0
        };
        #[cfg(not(any(unix, windows)))]
        let same = opened.is_file();
        if !same {
            drop(f);
            return std::fs::remove_file(path);
        }
        let len = opened.len();
        let zeros = vec![0u8; 1 << 20];
        let mut left = len;
        while left > 0 {
            let n = left.min(zeros.len() as u64) as usize;
            f.write_all(&zeros[..n])?;
            left -= n as u64;
        }
        f.sync_all()?;
    }
    std::fs::remove_file(path)
}

/// Removes the key `w` names from the password store, but only if it is this file's own:
/// the keys file isn't signed, so another database's entry can't be removed by naming it.
fn remove_entry(store: &dyn SecretStore, w: &Wrapping) -> Result<(), String> {
    match owns(store, w) {
        Ok(true) => {
            let id = keychain_id(&w.keychain_id);
            match store.delete(&id) {
                Ok(_) => Ok(()),
                // Some backends report an error after the item is already gone: asked
                // again, an entry that isn't there is the answer wanted.
                Err(e) if matches!(store.get(&id), Ok(None)) => {
                    tracing::info!("the password store said '{e}' but the entry is gone");
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            }
        }
        Ok(false) => {
            tracing::info!(
                "a keys file names an entry that isn't its own: left in the password store"
            );
            Ok(())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// "Delete all local data" for an encrypted database, after the rows are wiped: the keys of
/// everything older are removed from the password store and everything older is deleted
/// now (those files aren't open). Returns what could not be done, in the person's words.
pub fn delete_older(db: &Path, store: &dyn SecretStore) -> Vec<&'static str> {
    let _edit = keys_edit();
    let mut failed = Vec::new();
    let older = match older_files(db) {
        Ok(older) => older,
        Err(e) => {
            tracing::warn!("couldn't list the data folder for older copies: {e}");
            return vec!["older copies of your data"];
        }
    };
    // Their keys first: with the entry gone, the files are unreadable even if one stays.
    for f in &older {
        let is_keys = f.file_name().is_some_and(|n| {
            let n = n.to_string_lossy();
            n.contains("almend.keys") && !n.ends_with(".tmp")
        });
        if !is_keys {
            continue;
        }
        match read_keys(f) {
            Some(w) => {
                if let Err(e) = remove_entry(store, &w) {
                    tracing::warn!(
                        "couldn't remove the key to older data from the password store: {e}"
                    );
                    failed.push("the key to older data in the system keychain");
                }
            }
            None => tracing::info!(
                "{} can't be read as a keys file: its entry, if any, is left in the password store",
                f.display()
            ),
        }
    }
    for f in &older {
        if let Err(e) = erase(f)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("couldn't delete {}: {e}", f.display());
            failed.push("older copies of your data");
        }
    }
    failed
}

/// Writes the marker whole and makes it reach the disk, on the handle that wrote it (a
/// read-only handle can't be flushed on Windows).
fn write_delete_marker(db: &Path) -> std::io::Result<()> {
    use std::io::Write;
    // A stale marker (or a link planted in its place) is removed itself, never written
    // through: the file is then made new, which doesn't follow a link either.
    let marker = delete_marker(db);
    match std::fs::remove_file(&marker) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)?;
    f.write_all(b"delete")?;
    f.sync_all()?;
    drop(f);
    sync_dir(db).map_err(|e| std::io::Error::other(e.to_string()))
}

/// The last step of "Delete all local data", only when nothing else failed: a marker is
/// written (and reaches the disk) so the next start deletes the live database and
/// `almend.keys`, and then the key to the live data is removed from the password store. The
/// marker comes first: if it can't be written the key is still there and the app goes on; if
/// the key can't be removed the marker is removed again. A start cut short between the two
/// finds the marker and finishes the job. The caller restarts the app at once.
pub fn delete_live(db: &Path, store: &dyn SecretStore) -> Vec<&'static str> {
    let _edit = keys_edit();
    let marker = delete_marker(db);
    if let Err(e) = write_delete_marker(db) {
        tracing::warn!("couldn't write the delete marker: {e}");
        // Part of it may be on disk: it goes again, and if it can't, the person is told.
        if let Err(e) = remove_if_there(&marker).and_then(|()| sync_dir(db)) {
            tracing::warn!("couldn't take the delete marker back: {e}");
            return vec![DELETE_PENDING];
        }
        return vec!["your data file and its key file"];
    }
    let live = read_keys(&keys_path(db));
    if live.is_none() {
        tracing::info!("no readable keys file: no entry to remove from the password store");
    }
    if let Some(w) = live
        && let Err(e) = remove_entry(store, &w)
    {
        tracing::warn!("couldn't remove the key to the data from the password store: {e}");
        // Nothing may be pending: a start never deletes data the person went on using.
        if let Err(e) = remove_if_there(&marker).and_then(|()| sync_dir(db)) {
            // The marker is still there, so the next start deletes what they would go on
            // using. They are told to close Almend, not to try again.
            tracing::warn!("couldn't take the delete marker back: {e}");
            return vec![DELETE_PENDING];
        }
        return vec!["the key to your data in the system keychain"];
    }
    Vec::new()
}

/// What [`delete_live`] answers when the marker could not be taken back: the deletion will
/// finish at the next start, and the person must close Almend now.
pub const DELETE_PENDING: &str = "a deletion that finishes the next time Almend opens";

/// A start finds the marker [`delete_live`] left: the live database, its log files and
/// `almend.keys` go now, with the key's entry once more (a failure to remove it is logged:
/// without the keys file and database it opens nothing), then older files again, and the
/// marker last, so a start cut short is finished by the next one. The start is then a new
/// install.
fn finish_delete_all(db: &Path, store: &dyn SecretStore) -> Result<(), OpenError> {
    let marker = delete_marker(db);
    if !marker.try_exists().unwrap_or(false) {
        return Ok(());
    }
    let _edit = keys_edit();
    let keys = keys_path(db);
    if let Some(w) = read_keys(&keys)
        && let Err(e) = remove_entry(store, &w)
    {
        tracing::warn!("couldn't remove the key to the deleted data from the password store: {e}");
    }
    let gone = |f: &Path| match erase(f) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    // The live files must go: the marker stays until they have, so the next start tries again.
    for f in [
        sidecar(db, "-wal"),
        sidecar(db, "-shm"),
        sidecar(db, "-journal"),
        db.to_path_buf(),
        keys,
    ] {
        gone(&f).map_err(|e| OpenError::KeysFile(f.clone(), e))?;
    }
    // Older copies were handled when the person asked (their keys are gone); one that can't be
    // removed now is said in the log and doesn't stop the app from starting.
    match older_files(db) {
        Ok(older) => {
            for f in older {
                if let Err(e) = gone(&f) {
                    tracing::warn!("couldn't delete {}: {e}", f.display());
                }
            }
        }
        Err(e) => tracing::warn!("couldn't list the data folder for older copies: {e}"),
    }
    // The removals reach the disk before the marker goes, or a power cut could keep the
    // marker's removal and lose a file's.
    sync_dir(db)?;
    remove_if_there(&marker)?;
    sync_dir(db)
}

/// Whether the plain copy from before encryption is still in the data folder.
pub fn plain_copy_kept(db: &Path) -> bool {
    backup_path(db).exists()
}

/// One read-modify-write of `almend.keys` at a time: making a recovery key and remembering
/// that it was offered each read the file, change one thing and write it whole.
static KEYS_EDIT: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn keys_edit() -> std::sync::MutexGuard<'static, ()> {
    KEYS_EDIT.lock().unwrap_or_else(|p| p.into_inner())
}

/// Another connection to the database [`open_main`] opened, with the same key.
pub fn open_more(path: &Path, key: Option<&DbKey>) -> dn_store::Result<Connection> {
    match key {
        Some(k) => dn_store::open_connection_keyed(path, k),
        None => dn_store::open_connection(path),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_secrets::MemoryStore;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!("almend-data-key-{}", dn_core::Id::new()));
            std::fs::create_dir_all(&d).unwrap();
            TempDir(d)
        }
        fn db(&self) -> PathBuf {
            self.0.join("almend.sqlite3")
        }
        /// The password-store entry this folder's database uses.
        fn id(&self) -> SecretId {
            let file: KeysFile =
                serde_json::from_slice(&std::fs::read(self.0.join(KEYS_FILE)).unwrap()).unwrap();
            keychain_id(&file.keychain_id)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A password store that remembers which entries were made.
    #[derive(Default)]
    struct Recording {
        inner: MemoryStore,
        set_ids: std::sync::Mutex<Vec<SecretId>>,
    }
    impl SecretStore for Recording {
        fn get(&self, id: &SecretId) -> Result<Option<Secret>, dn_secrets::SecretError> {
            self.inner.get(id)
        }
        fn set(&self, id: &SecretId, v: &Secret) -> Result<(), dn_secrets::SecretError> {
            self.set_ids.lock().unwrap().push(id.clone());
            self.inner.set(id, v)
        }
        fn delete(&self, id: &SecretId) -> Result<bool, dn_secrets::SecretError> {
            self.inner.delete(id)
        }
    }

    /// A password store that is there and says no, as a locked one or a refusal does.
    struct Refusing;
    impl SecretStore for Refusing {
        fn get(&self, _: &SecretId) -> Result<Option<Secret>, dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Denied("refused".into()))
        }
        fn set(&self, _: &SecretId, _: &Secret) -> Result<(), dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Denied("refused".into()))
        }
        fn delete(&self, _: &SecretId) -> Result<bool, dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Denied("refused".into()))
        }
    }

    /// A password store that takes a key and doesn't give it back (or gives another), and
    /// remembers what was put in and taken out.
    struct Forgetful {
        gives_another: bool,
        set_ids: std::sync::Mutex<Vec<SecretId>>,
        deleted: std::sync::Mutex<Vec<SecretId>>,
    }
    impl Forgetful {
        fn new(gives_another: bool) -> Self {
            Self {
                gives_another,
                set_ids: Default::default(),
                deleted: Default::default(),
            }
        }
    }
    impl SecretStore for Forgetful {
        fn get(&self, _: &SecretId) -> Result<Option<Secret>, dn_secrets::SecretError> {
            Ok(self.gives_another.then(|| Secret::new("0".repeat(64))))
        }
        fn set(&self, id: &SecretId, _: &Secret) -> Result<(), dn_secrets::SecretError> {
            self.set_ids.lock().unwrap().push(id.clone());
            Ok(())
        }
        fn delete(&self, id: &SecretId) -> Result<bool, dn_secrets::SecretError> {
            self.deleted.lock().unwrap().push(id.clone());
            Ok(true)
        }
    }

    /// A password store that can be told to fail, as a locked or missing one does.
    struct Broken;
    impl SecretStore for Broken {
        fn get(&self, _: &SecretId) -> Result<Option<Secret>, dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Unavailable(
                "no secret service".into(),
            ))
        }
        fn set(&self, _: &SecretId, _: &Secret) -> Result<(), dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Unavailable(
                "no secret service".into(),
            ))
        }
        fn delete(&self, _: &SecretId) -> Result<bool, dn_secrets::SecretError> {
            Err(dn_secrets::SecretError::Unavailable(
                "no secret service".into(),
            ))
        }
    }

    fn put(c: &Connection, title: &str) {
        c.execute(
            "INSERT INTO store_conversations (id, title, created_at, updated_at) VALUES (?1, ?1, 1, 1)",
            [title],
        )
        .unwrap();
    }
    fn titles(c: &Connection) -> Vec<String> {
        c.prepare("SELECT title FROM store_conversations ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn a_new_install_is_encrypted_and_reopens_with_the_keychain_key_alone() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        let first = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(first.protection, Protection::Encrypted);
        put(&first.conn, "kept");
        // More connections use the same key.
        let more = open_more(&dir.db(), first.key.as_ref()).unwrap();
        assert_eq!(titles(&more), ["kept"]);
        drop((first, more));
        let head = std::fs::read(dir.db()).unwrap();
        assert_ne!(&head[..16], b"SQLite format 3\0");
        // Only the password store's key and the file are needed.
        let again = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(again.protection, Protection::Encrypted);
        assert_eq!(titles(&again.conn), ["kept"]);
    }

    #[test]
    fn the_data_key_is_never_stored_as_it_is() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        let dek = opened.key.as_ref().unwrap().hex();
        let kek = store.get(&dir.id()).unwrap().unwrap();
        let file = std::fs::read_to_string(dir.0.join(KEYS_FILE)).unwrap();
        assert!(!file.contains(dek.as_str()), "the data key is in the file");
        assert!(
            !file.contains(kek.expose()),
            "the keychain key is in the file"
        );
        assert_ne!(dek.as_str(), kek.expose());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.0.join(KEYS_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn no_key_in_the_password_store_means_the_app_does_not_start_and_no_new_database_is_made() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        put(&open_main(&dir.db(), &store, &[]).unwrap().conn, "kept");
        let before = std::fs::read(dir.db()).unwrap();
        // A computer with a fresh password store: the data is there, the key isn't.
        let fresh = MemoryStore::new();
        let err = open_main(&dir.db(), &fresh, &[]).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::KeyMissing(_))),
            "{err}"
        );
        assert_eq!(
            std::fs::read(dir.db()).unwrap(),
            before,
            "the database changed"
        );
        // And with the key back, nothing was lost.
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
            ["kept"]
        );
    }

    #[test]
    fn a_missing_or_damaged_keys_file_or_a_wrong_keychain_key_is_a_missing_key() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        let keys = dir.0.join(KEYS_FILE);
        let good = std::fs::read(&keys).unwrap();
        for (what, bytes) in [
            ("damaged", Some(b"{ not json".to_vec())),
            ("empty", Some(Vec::new())),
            (
                "another version",
                Some(
                    br#"{"version":2,"keychain_id":"x","database_id":"y","keychain":"AAAA"}"#
                        .to_vec(),
                ),
            ),
            ("missing", None),
        ] {
            match &bytes {
                Some(b) => std::fs::write(&keys, b).unwrap(),
                None => std::fs::remove_file(&keys).unwrap(),
            }
            let err = open_main(&dir.db(), &store, &[]).err().unwrap();
            assert!(
                matches!(err, OpenError::Key(DataKeyError::KeyMissing(_))),
                "{what}: {err}"
            );
        }
        std::fs::write(&keys, &good).unwrap();
        // A changed byte in the wrapped key is caught by the tag.
        let mut tampered: KeysFile = serde_json::from_slice(&good).unwrap();
        let mut raw = base64::engine::general_purpose::STANDARD
            .decode(&tampered.keychain)
            .unwrap();
        *raw.last_mut().unwrap() ^= 1;
        tampered.keychain = base64::engine::general_purpose::STANDARD.encode(raw);
        std::fs::write(&keys, serde_json::to_vec(&tampered).unwrap()).unwrap();
        assert!(matches!(
            open_main(&dir.db(), &store, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::KeyMissing(_))
        ));
        std::fs::write(&keys, &good).unwrap();
        // Another keychain key doesn't unwrap it.
        store
            .set(
                &dir.id(),
                &Secret::new(random_key().unwrap().hex().as_str()),
            )
            .unwrap();
        assert!(matches!(
            open_main(&dir.db(), &store, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::KeyMissing(_))
        ));
        // A key that isn't a key at all.
        store.set(&dir.id(), &Secret::new("not a key")).unwrap();
        assert!(matches!(
            open_main(&dir.db(), &store, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::KeyMissing(_))
        ));
    }

    #[test]
    fn a_password_store_that_cant_be_reached_is_its_own_error_for_encrypted_data() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        let err = open_main(&dir.db(), &Broken, &[]).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::KeychainUnavailable(_))),
            "{err}"
        );
    }

    #[test]
    fn a_new_install_without_a_usable_password_store_is_plain_and_says_why() {
        let dir = TempDir::new();
        let opened = open_main(&dir.db(), &Broken, &[]).unwrap();
        assert!(matches!(
            opened.protection,
            Protection::Plain(PlainWhy::NoKeychain(_))
        ));
        assert!(opened.key.is_none());
        put(&opened.conn, "kept");
        drop(opened);
        assert_eq!(
            &std::fs::read(dir.db()).unwrap()[..16],
            b"SQLite format 3\0"
        );
        assert!(
            !dir.0.join(KEYS_FILE).exists(),
            "a keys file was made for nothing"
        );
        // It stays plain and says the same while the store is unusable.
        let again = open_main(&dir.db(), &Broken, &[]).unwrap();
        assert!(matches!(
            again.protection,
            Protection::Plain(PlainWhy::NoKeychain(_))
        ));
        assert_eq!(titles(&again.conn), ["kept"]);
    }

    /// A database from before encryption, with `titles` in it.
    fn plain_install(dir: &TempDir, titles: &[&str]) {
        let c = dn_store::open(&dir.db(), &[]).unwrap();
        for t in titles {
            put(&c, t);
        }
    }
    fn is_plain_file(path: &Path) -> bool {
        std::fs::read(path)
            .map(|b| b.len() > 16 && &b[..16] == b"SQLite format 3\0")
            .unwrap_or(false)
    }
    fn backup(dir: &TempDir) -> PathBuf {
        backup_path(&dir.db())
    }
    fn open_at(db: &Path, store: &dyn SecretStore, now: i64) -> Result<Opened, OpenError> {
        open_main_at(db, store, &[], &|| {}, now)
    }

    #[test]
    fn the_start_says_once_when_the_one_time_encryption_begins_and_only_then() {
        use std::cell::Cell;
        let begun = Cell::new(0);
        let say = || begun.set(begun.get() + 1);
        // A new install, a plain database with no usable store, and an encrypted one: nothing
        // to wait for.
        let fresh = TempDir::new();
        let store = MemoryStore::new();
        let opened = open_main_with(&fresh.db(), &store, &[], &say).unwrap();
        assert!(!opened.migrated);
        drop(opened);
        let again = open_main_with(&fresh.db(), &store, &[], &say).unwrap();
        assert!(!again.migrated);
        drop(again);
        let no_store = TempDir::new();
        plain_install(&no_store, &["one"]);
        let opened = open_main_with(&no_store.db(), &Refusing, &[], &say).unwrap();
        assert!(!opened.migrated);
        drop(opened);
        assert_eq!(begun.get(), 0);
        // A plain database with a usable store: said once, and the open says it migrated.
        let old = TempDir::new();
        plain_install(&old, &["one"]);
        let opened = open_main_with(&old.db(), &store, &[], &say).unwrap();
        assert!(opened.migrated);
        drop(opened);
        assert_eq!(begun.get(), 1);
        // The start after it has nothing to say.
        let next = open_main_with(&old.db(), &store, &[], &say).unwrap();
        assert!(!next.migrated);
        assert_eq!(begun.get(), 1);
    }

    #[test]
    fn a_plain_database_is_encrypted_with_its_data_kept_and_a_backup_for_a_while() {
        let dir = TempDir::new();
        plain_install(&dir, &["one", "two", "three"]);
        let store = MemoryStore::new();
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(opened.protection, Protection::Encrypted);
        assert_eq!(titles(&opened.conn), ["one", "three", "two"]);
        put(&opened.conn, "four");
        drop(opened);
        // The database is encrypted now; the plain one is put aside whole, and nothing else is
        // left over.
        assert!(!is_plain_file(&dir.db()));
        assert!(is_plain_file(&backup(&dir)));
        assert_eq!(state_of(&dir).as_deref(), Some("ready"));
        for left in copy_files(&dir.db()) {
            assert!(!left.exists(), "{} was left", left.display());
        }
        let aside = dn_store::open(&backup(&dir), &[]).unwrap();
        assert_eq!(titles(&aside), ["one", "three", "two"]);
        drop(aside);
        // The next start opens the encrypted database; the plain copy is kept for seven days.
        let second = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(second.protection, Protection::Encrypted);
        assert_eq!(titles(&second.conn), ["four", "one", "three", "two"]);
        assert!(
            backup(&dir).exists(),
            "the plain copy went at the next start"
        );
        drop(second);
        std::fs::remove_file(backup(&dir)).unwrap();
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn).len(),
            4
        );
    }

    #[test]
    fn a_plain_database_stays_plain_and_untouched_when_there_is_no_usable_password_store() {
        for (what, refused) in [("unreachable", false), ("refused", true)] {
            let dir = TempDir::new();
            plain_install(&dir, &["one"]);
            let opened = if refused {
                open_main(&dir.db(), &Refusing, &[]).unwrap()
            } else {
                open_main(&dir.db(), &Broken, &[]).unwrap()
            };
            match (&opened.protection, refused) {
                (Protection::Plain(PlainWhy::KeychainRefused(_)), true) => {}
                (Protection::Plain(PlainWhy::NoKeychain(_)), false) => {}
                (other, _) => panic!("{what}: {other:?}"),
            }
            assert_eq!(titles(&opened.conn), ["one"]);
            drop(opened);
            assert!(is_plain_file(&dir.db()), "{what}");
            assert!(!dir.0.join(KEYS_FILE).exists(), "{what}");
            assert!(!backup(&dir).exists(), "{what}");
        }
    }

    #[test]
    fn a_key_the_store_doesnt_give_back_leaves_a_plain_database_unencrypted() {
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        let store = Forgetful::new(false);
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert!(matches!(
            opened.protection,
            Protection::Plain(PlainWhy::NoKeychain(_))
        ));
        assert_eq!(titles(&opened.conn), ["one"]);
        drop(opened);
        assert!(is_plain_file(&dir.db()));
        assert!(!dir.0.join(KEYS_FILE).exists());
    }

    #[test]
    fn an_encryption_that_cant_start_is_said_and_the_plain_database_is_as_it_was() {
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        // A copy from before an earlier encryption is in the way: nothing is overwritten.
        std::fs::write(backup(&dir), b"an older copy").unwrap();
        let store = MemoryStore::new();
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert!(
            matches!(
                opened.protection,
                Protection::Plain(PlainWhy::EncryptionFailed(_))
            ),
            "{:?}",
            opened.protection
        );
        assert_eq!(titles(&opened.conn), ["one"]);
        drop(opened);
        assert_eq!(std::fs::read(backup(&dir)).unwrap(), b"an older copy");
        assert!(is_plain_file(&dir.db()));
    }

    #[test]
    fn an_earlier_try_that_stopped_before_the_switch_is_started_again_from_the_top() {
        let dir = TempDir::new();
        plain_install(&dir, &["one", "two"]);
        let store = Recording::default();
        // As far as an earlier start got: keys written, a half-made copy beside the database.
        let (w, _kek, _dek) = make_keys(&store, KeysState::Migrating, Some(0))
            .unwrap()
            .ok()
            .unwrap();
        write_keys(&dir.0.join(KEYS_FILE), &w).unwrap();
        let first = keychain_id(&w.keychain_id);
        std::fs::write(copy_path(&dir.db()), b"half of a copy").unwrap();
        std::fs::write(sidecar(&copy_path(&dir.db()), "-wal"), b"half a log").unwrap();
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(opened.protection, Protection::Encrypted);
        assert_eq!(titles(&opened.conn), ["one", "two"]);
        drop(opened);
        assert!(
            store.inner.get(&first).unwrap().is_none(),
            "the earlier entry is still there"
        );
        assert_ne!(dir.id(), first);
        assert!(is_plain_file(&backup(&dir)));
        for left in copy_files(&dir.db()) {
            assert!(!left.exists());
        }
    }

    #[test]
    fn a_stop_between_the_two_renames_of_the_switch_is_finished_by_the_next_start() {
        let dir = TempDir::new();
        plain_install(&dir, &["one", "two"]);
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        // As it is after the plain database was put aside and before the copy took its
        // place: no database, the backup, the checked copy, the keys still `migrating`.
        std::fs::rename(dir.db(), copy_path(&dir.db())).unwrap();
        reseal(&dir, &store, KeysState::Migrating);
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(opened.protection, Protection::Encrypted);
        assert_eq!(titles(&opened.conn), ["one", "two"]);
        drop(opened);
        // The backup stays for a start after this one.
        assert!(backup(&dir).exists());
        assert_eq!(state_of(&dir).as_deref(), Some("ready"));
        drop(open_at(&dir.db(), &store, i64::MAX / 2).unwrap());
        assert!(!backup(&dir).exists());
    }

    #[test]
    fn a_stop_after_the_switch_and_before_ready_opens_and_keeps_the_backup_one_more_start() {
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        reseal(&dir, &store, KeysState::Migrating);
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(titles(&opened.conn), ["one"]);
        drop(opened);
        assert!(backup(&dir).exists());
        assert_eq!(state_of(&dir).as_deref(), Some("ready"));
        drop(open_at(&dir.db(), &store, i64::MAX / 2).unwrap());
        assert!(!backup(&dir).exists());
    }

    #[test]
    fn a_database_gone_in_the_middle_of_a_migration_without_its_copy_is_a_missing_database() {
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        reseal(&dir, &store, KeysState::Migrating);
        std::fs::remove_file(dir.db()).unwrap();
        let keys = std::fs::read(dir.0.join(KEYS_FILE)).unwrap();
        assert!(matches!(
            open_main(&dir.db(), &store, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::DatabaseMissing)
        ));
        assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), keys);
        assert!(backup(&dir).exists());
    }

    /// The data key the recovery wrapping gives for `key`, if it opens.
    fn through_recovery(dir: &TempDir, key: &RecoveryKey) -> Option<DbKey> {
        let w = read_keys(&dir.0.join(KEYS_FILE))?;
        let aad = w.recovery_aad();
        unwrap(
            &key.wrapping_key(&w.database_id),
            &w.recovery.as_ref()?.wrapped,
            &aad,
        )
    }

    #[test]
    fn a_recovery_key_opens_the_same_data_key_and_the_old_one_stops_when_a_new_one_is_made() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        put(&opened.conn, "kept");
        let dek = opened.key.as_ref().unwrap().hex().to_string();
        drop(opened);
        assert_eq!(recovery_made_at(&dir.db()), None);
        let (first, second) = (
            RecoveryKey::generate().unwrap(),
            RecoveryKey::generate().unwrap(),
        );
        let made = add_recovery(&dir.db(), &store, &first).unwrap();
        assert_eq!(recovery_made_at(&dir.db()), Some(made));
        assert_eq!(
            through_recovery(&dir, &first).unwrap().hex().to_string(),
            dek
        );
        // The key is nowhere in the file, and the password store's way in still works.
        let file = std::fs::read_to_string(dir.0.join(KEYS_FILE)).unwrap();
        // The whole text, not its 4-character groups: a group turns up in the base64 and hex
        // of the file by chance now and then (#1461).
        let text = first.to_text();
        assert!(!file.contains(text.as_str()), "the key is in the keys file");
        assert!(
            !file.contains(&text.replace('-', "")),
            "the key, without dashes, is in the keys file"
        );
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
            ["kept"]
        );
        // A new key replaces it: the old one no longer opens anything.
        add_recovery(&dir.db(), &store, &second).unwrap();
        assert!(through_recovery(&dir, &first).is_none());
        assert_eq!(
            through_recovery(&dir, &second).unwrap().hex().to_string(),
            dek
        );
        // The wrapping is for this database only: derived for another, it doesn't open.
        let w = read_keys(&dir.0.join(KEYS_FILE)).unwrap();
        let wrapped = w.recovery.as_ref().unwrap().wrapped.clone();
        assert!(
            unwrap(
                &second.wrapping_key("another database"),
                &wrapped,
                &w.recovery_aad()
            )
            .is_none()
        );
    }

    #[test]
    fn two_edits_of_the_keys_file_at_once_both_stay() {
        for _ in 0..20 {
            let dir = TempDir::new();
            let store = MemoryStore::new();
            drop(open_main(&dir.db(), &store, &[]).unwrap());
            let db = dir.db();
            std::thread::scope(|s| {
                s.spawn(|| {
                    add_recovery(&db, &store, &RecoveryKey::generate().unwrap()).unwrap();
                });
                s.spawn(|| mark_recovery_offered(&db).unwrap());
            });
            let w = read_keys(&dir.0.join(KEYS_FILE)).unwrap();
            assert!(w.recovery.is_some() && w.recovery_offered);
        }
    }

    /// An encrypted install with one chat and a recovery key; `store` is the one that has the
    /// key, and a new `MemoryStore` stands for a computer that lost it.
    fn install_with_recovery(dir: &TempDir, store: &MemoryStore) -> RecoveryKey {
        put(&open_main(&dir.db(), store, &[]).unwrap().conn, "kept");
        let key = RecoveryKey::generate().unwrap();
        add_recovery(&dir.db(), store, &key).unwrap();
        key
    }

    #[test]
    fn a_recovery_key_brings_back_a_lost_key_without_touching_the_data() {
        let dir = TempDir::new();
        let key = install_with_recovery(&dir, &MemoryStore::new());
        let lost = MemoryStore::new();
        assert!(matches!(
            open_main(&dir.db(), &lost, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::KeyMissing(_))
        ));
        let db_before = std::fs::read(dir.db()).unwrap();
        recover(&dir.db(), &lost, &key).unwrap();
        assert_eq!(std::fs::read(dir.db()).unwrap(), db_before);
        // The password store has a key again and the start opens as usual.
        assert_eq!(
            titles(&open_main(&dir.db(), &lost, &[]).unwrap().conn),
            ["kept"]
        );
        // This key was typed: the dialog offers a new one at the next start, once.
        assert!(recovery_offer_due(&dir.db()));
        mark_recovery_offered(&dir.db()).unwrap();
        assert!(!recovery_offer_due(&dir.db()));
        // It still works (nothing was used up), for a computer that loses the key again.
        let lost_again = MemoryStore::new();
        recover(&dir.db(), &lost_again, &key).unwrap();
        assert_eq!(
            titles(&open_main(&dir.db(), &lost_again, &[]).unwrap().conn),
            ["kept"]
        );
    }

    #[test]
    fn a_key_that_doesnt_open_this_data_changes_nothing() {
        let dir = TempDir::new();
        let key = install_with_recovery(&dir, &MemoryStore::new());
        let lost = MemoryStore::new();
        let keys_before = std::fs::read(dir.0.join(KEYS_FILE)).unwrap();
        let other = RecoveryKey::generate().unwrap();
        assert!(matches!(
            recover(&dir.db(), &lost, &other).err().unwrap(),
            RecoverError::Wrong
        ));
        assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), keys_before);
        assert!(
            lost.get(&dir.id()).unwrap().is_none(),
            "a key was put in the store"
        );
        // No recovery key made at all, and no keys file at all: the same answer.
        let bare = TempDir::new();
        drop(open_main(&bare.db(), &MemoryStore::new(), &[]).unwrap());
        assert!(matches!(
            recover(&bare.db(), &MemoryStore::new(), &key)
                .err()
                .unwrap(),
            RecoverError::Wrong
        ));
        std::fs::remove_file(dir.0.join(KEYS_FILE)).unwrap();
        assert!(matches!(
            recover(&dir.db(), &lost, &key).err().unwrap(),
            RecoverError::Wrong
        ));
    }

    #[test]
    fn a_password_store_that_cant_keep_the_new_key_says_so_and_changes_nothing() {
        let dir = TempDir::new();
        let key = install_with_recovery(&dir, &MemoryStore::new());
        let keys_before = std::fs::read(dir.0.join(KEYS_FILE)).unwrap();
        assert!(matches!(
            recover(&dir.db(), &Broken, &key).err().unwrap(),
            RecoverError::Other(OpenError::Key(DataKeyError::KeychainUnavailable(_)))
        ));
        assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), keys_before);
    }

    #[test]
    fn starting_empty_moves_the_encrypted_data_aside_whole_and_the_next_start_is_new() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        let (db, keys) = (
            std::fs::read(dir.db()).unwrap(),
            std::fs::read(dir.0.join(KEYS_FILE)).unwrap(),
        );
        set_aside(&dir.db(), 1_700_000_000).unwrap();
        assert!(!dir.db().exists() && !dir.0.join(KEYS_FILE).exists());
        assert_eq!(
            std::fs::read(dir.0.join("almend.sqlite3.set-aside-1700000000")).unwrap(),
            db
        );
        assert_eq!(
            std::fs::read(dir.0.join("almend.keys.set-aside-1700000000")).unwrap(),
            keys
        );
        let fresh = MemoryStore::new();
        let opened = open_main(&dir.db(), &fresh, &[]).unwrap();
        assert_eq!(opened.protection, Protection::Encrypted);
        assert!(titles(&opened.conn).is_empty());
        // Setting aside again under the same stamp would overwrite: refused, nothing moves.
        drop(opened);
        assert!(set_aside(&dir.db(), 1_700_000_000).is_err());
        assert!(dir.db().exists());
    }

    #[test]
    fn starting_empty_keeps_the_plain_copy_and_a_new_recovery_key_never_touches_it() {
        let dir = TempDir::new();
        // A database that was plain, migrated just now: its plain copy waits.
        {
            let conn = rusqlite::Connection::open(dir.db()).unwrap();
            conn.execute_batch("CREATE TABLE t(title TEXT); INSERT INTO t VALUES ('old')")
                .unwrap();
        }
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        assert!(plain_copy_kept(&dir.db()));
        let plain = std::fs::read(backup_path(&dir.db())).unwrap();
        set_aside(&dir.db(), 5).unwrap();
        assert!(!plain_copy_kept(&dir.db()));
        // The new install saves a recovery key: the old plain copy is not the one deleted.
        let fresh = MemoryStore::new();
        drop(open_main(&dir.db(), &fresh, &[]).unwrap());
        add_recovery(&dir.db(), &fresh, &RecoveryKey::generate().unwrap()).unwrap();
        assert_eq!(
            std::fs::read(sidecar(&backup_path(&dir.db()), ".set-aside-5")).unwrap(),
            plain
        );
    }

    #[test]
    fn a_set_aside_name_already_taken_is_refused_before_anything_moves() {
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        let before: Vec<_> = {
            let mut v: Vec<_> = std::fs::read_dir(&dir.0)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            v.sort();
            v
        };
        // A directory where a keys' set-aside name would go can't be replaced by a file.
        std::fs::create_dir_all(sidecar(&keys_path(&dir.db()), ".set-aside-9").join("x")).unwrap();
        // That name already exists, so it's refused before anything moves.
        assert!(set_aside(&dir.db(), 9).is_err());
        std::fs::remove_dir_all(sidecar(&keys_path(&dir.db()), ".set-aside-9")).unwrap();
        let after: Vec<_> = {
            let mut v: Vec<_> = std::fs::read_dir(&dir.0)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            v.sort();
            v
        };
        assert_eq!(before, after);
        assert!(dir.db().exists() && keys_path(&dir.db()).exists());
    }

    #[test]
    fn starting_empty_moves_every_set_of_discarded_keys_too() {
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        for name in ["almend.keys.discarded", "almend.keys.discarded.1"] {
            std::fs::write(dir.0.join(name), name).unwrap();
        }
        set_aside(&dir.db(), 3).unwrap();
        for name in ["almend.keys.discarded", "almend.keys.discarded.1"] {
            assert!(!dir.0.join(name).exists(), "{name}");
            assert_eq!(
                std::fs::read(dir.0.join(format!("{name}.set-aside-3"))).unwrap(),
                name.as_bytes()
            );
        }
    }

    #[test]
    fn a_move_cut_short_is_finished_by_the_next_start_so_the_log_stays_with_its_database() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        std::fs::write(sidecar(&dir.db(), "-wal"), b"unflushed").unwrap();
        // As if the process ended after the marker and the log file had moved, nothing else.
        std::fs::write(set_aside_marker(&dir.db()), b"42\n").unwrap();
        std::fs::rename(
            sidecar(&dir.db(), "-wal"),
            sidecar(&sidecar(&dir.db(), "-wal"), ".set-aside-42"),
        )
        .unwrap();
        let fresh = MemoryStore::new();
        let opened = open_main(&dir.db(), &fresh, &[]).unwrap();
        // The next start finished it: the old data is all aside, and this is a new install.
        assert!(titles(&opened.conn).is_empty());
        drop(opened);
        assert!(!set_aside_marker(&dir.db()).exists());
        for f in ["almend.sqlite3", "almend.sqlite3-wal", "almend.keys"] {
            assert!(
                dir.0.join(format!("{f}.set-aside-42")).exists(),
                "{f} was not moved aside"
            );
        }
    }

    #[test]
    fn a_marker_that_is_not_exactly_the_time_and_a_line_end_is_not_read_as_one() {
        for (marker, expect_moved) in [
            (&b"42\n"[..], true),
            (b"42", false),
            (b"4", false),
            (b"", false),
            (b"42\n\n", false),
            (b"-42\n", false),
        ] {
            let dir = TempDir::new();
            install_with_recovery(&dir, &MemoryStore::new());
            std::fs::write(set_aside_marker(&dir.db()), marker).unwrap();
            let opened = open_main(&dir.db(), &MemoryStore::new(), &[]);
            let moved = dir.0.join("almend.sqlite3.set-aside-42").exists();
            assert_eq!(moved, expect_moved, "{marker:?}");
            drop(opened);
        }
    }

    #[test]
    fn a_recovery_key_is_refused_while_a_move_is_unfinished_and_starting_empty_finishes_it() {
        let dir = TempDir::new();
        let key = install_with_recovery(&dir, &MemoryStore::new());
        std::fs::write(set_aside_marker(&dir.db()), b"5\n").unwrap();
        assert!(matches!(
            recover(&dir.db(), &MemoryStore::new(), &key).err().unwrap(),
            RecoverError::MoveUnfinished
        ));
        // Nothing was opened or changed by the refusal.
        assert!(dir.db().exists() && dir.0.join(KEYS_FILE).exists());
        set_aside(&dir.db(), 6).unwrap();
        assert!(!set_aside_marker(&dir.db()).exists());
        assert!(dir.0.join("almend.sqlite3.set-aside-5").exists());
        assert!(!dir.db().exists());
    }

    #[test]
    fn a_marker_that_cant_be_taken_back_is_said_not_reported_as_a_clean_undo() {
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        // A folder where the marker is: it can't be removed as a file.
        let marker = set_aside_marker(&dir.db());
        std::fs::create_dir(&marker).unwrap();
        let err = take_marker_back(&dir.db(), &marker, &sync_dir)
            .err()
            .unwrap();
        assert_eq!(
            err.to_string(),
            format!(
                "Couldn't move your data aside. Your data is back where it was, but a leftover file ({}) would move it aside the next time Almend opens. Close Almend and delete that file first.",
                marker.display()
            )
        );
        std::fs::remove_dir(&marker).unwrap();
        assert!(take_marker_back(&dir.db(), &marker, &sync_dir).is_ok());
    }

    #[test]
    fn a_folder_sync_that_fails_takes_the_marker_back_and_moves_nothing() {
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        let failing = |p: &Path| -> Result<(), OpenError> {
            Err(OpenError::KeysFile(
                p.to_path_buf(),
                std::io::Error::other("disk full"),
            ))
        };
        assert!(set_aside_using(&dir.db(), 9, &failing).is_err());
        assert!(!set_aside_marker(&dir.db()).exists());
        assert!(dir.db().exists() && dir.0.join(KEYS_FILE).exists());
        assert!(!dir.0.join("almend.sqlite3.set-aside-9").exists());
    }

    #[test]
    fn only_a_folder_that_cant_be_synced_at_all_is_not_a_failure() {
        use std::io::{Error, ErrorKind};
        assert!(folder_cant_be_synced(&Error::from(ErrorKind::InvalidInput)));
        assert!(folder_cant_be_synced(&Error::from(ErrorKind::Unsupported)));
        #[cfg(unix)]
        assert!(folder_cant_be_synced(&Error::from_raw_os_error(22)));
        assert!(!folder_cant_be_synced(&Error::other("disk full")));
        assert!(!folder_cant_be_synced(&Error::from(
            ErrorKind::PermissionDenied
        )));
    }

    #[cfg(unix)]
    #[test]
    fn finishing_an_unfinished_move_that_fails_again_says_it_is_still_part_way() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        std::fs::write(set_aside_marker(&dir.db()), b"5\n").unwrap();
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o500)).unwrap();
        let moved_by_set_aside = set_aside(&dir.db(), 6);
        let moved_by_start = open_main(&dir.db(), &MemoryStore::new(), &[]).err();
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        // (A process that ignores permissions can move the files: nothing to check.)
        if dir.db().exists() {
            assert!(matches!(moved_by_set_aside, Err(OpenError::MoveUnfinished)));
            assert!(matches!(moved_by_start, Some(OpenError::MoveUnfinished)));
            // The marker is still there for the next try.
            assert!(set_aside_marker(&dir.db()).exists());
        }
    }

    #[test]
    fn a_name_already_taken_says_what_to_do() {
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        std::fs::write(set_aside_marker(&dir.db()), b"8\n").unwrap();
        std::fs::write(dir.0.join("almend.sqlite3.set-aside-8"), b"in the way").unwrap();
        let err = open_main(&dir.db(), &MemoryStore::new(), &[])
            .err()
            .unwrap();
        let taken = dir.0.join("almend.sqlite3.set-aside-8");
        assert_eq!(
            err.to_string(),
            format!(
                "Couldn't move your data aside: a file named {} is already in the data folder. Move it somewhere else, then open Almend again.",
                taken.display()
            )
        );
        assert!(!err.to_string().contains("delete"));
        // Nothing was lost: the database and the keys are where they were.
        assert!(dir.db().exists() && dir.0.join(KEYS_FILE).exists());
    }

    #[test]
    fn a_marker_cut_short_before_it_was_whole_changes_nothing() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        std::fs::write(set_aside_marker(&dir.db()), b"").unwrap();
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
            ["kept"]
        );
        assert!(!set_aside_marker(&dir.db()).exists());
    }

    #[test]
    fn delete_all_removes_older_data_and_every_key_and_the_next_start_is_new() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        let old_entry = dir.id();
        set_aside(&dir.db(), 7).unwrap();
        // The new install, with a plain copy from an earlier migration still waiting.
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        std::fs::write(backup_path(&dir.db()), b"plain chats").unwrap();
        std::fs::write(dir.0.join("almend.keys.discarded"), b"{}").unwrap();
        let live_entry = dir.id();
        assert!(store.get(&old_entry).unwrap().is_some());
        assert!(store.get(&live_entry).unwrap().is_some());

        assert!(delete_older(&dir.db(), &store).is_empty());
        // Older data and its key are gone at once; the live key and files wait.
        let left: Vec<String> = std::fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            left.iter().all(|n| !n.contains("set-aside-")
                && !n.contains("plain-backup")
                && !n.contains("discarded")),
            "{left:?}"
        );
        assert!(store.get(&old_entry).unwrap().is_none());
        assert!(store.get(&live_entry).unwrap().is_some());
        assert!(!delete_marker(&dir.db()).exists());

        // The last step: the live key goes, and a marker for the next start.
        assert!(delete_live(&dir.db(), &store).is_empty());
        assert!(store.get(&live_entry).unwrap().is_none());
        assert!(dir.db().exists() && dir.0.join(KEYS_FILE).exists());
        assert!(delete_marker(&dir.db()).exists());

        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(opened.protection, Protection::Encrypted);
        assert!(titles(&opened.conn).is_empty());
        drop(opened);
        assert!(!delete_marker(&dir.db()).exists());
        assert_ne!(dir.id(), live_entry);
        assert!(store.get(&dir.id()).unwrap().is_some());
    }

    #[test]
    fn a_password_store_that_wont_remove_the_key_says_so_and_leaves_no_marker() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        let failed = delete_live(&dir.db(), &Broken);
        assert_eq!(failed, ["the key to your data in the system keychain"]);
        // Nothing is pending, so a start never deletes data the person went on using.
        assert!(!delete_marker(&dir.db()).exists());
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
            ["kept"]
        );
    }

    #[test]
    fn a_marker_that_cant_be_written_leaves_the_key_in_place() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        let entry = dir.id();
        // A folder where the marker should go: it can't be written.
        std::fs::create_dir(delete_marker(&dir.db())).unwrap();
        let failed = delete_live(&dir.db(), &store);
        // It can't be taken back either, so the person is told to close Almend.
        assert_eq!(failed, [DELETE_PENDING]);
        // The key is still there, so the app goes on with data the next start can open.
        assert!(store.get(&entry).unwrap().is_some());
        // (Taking the stand-in folder away: it is the test's, not a marker.)
        std::fs::remove_dir(delete_marker(&dir.db())).unwrap();
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
            ["kept"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_planted_where_the_marker_goes_is_replaced_not_written_through() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        let outside = std::env::temp_dir().join(format!("almend-outside-{}", dn_core::Id::new()));
        std::fs::write(&outside, b"not almend's").unwrap();
        std::os::unix::fs::symlink(&outside, delete_marker(&dir.db())).unwrap();
        assert!(delete_live(&dir.db(), &store).is_empty());
        assert_eq!(std::fs::read(&outside).unwrap(), b"not almend's");
        assert_eq!(std::fs::read(delete_marker(&dir.db())).unwrap(), b"delete");
        std::fs::remove_file(&outside).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_marker_that_cant_be_taken_back_says_so() {
        use std::os::unix::fs::PermissionsExt;
        // A store that won't remove the key, and shuts the folder as it refuses, so the marker
        // can't be taken back either.
        struct Shuts(MemoryStore, std::path::PathBuf);
        impl SecretStore for Shuts {
            fn get(&self, id: &SecretId) -> Result<Option<Secret>, dn_secrets::SecretError> {
                self.0.get(id)
            }
            fn set(&self, id: &SecretId, v: &Secret) -> Result<(), dn_secrets::SecretError> {
                self.0.set(id, v)
            }
            fn delete(&self, _: &SecretId) -> Result<bool, dn_secrets::SecretError> {
                std::fs::set_permissions(&self.1, std::fs::Permissions::from_mode(0o500)).unwrap();
                Err(dn_secrets::SecretError::Unavailable("locked".into()))
            }
        }
        let dir = TempDir::new();
        let inner = MemoryStore::new();
        install_with_recovery(&dir, &inner);
        let store = Shuts(inner, dir.0.clone());
        let failed = delete_live(&dir.db(), &store);
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        // (A process that ignores permissions can take the marker back: nothing to check.)
        if delete_marker(&dir.db()).exists() {
            assert_eq!(failed, [DELETE_PENDING]);
        }
    }

    #[test]
    fn a_store_that_errors_after_removing_the_entry_is_a_removal() {
        struct ErrorsAfter<'a>(&'a MemoryStore);
        impl SecretStore for ErrorsAfter<'_> {
            fn get(&self, id: &SecretId) -> Result<Option<Secret>, dn_secrets::SecretError> {
                self.0.get(id)
            }
            fn set(&self, id: &SecretId, v: &Secret) -> Result<(), dn_secrets::SecretError> {
                self.0.set(id, v)
            }
            fn delete(&self, id: &SecretId) -> Result<bool, dn_secrets::SecretError> {
                self.0.delete(id)?;
                Err(dn_secrets::SecretError::Unavailable(
                    "gone, and said so".into(),
                ))
            }
        }
        let dir = TempDir::new();
        let inner = MemoryStore::new();
        install_with_recovery(&dir, &inner);
        let store = ErrorsAfter(&inner);
        let entry = dir.id();
        // The key is gone, so the marker stays and the person goes on to the restart.
        assert!(delete_live(&dir.db(), &store).is_empty());
        assert!(store.get(&entry).unwrap().is_none());
        assert!(delete_marker(&dir.db()).exists());
    }

    #[test]
    fn a_start_cut_short_with_some_files_already_gone_is_finished() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        let old = dir.id();
        std::fs::write(delete_marker(&dir.db()), b"delete").unwrap();
        std::fs::remove_file(dir.db()).unwrap();
        std::fs::write(dir.0.join("almend.keys.discarded"), b"{}").unwrap();
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert!(titles(&opened.conn).is_empty());
        assert!(!delete_marker(&dir.db()).exists());
        assert!(!dir.0.join("almend.keys.discarded").exists());
        assert!(store.get(&old).unwrap().is_none());
    }

    #[test]
    fn a_folder_named_like_older_data_is_left_alone_and_blocks_nothing() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        std::fs::create_dir(dir.0.join("almend.keys.discarded")).unwrap();
        std::fs::write(dir.0.join("almend.keys.discarded").join("x"), b"x").unwrap();
        assert!(delete_older(&dir.db(), &store).is_empty());
        assert!(delete_live(&dir.db(), &store).is_empty());
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert!(titles(&opened.conn).is_empty());
        assert!(dir.0.join("almend.keys.discarded").join("x").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_data_folder_that_cant_be_listed_is_said_not_taken_for_empty() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o000)).unwrap();
        let listed = std::fs::read_dir(&dir.0).is_ok();
        let failed = delete_older(&dir.db(), &MemoryStore::new());
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        // (A process that ignores permissions, such as root, can list it: nothing to check.)
        if !listed {
            assert_eq!(failed, ["older copies of your data"]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_standing_in_for_the_live_files_are_removed_not_followed() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        let outside = std::env::temp_dir().join(format!("almend-outside-{}", dn_core::Id::new()));
        std::fs::write(&outside, b"not almend's").unwrap();
        std::fs::remove_file(dir.db()).unwrap();
        std::os::unix::fs::symlink(&outside, dir.db()).unwrap();
        std::fs::write(delete_marker(&dir.db()), b"delete").unwrap();
        finish_delete_all(&dir.db(), &store).unwrap();
        assert!(std::fs::symlink_metadata(dir.db()).is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"not almend's");
        std::fs::remove_file(&outside).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_plain_copy_with_a_second_name_is_unlinked_not_zeroed() {
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        let other = dir.0.join("elsewhere");
        std::fs::write(&other, b"also reachable by another name").unwrap();
        std::fs::hard_link(&other, backup_path(&dir.db())).unwrap();
        assert!(delete_older(&dir.db(), &MemoryStore::new()).is_empty());
        assert!(!backup_path(&dir.db()).exists());
        assert_eq!(
            std::fs::read(&other).unwrap(),
            b"also reachable by another name"
        );
    }

    #[test]
    fn a_start_that_finds_the_marker_deletes_even_when_the_store_wont_remove_the_entry() {
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        std::fs::write(delete_marker(&dir.db()), b"delete").unwrap();
        finish_delete_all(&dir.db(), &Broken).unwrap();
        assert!(!dir.db().exists() && !dir.0.join(KEYS_FILE).exists());
        assert!(!delete_marker(&dir.db()).exists());
    }

    #[test]
    fn only_the_files_almend_makes_are_older_data() {
        let (db, keys) = ("almend.sqlite3", "almend.keys");
        for ours in [
            "almend.sqlite3.plain-backup",
            "almend.sqlite3.plain-backup-wal",
            "almend.sqlite3.encrypting-shm",
            "almend.sqlite3.set-aside-1700000000",
            "almend.sqlite3-wal.set-aside-5",
            "almend.keys.discarded",
            "almend.keys.discarded.12",
            "almend.keys.set-aside-3",
            "almend.keys.discarded.set-aside-3",
            "almend.sqlite3.delete-pending",
            "almend.sqlite3.set-aside-pending",
        ] {
            assert!(is_older_file(ours, db, keys), "{ours}");
        }
        for not_ours in [
            "almend.sqlite3.bak",
            "almend.sqlite3x",
            "almend.keys.old",
            "almend.keys.discarded.x",
            "almend.sqlite3.set-aside-",
            "almend.sqlite3.set-aside-1x",
            "notes.txt",
        ] {
            assert!(!is_older_file(not_ours, db, keys), "{not_ours}");
        }
    }

    #[test]
    fn keys_that_name_another_entry_are_not_removed_from_the_password_store() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        install_with_recovery(&dir, &store);
        // A copy of the keys among the older files, whose entry holds a different key now:
        // it is another database's (or a stale copy), and isn't ours to remove.
        let id = dir.id();
        std::fs::copy(dir.0.join(KEYS_FILE), dir.0.join("almend.keys.discarded")).unwrap();
        store
            .set(&id, &Secret::new(random_key().unwrap().hex().to_string()))
            .unwrap();
        assert!(delete_older(&dir.db(), &store).is_empty());
        assert!(store.get(&id).unwrap().is_some());
        assert!(!dir.0.join("almend.keys.discarded").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_standing_in_for_the_plain_copy_is_removed_not_written_through() {
        let dir = TempDir::new();
        install_with_recovery(&dir, &MemoryStore::new());
        let outside = std::env::temp_dir().join(format!("almend-outside-{}", dn_core::Id::new()));
        std::fs::write(&outside, b"not almend's").unwrap();
        std::os::unix::fs::symlink(&outside, backup_path(&dir.db())).unwrap();
        assert!(delete_older(&dir.db(), &MemoryStore::new()).is_empty());
        assert!(std::fs::symlink_metadata(backup_path(&dir.db())).is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"not almend's");
        std::fs::remove_file(&outside).unwrap();
    }

    #[test]
    fn a_data_folder_that_cant_be_read_is_said_and_nothing_is_touched() {
        let dir = TempDir::new();
        // A directory where the database file should be can't be read as one.
        std::fs::create_dir(dir.db()).unwrap();
        let err = open_main(&dir.db(), &MemoryStore::new(), &[])
            .err()
            .unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::FolderUnreadable(_))),
            "{err}"
        );
        assert!(dir.db().is_dir());
        assert!(!dir.0.join(KEYS_FILE).exists());
    }

    #[test]
    fn saving_a_recovery_key_deletes_the_plain_copy_at_once() {
        const T0: i64 = 1_700_000_000;
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        let store = MemoryStore::new();
        drop(open_at(&dir.db(), &store, T0).unwrap());
        assert!(backup(&dir).exists());
        assert!(plain_copy_kept(&dir.db()));
        add_recovery(&dir.db(), &store, &RecoveryKey::generate().unwrap()).unwrap();
        assert!(!backup(&dir).exists());
        assert!(!plain_copy_kept(&dir.db()));
        assert_eq!(
            titles(&open_at(&dir.db(), &store, T0).unwrap().conn),
            ["one"]
        );
    }

    #[test]
    fn a_recovery_key_that_exists_makes_the_plain_copy_due_at_the_next_start() {
        const T0: i64 = 1_700_000_000;
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        let store = MemoryStore::new();
        drop(open_at(&dir.db(), &store, T0).unwrap());
        // A copy that came back (a restore) is removed at the next start once a key exists.
        let aside = std::fs::read(backup(&dir)).unwrap();
        add_recovery(&dir.db(), &store, &RecoveryKey::generate().unwrap()).unwrap();
        std::fs::write(backup(&dir), aside).unwrap();
        drop(open_at(&dir.db(), &store, T0).unwrap());
        assert!(!backup(&dir).exists());
    }

    #[test]
    fn keys_that_carry_a_recovery_wrapping_are_never_discarded() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        add_recovery(&dir.db(), &store, &RecoveryKey::generate().unwrap()).unwrap();
        // As an unfinished first start looks, with the database gone: the keys would be
        // discarded, but this one holds the way back to a database that may be elsewhere.
        reseal(&dir, &store, KeysState::Creating);
        remove_database(&dir);
        let keys = std::fs::read(dir.0.join(KEYS_FILE)).unwrap();
        assert!(matches!(
            open_main(&dir.db(), &store, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::DatabaseMissing)
        ));
        assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), keys);
        assert!(!discarded_path(&dir.0.join(KEYS_FILE)).exists());
        assert!(store.get(&dir.id()).unwrap().is_some());
    }

    #[test]
    fn a_recovery_key_is_made_only_for_ready_encrypted_data_with_its_password_store_key() {
        let dir = TempDir::new();
        let key = RecoveryKey::generate().unwrap();
        // No keys file at all (nothing encrypted).
        assert!(add_recovery(&dir.db(), &MemoryStore::new(), &key).is_err());
        let store = Recording::default();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        // A store that has lost the key, and one that can't be reached.
        let entry = dir.id();
        store.inner.delete(&entry).unwrap();
        let err = add_recovery(&dir.db(), &store, &key).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::KeyMissing(_))),
            "{err}"
        );
        let err = add_recovery(&dir.db(), &Refusing, &key).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::KeychainUnavailable(_))),
            "{err}"
        );
        assert_eq!(recovery_made_at(&dir.db()), None);
        // Data that isn't ready yet.
        let other = TempDir::new();
        let store2 = MemoryStore::new();
        drop(open_main(&other.db(), &store2, &[]).unwrap());
        reseal(&other, &store2, KeysState::Creating);
        assert!(add_recovery(&other.db(), &store2, &key).is_err());
        assert_eq!(recovery_made_at(&other.db()), None);
    }

    #[test]
    fn the_dialog_is_offered_once_and_not_when_a_key_exists() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        assert!(!recovery_offer_due(&dir.db()));
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        assert!(recovery_offer_due(&dir.db()));
        mark_recovery_offered(&dir.db()).unwrap();
        assert!(!recovery_offer_due(&dir.db()));
        // Opening again keeps what the file says, and a made key stays with it.
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        assert!(!recovery_offer_due(&dir.db()));
        add_recovery(&dir.db(), &store, &RecoveryKey::generate().unwrap()).unwrap();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        assert!(recovery_made_at(&dir.db()).is_some());
        let other = TempDir::new();
        drop(open_main(&other.db(), &store, &[]).unwrap());
        add_recovery(&other.db(), &store, &RecoveryKey::generate().unwrap()).unwrap();
        assert!(!recovery_offer_due(&other.db()), "a key already exists");
    }

    #[test]
    fn keys_edited_to_say_migrating_move_and_delete_nothing() {
        let dir = TempDir::new();
        let store = Recording::default();
        put(&open_main(&dir.db(), &store, &[]).unwrap().conn, "kept");
        let entry = dir.id();
        // A ready keys file edited by hand to say `migrating`, and a plain database planted.
        remove_database(&dir);
        edit_state(&dir, Some("migrating"));
        plain_install(&dir, &["planted"]);
        let (plain, keys) = (
            std::fs::read(dir.db()).unwrap(),
            std::fs::read(dir.0.join(KEYS_FILE)).unwrap(),
        );
        let err = open_main(&dir.db(), &store, &[]).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::PlainBesideKeys(_))),
            "{err}"
        );
        assert!(err.to_string().contains("almend.sqlite3"), "{err}");
        assert_eq!(std::fs::read(dir.db()).unwrap(), plain);
        assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), keys);
        assert!(store.inner.get(&entry).unwrap().is_some());
        assert!(!backup(&dir).exists());
        for f in copy_files(&dir.db()) {
            assert!(!f.exists());
        }
        // The same edit with the database gone and a copy and a backup planted: nothing moves.
        std::fs::remove_file(dir.db()).unwrap();
        std::fs::write(copy_path(&dir.db()), b"planted copy").unwrap();
        std::fs::write(backup(&dir), b"planted backup").unwrap();
        let err = open_main(&dir.db(), &store, &[]).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::DatabaseMissing)),
            "{err}"
        );
        assert!(!dir.db().exists());
        assert_eq!(
            std::fs::read(copy_path(&dir.db())).unwrap(),
            b"planted copy"
        );
        assert_eq!(std::fs::read(backup(&dir)).unwrap(), b"planted backup");
        assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), keys);
        assert!(store.inner.get(&entry).unwrap().is_some());
    }

    #[test]
    fn a_step_that_fails_before_the_switch_opens_the_plain_database_and_says_why() {
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        // The copy's place is taken by a folder that can't be removed as a file.
        std::fs::create_dir(copy_path(&dir.db())).unwrap();
        std::fs::write(copy_path(&dir.db()).join("x"), b"x").unwrap();
        let opened = open_main(&dir.db(), &MemoryStore::new(), &[]).unwrap();
        assert!(
            matches!(
                opened.protection,
                Protection::Plain(PlainWhy::EncryptionFailed(_))
            ),
            "{:?}",
            opened.protection
        );
        assert_eq!(titles(&opened.conn), ["one"]);
        assert!(!backup(&dir).exists());
    }

    #[test]
    fn what_is_left_of_the_plain_databases_log_is_not_left_beside_the_encrypted_file() {
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        std::fs::write(sidecar(&dir.db(), "-wal"), b"").unwrap();
        std::fs::write(sidecar(&dir.db(), "-shm"), b"left").unwrap();
        let opened = open_main(&dir.db(), &MemoryStore::new(), &[]).unwrap();
        assert_eq!(opened.protection, Protection::Encrypted);
        assert_eq!(titles(&opened.conn), ["one"]);
    }

    #[test]
    fn the_migration_needs_about_twice_the_databases_size_and_says_how_much_is_missing() {
        let dir = TempDir::new();
        std::fs::write(dir.db(), vec![0u8; 3_000_000]).unwrap();
        assert!(enough_room(&dir.db(), |_| Some(6_000_000)).is_ok());
        assert!(enough_room(&dir.db(), |_| None).is_ok());
        let why = enough_room(&dir.db(), |_| Some(5_000_000)).unwrap_err();
        assert!(why.contains("6 MB") && why.contains("5 MB"), "{why}");
    }

    const DAY: i64 = 24 * 60 * 60;

    #[test]
    fn the_backup_is_due_once_the_keys_were_ready_and_a_key_is_saved_or_seven_days_passed() {
        let ready = Some(KeysState::Ready);
        let at = Some(1_000);
        // Seven days or a saved recovery key, whichever is first.
        assert!(!backup_is_due(ready, at, false, 1_000 + 7 * DAY - 1));
        assert!(backup_is_due(ready, at, false, 1_000 + 7 * DAY));
        assert!(backup_is_due(ready, at, true, 1_000));
        // A clock set back only keeps it longer; no time recorded means no time passed.
        assert!(!backup_is_due(ready, at, false, 0));
        assert!(!backup_is_due(ready, None, false, i64::MAX));
        assert!(backup_is_due(ready, None, true, 0));
        // Never before the keys were ready at the start.
        for state in [Some(KeysState::Migrating), Some(KeysState::Creating), None] {
            assert!(!backup_is_due(state, at, true, i64::MAX));
        }
    }

    #[test]
    fn the_plain_copy_is_kept_six_days_and_deleted_after_eight() {
        const T0: i64 = 1_700_000_000;
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        let store = MemoryStore::new();
        drop(open_at(&dir.db(), &store, T0).unwrap());
        assert!(backup(&dir).exists());
        for (after, kept) in [(0, true), (DAY, true), (6 * DAY, true), (8 * DAY, false)] {
            let opened = open_at(&dir.db(), &store, T0 + after).unwrap();
            assert_eq!(titles(&opened.conn), ["one"]);
            assert_eq!(backup(&dir).exists(), kept, "after {after} s");
        }
    }

    #[test]
    fn the_time_of_the_migration_cant_be_edited_to_delete_the_copy_early() {
        const T0: i64 = 1_700_000_000;
        let dir = TempDir::new();
        plain_install(&dir, &["one"]);
        let store = MemoryStore::new();
        drop(open_at(&dir.db(), &store, T0).unwrap());
        let keys = dir.0.join(KEYS_FILE);
        let mut file: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&keys).unwrap()).unwrap();
        assert_eq!(file["migrated_at"], T0);
        file["migrated_at"] = serde_json::json!(T0 - 30 * DAY);
        std::fs::write(&keys, serde_json::to_vec(&file).unwrap()).unwrap();
        let err = open_at(&dir.db(), &store, T0 + DAY).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::KeyMissing(_))),
            "{err}"
        );
        assert!(backup(&dir).exists());
    }

    #[test]
    fn a_plain_database_next_to_the_keys_of_an_encrypted_one_is_refused_and_left_alone() {
        for state in [KeysState::Ready, KeysState::Creating] {
            let dir = TempDir::new();
            let store = MemoryStore::new();
            put(
                &open_main(&dir.db(), &store, &[]).unwrap().conn,
                "encrypted",
            );
            reseal(&dir, &store, state);
            // A plain database put in its place (a restore of an old copy).
            let _ = std::fs::remove_file(dir.db());
            remove_database(&dir);
            plain_install(&dir, &["old"]);
            let (plain, keys) = (
                std::fs::read(dir.db()).unwrap(),
                std::fs::read(dir.0.join(KEYS_FILE)).unwrap(),
            );
            let err = open_main(&dir.db(), &store, &[]).err().unwrap();
            assert!(
                matches!(err, OpenError::Key(DataKeyError::PlainBesideKeys(_))),
                "{err}"
            );
            assert_eq!(std::fs::read(dir.db()).unwrap(), plain);
            assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), keys);
            assert!(!backup(&dir).exists());
        }
    }

    #[test]
    fn the_backup_is_written_over_with_zeros_before_it_is_removed() {
        let dir = TempDir::new();
        let db = dir.db();
        let b = backup_path(&db);
        std::fs::write(&b, vec![0xAB; (3 << 20) + 17]).unwrap();
        // Another name for the same file keeps its bytes to look at after the removal.
        let witness = dir.0.join("witness");
        std::fs::hard_link(&b, &witness).unwrap();
        remove_backup(&db);
        assert!(!b.exists());
        let left = std::fs::read(&witness).unwrap();
        assert_eq!(left.len(), (3 << 20) + 17);
        assert!(
            left.iter().all(|&x| x == 0),
            "the backup's bytes were not overwritten"
        );
        // Nothing there is nothing to do.
        remove_backup(&db);
    }

    #[test]
    fn an_empty_file_is_a_new_install() {
        let dir = TempDir::new();
        std::fs::write(dir.db(), b"").unwrap();
        let store = MemoryStore::new();
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(opened.protection, Protection::Encrypted);
        drop(opened);
        assert_eq!(
            open_main(&dir.db(), &store, &[]).unwrap().protection,
            Protection::Encrypted
        );
    }

    #[test]
    fn keys_without_their_database_are_never_replaced_and_nothing_is_made_beside_them() {
        let dir = TempDir::new();
        let store = Recording::default();
        put(&open_main(&dir.db(), &store, &[]).unwrap().conn, "kept");
        let keys = std::fs::read(dir.0.join(KEYS_FILE)).unwrap();
        let made = store.set_ids.lock().unwrap().len();
        let encrypted = std::fs::read(dir.db()).unwrap();
        // A database that is gone (a drive that isn't connected, a file moved aside), and one
        // that is zero bytes long: the keys stay, and no new keys or database are made.
        for what in ["missing", "zero bytes"] {
            if what == "missing" {
                std::fs::remove_file(dir.db()).unwrap();
            } else {
                std::fs::write(dir.db(), b"").unwrap();
            }
            for _ in 0..2 {
                let err = open_main(&dir.db(), &store, &[]).err().unwrap();
                assert!(
                    matches!(err, OpenError::Key(DataKeyError::DatabaseMissing)),
                    "{what}: {err}"
                );
                assert_eq!(
                    std::fs::read(dir.0.join(KEYS_FILE)).unwrap(),
                    keys,
                    "{what}: the keys changed"
                );
                assert_eq!(
                    store.set_ids.lock().unwrap().len(),
                    made,
                    "{what}: a key was made"
                );
            }
            let len = std::fs::metadata(dir.db()).map(|m| m.len()).unwrap_or(0);
            assert_eq!(len, 0, "{what}: a database was made");
        }
        // A damaged keys file is still not ours to replace.
        std::fs::remove_file(dir.db()).unwrap();
        std::fs::write(dir.0.join(KEYS_FILE), b"damaged").unwrap();
        assert!(matches!(
            open_main(&dir.db(), &store, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::DatabaseMissing)
        ));
        assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), b"damaged");
        // Put the database back: it opens again with the keys that were kept.
        std::fs::write(dir.0.join(KEYS_FILE), &keys).unwrap();
        std::fs::write(dir.db(), &encrypted).unwrap();
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
            ["kept"]
        );
    }

    /// Puts `almend.keys` back as a first start leaves it when it stops after writing it.
    /// Seals `almend.keys` again in `state`, as the app does when it flips it.
    fn reseal(dir: &TempDir, store: &dyn SecretStore, state: KeysState) {
        let path = dir.0.join(KEYS_FILE);
        let mut w = read_keys(&path).unwrap();
        let kek = DbKey::from_hex(
            store
                .get(&keychain_id(&w.keychain_id))
                .unwrap()
                .unwrap()
                .expose(),
        )
        .unwrap();
        let dek = unwrap(&kek, &w.wrapped, &w.aad()).unwrap();
        w.state = Some(state);
        w.wrapped = wrap(&kek, &dek, &w.aad()).unwrap();
        write_keys(&path, &w).unwrap();
    }
    /// Edits the state in `almend.keys` by hand: the wrapping isn't sealed again.
    fn edit_state(dir: &TempDir, state: Option<&str>) {
        let path = dir.0.join(KEYS_FILE);
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        match state {
            Some(s) => v["state"] = s.into(),
            None => {
                v.as_object_mut().unwrap().remove("state");
            }
        }
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    }
    fn a_id_text(dir: &TempDir) -> String {
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.0.join(KEYS_FILE)).unwrap()).unwrap();
        v["keychain_id"].as_str().unwrap().to_string()
    }
    fn state_of(dir: &TempDir) -> Option<String> {
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.0.join(KEYS_FILE)).unwrap()).unwrap();
        v["state"].as_str().map(String::from)
    }
    fn remove_database(dir: &TempDir) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(dir.0.join(format!("almend.sqlite3{suffix}")));
        }
    }

    #[test]
    fn keys_put_aside_earlier_are_never_replaced_by_a_later_discard() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        let mut seen = Vec::new();
        for round in 1..=3usize {
            // An unfinished first start again: the keys say "creating" and the database is gone.
            remove_database(&dir);
            reseal(&dir, &store, KeysState::Creating);
            seen.push(std::fs::read(dir.0.join(KEYS_FILE)).unwrap());
            drop(open_main(&dir.db(), &store, &[]).unwrap());
            let mut aside: Vec<_> = std::fs::read_dir(&dir.0)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("almend.keys.discarded")
                })
                .collect();
            aside.sort();
            assert_eq!(aside.len(), round, "round {round}");
            // Each file holds the keys that were put aside in its round.
            let mut held: Vec<_> = aside.iter().map(|p| std::fs::read(p).unwrap()).collect();
            let mut want = seen.clone();
            held.sort();
            want.sort();
            assert_eq!(held, want, "round {round}");
        }
    }

    #[test]
    fn a_first_start_leaves_the_keys_ready_once_its_database_is_open() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        drop(open_main(&dir.db(), &store, &[]).unwrap());
        assert_eq!(state_of(&dir).as_deref(), Some("ready"));
    }

    #[test]
    fn a_first_start_cut_short_before_its_database_starts_fresh_and_removes_its_own_entry() {
        for zero_bytes in [false, true] {
            let dir = TempDir::new();
            let store = Recording::default();
            drop(open_main(&dir.db(), &store, &[]).unwrap());
            let first = dir.id();
            // As if it stopped after writing the keys.
            remove_database(&dir);
            if zero_bytes {
                std::fs::write(dir.db(), b"").unwrap();
            }
            // Leftovers of the cut-short start: they must not reach the new database.
            for suffix in ["-wal", "-shm", "-journal"] {
                std::fs::write(sidecar(&dir.db(), suffix), b"frames under the old key").unwrap();
            }
            reseal(&dir, &store, KeysState::Creating);
            let opened = open_main(&dir.db(), &store, &[]).unwrap();
            assert_eq!(opened.protection, Protection::Encrypted);
            put(&opened.conn, "kept");
            drop(opened);
            // The old entry is gone, a new one opens the new database, and it is ready.
            assert!(
                store.inner.get(&first).unwrap().is_none(),
                "the orphan entry is still there"
            );
            assert_ne!(dir.id(), first);
            assert_eq!(state_of(&dir).as_deref(), Some("ready"));
            assert_eq!(
                titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
                ["kept"]
            );
        }
    }

    #[test]
    fn a_stop_at_any_step_of_clearing_an_unfinished_start_is_started_again_from_the_top() {
        // What is left after each step of `discard_unfinished`, in its order.
        for done in 0..=3 {
            let dir = TempDir::new();
            let store = Recording::default();
            drop(open_main(&dir.db(), &store, &[]).unwrap());
            let first = dir.id();
            remove_database(&dir);
            reseal(&dir, &store, KeysState::Creating);
            for suffix in ["-wal", "-shm", "-journal"] {
                std::fs::write(sidecar(&dir.db(), suffix), b"frames under the old key").unwrap();
            }
            if done >= 1 {
                for suffix in ["-wal", "-shm", "-journal"] {
                    std::fs::remove_file(sidecar(&dir.db(), suffix)).unwrap();
                }
            }
            if done >= 2 {
                assert!(store.inner.delete(&first).unwrap());
            }
            if done >= 3 {
                std::fs::rename(
                    dir.0.join(KEYS_FILE),
                    discarded_path(&dir.0.join(KEYS_FILE)),
                )
                .unwrap();
            }
            let opened = open_main(&dir.db(), &store, &[]).unwrap();
            // The discarded keys are put aside, not deleted.
            assert!(
                discarded_path(&dir.0.join(KEYS_FILE)).is_file(),
                "after step {done}"
            );
            assert_eq!(
                opened.protection,
                Protection::Encrypted,
                "after step {done}"
            );
            put(&opened.conn, "kept");
            drop(opened);
            assert!(
                store.inner.get(&first).unwrap().is_none(),
                "after step {done}"
            );
            assert_ne!(dir.id(), first, "after step {done}");
            assert_eq!(state_of(&dir).as_deref(), Some("ready"));
            assert_eq!(
                titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
                ["kept"]
            );
        }
    }

    #[test]
    fn a_keys_file_that_names_another_databases_entry_never_deletes_it() {
        let (a, b) = (TempDir::new(), TempDir::new());
        let store = Recording::default();
        put(&open_main(&a.db(), &store, &[]).unwrap().conn, "first");
        drop(open_main(&b.db(), &store, &[]).unwrap());
        let (a_id, b_id) = (a.id(), b.id());
        // B's keys edited to say `creating` and to name A's entry, with no database.
        remove_database(&b);
        let path = b.0.join(KEYS_FILE);
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        v["state"] = "creating".into();
        v["keychain_id"] = a_id_text(&a).into();
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        let keys_before = std::fs::read(&path).unwrap();
        // Keys that don't open with the entry they name are nobody's to delete: B doesn't
        // start, and nothing is touched.
        let err = open_main(&b.db(), &store, &[]).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::DatabaseMissing)),
            "{err}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), keys_before);
        assert!(
            store.inner.get(&a_id).unwrap().is_some(),
            "another database's entry was deleted"
        );
        assert_eq!(
            titles(&open_main(&a.db(), &store, &[]).unwrap().conn),
            ["first"]
        );
        assert!(store.inner.get(&b_id).unwrap().is_some());
    }

    #[test]
    fn a_ready_keys_file_edited_to_say_creating_no_longer_opens_and_deletes_nothing() {
        let (a, b) = (TempDir::new(), TempDir::new());
        let store = Recording::default();
        put(&open_main(&a.db(), &store, &[]).unwrap().conn, "first");
        let a_id = a.id();
        // A copy of A's real (ready) keys file in a folder with no database, edited by hand.
        std::fs::copy(a.0.join(KEYS_FILE), b.0.join(KEYS_FILE)).unwrap();
        edit_state(&b, Some("creating"));
        let copied = std::fs::read(b.0.join(KEYS_FILE)).unwrap();
        let err = open_main(&b.db(), &store, &[]).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::DatabaseMissing)),
            "{err}"
        );
        assert_eq!(std::fs::read(b.0.join(KEYS_FILE)).unwrap(), copied);
        assert!(
            store.inner.get(&a_id).unwrap().is_some(),
            "A's entry was deleted by a copy of its keys file"
        );
        assert_eq!(
            titles(&open_main(&a.db(), &store, &[]).unwrap().conn),
            ["first"]
        );
        // The same edit on A's own folder doesn't open it either (and A's database stays).
        edit_state(&a, Some("creating"));
        assert!(matches!(
            open_main(&a.db(), &store, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::KeyMissing(_))
        ));
    }

    #[test]
    fn a_cut_short_first_start_with_a_password_store_that_cant_be_reached_is_said_and_deletes_nothing()
     {
        let dir = TempDir::new();
        let first_store = MemoryStore::new();
        drop(open_main(&dir.db(), &first_store, &[]).unwrap());
        remove_database(&dir);
        reseal(&dir, &first_store, KeysState::Creating);
        let keys = std::fs::read(dir.0.join(KEYS_FILE)).unwrap();
        // Whether these keys are the store's own can't be told, so they stay, and the start
        // says the store can't be reached (a later start, with the store back, clears them).
        let err = open_main(&dir.db(), &Refusing, &[]).err().unwrap();
        assert!(
            matches!(err, OpenError::Key(DataKeyError::KeychainUnavailable(_))),
            "{err}"
        );
        assert_eq!(std::fs::read(dir.0.join(KEYS_FILE)).unwrap(), keys);
        assert!(!dir.db().exists());
    }

    #[test]
    fn keys_that_were_ready_or_say_nothing_or_cant_be_read_stay_a_missing_database() {
        for (what, state) in [
            ("ready", Some("ready")),
            ("no state", None),
            ("unknown", Some("done")),
        ] {
            let dir = TempDir::new();
            let store = Recording::default();
            drop(open_main(&dir.db(), &store, &[]).unwrap());
            let entry = dir.id();
            remove_database(&dir);
            edit_state(&dir, state);
            let keys = std::fs::read(dir.0.join(KEYS_FILE)).unwrap();
            let err = open_main(&dir.db(), &store, &[]).err().unwrap();
            assert!(
                matches!(err, OpenError::Key(DataKeyError::DatabaseMissing)),
                "{what}: {err}"
            );
            assert_eq!(
                std::fs::read(dir.0.join(KEYS_FILE)).unwrap(),
                keys,
                "{what}"
            );
            assert!(
                store.inner.get(&entry).unwrap().is_some(),
                "{what}: the entry was removed"
            );
        }
    }

    #[test]
    fn a_database_that_exists_under_creating_is_opened_and_marked_ready_on_a_later_start() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        put(&open_main(&dir.db(), &store, &[]).unwrap().conn, "kept");
        reseal(&dir, &store, KeysState::Creating);
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
            ["kept"]
        );
        assert_eq!(state_of(&dir).as_deref(), Some("ready"));
    }

    #[test]
    fn a_state_that_cant_be_written_is_an_error_not_a_database_left_creating() {
        let dir = TempDir::new();
        let store = MemoryStore::new();
        put(&open_main(&dir.db(), &store, &[]).unwrap().conn, "kept");
        reseal(&dir, &store, KeysState::Creating);
        // Where the temporary file goes there is a directory: the rewrite fails.
        std::fs::create_dir(dir.0.join("almend.keys.tmp")).unwrap();
        let err = open_main(&dir.db(), &store, &[]).err().unwrap();
        assert!(matches!(err, OpenError::KeysFile(..)), "{err}");
        assert_eq!(state_of(&dir).as_deref(), Some("creating"));
        // Once it can be written, the next start flips it.
        std::fs::remove_dir(dir.0.join("almend.keys.tmp")).unwrap();
        assert_eq!(
            titles(&open_main(&dir.db(), &store, &[]).unwrap().conn),
            ["kept"]
        );
        assert_eq!(state_of(&dir).as_deref(), Some("ready"));
    }

    #[test]
    fn a_leftover_temporary_keys_file_does_not_stop_the_first_start() {
        let dir = TempDir::new();
        std::fs::write(
            dir.0.join("almend.keys.tmp"),
            b"left by a start that was cut short",
        )
        .unwrap();
        let store = MemoryStore::new();
        assert_eq!(
            open_main(&dir.db(), &store, &[]).unwrap().protection,
            Protection::Encrypted
        );
        assert!(!dir.0.join("almend.keys.tmp").exists());
    }

    #[test]
    fn a_locked_or_refusing_password_store_is_its_own_reason_and_not_a_missing_one() {
        let dir = TempDir::new();
        let opened = open_main(&dir.db(), &Refusing, &[]).unwrap();
        assert!(
            matches!(
                opened.protection,
                Protection::Plain(PlainWhy::KeychainRefused(_))
            ),
            "{:?}",
            opened.protection
        );
        drop(opened);
        // Still plain, still saying so; no keys file for a database that isn't encrypted.
        let again = open_main(&dir.db(), &Refusing, &[]).unwrap();
        assert!(matches!(
            again.protection,
            Protection::Plain(PlainWhy::KeychainRefused(_))
        ));
        assert!(!dir.0.join(KEYS_FILE).exists());
    }

    #[test]
    fn a_key_the_password_store_doesnt_give_back_encrypts_nothing() {
        for store in [Forgetful::new(false), Forgetful::new(true)] {
            let dir = TempDir::new();
            let opened = open_main(&dir.db(), &store, &[]).unwrap();
            assert!(
                matches!(
                    opened.protection,
                    Protection::Plain(PlainWhy::NoKeychain(_))
                ),
                "{:?}",
                opened.protection
            );
            drop(opened);
            assert_eq!(
                &std::fs::read(dir.db()).unwrap()[..16],
                b"SQLite format 3\0"
            );
            assert!(!dir.0.join(KEYS_FILE).exists());
            let set = store.set_ids.lock().unwrap().clone();
            assert_eq!(set.len(), 1);
            assert_eq!(*store.deleted.lock().unwrap(), set, "an entry was left");
        }
    }

    #[test]
    fn a_second_data_folder_never_replaces_the_key_of_the_first() {
        // ALMEND_DATA_DIR for a throwaway profile, a restored copy, a volume that wasn't
        // mounted: a new database in another folder, same user, same password store.
        let (a, b) = (TempDir::new(), TempDir::new());
        let store = MemoryStore::new();
        put(&open_main(&a.db(), &store, &[]).unwrap().conn, "first");
        put(&open_main(&b.db(), &store, &[]).unwrap().conn, "second");
        assert_ne!(a.id(), b.id());
        assert_eq!(
            titles(&open_main(&a.db(), &store, &[]).unwrap().conn),
            ["first"]
        );
        assert_eq!(
            titles(&open_main(&b.db(), &store, &[]).unwrap().conn),
            ["second"]
        );
    }

    #[test]
    fn a_keys_file_that_cant_be_written_leaves_no_entry_behind() {
        let dir = TempDir::new();
        let store = Recording::default();
        // A directory where the temporary file goes.
        std::fs::create_dir(dir.0.join("almend.keys.tmp")).unwrap();
        assert!(matches!(
            open_main(&dir.db(), &store, &[]).err().unwrap(),
            OpenError::KeysFile(..)
        ));
        assert!(!dir.db().exists(), "a database was made without its keys");
        let made = store.set_ids.lock().unwrap().clone();
        assert_eq!(made.len(), 1, "the key was never put in the store");
        assert!(
            store.inner.get(&made[0]).unwrap().is_none(),
            "an entry was left in the password store"
        );
    }

    #[test]
    fn a_wrapping_opens_only_for_the_purpose_entry_and_database_it_was_made_for() {
        let (kek, dek) = (random_key().unwrap(), random_key().unwrap());
        let a = aad("keychain", 1, Some(KeysState::Ready), "entry-1", "db-1");
        let wrapped = wrap(&kek, &dek, &a).unwrap();
        assert_eq!(
            unwrap(&kek, &wrapped, &a).unwrap().hex().as_str(),
            dek.hex().as_str()
        );
        for (what, other) in [
            (
                "purpose",
                aad("recovery", 1, Some(KeysState::Ready), "entry-1", "db-1"),
            ),
            (
                "version",
                aad("keychain", 2, Some(KeysState::Ready), "entry-1", "db-1"),
            ),
            (
                "state",
                aad("keychain", 1, Some(KeysState::Creating), "entry-1", "db-1"),
            ),
            ("no state", aad("keychain", 1, None, "entry-1", "db-1")),
            (
                "entry",
                aad("keychain", 1, Some(KeysState::Ready), "entry-2", "db-1"),
            ),
            (
                "database",
                aad("keychain", 1, Some(KeysState::Ready), "entry-1", "db-2"),
            ),
            // Fields don't run into one another.
            (
                "a moved boundary",
                aad("keychain", 1, Some(KeysState::Ready), "entry-1d", "b-1"),
            ),
        ] {
            assert!(unwrap(&kek, &wrapped, &other).is_none(), "{what}");
        }
        assert!(unwrap(&random_key().unwrap(), &wrapped, &a).is_none());
        assert!(unwrap(&kek, &wrapped[..NONCE_LEN], &a).is_none());
        assert!(unwrap(&kek, &[], &a).is_none());
        // Two wrappings of the same key differ (a fresh nonce each time).
        assert_ne!(wrapped, wrap(&kek, &dek, &a).unwrap());
    }

    #[test]
    fn a_keys_file_moved_to_another_database_or_edited_to_another_entry_doesnt_open() {
        let (a, b) = (TempDir::new(), TempDir::new());
        let store = MemoryStore::new();
        put(&open_main(&a.db(), &store, &[]).unwrap().conn, "first");
        drop(open_main(&b.db(), &store, &[]).unwrap());
        // B's database with A's keys file: A's own entry unwraps A's key, which isn't B's.
        let mine = std::fs::read(b.0.join(KEYS_FILE)).unwrap();
        std::fs::copy(a.0.join(KEYS_FILE), b.0.join(KEYS_FILE)).unwrap();
        assert!(matches!(
            open_main(&b.db(), &store, &[]).err().unwrap(),
            OpenError::Key(DataKeyError::KeyMissing(_))
        ));
        std::fs::write(b.0.join(KEYS_FILE), &mine).unwrap();
        // A's wrapped key under B's entry or B's database id.
        for edit in ["keychain_id", "database_id"] {
            let mut theirs: serde_json::Value =
                serde_json::from_slice(&std::fs::read(a.0.join(KEYS_FILE)).unwrap()).unwrap();
            let own: serde_json::Value = serde_json::from_slice(&mine).unwrap();
            theirs[edit] = own[edit].clone();
            std::fs::write(b.0.join(KEYS_FILE), serde_json::to_vec(&theirs).unwrap()).unwrap();
            assert!(
                matches!(
                    open_main(&b.db(), &store, &[]).err().unwrap(),
                    OpenError::Key(DataKeyError::KeyMissing(_))
                ),
                "{edit}"
            );
        }
        std::fs::write(b.0.join(KEYS_FILE), &mine).unwrap();
        assert!(open_main(&b.db(), &store, &[]).is_ok());
        assert_eq!(
            titles(&open_main(&a.db(), &store, &[]).unwrap().conn),
            ["first"]
        );
    }
}
