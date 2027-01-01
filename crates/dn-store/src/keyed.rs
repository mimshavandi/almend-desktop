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

/// What [`encrypt_copy`] checked, for the log and the tests.
#[derive(Debug, PartialEq, Eq)]
pub struct CopyReport {
    /// Tables (including full-text tables and their shadow tables) whose row counts matched.
    pub tables: usize,
    /// Rows in all of them.
    pub rows: u64,
}

/// Copies the plain database at `plain` into a new encrypted file at `to` (which must not
/// exist) and checks the copy; the plain file is only read (its write-ahead log is merged
/// into it first). This is the one-time migration's data step (ADR-0038):
///
/// 1. `sqlcipher_export` into `to`, with the same cipher settings every other database here
///    has;
/// 2. the copy is opened with `key` like any other keyed database, and must have the same
///    schema, the same number of rows in every table, a clean integrity check, and answer the
///    same full-text query as the original in each of its full-text tables.
///
/// Any failure is an error and the caller removes `to`. Nothing here replaces or deletes the
/// plain file.
pub fn encrypt_copy(plain: &Path, to: &Path, key: &DbKey) -> Result<CopyReport> {
    if to.exists() {
        return Err(StoreError::Invalid(format!(
            "{} is already there",
            to.display()
        )));
    }
    if !plain.is_file() {
        return Err(StoreError::NotFound(plain.display().to_string()));
    }
    {
        // CREATE is for the attached file: SQLite opens it with the connection's flags.
        let src = Connection::open_with_flags(
            plain,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        src.busy_timeout(crate::BUSY_TIMEOUT)?;
        // Everything in the write-ahead log into the file, so the copy has all of it.
        let busy: i64 = src.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        if busy != 0 {
            return Err(StoreError::Invalid(
                "the database is in use by another connection, so its log can't be merged".into(),
            ));
        }
        let attach = attach_statement(to, key);
        src.execute_batch(attach.as_str())
            .map_err(|e| key_error(&e))?;
        drop(attach);
        src.execute_batch(
            "PRAGMA encrypted.cipher_page_size = 4096; \
             PRAGMA encrypted.cipher_hmac_algorithm = HMAC_SHA512; \
             PRAGMA encrypted.cipher_kdf_algorithm = PBKDF2_HMAC_SHA512;",
        )?;
        src.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))?;
        src.execute_batch("DETACH DATABASE encrypted;")?;
    }
    // The copy reaches the disk before anything is switched.
    sync_file(to)?;
    let report = verify_copy(plain, to, key)?;
    // Checking it opened the copy for writing (the journal mode is part of the file), so it
    // reaches the disk once more.
    sync_file(to)?;
    Ok(report)
}

/// (Opened for writing: Windows flushes only a file it may write to.)
fn sync_file(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()
}

/// `ATTACH DATABASE '<to>' AS encrypted KEY "x'<64 hex digits>'";` in one buffer that is
/// wiped on drop and sized so it never grows (as for [`key_pragma`]).
fn attach_statement(to: &Path, key: &DbKey) -> Zeroizing<String> {
    let path = to.display().to_string().replace('\'', "''");
    const HEAD: &str = "ATTACH DATABASE '";
    const MID: &str = "' AS encrypted KEY \"x'";
    const TAIL: &str = "'\";";
    let mut s = Zeroizing::new(String::with_capacity(
        HEAD.len() + path.len() + MID.len() + 64 + TAIL.len(),
    ));
    let capacity = s.capacity();
    s.push_str(HEAD);
    s.push_str(&path);
    s.push_str(MID);
    s.push_str(key.hex().as_str());
    s.push_str(TAIL);
    debug_assert_eq!(s.capacity(), capacity, "the key's buffer grew");
    s
}

