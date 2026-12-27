//! Flows, their versions, runs and run steps, in `flow_*` tables (ADR-0043 §1, §7). Every call
//! takes the host's connection. Times are Unix milliseconds ([`dn_store::now_ms`]).
//!
//! Only a [`ValidFlow`] can be stored. A flow is on for one reviewed version, its newest; saving
//! a new version turns it off until that one is reviewed (§4.7; the finer rule of what needs a
//! new review comes with the review screen). Whether a flow is on belongs to the device that runs
//! it and is never part of a version (§1).
//!
//! **Sync.** `on_version` is device-local. When flows sync, it moves out of `flow_flows` into a
//! device-local table, so that turning a flow on, on one device, never turns it on elsewhere.
//!
//! A stored flow passed validation against the catalogue of its day. The runner checks it again
//! against the live catalogue before a run, and each call against the capability's full schema.

use crate::{Flow, ValidFlow};
use dn_core::Id;
use rusqlite::{Connection, OptionalExtension, Row, params};

/// The longest text kept in a run's record: a step's summary or error, a run's reason (§7:
/// short, never full content).
pub const MAX_RECORD_CHARS: usize = 500;
/// The longest flow name.
pub const MAX_NAME_CHARS: usize = 100;
/// The most runs [`list_runs`] returns at once.
pub const MAX_LIST_RUNS: u32 = 500;

pub(crate) const MIGRATION_1: &str = "
CREATE TABLE flow_flows (
    id          TEXT    PRIMARY KEY NOT NULL,
    name        TEXT    NOT NULL,
    -- The reviewed version that runs, always the newest; NULL when off. Per device: never
    -- synced with the flow (ADR-0043 §1).
    on_version  INTEGER CHECK (on_version >= 1),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE flow_versions (
    flow_id     TEXT    NOT NULL REFERENCES flow_flows (id) ON DELETE CASCADE,
    version     INTEGER NOT NULL CHECK (version >= 1),
    -- The flow as JSON; it passed validation when it was saved.
    graph       TEXT    NOT NULL,
    made_by     TEXT    NOT NULL CHECK (made_by IN ('person', 'built', 'restored')),
    summary     TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (flow_id, version)
) WITHOUT ROWID;

CREATE TABLE flow_runs (
    id           TEXT    PRIMARY KEY NOT NULL,
    flow_id      TEXT    NOT NULL,
    version      INTEGER NOT NULL,
    started_by   TEXT    NOT NULL CHECK (started_by IN ('schedule', 'run_now', 'try')),
    scheduled_at INTEGER,
    started_at   INTEGER NOT NULL,
    ended_at     INTEGER,
    outcome      TEXT    NOT NULL CHECK (outcome IN ('running', 'done', 'failed', 'stopped')),
    reason       TEXT,
    FOREIGN KEY (flow_id, version) REFERENCES flow_versions (flow_id, version) ON DELETE CASCADE
);
CREATE INDEX flow_runs_by_flow ON flow_runs (flow_id, started_at DESC);

CREATE TABLE flow_run_steps (
    run_id      TEXT    NOT NULL REFERENCES flow_runs (id) ON DELETE CASCADE,
    step_id     TEXT    NOT NULL,
    state       TEXT    NOT NULL CHECK (state IN
        ('running', 'done', 'failed', 'skipped', 'simulated', 'unknown')),
    started_at  INTEGER NOT NULL,
    ended_at    INTEGER,
    summary     TEXT,
    error       TEXT,
    PRIMARY KEY (run_id, step_id)
) WITHOUT ROWID;
";

/// What went wrong reading or writing flows.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("no flow with id {0}")]
    NoFlow(Id),
    #[error("no run with id {0}")]
    NoRun(Id),
    #[error("flow {0} has no version {1}")]
    NoVersion(Id, i64),
    #[error("text in a run's record can be at most {MAX_RECORD_CHARS} characters")]
    TextTooLong,
    #[error("a flow needs a name of at most {MAX_NAME_CHARS} characters")]
    BadName,
    #[error("version {1} of flow {0} isn't its newest, so it can't be turned on")]
    NotNewest(Id, i64),
    #[error("run {0} has no step “{1}”")]
    NoStep(Id, String),
    #[error("run {0} has already ended")]
    RunEnded(Id),
    #[error("step “{1}” of run {0} has already ended")]
    StepEnded(Id, String),
    /// A stored row that this build can't read: a bad id or a graph that no longer parses.
    #[error("stored flow data is damaged: {0}")]
    Damaged(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// Who made a version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeBy {
    /// The person edited it.
    Person,
    /// Built from the person's words by a model, and accepted by the person.
    Built,
    /// Restored from an earlier version.
    Restored,
}

/// A flow as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowRecord {
    pub id: Id,
    pub name: String,
    /// The reviewed version that runs, or `None` when off.
    pub on_version: Option<i64>,
    /// The newest version.
    pub version: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One version of a flow.
#[derive(Clone, Debug, PartialEq)]
pub struct VersionRecord {
    pub version: i64,
    pub flow: Flow,
    pub made_by: MadeBy,
    pub summary: String,
    pub created_at: i64,
}

/// What started a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartedBy {
    Schedule,
    RunNow,
    /// "Try it": steps above `read` are simulated (§4.5).
    Try,
}

