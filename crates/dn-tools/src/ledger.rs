//! Side-effect ledger (T-CON-03), ported semantics from the the earlier codebase's `run_side_effects` ledger:
//! `claim → running → succeeded | failed | unknown`.
//!
//! - Replaying a **succeeded** key returns the cached output (no second side effect).
//! - A **running** key blocks (another attempt is in flight).
//! - A **failed** key may be claimed again (a new attempt): the side effect did not happen.
//! - An **unknown** key (interrupted, cancelled, dropped or timed out mid-call: the side
//!   effect may or may not have happened) refuses new claims until the user decides with
//!   [`resolve`].
//! - Reads are not recorded (unkeyed).
//!
//! Functions take a `&rusqlite::Connection` the app passes in; tables are prefixed
//! `tool_ledger_` and created by [`migrations`], which `dn-store` composes.

use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

/// Schema migrations for this crate, applied in order by `dn-store`.
pub fn migrations() -> &'static [&'static str] {
    &[
        r#"
CREATE TABLE IF NOT EXISTS tool_ledger_runs (
    idempotency_key TEXT PRIMARY KEY NOT NULL,
    capability_id   TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    arguments_json  TEXT NOT NULL,
    status          TEXT NOT NULL CHECK (status IN ('running', 'succeeded', 'failed', 'unknown')),
    output_json     TEXT,
    error           TEXT,
    attempts        INTEGER NOT NULL DEFAULT 1,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS tool_ledger_runs_conversation
    ON tool_ledger_runs (conversation_id, created_at_ms);
CREATE INDEX IF NOT EXISTS tool_ledger_runs_unknown
    ON tool_ledger_runs (status) WHERE status = 'unknown';
"#,
        // The origins of a call to a server with a data rule (ADR-0022): its arguments and
        // output are that service's content, removed with it.
        "ALTER TABLE tool_ledger_runs ADD COLUMN origins TEXT;",
        // The activity list (#897).
        crate::activity::MIGRATION,
        // A keyed hash of the raw arguments (#968): `arguments_json` holds the redacted copy,
        // and the check that a key isn't reused with other arguments compares hashes.
        "ALTER TABLE tool_ledger_runs ADD COLUMN arguments_hash TEXT;",
        // Set by a build that keys a field-derived call by a hash of its value (#972): a row
        // without it (an older build wrote it) still holds the raw value in its key.
        "ALTER TABLE tool_ledger_runs ADD COLUMN key_hashed INTEGER;",
        // The device that answered a held call, as named when it answered (#940).
        "ALTER TABLE tool_activity ADD COLUMN via_device TEXT;",
        // Per paired Node: the last of its activity rows copied here, and up to when it was
        // told to drop its rows (#940).
        crate::activity::NODE_MIGRATION,
        // What a chat read from outside, for the rest of the chat (ADR-0033 §3.5): the kind
        // and our own name for the source, never what was read.
        "CREATE TABLE IF NOT EXISTS tool_ledger_chat_reads (
            scope TEXT NOT NULL,
            kind  TEXT NOT NULL,
            name  TEXT NOT NULL,
            PRIMARY KEY (scope, kind, name)
        );",
        // The ledger row an activity row belongs to, so a call with an unknown outcome shows
        // as waiting for the person's answer, and as what they said afterwards.
        "ALTER TABLE tool_activity ADD COLUMN ledger_key TEXT;",
        // When the person answered "did this happen?" for an unknown row. Set only by
        // [`resolve`], cleared by [`reopen`] and when the call runs again: what a tool says
        // in its own error can never look like the person's answer.
        "ALTER TABLE tool_ledger_runs ADD COLUMN resolved_at_ms INTEGER;",
        // What a call returned, kept with full text on (the activity list's Output block).
        "ALTER TABLE tool_activity ADD COLUMN result_text TEXT;",
        "ALTER TABLE tool_activity ADD COLUMN result_fingerprint TEXT;",
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Running,
    Succeeded,
    Failed,
    /// Outcome not known; blocks re-runs until [`resolve`]d.
    Unknown,
}

impl RunStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
    fn parse(s: &str) -> Result<Self, LedgerError> {
        match s {
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "unknown" => Ok(Self::Unknown),
            other => Err(LedgerError::Corrupt(format!("unknown status `{other}`"))),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("ledger row is corrupt: {0}")]
    Corrupt(String),
    #[error("idempotency key `{0}` was reused with different arguments")]
    ArgumentsMismatch(String),
    #[error("idempotency key `{0}` is not running")]
    NotRunning(String),
    #[error("idempotency key `{0}` has no unknown outcome to resolve")]
    NotUnknown(String),
    #[error("idempotency key `{0}` has no answer of the person's to take back")]
    NotSettled(String),
    #[error("couldn't stamp the call's origin: {0}")]
    Origin(String),
    /// The text couldn't be scanned for secrets, so nothing of it is stored (#968).
    #[error("couldn't remove secrets from the {0}, so it wasn't stored")]
    Redaction(&'static str),
    /// A row from before arguments were hashed; [`protect_legacy`] hasn't run on it yet.
    #[error("idempotency key `{0}` was stored before its arguments were protected")]
    Unprotected(String),
}

/// The keyed hash of `arguments` (HMAC-SHA256 under `args_key`, hex): what the ledger
/// compares in place of the raw arguments.
fn arguments_hash(args_key: &str, arguments: &serde_json::Value) -> Result<String, LedgerError> {
    let k = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, args_key.as_bytes());
    let text = canonical(arguments);
    Ok(aws_lc_rs::hmac::sign(&k, text.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The keyed hash of a tool's idempotency value (HMAC-SHA256 under `args_key`, hex): what a
/// key holds in place of the value, which may be a secret. A separate domain from
/// [`arguments_hash`], so the two never match each other.
pub fn idempotency_value_hash(args_key: &str, value: &str) -> String {
    let k = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, args_key.as_bytes());
    let mut text = b"idempotency-value\0".to_vec();
    text.extend_from_slice(value.as_bytes());
    aws_lc_rs::hmac::sign(&k, &text)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `v` as canonical JSON text (see [`arguments_hash`]).
pub fn canonical_text(v: &serde_json::Value) -> String {
    canonical(v)
}

/// Splits a field-derived key `<cap>|<scope>|field:<name>=<value>` into what comes before
/// the value and the value; `None` for a call-id key.
fn split_field_key(key: &str) -> Option<(&str, &str)> {
    let at = key.find("|field:")?;
    let eq = at + key[at..].find('=')?;
    Some((&key[..=eq], &key[eq + 1..]))
}

/// `v` as JSON text with every object's keys in order, so the same value always hashes the
/// same (whatever order the map type keeps).
fn canonical(v: &serde_json::Value) -> String {
    use serde_json::Value;
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let fields: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::String(k.clone()), canonical(&m[k])))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

/// Whether the arguments stored under `key` differ from `arguments` (by hash). `false` when
/// there is no row. A row stored before hashing is refused: [`protect_legacy`] comes first.
pub fn arguments_differ(
    conn: &Connection,
    args_key: &str,
    key: &str,
    arguments: &serde_json::Value,
) -> Result<bool, LedgerError> {
    let stored: Option<Option<String>> = conn
        .query_row(
            "SELECT arguments_hash FROM tool_ledger_runs WHERE idempotency_key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?;
    match stored {
        None => Ok(false),
        Some(None) => Err(LedgerError::Unprotected(key.to_owned())),
        Some(Some(h)) => Ok(h != arguments_hash(args_key, arguments)?),
    }
}

/// Whether any row has a real hash (not unset, `removed` or `unreadable`): a key that made
/// them exists, and a new one must not replace it.
pub fn has_hashed_rows(conn: &Connection) -> Result<bool, LedgerError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM tool_ledger_runs
         WHERE arguments_hash IS NOT NULL AND length(arguments_hash) = 64)",
        [],
        |r| r.get(0),
    )?)
}

