use super::*;
use crate::tests::{Cat, slice};
use dn_store::{DbKey, MigrationSet};

const OTHER: MigrationSet = MigrationSet::new("other", &["CREATE TABLE other_things (id TEXT)"]);
const TABLES: [&str; 4] = ["flow_flows", "flow_versions", "flow_runs", "flow_run_steps"];

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("dn-flows-{}", Id::new()));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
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

fn sets() -> [MigrationSet; 1] {
    [MigrationSet::new("flow", crate::migrations())]
}

fn valid() -> ValidFlow {
    ValidFlow::new(serde_json::from_value(slice()).unwrap(), &Cat).unwrap()
}

fn db() -> Connection {
    dn_store::open_in_memory(&sets()).unwrap()
}

fn tables(c: &Connection) -> Vec<String> {
    let mut st = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'flow_%' ORDER BY name")
        .unwrap();
    st.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

/// A flow with one finished run and two steps.
fn with_a_run(c: &Connection) -> (Id, Id) {
    let id = create_flow(c, "Morning notes", &valid(), MadeBy::Built, "Three steps").unwrap();
    let run = start_run(c, id, 1, StartedBy::Schedule, Some(1_000)).unwrap();
    record_step(
        c,
        run,
        "read",
        StepState::Done,
        Some("Read 1 artifact"),
        None,
    )
    .unwrap();
    record_step(c, run, "summarise", StepState::Done, Some("3 lines"), None).unwrap();
    finish_run(c, run, Outcome::Done, None).unwrap();
    (id, run)
}

#[test]
fn a_fresh_install_has_the_four_tables() {
    let c = db();
    let mut want: Vec<String> = TABLES.iter().map(|t| t.to_string()).collect();
    want.sort();
    assert_eq!(tables(&c), want);
    assert_eq!(dn_store::migrate::applied_version(&c, "flow").unwrap(), 1);
}

#[test]
fn an_existing_database_is_upgraded_and_keeps_its_data() {
    let dir = TempDir::new();
    let path = dir.file("db.sqlite3");
    {
        // A database from before automations, with another crate's data in it.
        let c = dn_store::open(&path, &[OTHER]).unwrap();
        c.execute("INSERT INTO other_things (id) VALUES ('kept')", [])
            .unwrap();
        assert!(tables(&c).is_empty());
    }
    let both = [OTHER, sets()[0]];
    let c = dn_store::open(&path, &both).unwrap();
    assert_eq!(tables(&c).len(), 4);
    let kept: String = c
        .query_row("SELECT id FROM other_things", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, "kept");
    with_a_run(&c);
    drop(c);
    // Opening again runs nothing twice.
    let c = dn_store::open(&path, &both).unwrap();
    assert_eq!(dn_store::migrate::applied_version(&c, "flow").unwrap(), 1);
    assert_eq!(list_flows(&c).unwrap().len(), 1);
}

#[test]
fn an_encrypted_copy_holds_every_flow_table() {
    let dir = TempDir::new();
    let plain = dir.file("plain.db");
    let (id, run) = {
        let c = dn_store::open(&plain, &sets()).unwrap();
        with_a_run(&c)
    };
    let to = dir.file("enc.db");
    let key = || DbKey::from_bytes(zeroize::Zeroizing::new([7u8; 32]));
    let report = dn_store::encrypt_copy(&plain, &to, &key()).unwrap();
    assert!(report.tables >= 4, "{report:?}");
    assert!(!String::from_utf8_lossy(&std::fs::read(&to).unwrap()).contains("Morning notes"));
    let c = dn_store::open_keyed(&to, &key(), &sets()).unwrap();
    assert_eq!(get_flow(&c, id).unwrap().unwrap().name, "Morning notes");
    assert_eq!(
        get_version(&c, id, 1).unwrap().unwrap().flow,
        *valid().flow()
    );
    assert_eq!(run_steps(&c, run).unwrap().len(), 2);
    // Every flow table came across whole.
    for (t, n) in TABLES.iter().zip([1, 1, 1, 2]) {
        let got: i64 = c
            .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(got, n, "{t}");
    }
}

#[test]
fn a_flow_is_created_off_with_its_first_version() {
    let c = db();
    let id = create_flow(
        &c,
        "  Morning notes ",
        &valid(),
        MadeBy::Built,
        "Three steps",
    )
    .unwrap();
    let f = get_flow(&c, id).unwrap().unwrap();
    assert_eq!(
        (f.name.as_str(), f.enabled, f.version),
        ("Morning notes", false, 1)
    );
    let v = get_version(&c, id, 1).unwrap().unwrap();
    assert_eq!(
        (v.made_by, v.summary.as_str()),
        (MadeBy::Built, "Three steps")
    );
    assert_eq!(v.flow, *valid().flow());
    assert!(get_version(&c, id, 2).unwrap().is_none());
    assert!(matches!(
        create_flow(&c, " ", &valid(), MadeBy::Person, ""),
        Err(StoreError::NoName)
    ));
    assert_eq!(list_flows(&c).unwrap().len(), 1);
}

#[test]
fn a_new_version_turns_the_flow_off() {
    let c = db();
    let id = create_flow(&c, "Morning notes", &valid(), MadeBy::Built, "").unwrap();
    set_enabled(&c, id, true).unwrap();
    assert!(get_flow(&c, id).unwrap().unwrap().enabled);
    assert_eq!(
        add_version(&c, id, &valid(), MadeBy::Person, "Moved to 7:30").unwrap(),
        2
    );
    let f = get_flow(&c, id).unwrap().unwrap();
    assert_eq!((f.enabled, f.version), (false, 2));
    assert_eq!(
        add_version(&c, id, &valid(), MadeBy::Restored, "").unwrap(),
        3
    );
    assert_eq!(
        get_version(&c, id, 3).unwrap().unwrap().made_by,
        MadeBy::Restored
    );
    let missing = Id::new();
    assert!(matches!(
        add_version(&c, missing, &valid(), MadeBy::Person, ""),
        Err(StoreError::NoFlow(m)) if m == missing
    ));
    assert!(matches!(
        set_enabled(&c, missing, true),
        Err(StoreError::NoFlow(_))
    ));
}

#[test]
fn runs_and_steps_are_recorded() {
    let c = db();
    let (id, run) = with_a_run(&c);
    let runs = list_runs(&c, id, 10).unwrap();
    assert_eq!(runs.len(), 1);
    let r = &runs[0];
    assert_eq!(
        (r.id, r.version, r.started_by, r.scheduled_at, r.outcome),
        (run, 1, StartedBy::Schedule, Some(1_000), Outcome::Done)
    );
    assert!(r.ended_at.is_some());
    let steps = run_steps(&c, run).unwrap();
    let ids: Vec<_> = steps.iter().map(|s| s.step_id.as_str()).collect();
    assert_eq!(ids, ["read", "summarise"]);
    assert_eq!(steps[0].summary.as_deref(), Some("Read 1 artifact"));

    // A step that starts, then fails, keeps one row.
    let run2 = start_run(&c, id, 1, StartedBy::Try, None).unwrap();
    record_step(&c, run2, "tell", StepState::Running, None, None).unwrap();
    assert_eq!(run_steps(&c, run2).unwrap()[0].ended_at, None);
    record_step(
        &c,
        run2,
        "tell",
        StepState::Failed,
        None,
        Some("no notification service"),
    )
    .unwrap();
    let s = &run_steps(&c, run2).unwrap()[0];
    assert_eq!(
        (s.state, s.error.as_deref()),
        (StepState::Failed, Some("no notification service"))
    );
    finish_run(&c, run2, Outcome::Stopped, Some("a step failed")).unwrap();
    let newest = &list_runs(&c, id, 1).unwrap()[0];
    assert_eq!(
        (newest.id, newest.reason.as_deref()),
        (run2, Some("a step failed"))
    );
}

#[test]
fn records_are_short_and_name_what_exists() {
    let c = db();
    let (id, run) = with_a_run(&c);
    let long = "x".repeat(MAX_RECORD_CHARS + 1);
    assert!(matches!(
        record_step(&c, run, "tell", StepState::Done, Some(&long), None),
        Err(StoreError::TextTooLong)
    ));
    assert!(matches!(
        record_step(&c, run, "tell", StepState::Failed, None, Some(&long)),
        Err(StoreError::TextTooLong)
    ));
    assert!(matches!(
        finish_run(&c, run, Outcome::Failed, Some(&long)),
        Err(StoreError::TextTooLong)
    ));
    assert!(matches!(
        record_step(&c, Id::new(), "tell", StepState::Done, None, None),
        Err(StoreError::NoRun(_))
    ));
    assert!(matches!(
        start_run(&c, id, 9, StartedBy::RunNow, None),
        Err(StoreError::NoVersion(f, 9)) if f == id
    ));
    assert!(matches!(
        finish_run(&c, Id::new(), Outcome::Done, None),
        Err(StoreError::NoRun(_))
    ));
}

#[test]
fn deleting_a_flow_removes_its_versions_and_runs() {
    let c = db();
    let (id, run) = with_a_run(&c);
    delete_flow(&c, id).unwrap();
    for t in TABLES {
        let n: i64 = c
            .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{t}");
    }
    assert!(run_steps(&c, run).unwrap().is_empty());
    assert!(matches!(delete_flow(&c, id), Err(StoreError::NoFlow(_))));
}

#[test]
fn a_stored_graph_that_no_longer_parses_is_reported_not_skipped() {
    let c = db();
    let id = create_flow(&c, "Morning notes", &valid(), MadeBy::Built, "").unwrap();
    c.execute("UPDATE flow_versions SET graph = '{\"steps\": 1}'", [])
        .unwrap();
    assert!(matches!(
        get_version(&c, id, 1),
        Err(StoreError::Damaged(_))
    ));
    c.execute("UPDATE flow_versions SET made_by = 'model'", [])
        .unwrap_err();
}