fn verify_copy(plain: &Path, to: &Path, key: &DbKey) -> Result<CopyReport> {
    let bad =
        |what: String| StoreError::Invalid(format!("the encrypted copy doesn't match: {what}"));
    let a = Connection::open_with_flags(
        plain,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let b = open_connection_keyed(to, key)?;
    // The same schema: every table, index, trigger and view, by its own SQL.
    let schema = |c: &Connection| -> Result<Vec<(String, String, Option<String>)>> {
        let mut st = c.prepare(
            "SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY type, name",
        )?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    };
    let (sa, sb) = (schema(&a)?, schema(&b)?);
    if sa != sb {
        return Err(bad("its schema differs".into()));
    }
    let (mut tables, mut rows) = (0usize, 0u64);
    let mut fts = Vec::new();
    for (kind, name, sql) in &sa {
        if kind != "table" {
            continue;
        }
        let q = format!("SELECT count(*) FROM \"{}\"", name.replace('"', "\"\""));
        let (na, nb): (i64, i64) = (
            a.query_row(&q, [], |r| r.get(0))?,
            b.query_row(&q, [], |r| r.get(0))?,
        );
        if na != nb {
            return Err(bad(format!("{name} has {nb} rows, not {na}")));
        }
        let (ca, cb) = (checksum(&a, name)?, checksum(&b, name)?);
        if ca != cb {
            return Err(bad(format!("what {name} holds differs")));
        }
        tables += 1;
        rows += na as u64;
        if sql
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains("using fts5"))
        {
            fts.push(name.clone());
        }
    }
    let ok: String = b.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return Err(bad(format!("its integrity check says: {ok}")));
    }
    for name in fts {
        check_fts(&a, &b, &name).map_err(|e| match e {
            StoreError::Invalid(m) => bad(m),
            other => other,
        })?;
    }
    Ok(CopyReport { tables, rows })
}

/// What a table holds, as one number that doesn't depend on the order of the rows: each row's
/// values (with their types) hashed, and the hashes added up. A row that differs, is missing
/// or is added changes it.
fn checksum(c: &Connection, table: &str) -> Result<u64> {
    use rusqlite::types::ValueRef;
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut st = c.prepare(&format!("SELECT * FROM \"{}\"", table.replace('"', "\"\"")))?;
    let columns = st.column_count();
    let mut rows = st.query([])?;
    let mut sum = 0u64;
    while let Some(row) = rows.next()? {
        let mut h = DefaultHasher::new();
        for i in 0..columns {
            match row.get_ref(i)? {
                ValueRef::Null => 0u8.hash(&mut h),
                ValueRef::Integer(v) => (1u8, v).hash(&mut h),
                ValueRef::Real(v) => (2u8, v.to_bits()).hash(&mut h),
                ValueRef::Text(v) => (3u8, v).hash(&mut h),
                ValueRef::Blob(v) => (4u8, v).hash(&mut h),
            }
        }
        sum = sum.wrapping_add(h.finish());
    }
    Ok(sum)
}