/// `arguments` with secrets removed, as stored and shown.
fn redacted_arguments(arguments: &serde_json::Value) -> Result<String, LedgerError> {
    let v = crate::redact::redact(arguments.clone()).ok_or(LedgerError::Redaction("arguments"))?;
    Ok(serde_json::to_string(&v)?)
}

/// `output` as stored for replay: token shapes replaced, field names left alone, so a
/// replayed page token or id survives.
fn redacted_output(output: &serde_json::Value) -> Result<String, LedgerError> {
    let v = crate::redact::redact_tokens(output.clone()).ok_or(LedgerError::Redaction("output"))?;
    Ok(serde_json::to_string(&v)?)
}

/// Outcome of [`claim`].
#[derive(Clone, Debug, PartialEq)]
pub enum Claim {
    /// This caller owns the attempt; it must call [`succeed`] or [`fail`].
    Acquired { attempt: u32 },
    /// Already succeeded; here is the cached output. Do not run again.
    Replay { output: serde_json::Value },
    /// Another attempt is running.
    InFlight,
    /// An earlier attempt has an unknown outcome; the user must [`resolve`] it first.
    OutcomeUnknown { error: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LedgerEntry {
    pub idempotency_key: String,
    pub capability_id: String,
    pub conversation_id: String,
    pub arguments: serde_json::Value,
    pub status: RunStatus,
    pub output: Option<serde_json::Value>,
    pub error: Option<String>,
    pub attempts: u32,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Look up a key without changing it.
pub fn get(conn: &Connection, key: &str) -> Result<Option<LedgerEntry>, LedgerError> {
    let row = conn
        .query_row(
            "SELECT idempotency_key, capability_id, conversation_id, arguments_json, status,
                    output_json, error, attempts, created_at_ms, updated_at_ms
             FROM tool_ledger_runs WHERE idempotency_key = ?1",
            params![key],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, u32>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                ))
            },
        )
        .optional()?;
    row.map(|(k, cap, conv, args, status, out, err, attempts, c, u)| {
        Ok(LedgerEntry {
            idempotency_key: k,
            capability_id: cap,
            conversation_id: conv,
            arguments: serde_json::from_str(&args)?,
            status: RunStatus::parse(&status)?,
            output: out.map(|o| serde_json::from_str(&o)).transpose()?,
            error: err,
            attempts,
            created_at_ms: c,
            updated_at_ms: u,
        })
    })
    .transpose()
}

/// Atomically claim `key` for a new attempt (see module docs for the state machine).
pub fn claim(
    conn: &Connection,
    args_key: &str,
    key: &str,
    capability_id: &str,
    conversation_id: &str,
    arguments: &serde_json::Value,
) -> Result<Claim, LedgerError> {
    claim_tagged(
        conn,
        args_key,
        key,
        capability_id,
        conversation_id,
        arguments,
        &Origins::new(),
    )
}

/// [`claim`] for a call to a server whose content carries `origins` (ADR-0022): the row
/// is stamped in the same write, so [`remove_by_origin`] finds it.
///
/// The row keeps the arguments redacted and a hash of them under `args_key`; a key claimed
/// again with other arguments is refused by comparing hashes (#968).
pub fn claim_tagged(
    conn: &Connection,
    args_key: &str,
    key: &str,
    capability_id: &str,
    conversation_id: &str,
    arguments: &serde_json::Value,
    origins: &Origins,
) -> Result<Claim, LedgerError> {
    let hash = arguments_hash(args_key, arguments)?;
    let stored_arguments = redacted_arguments(arguments)?;
    // IMMEDIATE takes the write lock up front, so two connections can't both read "absent"
    // and race to insert.
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    // Inside the write lock: a revocation between the stamp and this row would otherwise
    // leave the row of a revoked generation (ADR-0022 §3).
    if !origins.is_empty() {
        dn_store::retention::check_writable(&tx, origins)
            .map_err(|e| LedgerError::Origin(e.to_string()))?;
    }
    let existing = get(&tx, key)?;
    let now = now_ms();
    let claim = match existing {
        None => {
            tx.execute(
                "INSERT INTO tool_ledger_runs
                   (idempotency_key, capability_id, conversation_id, arguments_json, status,
                    attempts, created_at_ms, updated_at_ms, origins, arguments_hash, key_hashed)
                 VALUES (?1, ?2, ?3, ?4, 'running', 1, ?5, ?5, ?6, ?7, 1)",
                params![
                    key,
                    capability_id,
                    conversation_id,
                    stored_arguments,
                    now,
                    origins.to_json(),
                    hash
                ],
            )?;
            Claim::Acquired { attempt: 1 }
        }
        Some(e) => {
            let stored_hash: Option<String> = tx.query_row(
                "SELECT arguments_hash FROM tool_ledger_runs WHERE idempotency_key = ?1",
                params![key],
                |r| r.get(0),
            )?;
            match stored_hash {
                Some(h) if h == hash => {}
                Some(_) => return Err(LedgerError::ArgumentsMismatch(key.to_owned())),
                None => return Err(LedgerError::Unprotected(key.to_owned())),
            }
            match e.status {
                RunStatus::Succeeded => Claim::Replay {
                    output: e.output.unwrap_or(serde_json::Value::Null),
                },
                RunStatus::Running => Claim::InFlight,
                RunStatus::Unknown => Claim::OutcomeUnknown { error: e.error },
                RunStatus::Failed => {
                    let stored: Option<String> = tx.query_row(
                        "SELECT origins FROM tool_ledger_runs WHERE idempotency_key = ?1",
                        params![key],
                        |r| r.get(0),
                    )?;
                    let all = Origins::from_json(stored.as_deref())
                        .map_err(|e| LedgerError::Corrupt(e.to_string()))?
                        .union(origins);
                    tx.execute(
                        "UPDATE tool_ledger_runs
                         SET status = 'running', error = NULL, attempts = attempts + 1,
                             resolved_at_ms = NULL, updated_at_ms = ?2, origins = ?3
                         WHERE idempotency_key = ?1",
                        params![key, now, all.to_json()],
                    )?;
                    Claim::Acquired {
                        attempt: e.attempts + 1,
                    }
                }
            }
        }
    };
    tx.commit()?;
    Ok(claim)
}

/// An error or reason as stored: token shapes replaced. When that can't be done the text is
/// withheld and says so, since a failure still has to be recorded.
fn redacted_error(text: &str) -> String {
    match crate::redact::redact_tokens(serde_json::Value::String(text.to_owned())) {
        Some(serde_json::Value::String(t)) => t,
        _ => "[the error text was withheld: it couldn't be checked for secrets]".to_owned(),
    }
}

