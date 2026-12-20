//! The key to Almend's own database (ADR-0038).
//!
//! A random 256-bit **data key** encrypts the database. It is never stored as it is: it sits
//! next to the database, in `almend.keys`, **wrapped** (AES-256-GCM) by a **keychain key**
//! that lives in the system's password store as `device/main-db.<id>` (the id is made with the
//! database and written in `almend.keys`, so every data folder has a key of its own). Later steps add a second
//! wrapping under a key made from a recovery key (and a third for a paired Node), so a new
//! recovery key or a new keychain entry means wrapping the data key again, never encrypting
//! the whole database again.
//!
//! At start, by what is on disk:
//!
//! | The database file | What happens |
//! |---|---|
//! | none (a new install) | a data key and a keychain key are made, and the database is created encrypted. If the password store can't keep a key, it is created plain and says why ([`PlainWhy::NoKeychain`]). |
//! | plain (made before encryption) | opened plain, as before ([`PlainWhy::NotYetEncrypted`], or `NoKeychain` if the store can't be used); the one-time migration is a later step |
//! | encrypted | the keychain key unwraps the data key and the database is opened with it. **Without the key the app does not start** ([`DataKeyError`]); it never makes an empty database in its place. |

use std::path::{Path, PathBuf};

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use base64::Engine as _;
use dn_secrets::{Secret, SecretId, SecretStore};
use dn_store::{Connection, DbKey, MigrationSet, StoreError};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// The wrapped keys, beside the database.
pub const KEYS_FILE: &str = "almend.keys";

/// What the data key is wrapped for: a wrapping made for another purpose doesn't open.
const AAD_KEYCHAIN: &[u8] = b"almend main database key v1: keychain";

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
    /// The password store can't keep or give a key (its own words).
    NoKeychain(String),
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
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Key(#[from] DataKeyError),
    #[error("couldn't write {0}: {1}")]
    KeysFile(PathBuf, std::io::Error),
}

/// What is at the database's path.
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
    /// The data key wrapped by the keychain key: nonce, ciphertext and tag, base64.
    keychain: String,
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
fn wrap(kek: &DbKey, dek: &DbKey) -> Result<Vec<u8>, OpenError> {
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
            Aad::from(AAD_KEYCHAIN),
            &mut *buf,
        )
        .map_err(|_| OpenError::Store(StoreError::Invalid("the key couldn't be wrapped".into())))?;
    let mut out = nonce.to_vec();
    out.extend_from_slice(&buf);
    Ok(out)
}

/// The data key inside `wrapped`, or `None` if `kek` isn't the key it was wrapped with (or
/// the bytes were changed).
fn unwrap(kek: &DbKey, wrapped: &[u8]) -> Option<DbKey> {
    if wrapped.len() < NONCE_LEN {
        return None;
    }
    let (nonce, rest) = wrapped.split_at(NONCE_LEN);
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    let mut buf = Zeroizing::new(rest.to_vec());
    let plain = aead(kek)
        .open_in_place(nonce, Aad::from(AAD_KEYCHAIN), &mut buf)
        .ok()?;
    let bytes: [u8; 32] = plain.try_into().ok()?;
    Some(DbKey::from_bytes(Zeroizing::new(bytes)))
}

/// Writes `almend.keys` whole or not at all (a temporary file, then a rename), readable by
/// the owner only where the system has such a thing.
fn write_keys(path: &Path, id: &str, wrapped: &[u8]) -> Result<(), OpenError> {
    let file = KeysFile {
        version: 1,
        keychain_id: id.to_string(),
        keychain: base64::engine::general_purpose::STANDARD.encode(wrapped),
    };
    let json = serde_json::to_vec_pretty(&file).map_err(StoreError::from)?;
    let fail = |e| OpenError::KeysFile(path.to_path_buf(), e);
    let tmp = path.with_extension("keys.tmp");
    {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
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
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        std::fs::File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(fail)?;
    }
    Ok(())
}

/// The keychain entry's id and the wrapped data key, from `almend.keys`.
fn read_keys(path: &Path) -> Option<(String, Vec<u8>)> {
    let file: KeysFile = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if file.version != 1 || file.keychain_id.is_empty() {
        return None;
    }
    let wrapped = base64::engine::general_purpose::STANDARD
        .decode(file.keychain)
        .ok()?;
    Some((file.keychain_id, wrapped))
}

/// What opening the main database gives: the connection, the key to open more connections
/// to it (`None` for a plain database) and how it is protected.
pub struct Opened {
    pub conn: Connection,
    pub key: Option<DbKey>,
    pub protection: Protection,
}

