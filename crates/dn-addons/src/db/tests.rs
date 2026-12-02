use super::*;
use dn_core::origin::{OriginId, Stamp};
use dn_secrets::MemoryStore;

const MIGRATIONS: &[&str] = &[
    "CREATE TABLE items (id INTEGER PRIMARY KEY, text TEXT NOT NULL);",
    "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);
     CREATE INDEX notes_body ON notes (body);",
];

fn plugin() -> PluginId {
    PluginId::new("twin").unwrap()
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
        let key = load_or_create_key(&self.store, &plugin(), "Twin", &self.path)?;
        AddonDb::open(&self.path, &key, migrations)
    }
}

fn text(s: &str) -> SqlValue {
    SqlValue::Text(s.into())
}

fn write(db: &mut AddonDb, sql: &str, p: &[SqlValue], taint: &Origins) -> Result<u64, PluginError> {
    db.execute(sql, p, Access::LowWrite, taint).map(|(n, _)| n)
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
    let (rows, _) = db.query("SELECT text FROM items", &[]).unwrap();
    assert_eq!(rows, [[text("a secret plan")]]);
    // Another key can't open it, and plain SQLite can't read it.
    let other = DbKey(Zeroizing::new([7u8; 32]));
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
    db.query("SELECT name FROM sqlite_master", &[]).unwrap();
    db.query("PRAGMA table_info(items)", &[]).unwrap();
    // A query can't write, and a read-only handler can't execute.
    assert!(
        db.query("INSERT INTO items (text) VALUES ('x') RETURNING id", &[])
            .is_err()
    );
    assert!(
        db.execute("DELETE FROM items", &[], Access::ReadOnly, &none)
            .is_err()
    );
}

#[test]
fn delete_only_access_can_only_delete() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    write(&mut db, "INSERT INTO items (text) VALUES ('x')", &[], &none).unwrap();
    let del = |db: &mut AddonDb, sql: &str| db.execute(sql, &[], Access::DeleteOnly, &none);
    assert!(del(&mut db, "INSERT INTO items (text) VALUES ('y')").is_err());
    assert!(del(&mut db, "UPDATE items SET text = 'z'").is_err());
    assert_eq!(del(&mut db, "DELETE FROM items").unwrap().0, 1);
    del(&mut db, "DROP TABLE notes").unwrap();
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
    let (_, read) = db.query("SELECT * FROM items", &[]).unwrap();
    assert!(read.is_empty());
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('from mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    let (_, read) = db.query("SELECT count(*) FROM items", &[]).unwrap();
    assert_eq!(read, gmail(1, 50));
    // A table no tagged row is in reads clean.
    let (_, read) = db.query("SELECT * FROM notes", &[]).unwrap();
    assert!(read.is_empty());
    // INSERT … SELECT from the tagged table, in an untainted run: the new row is tagged.
    let (_, read) = db
        .execute(
            "INSERT INTO notes (body) SELECT text FROM items",
            &[],
            Access::LowWrite,
            &none,
        )
        .unwrap();
    assert_eq!(read, gmail(1, 50));
    let (_, read) = db.query("SELECT * FROM notes", &[]).unwrap();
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
    let (_, read) = db.query("SELECT * FROM items", &[]).unwrap();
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
    let none = Origins::new();
    write(
        &mut db,
        "INSERT INTO notes (body) VALUES ('m')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    let e = write(&mut db, "ALTER TABLE notes RENAME TO kept", &[], &none).unwrap_err();
    assert!(e.message.contains("can't be renamed"), "{}", e.message);
    assert!(db.table_exists("notes").unwrap());
    // An untagged table can be renamed.
    write(&mut db, "ALTER TABLE items RENAME TO things", &[], &none).unwrap();
    write(&mut db, "DROP TABLE notes", &[], &none).unwrap();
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
    let (rows, _) = db.query("SELECT text FROM items ORDER BY id", &[]).unwrap();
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
    let (rows, read) = db.query("SELECT text FROM items", &[]).unwrap();
    assert_eq!(rows, [[text("mine")]]);
    assert!(read.is_empty());
}

#[test]
fn limits_apply() {
    let f = Fixture::new();
    let mut db = f.open();
    let long = format!("SELECT '{}'", "x".repeat(MAX_SQL_CHARS));
    assert!(db.query(&long, &[]).is_err());
    let e = db
        .query(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n",
            &[],
        )
        .unwrap_err();
    assert!(e.message.contains("more than"), "{}", e.message);
    let e = db
        .query("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n", &[])
        .unwrap_err();
    assert_eq!(e.kind, dn_plugin_api::ErrorKind::Cancelled, "{}", e.message);
}

#[test]
fn reading_through_a_view_reports_the_tables_tags() {
    let f = Fixture::new();
    let mut db = f.open();
    let none = Origins::new();
    write(
        &mut db,
        "CREATE VIEW recent AS SELECT text FROM items",
        &[],
        &none,
    )
    .unwrap();
    write(
        &mut db,
        "INSERT INTO items (text) VALUES ('from mail')",
        &[],
        &gmail(1, 50),
    )
    .unwrap();
    let (rows, read) = db.query("SELECT * FROM recent", &[]).unwrap();
    assert_eq!(rows, [[text("from mail")]]);
    assert_eq!(read, gmail(1, 50));
}