/// How a run ended, or that it is still going.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Running,
    Done,
    Failed,
    /// Stopped by a rule (a limit, a missing connection, pause all), with the reason recorded.
    Stopped,
}

/// A step's state in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Running,
    Done,
    Failed,
    Skipped,
    /// Shown but not made, in a test run.
    Simulated,
    /// Interrupted by a crash; never retried by itself (§5).
    Unknown,
}

/// A run as listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRecord {
    pub id: Id,
    pub flow_id: Id,
    pub version: i64,
    pub started_by: StartedBy,
    pub scheduled_at: Option<i64>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub outcome: Outcome,
    pub reason: Option<String>,
}

/// One step of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunStepRecord {
    pub step_id: String,
    pub state: StepState,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub summary: Option<String>,
    pub error: Option<String>,
}

macro_rules! text_enum {
    ($t:ty, $what:literal, $($v:ident = $s:literal),+) => {
        impl $t {
            fn as_str(self) -> &'static str {
                match self { $(Self::$v => $s),+ }
            }
            fn parse(s: &str) -> Result<Self> {
                match s {
                    $($s => Ok(Self::$v),)+
                    _ => Err(StoreError::Damaged(format!(concat!($what, " `{}`"), s))),
                }
            }
        }
    };
}
text_enum!(
    MadeBy,
    "made_by",
    Person = "person",
    Built = "built",
    Restored = "restored"
);
text_enum!(
    StartedBy,
    "started_by",
    Schedule = "schedule",
    RunNow = "run_now",
    Try = "try"
);
text_enum!(
    Outcome,
    "outcome",
    Running = "running",
    Done = "done",
    Failed = "failed",
    Stopped = "stopped"
);
text_enum!(
    StepState,
    "state",
    Running = "running",
    Done = "done",
    Failed = "failed",
    Skipped = "skipped",
    Simulated = "simulated",
    Unknown = "unknown"
);

fn too_long(text: Option<&str>) -> Result<()> {
    match text {
        Some(t) if t.chars().count() > MAX_RECORD_CHARS => Err(StoreError::TextTooLong),
        _ => Ok(()),
    }
}

/// Whether a write failed only because a row it refers to doesn't exist.
fn missing_parent(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _)
        if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY)
}

fn parse_id(text: &str) -> Result<Id> {
    uuid::Uuid::parse_str(text)
        .map(Id)
        .map_err(|_| StoreError::Damaged(format!("id `{text}`")))
}

fn graph_json(flow: &ValidFlow) -> Result<String> {
    serde_json::to_string(flow.flow()).map_err(|e| StoreError::Damaged(e.to_string()))
}

