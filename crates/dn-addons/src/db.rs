//! An add-on's own database (`Host::db`, ADR-0013 §5, #600): one SQLCipher file per add-on,
//! opened by the host for that add-on only.
//!
//! - **Encrypted at rest.** Each add-on has its own random 256-bit key, kept in the runtime's
//!   secret store under `device/addon-db.<id>` ([`key_id`]). That's this device's own kind of
//!   secret: an add-on's `Host::secrets()` can't name it, and it never syncs. A file whose key
//!   is missing is an error that says so; a new key is never made in its place
//!   ([`load_or_create_key`]).
//! - **Never synced.** The file isn't one of dn-sync's collections, and each runtime (this
//!   computer, a Node) has its own.
//! - **Only the add-on's own tables.** An authorizer refuses `ATTACH`, other schemas, temp
//!   tables, triggers, virtual tables, transactions the add-on opens itself, `PRAGMA` beyond
//!   a short read-only list, `load_extension`, and any use of the host's `host_*` tables.
//!   Every table must have an `INTEGER PRIMARY KEY`, which can't be changed, and no column
//!   may be named like the rowid (`rowid`, `oid`, `_rowid_`), so a row keeps its id (and its
//!   tag). `ANALYZE` and SQLite's statistics and page views are refused: they'd copy rows
//!   untagged.
//! - **Where content came from (ADR-0022).** The host keeps a tag per row in `host_row_origins`.
//!   A statement's writes take the run's taint; its reads report the origins tagged in every
//!   table it read ([`AddonDb::execute`], [`AddonDb::query`]). [`AddonDb::remove_by_origin`]
//!   and [`AddonDb::remove_origin`] delete tagged rows when the content must go.
//! - **Migrations** (`Plugin::migrations`) run once each, in order, recorded with their hash
//!   in `host_migrations`. An edited or missing migration is refused, never re-run. They're
//!   the only place the schema changes: elsewhere CREATE, ALTER and DROP are refused, since
//!   a name, a DEFAULT or a view could hold content no tag covers.
//! - **A failure says little:** a statement that fails while it runs reports only the kind of
//!   failure, never SQLite's text (which can quote data), and the origins of the tables it
//!   read are reported either way.
//! - **Limits** on a statement's length, a value's size (SQLite's own limit, so it isn't
//!   built), the file's size, SQLite's memory (process-wide, 512 MiB, for sorts), the rows a query returns, the bytes they hold (counted before
//!   they're copied) and the time a statement runs.

use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use dn_plugin_api::{Access, PluginError, PluginId, Row, SqlValue};
use dn_secrets::{Secret, SecretId, SecretStore};
use rusqlite::hooks::{Action, AuthAction, AuthContext, Authorization};
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OpenFlags, params};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The most characters in one statement.
pub const MAX_SQL_CHARS: usize = 100_000;
/// The most rows one query returns.
pub const MAX_ROWS: usize = 10_000;
/// The most bytes of text and blobs one query returns.
pub const MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
/// The largest text or blob value SQLite builds.
pub const MAX_VALUE_BYTES: usize = 2 * 1024 * 1024;
/// The most memory SQLite may use in this process, once an add-on database is open.
pub const SQLITE_HEAP_LIMIT: u64 = 512 * 1024 * 1024;
/// The most pages in one add-on's database (4 KiB each: 1 GiB).
const MAX_PAGES: u32 = 262_144;
/// The longest one statement may run.
pub const MAX_STATEMENT_TIME: Duration = Duration::from_secs(5);

/// Read-only pragmas an add-on may run (no value).
const PRAGMAS: &[&str] = &[
    "table_info",
    "table_xinfo",
    "index_list",
    "index_info",
    "index_xinfo",
    "foreign_key_list",
    "user_version",
];

