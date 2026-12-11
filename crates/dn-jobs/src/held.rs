//! The held-approvals queue (ADR-0013 §2, ADR-0014 §6).
//!
//! A job's tool call that isn't set to "run without asking" is **held**: stored with the
//! add-on, the job and its exact arguments, and shown on whichever device the user picks up.
//!
//! - **Never approved by itself.** Only [`answer`] moves a call out of `held`, and only
//!   with an answer the host's [`AnswerVerifier`] accepts. On a Node, that's a signature
//!   from a current member of the device group.
//! - **The answer names the exact arguments** (SHA-256 of the stored argument text), so an
//!   answer can't approve a different call.
//! - **It applies once.** `held → approved` happens once, and [`take_approved`] hands an
//!   approved call to the runner once. A replayed or second answer finds nothing held.
//! - **Expiry is a refusal, never a run.** A call past its expiry becomes `expired`
//!   ("expired, not run"), and a late answer is refused.
//! - **"Delete all" empties it** ([`delete_all`]).
//! - **An add-on can take back its own call while it is held** (ADR-0013 §9.2):
//!   [`withdraw`] makes it `withdrawn`, and [`replace`] makes it `replaced` and holds a new
//!   call for the same tool, linked to it. Only calls the add-on put in the queue, only
//!   while held: the held-to-answered step happens once, so an answer and a withdrawal
//!   can't both win. An answer to a withdrawn or replaced call is refused
//!   ([`JobsError::Withdrawn`]).

use crate::{JobKey, JobsError, Result, parse_id, parse_plugin};
use dn_core::Id;
use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub(crate) const MIGRATION: &str = "
CREATE TABLE held_approvals (
    id               TEXT    PRIMARY KEY NOT NULL,
    plugin_id        TEXT    NOT NULL,
    job_id           TEXT    NOT NULL,
    run_id           TEXT    NOT NULL,
    tool             TEXT    NOT NULL,
    -- The arguments exactly as they will run, and the SHA-256 (hex) of that text.
    arguments        TEXT    NOT NULL,
    arguments_sha256 TEXT    NOT NULL,
    summary          TEXT    NOT NULL,
    created_at       INTEGER NOT NULL,
    expires_at       INTEGER,
    state            TEXT    NOT NULL CHECK (state IN
        ('held', 'approved', 'denied', 'dismissed', 'expired', 'running', 'ran', 'failed')),
    answered_by      TEXT,
    answered_at      INTEGER,
    signature        BLOB,
    error            TEXT
);
CREATE INDEX held_approvals_state ON held_approvals (state, created_at);
";

/// ADR-0013 §9.2: the `withdrawn` and `replaced` states, and `replaces`, the call a
/// replacement replaces. SQLite can't change a CHECK, so the table is rebuilt.
pub(crate) const MIGRATION_WITHDRAW: &str = "
CREATE TABLE held_approvals_v2 (
    id               TEXT    PRIMARY KEY NOT NULL,
    plugin_id        TEXT    NOT NULL,
    job_id           TEXT    NOT NULL,
    run_id           TEXT    NOT NULL,
    tool             TEXT    NOT NULL,
    arguments        TEXT    NOT NULL,
    arguments_sha256 TEXT    NOT NULL,
    summary          TEXT    NOT NULL,
    created_at       INTEGER NOT NULL,
    expires_at       INTEGER,
    state            TEXT    NOT NULL CHECK (state IN
        ('held', 'approved', 'denied', 'dismissed', 'expired', 'running', 'ran', 'failed',
         'withdrawn', 'replaced')),
    answered_by      TEXT,
    answered_at      INTEGER,
    signature        BLOB,
    error            TEXT,
    replaces         TEXT
);
INSERT INTO held_approvals_v2 (id, plugin_id, job_id, run_id, tool, arguments,
    arguments_sha256, summary, created_at, expires_at, state, answered_by, answered_at,
    signature, error)
SELECT id, plugin_id, job_id, run_id, tool, arguments, arguments_sha256, summary,
    created_at, expires_at, state, answered_by, answered_at, signature, error
FROM held_approvals;
DROP TABLE held_approvals;
ALTER TABLE held_approvals_v2 RENAME TO held_approvals;
CREATE INDEX held_approvals_state ON held_approvals (state, created_at);
CREATE INDEX held_approvals_replaces ON held_approvals (replaces);
";

/// ADR-0022 §2: a held call inherits the origins of the run that queued it, so expiry and
/// revocation reach it ([`remove_by_origin`]).
pub(crate) const MIGRATION_ORIGINS: &str = "ALTER TABLE held_approvals ADD COLUMN origins TEXT;";

/// Where a held call is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldState {
    Held,
    Approved,
    Denied,
    Dismissed,
    /// "Expired, not run."
    Expired,
    Running,
    Ran,
    Failed,
    /// Taken back by its add-on; never runs.
    Withdrawn,
    /// Taken back by its add-on for a newer version, which replaces it; never runs.
    Replaced,
}

impl HeldState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Dismissed => "dismissed",
            Self::Expired => "expired",
            Self::Running => "running",
            Self::Ran => "ran",
            Self::Failed => "failed",
            Self::Withdrawn => "withdrawn",
            Self::Replaced => "replaced",
        }
    }

    fn parse(text: &str) -> Result<Self> {
        Ok(match text {
            "held" => Self::Held,
            "approved" => Self::Approved,
            "denied" => Self::Denied,
            "dismissed" => Self::Dismissed,
            "expired" => Self::Expired,
            "running" => Self::Running,
            "ran" => Self::Ran,
            "failed" => Self::Failed,
            "withdrawn" => Self::Withdrawn,
            "replaced" => Self::Replaced,
            other => return Err(JobsError::Damaged(format!("held state `{other}`"))),
        })
    }
}

