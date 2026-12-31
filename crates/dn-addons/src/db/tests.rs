use super::*;
use dn_core::origin::{OriginId, Stamp};
use dn_secrets::MemoryStore;

const MIGRATIONS: &[&str] = &[
    "CREATE TABLE items (id INTEGER PRIMARY KEY, text TEXT NOT NULL);",
    "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);
     CREATE INDEX notes_body ON notes (body);",
];

fn plugin() -> PluginId {
    PluginId::new("diary").unwrap()
}

fn gmail(generation: u32, at: i64) -> Origins {
    Origins::one(
        OriginId::mcp("google-gmail").unwrap(),
        Stamp {
            generation,
            first_at_ms: at,
        },
    )
}

struct Fixture {
    _dir: tempdir::Dir,
    path: PathBuf,
    store: MemoryStore,
}

mod tempdir {
    /// A folder under the system's temp dir, removed on drop.
    pub struct Dir(pub std::path::PathBuf);
    impl Dir {
        pub fn new() -> Dir {
            let mut b = [0u8; 8];
            aws_lc_rs::rand::fill(&mut b).unwrap();
            let name: String = b.iter().map(|x| format!("{x:02x}")).collect();
            let p = std::env::temp_dir().join(format!("dn-addons-db-{name}"));
            std::fs::create_dir_all(&p).unwrap();
            Dir(p)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempdir::Dir::new();
        let path = dir.0.join("db.sqlite");
        Fixture {
            _dir: dir,
            path,
            store: MemoryStore::default(),
        }
    }

    fn open(&self) -> AddonDb {
        self.open_with(MIGRATIONS).unwrap()
    }

    fn open_with(&self, migrations: &[&str]) -> Result<AddonDb, PluginError> {
        let key = load_or_create_key(&self.store, &plugin(), "Diary", &self.path)?;
        AddonDb::open(&self.path, &key, migrations)
    }
}

fn text(s: &str) -> SqlValue {
    SqlValue::Text(s.into())
}

/// `query`, with the read origins inside the result.
fn q(db: &mut AddonDb, sql: &str, p: &[SqlValue]) -> Result<(Vec<Row>, Origins), PluginError> {
    let (r, read) = db.query(sql, p);
    r.map(|rows| (rows, read))
}

/// `execute`, with the read origins inside the result.
fn x(
    db: &mut AddonDb,
    sql: &str,
    p: &[SqlValue],
    access: Access,
    taint: &Origins,
) -> Result<(u64, Origins), PluginError> {
    let (r, read) = db.execute(sql, p, access, taint);
    r.map(|n| (n, read))
}

fn write(db: &mut AddonDb, sql: &str, p: &[SqlValue], taint: &Origins) -> Result<u64, PluginError> {
    x(db, sql, p, Access::LowWrite, taint).map(|(n, _)| n)
}

#[test]
fn the_file_is_encrypted_and_opens_only_with_its_key() {
    let f = Fixture::new();
    let mut db = f.open();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES (?1)",
        &[text("a secret plan")],
        &Origins::new(),
    )
    .unwrap();
    drop(db);
    let bytes = std::fs::read(&f.path).unwrap();
    assert!(
        !bytes.starts_with(b"SQLite format 3"),
        "the header is in the clear"
    );
    assert!(
        !bytes.windows(13).any(|w| w == b"a secret plan"),
        "the text is in the clear"
    );
    // Reopened with its key, the data is there; migrations don't run again.
    let mut db = f.open();
    let (rows, _) = q(&mut db, "SELECT text FROM items", &[]).unwrap();
    assert_eq!(rows, [[text("a secret plan")]]);
    // Another key can't open it, and plain SQLite can't read it.
    let other = DbKey::from_bytes(Zeroizing::new([7u8; 32]));
    assert!(AddonDb::open(&f.path, &other, MIGRATIONS).is_err());
    let plain = Connection::open(&f.path).unwrap();
    assert!(
        plain
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| r
                .get::<_, i64>(0))
            .is_err()
    );
}