/// Makes a flow with its first version. It starts off.
pub fn create_flow(
    conn: &Connection,
    name: &str,
    flow: &ValidFlow,
    made_by: MadeBy,
    summary: &str,
) -> Result<Id> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(StoreError::BadName);
    }
    too_long(Some(summary))?;
    let graph = graph_json(flow)?;
    let id = Id::new();
    let now = dn_store::now_ms();
    let sp = dn_store::savepoint(conn, "flow_create")?;
    conn.execute(
        "INSERT INTO flow_flows (id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
        params![id.to_string(), name, now],
    )?;
    conn.execute(
        "INSERT INTO flow_versions (flow_id, version, graph, made_by, summary, created_at)
         VALUES (?1, 1, ?2, ?3, ?4, ?5)",
        params![id.to_string(), graph, made_by.as_str(), summary, now],
    )?;
    sp.release()?;
    Ok(id)
}

/// Saves a new version and turns the flow off until it is reviewed again. Returns the version.
pub fn add_version(
    conn: &Connection,
    flow_id: Id,
    flow: &ValidFlow,
    made_by: MadeBy,
    summary: &str,
) -> Result<i64> {
    too_long(Some(summary))?;
    let graph = graph_json(flow)?;
    let now = dn_store::now_ms();
    let sp = dn_store::savepoint(conn, "flow_add_version")?;
    let changed = conn.execute(
        "UPDATE flow_flows SET on_version = NULL, updated_at = ?2 WHERE id = ?1",
        params![flow_id.to_string(), now],
    )?;
    if changed == 0 {
        return Err(StoreError::NoFlow(flow_id));
    }
    let version: i64 = conn.query_row(
        "SELECT MAX(version) + 1 FROM flow_versions WHERE flow_id = ?1",
        [flow_id.to_string()],
        |r| r.get(0),
    )?;
    conn.execute(
        "INSERT INTO flow_versions (flow_id, version, graph, made_by, summary, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            flow_id.to_string(),
            version,
            graph,
            made_by.as_str(),
            summary,
            now
        ],
    )?;
    sp.release()?;
    Ok(version)
}

const FLOW_SELECT: &str = "SELECT f.id, f.name, f.on_version, f.created_at, f.updated_at,
    (SELECT MAX(version) FROM flow_versions v WHERE v.flow_id = f.id) FROM flow_flows f";

type FlowRow = (String, String, Option<i64>, i64, i64, i64);

fn flow_row(r: &Row) -> rusqlite::Result<FlowRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
    ))
}

fn flow_record(row: FlowRow) -> Result<FlowRecord> {
    let (id, name, on_version, created_at, updated_at, version) = row;
    Ok(FlowRecord {
        id: parse_id(&id)?,
        name,
        on_version,
        version,
        created_at,
        updated_at,
    })
}

/// One flow, or `None`.
pub fn get_flow(conn: &Connection, id: Id) -> Result<Option<FlowRecord>> {
    conn.query_row(
        &format!("{FLOW_SELECT} WHERE f.id = ?1"),
        [id.to_string()],
        flow_row,
    )
    .optional()?
    .map(flow_record)
    .transpose()
}

/// Every flow, most recently changed first.
pub fn list_flows(conn: &Connection) -> Result<Vec<FlowRecord>> {
    let mut st = conn.prepare(&format!("{FLOW_SELECT} ORDER BY f.updated_at DESC, f.id"))?;
    let rows = st.query_map([], flow_row)?;
    rows.map(|r| flow_record(r?)).collect()
}

