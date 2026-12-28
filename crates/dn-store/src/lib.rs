//! dn-store — the local SQLite store (ADR-0007, T-CORE-02).
//!
//! - [`paths`]: the per-OS app-data directory and the default database path.
//! - [`migrate`]: a runner that composes every crate's `migrations()` (convention in
//!   `CLAUDE.md`) and applies the ones a database has not seen yet.
//! - [`chat`]: dn-store's own tables, conversations and messages, with UUIDv7 ids and
//!   `updated_at` so they can sync later (ADR-0008).
//! - [`project`]: projects (T-PRJ-01): chats, files and standing instructions grouped
//!   together, with tombstones like chats.
//! - [`tree`]: a chat's messages as a tree, for message versions (ADR-0007 Amendment A).
//! - [`retention`]: data origin and retention (ADR-0022): the generations of each origin,
//!   the clock that never goes back, and the runner that removes an origin's content from
//!   every storing crate.
//!
//! Other crates never open the database themselves: the app opens it with [`open`] and
//! passes `&rusqlite::Connection` around.

pub mod block_send;
pub mod chat;
pub mod key;
#[cfg(feature = "sqlcipher")]
mod keyed;
pub mod migrate;
pub mod paths;
pub mod pin;
pub mod project;
pub mod repair_ask;
pub mod retention;
pub mod summary;
pub mod sync_rows;
pub mod tree;

pub use key::DbKey;
#[cfg(feature = "sqlcipher")]
pub use keyed::{CopyReport, encrypt_copy, open_connection_keyed, open_keyed};
pub use migrate::{MigrationSet, run_migrations};
pub use rusqlite::Connection;

/// Errors from the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("migration {set}#{version} failed: {source}")]
    Migration {
        set: &'static str,
        version: usize,
        source: rusqlite::Error,
    },
    #[error("database has migration {set}#{version}, but this build only knows {known}")]
    NewerSchema {
        set: String,
        version: i64,
        known: usize,
    },
    /// SQLCipher can't tell a wrong key from a file that isn't encrypted: both read as
    /// "not a database". The file is left as it was.
    #[error("the database key was refused: it is wrong, or the file isn't encrypted")]
    KeyRefused,
    #[error("invalid stored value: {0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    /// Content of a service that was disconnected (or is past its age) arrived after its
    /// removal, from work that was still running: it isn't stored (ADR-0022).
    #[error("content from a removed origin: {0}")]
    OriginRemoved(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// dn-store's own migration set.
pub fn migrations() -> &'static [&'static str] {
    chat::MIGRATIONS
}

/// Opens (creating if needed) the database at `path`, sets pragmas and runs `sets`
/// plus dn-store's own migrations.
pub fn open(path: &std::path::Path, sets: &[MigrationSet]) -> Result<Connection> {
    if let Some(dir) = path.parent() {
        create_private_dir(dir)?;
    }
    let mut conn = Connection::open(path)?;
    prepare(&mut conn, sets, false)?;
    Ok(conn)
}

/// Creates `dir` (and parents); on Unix the leaf is `0700` so other users cannot read
/// the history.
pub fn create_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// In-memory database with every migration applied (tests, dev mode).
pub fn open_in_memory(sets: &[MigrationSet]) -> Result<Connection> {
    let mut conn = Connection::open_in_memory()?;
    prepare(&mut conn, sets, false)?;
    Ok(conn)
}

/// Opens another connection to a database that [`open`] already created and migrated,
/// e.g. a dedicated connection for the dn-tools ledger. Same pragmas (WAL, foreign keys,
/// busy timeout); migrations are **not** run, so call [`open`] first. Fails if the file
/// does not exist rather than creating an empty database.
pub fn open_connection(path: &std::path::Path) -> Result<Connection> {
    use rusqlite::OpenFlags;
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    apply_pragmas(&mut conn, false)?;
    Ok(conn)
}