const HOST_TABLES: &str = "
CREATE TABLE IF NOT EXISTS host_migrations (
    n      INTEGER PRIMARY KEY,
    sha256 TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS host_row_origins (
    tbl     TEXT    NOT NULL,
    rid     INTEGER NOT NULL,
    origins TEXT    NOT NULL,
    PRIMARY KEY (tbl, rid)
) WITHOUT ROWID;
";

/// The key of one add-on's database: 32 random bytes.
pub struct DbKey(Zeroizing<[u8; 32]>);

impl DbKey {
    fn hex(&self) -> Zeroizing<String> {
        let mut s = Zeroizing::new(String::with_capacity(64));
        for b in self.0.iter() {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    fn from_hex(s: &str) -> Option<DbKey> {
        if s.len() != 64 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let mut k = Zeroizing::new([0u8; 32]);
        for (i, b) in k.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(DbKey(k))
    }
}

/// Where `plugin`'s database key is kept: `device/addon-db.<id>`.
pub fn key_id(plugin: &PluginId) -> SecretId {
    SecretId::device(format!("addon-db.{}", plugin.as_str()))
}

/// The key for `plugin`'s database at `path`. A missing key is made only when there's no
/// file yet; a file without its key is an error, and the file is kept.
pub fn load_or_create_key(
    store: &dyn SecretStore,
    plugin: &PluginId,
    name: &str,
    path: &Path,
) -> Result<DbKey, PluginError> {
    let id = key_id(plugin);
    let store_err = |e: dn_secrets::SecretError| {
        PluginError::unavailable(format!("{name}'s database can't be opened: {e}"))
    };
    match store.get(&id).map_err(store_err)? {
        Some(s) => DbKey::from_hex(s.expose()).ok_or_else(|| {
            PluginError::unavailable(format!(
                "{name}'s database can't be opened: its key in the keychain isn't valid"
            ))
        }),
        None if path.exists() => Err(PluginError::unavailable(format!(
            "{name}'s database can't be opened: its key isn't in this computer's keychain"
        ))),
        None => {
            let mut k = Zeroizing::new([0u8; 32]);
            aws_lc_rs::rand::fill(&mut k[..]).map_err(|_| {
                PluginError::failed("couldn't make a key for the add-on's database")
            })?;
            let key = DbKey(k);
            store
                .set(&id, &Secret::new(key.hex().as_str()))
                .map_err(store_err)?;
            Ok(key)
        }
    }
}

/// The key of `plugin`'s existing database, for the host's own work on it. A missing key is
/// an error (the removal stays pending), never a new one.
pub fn existing_key(store: &dyn SecretStore, plugin: &PluginId) -> Result<DbKey, String> {
    match store.get(&key_id(plugin)).map_err(|e| e.to_string())? {
        Some(s) => {
            DbKey::from_hex(s.expose()).ok_or_else(|| "its key in the keychain isn't valid".into())
        }
        None => Err("its key isn't in this computer's keychain".into()),
    }
}

/// Deletes `plugin`'s database key. Call after [`delete_files`]: a key with no file is
/// reused, a file with no key can't be read.
pub fn delete_key(
    store: &dyn SecretStore,
    plugin: &PluginId,
) -> Result<(), dn_secrets::SecretError> {
    store.delete(&key_id(plugin)).map(drop)
}

/// The database file and the files SQLite keeps next to it.
pub fn files(path: &Path) -> [PathBuf; 4] {
    let with = |s: &str| {
        let mut p = path.as_os_str().to_owned();
        p.push(s);
        PathBuf::from(p)
    };
    [
        path.to_owned(),
        with("-journal"),
        with("-wal"),
        with("-shm"),
    ]
}

/// Deletes the database and its side files. A file that isn't there is fine.
pub fn delete_files(path: &Path) -> std::io::Result<()> {
    for f in files(path) {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Who a statement runs for, as the authorizer sees it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The host's own statements: everything is allowed, nothing is watched.
    Host,
    /// One of the add-on's migrations: the only place its schema changes.
    Migrate,
    /// `db_execute` with write access: rows only, no schema.
    Write,
    /// `db_execute` during `Plugin::delete_all`: delete only.
    DeleteOnly,
    /// `db_query`: read only.
    Read,
}

/// What the authorizer and the update hook saw of one call.
struct Watch {
    mode: Mode,
    /// Tables read.
    read: BTreeSet<String>,
    /// Tables dropped.
    dropped: BTreeSet<String>,
    /// Rows changed: (action, table, rowid).
    changed: Vec<(Action, String, i64)>,
    /// Why the authorizer refused, for the message.
    refused: Option<String>,
    /// The statement changes the schema, so the tables are checked after it.
    ddl: bool,
    deadline: Option<Instant>,
    /// Each add-on table's INTEGER PRIMARY KEY column, lowercase: it can't be changed, so a
    /// row keeps its tag.
    keys: BTreeMap<String, String>,
}

impl Watch {
    fn start(&mut self, mode: Mode) {
        self.mode = mode;
        self.read.clear();
        self.dropped.clear();
        self.changed.clear();
        self.refused = None;
        self.ddl = false;
        self.deadline = (mode != Mode::Host).then(|| Instant::now() + MAX_STATEMENT_TIME);
    }
}

fn lock(w: &Mutex<Watch>) -> std::sync::MutexGuard<'_, Watch> {
    w.lock().unwrap_or_else(|p| p.into_inner())
}

fn is_host(table: &str) -> bool {
    table.len() >= 5 && table[..5].eq_ignore_ascii_case("host_")
}

/// The names SQLite gives a table's rowid.
fn is_rowid_name(c: &str) -> bool {
    ["rowid", "oid", "_rowid_"]
        .iter()
        .any(|r| c.eq_ignore_ascii_case(r))
}

/// SQLite's statistics, page views and AUTOINCREMENT counters, which can keep something of
/// a row after it's gone, untagged.
fn is_stats(t: &str) -> bool {
    let l = t.to_ascii_lowercase();
    l.starts_with("sqlite_stat") || l == "dbstat" || l == "sqlite_dbpage" || l == "sqlite_sequence"
}

/// The authorizer's decision for an add-on's statement.
fn decide(w: &mut Watch, ctx: &AuthContext<'_>) -> Result<(), String> {
    use AuthAction as A;
    let mode = w.mode;
    // SQLite changes its schema tables itself for a CREATE, DROP or ALTER (in `main` and in
    // `temp`), and refuses any direct write to them (`writable_schema` is a pragma the
    // add-on can't run).
    if let A::Insert { table_name } | A::Update { table_name, .. } | A::Delete { table_name } =
        ctx.action
        && mode != Mode::Read
        && matches!(
            table_name.to_ascii_lowercase().as_str(),
            "sqlite_master" | "sqlite_schema" | "sqlite_temp_master" | "sqlite_temp_schema"
        )
    {
        return Ok(());
    }
    if let Some(db) = ctx.database_name
        && db != "main"
        && !matches!(ctx.action, A::Read { .. } | A::Function { .. } | A::Select)
    {
        return Err(format!(
            "only the add-on's own database can be used, not `{db}`"
        ));
    }
    // SQLite's own tables are left to SQLite: it writes the schema table for a CREATE and
    // refuses any direct write to it (`writable_schema` is a pragma the add-on can't run).
    let own = |t: &str| -> Result<(), String> {
        if is_host(t) {
            Err(format!("the table `{t}` belongs to the host"))
        } else {
            Ok(())
        }
    };
    let write = matches!(mode, Mode::Write | Mode::Migrate);
    let migrate = mode == Mode::Migrate;
    if let A::Read { table_name, .. }
    | A::Insert { table_name }
    | A::Update { table_name, .. }
    | A::Delete { table_name } = ctx.action
        && is_stats(table_name)
    {
        return Err(format!("`{table_name}` isn't available to add-ons"));
    }
    if let A::Update {
        table_name,
        column_name,
    } = ctx.action
        && (is_rowid_name(column_name)
            || w.keys.get(&table_name.to_ascii_lowercase())
                == Some(&column_name.to_ascii_lowercase()))
    {
        return Err(format!(
            "a row's INTEGER PRIMARY KEY can't be changed (`{table_name}.{column_name}`); insert a new row instead"
        ));
    }
    match ctx.action {
        A::Select | A::Recursive => Ok(()),
        A::Read { table_name, .. } => {
            if is_host(table_name) {
                return Err(format!("the table `{table_name}` belongs to the host"));
            }
            w.read.insert(table_name.to_owned());
            Ok(())
        }
        A::Function { function_name } => {
            let f = function_name.to_ascii_lowercase();
            if f == "load_extension" || f.starts_with("sqlcipher") {
                Err(format!("`{function_name}` isn't allowed"))
            } else {
                Ok(())
            }
        }
        // The info pragmas take a table or index name; `user_version` only reads.
        A::Pragma {
            pragma_name,
            pragma_value,
        } if PRAGMAS.contains(&pragma_name.to_ascii_lowercase().as_str())
            && (pragma_value.is_none() || !pragma_name.eq_ignore_ascii_case("user_version")) =>
        {
            Ok(())
        }
        A::Pragma { pragma_name, .. } => Err(format!("`PRAGMA {pragma_name}` isn't allowed")),
        A::Delete { table_name } if mode != Mode::Read => own(table_name),
        A::Insert { table_name } | A::Update { table_name, .. } if write => own(table_name),
        // The schema changes only in migrations: they run before any run, and hold the
        // add-on's own words. Anywhere else a name, a DEFAULT, a CHECK or a view's body
        // could carry content no tag covers.
        A::DropTable { table_name } if migrate => {
            own(table_name)?;
            w.ddl = true;
            w.dropped.insert(table_name.to_owned());
            Ok(())
        }
        A::DropIndex { table_name, .. } if migrate => own(table_name),
        A::CreateTable { table_name } | A::AlterTable { table_name, .. } if migrate => {
            w.ddl = true;
            own(table_name)
        }
        A::CreateIndex { table_name, .. } if migrate => own(table_name),
        A::Analyze { .. } => {
            Err("`ANALYZE` isn't allowed: its statistics would copy rows untagged".into())
        }
        A::CreateView { view_name } | A::DropView { view_name } if migrate => own(view_name),
        A::Reindex { .. } if write => Ok(()),
        A::CreateTable { .. }
        | A::AlterTable { .. }
        | A::DropTable { .. }
        | A::CreateIndex { .. }
        | A::DropIndex { .. }
        | A::CreateView { .. }
        | A::DropView { .. } => {
            Err("the schema changes only in the add-on's migrations (`Plugin::migrations`)".into())
        }
        A::CreateTrigger { .. } | A::CreateTempTrigger { .. } => {
            Err("triggers aren't allowed in an add-on's database".into())
        }
        A::CreateTempTable { .. } | A::CreateTempIndex { .. } | A::CreateTempView { .. } => {
            Err("temporary tables aren't allowed in an add-on's database".into())
        }
        A::CreateVtable { .. } | A::DropVtable { .. } => {
            Err("virtual tables aren't allowed in an add-on's database".into())
        }
        A::Attach { .. } | A::Detach { .. } => Err("`ATTACH` isn't allowed".into()),
        A::Transaction { .. } | A::Savepoint { .. } => {
            Err("the host runs each statement in its own transaction".into())
        }
        _ => Err(match mode {
            Mode::Read => "a query can only read".into(),
            Mode::DeleteOnly => "while its data is deleted, an add-on can only delete".into(),
            _ => "this statement isn't allowed in an add-on's database".into(),
        }),
    }
}

/// One add-on's open database.
pub struct AddonDb {
    conn: Connection,
    watch: Arc<Mutex<Watch>>,
}

/// A statement that didn't compile: SQLite's message names only what the add-on wrote.
fn sql_err(e: rusqlite::Error) -> PluginError {
    PluginError::invalid(format!("the database refused the statement: {e}"))
}

/// A statement that failed while it ran: only the kind of failure, never SQLite's text,
/// which can quote the data (a JSON path, a value in a cast).
fn run_err(e: rusqlite::Error) -> PluginError {
    match e {
        rusqlite::Error::SqliteFailure(f, _) => PluginError::invalid(format!(
            "the database refused the statement while it ran ({:?}, code {})",
            f.code, f.extended_code
        )),
        _ => PluginError::invalid("the database refused the statement while it ran"),
    }
}

fn host_err(e: rusqlite::Error) -> PluginError {
    PluginError::failed(format!("the add-on's database failed: {e}"))
}

impl AddonDb {
    /// Opens (or creates) the database at `path` with `key` and runs the add-on's
    /// `migrations` that haven't run yet.
    pub fn open(path: &Path, key: &DbKey, migrations: &[&str]) -> Result<AddonDb, PluginError> {
        let mut db = Self::open_inner(path, key)?;
        db.migrate(migrations)?;
        Ok(db)
    }

    /// Opens an existing database for the host's own work (removing content, listing its
    /// origins) without the add-on's migrations: the add-on may not be in this build any
    /// more. A file that isn't there is an error.
    pub fn open_for_host(path: &Path, key: &DbKey) -> Result<AddonDb, PluginError> {
        if !path.exists() {
            return Err(PluginError::unavailable(
                "the add-on's database isn't there",
            ));
        }
        Self::open_inner(path, key)
    }

    fn open_inner(path: &Path, key: &DbKey) -> Result<AddonDb, PluginError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .map_err(host_err)?;
        // The key is hex digits only, so it can't break out of the literal.
        let mut pragma = Zeroizing::new(String::with_capacity(80));
        pragma.push_str("PRAGMA key = \"x'");
        pragma.push_str(key.hex().as_str());
        pragma.push_str("'\";");
        conn.execute_batch(pragma.as_str()).map_err(host_err)?;
        drop(pragma);
        let cipher: String = conn
            .query_row("PRAGMA cipher_version", [], |r| r.get(0))
            .map_err(|_| PluginError::failed("this build can't encrypt add-on databases"))?;
        if cipher.is_empty() {
            return Err(PluginError::failed(
                "this build can't encrypt add-on databases",
            ));
        }
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|_| {
            PluginError::unavailable(
                "the add-on's database can't be opened with its key: it may be damaged",
            )
        })?;
        conn.execute_batch(HOST_TABLES).map_err(host_err)?;
        // Bounds SQLite keeps itself, so a statement can't build a huge value or file.
        use rusqlite::limits::Limit;
        for (limit, value) in [
            (Limit::SQLITE_LIMIT_LENGTH, MAX_VALUE_BYTES as i32),
            (Limit::SQLITE_LIMIT_SQL_LENGTH, (4 * MAX_SQL_CHARS) as i32),
            (Limit::SQLITE_LIMIT_COLUMN, 500),
            (Limit::SQLITE_LIMIT_VARIABLE_NUMBER, 999),
        ] {
            conn.set_limit(limit, value).map_err(host_err)?;
        }
        conn.query_row(&format!("PRAGMA max_page_count = {MAX_PAGES}"), [], |_| {
            Ok(())
        })
        .map_err(host_err)?;
        // A sort, GROUP BY or DISTINCT is built in memory (SQLCipher keeps temporary data in
        // memory: SQLite's temporary files aren't encrypted), so memory is bounded by SQLite's
        // heap limit. It's process-wide; this only ever lowers it.
        conn.query_row(
            &format!("PRAGMA hard_heap_limit = {SQLITE_HEAP_LIMIT}"),
            [],
            |_| Ok(()),
        )
        .map_err(host_err)?;
        let mut db = AddonDb {
            conn,
            watch: Arc::new(Mutex::new(Watch {
                mode: Mode::Host,
                read: BTreeSet::new(),
                dropped: BTreeSet::new(),
                changed: Vec::new(),
                refused: None,
                ddl: false,
                deadline: None,
                keys: BTreeMap::new(),
            })),
        };
        db.install_hooks()?;
        db.load_keys()?;
        Ok(db)
    }

    fn install_hooks(&mut self) -> Result<(), PluginError> {
        let w = self.watch.clone();
        self.conn
            .authorizer(Some(move |ctx: AuthContext<'_>| {
                let mut w = lock(&w);
                if w.mode == Mode::Host {
                    return Authorization::Allow;
                }
                match decide(&mut w, &ctx) {
                    Ok(()) => Authorization::Allow,
                    Err(why) => {
                        w.refused.get_or_insert(why);
                        Authorization::Deny
                    }
                }
            }))
            .map_err(host_err)?;
        let w = self.watch.clone();
        self.conn
            .update_hook(Some(
                move |action: Action, db: &str, table: &str, rowid: i64| {
                    let mut w = lock(&w);
                    if w.mode != Mode::Host && db == "main" {
                        w.changed.push((action, table.to_owned(), rowid));
                    }
                },
            ))
            .map_err(host_err)?;
        let w = self.watch.clone();
        self.conn
            .progress_handler(
                10_000,
                Some(move || lock(&w).deadline.is_some_and(|d| Instant::now() > d)),
            )
            .map_err(host_err)?;
        Ok(())
    }

    fn migrate(&mut self, migrations: &[&str]) -> Result<(), PluginError> {
        let done: BTreeMap<i64, String> = {
            let mut st = self
                .conn
                .prepare("SELECT n, sha256 FROM host_migrations ORDER BY n")
                .map_err(host_err)?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(host_err)?
                .collect::<rusqlite::Result<_>>()
                .map_err(host_err)?
        };
        if done.len() > migrations.len() {
            return Err(PluginError::failed(format!(
                "the add-on's database is from a newer version: it has {} migrations, this \
                 version {}",
                done.len(),
                migrations.len()
            )));
        }
        for (i, sql) in migrations.iter().enumerate() {
            let n = i as i64;
            let sha: String = Sha256::digest(sql.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            match done.get(&n) {
                Some(s) if *s == sha => continue,
                Some(_) => {
                    return Err(PluginError::failed(format!(
                        "the add-on's migration {} changed after it ran; migrations are only \
                         ever appended",
                        i + 1
                    )));
                }
                None => {}
            }
            let (done, _) = self.in_call(
                Mode::Migrate,
                &Origins::new(),
                // One statement at a time: a statement that doesn't compile gets SQLite's
                // message (it quotes only the add-on's own SQL), one that fails while it
                // runs only the kind of failure, which never quotes data.
                |c| {
                    use rusqlite::fallible_iterator::FallibleIterator as _;
                    let mut batch = rusqlite::Batch::new(c, sql);
                    while let Some(mut st) = batch.next().map_err(sql_err)? {
                        st.execute([]).map_err(run_err)?;
                    }
                    Ok(())
                },
                // Recorded in the same savepoint, so a migration never runs twice.
                |c| {
                    c.execute(
                        "INSERT INTO host_migrations (n, sha256) VALUES (?1, ?2)",
                        params![n, sha],
                    )
                    .map(drop)
                },
            );
            done.map_err(|e| {
                PluginError::new(e.kind, format!("migration {} failed: {}", i + 1, e.message))
            })?;
        }
        Ok(())
    }

    /// Runs `f` as the host: nothing refused, nothing watched.
    fn host<T>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, PluginError> {
        lock(&self.watch).start(Mode::Host);
        f(&self.conn).map_err(host_err)
    }

    /// Runs one add-on call in a savepoint: `f` runs as the add-on in `mode`, then the host
    /// writes the tags, checks the tables and runs `finish`, and commits all of it together
    /// or none of it. The origins tagged in the tables the statement read are returned
    /// whether it worked or not: a failure can still tell the add-on something about them.
    fn in_call<T>(
        &mut self,
        mode: Mode,
        taint: &Origins,
        f: impl FnOnce(&Connection) -> Result<T, PluginError>,
        finish: impl FnOnce(&Connection) -> rusqlite::Result<()>,
    ) -> (Result<T, PluginError>, Origins) {
        if let Err(e) = self.host(|c| c.execute_batch("SAVEPOINT host_call")) {
            return (Err(e), Origins::new());
        }
        lock(&self.watch).start(mode);
        let ran = f(&self.conn).map_err(|e| self.refusal(e));
        let (read, dropped, changed, ddl) = {
            let mut w = lock(&self.watch);
            w.mode = Mode::Host;
            w.deadline = None;
            (
                std::mem::take(&mut w.read),
                std::mem::take(&mut w.dropped),
                std::mem::take(&mut w.changed),
                w.ddl,
            )
        };
        let read_origins = self.tagged_in(&read);
        let out = (|| {
            let value = ran?;
            let read_origins = read_origins.clone()?;
            if ddl {
                self.check_tables(&dropped)?;
            }
            // What the statement read counts for what it wrote: `INSERT … SELECT` from a
            // tagged table tags the new rows, tainted run or not.
            self.write_tags(&taint.union(&read_origins), &dropped, &changed)?;
            finish(&self.conn).map_err(host_err)?;
            if ddl {
                self.load_keys()?;
            }
            Ok(value)
        })();
        lock(&self.watch).start(Mode::Host);
        let out = match out {
            Ok(v) => self
                .host(|c| c.execute_batch("RELEASE host_call"))
                .map(|()| v),
            Err(e) => {
                let _ = self
                    .conn
                    .execute_batch("ROLLBACK TO host_call; RELEASE host_call");
                if ddl {
                    let _ = self.load_keys();
                }
                Err(e)
            }
        };
        (out, read_origins.unwrap_or_default())
    }

    /// Reads each add-on table's INTEGER PRIMARY KEY column for the authorizer.
    fn load_keys(&self) -> Result<(), PluginError> {
        let keys = self.host(|c| {
            let mut st = c.prepare(
                "SELECT t.name, p.name FROM pragma_table_list t, pragma_table_info(t.name) p
                 WHERE t.schema = 'main' AND t.type = 'table' AND p.pk > 0",
            )?;
            st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?.to_ascii_lowercase(),
                    r.get::<_, String>(1)?.to_ascii_lowercase(),
                ))
            })?
            .collect::<rusqlite::Result<BTreeMap<_, _>>>()
        })?;
        lock(&self.watch).keys = keys;
        Ok(())
    }

    /// The authorizer's reason, when it refused, in place of SQLite's "not authorized".
    fn refusal(&self, e: PluginError) -> PluginError {
        let w = lock(&self.watch);
        if let Some(why) = &w.refused {
            return PluginError::not_allowed(format!("the add-on's database refused it: {why}"));
        }
        if w.deadline.is_some_and(|d| Instant::now() > d) {
            return PluginError::cancelled(format!(
                "the statement ran longer than {} seconds",
                MAX_STATEMENT_TIME.as_secs()
            ));
        }
        e
    }

    /// The origins tagged in `tables`.
    fn tagged_in(&self, tables: &BTreeSet<String>) -> Result<Origins, PluginError> {
        let mut all = Origins::new();
        for t in tables {
            let mut st = self
                .conn
                .prepare_cached("SELECT origins FROM host_row_origins WHERE tbl = ?1")
                .map_err(host_err)?;
            for o in st
                .query_map([t], |r| r.get::<_, String>(0))
                .map_err(host_err)?
            {
                let o = o.map_err(host_err)?;
                all = all.union(
                    &Origins::from_json(Some(&o))
                        .map_err(|e| PluginError::failed(e.to_string()))?,
                );
            }
        }
        Ok(all)
    }

    fn write_tags(
        &self,
        taint: &Origins,
        dropped: &BTreeSet<String>,
        changed: &[(Action, String, i64)],
    ) -> Result<(), PluginError> {
        let c = &self.conn;
        let taint_json = taint.to_json();
        let mut touched = BTreeSet::new();
        for (action, table, rid) in changed {
            touched.insert(table.clone());
            match (action, &taint_json) {
                // New content: the tag is the run's taint, or none.
                (Action::SQLITE_INSERT, Some(t)) => {
                    c.execute(
                        "INSERT INTO host_row_origins (tbl, rid, origins) VALUES (?1, ?2, ?3)
                         ON CONFLICT (tbl, rid) DO UPDATE SET origins = excluded.origins",
                        params![table, rid, t],
                    )
                    .map_err(host_err)?;
                }
                (Action::SQLITE_INSERT, None) | (Action::SQLITE_DELETE, _) => {
                    c.execute(
                        "DELETE FROM host_row_origins WHERE tbl = ?1 AND rid = ?2",
                        params![table, rid],
                    )
                    .map_err(host_err)?;
                }
                // Changed content keeps what it had and gains the taint.
                (Action::SQLITE_UPDATE, Some(_)) => {
                    let old: Option<String> = c
                        .query_row(
                            "SELECT origins FROM host_row_origins WHERE tbl = ?1 AND rid = ?2",
                            params![table, rid],
                            |r| r.get(0),
                        )
                        .ok();
                    let merged = Origins::from_json(old.as_deref())
                        .map_err(|e| PluginError::failed(e.to_string()))?
                        .union(taint);
                    c.execute(
                        "INSERT INTO host_row_origins (tbl, rid, origins) VALUES (?1, ?2, ?3)
                         ON CONFLICT (tbl, rid) DO UPDATE SET origins = excluded.origins",
                        params![table, rid, merged.to_json()],
                    )
                    .map_err(host_err)?;
                }
                _ => {}
            }
        }
        for t in dropped {
            c.execute("DELETE FROM host_row_origins WHERE tbl = ?1", [t])
                .map_err(host_err)?;
        }
        // Rows SQLite removed without telling the hook (a DELETE with no WHERE, REPLACE)
        // lose their tags here, so a rowid used again doesn't inherit one.
        for t in touched.difference(dropped) {
            if self.table_exists(t)? {
                c.execute(
                    &format!(
                        "DELETE FROM host_row_origins WHERE tbl = ?1 AND rid NOT IN (SELECT rowid FROM {})",
                        quote(t)
                    ),
                    [t],
                )
                .map_err(host_err)?;
            }
        }
        Ok(())
    }

    fn table_exists(&self, t: &str) -> Result<bool, PluginError> {
        self.conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                [t],
                |r| r.get(0),
            )
            .map_err(host_err)
    }

    /// Every add-on table keeps a stable rowid, and no table holding tagged rows vanished
    /// without being dropped (a rename would orphan its tags).
    fn check_tables(&self, dropped: &BTreeSet<String>) -> Result<(), PluginError> {
        let c = &self.conn;
        let mut st = c
            .prepare(
                "SELECT name, wr FROM pragma_table_list WHERE schema = 'main' AND type = 'table'",
            )
            .map_err(host_err)?;
        let tables: Vec<(String, bool)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(host_err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(host_err)?;
        // SQLite makes `sqlite_sequence` for the first AUTOINCREMENT table. Its counters
        // outlive the rows they counted, and their writes skip the update hook.
        if tables
            .iter()
            .any(|(t, _)| t.eq_ignore_ascii_case("sqlite_sequence"))
        {
            return Err(PluginError::not_allowed(
                "AUTOINCREMENT isn't allowed in an add-on's tables; an INTEGER PRIMARY KEY \
                 already gives each new row an id",
            ));
        }
        for (t, without_rowid) in &tables {
            if is_host(t) || t.starts_with("sqlite_") {
                continue;
            }
            if *without_rowid {
                return Err(PluginError::not_allowed(format!(
                    "the table `{t}` is WITHOUT ROWID; an add-on's tables need an INTEGER PRIMARY KEY"
                )));
            }
            let mut pk = c
                .prepare(&format!(
                    "SELECT name, type, pk FROM pragma_table_info({})",
                    lit(t)
                ))
                .map_err(host_err)?;
            let cols: Vec<(String, String, i64)> = pk
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(host_err)?
                .collect::<rusqlite::Result<_>>()
                .map_err(host_err)?;
            if let Some((name, _, _)) = cols.iter().find(|(n, _, _)| is_rowid_name(n)) {
                return Err(PluginError::not_allowed(format!(
                    "the table `{t}` has a column named `{name}`, which is SQLite's name for a row's id"
                )));
            }
            let pks: Vec<&(String, String, i64)> = cols.iter().filter(|(_, _, p)| *p > 0).collect();
            if pks.len() != 1 || !pks[0].1.eq_ignore_ascii_case("INTEGER") {
                return Err(PluginError::not_allowed(format!(
                    "the table `{t}` needs an INTEGER PRIMARY KEY, so its rows keep their ids"
                )));
            }
        }
        let names: BTreeSet<&str> = tables.iter().map(|(t, _)| t.as_str()).collect();
        let mut st = c
            .prepare("SELECT DISTINCT tbl FROM host_row_origins")
            .map_err(host_err)?;
        for t in st
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(host_err)?
        {
            let t = t.map_err(host_err)?;
            if !names.contains(t.as_str()) && !dropped.contains(&t) {
                return Err(PluginError::not_allowed(format!(
                    "the table `{t}` holds content the host tracks and can't be renamed"
                )));
            }
        }
        Ok(())
    }

    /// Runs one statement for the add-on, with `access` from its `Caller`, in a run tainted
    /// with `taint`. Returns the rows changed and the origins tagged in the tables it read.
    pub fn execute(
        &mut self,
        sql: &str,
        params: &[SqlValue],
        access: Access,
        taint: &Origins,
    ) -> (Result<u64, PluginError>, Origins) {
        if let Err(e) = check_sql(sql) {
            return (Err(e), Origins::new());
        }
        let mode = match access {
            Access::DeleteOnly => Mode::DeleteOnly,
            Access::ReadOnly => {
                return (
                    Err(PluginError::not_allowed(
                        "a read-only handler can't change the add-on's database",
                    )),
                    Origins::new(),
                );
            }
            _ => Mode::Write,
        };
        self.in_call(
            mode,
            taint,
            |c| {
                let mut st = c.prepare(sql).map_err(sql_err)?;
                let n = st
                    .execute(rusqlite::params_from_iter(to_sql(params)?))
                    .map_err(run_err)?;
                Ok(n as u64)
            },
            |_| Ok(()),
        )
    }

    /// Runs one read-only query for the add-on. Returns its rows, and the origins tagged in
    /// the tables it read, which the caller adds to the run's taint even when it failed.
    pub fn query(
        &mut self,
        sql: &str,
        params: &[SqlValue],
    ) -> (Result<Vec<Row>, PluginError>, Origins) {
        if let Err(e) = check_sql(sql) {
            return (Err(e), Origins::new());
        }
        self.in_call(Mode::Read, &Origins::new(), |c| {
            let mut st = c.prepare(sql).map_err(sql_err)?;
            if !st.readonly() {
                return Err(PluginError::not_allowed("a query can only read"));
            }
            let cols = st.column_count();
            let mut rows = st
                .query(rusqlite::params_from_iter(to_sql(params)?))
                .map_err(run_err)?;
            let (mut out, mut bytes) = (Vec::new(), 0usize);
            while let Some(r) = rows.next().map_err(run_err)? {
                if out.len() == MAX_ROWS {
                    return Err(PluginError::invalid(format!(
                        "the query returns more than {MAX_ROWS} rows; ask for fewer"
                    )));
                }
                let mut row = Vec::with_capacity(cols);
                for i in 0..cols {
                    let v = r.get_ref(i).map_err(run_err)?;
                    // Counted before it's copied.
                    bytes += match v {
                        ValueRef::Text(t) | ValueRef::Blob(t) => t.len(),
                        _ => 8,
                    };
                    if bytes > MAX_RESULT_BYTES {
                        return Err(PluginError::invalid(format!(
                            "the query returns more than {MAX_RESULT_BYTES} bytes; ask for fewer"
                        )));
                    }
                    row.push(from_sql(v));
                }
                out.push(row);
            }
            Ok(out)
        }, |_| Ok(()))
    }

    /// Deletes the rows whose content `removal` covers, and their tags (ADR-0022).
    pub fn remove_by_origin(&mut self, removal: &Removal) -> Result<usize, PluginError> {
        self.remove_where(|o| o.matches(removal))
    }

    /// Deletes every row with content from `origin`, of any generation: the add-on's grant
    /// for it was taken away.
    pub fn remove_origin(&mut self, origin: &OriginId) -> Result<usize, PluginError> {
        self.remove_where(|o| o.get(origin).is_some())
    }

    fn remove_where(&mut self, hit: impl Fn(&Origins) -> bool) -> Result<usize, PluginError> {
        // A row elsewhere that references a tagged row must not stop its removal: foreign
        // keys are off while the host removes (a pragma that has no effect inside a
        // transaction, so it's set before), and back on after.
        self.host(|c| c.execute_batch("PRAGMA foreign_keys = OFF"))?;
        let out = self.host(|c| {
            let tx = c.unchecked_transaction()?;
            let rows: Vec<(String, i64, String)> = {
                let mut st = tx.prepare("SELECT tbl, rid, origins FROM host_row_origins")?;
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let mut n = 0;
            for (t, rid, o) in rows {
                let o = Origins::from_json(Some(&o))
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
                if !hit(&o) {
                    continue;
                }
                n += tx.execute(
                    &format!("DELETE FROM {} WHERE rowid = ?1", quote(&t)),
                    [rid],
                )?;
                tx.execute(
                    "DELETE FROM host_row_origins WHERE tbl = ?1 AND rid = ?2",
                    params![t, rid],
                )?;
            }
            tx.commit()?;
            Ok(n)
        });
        self.host(|c| c.execute_batch("PRAGMA foreign_keys = ON"))?;
        out
    }

    /// The origins in the database, each with its lowest generation and oldest content.
    pub fn origins_present(&self) -> Result<Vec<(OriginId, Stamp)>, PluginError> {
        let all = self.tagged_in(&self.host(|c| {
            let mut st = c.prepare("SELECT DISTINCT tbl FROM host_row_origins")?;
            st.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<_>>()
        })?)?;
        Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
    }
}

fn check_sql(sql: &str) -> Result<(), PluginError> {
    if sql.chars().count() > MAX_SQL_CHARS {
        return Err(PluginError::invalid(format!(
            "the statement is longer than {MAX_SQL_CHARS} characters"
        )));
    }
    Ok(())
}

/// A table name as an SQL identifier.
fn quote(t: &str) -> String {
    format!("\"{}\"", t.replace('"', "\"\""))
}

/// A table name as an SQL string literal.
fn lit(t: &str) -> String {
    format!("'{}'", t.replace('\'', "''"))
}

/// The add-on's parameters as SQLite values. A kind this host doesn't know is refused.
fn to_sql(params: &[SqlValue]) -> Result<Vec<Value>, PluginError> {
    params
        .iter()
        .map(|v| match v {
            SqlValue::Null => Ok(Value::Null),
            SqlValue::Integer(i) => Ok(Value::Integer(*i)),
            SqlValue::Real(f) => Ok(Value::Real(*f)),
            SqlValue::Text(s) => Ok(Value::Text(s.clone())),
            SqlValue::Blob(b) => Ok(Value::Blob(b.clone())),
            _ => Err(PluginError::invalid(
                "a parameter's kind isn't one this host knows",
            )),
        })
        .collect()
}

fn from_sql(v: ValueRef<'_>) -> SqlValue {
    match v {
        ValueRef::Null => SqlValue::Null,
        ValueRef::Integer(i) => SqlValue::Integer(i),
        ValueRef::Real(f) => SqlValue::Real(f),
        ValueRef::Text(t) => SqlValue::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => SqlValue::Blob(b.to_vec()),
    }
}

#[cfg(test)]
mod tests;