#[test]
fn a_file_without_its_key_is_an_error_and_is_kept() {
    let f = Fixture::new();
    drop(f.open());
    delete_key(&f.store, &plugin()).unwrap();
    let e = f.open_with(MIGRATIONS).err().unwrap();
    assert!(
        e.message.contains("key isn't in this computer's keychain"),
        "{}",
        e.message
    );
    assert!(f.path.exists());
    // Deleting goes file first, then key; a key with no file is reused.
    delete_files(&f.path).unwrap();
    assert!(!f.path.exists());
    drop(f.open());
}

#[test]
fn migrations_run_once_in_order_and_an_edited_one_is_refused() {
    let f = Fixture::new();
    drop(f.open_with(&MIGRATIONS[..1]).unwrap());
    let mut db = f.open();
    write(
        &mut db,
        "INSERT INTO notes (body) VALUES ('x')",
        &[],
        &Origins::new(),
    )
    .unwrap();
    drop(db);
    let mut edited = MIGRATIONS.to_vec();
    edited[0] = "CREATE TABLE items (id INTEGER PRIMARY KEY, other TEXT);";
    let e = f.open_with(&edited).err().unwrap();
    assert!(e.message.contains("migration 1 changed"), "{}", e.message);
    let e = f.open_with(&MIGRATIONS[..1]).err().unwrap();
    assert!(e.message.contains("newer version"), "{}", e.message);
}

#[test]
fn the_add_on_stays_inside_its_own_tables() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    for sql in [
        "ATTACH DATABASE 'other.db' AS o",
        "PRAGMA key = 'x'",
        "PRAGMA rekey = 'x'",
        "PRAGMA journal_mode = OFF",
        "SELECT * FROM host_row_origins",
        "DELETE FROM host_migrations",
        "CREATE TABLE host_x (id INTEGER PRIMARY KEY)",
        "CREATE TRIGGER t AFTER INSERT ON items BEGIN DELETE FROM notes; END",
        "CREATE TEMP TABLE t (id INTEGER PRIMARY KEY)",
        "CREATE VIRTUAL TABLE v USING fts5(x)",
        "BEGIN",
        "SAVEPOINT s",
        "SELECT load_extension('x')",
        "CREATE TABLE w (k TEXT PRIMARY KEY, v TEXT) WITHOUT ROWID",
        "CREATE TABLE t (k TEXT PRIMARY KEY)",
        "UPDATE sqlite_master SET sql = ''",
    ] {
        let e = write(&mut db, sql, &[], &none)
            .err()
            .unwrap_or_else(|| panic!("{sql} was allowed"));
        assert!(
            matches!(
                e.kind,
                dn_plugin_api::ErrorKind::NotAllowed | dn_plugin_api::ErrorKind::InvalidInput
            ),
            "{sql}: {e:?}"
        );
    }
    // A refused CREATE left nothing behind.
    assert!(!db.table_exists("w").unwrap() && !db.table_exists("t").unwrap());
    // Reads of its own schema and the allowed pragmas work.
    q(&mut db, "SELECT name FROM sqlite_master", &[]).unwrap();
    q(&mut db, "PRAGMA table_info(items)", &[]).unwrap();
    // A query can't write, and a read-only handler can't execute.
    assert!(
        q(
            &mut db,
            "INSERT INTO items (text) VALUES ('x') RETURNING id",
            &[]
        )
        .is_err()
    );
    assert!(x(&mut db, "DELETE FROM items", &[], Access::ReadOnly, &none).is_err());
}

#[test]
fn delete_only_access_can_only_delete() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    write(&mut db, "INSERT INTO items (text) VALUES ('x')", &[], &none).unwrap();
    let del = |db: &mut AddonDb, sql: &str| x(db, sql, &[], Access::DeleteOnly, &none);
    assert!(del(&mut db, "INSERT INTO items (text) VALUES ('y')").is_err());
    assert!(del(&mut db, "UPDATE items SET text = 'z'").is_err());
    assert!(del(&mut db, "DROP TABLE notes").is_err());
    assert_eq!(del(&mut db, "DELETE FROM items").unwrap().0, 1);
}