/// A held call, as every device shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HeldApproval {
    pub id: Id,
    pub job: JobKey,
    pub run: Id,
    /// The capability id, e.g. `plugin.brief.send_mail`.
    pub tool: String,
    /// The exact arguments, as stored text (JSON).
    pub arguments: String,
    pub arguments_sha256: String,
    /// What the call does, in plain words (shown as plain text, never markup).
    pub summary: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub state: HeldState,
    pub answered_by: Option<String>,
    pub answered_at: Option<i64>,
    pub error: Option<String>,
    /// The call this one replaces (ADR-0013 §9.2): the review shows what changed.
    pub replaces: Option<Id>,
    /// Where its arguments' content came from (ADR-0022): the run's origins.
    pub origins: Origins,
}

/// A call to hold.
#[derive(Clone, Debug)]
pub struct HoldRequest {
    pub job: JobKey,
    pub run: Id,
    pub tool: String,
    pub arguments: serde_json::Value,
    pub summary: String,
}

/// An answer from a device.
#[derive(Clone, Debug)]
pub struct Answer {
    pub approval: Id,
    pub approve: bool,
    /// SHA-256 (hex) of the arguments the device showed.
    pub arguments_sha256: String,
    /// Who answered, as the host names devices (a device id; see [`AnswerVerifier`]).
    pub answered_by: String,
    /// Signature over [`answer_message`], when the host requires one.
    pub signature: Option<Vec<u8>>,
}

/// The exact bytes a device signs to answer a held call: the call, the tool, the
/// decision and the SHA-256 of the arguments it showed.
pub fn answer_message(approval: Id, tool: &str, approve: bool, arguments_sha256: &str) -> Vec<u8> {
    format!(
        "dn-held-answer v1\n{approval}\n{tool}\n{}\n{arguments_sha256}",
        if approve { "approve" } else { "deny" }
    )
    .into_bytes()
}

/// Decides whether an answer really comes from someone allowed to answer.
///
/// - A Node checks the signature against the device group, refusing removed devices.
/// - The desktop app with no Node accepts answers from its own window only.
pub trait AnswerVerifier {
    fn verify(
        &self,
        answered_by: &str,
        message: &[u8],
        signature: Option<&[u8]>,
    ) -> std::result::Result<(), String>;
}

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

const COLUMNS: &str = "id, plugin_id, job_id, run_id, tool, arguments, arguments_sha256, summary,
                       created_at, expires_at, state, answered_by, answered_at, error, replaces,
                       origins";

/// The columns as stored; [`RawRow::parse`] checks them.
struct RawRow {
    id: String,
    plugin: String,
    job: String,
    run: String,
    tool: String,
    arguments: String,
    arguments_sha256: String,
    summary: String,
    created_at: i64,
    expires_at: Option<i64>,
    state: String,
    answered_by: Option<String>,
    answered_at: Option<i64>,
    error: Option<String>,
    replaces: Option<String>,
    origins: Option<String>,
}

fn from_row(r: &Row<'_>) -> rusqlite::Result<RawRow> {
    Ok(RawRow {
        id: r.get(0)?,
        plugin: r.get(1)?,
        job: r.get(2)?,
        run: r.get(3)?,
        tool: r.get(4)?,
        arguments: r.get(5)?,
        arguments_sha256: r.get(6)?,
        summary: r.get(7)?,
        created_at: r.get(8)?,
        expires_at: r.get(9)?,
        state: r.get(10)?,
        answered_by: r.get(11)?,
        answered_at: r.get(12)?,
        error: r.get(13)?,
        replaces: r.get(14)?,
        origins: r.get(15)?,
    })
}

impl RawRow {
    fn parse(self) -> Result<HeldApproval> {
        Ok(HeldApproval {
            id: parse_id(&self.id)?,
            job: JobKey::new(parse_plugin(&self.plugin)?, self.job),
            run: parse_id(&self.run)?,
            tool: self.tool,
            arguments: self.arguments,
            arguments_sha256: self.arguments_sha256,
            summary: self.summary,
            created_at: self.created_at,
            expires_at: self.expires_at,
            state: HeldState::parse(&self.state)?,
            answered_by: self.answered_by,
            answered_at: self.answered_at,
            error: self.error,
            replaces: self.replaces.as_deref().map(parse_id).transpose()?,
            origins: Origins::from_json(self.origins.as_deref())
                .map_err(|e| JobsError::Damaged(e.to_string()))?,
        })
    }
}

/// Holds a call. `expires_at` is the user's choice; `None` means it waits until answered
/// or dismissed.
pub fn hold(
    conn: &Connection,
    request: &HoldRequest,
    expires_at: Option<i64>,
    now: i64,
) -> Result<HeldApproval> {
    hold_tagged(conn, request, &Origins::new(), expires_at, now)
}

/// [`hold`] for a call queued by a run that read content with `origins` (ADR-0022 §2):
/// the call keeps them, in the same write. The caller checks first that none of them is
/// a revoked generation (`dn_store::retention::check_writable`).
pub fn hold_tagged(
    conn: &Connection,
    request: &HoldRequest,
    origins: &Origins,
    expires_at: Option<i64>,
    now: i64,
) -> Result<HeldApproval> {
    let id = Id::new();
    let arguments =
        serde_json::to_string(&request.arguments).map_err(|e| JobsError::Damaged(e.to_string()))?;
    conn.execute(
        "INSERT INTO held_approvals (id, plugin_id, job_id, run_id, tool, arguments,
                                     arguments_sha256, summary, created_at, expires_at, state,
                                     origins)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'held', ?11)",
        params![
            id.to_string(),
            request.job.plugin.as_str(),
            request.job.job,
            request.run.to_string(),
            request.tool,
            arguments,
            sha256_hex(&arguments),
            request.summary,
            now,
            expires_at,
            origins.to_json()
        ],
    )?;
    get(conn, id)
}

pub fn get(conn: &Connection, id: Id) -> Result<HeldApproval> {
    conn.query_row(
        &format!("SELECT {COLUMNS} FROM held_approvals WHERE id = ?1"),
        [id.to_string()],
        from_row,
    )
    .optional()?
    .ok_or(JobsError::UnknownApproval)?
    .parse()
}

