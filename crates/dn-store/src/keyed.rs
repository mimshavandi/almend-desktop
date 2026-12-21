//! Opening an encrypted database (ADR-0038; feature `sqlcipher`). The key is given to
//! SQLCipher as a raw 256-bit key, so there is no key stretching to wait for, and it is
//! checked before anything else is done with the file:
//!
//! - **there is no build that ignores the key**: this module exists only with the `sqlcipher`
//!   feature, because on plain SQLite `PRAGMA key` does nothing and the file would be read
//!   and written as plain text;
//! - **a wrong key, or a file that isn't encrypted, is refused** ([`StoreError::KeyRefused`])
//!   at the first read, and the file is left as it was. Nothing falls back to opening it
//!   plain, and a plain file is never "read as empty";
//! - the plain openers ([`open`](crate::open), [`open_connection`](crate::open_connection))
//!   refuse an encrypted file too (SQLite reports "not a database").
//!
//! A path with no file yet is created encrypted.

use std::path::Path;

use rusqlite::{Connection, ErrorCode, OpenFlags};
use zeroize::Zeroizing;

use crate::{DbKey, MigrationSet, Result, StoreError, apply_pragmas, create_private_dir, prepare};

/// The settings every database here is made with, pinned so a change of SQLCipher's defaults
/// can't make a file this build wrote unreadable (or readable only by guessing). They sit
/// right after the key, before the first read.
const CIPHER_SETTINGS: &str = "PRAGMA cipher_page_size = 4096; \
     PRAGMA cipher_hmac_algorithm = HMAC_SHA512; \
     PRAGMA cipher_kdf_algorithm = PBKDF2_HMAC_SHA512;";

/// Room for the whole `PRAGMA key` statement (83 bytes) with some to spare, so building it
/// never reallocates: a grown `String` leaves an unwiped copy of the key behind.
const PRAGMA_CAPACITY: usize = 96;

/// `PRAGMA key = "x'<64 hex digits>'";`, in a buffer that is wiped on drop.
fn key_pragma(key: &DbKey) -> Zeroizing<String> {
    // The key is hex digits only, so it can't break out of the literal.
    let mut pragma = Zeroizing::new(String::with_capacity(PRAGMA_CAPACITY));
    let capacity = pragma.capacity();
    pragma.push_str("PRAGMA key = \"x'");
    pragma.push_str(key.hex().as_str());
    pragma.push_str("'\";");
    debug_assert_eq!(pragma.capacity(), capacity, "the key's buffer grew");
    pragma
}

/// A failed `PRAGMA key` as an error that says nothing of the statement: SQLite errors can
/// carry the SQL they failed on, which here holds the key. Only the error's code is kept.
fn key_error(e: &rusqlite::Error) -> StoreError {
    StoreError::Invalid(format!(
        "the database couldn't be given its key (SQLite error {:?})",
        e.sqlite_error_code()
    ))
}

/// Gives `key` to `conn`, pins the cipher settings and reads the schema, which is where a
/// wrong key shows.
fn unlock(conn: &Connection, key: &DbKey) -> Result<()> {
    let pragma = key_pragma(key);
    conn.execute_batch(pragma.as_str())
        .map_err(|e| key_error(&e))?;
    drop(pragma);
    conn.execute_batch(CIPHER_SETTINGS)?;
    // Plain SQLite ignores `PRAGMA key`; only SQLCipher answers this. Features make that
    // impossible in this build, and this says so if a build ever gets it wrong.
    match conn.query_row("PRAGMA cipher_version", [], |r| r.get::<_, String>(0)) {
        Ok(v) if !v.is_empty() => {}
        Ok(_) | Err(rusqlite::Error::QueryReturnedNoRows) => {
            return Err(StoreError::Invalid(
                "this build of SQLite can't encrypt: it has no SQLCipher".into(),
            ));
        }
        Err(e) => return Err(e.into()),
    }
    match conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    }) {
        Ok(_) => Ok(()),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::NotADatabase) => {
            Err(StoreError::KeyRefused)
        }
        Err(e) => Err(e.into()),
    }
}

/// Opens (creating, encrypted, if there is no file) the database at `path` with `key`, sets
/// the pragmas (plus `temp_store = MEMORY`, so nothing temporary reaches the disk in plain
/// text) and runs `sets` and dn-store's own migrations, as [`open`](crate::open) does.
pub fn open_keyed(path: &Path, key: &DbKey, sets: &[MigrationSet]) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        create_private_dir(dir)?;
    }
    let mut conn = Connection::open(path)?;
    unlock(&conn, key)?;
    prepare(&mut conn, sets, true)?;
    Ok(conn)
}