#[test]
fn writes_take_the_runs_taint_and_reads_report_it() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('mine')",
        &[],
        &none,
    )
    .unwrap();
    let (_, read) = q(&mut db, "SELECT * FROM items", &[]).unwrap();
    assert!(read.is_empty());
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('from mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    let (_, read) = q(&mut db, "SELECT count(*) FROM items", &[]).unwrap();
    assert_eq!(read, gmail(1, 50));
    // A table no tagged row is in reads clean.
    let (_, read) = q(&mut db, "SELECT * FROM notes", &[]).unwrap();
    assert!(read.is_empty());
    // INSERT … SELECT from the tagged table, in an untainted run: the new row is tagged.
    let (_, read) = x(
        &mut db,
        "INSERT INTO notes (body) SELECT text FROM items",
        &[],
        Access::LowWrite,
        &none,
    )
    .unwrap();
    assert_eq!(read, gmail(1, 50));
    let (_, read) = q(&mut db, "SELECT * FROM notes", &[]).unwrap();
    assert_eq!(read, gmail(1, 50));
}

#[test]
fn an_update_keeps_its_tag_and_a_reused_rowid_starts_clean() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    write(
        &mut db,
        "INSERT INTO items (id, text) VALUES (1, 'from mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    write(
        &mut db,
        "UPDATE items SET text = 'edited' WHERE id = 1",
        &[],
        &none,
    )
    .unwrap();
    assert_eq!(db.origins_present().unwrap().len(), 1);
    write(&mut db, "DELETE FROM items WHERE id = 1", &[], &none).unwrap();
    assert!(db.origins_present().unwrap().is_empty());
    // Truncate (no WHERE) and REPLACE don't tell the hook; their tags still go.
    write(
        &mut db,
        "INSERT INTO items (id, text) VALUES (1, 'a')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    write(&mut db, "DELETE FROM items", &[], &none).unwrap();
    write(
        &mut db,
        "INSERT INTO items (id, text) VALUES (1, 'clean')",
        &[],
        &none,
    )
    .unwrap();
    let (_, read) = q(&mut db, "SELECT * FROM items", &[]).unwrap();
    assert!(
        read.is_empty(),
        "the reused rowid inherited a tag: {read:?}"
    );
    write(
        &mut db,
        "INSERT INTO items (id, text) VALUES (2, 'b')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    write(
        &mut db,
        "INSERT OR REPLACE INTO items (id, text) VALUES (2, 'clean')",
        &[],
        &none,
    )
    .unwrap();
    assert!(db.origins_present().unwrap().is_empty());
}

#[test]
fn dropping_a_table_drops_its_tags_and_renaming_a_tagged_one_is_refused() {
    let f = Fixture::new();
    let mut db = f.open();
    write(
        &mut db,
        "INSERT INTO notes (body) VALUES ('m')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    drop(db);
    let with = |more: &[&'static str]| [MIGRATIONS, more].concat();
    let e = f
        .open_with(&with(&["ALTER TABLE notes RENAME TO kept;"]))
        .err()
        .unwrap();
    assert!(e.message.contains("can't be renamed"), "{}", e.message);
    // An untagged table can be renamed, and dropping a table drops its tags.
    drop(
        f.open_with(&with(&["ALTER TABLE items RENAME TO things;"]))
            .unwrap(),
    );
    let db = f
        .open_with(&with(&[
            "ALTER TABLE items RENAME TO things;",
            "DROP TABLE notes;",
        ]))
        .unwrap();
    assert!(db.origins_present().unwrap().is_empty());
}

#[test]
fn removal_deletes_tagged_rows_only() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('mine')",
        &[],
        &none,
    )
    .unwrap();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('old mail')",
        &[],
        &gmail(1, 10),
    )
    .unwrap();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('new mail')",
        &[],
        &gmail(1, 90),
    )
    .unwrap();
    let origin = OriginId::mcp("google-gmail").unwrap();
    let n = db
        .remove_by_origin(&Removal::Expire {
            origin: origin.clone(),
            before_ms: 50,
        })
        .unwrap();
    assert_eq!(n, 1);
    let (rows, _) = q(&mut db, "SELECT text FROM items ORDER BY id", &[]).unwrap();
    assert_eq!(rows, [[text("mine")], [text("new mail")]]);
    assert_eq!(
        db.origins_present().unwrap(),
        [(
            origin.clone(),
            Stamp {
                generation: 1,
                first_at_ms: 90
            }
        )]
    );
    assert_eq!(db.remove_origin(&origin).unwrap(), 1);
    let (rows, read) = q(&mut db, "SELECT text FROM items", &[]).unwrap();
    assert_eq!(rows, [[text("mine")]]);
    assert!(read.is_empty());
}