fn finish(
    conn: &Connection,
    key: &str,
    status: RunStatus,
    output: Option<&serde_json::Value>,
    error: Option<&str>,
) -> Result<(), LedgerError> {
    let output = output.map(redacted_output).transpose()?;
    let error = error.map(redacted_error);
    let n = conn.execute(
        "UPDATE tool_ledger_runs SET status = ?2, output_json = ?3, error = ?4, updated_at_ms = ?5
         WHERE idempotency_key = ?1 AND status = 'running'",
        params![key, status.as_str(), output, error, now_ms()],
    )?;
    if n == 0 {
        return Err(LedgerError::NotRunning(key.to_owned()));
    }
    Ok(())
}

/// Record success and cache `output` for replay.
pub fn succeed(
    conn: &Connection,
    key: &str,
    output: &serde_json::Value,
) -> Result<(), LedgerError> {
    finish(conn, key, RunStatus::Succeeded, Some(output), None)
}

/// Adds `origins` to a row's (ADR-0022): its stored output carries content from them.
pub fn add_origins(conn: &Connection, key: &str, origins: &Origins) -> Result<(), LedgerError> {
    if origins.is_empty() {
        return Ok(());
    }
    let stored: Option<String> = conn
        .query_row(
            "SELECT origins FROM tool_ledger_runs WHERE idempotency_key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let all = Origins::from_json(stored.as_deref())
        .map_err(|e| LedgerError::Corrupt(e.to_string()))?
        .union(origins);
    conn.execute(
        "UPDATE tool_ledger_runs SET origins = ?2 WHERE idempotency_key = ?1",
        params![key, all.to_json()],
    )?;
    Ok(())
}

/// Record a failure where the side effect did **not** happen; the key may be claimed again.
pub fn fail(conn: &Connection, key: &str, error: &str) -> Result<(), LedgerError> {
    finish(conn, key, RunStatus::Failed, None, Some(error))
}

/// Record that the attempt ended without a known outcome (see module docs).
pub fn mark_unknown(conn: &Connection, key: &str, reason: &str) -> Result<(), LedgerError> {
    finish(conn, key, RunStatus::Unknown, None, Some(reason))
}

/// At startup, mark rows left `running` by a previous process as `unknown` (`interrupted`).
/// They block re-runs until the user resolves them. Returns how many rows changed.
///
/// Each also gets a row in the activity list (the call never finished, so nothing wrote one),
/// so the person finds it there and answers whether it happened. It keeps no arguments: what
/// the tool's risk was isn't known here.
pub fn mark_interrupted(conn: &Connection) -> Result<usize, LedgerError> {
    let mut stmt = conn.prepare(
        "SELECT idempotency_key, capability_id, conversation_id, created_at_ms
         FROM tool_ledger_runs WHERE status = 'running'",
    )?;
    let running: Vec<(String, String, String, i64)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(stmt);
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    for (key, capability, scope, at) in running {
        let mut parts = capability.split('.');
        let server = parts.nth(1).unwrap_or_default().to_owned();
        let tool = capability
            .rsplit('.')
            .next()
            .unwrap_or(&capability)
            .replace('_', " ");
        let mut title = tool.chars();
        let title = title
            .next()
            .map(|c| c.to_uppercase().chain(title).collect::<String>())
            .unwrap_or_default();
        let entry = crate::activity::NewEntry {
            capability_id: capability,
            title,
            server_id: server,
            risk: None,
            who: crate::activity::Who::Chat {
                id: scope.strip_prefix("conv:").map(str::to_owned),
            },
            approval: None,
            outcome: crate::activity::Outcome::Failed,
            reason: Some("Almend closed before it answered".to_owned()),
            arguments: serde_json::Value::Null,
            origins: Default::default(),
            via_device: None,
            ledger_key: Some(key),
            output: None,
        };
        crate::activity::record_in(&tx, &entry, None, at, None)
            .map_err(|e| LedgerError::Corrupt(e.to_string()))?;
    }
    let n = tx.execute(
        "UPDATE tool_ledger_runs SET status = 'unknown', error = 'interrupted', updated_at_ms = ?1
         WHERE status = 'running'",
        params![now_ms()],
    )?;
    tx.commit()?;
    Ok(n)
}

/// The user's answer for an `unknown` row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "resolution", rename_all = "snake_case")]
pub enum Resolution {
    /// It happened. Future replays of this key return `output` (no re-run).
    Happened { output: serde_json::Value },
    /// It did not happen; the key may run again (with a new approval as policy requires).
    DidNotHappen,
}

/// What a row says in `error` once the person has settled it, so the Activity list can show
/// their answer and let them change it.
pub const RESOLVED_HAPPENED: &str = "resolved: happened";
pub const RESOLVED_NOT_HAPPENED: &str = "resolved: did not happen";

/// Takes the person's answer back: the row waits for an answer again. Only a row the person
/// settled is changed; a call's own result is never turned into an unknown one. Nothing runs.
pub fn reopen(conn: &Connection, key: &str) -> Result<(), LedgerError> {
    let n = conn.execute(
        "UPDATE tool_ledger_runs
         SET status = 'unknown', output_json = NULL, error = 'answer taken back',
             updated_at_ms = ?2, resolved_at_ms = NULL
         WHERE idempotency_key = ?1 AND resolved_at_ms IS NOT NULL
           AND status IN ('succeeded', 'failed')",
        params![key, now_ms()],
    )?;
    if n == 0 {
        return Err(LedgerError::NotSettled(key.to_owned()));
    }
    Ok(())
}

/// Resolve an `unknown` row (UI: "did this go through?").
pub fn resolve(conn: &Connection, key: &str, resolution: &Resolution) -> Result<(), LedgerError> {
    let (status, output, error) = match resolution {
        Resolution::Happened { output } => (
            RunStatus::Succeeded,
            Some(redacted_output(output)?),
            Some(RESOLVED_HAPPENED),
        ),
        Resolution::DidNotHappen => (RunStatus::Failed, None, Some(RESOLVED_NOT_HAPPENED)),
    };
    let n = conn.execute(
        "UPDATE tool_ledger_runs SET status = ?2, output_json = ?3, error = ?4, updated_at_ms = ?5,
             resolved_at_ms = ?5
         WHERE idempotency_key = ?1 AND status = 'unknown'",
        params![key, status.as_str(), output, error, now_ms()],
    )?;
    if n == 0 {
        return Err(LedgerError::NotUnknown(key.to_owned()));
    }
    Ok(())
}

/// How many rows have an unknown outcome.
pub fn count_unknown(conn: &Connection) -> Result<u32, LedgerError> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM tool_ledger_runs WHERE status = 'unknown'",
        [],
        |r| r.get(0),
    )?;
    Ok(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Key of an `unknown` row for `capability_id` in `scope` (the `conversation_id` column), if
/// any. While one exists, new calls to that capability in that scope are refused: the model
/// would otherwise retry with a fresh call id (= fresh key) and repeat the side effect.
pub fn unknown_in_scope(
    conn: &Connection,
    capability_id: &str,
    scope: &str,
) -> Result<Option<String>, LedgerError> {
    Ok(conn
        .query_row(
            "SELECT idempotency_key FROM tool_ledger_runs
             WHERE status = 'unknown' AND capability_id = ?1 AND conversation_id = ?2
             ORDER BY created_at_ms LIMIT 1",
            params![capability_id, scope],
            |r| r.get(0),
        )
        .optional()?)
}

/// Rows stored before arguments were hashed (#968): each gets its arguments redacted, its
/// output's token shapes replaced and a hash under `args_key`, once; then the raw copy is
/// gone and the check compares hashes only. Returns how many rows were changed.
pub fn protect_legacy(conn: &Connection, args_key: &str) -> Result<usize, LedgerError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let rows: Vec<(String, String, Option<String>, Option<String>)> = tx
        .prepare(
            "SELECT idempotency_key, arguments_json, output_json, error FROM tool_ledger_runs
             WHERE arguments_hash IS NULL",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    for (key, args, out, error) in &rows {
        let protected = (|| -> Result<_, LedgerError> {
            let args: serde_json::Value = serde_json::from_str(args)?;
            let out = out
                .as_deref()
                .map(serde_json::from_str::<serde_json::Value>)
                .transpose()?
                .as_ref()
                .map(redacted_output)
                .transpose()?;
            Ok((
                redacted_arguments(&args)?,
                arguments_hash(args_key, &args)?,
                out,
            ))
        })();
        // A row that can't be read or checked keeps none of its text and is marked, so one
        // bad row doesn't leave every other row raw. Its hash matches no arguments.
        let (args, hash, out) = protected.unwrap_or_else(|_| {
            (
                "\"[withheld]\"".to_owned(),
                "unreadable".to_owned(),
                out.as_ref().map(|_| "\"[withheld]\"".to_owned()),
            )
        });
        tx.execute(
            "UPDATE tool_ledger_runs SET arguments_json = ?2, arguments_hash = ?3, output_json = ?4,
                 error = ?5
             WHERE idempotency_key = ?1",
            params![key, args, hash, out, error.as_deref().map(redacted_error)],
        )?;
    }
    // Keys made from a field's raw value (#972): the value is replaced by its keyed hash.
    // Rows an older build wrote have no `key_hashed`, including ones written after a
    // downgrade, so each run finds them again.
    let field_keys: Vec<(String, String)> = tx
        .prepare(
            "SELECT idempotency_key, capability_id FROM tool_ledger_runs
             WHERE key_hashed IS NULL AND idempotency_key LIKE '%|field:%'",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut rekeyed = 0;
    for (key, cap) in field_keys {
        let Some((head, value)) = split_field_key(&key) else {
            continue;
        };
        let new = format!("{head}h:{}", idempotency_value_hash(args_key, value));
        let taken: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM tool_ledger_runs WHERE idempotency_key = ?1)",
            [&new],
            |r| r.get(0),
        )?;
        // The hashed row of the same call already exists (an older build wrote this one after
        // a downgrade): this one moves to a key nothing asks for, keeping its status, so an
        // unknown outcome still blocks. Never replaces the other.
        let new = if taken {
            format!("{cap}|removed:{}", dn_core::Id::new())
        } else {
            new
        };
        tx.execute(
            "UPDATE tool_ledger_runs SET idempotency_key = ?2, key_hashed = 1
             WHERE idempotency_key = ?1",
            params![key, new],
        )?;
        rekeyed += 1;
    }
    tx.commit()?;
    Ok(rows.len() + rekeyed)
}