/// Marks every held call past its expiry as `expired` ("expired, not run").
pub fn expire_due(conn: &Connection, now: i64) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE held_approvals SET state = 'expired'
         WHERE state = 'held' AND expires_at IS NOT NULL AND expires_at <= ?1",
        params![now],
    )?)
}

/// The calls waiting for an answer, oldest first. Expired ones are moved out first.
pub fn waiting(conn: &Connection, now: i64) -> Result<Vec<HeldApproval>> {
    expire_due(conn, now)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM held_approvals WHERE state = 'held' ORDER BY created_at, id"
    ))?;
    let rows = stmt.query_map([], from_row)?;
    rows.map(|row| row?.parse()).collect()
}

/// Applies an answer once. Refuses an expired, already settled or unknown call, an answer
/// for other arguments, and anything the verifier doesn't accept.
pub fn answer(
    conn: &Connection,
    verifier: &dyn AnswerVerifier,
    answer: &Answer,
    now: i64,
) -> Result<HeldState> {
    let tx = conn.unchecked_transaction()?;
    let current = get(&tx, answer.approval)?;
    if let Err(e) = check_open(&tx, &current, now) {
        if matches!(e, JobsError::Expired) {
            // The expiry itself is kept.
            tx.commit()?;
        }
        return Err(e);
    }
    if answer.arguments_sha256 != current.arguments_sha256 {
        return Err(JobsError::ArgumentsChanged);
    }
    let message = answer_message(
        answer.approval,
        &current.tool,
        answer.approve,
        &answer.arguments_sha256,
    );
    verifier
        .verify(&answer.answered_by, &message, answer.signature.as_deref())
        .map_err(JobsError::BadAnswer)?;
    let state = mark(
        &tx,
        answer.approval,
        answer.approve,
        &answer.answered_by,
        answer.signature.as_deref(),
        now,
    )?;
    tx.commit()?;
    Ok(state)
}

/// Applies an answer whose signature the caller checked already, inside the transaction the
/// caller holds (the Node's `dn_sync::signed::apply` does: the nonce, the
/// signer's membership and this write are one commit, so a call is answered once whichever
/// answers race). `matches` is given the held call and says whether the answer covers
/// exactly it ([`JobsError::ArgumentsChanged`] if not). Opens no transaction and commits
/// nothing: on an error the caller rolls back, an expiry included (it is found again).
pub fn answer_checked(
    conn: &Connection,
    approval: &str,
    approve: bool,
    matches: impl FnOnce(&HeldApproval) -> bool,
    answered_by: &str,
    signature: Option<&[u8]>,
    now: i64,
) -> Result<HeldState> {
    let approval = parse_id(approval).map_err(|_| JobsError::UnknownApproval)?;
    let current = get(conn, approval)?;
    check_open(conn, &current, now)?;
    if !matches(&current) {
        return Err(JobsError::ArgumentsChanged);
    }
    mark(conn, approval, approve, answered_by, signature, now)
}

/// Whether `current` can still be answered at `now`; the error says why not.
fn check_open(conn: &Connection, current: &HeldApproval, now: i64) -> Result<()> {
    if current.state == HeldState::Held && current.expires_at.is_some_and(|e| e <= now) {
        expire_due(conn, now)?;
        return Err(JobsError::Expired);
    }
    match current.state {
        HeldState::Held => Ok(()),
        HeldState::Expired => Err(JobsError::Expired),
        HeldState::Withdrawn => Err(JobsError::Withdrawn { replaced_by: None }),
        HeldState::Replaced => Err(JobsError::Withdrawn {
            replaced_by: replacement_of(conn, current.id)?,
        }),
        _ => Err(JobsError::NotHeld),
    }
}

/// Moves a held call to approved or denied, once.
fn mark(
    conn: &Connection,
    approval: Id,
    approve: bool,
    answered_by: &str,
    signature: Option<&[u8]>,
    now: i64,
) -> Result<HeldState> {
    let state = if approve {
        HeldState::Approved
    } else {
        HeldState::Denied
    };
    let changed = conn.execute(
        "UPDATE held_approvals SET state = ?2, answered_by = ?3, answered_at = ?4, signature = ?5
         WHERE id = ?1 AND state = 'held'",
        params![
            approval.to_string(),
            state.as_str(),
            answered_by,
            now,
            signature
        ],
    )?;
    if changed != 1 {
        return Err(JobsError::NotHeld);
    }
    Ok(state)
}

/// The call that replaced `id`, if any.
fn replacement_of(conn: &Connection, id: Id) -> Result<Option<Id>> {
    conn.query_row(
        "SELECT id FROM held_approvals WHERE replaces = ?1",
        [id.to_string()],
        |r| r.get::<_, String>(0),
    )
    .optional()?
    .map(|s| parse_id(&s))
    .transpose()
}

/// The calls `plugin` put in the queue that still wait for an answer, oldest first
/// (ADR-0013 §9.2). Expired ones are moved out first.
pub fn waiting_for(
    conn: &Connection,
    plugin: &dn_plugin_api::PluginId,
    now: i64,
) -> Result<Vec<HeldApproval>> {
    expire_due(conn, now)?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM held_approvals WHERE state = 'held' AND plugin_id = ?1
         ORDER BY created_at, id"
    ))?;
    let rows = stmt.query_map([plugin.as_str()], from_row)?;
    rows.map(|row| row?.parse()).collect()
}