/// A removal that reads before it writes waits for another connection's write instead of
/// failing at once: a deferred transaction that read, then found the other connection had
/// committed meanwhile, can't upgrade to a write (SQLITE_BUSY, which no busy timeout waits
/// out), so the removal's transaction takes the write lock when it begins (#1451).
#[test]
fn a_removal_waits_for_another_connections_write() {
    let f = Fixture::new();
    let mut db = f.open();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('old mail')",
        &[],
        &gmail(1, 10),
    )
    .unwrap();
    let key = load_or_create_key(&f.store, &plugin(), "Diary", &f.path).unwrap();
    let other = AddonDb::open_for_host(&f.path, &key).unwrap();
    other
        .host(|c| c.execute_batch("BEGIN IMMEDIATE; INSERT INTO items (text) VALUES ('x')"))
        .unwrap();
    let committer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        other.host(|c| c.execute_batch("COMMIT")).unwrap();
    });
    let origin = OriginId::mcp("google-gmail").unwrap();
    assert_eq!(db.remove_origin(&origin).unwrap(), 1);
    committer.join().unwrap();
}

#[test]
fn limits_apply() {
    let f = Fixture::new();
    let mut db = f.open();
    let long = format!("SELECT '{}'", "x".repeat(MAX_SQL_CHARS));
    assert!(q(&mut db, &long, &[]).is_err());
    let e = q(
        &mut db,
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n",
        &[],
    )
    .unwrap_err();
    assert!(e.message.contains("more than"), "{}", e.message);
    let e = q(
        &mut db,
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n",
        &[],
    )
    .unwrap_err();
    assert_eq!(e.kind, dn_plugin_api::ErrorKind::Cancelled, "{}", e.message);
}

#[test]
fn reading_through_a_view_reports_the_tables_tags() {
    let f = Fixture::new();
    let mut db = f
        .open_with(
            &[
                MIGRATIONS,
                &["CREATE VIEW recent AS SELECT text FROM items;"],
            ]
            .concat(),
        )
        .unwrap();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('from mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    let (rows, read) = q(&mut db, "SELECT * FROM recent", &[]).unwrap();
    assert_eq!(rows, [[text("from mail")]]);
    assert_eq!(read, gmail(1, 50));
}

// Probes from the security review of #600: each was a way to escape tagging or removal.

#[test]
fn a_column_named_like_the_rowid_is_refused() {
    let f = Fixture::new();
    for col in ["rowid", "OID", "_rowid_"] {
        let sql = format!("CREATE TABLE r (id INTEGER PRIMARY KEY, {col} INTEGER);");
        let e = f
            .open_with(&[MIGRATIONS, &[sql.as_str()]].concat())
            .err()
            .unwrap();
        assert!(
            e.message.contains("name for a row's id"),
            "{col}: {}",
            e.message
        );
    }
    // Nor a table without a stable rowid.
    for sql in [
        "CREATE TABLE w (k TEXT PRIMARY KEY, v TEXT) WITHOUT ROWID;",
        "CREATE TABLE t (k TEXT PRIMARY KEY);",
    ] {
        let e = f.open_with(&[MIGRATIONS, &[sql]].concat()).err().unwrap();
        assert!(
            e.message.contains("ROWID") || e.message.contains("INTEGER PRIMARY KEY"),
            "{sql}: {}",
            e.message
        );
    }
}

#[test]
fn a_rows_primary_key_can_t_be_changed() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    write(
        &mut db,
        "INSERT INTO items (id, text) VALUES (1, 'from mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    for sql in [
        "UPDATE items SET id = 1000",
        "UPDATE items SET rowid = 1000",
        "UPDATE items SET _rowid_ = 1000",
        "INSERT INTO items (id, text) VALUES (1, 'x') ON CONFLICT (id) DO UPDATE SET id = 1000",
    ] {
        let e = write(&mut db, sql, &[], &none).unwrap_err();
        assert!(
            e.message.contains("can't be changed"),
            "{sql}: {}",
            e.message
        );
    }
    // The row and its tag are where they were, and removal still finds it.
    assert_eq!(
        db.remove_origin(&OriginId::mcp("google-gmail").unwrap())
            .unwrap(),
        1
    );
    // A table a later migration adds has its key known too.
    drop(db);
    let mut db = f
        .open_with(
            &[
                MIGRATIONS,
                &["CREATE TABLE later (k INTEGER PRIMARY KEY, v TEXT);"],
            ]
            .concat(),
        )
        .unwrap();
    write(&mut db, "INSERT INTO later (v) VALUES ('a')", &[], &none).unwrap();
    assert!(write(&mut db, "UPDATE later SET k = 9", &[], &none).is_err());
}