/// Opens Almend's database at `path` as the table in the module docs says.
pub fn open_main(
    path: &Path,
    store: &dyn SecretStore,
    sets: &[MigrationSet],
) -> Result<Opened, OpenError> {
    let found = look(path).map_err(StoreError::from)?;
    match found {
        Found::Nothing => {
            if let Some(dir) = path.parent() {
                dn_store::create_private_dir(dir).map_err(StoreError::from)?;
            }
            let (dek, kek) = (random_key()?, random_key()?);
            let id = dn_core::Id::new().to_string();
            // The password store first: if it can't keep the key, nothing was encrypted.
            if let Err(e) = store.set(&keychain_id(&id), &Secret::new(kek.hex().as_str())) {
                let conn = dn_store::open(path, sets)?;
                return Ok(Opened {
                    conn,
                    key: None,
                    protection: Protection::Plain(PlainWhy::NoKeychain(e.to_string())),
                });
            }
            if let Err(e) = write_keys(&keys_path(path), &id, &wrap(&kek, &dek)?) {
                // The entry would belong to nothing.
                let _ = store.delete(&keychain_id(&id));
                return Err(e);
            }
            let conn = dn_store::open_keyed(path, &dek, sets)?;
            Ok(Opened {
                conn,
                key: Some(dek),
                protection: Protection::Encrypted,
            })
        }
        Found::Plain => {
            // Whether the store is usable says why this one isn't encrypted yet.
            let why = match store.get(&probe_id()) {
                Ok(_) => PlainWhy::NotYetEncrypted,
                Err(e) => PlainWhy::NoKeychain(e.to_string()),
            };
            let conn = dn_store::open(path, sets)?;
            Ok(Opened {
                conn,
                key: None,
                protection: Protection::Plain(why),
            })
        }
        Found::Encrypted => {
            let (id, wrapped) = read_keys(&keys_path(path)).ok_or(DataKeyError::KeyMissing(
                "the file with the wrapped key is missing or damaged",
            ))?;
            let kek = match store.get(&keychain_id(&id)) {
                Ok(Some(s)) => DbKey::from_hex(s.expose()).ok_or(DataKeyError::KeyMissing(
                    "the key in the password store isn't valid",
                ))?,
                Ok(None) => {
                    return Err(
                        DataKeyError::KeyMissing("the password store has no key for it").into(),
                    );
                }
                Err(e) => return Err(DataKeyError::KeychainUnavailable(e.to_string()).into()),
            };
            let dek = unwrap(&kek, &wrapped).ok_or(DataKeyError::KeyMissing(
                "the password store's key doesn't open the wrapped key",
            ))?;
            let conn = match dn_store::open_keyed(path, &dek, sets) {
                Ok(c) => c,
                Err(StoreError::KeyRefused) => {
                    return Err(
                        DataKeyError::KeyMissing("the key doesn't open the database").into(),
                    );
                }
                Err(e) => return Err(e.into()),
            };
            Ok(Opened {
                conn,
                key: Some(dek),
                protection: Protection::Encrypted,
            })
        }
    }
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
                Some(br#"{"version":2,"keychain_id":"x","keychain":"AAAA"}"#.to_vec()),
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

    #[test]
    fn a_database_made_before_encryption_opens_plain_until_it_is_migrated() {
        let dir = TempDir::new();
        let plain = dn_store::open(&dir.db(), &[]).unwrap();
        put(&plain, "old");
        drop(plain);
        let store = MemoryStore::new();
        let opened = open_main(&dir.db(), &store, &[]).unwrap();
        assert_eq!(
            opened.protection,
            Protection::Plain(PlainWhy::NotYetEncrypted)
        );
        assert_eq!(titles(&opened.conn), ["old"]);
        // Nothing was made for it: no key, no file.
        assert!(store.get(&probe_id()).unwrap().is_none());
        assert!(!dir.0.join(KEYS_FILE).exists());
    }

    #[test]
    fn an_empty_file_is_a_new_install_and_a_stale_keys_file_is_replaced() {
        let dir = TempDir::new();
        std::fs::write(dir.db(), b"").unwrap();
        std::fs::write(dir.0.join(KEYS_FILE), b"stale").unwrap();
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
        // And the first one's database is made again in its place: a new key, the old
        // one is left alone.
        std::fs::remove_file(a.db()).unwrap();
        let old = a.id();
        drop(open_main(&a.db(), &store, &[]).unwrap());
        assert_ne!(a.id(), old);
        assert!(store.get(&old).unwrap().is_some());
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
    fn a_wrapping_made_for_another_purpose_does_not_open() {
        let (kek, dek) = (random_key().unwrap(), random_key().unwrap());
        let wrapped = wrap(&kek, &dek).unwrap();
        assert_eq!(
            unwrap(&kek, &wrapped).unwrap().hex().as_str(),
            dek.hex().as_str()
        );
        assert!(unwrap(&random_key().unwrap(), &wrapped).is_none());
        assert!(unwrap(&kek, &wrapped[..NONCE_LEN]).is_none());
        assert!(unwrap(&kek, &[]).is_none());
        // Two wrappings of the same key differ (a fresh nonce each time).
        assert_ne!(wrapped, wrap(&kek, &dek).unwrap());
    }
}