/// A held call of `plugin`'s, still held. Another add-on's call reads as unknown, so an
/// add-on can't learn about calls it didn't make.
fn held_of(
    conn: &Connection,
    plugin: &dn_plugin_api::PluginId,
    id: Id,
    now: i64,
) -> Result<HeldApproval> {
    let call = get(conn, id)?;
    if &call.job.plugin != plugin {
        return Err(JobsError::UnknownApproval);
    }
    if call.state == HeldState::Held && call.expires_at.is_some_and(|e| e <= now) {
        return Err(JobsError::Expired);
    }
    match call.state {
        HeldState::Held => Ok(call),
        HeldState::Expired => Err(JobsError::Expired),
        HeldState::Withdrawn => Err(JobsError::Withdrawn { replaced_by: None }),
        HeldState::Replaced => Err(JobsError::Withdrawn {
            replaced_by: replacement_of(conn, id)?,
        }),
        _ => Err(JobsError::NotHeld),
    }
}

/// `plugin` takes back its held call `id`: it becomes `withdrawn` and never runs. Only
/// while held: an approved, running or finished call is refused ([`JobsError::NotHeld`]).
pub fn withdraw(
    conn: &Connection,
    plugin: &dn_plugin_api::PluginId,
    id: Id,
    now: i64,
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    held_of(&tx, plugin, id, now)?;
    let changed = tx.execute(
        "UPDATE held_approvals SET state = 'withdrawn' WHERE id = ?1 AND state = 'held'",
        [id.to_string()],
    )?;
    if changed != 1 {
        return Err(JobsError::NotHeld);
    }
    tx.commit()?;
    Ok(())
}

/// `plugin` replaces its held call `id` with the same call and new `arguments`, in one
/// transaction: the old call becomes `replaced` and the new one is held, linked to it
/// ([`HeldApproval::replaces`]), with the same tool, job, run, summary and expiry. Only
/// while held. Returns the new call.
pub fn replace(
    conn: &Connection,
    plugin: &dn_plugin_api::PluginId,
    id: Id,
    arguments: &serde_json::Value,
    now: i64,
) -> Result<HeldApproval> {
    replace_tagged(conn, plugin, id, arguments, &Origins::new(), now)
}

/// [`replace`] by a run that read content with `origins`: the new call keeps the old
/// one's origins and these.
pub fn replace_tagged(
    conn: &Connection,
    plugin: &dn_plugin_api::PluginId,
    id: Id,
    arguments: &serde_json::Value,
    origins: &Origins,
    now: i64,
) -> Result<HeldApproval> {
    // A savepoint, so it also runs inside a caller's transaction (the host checks the
    // add-on's grant in the same one).
    conn.execute_batch("SAVEPOINT held_replace")?;
    let r = replace_in(conn, plugin, id, arguments, origins, now);
    let end = if r.is_ok() {
        "RELEASE held_replace"
    } else {
        "ROLLBACK TO held_replace; RELEASE held_replace"
    };
    conn.execute_batch(end)?;
    r
}

fn replace_in(
    tx: &Connection,
    plugin: &dn_plugin_api::PluginId,
    id: Id,
    arguments: &serde_json::Value,
    origins: &Origins,
    now: i64,
) -> Result<HeldApproval> {
    let old = held_of(tx, plugin, id, now)?;
    let changed = tx.execute(
        "UPDATE held_approvals SET state = 'replaced' WHERE id = ?1 AND state = 'held'",
        [id.to_string()],
    )?;
    if changed != 1 {
        return Err(JobsError::NotHeld);
    }
    let new_id = Id::new();
    let text = serde_json::to_string(arguments).map_err(|e| JobsError::Damaged(e.to_string()))?;
    tx.execute(
        "INSERT INTO held_approvals (id, plugin_id, job_id, run_id, tool, arguments,
                                     arguments_sha256, summary, created_at, expires_at, state,
                                     replaces, origins)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'held', ?11, ?12)",
        params![
            new_id.to_string(),
            old.job.plugin.as_str(),
            old.job.job,
            old.run.to_string(),
            old.tool,
            text,
            sha256_hex(&text),
            old.summary,
            now,
            old.expires_at,
            id.to_string(),
            old.origins.union(origins).to_json()
        ],
    )?;
    get(tx, new_id)
}

/// The user dismissed a held call: it won't run.
pub fn dismiss(conn: &Connection, id: Id) -> Result<()> {
    let changed = conn.execute(
        "UPDATE held_approvals SET state = 'dismissed' WHERE id = ?1 AND state = 'held'",
        [id.to_string()],
    )?;
    if changed == 1 {
        Ok(())
    } else {
        get(conn, id).and(Err(JobsError::NotHeld))
    }
}

/// An approved call, handed to the runner once by [`take_approved`].
///
/// Only [`take_approved`] makes one, after a person's answer passed the host's
/// [`AnswerVerifier`] and the call moved `approved → running` (once). It isn't `Clone`.
/// The executor turns it into the one-time approval token that a tool which always needs a
/// fresh approval (ADR-0013 §9.4) runs with (`dn_tools::Executor::approval_for_held`).
#[derive(Debug, PartialEq, Eq)]
pub struct Approved {
    call: HeldApproval,
}

impl Approved {
    /// The call as stored.
    pub fn call(&self) -> &HeldApproval {
        &self.call
    }

    /// The call as stored, giving up the proof.
    pub fn into_call(self) -> HeldApproval {
        self.call
    }
}

impl std::ops::Deref for Approved {
    type Target = HeldApproval;

    fn deref(&self) -> &HeldApproval {
        &self.call
    }
}

/// Hands an approved call to the runner, once. A second call gets [`JobsError::NotApproved`].
/// Nothing is handed out while jobs are paused or the job is off or removed; the call
/// stays approved until then. A call whose time ran out before it was taken (say, after a
/// pause) becomes `expired` and is not run: [`JobsError::Expired`].
pub fn take_approved(conn: &Connection, id: Id, now: i64) -> Result<Approved> {
    let call = get(conn, id)?;
    if call.state != HeldState::Approved {
        return Err(JobsError::NotApproved);
    }
    if call.expires_at.is_some_and(|e| e <= now) {
        conn.execute(
            "UPDATE held_approvals SET state = 'expired' WHERE id = ?1 AND state = 'approved'",
            [id.to_string()],
        )?;
        return Err(JobsError::Expired);
    }
    if crate::store::paused(conn)? {
        return Err(JobsError::Paused);
    }
    if !crate::store::job_state(conn, &call.job)?.enabled {
        return Err(JobsError::JobOff);
    }
    let changed = conn.execute(
        "UPDATE held_approvals SET state = 'running' WHERE id = ?1 AND state = 'approved'",
        [id.to_string()],
    )?;
    if changed != 1 {
        return get(conn, id).and(Err(JobsError::NotApproved));
    }
    Ok(Approved {
        call: get(conn, id)?,
    })
}