#[test]
fn statistics_can_t_copy_rows_untagged() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    write(
        &mut db,
        "INSERT INTO notes (body) VALUES ('from mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    let e = write(&mut db, "ANALYZE", &[], &none).unwrap_err();
    // Refused: as ANALYZE, or before that as the schema change it starts with.
    assert!(
        e.message.contains("ANALYZE") || e.message.contains("migrations"),
        "{}",
        e.message
    );
    // Not in a migration either.
    let e = f
        .open_with(&[MIGRATIONS, &["ANALYZE;"]].concat())
        .err()
        .unwrap();
    assert!(e.message.contains("ANALYZE"), "{}", e.message);
    for sql in [
        "SELECT * FROM sqlite_stat1",
        "SELECT * FROM sqlite_stat4",
        "SELECT * FROM dbstat",
    ] {
        assert!(q(&mut db, sql, &[]).is_err(), "{sql}");
    }
}

#[test]
fn a_reference_to_a_tagged_row_doesn_t_stop_its_removal() {
    let f = Fixture::new();
    let refs =
        "CREATE TABLE refs (id INTEGER PRIMARY KEY, item INTEGER NOT NULL REFERENCES items (id));";
    let mut db = f.open_with(&[MIGRATIONS, &[refs]].concat()).unwrap();
    let none = Origins::new();
    // The row that's referenced isn't tagged when the reference is made (a tagged one would
    // tag the reference too: the insert reads it); it gets mail content later.
    write(
        &mut db,
        "INSERT INTO items (id, text) VALUES (1, 'mine')",
        &[],
        &none,
    )
    .unwrap();
    write(&mut db, "INSERT INTO refs (item) VALUES (1)", &[], &none).unwrap();
    write(
        &mut db,
        "UPDATE items SET text = 'from mail' WHERE id = 1",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    assert_eq!(
        db.remove_origin(&OriginId::mcp("google-gmail").unwrap())
            .unwrap(),
        1
    );
    let (rows, _) = q(&mut db, "SELECT count(*) FROM items", &[]).unwrap();
    assert_eq!(rows, [[SqlValue::Integer(0)]]);
    // Foreign keys are back on for the add-on afterwards.
    assert!(write(&mut db, "INSERT INTO refs (item) VALUES (42)", &[], &none).is_err());
}

#[test]
fn a_failed_statement_still_reports_its_reads_and_never_the_data() {
    let f = Fixture::new();
    let mut db = f.open();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('secret-figures')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    // SQLite's own message would quote the value as a bad JSON path.
    let (r, read) = db.query("SELECT json_extract('{}', text) FROM items", &[]);
    let e = r.unwrap_err();
    assert!(!e.message.contains("secret"), "{}", e.message);
    assert_eq!(read, gmail(1, 50));
    let (r, read) = db.execute(
        "INSERT INTO notes (body) SELECT json_extract('{}', text) FROM items",
        &[],
        Access::LowWrite,
        &Origins::new(),
    );
    assert!(!r.unwrap_err().message.contains("secret"));
    assert_eq!(read, gmail(1, 50));
}

#[test]
fn huge_values_are_refused_before_they_are_built() {
    let f = Fixture::new();
    let mut db = f.open();
    let started = Instant::now();
    assert!(q(&mut db, "SELECT randomblob(900000000)", &[]).is_err());
    assert!(q(&mut db, "SELECT zeroblob(9000000)", &[]).is_err());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_run_can_t_put_content_into_the_schema() {
    let f = Fixture::new();
    let mut db = f.open();
    // A run that read mail, then tries to keep it where no tag reaches.
    for sql in [
        "CREATE VIEW leak AS SELECT 'secret figures'",
        "CREATE TABLE t2 (id INTEGER PRIMARY KEY, x TEXT DEFAULT 'secret figures')",
        "CREATE TABLE t3 (id INTEGER PRIMARY KEY, x TEXT CHECK (x <> 'secret figures'))",
        "CREATE TABLE \"secret figures\" (id INTEGER PRIMARY KEY)",
        "ALTER TABLE items ADD COLUMN \"secret figures\" TEXT",
        "ALTER TABLE items RENAME COLUMN text TO \"secret figures\"",
        "CREATE INDEX \"secret figures\" ON items (text)",
        "CREATE INDEX i2 ON items (text) WHERE text = 'secret figures'",
        "DROP INDEX notes_body",
        "DROP TABLE notes",
    ] {
        let e = write(&mut db, sql, &[], &gmail(1, 50))
            .err()
            .unwrap_or_else(|| panic!("{sql} was allowed"));
        assert!(e.message.contains("migrations"), "{sql}: {}", e.message);
    }
    let (rows, _) = q(
        &mut db,
        "SELECT count(*) FROM sqlite_master WHERE sql LIKE '%secret%' OR name LIKE '%secret%'",
        &[],
    )
    .unwrap();
    assert_eq!(rows, [[SqlValue::Integer(0)]]);
}

/// Runs the test `name` of this module again in a process of its own, and says whether this
/// is that process. A test that hits SQLite's process-wide heap limit (#662) would make every
/// other test running at the same time in this process fail with "out of memory", so such a
/// test's body runs only in the child: the parent just checks that it passed.
fn in_own_process(name: &str) -> bool {
    if std::env::var_os("DN_ADDONS_TEST_OWN_PROCESS").is_some() {
        return true;
    }
    let path = format!(
        "{}::{name}",
        module_path!().trim_start_matches("dn_addons::")
    );
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &path, "--test-threads=1", "--nocapture"])
        .env("DN_ADDONS_TEST_OWN_PROCESS", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{path} failed in its own process:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    false
}

#[test]
fn a_sort_can_t_take_unbounded_memory() {
    if !in_own_process("a_sort_can_t_take_unbounded_memory") {
        return;
    }
    let f = Fixture::new();
    let mut db = f.open();
    let started = Instant::now();
    // 600 values of 2 MB, sorted in memory: 1.2 GB, over SQLite's heap limit.
    let e = q(
        &mut db,
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 600)
         SELECT zeroblob(2000000) FROM n ORDER BY random()",
        &[],
    )
    .unwrap_err();
    assert!(e.message.contains("OutOfMemory"), "{}", e.message);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    // The database still works afterwards.
    q(&mut db, "SELECT count(*) FROM items", &[]).unwrap();
}

