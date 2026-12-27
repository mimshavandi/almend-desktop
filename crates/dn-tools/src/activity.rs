//! Activity: one read-only record of what tools did (#897).
//!
//! Every tool call that was allowed, refused or failed is recorded, reads included: who asked
//! (a chat, an add-on or its job), how it was allowed, the result and, for a refusal or
//! failure, one line of why. Kept [`RETENTION_DAYS`] days, then dropped; "Delete activity"
//! clears all of it.
//!
//! What is never stored:
//! - Secret values: the arguments are redacted by the caller with the server's own secrets
//!   before they reach [`record`], and [`record`] removes anything shaped like a known key
//!   or token and the value of an argument named like a secret ([`crate::redact`]), for every
//!   tool. If that can't be done, the row keeps no arguments.
//! - A result's text, unless [`set_keep_full_text`] is on: then a call's result is kept, with
//!   secrets removed and cut at
//!   [`MAX_RESULT_BYTES`], for a chat that isn't incognito and a service with no data rule.
//!   With it off the row keeps only whether it worked and a fixed one-line reason (never a
//!   server's words, which can quote content or a secret), and a sensitive tool's row a
//!   fingerprint of the result.
//! - The arguments of a [`dn_core::capability::RiskTier::Sensitive`] tool, unless
//!   [`set_keep_full_text`] is on: the row keeps only a fingerprint, an HMAC-SHA256 under a
//!   per-install key the caller keeps in the OS keychain (never in this database). Other
//!   tools' rows have no fingerprint. Without a key there is none either.
//!
//! The rows of a connected service with a data rule carry its origins and are redacted with
//! it (ADR-0022): [`remove_by_origin`] clears their arguments and fingerprint.
//!
//! Functions take a `&rusqlite::Connection`; the table is created by the ledger's
//! [`crate::migrations`].

use aws_lc_rs::hmac;
use dn_core::capability::RiskTier;
use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// How long a row is kept.
pub const RETENTION_DAYS: i64 = 90;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The longest arguments text kept, in characters. A longer one is cut and says so.
pub const MAX_ARGUMENT_CHARS: usize = 4000;

/// The longest result text kept, in bytes. A longer one is cut and says so.
pub const MAX_RESULT_BYTES: usize = 64 * 1024;

/// The most result text kept in all, in bytes. Past it the oldest results are dropped first
/// (their rows stay, saying "not kept").
pub const MAX_RESULTS_TOTAL_BYTES: i64 = 200 * 1024 * 1024;

/// The statements that create the table; the ledger's migrations include them.
pub(crate) const MIGRATION: &str = r#"
CREATE TABLE IF NOT EXISTS tool_activity (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    at_ms         INTEGER NOT NULL,
    source        TEXT NOT NULL DEFAULT 'local',
    capability_id TEXT NOT NULL,
    title         TEXT NOT NULL,
    server_id     TEXT NOT NULL,
    risk          TEXT NOT NULL,
    who_kind      TEXT NOT NULL CHECK (who_kind IN ('chat', 'addon')),
    who_id        TEXT,
    who_name      TEXT,
    job_name      TEXT,
    approval      TEXT,
    result        TEXT NOT NULL CHECK (result IN ('done', 'refused', 'failed')),
    reason        TEXT,
    arguments     TEXT,
    fingerprint   TEXT,
    origins       TEXT
);
CREATE INDEX IF NOT EXISTS tool_activity_at ON tool_activity (at_ms);
CREATE TABLE IF NOT EXISTS tool_activity_settings (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
"#;

/// What the desktop keeps about each paired Node's activity (#940): how far its rows were
/// copied, and up to when the Node has been told to drop its rows (a Delete is a time: see
/// `deleted_at_ms` in the settings).
pub(crate) const NODE_MIGRATION: &str = r#"
CREATE TABLE IF NOT EXISTS tool_activity_node (
    node_id       TEXT PRIMARY KEY NOT NULL,
    after_id      INTEGER NOT NULL DEFAULT 0,
    dropped_to_ms INTEGER NOT NULL DEFAULT 0
);
"#;

/// The settings row holding the time of the last "Delete activity" (kept by "delete all local
/// data" too: a Node still holds rows from before it).
const DELETED_AT: &str = "deleted_at_ms";

/// How far past now a copied row's time may be before it is held to now.
const FUTURE_ALLOWANCE_MS: i64 = 5 * 60 * 1000;

#[derive(Debug, thiserror::Error)]
pub enum ActivityError {
    #[error("activity store: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("activity store: {0}")]
    Other(String),
}

/// Who asked for the call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Who {
    /// The model in a chat (`id`: the conversation, if it has one).
    Chat { id: Option<String> },
    /// An add-on, and the job it ran for, if any.
    Addon {
        id: String,
        name: String,
        job: Option<String>,
    },
}

/// How a call was allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Approval {
    /// A read: nobody was asked.
    Read,
    /// The person set the tool to run without asking, for this add-on's job or in general.
    Always,
    /// The person answered a card for this call.
    ThisCall,
    /// The person had allowed the tool for this chat.
    ChatGrant,
    /// The person answered a held call.
    Held,
    /// The person answered a card because the chat had read content from outside, which
    /// pauses "allow for this chat" (ADR-0033 §3.5).
    AfterRead,
}

impl Approval {
    fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Always => "always",
            Self::ThisCall => "this_call",
            Self::ChatGrant => "chat_grant",
            Self::Held => "held",
            Self::AfterRead => "after_read",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "read" => Self::Read,
            "always" => Self::Always,
            "this_call" => Self::ThisCall,
            "chat_grant" => Self::ChatGrant,
            "held" => Self::Held,
            "after_read" => Self::AfterRead,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Refused,
    Failed,
    /// Shown only: the call may have gone through and the person hasn't said whether it did.
    /// Never stored; read from the ledger row the activity row belongs to.
    Waiting,
    /// Shown only: the person said the call did not happen.
    NotDone,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Refused => "refused",
            Self::Failed => "failed",
            Self::Waiting => "waiting",
            Self::NotDone => "not_done",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "done" => Self::Done,
            "refused" => Self::Refused,
            "failed" => Self::Failed,
            "waiting" => Self::Waiting,
            "not_done" => Self::NotDone,
            _ => return None,
        })
    }
}

/// A call to record.
#[derive(Clone, Debug)]
pub struct NewEntry {
    pub capability_id: String,
    pub title: String,
    pub server_id: String,
    /// `None` for a call whose tool isn't known.
    pub risk: Option<RiskTier>,
    pub who: Who,
    /// `None` when the call ended before anyone was asked.
    pub approval: Option<Approval>,
    pub outcome: Outcome,
    /// A fixed one-line reason for a refusal or failure; never a server's words.
    pub reason: Option<String>,
    /// The arguments as sent, already redacted of the server's secrets.
    pub arguments: serde_json::Value,
    /// Set for a connected service with a data rule: the row is its content.
    pub origins: Origins,
    /// The device that answered a held call, by the name it had then.
    pub via_device: Option<String>,
    /// The ledger row of the call, when it has one (a write).
    pub ledger_key: Option<String>,
    /// What the tool returned, already scrubbed of the server's secrets; `None` when the
    /// caller won't have it kept (an incognito chat, a failed call, or secrets not known).
    pub output: Option<serde_json::Value>,
}

/// A stored row, as the list shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: i64,
    pub at_ms: i64,
    /// `local` for this computer's own calls.
    pub source: String,
    pub capability_id: String,
    pub title: String,
    pub server_id: String,
    pub risk: String,
    pub who: Who,
    pub approval: Option<Approval>,
    pub outcome: Outcome,
    pub reason: Option<String>,
    /// The arguments, cut to [`MAX_ARGUMENT_CHARS`]. `None` for a sensitive tool's call (only
    /// the fingerprint is kept) or after a data-rule removal.
    pub arguments: Option<String>,
    pub fingerprint: Option<String>,
    /// What the tool returned, cut to [`MAX_RESULT_BYTES`]. `None` when full text was off, in
    /// an incognito chat, for a service with a data rule, or for a call that returned nothing.
    pub output: Option<String>,
    /// For a sensitive tool whose result wasn't kept: a fingerprint of it.
    pub output_fingerprint: Option<String>,
    pub via_device: Option<String>,
    /// For a call whose outcome was unknown: the key to answer with, while the answer can be
    /// given or taken back.
    pub settle_key: Option<String>,
    /// The person's answer settled this row (its `outcome` is then Done or NotDone).
    pub confirmed: bool,
    /// When they answered.
    pub answered_at_ms: Option<i64>,
    /// Where the row's content came from (a service with a data rule). Not sent to the
    /// screen; an export marks the row with it, as the memory export marks its items.
    #[serde(skip)]
    pub origins: Origins,
}

