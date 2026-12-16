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
//! - A result's text. Only whether it worked, and a fixed one-line reason (never a server's
//!   words, which can quote content or a secret).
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
}

impl Approval {
    fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Always => "always",
            Self::ThisCall => "this_call",
            Self::ChatGrant => "chat_grant",
            Self::Held => "held",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "read" => Self::Read,
            "always" => Self::Always,
            "this_call" => Self::ThisCall,
            "chat_grant" => Self::ChatGrant,
            "held" => Self::Held,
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
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Refused => "refused",
            Self::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "done" => Self::Done,
            "refused" => Self::Refused,
            "failed" => Self::Failed,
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
    }
    Ok(())
}

/// A tool became Sensitive: its earlier rows lose their arguments.
pub fn blank_arguments(conn: &Connection, capability_id: &str) -> Result<usize, ActivityError> {
    // Even with full text on: the rows were kept under the earlier tier, and turning full
    // text off later only blanks rows marked Sensitive.
    Ok(conn.execute(
        "UPDATE tool_activity SET arguments = NULL WHERE capability_id = ?1",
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
pub fn delete_everything(conn: &Connection) -> Result<(), ActivityError> {
    conn.execute("DELETE FROM tool_activity", [])?;
    conn.execute("DELETE FROM tool_activity_settings", [])?;
    Ok(())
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
    let args_text = e.arguments.to_string();
    let sensitive = e.risk == Some(RiskTier::Sensitive);
    let print = key
        .filter(|_| sensitive && !e.arguments.is_null())
        .map(|k| fingerprint(k, &args_text));
    let keep_text = match e.risk {
        None => false,
        Some(RiskTier::Sensitive) => keep_full_text(&tx)?,
        Some(_) => true,
    } && !e.arguments.is_null();
    let arguments = if keep_text {
        redacted.map(|v| truncate(&v.to_string()))
    } else {
        None
    };
    let (kind, who_id, who_name, job) = who_columns(&e.who);
    let origins = (!e.origins.is_empty()).then(|| e.origins.to_json());
    tx.execute(
        "INSERT INTO tool_activity (at_ms, capability_id, title, server_id, risk, who_kind,
             who_id, who_name, job_name, approval, result, reason, arguments, fingerprint, origins)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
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
        ],
    )?;
    sweep(&tx, now_ms)?;
    tx.commit()?;
    Ok(true)
}

fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_ARGUMENT_CHARS {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(MAX_ARGUMENT_CHARS).collect();
    cut.push_str("… (cut)");
    cut
}

/// What the list can be narrowed by.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Filter {
    /// `chat` or `addon`.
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
        "SELECT id, at_ms, source, capability_id, title, server_id, risk, who_kind, who_id,
                who_name, job_name, approval, result, reason, arguments, fingerprint
         FROM tool_activity
         WHERE (?1 IS NULL OR who_kind = ?1)
           AND (?2 IS NULL OR result = ?2)
           AND (?3 IS NULL OR title LIKE ?3 ESCAPE '\\' OR capability_id LIKE ?3 ESCAPE '\\'
                OR server_id LIKE ?3 ESCAPE '\\'
                OR who_name LIKE ?3 ESCAPE '\\' OR job_name LIKE ?3 ESCAPE '\\'
                OR (who_kind = 'chat' AND who_id IN (SELECT value FROM json_each(?6))))
           AND (?4 IS NULL OR id < ?4)
         ORDER BY id DESC LIMIT ?5",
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
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// "Delete activity": every row goes. Returns how many.
pub fn delete_all(conn: &Connection) -> Result<usize, ActivityError> {
    Ok(conn.execute("DELETE FROM tool_activity", [])?)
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
            "UPDATE tool_activity SET arguments = NULL, fingerprint = NULL, origins = NULL \
             WHERE id = ?1",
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
        c.execute_batch(MIGRATION).unwrap();
        c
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