/// Another connection to an encrypted database that [`open_keyed`] already created and
/// migrated, as [`open_connection`](crate::open_connection) is for a plain one: same pragmas,
/// no migrations, and an error (not a new file) if there is no file.
pub fn open_connection_keyed(path: &Path, key: &DbKey) -> Result<Connection> {
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    unlock(&conn, key)?;
    apply_pragmas(&mut conn, true)?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("dn-store-keyed-{}", dn_core::Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
        fn file(&self, name: &str) -> std::path::PathBuf {
            self.0.join(name)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn key(byte: u8) -> DbKey {
        DbKey::from_bytes(Zeroizing::new([byte; 32]))
    }

    const SETS: &[MigrationSet] = &[];

    #[test]
    fn a_new_file_is_created_encrypted_and_migrated_and_reopens_with_its_key() {
        let dir = TempDir::new();
        let path = dir.file("a.db");
        {
            let c = open_keyed(&path, &key(1), SETS).unwrap();
            c.execute(
                "INSERT INTO store_conversations (id, title, created_at, updated_at) VALUES ('c1', 'a-visible-title', 1, 1)",
                [],
            )
            .unwrap();
        }
        let bytes = std::fs::read(&path).unwrap();
        assert_ne!(&bytes[..16], b"SQLite format 3\0");
        assert!(!String::from_utf8_lossy(&bytes).contains("store_conversations"));
        let c = open_keyed(&path, &key(1), SETS).unwrap();
        let title: String = c
            .query_row(
                "SELECT title FROM store_conversations WHERE id = 'c1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(title, "a-visible-title");
        // Reopening migrates nothing twice.
        let n: i64 = c
            .query_row("SELECT count(*) FROM store_conversations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn a_wrong_key_or_no_key_is_refused_and_the_file_is_left_alone() {
        let dir = TempDir::new();
        let path = dir.file("a.db");
        drop(open_keyed(&path, &key(1), SETS).unwrap());
        let before = std::fs::read(&path).unwrap();
        assert!(matches!(
            open_keyed(&path, &key(2), SETS),
            Err(StoreError::KeyRefused)
        ));
        assert!(matches!(
            open_connection_keyed(&path, &key(2)),
            Err(StoreError::KeyRefused)
        ));
        // The plain openers refuse it too: SQLite says it is not a database.
        assert!(crate::open(&path, SETS).is_err());
        assert!(crate::open_connection(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before, "the file changed");
    }

    #[test]
    fn an_encrypted_file_opened_without_its_key_is_refused_by_every_plain_opener() {
        let dir = TempDir::new();
        let path = dir.file("a.db");
        {
            let c = open_keyed(&path, &key(6), SETS).unwrap();
            c.execute(
                "INSERT INTO store_conversations (id, title, created_at, updated_at) VALUES ('c1', 't', 1, 1)",
                [],
            )
            .unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let not_a_database = |e: StoreError| {
            matches!(&e, StoreError::Sqlite(r) if r.sqlite_error_code() == Some(ErrorCode::NotADatabase))
                || matches!(&e, StoreError::Migration { source, .. } if source.sqlite_error_code() == Some(ErrorCode::NotADatabase))
        };
        let e = crate::open(&path, SETS).expect_err("opened without a key");
        assert!(not_a_database(e));
        let e = crate::open_connection(&path).expect_err("opened without a key");
        assert!(not_a_database(e));
        assert_eq!(std::fs::read(&path).unwrap(), before, "the file changed");
    }

    #[test]
    fn the_cipher_settings_are_pinned_and_this_build_has_sqlcipher() {
        let dir = TempDir::new();
        let path = dir.file("a.db");
        let a = open_keyed(&path, &key(7), SETS).unwrap();
        let b = open_connection_keyed(&path, &key(7)).unwrap();
        for c in [&a, &b] {
            let text = |p: &str| -> String {
                c.query_row(&format!("PRAGMA {p}"), [], |r| r.get::<_, String>(0))
                    .unwrap()
            };
            assert!(!text("cipher_version").is_empty());
            assert_eq!(text("cipher_page_size"), "4096");
            assert_eq!(text("cipher_hmac_algorithm"), "HMAC_SHA512");
            assert_eq!(text("cipher_kdf_algorithm"), "PBKDF2_HMAC_SHA512");
        }
    }

    #[test]
    fn the_key_statement_is_built_in_one_buffer_that_never_grows() {
        let pragma = key_pragma(&key(8));
        assert_eq!(pragma.len(), 83);
        assert!(pragma.len() <= PRAGMA_CAPACITY);
        assert_eq!(
            pragma.capacity(),
            PRAGMA_CAPACITY,
            "the buffer was reallocated"
        );
        assert!(pragma.starts_with("PRAGMA key = \"x'08080808"));
    }

    #[test]
    fn an_error_from_the_key_statement_never_carries_the_key() {
        let hex = key(9).hex();
        let sql = format!("PRAGMA key = \"x'{}'\";", hex.as_str());
        // What rusqlite makes of a failed statement: the error holds the SQL.
        let from_sqlite = rusqlite::Error::SqlInputError {
            error: rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_ERROR),
            msg: "near \"key\": syntax error".into(),
            sql,
            offset: 0,
        };
        assert!(format!("{from_sqlite:?}").contains(hex.as_str()));
        let mapped = key_error(&from_sqlite);
        assert!(!mapped.to_string().contains(hex.as_str()));
        assert!(!format!("{mapped:?}").contains(hex.as_str()));
    }

    #[test]
    fn a_plain_file_is_refused_not_read_as_empty_and_not_encrypted_by_the_attempt() {
        let dir = TempDir::new();
        let path = dir.file("plain.db");
        drop(crate::open(&path, SETS).unwrap());
        let before = std::fs::read(&path).unwrap();
        assert_eq!(&before[..16], b"SQLite format 3\0");
        assert!(matches!(
            open_keyed(&path, &key(1), SETS),
            Err(StoreError::KeyRefused)
        ));
        assert!(matches!(
            open_connection_keyed(&path, &key(1)),
            Err(StoreError::KeyRefused)
        ));
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "the plain file changed"
        );
        // It is still the same plain database.
        let c = crate::open(&path, SETS).unwrap();
        c.query_row("SELECT count(*) FROM store_conversations", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap();
    }

    #[test]
    fn a_second_connection_sees_the_first_ones_writes_and_needs_the_file_to_exist() {
        let dir = TempDir::new();
        let path = dir.file("a.db");
        let a = open_keyed(&path, &key(3), SETS).unwrap();
        let b = open_connection_keyed(&path, &key(3)).unwrap();
        a.execute(
            "INSERT INTO store_conversations (id, title, created_at, updated_at) VALUES ('c1', 't', 1, 1)",
            [],
        )
        .unwrap();
        let n: i64 = b
            .query_row("SELECT count(*) FROM store_conversations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let missing = dir.file("missing.db");
        assert!(open_connection_keyed(&missing, &key(3)).is_err());
        assert!(!missing.exists(), "it created a file");
    }

    #[test]
    fn keyed_connections_use_wal_foreign_keys_secure_delete_and_memory_temp_files() {
        let dir = TempDir::new();
        let path = dir.file("a.db");
        let a = open_keyed(&path, &key(4), SETS).unwrap();
        let b = open_connection_keyed(&path, &key(4)).unwrap();
        for c in [&a, &b] {
            let get = |p: &str| -> i64 {
                c.query_row(&format!("PRAGMA {p}"), [], |r| r.get(0))
                    .unwrap()
            };
            assert_eq!(get("foreign_keys"), 1);
            assert_eq!(get("secure_delete"), 1);
            assert_eq!(get("temp_store"), 2, "temporary files are not in memory");
            let mode: String = c
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
        }
        // A plain database keeps its own default.
        let plain = crate::open(&dir.file("p.db"), SETS).unwrap();
        let t: i64 = plain
            .query_row("PRAGMA temp_store", [], |r| r.get(0))
            .unwrap();
        assert_eq!(t, 0);
    }

    #[test]
    fn the_write_ahead_log_of_an_encrypted_database_holds_no_plain_text() {
        let dir = TempDir::new();
        let path = dir.file("a.db");
        let c = open_keyed(&path, &key(5), SETS).unwrap();
        c.execute(
            "INSERT INTO store_conversations (id, title, created_at, updated_at) VALUES ('c1', 'a-distinct-title-for-the-log', 1, 1)",
            [],
        )
        .unwrap();
        let wal = std::fs::read(dir.file("a.db-wal")).unwrap_or_default();
        assert!(!String::from_utf8_lossy(&wal).contains("a-distinct-title-for-the-log"));
    }
}