/// How long a connection waits for another connection's write lock before `SQLITE_BUSY`.
pub const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// `keyed`: the database is encrypted, so SQLite's temporary files (sorting, big queries)
/// are kept in memory instead of being written to the disk in plain text.
fn apply_pragmas(conn: &mut Connection, keyed: bool) -> Result<()> {
    // A transaction takes the write lock when it starts. A deferred one that read first and
    // wrote later fails at once with SQLITE_BUSY (no busy timeout applies) when another
    // connection to the file, such as the tool ledger's, committed in between; this way it
    // waits its turn instead.
    conn.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
    conn.pragma_update(None, "foreign_keys", true)?;
    // WAL lets readers and one writer on separate connections proceed together.
    // In-memory databases ignore it, which is fine.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    // Deleted content is overwritten with zeros instead of left in free pages
    // (T-STORE-11: a purged chat must not be recoverable from the file).
    conn.pragma_update(None, "secure_delete", true)?;
    if keyed {
        conn.pragma_update(None, "temp_store", "MEMORY")?;
    }
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(())
}

/// What [`savepoint`] began: a whole `BEGIN IMMEDIATE` transaction when the connection had
/// none open, otherwise a savepoint inside the caller's. Dropped without
/// [`release`](Self::release) or [`rollback`](Self::rollback) (an early return, a panic), it
/// rolls back, so the connection is never left holding the write lock.
#[must_use = "end it with release or rollback"]
pub struct Savepoint<'c> {
    conn: &'c Connection,
    name: &'static str,
    outer: bool,
    done: bool,
}

/// Starts a unit of work that nests. With no transaction open it is `BEGIN IMMEDIATE`, which
/// takes the write lock up front: a bare `SAVEPOINT` there is a deferred transaction, and one
/// that reads before it writes fails at once as busy (no timeout applies) when another
/// connection to the file, like the tool ledger's, committed in between. Inside a
/// caller's transaction it is a plain savepoint. End it with [`Savepoint::release`] or
/// [`Savepoint::rollback`], which commit or roll back the whole transaction when this
/// one began it.
pub fn savepoint<'c>(conn: &'c Connection, name: &'static str) -> rusqlite::Result<Savepoint<'c>> {
    let outer = conn.is_autocommit();
    if outer {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    } else {
        conn.execute_batch(&format!("SAVEPOINT {name}"))?;
    }
    Ok(Savepoint {
        conn,
        name,
        outer,
        done: false,
    })
}

impl Savepoint<'_> {
    /// Keeps the work: `COMMIT` when this began the transaction, else `RELEASE`. If that
    /// fails, the work is rolled back, so the connection is never left inside it.
    pub fn release(mut self) -> rusqlite::Result<()> {
        let sql = if self.outer {
            "COMMIT".to_string()
        } else {
            format!("RELEASE {}", self.name)
        };
        let r = self.conn.execute_batch(&sql);
        if r.is_ok() {
            self.done = true;
        }
        r
    }

    /// Drops the work: `ROLLBACK` when this began the transaction, else back to the savepoint.
    pub fn rollback(mut self) -> rusqlite::Result<()> {
        self.done = true;
        self.undo()
    }

    fn undo(&self) -> rusqlite::Result<()> {
        if self.outer {
            self.conn.execute_batch("ROLLBACK")
        } else {
            let n = self.name;
            self.conn
                .execute_batch(&format!("ROLLBACK TO {n}; RELEASE {n}"))
        }
    }
}

impl Drop for Savepoint<'_> {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.undo();
        }
    }
}

/// Copies the WAL into the main file and truncates it, so content deleted by the last
/// transactions doesn't linger in old WAL frames. Best effort: another connection reading
/// at the same time can keep frames; the next checkpoint gets them.
pub fn checkpoint(conn: &Connection) {
    if let Err(e) = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())) {
        eprintln!("database checkpoint failed: {e}");
    }
}