/// Records how an approved call went.
pub fn finish(conn: &Connection, id: Id, result: std::result::Result<(), String>) -> Result<()> {
    let (state, error) = match result {
        Ok(()) => (HeldState::Ran, None),
        Err(e) => (HeldState::Failed, Some(e)),
    };
    let changed = conn.execute(
        "UPDATE held_approvals SET state = ?2, error = ?3 WHERE id = ?1 AND state = 'running'",
        params![id.to_string(), state.as_str(), error],
    )?;
    if changed != 1 {
        return Err(JobsError::NotApproved);
    }
    Ok(())
}

/// At start: calls left `running` by a crash are marked `failed` ("interrupted"). They
/// are never run again.
pub fn recover(conn: &Connection) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE held_approvals SET state = 'failed', error = 'interrupted'
         WHERE state = 'running'",
        [],
    )?)
}

/// Deletes one add-on's held calls.
/// Removes held calls whose content `removal` applies to (ADR-0022 §3): they're deleted,
/// whatever their state, so a call of a revoked or expired origin never runs. One that is
/// running now keeps its row (the runner finishes it) with its arguments and summary
/// replaced by the removal's marker. Idempotent. Returns how many rows changed.
pub fn remove_by_origin(conn: &Connection, removal: &Removal) -> rusqlite::Result<usize> {
    let rows: Vec<(String, String, Option<String>)> = conn
        .prepare(
            "SELECT id, state, origins FROM held_approvals WHERE origins IS NOT NULL AND EXISTS \
             (SELECT 1 FROM json_each(held_approvals.origins) WHERE json_each.key = ?1)",
        )?
        .query_map([removal.origin().as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let marker = serde_json::Value::from(removal.marker()).to_string();
    let mut changed = 0;
    for (id, state, stored) in rows {
        let o = Origins::from_json(stored.as_deref()).map_err(sql)?;
        if !o.matches(removal) {
            continue;
        }
        changed += if state == HeldState::Running.as_str() {
            conn.execute(
                "UPDATE held_approvals SET arguments = ?2, arguments_sha256 = ?3, summary = ?4, \
                 origins = NULL WHERE id = ?1",
                params![id, marker, sha256_hex(&marker), removal.marker()],
            )?
        } else {
            conn.execute("DELETE FROM held_approvals WHERE id = ?1", [id])?
        };
    }
    Ok(changed)
}

/// Removes `plugin`'s held calls holding content of `origin`, of any generation and time
/// (ADR-0022 Amendment A: its grant for that origin was taken away). Like
/// [`remove_by_origin`], a running one keeps its row without its content.
pub fn remove_plugin_origin(
    conn: &Connection,
    plugin: &dn_plugin_api::PluginId,
    origin: &OriginId,
) -> rusqlite::Result<usize> {
    let ids: Vec<(String, String)> = conn
        .prepare(
            "SELECT id, state FROM held_approvals WHERE plugin_id = ?1 AND origins IS NOT NULL \
             AND EXISTS (SELECT 1 FROM json_each(held_approvals.origins) WHERE json_each.key = ?2)",
        )?
        .query_map(params![plugin.as_str(), origin.as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let marker = "Removed: this add-on may no longer read where this came from.";
    let marker_json = serde_json::Value::from(marker).to_string();
    let mut changed = 0;
    for (id, state) in ids {
        changed += if state == HeldState::Running.as_str() {
            conn.execute(
                "UPDATE held_approvals SET arguments = ?2, arguments_sha256 = ?3, summary = ?4, \
                 origins = NULL WHERE id = ?1",
                params![id, marker_json, sha256_hex(&marker_json), marker],
            )?
        } else {
            conn.execute("DELETE FROM held_approvals WHERE id = ?1", [id])?
        };
    }
    Ok(changed)
}

/// Origins in the held calls, with their oldest time and lowest generation.
pub fn origins_present(conn: &Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>> {
    let mut all = Origins::new();
    let mut stmt = conn.prepare("SELECT origins FROM held_approvals WHERE origins IS NOT NULL")?;
    for stored in stmt.query_map([], |r| r.get::<_, String>(0))? {
        all = all.union(&Origins::from_json(Some(&stored?)).map_err(sql)?);
    }
    Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
}

fn sql(e: impl std::fmt::Display) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(e.to_string().into())
}

pub fn delete_plugin(conn: &Connection, plugin: &dn_plugin_api::PluginId) -> Result<()> {
    conn.execute(
        "DELETE FROM held_approvals WHERE plugin_id = ?1",
        [plugin.as_str()],
    )?;
    Ok(())
}

/// "Delete all local data": the whole queue.
pub fn delete_all(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM held_approvals", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{db, key};

    /// Accepts answers signed "ok:<device>" by the devices it lists.
    struct Devices(&'static [&'static str]);
    impl AnswerVerifier for Devices {
        fn verify(
            &self,
            by: &str,
            message: &[u8],
            signature: Option<&[u8]>,
        ) -> std::result::Result<(), String> {
            if !self.0.contains(&by) {
                return Err(format!("{by} isn't a paired device"));
            }
            let mut want = format!("ok:{by}:").into_bytes();
            want.extend_from_slice(message);
            (signature == Some(want.as_slice()))
                .then_some(())
                .ok_or_else(|| "bad signature".into())
        }
    }

    const TOOL: &str = "plugin.brief.send_mail";

    fn sign(by: &str, approval: Id, approve: bool, sha: &str) -> Vec<u8> {
        let mut sig = format!("ok:{by}:").into_bytes();
        sig.extend_from_slice(&answer_message(approval, TOOL, approve, sha));
        sig
    }

    fn request() -> HoldRequest {
        HoldRequest {
            job: key("daily"),
            run: Id::new(),
            tool: "plugin.brief.send_mail".into(),
            arguments: serde_json::json!({"to": "team@example.com", "subject": "Brief"}),
            summary: "Send the morning brief to team@example.com".into(),
        }
    }

    fn answer_for(h: &HeldApproval, by: &str, approve: bool) -> Answer {
        Answer {
            approval: h.id,
            approve,
            arguments_sha256: h.arguments_sha256.clone(),
            answered_by: by.into(),
            signature: Some(sign(by, h.id, approve, &h.arguments_sha256)),
        }
    }

    const PHONE: Devices = Devices(&["phone", "laptop"]);

    #[test]
    fn a_held_call_waits_and_is_never_approved_by_itself() {
        let conn = db();
        let h = hold(&conn, &request(), None, 100).unwrap();
        assert_eq!(h.state, HeldState::Held);
        assert_eq!(
            waiting(&conn, 1_000_000).unwrap().len(),
            1,
            "no expiry, no timeout"
        );
        assert!(matches!(
            take_approved(&conn, h.id, 200),
            Err(JobsError::NotApproved)
        ));
    }

    #[test]
    fn an_approved_call_that_ran_out_of_time_before_it_was_taken_doesnt_run() {
        let conn = db();
        crate::store::set_enabled(&conn, &key("daily"), true, 1).unwrap();
        let h = hold(&conn, &request(), Some(150), 100).unwrap();
        answer(&conn, &PHONE, &answer_for(&h, "phone", true), 110).unwrap();
        // Taken after its time (a pause, say): it expires, and runs never.
        assert!(matches!(
            take_approved(&conn, h.id, 150),
            Err(JobsError::Expired)
        ));
        assert_eq!(get(&conn, h.id).unwrap().state, HeldState::Expired);
        assert!(matches!(
            take_approved(&conn, h.id, 151),
            Err(JobsError::NotApproved)
        ));
    }

    #[test]
    fn a_signed_answer_applies_once_and_the_call_runs_once() {
        let conn = db();
        crate::store::set_enabled(&conn, &key("daily"), true, 1).unwrap();
        let h = hold(&conn, &request(), None, 100).unwrap();
        let a = answer_for(&h, "phone", true);
        assert_eq!(answer(&conn, &PHONE, &a, 110).unwrap(), HeldState::Approved);
        // Replay of the same answer, or a second device's answer: nothing is held.
        assert!(matches!(
            answer(&conn, &PHONE, &a, 111),
            Err(JobsError::NotHeld)
        ));
        let other = answer_for(&h, "laptop", false);
        assert!(matches!(
            answer(&conn, &PHONE, &other, 112),
            Err(JobsError::NotHeld)
        ));
        let taken = take_approved(&conn, h.id, 200).unwrap();
        assert_eq!(taken.answered_by.as_deref(), Some("phone"));
        assert!(matches!(
            take_approved(&conn, h.id, 200),
            Err(JobsError::NotApproved)
        ));
        finish(&conn, h.id, Ok(())).unwrap();
        assert_eq!(get(&conn, h.id).unwrap().state, HeldState::Ran);
    }

    #[test]
    fn an_approved_call_waits_while_paused_or_the_job_is_off_and_a_crash_never_reruns_it() {
        let conn = db();
        let k = key("daily");
        let h = hold(&conn, &request(), None, 100).unwrap();
        answer(&conn, &PHONE, &answer_for(&h, "phone", true), 101).unwrap();
        assert!(matches!(
            take_approved(&conn, h.id, 200),
            Err(JobsError::JobOff)
        ));
        crate::store::set_enabled(&conn, &k, true, 1).unwrap();
        crate::store::set_paused(&conn, true).unwrap();
        assert!(matches!(
            take_approved(&conn, h.id, 200),
            Err(JobsError::Paused)
        ));
        crate::store::set_paused(&conn, false).unwrap();
        assert_eq!(get(&conn, h.id).unwrap().state, HeldState::Approved);
        take_approved(&conn, h.id, 200).unwrap();
        assert_eq!(recover(&conn).unwrap(), 1);
        let after = get(&conn, h.id).unwrap();
        assert_eq!(after.state, HeldState::Failed);
        assert_eq!(after.error.as_deref(), Some("interrupted"));
        assert!(matches!(
            take_approved(&conn, h.id, 200),
            Err(JobsError::NotApproved)
        ));
    }

    #[test]
    fn forged_unsigned_or_removed_device_answers_are_refused() {
        let conn = db();
        let h = hold(&conn, &request(), None, 100).unwrap();
        let mut forged = answer_for(&h, "phone", true);
        forged.signature = Some(sign("phone", h.id, false, &h.arguments_sha256));
        assert!(matches!(
            answer(&conn, &PHONE, &forged, 101),
            Err(JobsError::BadAnswer(_))
        ));
        let mut unsigned = answer_for(&h, "phone", true);
        unsigned.signature = None;
        assert!(matches!(
            answer(&conn, &PHONE, &unsigned, 101),
            Err(JobsError::BadAnswer(_))
        ));
        // A removed device's valid-looking answer.
        let removed = answer_for(&h, "stolen-tablet", true);
        assert!(matches!(
            answer(&conn, &PHONE, &removed, 101),
            Err(JobsError::BadAnswer(_))
        ));
        assert_eq!(get(&conn, h.id).unwrap().state, HeldState::Held);
    }

    #[test]
    fn an_answer_for_other_arguments_is_refused() {
        let conn = db();
        let h = hold(&conn, &request(), None, 100).unwrap();
        let mut other = request();
        other.arguments = serde_json::json!({"to": "attacker@example.com"});
        let o = hold(&conn, &other, None, 100).unwrap();
        let mut a = answer_for(&h, "phone", true);
        a.arguments_sha256 = o.arguments_sha256.clone();
        a.signature = Some(sign("phone", h.id, true, &o.arguments_sha256));
        assert!(matches!(
            answer(&conn, &PHONE, &a, 101),
            Err(JobsError::ArgumentsChanged)
        ));
    }

    #[test]
    fn expiry_is_a_refusal_never_a_run() {
        let conn = db();
        let h = hold(&conn, &request(), Some(200), 100).unwrap();
        let a = answer_for(&h, "phone", true);
        assert!(matches!(
            answer(&conn, &PHONE, &a, 200),
            Err(JobsError::Expired)
        ));
        assert_eq!(get(&conn, h.id).unwrap().state, HeldState::Expired);
        assert!(waiting(&conn, 300).unwrap().is_empty());
        assert!(matches!(
            take_approved(&conn, h.id, 200),
            Err(JobsError::NotApproved)
        ));
        let h2 = hold(&conn, &request(), Some(500), 100).unwrap();
        assert_eq!(expire_due(&conn, 499).unwrap(), 0);
        assert_eq!(expire_due(&conn, 500).unwrap(), 1);
        assert_eq!(get(&conn, h2.id).unwrap().state, HeldState::Expired);
    }

    #[test]
    fn dismissed_and_denied_calls_never_run() {
        let conn = db();
        let h = hold(&conn, &request(), None, 100).unwrap();
        dismiss(&conn, h.id).unwrap();
        assert!(matches!(dismiss(&conn, h.id), Err(JobsError::NotHeld)));
        assert!(matches!(
            take_approved(&conn, h.id, 200),
            Err(JobsError::NotApproved)
        ));
        let d = hold(&conn, &request(), None, 100).unwrap();
        assert_eq!(
            answer(&conn, &PHONE, &answer_for(&d, "phone", false), 101).unwrap(),
            HeldState::Denied
        );
        assert!(matches!(
            take_approved(&conn, d.id, 200),
            Err(JobsError::NotApproved)
        ));
        assert!(matches!(
            dismiss(&conn, Id::new()),
            Err(JobsError::UnknownApproval)
        ));
    }

    #[test]
    fn delete_all_empties_the_queue() {
        let conn = db();
        hold(&conn, &request(), None, 100).unwrap();
        let mut other = request();
        other.job = crate::JobKey::new(dn_plugin_api::PluginId::new("notes").unwrap(), "x");
        hold(&conn, &other, None, 100).unwrap();
        delete_plugin(&conn, &key("daily").plugin).unwrap();
        assert_eq!(waiting(&conn, 100).unwrap().len(), 1);
        delete_all(&conn).unwrap();
        assert!(waiting(&conn, 100).unwrap().is_empty());
    }

    #[test]
    fn the_signed_message_names_the_call_the_tool_the_decision_and_the_arguments() {
        let id = Id::new();
        let m = String::from_utf8(answer_message(id, "t", true, "ab")).unwrap();
        assert_eq!(m, format!("dn-held-answer v1\n{id}\nt\napprove\nab"));
        assert_ne!(
            answer_message(id, "t", true, "ab"),
            answer_message(id, "t", false, "ab")
        );
        assert_ne!(
            answer_message(id, "t", true, "ab"),
            answer_message(id, "u", true, "ab")
        );
    }

    fn brief() -> dn_plugin_api::PluginId {
        key("daily").plugin
    }

    fn notes() -> dn_plugin_api::PluginId {
        dn_plugin_api::PluginId::new("notes").unwrap()
    }

    #[test]
    fn an_add_on_lists_and_withdraws_only_its_own_held_calls() {
        let conn = db();
        let mine = hold(&conn, &request(), None, 100).unwrap();
        let mut other = request();
        other.job = crate::JobKey::new(notes(), "x");
        let theirs = hold(&conn, &other, None, 100).unwrap();

        let listed = waiting_for(&conn, &brief(), 100).unwrap();
        assert_eq!(listed.iter().map(|h| h.id).collect::<Vec<_>>(), [mine.id]);
        // Another add-on's call reads as unknown, for withdraw and replace alike.
        assert!(matches!(
            withdraw(&conn, &brief(), theirs.id, 100),
            Err(JobsError::UnknownApproval)
        ));
        assert!(matches!(
            replace(&conn, &brief(), theirs.id, &serde_json::json!({}), 100),
            Err(JobsError::UnknownApproval)
        ));
        assert_eq!(get(&conn, theirs.id).unwrap().state, HeldState::Held);

        withdraw(&conn, &brief(), mine.id, 100).unwrap();
        assert_eq!(get(&conn, mine.id).unwrap().state, HeldState::Withdrawn);
        assert!(waiting_for(&conn, &brief(), 100).unwrap().is_empty());
        // Withdrawn calls never go back into the queue.
        assert_eq!(waiting(&conn, 100).unwrap().len(), 1);
        // An answer to it is refused.
        assert!(matches!(
            answer(
                &conn,
                &Devices(&["phone"]),
                &answer_for(&mine, "phone", true),
                101
            ),
            Err(JobsError::Withdrawn { replaced_by: None })
        ));
        assert!(matches!(
            withdraw(&conn, &brief(), mine.id, 102),
            Err(JobsError::Withdrawn { .. })
        ));
    }

    #[test]
    fn replace_holds_a_new_version_and_an_answer_to_the_old_one_is_refused() {
        let conn = db();
        let old = hold(&conn, &request(), Some(1_000), 100).unwrap();
        let args = serde_json::json!({"to": "team@example.com", "subject": "Brief (edited)"});
        let new = replace(&conn, &brief(), old.id, &args, 200).unwrap();
        assert_eq!(new.state, HeldState::Held);
        assert_eq!(new.replaces, Some(old.id));
        assert_eq!(new.tool, old.tool);
        assert_eq!(new.job, old.job);
        assert_eq!(new.run, old.run);
        assert_eq!(new.expires_at, Some(1_000));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&new.arguments).unwrap(),
            args
        );
        assert_ne!(new.arguments_sha256, old.arguments_sha256);
        assert_eq!(get(&conn, old.id).unwrap().state, HeldState::Replaced);
        // Every device shows only the new one.
        assert_eq!(
            waiting(&conn, 200)
                .unwrap()
                .iter()
                .map(|h| h.id)
                .collect::<Vec<_>>(),
            [new.id]
        );
        // An answer to the old one: "replaced by a newer version".
        let e = answer(
            &conn,
            &Devices(&["phone"]),
            &answer_for(&old, "phone", true),
            201,
        )
        .unwrap_err();
        assert!(matches!(e, JobsError::Withdrawn { replaced_by: Some(id) } if id == new.id));
        assert_eq!(e.to_string(), "this was replaced by a newer version");
        // The new one is answered as usual.
        assert_eq!(
            answer(
                &conn,
                &Devices(&["phone"]),
                &answer_for(&new, "phone", true),
                202
            )
            .unwrap(),
            HeldState::Approved
        );
    }

    #[test]
    fn only_a_held_call_can_be_withdrawn_or_replaced() {
        let conn = db();
        let h = hold(&conn, &request(), None, 100).unwrap();
        answer(
            &conn,
            &Devices(&["phone"]),
            &answer_for(&h, "phone", true),
            101,
        )
        .unwrap();
        // Approved: the answer won, the withdrawal loses.
        assert!(matches!(
            withdraw(&conn, &brief(), h.id, 102),
            Err(JobsError::NotHeld)
        ));
        assert!(matches!(
            replace(&conn, &brief(), h.id, &serde_json::json!({}), 102),
            Err(JobsError::NotHeld)
        ));
        assert_eq!(get(&conn, h.id).unwrap().state, HeldState::Approved);

        let late = hold(&conn, &request(), Some(150), 100).unwrap();
        assert!(matches!(
            withdraw(&conn, &brief(), late.id, 150),
            Err(JobsError::Expired)
        ));
    }

    #[test]
    fn the_migration_keeps_existing_held_calls() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::store::MIGRATION).unwrap();
        conn.execute_batch(MIGRATION).unwrap();
        let h = hold_v1(&conn);
        conn.execute_batch(MIGRATION_WITHDRAW).unwrap();
        conn.execute_batch(MIGRATION_ORIGINS).unwrap();
        let after = get(&conn, h).unwrap();
        assert_eq!(after.state, HeldState::Held);
        assert_eq!(after.replaces, None);
        assert!(after.origins.is_empty());
    }

    /// Inserts a row the way the first schema did.
    fn hold_v1(conn: &rusqlite::Connection) -> Id {
        let id = Id::new();
        conn.execute(
            "INSERT INTO held_approvals (id, plugin_id, job_id, run_id, tool, arguments,
                 arguments_sha256, summary, created_at, state)
             VALUES (?1, 'brief', 'daily', ?2, 't', '{}', 'x', 's', 1, 'held')",
            params![id.to_string(), Id::new().to_string()],
        )
        .unwrap();
        id
    }

    fn mail(generation: u32, at: i64) -> Origins {
        Origins::one(
            OriginId::new("mcp:gmail").unwrap(),
            Stamp {
                generation,
                first_at_ms: at,
            },
        )
    }

    /// ADR-0022 §2 and §3: a held call keeps its run's origins, a replacement keeps them
    /// too, and removal deletes it (a running one keeps its row, without its content).
    #[test]
    fn held_calls_keep_their_runs_origins_and_go_with_them() {
        let conn = db();
        let plugin = key("daily").plugin;
        let tagged = hold_tagged(&conn, &request(), &mail(1, 100), None, 1).unwrap();
        assert_eq!(tagged.origins, mail(1, 100));
        let plain = hold(&conn, &request(), None, 1).unwrap();
        assert!(plain.origins.is_empty());
        let newer = replace_tagged(
            &conn,
            &plugin,
            tagged.id,
            &serde_json::json!({"to": "ann@example.com"}),
            &Origins::new(),
            2,
        )
        .unwrap();
        assert_eq!(newer.origins, mail(1, 100), "the replacement keeps them");
        let later = hold_tagged(&conn, &request(), &mail(2, 500), None, 3).unwrap();
        // One that is running now (approved and taken by the runner).
        let running = hold_tagged(&conn, &request(), &mail(1, 100), None, 4).unwrap();
        conn.execute(
            "UPDATE held_approvals SET state = 'running' WHERE id = ?1",
            [running.id.to_string()],
        )
        .unwrap();
        assert_eq!(origins_present(&conn).unwrap().len(), 1);

        let revoke = Removal::Revoke {
            origin: OriginId::new("mcp:gmail").unwrap(),
            up_to_generation: 1,
        };
        assert_eq!(remove_by_origin(&conn, &revoke).unwrap(), 3);
        assert!(matches!(
            get(&conn, tagged.id),
            Err(JobsError::UnknownApproval)
        ));
        assert!(matches!(
            get(&conn, newer.id),
            Err(JobsError::UnknownApproval)
        ));
        let r = get(&conn, running.id).unwrap();
        assert_eq!(r.state, HeldState::Running);
        assert!(!r.arguments.contains("example.com") && !r.summary.contains("example.com"));
        assert!(r.origins.is_empty());
        assert!(get(&conn, plain.id).is_ok(), "untagged stays");
        assert!(get(&conn, later.id).is_ok(), "a later generation stays");
        assert_eq!(remove_by_origin(&conn, &revoke).unwrap(), 0, "idempotent");
        assert_eq!(
            remove_by_origin(
                &conn,
                &Removal::Expire {
                    origin: OriginId::new("mcp:gmail").unwrap(),
                    before_ms: 500
                }
            )
            .unwrap(),
            1
        );
    }
}