/// Empties the write-ahead log, where the pages from before a rewrite still sit. `false`
/// when a reader kept it from finishing (the rows themselves are already rewritten).
pub fn clear_log(conn: &Connection) -> Result<bool, LedgerError> {
    let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    Ok(busy == 0)
}

/// Rows waiting for the user to resolve, oldest first.
pub fn list_unknown(conn: &Connection) -> Result<Vec<LedgerEntry>, LedgerError> {
    let mut stmt = conn.prepare(
        "SELECT idempotency_key FROM tool_ledger_runs WHERE status = 'unknown'
         ORDER BY created_at_ms, idempotency_key",
    )?;
    let keys: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    keys.iter()
        .filter_map(|k| get(conn, k).transpose())
        .collect()
}

/// Entries for one conversation, oldest first (audit view).
pub fn list_for_conversation(
    conn: &Connection,
    conversation_id: &str,
) -> Result<Vec<LedgerEntry>, LedgerError> {
    let mut stmt = conn.prepare(
        "SELECT idempotency_key FROM tool_ledger_runs WHERE conversation_id = ?1
         ORDER BY created_at_ms, idempotency_key",
    )?;
    let keys: Vec<String> = stmt
        .query_map(params![conversation_id], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    keys.iter()
        .filter_map(|k| get(conn, k).transpose())
        .collect()
}

/// Deletes the finished (`succeeded` / `failed`) rows of `scope` (the `conversation_id`
/// column, e.g. `conv:<id>`), for when that conversation is purged (T-STORE-11). `running`
/// and `unknown` rows stay: an unknown write must be resolved by the user first, then
/// [`delete_finished`] removes it. Returns how many rows were deleted.
pub fn delete_scope(conn: &Connection, scope: &str) -> Result<usize, LedgerError> {
    Ok(conn.execute(
        "DELETE FROM tool_ledger_runs
         WHERE conversation_id = ?1 AND status IN ('succeeded', 'failed')",
        params![scope],
    )?)
}

/// Records that `scope` read from `source`.
pub fn note_read(
    conn: &Connection,
    scope: &str,
    source: &crate::approval::ReadSource,
) -> Result<(), LedgerError> {
    conn.execute(
        "INSERT OR IGNORE INTO tool_ledger_chat_reads (scope, kind, name) VALUES (?1, ?2, ?3)",
        params![scope, source.kind.as_str(), source.name],
    )?;
    Ok(())
}

/// What `scope` read, oldest first. A row of a kind this build doesn't know is an error:
/// the chat would ask, never guess.
pub fn reads_of(
    conn: &Connection,
    scope: &str,
) -> Result<Vec<crate::approval::ReadSource>, LedgerError> {
    let mut st = conn
        .prepare("SELECT kind, name FROM tool_ledger_chat_reads WHERE scope = ?1 ORDER BY rowid")?;
    let rows = st.query_map(params![scope], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (kind, name) = row?;
        let kind = crate::approval::ReadKind::parse(&kind)
            .ok_or_else(|| {
                LedgerError::Corrupt(format!(
                    "what this chat read was saved by a newer version of the app (unknown kind `{kind}`); update the app"
                ))
            })?;
        out.push(crate::approval::ReadSource { kind, name });
    }
    Ok(out)
}

/// Forgets what `scope` (a deleted chat) or, with `None`, every chat read.
pub fn forget_reads(conn: &Connection, scope: Option<&str>) -> Result<(), LedgerError> {
    match scope {
        Some(s) => conn.execute(
            "DELETE FROM tool_ledger_chat_reads WHERE scope = ?1",
            params![s],
        )?,
        None => conn.execute("DELETE FROM tool_ledger_chat_reads", [])?,
    };
    Ok(())
}

/// Deletes one row if it is finished (`succeeded` / `failed`). Returns whether it did.
pub fn delete_finished(conn: &Connection, key: &str) -> Result<bool, LedgerError> {
    Ok(conn.execute(
        "DELETE FROM tool_ledger_runs
         WHERE idempotency_key = ?1 AND status IN ('succeeded', 'failed')",
        params![key],
    )? > 0)
}

/// Deletes every row ("Delete all local data"). Callers stop tool runs first.
pub fn delete_all(conn: &Connection) -> Result<usize, LedgerError> {
    Ok(conn.execute("DELETE FROM tool_ledger_runs", [])?)
}

/// Removes the content of `removal`'s origin from the ledger (ADR-0022). A row keeps its
/// status and attempts, and its key when the key is the run's call (a retry with that key
/// no longer matches its arguments and is refused, so the call is still never repeated);
/// its arguments, output and error become the removal's marker. A key made from an
/// argument's value (a tool's idempotency field) is that content too, so it's replaced:
/// a later call with the same value is no longer recognised as a repeat. A row still
/// `running` keeps its origins, so output written after this goes the next time the
/// removal runs (at start-up). Its hash becomes `removed`, which matches no arguments. Idempotent.
pub fn remove_by_origin(conn: &Connection, removal: &Removal) -> rusqlite::Result<usize> {
    let rows: Vec<(String, String, String, Option<String>)> = conn
        .prepare(
            "SELECT idempotency_key, capability_id, status, origins FROM tool_ledger_runs \
             WHERE origins IS NOT NULL AND EXISTS \
             (SELECT 1 FROM json_each(tool_ledger_runs.origins) WHERE json_each.key = ?1)",
        )?
        .query_map([removal.origin().as_str()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let marker = serde_json::Value::from(removal.marker()).to_string();
    let mut changed = 0;
    for (key, cap, status, stored) in rows {
        let o = Origins::from_json(stored.as_deref()).map_err(sql)?;
        if !o.matches(removal) {
            continue;
        }
        let kept = (status == RunStatus::Running.as_str()).then_some(stored);
        // See `Executor::idempotency_key`: `<cap>|<scope>|field:<name>=<value>`.
        let new_key = if key.contains("|field:") {
            format!("{cap}|removed:{}", dn_core::Id::new())
        } else {
            key.clone()
        };
        changed += conn.execute(
            "UPDATE tool_ledger_runs SET idempotency_key = ?5, arguments_json = ?2, \
                 arguments_hash = 'removed', \
                 output_json = CASE WHEN output_json IS NULL THEN NULL ELSE ?2 END, \
                 error = CASE WHEN error IS NULL THEN NULL ELSE ?3 END, origins = ?4 \
             WHERE idempotency_key = ?1",
            params![key, marker, removal.marker(), kept.flatten(), new_key],
        )?;
    }
    Ok(changed)
}

/// Origins in the ledger's rows, with their oldest time and lowest generation.
pub fn origins_present(conn: &Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>> {
    let mut all = Origins::new();
    let mut stmt =
        conn.prepare("SELECT origins FROM tool_ledger_runs WHERE origins IS NOT NULL")?;
    for stored in stmt.query_map([], |r| r.get::<_, Option<String>>(0))? {
        all = all.union(&Origins::from_json(stored?.as_deref()).map_err(sql)?);
    }
    Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
}

fn sql(e: impl std::fmt::Display) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(e.to_string().into())
}

/// A ledger with dn-store's origin tables, as in the app's database.
#[cfg(test)]
fn tagged_db() -> Connection {
    dn_store::open_in_memory(&[dn_store::MigrationSet::new("tool_ledger", migrations())]).unwrap()
}

#[cfg(test)]
pub(crate) fn test_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    for m in migrations() {
        conn.execute_batch(m).unwrap();
    }
    conn
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TEST_KEY: &str = "test-arguments-key";

    #[test]
    fn state_machine() {
        let db = test_db();
        let args = json!({"path": "a.txt"});
        assert_eq!(
            claim(&db, TEST_KEY, "k1", "mcp.fs.write", "c1", &args).unwrap(),
            Claim::Acquired { attempt: 1 }
        );
        assert_eq!(
            claim(&db, TEST_KEY, "k1", "mcp.fs.write", "c1", &args).unwrap(),
            Claim::InFlight
        );
        fail(&db, "k1", "boom").unwrap();
        assert_eq!(
            claim(&db, TEST_KEY, "k1", "mcp.fs.write", "c1", &args).unwrap(),
            Claim::Acquired { attempt: 2 }
        );
        succeed(&db, "k1", &json!({"ok": true})).unwrap();
        assert_eq!(
            claim(&db, TEST_KEY, "k1", "mcp.fs.write", "c1", &args).unwrap(),
            Claim::Replay {
                output: json!({"ok": true})
            }
        );
        assert!(succeed(&db, "k1", &json!(1)).is_err());
        assert!(matches!(
            claim(
                &db,
                TEST_KEY,
                "k1",
                "mcp.fs.write",
                "c1",
                &json!({"path": "b"})
            ),
            Err(LedgerError::ArgumentsMismatch(_))
        ));
        let entries = list_for_conversation(&db, "c1").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].attempts, 2);
    }

    fn shown(db: &Connection) -> crate::activity::Entry {
        let f = crate::activity::Filter::default();
        crate::activity::list(db, &f, 10).unwrap().remove(0)
    }

    #[test]
    fn an_interrupted_call_waits_for_an_answer_that_can_be_changed() {
        use crate::activity::Outcome;
        let db = test_db();
        claim(
            &db,
            TEST_KEY,
            "k9",
            "mcp.mail.send_mail",
            "conv:c1",
            &json!({"to": "x"}),
        )
        .unwrap();
        assert_eq!(count_unknown(&db).unwrap(), 0);
        assert_eq!(mark_interrupted(&db).unwrap(), 1);
        assert_eq!(count_unknown(&db).unwrap(), 1);
        let e = shown(&db);
        assert_eq!(
            (e.outcome, e.settle_key.as_deref()),
            (Outcome::Waiting, Some("k9"))
        );
        assert!(!e.confirmed);
        // The row's own words never reach the list, only a fixed reason.
        assert_eq!(e.title, "Send mail");

        let f = crate::activity::Filter {
            outcome: Some(Outcome::Waiting),
            ..Default::default()
        };
        assert_eq!(crate::activity::list(&db, &f, 10).unwrap().len(), 1);

        resolve(&db, "k9", &Resolution::DidNotHappen).unwrap();
        let e = shown(&db);
        assert_eq!((e.outcome, e.confirmed), (Outcome::NotDone, true));
        assert!(e.answered_at_ms.is_some() && e.reason.is_none());

        reopen(&db, "k9").unwrap();
        assert_eq!(shown(&db).outcome, Outcome::Waiting);
        assert_eq!(get(&db, "k9").unwrap().unwrap().status, RunStatus::Unknown);

        resolve(&db, "k9", &Resolution::Happened { output: json!({}) }).unwrap();
        let e = shown(&db);
        assert_eq!((e.outcome, e.confirmed), (Outcome::Done, true));
    }

    #[test]
    fn a_tools_own_error_text_never_looks_like_the_persons_answer() {
        use crate::activity::Outcome;
        let db = test_db();
        claim(
            &db,
            TEST_KEY,
            "k6",
            "mcp.mail.send_mail",
            "conv:c",
            &json!({}),
        )
        .unwrap();
        let entry = crate::activity::NewEntry {
            capability_id: "mcp.mail.send_mail".into(),
            title: "Send mail".into(),
            server_id: "mail".into(),
            risk: None,
            who: crate::activity::Who::Chat {
                id: Some("c".into()),
            },
            approval: None,
            outcome: Outcome::Failed,
            reason: Some("The tool reported an error".into()),
            arguments: serde_json::Value::Null,
            origins: Default::default(),
            via_device: None,
            ledger_key: Some("k6".into()),
            output: None,
        };
        crate::activity::record(&db, &entry, 1, None).unwrap();
        fail(&db, "k6", RESOLVED_NOT_HAPPENED).unwrap();
        let e = shown(&db);
        assert_eq!(
            (e.outcome, e.confirmed, e.settle_key),
            (Outcome::Failed, false, None)
        );
        assert!(matches!(reopen(&db, "k6"), Err(LedgerError::NotSettled(_))));
    }

    #[test]
    fn only_the_persons_own_answer_can_be_taken_back() {
        let db = test_db();
        claim(&db, TEST_KEY, "k8", "mcp.fs.write", "conv:c", &json!({})).unwrap();
        succeed(&db, "k8", &json!({"ok": true})).unwrap();
        assert!(matches!(reopen(&db, "k8"), Err(LedgerError::NotSettled(_))));
        claim(&db, TEST_KEY, "k7", "mcp.fs.write", "conv:c", &json!({})).unwrap();
        fail(&db, "k7", "boom").unwrap();
        assert!(matches!(reopen(&db, "k7"), Err(LedgerError::NotSettled(_))));
        assert!(matches!(
            reopen(&db, "nope"),
            Err(LedgerError::NotSettled(_))
        ));
    }

    #[test]
    fn interrupted_runs_are_unknown_until_resolved() {
        let db = test_db();
        claim(&db, TEST_KEY, "k", "cap", "c", &json!({})).unwrap();
        assert_eq!(mark_interrupted(&db).unwrap(), 1);
        let e = get(&db, "k").unwrap().unwrap();
        assert_eq!(e.status, RunStatus::Unknown);
        assert_eq!(e.error.as_deref(), Some("interrupted"));
        assert_eq!(list_unknown(&db).unwrap().len(), 1);
        assert!(matches!(
            claim(&db, TEST_KEY, "k", "cap", "c", &json!({})).unwrap(),
            Claim::OutcomeUnknown { .. }
        ));
        resolve(&db, "k", &Resolution::DidNotHappen).unwrap();
        assert_eq!(
            claim(&db, TEST_KEY, "k", "cap", "c", &json!({})).unwrap(),
            Claim::Acquired { attempt: 2 }
        );
        mark_unknown(&db, "k", "cancelled").unwrap();
        resolve(
            &db,
            "k",
            &Resolution::Happened {
                output: json!("done"),
            },
        )
        .unwrap();
        assert_eq!(
            claim(&db, TEST_KEY, "k", "cap", "c", &json!({})).unwrap(),
            Claim::Replay {
                output: json!("done")
            }
        );
        assert!(resolve(&db, "k", &Resolution::DidNotHappen).is_err());
    }

    #[test]
    fn delete_scope_keeps_unknown_until_resolved() {
        let db = test_db();
        let a = json!({});
        claim(&db, TEST_KEY, "done", "cap", "conv:1", &a).unwrap();
        succeed(&db, "done", &json!("ok")).unwrap();
        claim(&db, TEST_KEY, "bad", "cap", "conv:1", &a).unwrap();
        fail(&db, "bad", "boom").unwrap();
        claim(&db, TEST_KEY, "unk", "cap", "conv:1", &a).unwrap();
        mark_unknown(&db, "unk", "cancelled").unwrap();
        claim(&db, TEST_KEY, "other", "cap", "conv:2", &a).unwrap();
        succeed(&db, "other", &json!("ok")).unwrap();

        assert_eq!(delete_scope(&db, "conv:1").unwrap(), 2);
        assert!(get(&db, "done").unwrap().is_none());
        assert!(get(&db, "bad").unwrap().is_none());
        assert!(get(&db, "other").unwrap().is_some());
        assert!(!delete_finished(&db, "unk").unwrap(), "unknown rows stay");

        resolve(&db, "unk", &Resolution::DidNotHappen).unwrap();
        assert!(delete_finished(&db, "unk").unwrap());
        assert!(get(&db, "unk").unwrap().is_none());

        assert_eq!(delete_all(&db).unwrap(), 1);
        assert!(get(&db, "other").unwrap().is_none());
    }

    fn tagged(origin: &str, generation: u32, at: i64) -> Origins {
        Origins::one(
            OriginId::new(origin).unwrap(),
            Stamp {
                generation,
                first_at_ms: at,
            },
        )
    }

    /// ADR-0022: a call to a ruled server keeps its content in the ledger; removal clears
    /// the content and keeps the row, so the call is still never repeated.
    #[test]
    fn removal_clears_a_tagged_rows_content_and_still_refuses_a_repeat() {
        let db = tagged_db();
        let mail = tagged("mcp:gmail", 1, 1_000);
        let args = json!({"query": "from:ann invoice"});
        claim_tagged(
            &db,
            TEST_KEY,
            "done",
            "mcp.gmail.search_threads",
            "conv:1",
            &args,
            &mail,
        )
        .unwrap();
        succeed(&db, "done", &json!({"text": "Ann: invoice due Friday"})).unwrap();
        claim_tagged(
            &db,
            TEST_KEY,
            "bad",
            "mcp.gmail.get_thread",
            "conv:1",
            &args,
            &mail,
        )
        .unwrap();
        fail(&db, "bad", "thread from Ann not found").unwrap();
        claim_tagged(
            &db,
            TEST_KEY,
            "live",
            "mcp.gmail.get_thread",
            "conv:1",
            &args,
            &mail,
        )
        .unwrap();
        let field = "mcp.gmail.get_thread|conv:1|field:thread=Ann's invoice";
        claim_tagged(
            &db,
            TEST_KEY,
            field,
            "mcp.gmail.get_thread",
            "conv:1",
            &args,
            &mail,
        )
        .unwrap();
        succeed(&db, field, &json!("x")).unwrap();
        claim(&db, TEST_KEY, "plain", "mcp.fs.read", "conv:1", &args).unwrap();
        succeed(&db, "plain", &json!("kept")).unwrap();
        let later = tagged("mcp:gmail", 2, 9_000);
        claim_tagged(
            &db,
            TEST_KEY,
            "after",
            "mcp.gmail.get_thread",
            "conv:1",
            &args,
            &later,
        )
        .unwrap();
        succeed(&db, "after", &json!("reconnected")).unwrap();
        assert_eq!(origins_present(&db).unwrap().len(), 1);

        let revoke = Removal::Revoke {
            origin: OriginId::new("mcp:gmail").unwrap(),
            up_to_generation: 1,
        };
        assert_eq!(remove_by_origin(&db, &revoke).unwrap(), 4);
        assert!(
            get(&db, field).unwrap().is_none(),
            "a key made of content is replaced"
        );
        let dump: String = db
            .query_row(
                "SELECT group_concat(idempotency_key || arguments_json || ifnull(output_json, '') \
                 || ifnull(error, ''), '|') FROM tool_ledger_runs \
                 WHERE idempotency_key NOT IN ('plain', 'after')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!dump.contains("Ann") && !dump.contains("invoice"), "{dump}");
        let done = get(&db, "done").unwrap().unwrap();
        assert_eq!(done.status, RunStatus::Succeeded);
        assert_eq!(done.output, Some(json!(revoke.marker())));
        assert_eq!(
            get(&db, "bad").unwrap().unwrap().error.as_deref(),
            Some(revoke.marker())
        );
        assert!(matches!(
            claim(
                &db,
                TEST_KEY,
                "done",
                "mcp.gmail.search_threads",
                "conv:1",
                &args
            ),
            Err(LedgerError::ArgumentsMismatch(_))
        ));
        // Another origin's, an untagged and a later generation's rows are untouched.
        assert_eq!(
            get(&db, "plain").unwrap().unwrap().output,
            Some(json!("kept"))
        );
        assert_eq!(
            get(&db, "after").unwrap().unwrap().output,
            Some(json!("reconnected"))
        );

        // The running call's output, written after the removal, goes when it runs again.
        succeed(&db, "live", &json!("Ann's reply")).unwrap();
        assert_eq!(remove_by_origin(&db, &revoke).unwrap(), 1);
        assert_eq!(
            get(&db, "live").unwrap().unwrap().output,
            Some(json!(revoke.marker()))
        );
        assert_eq!(remove_by_origin(&db, &revoke).unwrap(), 0, "idempotent");
    }

    #[test]
    fn expiry_clears_rows_at_or_before_the_bound_and_a_retry_keeps_the_origin() {
        let db = tagged_db();
        let a = json!({"q": "x"});
        claim_tagged(
            &db,
            TEST_KEY,
            "old",
            "mcp.gmail.get",
            "c",
            &a,
            &tagged("mcp:gmail", 1, 100),
        )
        .unwrap();
        fail(&db, "old", "e").unwrap();
        // A retry of a failed call adds nothing untagged: its origins stay.
        claim(&db, TEST_KEY, "old", "mcp.gmail.get", "c", &a).unwrap();
        succeed(&db, "old", &json!("mail text")).unwrap();
        claim_tagged(
            &db,
            TEST_KEY,
            "new",
            "mcp.gmail.get",
            "c",
            &a,
            &tagged("mcp:gmail", 1, 500),
        )
        .unwrap();
        succeed(&db, "new", &json!("newer mail")).unwrap();
        let expire = Removal::Expire {
            origin: OriginId::new("mcp:gmail").unwrap(),
            before_ms: 100,
        };
        assert_eq!(remove_by_origin(&db, &expire).unwrap(), 1);
        assert_eq!(
            get(&db, "old").unwrap().unwrap().output,
            Some(json!(expire.marker()))
        );
        assert_eq!(
            get(&db, "new").unwrap().unwrap().output,
            Some(json!("newer mail"))
        );
    }

    /// Review of #650: a call stamped before its origin was revoked isn't recorded after.
    #[test]
    fn a_claim_of_a_revoked_generation_is_refused() {
        let mut db = tagged_db();
        let gmail = OriginId::new("mcp:gmail").unwrap();
        let before = Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&db, &gmail).unwrap(),
        );
        dn_store::retention::revoke_and_remove(&mut db, &gmail, &[remove_by_origin]).unwrap();
        assert!(matches!(
            claim_tagged(
                &db,
                TEST_KEY,
                "k",
                "mcp.gmail.get",
                "c",
                &json!({}),
                &before
            ),
            Err(LedgerError::Origin(_))
        ));
        assert!(get(&db, "k").unwrap().is_none());
    }

    // Built at run time, so this file holds no string a scanner would flag.
    fn token() -> String {
        format!("ghp_{}", "a1B2".repeat(9))
    }

    fn stored(db: &Connection, key: &str) -> (String, Option<String>, Option<String>) {
        db.query_row(
            "SELECT arguments_json, output_json, arguments_hash FROM tool_ledger_runs
             WHERE idempotency_key = ?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    #[test]
    fn a_token_in_the_arguments_or_output_is_not_stored_and_the_check_still_works() {
        let db = test_db();
        let t = token();
        let args = json!({"body": format!("use {t} please"), "n": 1});
        claim(&db, TEST_KEY, "k", "cap", "c", &args).unwrap();
        succeed(&db, "k", &json!({"next_page_token": "p2", "echo": t})).unwrap();
        let (a, o, h) = stored(&db, "k");
        let o = o.unwrap();
        assert!(!a.contains(&t) && !o.contains(&t), "{a} {o}");
        assert!(h.is_some_and(|h| h.len() == 64));
        // A replay field survives; the token shape does not.
        assert!(o.contains("\"next_page_token\":\"p2\""), "{o}");
        // The same arguments replay; arguments differing only in the secret are refused.
        assert!(matches!(
            claim(&db, TEST_KEY, "k", "cap", "c", &args).unwrap(),
            Claim::Replay { .. }
        ));
        let other = json!({"body": format!("use {} please", token().replace('a', "b")), "n": 1});
        assert!(matches!(
            claim(&db, TEST_KEY, "k", "cap", "c", &other),
            Err(LedgerError::ArgumentsMismatch(_))
        ));
        // Another key can't match the hash.
        assert!(matches!(
            claim(&db, "other-key", "k", "cap", "c", &args),
            Err(LedgerError::ArgumentsMismatch(_))
        ));
        // What the "did this go through?" list reads is the redacted copy.
        let e = get(&db, "k").unwrap().unwrap();
        assert!(!e.arguments.to_string().contains(&t));
    }

    #[test]
    fn a_row_from_before_is_redacted_once_then_compares_by_hash() {
        let db = test_db();
        let t = token();
        let args = json!({"body": t});
        // As an older build stored it: raw arguments and output, no hash.
        db.execute(
            "INSERT INTO tool_ledger_runs (idempotency_key, capability_id, conversation_id,
                arguments_json, status, output_json, attempts, created_at_ms, updated_at_ms)
             VALUES ('old', 'cap', 'c', ?1, 'succeeded', ?2, 1, 1, 1)",
            params![args.to_string(), json!({"echo": token()}).to_string()],
        )
        .unwrap();
        assert!(matches!(
            claim(&db, TEST_KEY, "old", "cap", "c", &args),
            Err(LedgerError::Unprotected(_))
        ));
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 1);
        let (a, o, h) = stored(&db, "old");
        assert!(!a.contains(&t) && !o.unwrap().contains(&t));
        assert!(h.is_some());
        assert!(matches!(
            claim(&db, TEST_KEY, "old", "cap", "c", &args).unwrap(),
            Claim::Replay { .. }
        ));
        assert!(matches!(
            claim(&db, TEST_KEY, "old", "cap", "c", &json!({"body": "x"})),
            Err(LedgerError::ArgumentsMismatch(_))
        ));
        // Nothing left to do the second time.
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 0);
    }

    /// A row as an older build stored it: raw value in the key, hashed arguments, no
    /// `key_hashed`.
    fn old_field_row(db: &Connection, key: &str, status: &str, args: &serde_json::Value) {
        db.execute(
            "INSERT INTO tool_ledger_runs (idempotency_key, capability_id, conversation_id,
                arguments_json, arguments_hash, status, output_json, attempts, created_at_ms,
                updated_at_ms)
             VALUES (?1, 'cap', 'c', ?2, ?3, ?4, '\"done\"', 1, 1, 1)",
            params![
                key,
                redacted_arguments(args).unwrap().to_string(),
                arguments_hash(TEST_KEY, args).unwrap(),
                status
            ],
        )
        .unwrap();
    }

    #[test]
    fn a_key_made_from_a_raw_idempotency_value_is_rewritten_once_to_its_hash() {
        let db = test_db();
        let t = token();
        let old = format!("cap|c|field:request_id={t}");
        let args = json!({"request_id": t});
        old_field_row(&db, &old, "succeeded", &args);
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 1);
        let new = format!(
            "cap|c|field:request_id=h:{}",
            idempotency_value_hash(TEST_KEY, &t)
        );
        assert!(get(&db, &old).unwrap().is_none());
        assert_eq!(get(&db, &new).unwrap().unwrap().output, Some(json!("done")));
        let all: String = db
            .query_row(
                "SELECT group_concat(idempotency_key || arguments_json) FROM tool_ledger_runs",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!all.contains(&t));
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 0);
        // A value that merely looks like a hash is still rewritten: the marker decides, not
        // the key's shape.
        let shaped = format!("h:{}", "a".repeat(64));
        let looks = format!("cap|c|field:request_id={shaped}");
        old_field_row(&db, &looks, "succeeded", &json!({"request_id": shaped}));
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 1);
        assert!(get(&db, &looks).unwrap().is_none());
        // A hashed row a new build wrote, with `=` in the field name, is left alone.
        let odd = format!(
            "cap|c|field:a=b=h:{}",
            idempotency_value_hash(TEST_KEY, "v")
        );
        claim(&db, TEST_KEY, &odd, "cap", "c", &json!({})).unwrap();
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 0);
        assert!(get(&db, &odd).unwrap().is_some());
    }

    /// New build wrote the hashed row, an older one (after a downgrade) wrote the raw-key row
    /// of the same call, then the new build starts again: the old row moves aside, nothing
    /// fails, and the hashed row is the one that replays.
    #[test]
    fn a_raw_key_row_whose_hashed_twin_exists_moves_aside_and_the_ledger_keeps_working() {
        let db = test_db();
        let t = token();
        let args = json!({"request_id": t});
        let new = format!(
            "cap|c|field:request_id=h:{}",
            idempotency_value_hash(TEST_KEY, &t)
        );
        claim(&db, TEST_KEY, &new, "cap", "c", &args).unwrap();
        succeed(&db, &new, &json!("first")).unwrap();
        let old = format!("cap|c|field:request_id={t}");
        old_field_row(&db, &old, "unknown", &args);
        // Another, plain legacy row in the same pass still gets its protection.
        db.execute(
            "INSERT INTO tool_ledger_runs (idempotency_key, capability_id, conversation_id,
                arguments_json, status, attempts, created_at_ms, updated_at_ms)
             VALUES ('plain', 'cap', 'c', ?1, 'failed', 1, 1, 1)",
            [json!({"body": t}).to_string()],
        )
        .unwrap();
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 2);
        assert!(get(&db, &old).unwrap().is_none(), "the raw key is gone");
        assert_eq!(
            get(&db, &new).unwrap().unwrap().output,
            Some(json!("first"))
        );
        let (a, _, h) = stored(&db, "plain");
        assert!(!a.contains(&t) && h.is_some());
        let moved: (String, String) = db
            .query_row(
                "SELECT idempotency_key, status FROM tool_ledger_runs
                 WHERE idempotency_key LIKE 'cap|removed:%'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(moved.1, "unknown", "its status is kept, so it still blocks");
        assert!(!moved.0.contains(&t));
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 0);
    }

    #[test]
    fn the_value_hash_is_not_the_arguments_hash_of_the_same_text() {
        // A value whose text is exactly the canonical text of some arguments.
        let obj = json!({"a": 1});
        let text = canonical_text(&obj);
        assert_eq!(text, r#"{"a":1}"#);
        assert_ne!(
            idempotency_value_hash(TEST_KEY, &text),
            arguments_hash(TEST_KEY, &obj).unwrap()
        );
    }

    #[test]
    fn a_token_in_an_error_or_reason_is_not_stored_and_an_old_one_is_redacted_too() {
        let db = test_db();
        let t = token();
        claim(&db, TEST_KEY, "f", "cap", "c", &json!({})).unwrap();
        fail(&db, "f", &format!("server said: bad key {t}")).unwrap();
        claim(&db, TEST_KEY, "u", "cap", "c", &json!({})).unwrap();
        mark_unknown(&db, "u", &format!("timed out with {t}")).unwrap();
        for k in ["f", "u"] {
            let e: String = db
                .query_row(
                    "SELECT error FROM tool_ledger_runs WHERE idempotency_key = ?1",
                    [k],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(!e.contains(&t) && e.contains("[redacted]"), "{e}");
        }
        db.execute(
            "INSERT INTO tool_ledger_runs (idempotency_key, capability_id, conversation_id,
                arguments_json, status, error, attempts, created_at_ms, updated_at_ms)
             VALUES ('old', 'cap', 'c', '{}', 'failed', ?1, 1, 1, 1)",
            [format!("old failure {t}")],
        )
        .unwrap();
        protect_legacy(&db, TEST_KEY).unwrap();
        let e: String = db
            .query_row(
                "SELECT error FROM tool_ledger_runs WHERE idempotency_key = 'old'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!e.contains(&t), "{e}");
    }

    #[test]
    fn one_unreadable_old_row_does_not_leave_the_others_raw() {
        let db = test_db();
        let t = token();
        for (k, args) in [
            ("bad", "not json".to_owned()),
            ("good", json!({"b": t}).to_string()),
        ] {
            db.execute(
                "INSERT INTO tool_ledger_runs (idempotency_key, capability_id, conversation_id,
                    arguments_json, status, attempts, created_at_ms, updated_at_ms)
                 VALUES (?1, 'cap', 'c', ?2, 'unknown', 1, 1, 1)",
                params![k, args],
            )
            .unwrap();
        }
        assert_eq!(protect_legacy(&db, TEST_KEY).unwrap(), 2);
        let (a, _, h) = stored(&db, "good");
        assert!(!a.contains(&t) && h.is_some_and(|h| h.len() == 64));
        let (a, _, h) = stored(&db, "bad");
        assert_eq!(
            (a.as_str(), h.as_deref()),
            ("\"[withheld]\"", Some("unreadable"))
        );
    }

    #[test]
    fn the_hash_does_not_depend_on_key_order() {
        let a: serde_json::Value =
            serde_json::from_str(r#"{"a":1,"b":{"x":[1,2],"y":null}}"#).unwrap();
        let b: serde_json::Value =
            serde_json::from_str(r#"{"b":{"y":null,"x":[1,2]},"a":1}"#).unwrap();
        assert_eq!(canonical(&a), canonical(&b));
        assert_eq!(
            arguments_hash("k", &a).unwrap(),
            arguments_hash("k", &b).unwrap()
        );
        assert_ne!(
            arguments_hash("k", &a).unwrap(),
            arguments_hash("k", &json!({"a": 2})).unwrap()
        );
    }
}