fn prepare(conn: &mut Connection, sets: &[MigrationSet], keyed: bool) -> Result<()> {
    apply_pragmas(conn, keyed)?;
    let mut all = vec![MigrationSet::new("store", migrations())];
    all.extend_from_slice(sets);
    run_migrations(conn, &all)
}

/// Milliseconds since the Unix epoch (what `created_at` / `updated_at` columns hold).
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp() -> TempDir {
        TempDir(std::env::temp_dir().join(format!("dn-store-conn-{}", dn_core::Id::new())))
    }

    #[test]
    fn extra_connection_shares_the_file_in_wal_mode() {
        const LEDGER: &[&str] = &["CREATE TABLE tool_ledger_entries (id TEXT PRIMARY KEY)"];
        let dir = temp();
        let path = dir.0.join("db.sqlite3");
        let main = open(&path, &[MigrationSet::new("tool_ledger", LEDGER)]).unwrap();
        let extra = open_connection(&path).unwrap();

        for c in [&main, &extra] {
            let mode: String = c
                .query_row("PRAGMA journal_mode", [], |r| r.get(0))
                .unwrap();
            assert_eq!(mode, "wal");
            let fk: i64 = c
                .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
                .unwrap();
            assert_eq!(fk, 1);
        }
        // Writes on one connection are visible on the other; migrations ran once.
        extra
            .execute("INSERT INTO tool_ledger_entries (id) VALUES ('a')", [])
            .unwrap();
        let n: i64 = main
            .query_row("SELECT COUNT(*) FROM tool_ledger_entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        let runs: i64 = main
            .query_row("SELECT COUNT(*) FROM store_migrations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(runs, crate::migrations().len() as i64 + 1);
        // A reader on one connection does not block a writer on the other.
        main.execute_batch("BEGIN DEFERRED").unwrap();
        let _: i64 = main
            .query_row("SELECT COUNT(*) FROM tool_ledger_entries", [], |r| r.get(0))
            .unwrap();
        extra
            .execute("INSERT INTO tool_ledger_entries (id) VALUES ('b')", [])
            .unwrap();
        main.execute_batch("COMMIT").unwrap();
    }

    fn probe() -> Connection {
        let c = open_in_memory(&[]).unwrap();
        c.execute_batch("CREATE TABLE probe (x INTEGER)").unwrap();
        c
    }

    fn rows(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM probe", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn a_savepoint_outside_a_transaction_is_a_whole_one_that_commits_on_release() {
        let c = probe();
        let sp = savepoint(&c, "unit").unwrap();
        assert!(!c.is_autocommit());
        c.execute("INSERT INTO probe VALUES (1)", []).unwrap();
        sp.release().unwrap();
        // The transaction ended: the row is kept and nothing is left open.
        assert!(c.is_autocommit());
        assert_eq!(rows(&c), 1);
    }

    #[test]
    fn a_savepoint_outside_a_transaction_rolls_all_back_and_ends_it() {
        let c = probe();
        let sp = savepoint(&c, "unit").unwrap();
        c.execute("INSERT INTO probe VALUES (1)", []).unwrap();
        sp.rollback().unwrap();
        assert!(c.is_autocommit());
        assert_eq!(rows(&c), 0);
    }

    #[test]
    fn a_savepoint_inside_a_transaction_leaves_the_callers_transaction_open() {
        let c = probe();
        c.execute_batch("BEGIN").unwrap();
        c.execute("INSERT INTO probe VALUES (1)", []).unwrap();
        let kept = savepoint(&c, "unit").unwrap();
        c.execute("INSERT INTO probe VALUES (2)", []).unwrap();
        kept.release().unwrap();
        assert!(!c.is_autocommit());
        let dropped = savepoint(&c, "unit").unwrap();
        c.execute("INSERT INTO probe VALUES (3)", []).unwrap();
        dropped.rollback().unwrap();
        // Only the dropped unit went; the caller's transaction is still its own to end.
        assert!(!c.is_autocommit());
        assert_eq!(rows(&c), 2);
        c.execute_batch("ROLLBACK").unwrap();
        assert_eq!(rows(&c), 0);
    }

    #[test]
    fn a_savepoint_dropped_unended_rolls_back_so_a_panic_leaves_nothing_open() {
        let c = probe();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _sp = savepoint(&c, "unit").unwrap();
            c.execute("INSERT INTO probe VALUES (1)", []).unwrap();
            panic!("a step failed");
        }));
        assert!(r.is_err());
        assert!(c.is_autocommit());
        assert_eq!(rows(&c), 0);
        // Inside a caller's transaction, only the unit goes.
        c.execute_batch("BEGIN").unwrap();
        c.execute("INSERT INTO probe VALUES (1)", []).unwrap();
        drop(savepoint(&c, "unit").unwrap());
        assert!(!c.is_autocommit());
        assert_eq!(rows(&c), 1);
        c.execute_batch("ROLLBACK").unwrap();
    }

    #[test]
    fn a_savepoint_outside_a_transaction_makes_another_connection_wait() {
        const LEDGER: &[&str] = &["CREATE TABLE tool_ledger_entries (id TEXT PRIMARY KEY)"];
        let dir = temp();
        let path = dir.0.join("db.sqlite3");
        let main = open(&path, &[MigrationSet::new("tool_ledger", LEDGER)]).unwrap();
        let extra = open_connection(&path).unwrap();
        extra.busy_timeout(std::time::Duration::ZERO).unwrap();
        let sp = savepoint(&main, "unit").unwrap();
        let err = extra
            .execute("INSERT INTO tool_ledger_entries VALUES ('a')", [])
            .unwrap_err();
        assert!(matches!(
            err,
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::DatabaseBusy
        ));
        sp.release().unwrap();
        extra
            .execute("INSERT INTO tool_ledger_entries VALUES ('a')", [])
            .unwrap();
    }

    #[test]
    fn a_transaction_that_reads_then_writes_waits_for_another_connections_writes() {
        const LEDGER: &[&str] = &["CREATE TABLE tool_ledger_entries (id TEXT PRIMARY KEY)"];
        let dir = temp();
        let path = dir.0.join("db.sqlite3");
        let mut main = open(&path, &[MigrationSet::new("tool_ledger", LEDGER)]).unwrap();
        let extra = open_connection(&path).unwrap();
        // No waiting: whether another write is let in is the whole question, and a hammer of
        // many writes from two threads races the busy timeout on a slow disk (#1451).
        extra.busy_timeout(std::time::Duration::ZERO).unwrap();
        let tx = main.transaction().unwrap();
        let _: i64 = tx
            .query_row("SELECT COUNT(*) FROM tool_ledger_entries", [], |r| r.get(0))
            .unwrap();
        // The transaction took the write lock when it began, before its first read. Were it
        // deferred, this write would get in between the read and the write below, and that
        // write would fail at once with SQLITE_BUSY_SNAPSHOT, which no timeout turns into a wait.
        let err = extra
            .execute("INSERT INTO tool_ledger_entries VALUES ('other')", [])
            .unwrap_err();
        assert!(matches!(
            err,
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::DatabaseBusy
        ));
        tx.execute("INSERT INTO tool_ledger_entries VALUES ('mine')", [])
            .unwrap();
        tx.commit().unwrap();
        extra
            .execute("INSERT INTO tool_ledger_entries VALUES ('other')", [])
            .unwrap();
        let n: i64 = main
            .query_row("SELECT COUNT(*) FROM tool_ledger_entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn extra_connection_does_not_create_a_database() {
        let dir = temp();
        assert!(open_connection(&dir.0.join("missing.sqlite3")).is_err());
        assert!(!dir.0.join("missing.sqlite3").exists());
    }
}