/// One version of a flow, or `None`.
pub fn get_version(conn: &Connection, flow_id: Id, version: i64) -> Result<Option<VersionRecord>> {
    let row = conn
        .query_row(
            "SELECT graph, made_by, summary, created_at FROM flow_versions
             WHERE flow_id = ?1 AND version = ?2",
            params![flow_id.to_string(), version],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?;
    row.map(|(graph, made_by, summary, created_at)| {
        Ok(VersionRecord {
            version,
            flow: serde_json::from_str(&graph)
                .map_err(|e| StoreError::Damaged(format!("version {version}: {e}")))?,
            made_by: MadeBy::parse(&made_by)?,
            summary,
            created_at,
        })
    })
    .transpose()
}

/// Turns a flow on for `version`, which the person has just reviewed (§4.6; the caller shows
/// the review). Only the newest version can be turned on.
pub fn turn_on(conn: &Connection, flow_id: Id, version: i64) -> Result<()> {
    let n = conn.execute(
        "UPDATE flow_flows SET on_version = ?2, updated_at = ?3 WHERE id = ?1
         AND ?2 = (SELECT MAX(version) FROM flow_versions WHERE flow_id = ?1)",
        params![flow_id.to_string(), version, dn_store::now_ms()],
    )?;
    if n == 0 {
        return Err(match get_flow(conn, flow_id)? {
            None => StoreError::NoFlow(flow_id),
            Some(_) => StoreError::NotNewest(flow_id, version),
        });
    }
    Ok(())
}

/// Turns a flow off.
pub fn turn_off(conn: &Connection, flow_id: Id) -> Result<()> {
    let n = conn.execute(
        "UPDATE flow_flows SET on_version = NULL, updated_at = ?2 WHERE id = ?1",
        params![flow_id.to_string(), dn_store::now_ms()],
    )?;
    if n == 0 {
        return Err(StoreError::NoFlow(flow_id));
    }
    Ok(())
}

/// Whether a run can't take writes: it is missing or has ended. `None` while it runs.
fn run_problem(conn: &Connection, run_id: Id) -> Result<Option<StoreError>> {
    let outcome: Option<String> = conn
        .query_row(
            "SELECT outcome FROM flow_runs WHERE id = ?1",
            [run_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match outcome.as_deref() {
        None => Some(StoreError::NoRun(run_id)),
        Some("running") => None,
        Some(_) => Some(StoreError::RunEnded(run_id)),
    })
}

/// Deletes a flow with its versions and runs.
pub fn delete_flow(conn: &Connection, flow_id: Id) -> Result<()> {
    let n = conn.execute(
        "DELETE FROM flow_flows WHERE id = ?1",
        [flow_id.to_string()],
    )?;
    if n == 0 {
        return Err(StoreError::NoFlow(flow_id));
    }
    Ok(())
}

/// Records the start of a run of one version.
pub fn start_run(
    conn: &Connection,
    flow_id: Id,
    version: i64,
    started_by: StartedBy,
    scheduled_at: Option<i64>,
) -> Result<Id> {
    let id = Id::new();
    conn.execute(
        "INSERT INTO flow_runs (id, flow_id, version, started_by, scheduled_at, started_at, outcome)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running')",
        params![
            id.to_string(),
            flow_id.to_string(),
            version,
            started_by.as_str(),
            scheduled_at,
            dn_store::now_ms()
        ],
    )
    .map_err(|e| {
        if missing_parent(&e) {
            StoreError::NoVersion(flow_id, version)
        } else {
            e.into()
        }
    })?;
    Ok(id)
}

/// Records a step's state in a run: its start, or its end with a short summary or an error.
/// A step that has ended, or a run that has ended, is never changed again.
pub fn record_step(
    conn: &Connection,
    run_id: Id,
    step_id: &str,
    state: StepState,
    summary: Option<&str>,
    error: Option<&str>,
) -> Result<()> {
    too_long(summary)?;
    too_long(error)?;
    // The step is one of the run's version, which also bounds its id.
    let no_step = || StoreError::NoStep(run_id, step_id.chars().take(crate::MAX_ID_LEN).collect());
    if step_id.len() > crate::MAX_ID_LEN {
        return Err(no_step());
    }
    let graph: Option<String> = conn
        .query_row(
            "SELECT v.graph FROM flow_runs r JOIN flow_versions v
             ON v.flow_id = r.flow_id AND v.version = r.version WHERE r.id = ?1",
            [run_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(graph) = graph else {
        return Err(StoreError::NoRun(run_id));
    };
    let flow: Flow = serde_json::from_str(&graph)
        .map_err(|e| StoreError::Damaged(format!("run {run_id}: {e}")))?;
    if !flow.steps.iter().any(|s| s.id == step_id) {
        return Err(no_step());
    }
    let now = dn_store::now_ms();
    let ended = (state != StepState::Running).then_some(now);
    let n = conn.execute(
        "INSERT INTO flow_run_steps (run_id, step_id, state, started_at, ended_at, summary, error)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7
         WHERE EXISTS (SELECT 1 FROM flow_runs WHERE id = ?1 AND outcome = 'running')
         ON CONFLICT (run_id, step_id) DO UPDATE SET
            state = excluded.state, ended_at = excluded.ended_at,
            summary = excluded.summary, error = excluded.error
         WHERE flow_run_steps.state = 'running'",
        params![
            run_id.to_string(),
            step_id,
            state.as_str(),
            now,
            ended,
            summary,
            error
        ],
    )?;
    if n == 0 {
        // The run takes writes, so the step is the one that has ended.
        return Err(run_problem(conn, run_id)?
            .unwrap_or_else(|| StoreError::StepEnded(run_id, step_id.to_owned())));
    }
    Ok(())
}

/// Records how a run ended. A run that has ended is never changed again.
pub fn finish_run(
    conn: &Connection,
    run_id: Id,
    outcome: Outcome,
    reason: Option<&str>,
) -> Result<()> {
    too_long(reason)?;
    let n = conn.execute(
        "UPDATE flow_runs SET outcome = ?2, reason = ?3, ended_at = ?4
         WHERE id = ?1 AND outcome = 'running'",
        params![
            run_id.to_string(),
            outcome.as_str(),
            reason,
            dn_store::now_ms()
        ],
    )?;
    if n == 0 {
        return Err(run_problem(conn, run_id)?
            .unwrap_or_else(|| StoreError::Damaged(format!("run {run_id} took no write"))));
    }
    Ok(())
}

/// A flow's runs, newest first, at most `limit` (and never more than [`MAX_LIST_RUNS`]).
pub fn list_runs(conn: &Connection, flow_id: Id, limit: u32) -> Result<Vec<RunRecord>> {
    let mut st = conn.prepare(
        "SELECT id, flow_id, version, started_by, scheduled_at, started_at, ended_at, outcome, reason
         FROM flow_runs WHERE flow_id = ?1 ORDER BY started_at DESC, id DESC LIMIT ?2",
    )?;
    let limit = limit.min(MAX_LIST_RUNS);
    let rows = st.query_map(params![flow_id.to_string(), limit], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<i64>>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, Option<i64>>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, Option<String>>(8)?,
        ))
    })?;
    rows.map(|r| {
        let (id, flow, version, by, scheduled_at, started_at, ended_at, outcome, reason) = r?;
        Ok(RunRecord {
            id: parse_id(&id)?,
            flow_id: parse_id(&flow)?,
            version,
            started_by: StartedBy::parse(&by)?,
            scheduled_at,
            started_at,
            ended_at,
            outcome: Outcome::parse(&outcome)?,
            reason,
        })
    })
    .collect()
}

/// A run's steps, in the order they started.
pub fn run_steps(conn: &Connection, run_id: Id) -> Result<Vec<RunStepRecord>> {
    let mut st = conn.prepare(
        "SELECT step_id, state, started_at, ended_at, summary, error FROM flow_run_steps
         WHERE run_id = ?1 ORDER BY started_at, step_id",
    )?;
    let rows = st.query_map([run_id.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<i64>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    rows.map(|r| {
        let (step_id, state, started_at, ended_at, summary, error) = r?;
        Ok(RunStepRecord {
            step_id,
            state: StepState::parse(&state)?,
            started_at,
            ended_at,
            summary,
            error,
        })
    })
    .collect()
}