/// A new per-install fingerprint key: 32 random bytes, hex.
pub fn new_fingerprint_key() -> Result<String, ActivityError> {
    let mut bytes = [0u8; 32];
    aws_lc_rs::rand::fill(&mut bytes)
        .map_err(|_| ActivityError::Other("no random bytes for the fingerprint key".into()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// A short fingerprint of `arguments`: the first 8 bytes of HMAC-SHA256 under `key`, hex.
fn fingerprint(key: &str, arguments: &str) -> String {
    let k = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    hmac::sign(&k, arguments.as_bytes()).as_ref()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether a Sensitive tool's arguments are kept in full. Off by default.
pub fn keep_full_text(conn: &Connection) -> Result<bool, ActivityError> {
    Ok(conn
        .query_row(
            "SELECT value FROM tool_activity_settings WHERE key = 'keep_full_text'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .is_some_and(|v| v == "1"))
}

pub fn set_keep_full_text(conn: &Connection, on: bool) -> Result<(), ActivityError> {
    conn.execute(
        "INSERT INTO tool_activity_settings (key, value) VALUES ('keep_full_text', ?1)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [if on { "1" } else { "0" }],
    )?;
    if !on {
        // Turning it off takes back what was kept in full.
        conn.execute(
            "UPDATE tool_activity SET arguments = NULL WHERE risk = 'Sensitive'",
            [],
        )?;
        // Results are kept only while it is on: every one goes, a fingerprint stays.
        conn.execute("UPDATE tool_activity SET result_text = NULL", [])?;
    }
    Ok(())
}

/// A tool became Sensitive: its earlier rows lose their arguments.
pub fn blank_arguments(conn: &Connection, capability_id: &str) -> Result<usize, ActivityError> {
    // Even with full text on: the rows were kept under the earlier tier, and turning full
    // text off later only blanks rows marked Sensitive.
    Ok(conn.execute(
        "UPDATE tool_activity SET arguments = NULL, result_text = NULL WHERE capability_id = ?1",
        [capability_id],
    )?)
}

/// Drops rows older than [`RETENTION_DAYS`]. Run at start and on a timer, as well as by
/// [`record`].
pub fn sweep(conn: &Connection, now_ms: i64) -> Result<usize, ActivityError> {
    Ok(conn.execute(
        "DELETE FROM tool_activity WHERE at_ms < ?1",
        [now_ms - RETENTION_DAYS * DAY_MS],
    )?)
}

/// A deleted or purged chat takes its rows.
pub fn delete_for_conversation(
    conn: &Connection,
    conversation_id: &str,
) -> Result<usize, ActivityError> {
    Ok(conn.execute(
        "DELETE FROM tool_activity WHERE who_kind = 'chat' AND who_id = ?1",
        [conversation_id],
    )?)
}

/// "Delete all local data": the rows and the settings.
/// The time of the last delete stays: a paired Node is told to drop what it holds from before
/// it, and rows from before it are never copied back.
pub fn delete_everything(conn: &Connection) -> Result<(), ActivityError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    tx.execute("DELETE FROM tool_activity", [])?;
    tx.execute(
        "DELETE FROM tool_activity_settings WHERE key <> ?1",
        [DELETED_AT],
    )?;
    tx.execute("DELETE FROM tool_activity_node", [])?;
    mark_deleted(&tx, dn_store::now_ms())?;
    tx.commit()?;
    Ok(())
}

fn mark_deleted(conn: &Connection, at_ms: i64) -> Result<(), ActivityError> {
    conn.execute(
        "INSERT INTO tool_activity_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = MAX(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER))",
        params![DELETED_AT, at_ms.to_string()],
    )?;
    Ok(())
}

/// The time of the last delete (0: none).
fn deleted_at(conn: &Connection) -> Result<i64, ActivityError> {
    Ok(conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM tool_activity_settings WHERE key = ?1",
            [DELETED_AT],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

fn who_columns(who: &Who) -> (&'static str, Option<&str>, Option<&str>, Option<&str>) {
    match who {
        Who::Chat { id } => ("chat", id.as_deref(), None, None),
        Who::Addon { id, name, job } => ("addon", Some(id), Some(name), job.as_deref()),
    }
}

/// Records a call and drops rows older than [`RETENTION_DAYS`].
///
/// `key` is the fingerprint key; a Sensitive call's row has a fingerprint only when there is one.
/// A call whose tool isn't known (`risk` is `None`) keeps no arguments.
pub fn record(
    conn: &Connection,
    e: &NewEntry,
    now_ms: i64,
    key: Option<&str>,
) -> Result<(), ActivityError> {
    let redacted = crate::redact::redact(e.arguments.clone());
    record_redacted(conn, e, redacted.as_ref(), now_ms, key)
}

/// [`record`] with the arguments already redacted ([`crate::redact::redact`] of
/// `e.arguments`; `None` when that couldn't be done: no text is kept). For a write that is
/// tried again, so the redaction is done once.
pub fn record_redacted(
    conn: &Connection,
    e: &NewEntry,
    redacted: Option<&serde_json::Value>,
    now_ms: i64,
    key: Option<&str>,
) -> Result<(), ActivityError> {
    record_if(conn, e, redacted, now_ms, key, &|| true).map(drop)
}

/// [`record_redacted`] that asks `keep` once it holds the write lock, and writes nothing when
/// it says no (`Ok(false)`): a delete that ran first can't be followed by a row it meant to
/// remove.
pub fn record_if(
    conn: &Connection,
    e: &NewEntry,
    redacted: Option<&serde_json::Value>,
    now_ms: i64,
    key: Option<&str>,
    keep: &dyn Fn() -> bool,
) -> Result<bool, ActivityError> {
    // The fingerprint is of what was given; the text kept has secrets removed first (and is
    // cut after, so a cut can't leave half a token), and none is kept if that couldn't be done.
    // One write lock for the row and the sweep, so a busy failure leaves neither half done and
    // the whole thing can be tried again. Taken first: the "full text" choice and `keep` are
    // read under it, so a change made or a delete run before it is seen, and one after waits.
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if !keep() {
        return Ok(false);
    }
    record_in(&tx, e, redacted, now_ms, key)?;
    tx.commit()?;
    Ok(true)
}

/// The write of [`record_if`], inside the caller's transaction (which commits it).
pub(crate) fn record_in(
    tx: &Connection,
    e: &NewEntry,
    redacted: Option<&serde_json::Value>,
    now_ms: i64,
    key: Option<&str>,
) -> Result<(), ActivityError> {
    let args_text = e.arguments.to_string();
    let sensitive = e.risk == Some(RiskTier::Sensitive);
    let print = key
        .filter(|_| sensitive && !e.arguments.is_null())
        .map(|k| fingerprint(k, &args_text));
    let keep_text = match e.risk {
        None => false,
        Some(RiskTier::Sensitive) => keep_full_text(tx)?,
        Some(_) => true,
    } && !e.arguments.is_null();
    let arguments = if keep_text {
        redacted.map(|v| truncate(&v.to_string()))
    } else {
        None
    };
    // A result is the person's own content: kept only with full text on, never for a service
    // with a data rule (its rows are that service's content) or when the caller gave none.
    // With it off a sensitive tool's result leaves a fingerprint, as its arguments do.
    let output_text = e
        .output
        .as_ref()
        .filter(|_| e.origins.is_empty() && e.risk.is_some())
        .map(|v| v.to_string());
    let keep_result = keep_full_text(tx)?;
    let result_fingerprint = key
        .filter(|_| sensitive && !keep_result)
        .zip(output_text.as_deref())
        // A different message from the arguments', so equal text in both gives different prints.
        .map(|(k, text)| fingerprint(k, &format!("result\0{text}")));
    let result_text = if keep_result {
        output_text.as_deref().map(truncate_result)
    } else {
        None
    };
    let (kind, who_id, who_name, job) = who_columns(&e.who);
    let origins = (!e.origins.is_empty()).then(|| e.origins.to_json());
    tx.execute(
        "INSERT INTO tool_activity (at_ms, capability_id, title, server_id, risk, who_kind,
             who_id, who_name, job_name, approval, result, reason, arguments, fingerprint, origins,
             via_device, ledger_key, result_text, result_fingerprint)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        params![
            now_ms,
            e.capability_id,
            e.title,
            e.server_id,
            e.risk
                .map_or_else(|| "Unknown".to_owned(), |r| format!("{r:?}")),
            kind,
            who_id,
            who_name,
            job,
            e.approval.map(Approval::as_str),
            e.outcome.as_str(),
            e.reason,
            arguments,
            print,
            origins,
            e.via_device,
            e.ledger_key,
            result_text,
            result_fingerprint,
        ],
    )?;
    sweep(tx, now_ms)?;
    if result_text.is_some() {
        trim_results(tx, MAX_RESULTS_TOTAL_BYTES)?;
    }
    Ok(())
}

/// Keeps the newest results whose text adds up to at most `cap` bytes and clears the text of
/// the older ones.
fn trim_results(conn: &Connection, cap: i64) -> Result<usize, ActivityError> {
    Ok(conn.execute(
        "UPDATE tool_activity SET result_text = NULL WHERE id IN (
             SELECT id FROM (
                 SELECT id, SUM(length(CAST(result_text AS BLOB))) OVER (ORDER BY id DESC) AS run
                 FROM tool_activity WHERE result_text IS NOT NULL)
             WHERE run > ?1)",
        [cap],
    )?)
}

/// Where `truncate` says it cut.
const CUT_MARKER: &str = "… (cut)";

fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_ARGUMENT_CHARS {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(MAX_ARGUMENT_CHARS).collect();
    cut.push_str(CUT_MARKER);
    cut
}

/// A result too big to be worth keeping whole is cut before it is queued, so a huge reply
/// isn't held (and copied on each retry) until the writer gets to it.
pub(crate) fn bound_output(v: serde_json::Value) -> serde_json::Value {
    let text = v.to_string();
    if text.len() <= 4 * MAX_RESULT_BYTES {
        return v;
    }
    serde_json::Value::String(truncate_result(&text))
}

/// `text` cut at [`MAX_RESULT_BYTES`] on a character boundary, with the cut said.
fn truncate_result(text: &str) -> String {
    if text.len() <= MAX_RESULT_BYTES {
        return text.to_owned();
    }
    let mut end = MAX_RESULT_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{CUT_MARKER}", &text[..end])
}

/// What the list can be narrowed by.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Filter {
    /// `chat`, `addon` or `node` (rows copied from a paired Node).
    pub who_kind: Option<String>,
    pub outcome: Option<Outcome>,
    /// Matches the tool's name, its server, an add-on's name, a job's name, or a chat the
    /// app named in `chat_ids`.
    pub text: Option<String>,
    /// Chats whose title matches `text` (the app knows titles, this store doesn't). Set by
    /// the app, never read from the screen.
    #[serde(skip)]
    pub chat_ids: Vec<String>,
    /// Only rows older than this id (the page before).
    pub before_id: Option<i64>,
}

/// Newest first, at most `limit` rows.
pub fn list(conn: &Connection, f: &Filter, limit: usize) -> Result<Vec<Entry>, ActivityError> {
    let like = f.text.as_deref().map(|t| {
        format!(
            "%{}%",
            t.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        )
    });
    let chat_ids = serde_json::to_string(&f.chat_ids).unwrap_or_else(|_| "[]".into());
    let mut stmt = conn.prepare(
        "SELECT a.id, a.at_ms, a.source, a.capability_id, a.title, a.server_id, a.risk,
                a.who_kind, a.who_id, a.who_name, a.job_name, a.approval,
                CASE
                  WHEN l.status = 'unknown' THEN 'waiting'
                  WHEN l.status = 'failed' AND l.resolved_at_ms IS NOT NULL THEN 'not_done'
                  WHEN l.status = 'succeeded' AND l.resolved_at_ms IS NOT NULL THEN 'done'
                  ELSE a.result END AS shown,
                CASE
                  WHEN l.status = 'unknown' THEN a.reason
                  WHEN l.resolved_at_ms IS NOT NULL THEN NULL
                  ELSE a.reason END,
                a.arguments, a.fingerprint, a.via_device,
                CASE WHEN l.status = 'unknown' OR l.resolved_at_ms IS NOT NULL
                     THEN a.ledger_key END,
                (l.resolved_at_ms IS NOT NULL) AS confirmed,
                l.resolved_at_ms,
                a.origins, a.result_text, a.result_fingerprint
         FROM tool_activity a
         LEFT JOIN tool_ledger_runs l ON l.idempotency_key = a.ledger_key
         WHERE (?1 IS NULL OR (?1 = 'node' AND a.source <> 'local')
                OR (?1 <> 'node' AND a.source = 'local' AND a.who_kind = ?1))
           AND (?2 IS NULL OR shown = ?2)
           AND (?3 IS NULL OR a.title LIKE ?3 ESCAPE '\\' OR a.capability_id LIKE ?3 ESCAPE '\\'
                OR a.server_id LIKE ?3 ESCAPE '\\'
                OR a.who_name LIKE ?3 ESCAPE '\\' OR a.job_name LIKE ?3 ESCAPE '\\'
                OR (a.who_kind = 'chat' AND a.who_id IN (SELECT value FROM json_each(?6))))
           AND (?4 IS NULL OR a.id < ?4)
         ORDER BY a.id DESC LIMIT ?5",
    )?;
    let rows = stmt.query_map(
        params![
            f.who_kind,
            f.outcome.map(Outcome::as_str),
            like,
            f.before_id,
            limit as i64,
            chat_ids
        ],
        |r| {
            let kind: String = r.get(7)?;
            let who = if kind == "addon" {
                Who::Addon {
                    id: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
                    name: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                    job: r.get(10)?,
                }
            } else {
                Who::Chat { id: r.get(8)? }
            };
            let approval: Option<String> = r.get(11)?;
            let result: String = r.get(12)?;
            Ok(Entry {
                id: r.get(0)?,
                at_ms: r.get(1)?,
                source: r.get(2)?,
                capability_id: r.get(3)?,
                title: r.get(4)?,
                server_id: r.get(5)?,
                risk: r.get(6)?,
                who,
                approval: approval.as_deref().and_then(Approval::parse),
                outcome: Outcome::parse(&result).unwrap_or(Outcome::Failed),
                reason: r.get(13)?,
                arguments: r.get(14)?,
                fingerprint: r.get(15)?,
                via_device: r.get(16)?,
                settle_key: r.get(17)?,
                confirmed: r.get::<_, Option<bool>>(18)?.unwrap_or(false),
                answered_at_ms: r.get(19)?,
                origins: Origins::from_json(r.get::<_, Option<String>>(20)?.as_deref()).map_err(
                    |e| {
                        rusqlite::Error::FromSqlConversionFailure(
                            20,
                            rusqlite::types::Type::Text,
                            Box::new(e),
                        )
                    },
                )?,
                output: r.get(21)?,
                output_fingerprint: r.get(22)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A row as it travels between a Node and a desktop (#940): the stored columns, already
/// redacted when they were written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The id on the Node it came from.
    pub id: i64,
    pub at_ms: i64,
    pub capability_id: String,
    pub title: String,
    pub server_id: String,
    pub risk: String,
    pub who_kind: String,
    pub who_id: Option<String>,
    pub who_name: Option<String>,
    pub job_name: Option<String>,
    pub approval: Option<String>,
    pub via_device: Option<String>,
    pub result: String,
    pub reason: Option<String>,
    pub arguments: Option<String>,
    pub fingerprint: Option<String>,
    pub origins: Option<String>,
}

/// This device's own rows with an id above `after`, oldest first, at most `limit` rows and
/// about `max_bytes` of text (always at least one row). Whether more remain. Copies of
/// another device's rows are never sent on.
pub fn export_after(
    conn: &Connection,
    after: i64,
    limit: usize,
    max_bytes: usize,
) -> Result<(Vec<Row>, bool), ActivityError> {
    let mut stmt = conn.prepare(
        "SELECT id, at_ms, capability_id, title, server_id, risk, who_kind, who_id, who_name,
                job_name, approval, via_device, result, reason, arguments, fingerprint, origins
         FROM tool_activity WHERE id > ?1 AND source = 'local' ORDER BY id LIMIT ?2",
    )?;
    let all = stmt
        .query_map(params![after, limit as i64 + 1], |r| {
            Ok(Row {
                id: r.get(0)?,
                at_ms: r.get(1)?,
                capability_id: r.get(2)?,
                title: r.get(3)?,
                server_id: r.get(4)?,
                risk: r.get(5)?,
                who_kind: r.get(6)?,
                who_id: r.get(7)?,
                who_name: r.get(8)?,
                job_name: r.get(9)?,
                approval: r.get(10)?,
                via_device: r.get(11)?,
                result: r.get(12)?,
                reason: r.get(13)?,
                arguments: r.get(14)?,
                fingerprint: r.get(15)?,
                origins: r.get(16)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows = Vec::new();
    let mut bytes = 0;
    let mut more = false;
    for (i, mut row) in all.into_iter().enumerate() {
        // A Sensitive tool's text stays on this device, whatever the setting here.
        if row.risk == "Sensitive" {
            row.arguments = None;
        }
        let size = row.arguments.as_ref().map_or(0, String::len)
            + row.origins.as_ref().map_or(0, String::len)
            + row.title.len()
            + row.capability_id.len()
            + 512;
        if i >= limit || (i > 0 && bytes + size > max_bytes) {
            more = true;
            break;
        }
        bytes += size;
        rows.push(row);
    }
    Ok((rows, more))
}

/// What the desktop has of a paired Node's rows: the last Node row id copied, and, when the
/// Node hasn't yet been told to drop what it holds from before the last "Delete activity",
/// the time to tell it. A Node never copied from is told too (it may hold rows from before).
pub fn node_state(conn: &Connection, node_id: &str) -> Result<(i64, Option<i64>), ActivityError> {
    let (after, dropped_to): (i64, i64) = conn
        .query_row(
            "SELECT after_id, dropped_to_ms FROM tool_activity_node WHERE node_id = ?1",
            [node_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((0, 0));
    let deleted = deleted_at(conn)?;
    Ok((after, (deleted > dropped_to).then_some(deleted)))
}

/// The most rows a page may carry and the longest text a copied field keeps.
const MAX_PAGE_ROWS: usize = 25;
const MAX_FIELD_CHARS: usize = 300;

fn cap(s: &str) -> String {
    s.chars().take(MAX_FIELD_CHARS).collect()
}

/// Copies a page of a Node's rows in, as `source = node_id`, and moves the cursor past them in
/// the same transaction (so a failure copies nothing and a retry can't copy twice). Rows past
/// the retention window are skipped; a row of a Sensitive tool never carries text here (the
/// Node already dropped it, and it is dropped again). Returns how many were copied.
pub fn import_node_rows(
    conn: &Connection,
    node_id: &str,
    rows: &[Row],
    now_ms: i64,
) -> Result<usize, ActivityError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let oldest = now_ms - RETENTION_DAYS * DAY_MS;
    let (after, to_tell) = node_state(&tx, node_id)?;
    // A "Delete activity" the Node hasn't heard yet (one since this page was asked for): the
    // page is its old rows.
    if to_tell.is_some() {
        return Ok(0);
    }

    // A page is at most MAX_PAGE_ROWS rows with ids above the cursor, in order.
    let mut prev = after;
    for r in rows {
        if r.id <= prev {
            return Err(ActivityError::Other(
                "the Node sent a row at or before the one it was asked after".into(),
            ));
        }
        prev = r.id;
    }
    if rows.len() > MAX_PAGE_ROWS {
        return Err(ActivityError::Other("the Node sent too many rows".into()));
    }
    let mut copied = 0;
    let mut last = after;
    for r in rows {
        last = last.max(r.id);
        // `origins` is read later by removal: text that isn't a valid origin map is refused.
        let origins_ok = r
            .origins
            .as_deref()
            .is_none_or(|o| Origins::from_json(Some(o)).is_ok());
        // A Node has no chats: only its add-ons' rows are taken, so none can sit under, or be
        // deleted with, a chat here. (What the Node dropped for a Delete is passed by id, not by
        // comparing its clock with this one's: see `node_dropped`.)
        if r.at_ms < oldest || r.who_kind != "addon" || !origins_ok {
            continue;
        }
        // What a removed or revoked connection's origin forbids is not written.
        let origins = Origins::from_json(r.origins.as_deref()).unwrap_or_default();
        if dn_store::retention::check_writable(&tx, &origins).is_err() {
            continue;
        }
        if !matches!(r.result.as_str(), "done" | "refused" | "failed") {
            continue;
        }
        let sensitive = r.risk == "Sensitive";
        tx.execute(
            "INSERT INTO tool_activity (at_ms, source, capability_id, title, server_id, risk,
                 who_kind, who_id, who_name, job_name, approval, result, reason, arguments,
                 fingerprint, origins, via_device)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                r.at_ms.min(now_ms + FUTURE_ALLOWANCE_MS),
                node_id,
                cap(&r.capability_id),
                cap(&r.title),
                cap(&r.server_id),
                cap(&r.risk),
                r.who_kind,
                r.who_id.as_deref().map(cap),
                r.who_name.as_deref().map(cap),
                r.job_name.as_deref().map(cap),
                r.approval.as_deref().map(cap),
                r.result,
                r.reason.as_deref().map(cap),
                if sensitive {
                    None
                } else {
                    // Redacted again here: the Node's word that it did so isn't relied on.
                    r.arguments.as_deref().and_then(|a| {
                        // Text the Node already cut isn't JSON: its tokens are removed as
                        // text, and it stays visible as the Node cut it.
                        match serde_json::from_str::<serde_json::Value>(a) {
                            Ok(v) => crate::redact::redact(v).map(|v| truncate(&v.to_string())),
                            Err(_) => crate::redact::redact_tokens(serde_json::Value::String(
                                a.to_owned(),
                            ))
                            .and_then(|v| {
                                v.as_str()
                                    .map(|t| truncate(&crate::redact::mask_cut(t, CUT_MARKER)))
                            }),
                        }
                    })
                },
                r.fingerprint.as_deref().map(cap),
                r.origins,
                r.via_device.as_deref().map(cap),
            ],
        )?;
        copied += 1;
    }
    tx.execute(
        "INSERT INTO tool_activity_node (node_id, after_id) VALUES (?1, ?2)
         ON CONFLICT(node_id) DO UPDATE SET after_id = MAX(after_id, excluded.after_id)",
        params![node_id, last],
    )?;
    tx.commit()?;
    Ok(copied)
}

/// The Node has dropped what it held up to `before_ms` (this computer's time of the Delete it
/// was told about), the last of its rows having id `up_to_id`. The cursor passes them: what
/// the Node dropped is skipped by id, never by comparing its clock with this one's. A later
/// Delete has a later time, so it stays to be told.
pub fn node_dropped(
    conn: &Connection,
    node_id: &str,
    before_ms: i64,
    up_to_id: i64,
) -> Result<(), ActivityError> {
    conn.execute(
        "INSERT INTO tool_activity_node (node_id, after_id, dropped_to_ms) VALUES (?1, ?3, ?2)
         ON CONFLICT(node_id) DO UPDATE SET
             dropped_to_ms = MAX(dropped_to_ms, excluded.dropped_to_ms),
             after_id = MAX(after_id, excluded.after_id)",
        params![node_id, before_ms, up_to_id],
    )?;
    Ok(())
}

/// A Node was forgotten: its copies and its cursor go.
pub fn forget_node(conn: &Connection, node_id: &str) -> Result<usize, ActivityError> {
    let n = conn.execute("DELETE FROM tool_activity WHERE source = ?1", [node_id])?;
    conn.execute(
        "DELETE FROM tool_activity_node WHERE node_id = ?1",
        [node_id],
    )?;
    Ok(n)
}

/// The Node was unpaired or forgotten (a computer pairs with one): every copy of a Node's rows
/// goes with its cursors. Returns how many rows.
pub fn forget_all_nodes(conn: &Connection) -> Result<usize, ActivityError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let n = tx.execute("DELETE FROM tool_activity WHERE source <> 'local'", [])?;
    tx.execute("DELETE FROM tool_activity_node", [])?;
    tx.commit()?;
    Ok(n)
}

/// "Delete activity": every row goes (copies of a Node's rows too) and the time is kept: each
/// paired Node is told to drop what it holds up to then, and rows from before it are never
/// copied back. Returns how many rows went.
pub fn delete_all(conn: &Connection) -> Result<usize, ActivityError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let n = tx.execute("DELETE FROM tool_activity", [])?;
    mark_deleted(&tx, dn_store::now_ms())?;
    tx.commit()?;
    Ok(n)
}

/// Where a Node cuts for a Delete made `age_ms` ago on the desktop: by its own clock, so the
/// two clocks never have to agree.
pub fn cut_for(node_now_ms: i64, age_ms: i64) -> i64 {
    node_now_ms.saturating_sub(age_ms.max(0))
}

/// A Node was told to drop its rows up to `cut_ms` (its own time): they go. Returns how many,
/// and the highest id of its own rows among them (0: none).
pub fn delete_before(conn: &Connection, cut_ms: i64) -> Result<(usize, i64), ActivityError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    // Not past a row that stays: after a backwards clock step a newer row can carry an earlier
    // time, so a lower id may survive the cut and must still be copied.
    let top: i64 = tx.query_row(
        "SELECT MIN(
             COALESCE((SELECT MAX(id) FROM tool_activity WHERE source = 'local' AND at_ms <= ?1), 0),
             COALESCE((SELECT MIN(id) FROM tool_activity WHERE source = 'local' AND at_ms > ?1) - 1,
                      9223372036854775807))",
        [cut_ms],
        |r| r.get(0),
    )?;
    let n = tx.execute("DELETE FROM tool_activity WHERE at_ms <= ?1", [cut_ms])?;
    tx.commit()?;
    Ok((n, top))
}

/// Removes the content of `removal`'s origin (ADR-0022): the arguments and the fingerprint go
/// (a fingerprint of a service's content could confirm a guess). The row stays, saying that a
/// call happened. Idempotent.
pub fn remove_by_origin(conn: &Connection, removal: &Removal) -> rusqlite::Result<usize> {
    let rows: Vec<(i64, Option<String>)> = conn
        .prepare(
            "SELECT id, origins FROM tool_activity WHERE origins IS NOT NULL AND EXISTS \
             (SELECT 1 FROM json_each(tool_activity.origins) WHERE json_each.key = ?1)",
        )?
        .query_map([removal.origin().as_str()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut changed = 0;
    for (id, stored) in rows {
        let o = Origins::from_json(stored.as_deref())
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.to_string().into()))?;
        if !o.matches(removal) {
            continue;
        }
        changed += conn.execute(
            "UPDATE tool_activity SET arguments = NULL, fingerprint = NULL, result_text = NULL, \
             result_fingerprint = NULL, origins = NULL WHERE id = ?1",
            [id],
        )?;
    }
    Ok(changed)
}

/// Origins in the rows, with their oldest time and lowest generation.
pub fn origins_present(conn: &Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>> {
    let mut all = Origins::new();
    let mut stmt = conn.prepare("SELECT origins FROM tool_activity WHERE origins IS NOT NULL")?;
    for stored in stmt.query_map([], |r| r.get::<_, Option<String>>(0))? {
        all = all.union(
            &Origins::from_json(stored?.as_deref())
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.to_string().into()))?,
        );
    }
    Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::migrations() {
            c.execute_batch(m).unwrap();
        }
        // The app's database has this (dn-store); an origin's revocation is read from it.
        c.execute_batch(
            "CREATE TABLE store_origin_generations (origin TEXT PRIMARY KEY NOT NULL,
                generation INTEGER NOT NULL, revoked_up_to INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL);",
        )
        .unwrap();
        c
    }

    fn node_row(id: i64, at_ms: i64, title: &str, risk: &str) -> Row {
        Row {
            id,
            at_ms,
            capability_id: format!("mcp.s.{title}"),
            title: title.into(),
            server_id: "s".into(),
            risk: risk.into(),
            who_kind: "addon".into(),
            who_id: Some("brief".into()),
            who_name: Some("Brief".into()),
            job_name: Some("morning".into()),
            approval: Some("held".into()),
            via_device: Some("Work laptop".into()),
            result: "done".into(),
            reason: None,
            arguments: Some("{\"q\":1}".into()),
            fingerprint: None,
            origins: None,
        }
    }

    #[test]
    fn a_nodes_rows_are_copied_once_with_their_source_and_the_cursor_moves_with_them() {
        let c = db();
        let now = 100 * DAY_MS;
        let rows = [
            node_row(1, now - 1000, "one", "Read"),
            node_row(2, now - 500, "two", "Sensitive"),
            // Past the 90 days: not copied, but the cursor passes it.
            node_row(3, now - 91 * DAY_MS, "old", "Read"),
        ];
        assert_eq!(import_node_rows(&c, "node-a", &rows, now).unwrap(), 2);
        assert_eq!(node_state(&c, "node-a").unwrap(), (3, None));
        let shown = list(&c, &Filter::default(), 10).unwrap();
        assert_eq!(shown.len(), 2);
        assert!(shown.iter().all(|e| e.source == "node-a"));
        let two = shown.iter().find(|e| e.title == "two").unwrap();
        assert_eq!(two.arguments, None, "a Sensitive call's text isn't kept");
        assert_eq!(two.via_device.as_deref(), Some("Work laptop"));
        // Another page after the cursor adds to it.
        assert_eq!(
            import_node_rows(&c, "node-a", &[node_row(4, now, "four", "Read")], now).unwrap(),
            1
        );
        assert_eq!(node_state(&c, "node-a").unwrap().0, 4);
        // A Node's own export never includes copies.
        let (mine, _) = export_after(&c, 0, 10, 1 << 20).unwrap();
        assert!(mine.is_empty());
    }

    #[test]
    fn the_node_filter_lists_only_a_nodes_rows_and_the_others_leave_them_out() {
        let c = db();
        let now = 100 * DAY_MS;
        import_node_rows(
            &c,
            "node-a",
            &[node_row(1, now - 10, "theirs", "Read")],
            now,
        )
        .unwrap();
        let mut mine = entry(RiskTier::Read, serde_json::json!({}));
        mine.title = "mine".into();
        mine.who = Who::Addon {
            id: "d".into(),
            name: "D".into(),
            job: None,
        };
        record(&c, &mine, now).unwrap();
        let titles = |kind: Option<&str>| {
            let f = Filter {
                who_kind: kind.map(str::to_string),
                ..Filter::default()
            };
            list(&c, &f, 10)
                .unwrap()
                .into_iter()
                .map(|e| e.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(Some("node")), ["theirs"]);
        assert_eq!(titles(Some("addon")), ["mine"]);
        assert!(titles(Some("chat")).is_empty(), "a Node's row is no chat's");
        assert_eq!(titles(None).len(), 2);
    }

    #[test]
    fn a_bad_row_copies_nothing_and_moves_no_cursor() {
        let c = db();
        let mut bad = node_row(2, 10, "bad", "Read");
        bad.who_kind = "chat".into();
        // A CHECK the table enforces: an unknown result is skipped before it gets there.
        let mut odd = node_row(3, 10, "odd", "Read");
        odd.result = "weird".into();
        assert_eq!(
            import_node_rows(&c, "n", &[node_row(1, 10, "ok", "Read"), bad, odd], 20).unwrap(),
            1
        );
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM tool_activity", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
        // A failure part-way rolls the page back with its cursor.
        c.execute_batch("CREATE TRIGGER stop BEFORE INSERT ON tool_activity WHEN NEW.title = 'boom' BEGIN SELECT RAISE(ABORT, 'no'); END;").unwrap();
        let before = node_state(&c, "n").unwrap();
        assert!(
            import_node_rows(
                &c,
                "n",
                &[
                    node_row(10, 10, "fine", "Read"),
                    node_row(11, 10, "boom", "Read")
                ],
                20
            )
            .is_err()
        );
        assert_eq!(node_state(&c, "n").unwrap(), before);
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM tool_activity", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "nothing of the failed page stayed");
    }

    fn node_entry(n: i64) -> NewEntry {
        NewEntry {
            who: Who::Addon {
                id: "brief".into(),
                name: "Brief".into(),
                job: None,
            },
            ..entry(RiskTier::Read, serde_json::json!({"n": n}))
        }
    }

    /// The whole of a Delete across two clocks: the Node's runs `skew_ms` ahead (or behind,
    /// negative) of this computer's. Rows the Node wrote before the Delete go and never come
    /// back; the one it wrote after is copied.
    fn delete_across_clocks(skew_ms: i64) {
        let desktop = db();
        let node = db();
        let d_now = dn_store::now_ms();
        let on_node = |real_offset_ms: i64| d_now + real_offset_ms + skew_ms;
        record(&node, &node_entry(1), on_node(-2000)).unwrap();
        record(&node, &node_entry(2), on_node(-1000)).unwrap();
        // This computer's copy of what the Node had, and the Delete.
        let (page, _) = export_after(&node, 0, 10, 1 << 20).unwrap();
        assert_eq!(import_node_rows(&desktop, "n", &page, d_now).unwrap(), 2);
        delete_all(&desktop).unwrap();
        let (_, to_tell) = node_state(&desktop, "n").unwrap();
        let deleted = to_tell.expect("to be told");
        // After the Delete, the Node writes another row: a second after it, by the clock the
        // Delete was stamped with (`delete_all` reads the wall clock, which on a slow runner is
        // later than `d_now`).
        record(&node, &node_entry(3), deleted + 1000 + skew_ms).unwrap();
        // The Node is told half a second after the Delete, by this computer's clock; its own
        // clock then reads `on_node(500)`.
        let age = 500;
        let cut = cut_for(on_node(age + (deleted - d_now)), age);
        let (removed, up_to) = delete_before(&node, cut).unwrap();
        assert_eq!((removed, up_to), (2, 2), "skew {skew_ms}");
        node_dropped(&desktop, "n", deleted, up_to).unwrap();
        assert_eq!(node_state(&desktop, "n").unwrap(), (2, None));
        // The copy that follows holds the row after the Delete, and only that.
        let (page, _) = export_after(&node, 2, 10, 1 << 20).unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(
            import_node_rows(&desktop, "n", &page, deleted + 2000).unwrap(),
            1
        );
        let shown = list(&desktop, &Filter::default(), 10).unwrap();
        assert_eq!(shown.len(), 1, "skew {skew_ms}");
    }

    #[test]
    fn a_delete_reaches_a_node_whose_clock_is_ahead_or_behind() {
        for skew in [0, 3_600_000, -3_600_000, 86_400_000, -86_400_000] {
            delete_across_clocks(skew);
        }
    }

    #[test]
    fn a_clock_step_back_doesnt_let_the_cursor_pass_a_row_that_stays() {
        let node = db();
        record(&node, &node_entry(1), 1_000).unwrap();
        // The clock stepped back: a newer row (id 2) carries an earlier time than row 1... and
        // row 3 is stamped before the cut again.
        record(&node, &node_entry(2), 9_000).unwrap();
        record(&node, &node_entry(3), 1_500).unwrap();
        let (removed, up_to) = delete_before(&node, 2_000).unwrap();
        assert_eq!(removed, 2);
        assert_eq!(up_to, 1, "row 2 stays, so the cursor stops before it");
        let (rest, _) = export_after(&node, up_to, 10, 1 << 20).unwrap();
        assert_eq!(rest.len(), 1, "row 2 is still offered");
    }

    #[test]
    fn a_partial_drop_leaves_the_rows_after_the_cut_and_says_how_far_it_went() {
        let node = db();
        record(&node, &node_entry(1), 1_000).unwrap();
        record(&node, &node_entry(2), 2_000).unwrap();
        record(&node, &node_entry(3), 3_000).unwrap();
        assert_eq!(delete_before(&node, 2_000).unwrap(), (2, 2));
        let (left, _) = export_after(&node, 0, 10, 1 << 20).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(delete_before(&node, 0).unwrap(), (0, 0));
        assert_eq!(cut_for(10_000, 2_500), 7_500);
        assert_eq!(cut_for(10_000, -5), 10_000, "an age is never negative");
    }

    #[test]
    fn delete_activity_tells_each_node_and_a_page_in_flight_is_not_kept() {
        let c = db();
        let now = dn_store::now_ms();
        import_node_rows(&c, "n", &[node_row(5, now - 10, "a", "Read")], now).unwrap();
        assert_eq!(delete_all(&c).unwrap(), 1);
        let (after, to_tell) = node_state(&c, "n").unwrap();
        let t = to_tell.expect("to be told");
        assert_eq!(after, 5);
        // A page asked for before the Delete (in flight) is not kept, whatever its rows say.
        assert_eq!(
            import_node_rows(&c, "n", &[node_row(6, now + 50, "b", "Read")], now + 60).unwrap(),
            0
        );
        node_dropped(&c, "n", t, 6).unwrap();
        assert_eq!(node_state(&c, "n").unwrap(), (6, None));
        assert_eq!(
            import_node_rows(&c, "n", &[node_row(7, now + 100, "new", "Read")], now + 200).unwrap(),
            1
        );
        // Forgetting a Node removes its copies and its cursor.
        assert_eq!(forget_node(&c, "n").unwrap(), 1);
        assert_eq!(node_state(&c, "n").unwrap().0, 0);
    }

    #[test]
    fn a_delete_pressed_while_a_node_is_being_told_is_still_to_be_told() {
        let c = db();
        let now = dn_store::now_ms();
        // The Node has a cursor row already.
        import_node_rows(&c, "n", &[node_row(1, now - 10, "a", "Read")], now).unwrap();
        delete_all(&c).unwrap();
        let t1 = node_state(&c, "n").unwrap().1.unwrap();
        // The Node is being told up to t1; the person deletes again meanwhile.
        std::thread::sleep(std::time::Duration::from_millis(3));
        delete_all(&c).unwrap();
        node_dropped(&c, "n", t1, 1).unwrap();
        let still = node_state(&c, "n").unwrap().1;
        assert!(still.is_some_and(|t2| t2 > t1), "the later Delete stays");
    }

    #[test]
    fn delete_all_local_data_still_tells_the_node_and_nothing_old_comes_back() {
        let c = db();
        let now = dn_store::now_ms();
        import_node_rows(&c, "n", &[node_row(5, now - 10, "a", "Read")], now).unwrap();
        delete_everything(&c).unwrap();
        let (after, to_tell) = node_state(&c, "n").unwrap();
        let t = to_tell.expect("the Node is still to be told");
        assert_eq!(after, 0, "the cursor starts again");
        // The Node dropped its rows 1 to 5; the next page starts after them.
        node_dropped(&c, "n", t, 5).unwrap();
        assert_eq!(node_state(&c, "n").unwrap(), (5, None));
        // Its old rows are asked for no more, and offered ones at or before the cursor are
        // refused as a page that doesn't start where it was asked to.
        let old = [node_row(1, now - 1000, "x", "Read")];
        assert!(import_node_rows(&c, "n", &old, now + 1).is_err());
        assert!(list(&c, &Filter::default(), 10).unwrap().is_empty());
    }

    #[test]
    fn a_token_cut_part_way_is_hidden_and_other_cut_text_is_kept() {
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let half = &token[..24];
        let text = format!("{{\"note\":\"call with {half}… (cut)");
        // Through the import, with a Node that didn't redact before cutting.
        let c = db();
        let now = dn_store::now_ms();
        let mut row = node_row(1, now - 5, "cut", "Read");
        row.arguments = Some(text);
        import_node_rows(&c, "n", &[row], now).unwrap();
        let shown = list(&c, &Filter::default(), 10).unwrap();
        let args = shown[0].arguments.clone().unwrap();
        assert!(!args.contains(half) && args.contains("(cut)"), "{args}");
    }

    #[test]
    fn a_page_the_node_already_cut_still_has_its_tokens_removed_and_stays_visible() {
        let c = db();
        let now = dn_store::now_ms();
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let mut cut = node_row(1, now - 5, "cut", "Read");
        cut.arguments = Some(format!("{{\"note\":\"{token} and more text… (cut)"));
        import_node_rows(&c, "n", &[cut], now).unwrap();
        let shown = list(&c, &Filter::default(), 10).unwrap();
        let args = shown[0].arguments.clone().expect("not silently dropped");
        assert!(!args.contains(&token), "{args}");
        assert!(args.contains("(cut)"));
    }

    #[test]
    fn a_node_paired_later_is_told_only_up_to_the_delete() {
        let c = db();
        assert_eq!(node_state(&c, "fresh").unwrap(), (0, None));
        delete_all(&c).unwrap();
        let t = node_state(&c, "fresh").unwrap().1.unwrap();
        node_dropped(&c, "fresh", t, 0).unwrap();
        assert_eq!(node_state(&c, "fresh").unwrap(), (0, None));
        // Another Node, paired a long time later, is told the same time: no more.
        assert_eq!(node_state(&c, "later").unwrap().1, Some(t));
    }

    #[test]
    fn a_node_row_is_held_to_what_this_computer_would_accept() {
        let c = db();
        let now = dn_store::now_ms();
        // A Node's chat rows can't sit under, or go with, a chat here.
        let mut chat = node_row(1, now - 5, "chat", "Read");
        chat.who_kind = "chat".into();
        chat.who_id = Some("c1".into());
        // A time in the future is held to now (plus a small allowance), so the sweep gets it.
        let future = node_row(2, now + 400 * DAY_MS, "future", "Read");
        // Arguments are redacted here again, whatever the Node says.
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let mut leaky = node_row(3, now - 4, "leaky", "Read");
        leaky.arguments = Some(format!(r#"{{"note":"{token}","n":1}}"#));
        // A revoked connection's rows aren't written.
        let gmail = OriginId::new("mcp:gmail").unwrap();
        c.execute(
            "INSERT INTO store_origin_generations (origin, generation, revoked_up_to, updated_at)
             VALUES ('mcp:gmail', 2, 1, 0)",
            [],
        )
        .unwrap();
        let mut revoked = node_row(4, now - 3, "revoked", "Read");
        revoked.origins = Origins::one(
            gmail.clone(),
            Stamp {
                generation: 1,
                first_at_ms: 5,
            },
        )
        .to_json();
        let mut fresh = node_row(5, now - 2, "after", "Read");
        fresh.origins = Origins::one(
            gmail,
            Stamp {
                generation: 2,
                first_at_ms: 5,
            },
        )
        .to_json();
        let page = [chat, future, leaky, revoked, fresh];
        assert_eq!(import_node_rows(&c, "n", &page, now).unwrap(), 3);
        let shown = list(&c, &Filter::default(), 10).unwrap();
        let titles: Vec<&str> = shown.iter().map(|e| e.title.as_str()).collect();
        assert!(!titles.contains(&"chat") && !titles.contains(&"revoked"));
        let future = shown.iter().find(|e| e.title == "future").unwrap();
        assert!(future.at_ms <= now + FUTURE_ALLOWANCE_MS);
        let leaky = shown.iter().find(|e| e.title == "leaky").unwrap();
        assert!(!format!("{leaky:?}").contains(&token));
        assert!(leaky.arguments.is_some(), "the rest of the arguments stays");
    }

    #[test]
    fn a_page_the_desktop_cant_trust_is_refused_or_trimmed() {
        let c = db();
        // Text that isn't an origin map would break removal later: that row isn't copied.
        let mut bad = node_row(1, 10, "bad", "Read");
        bad.origins = Some("x".into());
        let mut ok = node_row(2, 10, "ok", "Read");
        ok.origins = Origins::one(
            OriginId::new("mcp:gmail").unwrap(),
            Stamp {
                generation: 1,
                first_at_ms: 5,
            },
        )
        .to_json();
        let mut long = node_row(3, 10, "long", "Read");
        long.title = "t".repeat(5000);
        assert_eq!(import_node_rows(&c, "n", &[bad, ok, long], 20).unwrap(), 2);
        assert!(
            list(&c, &Filter::default(), 10)
                .unwrap()
                .iter()
                .all(|e| e.title.chars().count() <= 300)
        );
        // Rows must go up from the cursor, and a page is at most 25 rows.
        let again = [node_row(3, 10, "dup", "Read")];
        assert!(import_node_rows(&c, "n", &again, 20).is_err());
        let two = [node_row(9, 10, "a", "Read"), node_row(8, 10, "b", "Read")];
        assert!(import_node_rows(&c, "n", &two, 20).is_err());
        let many: Vec<Row> = (10..40).map(|i| node_row(i, 10, "m", "Read")).collect();
        assert!(import_node_rows(&c, "n", &many, 20).is_err());
        assert_eq!(node_state(&c, "n").unwrap().0, 3);
    }

    #[test]
    fn an_export_is_paged_by_rows_and_size_and_drops_a_sensitive_calls_text() {
        let c = db();
        for i in 0..5 {
            record(
                &c,
                &entry(RiskTier::Read, serde_json::json!({"n": i})),
                10 + i,
            )
            .unwrap();
        }
        record(
            &c,
            &entry(RiskTier::Sensitive, serde_json::json!({"s": 1})),
            20,
        )
        .unwrap();
        c.execute(
            "UPDATE tool_activity SET arguments = 'kept' WHERE risk = 'Sensitive'",
            [],
        )
        .unwrap();
        let (page, more) = export_after(&c, 0, 3, 1 << 20).unwrap();
        assert_eq!((page.len(), more), (3, true));
        let (rest, more) = export_after(&c, page[2].id, 10, 1 << 20).unwrap();
        assert_eq!((rest.len(), more), (3, false));
        assert!(rest.last().unwrap().arguments.is_none());
        // A byte budget still sends at least one row.
        let (one, more) = export_after(&c, 0, 10, 1).unwrap();
        assert_eq!((one.len(), more), (1, true));
    }

    fn with_output(risk: RiskTier, out: serde_json::Value) -> NewEntry {
        let mut e = entry(risk, serde_json::json!({"a": 1}));
        e.output = Some(out);
        e
    }

    #[test]
    fn a_result_is_kept_only_while_full_text_is_on_and_turning_it_off_takes_them_back() {
        let c = db();
        record(
            &c,
            &with_output(RiskTier::Read, serde_json::json!({"rows": 3})),
            1,
        )
        .unwrap();
        assert_eq!(list(&c, &Filter::default(), 1).unwrap()[0].output, None);
        set_keep_full_text(&c, true).unwrap();
        record(
            &c,
            &with_output(RiskTier::Read, serde_json::json!({"rows": 3})),
            2,
        )
        .unwrap();
        record(
            &c,
            &with_output(RiskTier::Sensitive, serde_json::json!({"body": "hi"})),
            3,
        )
        .unwrap();
        let rows = list(&c, &Filter::default(), 10).unwrap();
        assert_eq!(rows[0].output.as_deref(), Some("{\"body\":\"hi\"}"));
        assert_eq!(rows[0].output_fingerprint, None, "kept, so no fingerprint");
        assert_eq!(rows[1].output.as_deref(), Some("{\"rows\":3}"));
        set_keep_full_text(&c, false).unwrap();
        assert!(
            list(&c, &Filter::default(), 10)
                .unwrap()
                .iter()
                .all(|r| r.output.is_none())
        );
    }

    #[test]
    fn with_full_text_off_a_sensitive_result_leaves_a_fingerprint_and_others_nothing() {
        let c = db();
        record(
            &c,
            &with_output(RiskTier::Sensitive, serde_json::json!({"body": "hi"})),
            1,
        )
        .unwrap();
        record(
            &c,
            &with_output(RiskTier::Read, serde_json::json!({"body": "hi"})),
            2,
        )
        .unwrap();
        let rows = list(&c, &Filter::default(), 10).unwrap();
        assert!(rows[0].output.is_none() && rows[0].output_fingerprint.is_none());
        assert!(rows[1].output.is_none() && rows[1].output_fingerprint.is_some());
        assert_ne!(
            rows[1].output_fingerprint, rows[1].fingerprint,
            "of the result"
        );
    }

    #[test]
    fn a_result_is_cut_at_the_cap_and_says_so() {
        let c = db();
        set_keep_full_text(&c, true).unwrap();
        // Multi-byte text, so the cut must land on a character boundary.
        let big = "é".repeat(MAX_RESULT_BYTES);
        record(
            &c,
            &with_output(RiskTier::Read, serde_json::json!({ "t": big })),
            1,
        )
        .unwrap();
        let kept = list(&c, &Filter::default(), 1).unwrap()[0]
            .output
            .clone()
            .unwrap();
        assert!(kept.ends_with(CUT_MARKER));
        assert!(kept.len() <= MAX_RESULT_BYTES + CUT_MARKER.len());
    }

    #[test]
    fn a_huge_result_is_cut_before_it_is_queued_and_a_small_one_is_left_alone() {
        let small = serde_json::json!({"a": 1});
        assert_eq!(bound_output(small.clone()), small);
        let huge = serde_json::json!({"t": "x".repeat(10 * MAX_RESULT_BYTES)});
        let cut = bound_output(huge);
        let text = cut.as_str().expect("a string once cut");
        assert!(text.len() <= MAX_RESULT_BYTES + CUT_MARKER.len());
        assert!(text.ends_with(CUT_MARKER));
    }

    #[test]
    fn a_service_with_a_data_rule_keeps_no_result_and_a_removal_clears_any() {
        let c = db();
        set_keep_full_text(&c, true).unwrap();
        let origin = OriginId::new("mcp:mail").unwrap();
        let mut e = with_output(RiskTier::Read, serde_json::json!({"mail": "x"}));
        e.origins = Origins::one(
            origin.clone(),
            Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        );
        record(&c, &e, 1).unwrap();
        assert_eq!(list(&c, &Filter::default(), 1).unwrap()[0].output, None);
        // A row written before the rule existed: the removal takes its result.
        c.execute(
            "UPDATE tool_activity SET result_text = 'old', result_fingerprint = 'ab'",
            [],
        )
        .unwrap();
        remove_by_origin(
            &c,
            &Removal::Revoke {
                origin,
                up_to_generation: 1,
            },
        )
        .unwrap();
        let row = &list(&c, &Filter::default(), 1).unwrap()[0];
        assert_eq!(
            (row.output.as_ref(), row.output_fingerprint.as_ref()),
            (None, None)
        );
    }

    #[test]
    fn the_result_columns_are_added_to_a_database_that_already_has_rows() {
        let c = Connection::open_in_memory().unwrap();
        let all = crate::migrations();
        let before = &all[..all.len() - 2];
        for m in before {
            c.execute_batch(m).unwrap();
        }
        c.execute(
            "INSERT INTO tool_activity (at_ms, capability_id, title, server_id, risk, who_kind,
                 result) VALUES (5, 'mcp.s.t', 'T', 's', 'Read', 'chat', 'done')",
            [],
        )
        .unwrap();
        for m in &all[all.len() - 2..] {
            c.execute_batch(m).unwrap();
        }
        let rows = list(&c, &Filter::default(), 1).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].output.as_ref(), rows[0].output_fingerprint.as_ref()),
            (None, None)
        );
    }

    fn record(c: &Connection, e: &NewEntry, now: i64) -> Result<(), ActivityError> {
        super::record(c, e, now, Some("test-key"))
    }

    fn entry(risk: RiskTier, args: serde_json::Value) -> NewEntry {
        NewEntry {
            capability_id: "mcp.notes.save".into(),
            title: "Save note".into(),
            server_id: "notes".into(),
            risk: Some(risk),
            who: Who::Chat {
                id: Some("conv-1".into()),
            },
            approval: Some(Approval::ThisCall),
            outcome: Outcome::Done,
            reason: None,
            arguments: args,
            origins: Origins::new(),
            via_device: None,
            ledger_key: None,
            output: None,
        }
    }

    #[test]
    fn a_call_is_recorded_with_who_how_and_result() {
        let c = db();
        let mut e = entry(RiskTier::LowWrite, serde_json::json!({"text": "hello"}));
        e.who = Who::Addon {
            id: "digest".into(),
            name: "Digest".into(),
            job: Some("Morning".into()),
        };
        e.approval = Some(Approval::Held);
        record(&c, &e, 1_000).unwrap();
        let rows = list(&c, &Filter::default(), 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].who, e.who);
        assert_eq!(rows[0].approval, Some(Approval::Held));
        assert_eq!(rows[0].outcome, Outcome::Done);
        assert_eq!(rows[0].arguments.as_deref(), Some(r#"{"text":"hello"}"#));
        assert_eq!(rows[0].fingerprint, None, "only a sensitive tool has one");
    }

    #[test]
    fn a_token_the_model_pasted_is_not_kept_but_the_rest_of_the_call_is() {
        let c = db();
        let token = format!("{}{}", "ghp_", "a1B2".repeat(9));
        let mut e = entry(
            RiskTier::LowWrite,
            serde_json::json!({"note": format!("deploy with {token}"), "password": "hunter2", "n": 1}),
        );
        e.server_id = "inproc".into();
        record(&c, &e, 1).unwrap();
        let rows = list(&c, &Filter::default(), 10).unwrap();
        let kept = rows[0].arguments.as_deref().unwrap();
        assert!(
            !kept.contains(&token) && !kept.contains("hunter2"),
            "{kept}"
        );
        assert!(
            kept.contains("deploy with [redacted]") && kept.contains("\"n\":1"),
            "{kept}"
        );
    }

    #[test]
    fn a_token_cut_by_the_length_limit_is_redacted_first() {
        let c = db();
        let token = format!("{}{}", "ghp_", "a1B2".repeat(9));
        let pad = "x ".repeat(MAX_ARGUMENT_CHARS / 2 - 10);
        record(
            &c,
            &entry(
                RiskTier::Read,
                serde_json::json!({"t": format!("{pad}{token}")}),
            ),
            1,
        )
        .unwrap();
        let rows = list(&c, &Filter::default(), 10).unwrap();
        assert!(!rows[0].arguments.as_deref().unwrap().contains("ghp_"));
    }

    #[test]
    fn a_sensitive_call_keeps_only_a_fingerprint_until_full_text_is_turned_on() {
        let c = db();
        let args = serde_json::json!({"to": "someone", "amount": 5});
        record(&c, &entry(RiskTier::Sensitive, args.clone()), 1).unwrap();
        let first = list(&c, &Filter::default(), 10).unwrap();
        assert_eq!(first[0].arguments, None);
        let print = first[0].fingerprint.clone().unwrap();
        // The same arguments give the same fingerprint; other arguments another.
        record(&c, &entry(RiskTier::Sensitive, args.clone()), 2).unwrap();
        record(
            &c,
            &entry(RiskTier::Sensitive, serde_json::json!({"to": "x"})),
            3,
        )
        .unwrap();
        let rows = list(&c, &Filter::default(), 10).unwrap();
        assert_eq!(rows[1].fingerprint.as_ref(), Some(&print));
        assert_ne!(rows[0].fingerprint.as_ref(), Some(&print));
        set_keep_full_text(&c, true).unwrap();
        record(&c, &entry(RiskTier::Sensitive, args), 4).unwrap();
        let rows = list(&c, &Filter::default(), 10).unwrap();
        assert!(rows[0].arguments.as_deref().unwrap().contains("someone"));
        // A non-sensitive tool always keeps its arguments.
        set_keep_full_text(&c, false).unwrap();
        record(&c, &entry(RiskTier::Read, serde_json::json!({"q": "x"})), 5).unwrap();
        assert!(
            list(&c, &Filter::default(), 1).unwrap()[0]
                .arguments
                .is_some()
        );
    }

    #[test]
    fn results_past_the_total_cap_lose_their_oldest_text_first() {
        let c = db();
        for (i, text) in ["aaaa", "bbbb", "cccc"].iter().enumerate() {
            c.execute(
                "INSERT INTO tool_activity (at_ms, capability_id, title, server_id, risk, who_kind,
                     result, result_text)
                 VALUES (?1, 'x', 'x', 's', 'Read', 'chat', 'done', ?2)",
                params![i as i64, text],
            )
            .unwrap();
        }
        // 12 bytes held; a cap of 8 keeps the newest two.
        assert_eq!(trim_results(&c, 8).unwrap(), 1);
        let kept: Vec<Option<String>> = c
            .prepare("SELECT result_text FROM tool_activity ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(kept, [None, Some("bbbb".into()), Some("cccc".into())]);
        assert_eq!(trim_results(&c, 8).unwrap(), 0, "nothing more to trim");
        assert_eq!(trim_results(&c, 0).unwrap(), 2);
    }

    #[test]
    fn the_fingerprint_is_an_hmac_under_the_key_and_absent_without_one() {
        let (a, b) = (db(), db());
        let e = entry(RiskTier::Sensitive, serde_json::json!({"to": "someone"}));
        super::record(&a, &e, 1, Some("key-one")).unwrap();
        super::record(&b, &e, 1, Some("key-two")).unwrap();
        let fp = |c: &Connection| {
            list(c, &Filter::default(), 1).unwrap()[0]
                .fingerprint
                .clone()
        };
        assert_eq!(fp(&a).as_ref().map(String::len), Some(16));
        assert_ne!(fp(&a), fp(&b), "another key gives another fingerprint");
        // No key (the keychain failed): no fingerprint, never a weaker one.
        let c = db();
        super::record(&c, &e, 1, None).unwrap();
        assert_eq!(fp(&c), None);
        assert_eq!(list(&c, &Filter::default(), 1).unwrap()[0].arguments, None);
    }

    #[test]
    fn turning_full_text_off_or_a_tool_turning_sensitive_blanks_the_arguments_kept() {
        let c = db();
        set_keep_full_text(&c, true).unwrap();
        record(
            &c,
            &entry(RiskTier::Sensitive, serde_json::json!({"a": 1})),
            1,
        )
        .unwrap();
        assert!(
            list(&c, &Filter::default(), 1).unwrap()[0]
                .arguments
                .is_some()
        );
        set_keep_full_text(&c, false).unwrap();
        assert_eq!(list(&c, &Filter::default(), 1).unwrap()[0].arguments, None);
        // A tool that was LowWrite and became Sensitive.
        record(
            &c,
            &entry(RiskTier::LowWrite, serde_json::json!({"a": 2})),
            2,
        )
        .unwrap();
        assert!(
            list(&c, &Filter::default(), 1).unwrap()[0]
                .arguments
                .is_some()
        );
        assert_eq!(blank_arguments(&c, "mcp.notes.save").unwrap(), 2);
        assert_eq!(list(&c, &Filter::default(), 1).unwrap()[0].arguments, None);
    }

    #[test]
    fn a_chat_takes_its_rows_and_aged_rows_go_without_a_new_call() {
        let c = db();
        record(&c, &entry(RiskTier::Read, serde_json::json!({})), 1_000).unwrap();
        let mut other = entry(RiskTier::Read, serde_json::json!({}));
        other.who = Who::Chat {
            id: Some("conv-2".into()),
        };
        record(&c, &other, 1_000).unwrap();
        assert_eq!(delete_for_conversation(&c, "conv-1").unwrap(), 1);
        assert_eq!(list(&c, &Filter::default(), 10).unwrap().len(), 1);
        assert_eq!(sweep(&c, 1_000 + RETENTION_DAYS * DAY_MS).unwrap(), 0);
        assert_eq!(sweep(&c, 1_001 + RETENTION_DAYS * DAY_MS).unwrap(), 1);
        assert!(list(&c, &Filter::default(), 10).unwrap().is_empty());
    }

    #[test]
    fn rows_older_than_ninety_days_are_dropped_when_a_call_is_recorded() {
        let c = db();
        let day = DAY_MS;
        record(&c, &entry(RiskTier::Read, serde_json::json!({})), 0).unwrap();
        record(&c, &entry(RiskTier::Read, serde_json::json!({})), 89 * day).unwrap();
        assert_eq!(list(&c, &Filter::default(), 10).unwrap().len(), 2);
        record(&c, &entry(RiskTier::Read, serde_json::json!({})), 91 * day).unwrap();
        let rows = list(&c, &Filter::default(), 10).unwrap();
        assert_eq!(rows.len(), 2, "the day-0 row is gone");
        assert!(rows.iter().all(|r| r.at_ms >= 89 * day));
    }

    #[test]
    fn delete_all_clears_the_rows_but_not_the_settings() {
        let c = db();
        set_keep_full_text(&c, true).unwrap();
        record(&c, &entry(RiskTier::Read, serde_json::json!({})), 1).unwrap();
        assert_eq!(delete_all(&c).unwrap(), 1);
        assert!(list(&c, &Filter::default(), 10).unwrap().is_empty());
        assert!(keep_full_text(&c).unwrap());
    }

    #[test]
    fn the_list_filters_by_who_result_and_text_and_pages_by_id() {
        let c = db();
        let mut a = entry(RiskTier::Read, serde_json::json!({}));
        a.title = "Search issues".into();
        a.server_id = "zeta".into();
        record(&c, &a, 1).unwrap();
        let mut b = entry(RiskTier::LowWrite, serde_json::json!({}));
        b.who = Who::Addon {
            id: "p".into(),
            name: "Digest".into(),
            job: None,
        };
        b.outcome = Outcome::Refused;
        b.reason = Some("You said no".into());
        record(&c, &b, 2).unwrap();
        let only = |f: Filter| list(&c, &f, 10).unwrap();
        assert_eq!(
            only(Filter {
                who_kind: Some("addon".into()),
                ..Default::default()
            })
            .len(),
            1
        );
        assert_eq!(
            only(Filter {
                outcome: Some(Outcome::Refused),
                ..Default::default()
            })
            .len(),
            1
        );
        assert_eq!(
            only(Filter {
                text: Some("search".into()),
                ..Default::default()
            })
            .len(),
            1
        );
        assert_eq!(
            only(Filter {
                text: Some("100%".into()),
                ..Default::default()
            })
            .len(),
            0
        );
        // A chat the app named (its title matched) is found, and so is a server id.
        let found = only(Filter {
            text: Some("planning".into()),
            chat_ids: vec!["conv-1".into()],
            ..Default::default()
        });
        assert_eq!(found.len(), 1);
        assert!(matches!(&found[0].who, Who::Chat { id: Some(i) } if i == "conv-1"));
        assert_eq!(
            only(Filter {
                text: Some("planning".into()),
                ..Default::default()
            })
            .len(),
            0
        );
        assert_eq!(
            only(Filter {
                text: Some("zeta".into()),
                ..Default::default()
            })
            .len(),
            1
        );
        let newest = only(Filter::default())[0].id;
        assert_eq!(
            only(Filter {
                before_id: Some(newest),
                ..Default::default()
            })
            .len(),
            1
        );
    }

    #[test]
    fn a_removed_origin_takes_the_arguments_and_fingerprint_and_keeps_the_row() {
        let c = db();
        let origin = OriginId::new("mcp:gmail").unwrap();
        let mut e = entry(RiskTier::Read, serde_json::json!({"q": "from:boss"}));
        e.origins = Origins::one(
            origin.clone(),
            Stamp {
                generation: 1,
                first_at_ms: 10,
            },
        );
        record(&c, &e, 10).unwrap();
        record(
            &c,
            &entry(RiskTier::Read, serde_json::json!({"q": "plain"})),
            11,
        )
        .unwrap();
        assert_eq!(origins_present(&c).unwrap().len(), 1);
        let removal = Removal::Revoke {
            origin,
            up_to_generation: 1,
        };
        assert_eq!(remove_by_origin(&c, &removal).unwrap(), 1);
        let rows = list(&c, &Filter::default(), 10).unwrap();
        assert_eq!(rows.len(), 2);
        let tagged = rows.iter().find(|r| r.arguments.is_none()).unwrap();
        assert_eq!(tagged.fingerprint, None);
        assert!(
            rows.iter()
                .any(|r| r.arguments.as_deref() == Some(r#"{"q":"plain"}"#))
        );
        assert!(origins_present(&c).unwrap().is_empty());
        assert_eq!(remove_by_origin(&c, &removal).unwrap(), 0, "idempotent");
    }

    #[test]
    fn long_arguments_are_cut_and_say_so() {
        let c = db();
        let long = "x".repeat(MAX_ARGUMENT_CHARS * 2);
        record(
            &c,
            &entry(RiskTier::Read, serde_json::json!({"t": long})),
            1,
        )
        .unwrap();
        let args = list(&c, &Filter::default(), 1).unwrap()[0]
            .arguments
            .clone()
            .unwrap();
        assert!(args.ends_with("… (cut)"));
        assert!(args.chars().count() < MAX_ARGUMENT_CHARS + 20);
    }
}