/// A full-text table answers a query from its own first row the same way in both copies, and
/// its first rows read back the same.
fn check_fts(a: &Connection, b: &Connection, name: &str) -> Result<()> {
    let quoted = format!("\"{}\"", name.replace('"', "\"\""));
    let first = |c: &Connection| -> Result<Vec<Vec<Option<String>>>> {
        let mut st = c.prepare(&format!("SELECT * FROM {quoted} ORDER BY rowid LIMIT 20"))?;
        let n = st.column_count();
        let rows = st.query_map([], |r| {
            (0..n)
                .map(|i| {
                    r.get_ref(i).map(|v| match v {
                        rusqlite::types::ValueRef::Null => None,
                        rusqlite::types::ValueRef::Text(t) => {
                            Some(String::from_utf8_lossy(t).into_owned())
                        }
                        other => Some(format!("{other:?}")),
                    })
                })
                .collect::<std::result::Result<Vec<_>, _>>()
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    };
    let (ra, rb) = (first(a)?, first(b)?);
    if ra != rb {
        return Err(StoreError::Invalid(format!(
            "the first rows of {name} differ"
        )));
    }
    // A word from the first row that has one.
    let term = ra
        .iter()
        .flatten()
        .flatten()
        .flat_map(|t| t.split(|c: char| !c.is_alphanumeric()))
        .find(|w| w.chars().count() >= 3)
        .map(str::to_string);
    if let Some(term) = term {
        let q = format!("SELECT count(*) FROM {quoted} WHERE {quoted} MATCH ?1");
        let phrase = format!("\"{}\"", term.replace('"', "\"\""));
        let (na, nb): (i64, i64) = (
            a.query_row(&q, [&phrase], |r| r.get(0))?,
            b.query_row(&q, [&phrase], |r| r.get(0))?,
        );
        if na == 0 || na != nb {
            return Err(StoreError::Invalid(format!(
                "a search of {name} for a word it holds finds {nb} rows, not {na}"
            )));
        }
    }
    Ok(())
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

    /// A plain database with ordinary rows and a full-text table, still open (so part of it
    /// is in the write-ahead log).
    fn plain_with_data(dir: &TempDir) -> (std::path::PathBuf, Connection) {
        let path = dir.file("plain.db");
        let c = crate::open(&path, SETS).unwrap();
        for i in 0..50 {
            c.execute(
                "INSERT INTO store_conversations (id, title, created_at, updated_at) VALUES (?1, ?2, 1, 1)",
                rusqlite::params![format!("c{i}"), format!("chat number {i} about gardens")],
            )
            .unwrap();
        }
        c.execute_batch(
            "CREATE VIRTUAL TABLE notes_fts USING fts5(body);
             INSERT INTO notes_fts (body) VALUES ('the tomato plants need water'), ('a note about compost');",
        )
        .unwrap();
        (path, c)
    }

    #[test]
    fn a_plain_database_is_copied_into_an_encrypted_one_and_checked() {
        let dir = TempDir::new();
        let (plain, held) = plain_with_data(&dir);
        let to = dir.file("enc.db");
        let report = encrypt_copy(&plain, &to, &key(10)).unwrap();
        assert!(report.tables >= 2 && report.rows >= 52, "{report:?}");
        // The copy is encrypted, opens only with its key and holds the same data, including
        // what answers a full-text search.
        let bytes = std::fs::read(&to).unwrap();
        assert_ne!(&bytes[..16], b"SQLite format 3\0");
        assert!(!String::from_utf8_lossy(&bytes).contains("tomato"));
        assert!(matches!(
            open_connection_keyed(&to, &key(11)),
            Err(StoreError::KeyRefused)
        ));
        let c = open_keyed(&to, &key(10), SETS).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM store_conversations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 50);
        let hits: i64 = c
            .query_row(
                "SELECT count(*) FROM notes_fts WHERE notes_fts MATCH 'tomato'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 1);
        // The plain file is still the same plain database.
        drop(held);
        assert_eq!(&std::fs::read(&plain).unwrap()[..16], b"SQLite format 3\0");
        let p = crate::open(&plain, SETS).unwrap();
        let n: i64 = p
            .query_row("SELECT count(*) FROM store_conversations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 50);
    }

    #[test]
    fn a_database_in_use_by_a_reader_is_not_copied_with_part_of_its_log_left_behind() {
        let dir = TempDir::new();
        let (plain, writer) = plain_with_data(&dir);
        // A reader that holds a snapshot while more is written: the log can't be merged whole.
        let reader = Connection::open(&plain).unwrap();
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM store_conversations;")
            .unwrap();
        writer
            .execute(
                "INSERT INTO store_conversations (id, title, created_at, updated_at) VALUES ('late', 't', 1, 1)",
                [],
            )
            .unwrap();
        let to = dir.file("enc.db");
        let err = encrypt_copy(&plain, &to, &key(10)).unwrap_err();
        assert!(err.to_string().contains("in use"), "{err}");
    }

    #[test]
    fn a_copy_is_never_made_over_a_file_that_is_there_or_with_an_unwritable_place() {
        let dir = TempDir::new();
        let (plain, _held) = plain_with_data(&dir);
        let there = dir.file("there.db");
        std::fs::write(&there, b"mine").unwrap();
        assert!(encrypt_copy(&plain, &there, &key(10)).is_err());
        assert_eq!(std::fs::read(&there).unwrap(), b"mine");
        // A failed ATTACH says nothing of the key.
        let nowhere = dir.file("no/such/folder/enc.db");
        let err = encrypt_copy(&plain, &nowhere, &key(10)).unwrap_err();
        let hex = key(10).hex();
        assert!(!err.to_string().contains(hex.as_str()), "{err}");
        assert!(!format!("{err:?}").contains(hex.as_str()), "{err:?}");
    }

    #[test]
    fn the_check_refuses_a_copy_that_differs() {
        let dir = TempDir::new();
        let (plain, _held) = plain_with_data(&dir);
        let to = dir.file("enc.db");
        encrypt_copy(&plain, &to, &key(10)).unwrap();
        let c = open_connection_keyed(&to, &key(10)).unwrap();
        // A row is missing.
        c.execute("DELETE FROM store_conversations WHERE id = 'c7'", [])
            .unwrap();
        assert!(
            verify_copy(&plain, &to, &key(10))
                .unwrap_err()
                .to_string()
                .contains("rows")
        );
        // A table is missing.
        c.execute_batch("DROP TABLE notes_fts;").unwrap();
        assert!(
            verify_copy(&plain, &to, &key(10))
                .unwrap_err()
                .to_string()
                .contains("schema")
        );
    }

    #[test]
    fn the_check_refuses_a_value_that_changed_with_the_same_rows_and_reads_tables_named_like_sqlite()
     {
        let dir = TempDir::new();
        let (plain, held) = plain_with_data(&dir);
        // `sqlitexdata` is not one of SQLite's own tables (those are `sqlite_…`).
        held.execute_batch(
            "CREATE TABLE sqlitexdata (n INTEGER, t TEXT); INSERT INTO sqlitexdata VALUES (1, 'a'), (2, 'b');",
        )
        .unwrap();
        let to = dir.file("enc.db");
        encrypt_copy(&plain, &to, &key(10)).unwrap();
        let c = open_connection_keyed(&to, &key(10)).unwrap();
        c.execute("UPDATE sqlitexdata SET t = 'c' WHERE n = 2", [])
            .unwrap();
        let err = verify_copy(&plain, &to, &key(10)).unwrap_err().to_string();
        assert!(err.contains("what sqlitexdata holds differs"), "{err}");
        // The same for a value in a table of the app's own.
        c.execute("UPDATE sqlitexdata SET t = 'b' WHERE n = 2", [])
            .unwrap();
        verify_copy(&plain, &to, &key(10)).unwrap();
        c.execute(
            "UPDATE store_conversations SET title = 'changed' WHERE id = 'c7'",
            [],
        )
        .unwrap();
        let err = verify_copy(&plain, &to, &key(10)).unwrap_err().to_string();
        assert!(err.contains("store_conversations"), "{err}");
    }

    #[test]
    fn the_check_refuses_a_full_text_table_that_answers_differently() {
        let dir = TempDir::new();
        let (plain, _held) = plain_with_data(&dir);
        let to = dir.file("enc.db");
        encrypt_copy(&plain, &to, &key(10)).unwrap();
        // The same number of rows, other words in them.
        let c = open_connection_keyed(&to, &key(10)).unwrap();
        c.execute_batch(
            "DELETE FROM notes_fts; INSERT INTO notes_fts (body) VALUES ('nothing alike'), ('at all');",
        )
        .unwrap();
        let err = verify_copy(&plain, &to, &key(10)).unwrap_err().to_string();
        assert!(err.contains("notes_fts"), "{err}");
    }

    #[test]
    fn the_attach_statement_is_built_in_one_buffer_that_never_grows() {
        let s = attach_statement(Path::new("/tmp/it's here/enc.db"), &key(12));
        assert!(s.contains("'/tmp/it''s here/enc.db'"));
        assert!(s.contains("x'0c0c0c0c"));
        assert_eq!(s.len(), s.capacity(), "the buffer was reallocated");
    }
}