#[test]
fn the_apps_own_store_recovers_after_the_shared_heap_limit() {
    if !in_own_process("the_apps_own_store_recovers_after_the_shared_heap_limit") {
        return;
    }
    // SQLite's heap limit is process-wide (#662): the app's databases share it once an
    // add-on database is open. A call that hits it fails with a clear error, rolls back, and
    // the store goes on working.
    let f = Fixture::new();
    let app_path = f.path.with_file_name("app.db");
    let app = dn_store::open(
        &app_path,
        &[dn_store::MigrationSet::new(
            "app",
            &["CREATE TABLE app_notes (id INTEGER PRIMARY KEY, body TEXT);"],
        )],
    )
    .unwrap();
    app.execute("INSERT INTO app_notes (body) VALUES ('kept')", [])
        .unwrap();
    let mut db = f.open();
    let (r, _) = db.query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 600)
         SELECT zeroblob(2000000) FROM n ORDER BY random()",
        &[],
    );
    assert!(r.unwrap_err().message.contains("OutOfMemory"));
    // The app's store reads and writes as before.
    let count = |c: &Connection| {
        c.query_row("SELECT count(*) FROM app_notes", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(count(&app), 1);
    app.execute("INSERT INTO app_notes (body) VALUES ('after')", [])
        .unwrap();
    // One of the app's own calls over the limit fails clearly and changes nothing.
    let e = app
        .execute(
            "INSERT INTO app_notes (body) VALUES (randomblob(600000000))",
            [],
        )
        .unwrap_err();
    assert!(
        e.to_string().to_lowercase().contains("out of memory"),
        "{e}"
    );
    assert_eq!(count(&app), 2);
    let ok: String = app
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
    app.execute("INSERT INTO app_notes (body) VALUES ('still')", [])
        .unwrap();
    assert_eq!(count(&app), 3);
}

#[test]
fn a_failing_migration_quotes_no_data() {
    let f = Fixture::new();
    let mut db = f.open();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('secret-mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    drop(db);
    // A migration that fails while it runs, on a value: SQLite's text would quote it.
    let e = f
        .open_with(
            &[
                MIGRATIONS,
                &["UPDATE items SET text = json_extract('{}', text);"],
            ]
            .concat(),
        )
        .err()
        .unwrap();
    assert!(e.message.starts_with("migration 3 failed"), "{}", e.message);
    assert!(!e.message.contains("secret"), "{}", e.message);
    // One that doesn't compile still says why.
    let e = f
        .open_with(&[MIGRATIONS, &["CREATE TABLE x (id INTEGER PRIMARY KEY,);"]].concat())
        .err()
        .unwrap();
    assert!(e.message.contains("syntax"), "{}", e.message);
    // A migration that copies tagged rows tags the copies.
    let mut db = f
        .open_with(
            &[
                MIGRATIONS,
                &["CREATE TABLE copy (id INTEGER PRIMARY KEY, text TEXT);
                   INSERT INTO copy (text) SELECT text FROM items;"],
            ]
            .concat(),
        )
        .unwrap();
    let (_, read) = q(&mut db, "SELECT * FROM copy", &[]).unwrap();
    assert_eq!(read, gmail(1, 50));
}

#[test]
fn autoincrement_and_its_counters_are_refused() {
    let f = Fixture::new();
    let e = f
        .open_with(
            &[
                MIGRATIONS,
                &["CREATE TABLE a (id INTEGER PRIMARY KEY AUTOINCREMENT, v TEXT);"],
            ]
            .concat(),
        )
        .err()
        .unwrap();
    assert!(e.message.contains("AUTOINCREMENT"), "{}", e.message);
    let mut db = f.open();
    let e = q(&mut db, "SELECT * FROM sqlite_sequence", &[]).unwrap_err();
    assert!(
        e.message.contains("isn't available") || e.message.contains("no such table"),
        "{}",
        e.message
    );
}

#[test]
fn the_host_opens_an_existing_database_without_the_add_ons_migrations() {
    let f = Fixture::new();
    let mut db = f.open();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('from mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    drop(db);
    let key = existing_key(&f.store, &plugin()).unwrap();
    let mut db = AddonDb::open_for_host(&f.path, &key).unwrap();
    assert_eq!(
        db.remove_origin(&OriginId::mcp("google-gmail").unwrap())
            .unwrap(),
        1
    );
    // No file: an error, nothing made. (The connection is closed first: Windows won't delete
    // a file that's open.)
    drop(db);
    delete_files(&f.path).unwrap();
    assert!(AddonDb::open_for_host(&f.path, &key).is_err());
    assert!(!f.path.exists());
    delete_key(&f.store, &plugin()).unwrap();
    assert!(existing_key(&f.store, &plugin()).is_err());
}
