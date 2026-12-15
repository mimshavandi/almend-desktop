//! Activity: one read-only record of what tools did (#897).
//!
//! Every tool call that was allowed, refused or failed is recorded, reads included: who asked
//! (a chat, an add-on or its job), how it was allowed, the result and, for a refusal or
//! failure, one line of why. Kept [`RETENTION_DAYS`] days, then dropped; "Delete activity"
//! clears all of it.
//!
//! What is never stored:
//! - Secret values: the arguments are redacted by the caller with the server's own secrets
//!   before they reach [`record`].
//! - A result's text. Only whether it worked, and a fixed one-line reason (never a server's
//!   words, which can quote content or a secret).
//! - The arguments of a [`dn_core::capability::RiskTier::Sensitive`] tool, unless
//!   [`set_keep_full_text`] is on: the row keeps only a fingerprint (a salted SHA-256, so a
//!   guessable argument can't be checked against it without the salt, which stays in this
//!   database).
//!
//! The rows of a connected service with a data rule carry its origins and are redacted with
//! it (ADR-0022): [`remove_by_origin`] clears their arguments and fingerprint.
//!
//! Functions take a `&rusqlite::Connection`; the table is created by the ledger's
//! [`crate::migrations`].

use aws_lc_rs::digest;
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
    pub risk: RiskTier,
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

fn salt(conn: &Connection) -> Result<String, ActivityError> {
    if let Some(s) = conn
        .query_row(
            "SELECT value FROM tool_activity_settings WHERE key = 'salt'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(s);
    }
    let mut bytes = [0u8; 16];
    aws_lc_rs::rand::fill(&mut bytes)
        .map_err(|_| ActivityError::Other("no random bytes for the fingerprint salt".into()))?;
    let s: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    conn.execute(
        "INSERT OR IGNORE INTO tool_activity_settings (key, value) VALUES ('salt', ?1)",
        [&s],
    )?;
    Ok(conn.query_row(
        "SELECT value FROM tool_activity_settings WHERE key = 'salt'",
        [],
        |r| r.get(0),
    )?)
}

/// A short salted fingerprint of `arguments`: 16 hex characters.
fn fingerprint(salt: &str, arguments: &str) -> String {
    let mut ctx = digest::Context::new(&digest::SHA256);
    ctx.update(salt.as_bytes());
    ctx.update(arguments.as_bytes());
    ctx.finish().as_ref()[..8]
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
    Ok(())
}

fn who_columns(who: &Who) -> (&'static str, Option<&str>, Option<&str>, Option<&str>) {
    match who {
        Who::Chat { id } => ("chat", id.as_deref(), None, None),
        Who::Addon { id, name, job } => ("addon", Some(id), Some(name), job.as_deref()),
    }
}

/// Records a call and drops rows older than [`RETENTION_DAYS`].
pub fn record(conn: &Connection, e: &NewEntry, now_ms: i64) -> Result<(), ActivityError> {
    let args_text = e.arguments.to_string();
    let print = fingerprint(&salt(conn)?, &args_text);
    let keep_text = e.risk != RiskTier::Sensitive || keep_full_text(conn)?;
    let arguments = keep_text.then(|| truncate(&args_text));
    let (kind, who_id, who_name, job) = who_columns(&e.who);
    let origins = (!e.origins.is_empty()).then(|| e.origins.to_json());
    conn.execute(
        "INSERT INTO tool_activity (at_ms, capability_id, title, server_id, risk, who_kind,
             who_id, who_name, job_name, approval, result, reason, arguments, fingerprint, origins)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            now_ms,
            e.capability_id,
            e.title,
            e.server_id,
            format!("{:?}", e.risk),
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
    conn.execute(
        "DELETE FROM tool_activity WHERE at_ms < ?1",
        [now_ms - RETENTION_DAYS * DAY_MS],
    )?;
    Ok(())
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
    /// Matches the tool's name, its server, an add-on's name or a job's name.
    pub text: Option<String>,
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
    let mut stmt = conn.prepare(
        "SELECT id, at_ms, source, capability_id, title, server_id, risk, who_kind, who_id,
                who_name, job_name, approval, result, reason, arguments, fingerprint
         FROM tool_activity
         WHERE (?1 IS NULL OR who_kind = ?1)
           AND (?2 IS NULL OR result = ?2)
           AND (?3 IS NULL OR title LIKE ?3 ESCAPE '\\' OR capability_id LIKE ?3 ESCAPE '\\'
                OR who_name LIKE ?3 ESCAPE '\\' OR job_name LIKE ?3 ESCAPE '\\')
           AND (?4 IS NULL OR id < ?4)
         ORDER BY id DESC LIMIT ?5",
    )?;
    let rows = stmt.query_map(
        params![
            f.who_kind,
            f.outcome.map(Outcome::as_str),
            like,
            f.before_id,
            limit as i64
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

    fn entry(risk: RiskTier, args: serde_json::Value) -> NewEntry {
        NewEntry {
            capability_id: "mcp.notes.save".into(),
            title: "Save note".into(),
            server_id: "notes".into(),
            risk,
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
        assert_eq!(rows[0].fingerprint.as_ref().map(String::len), Some(16));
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
    fn the_fingerprint_depends_on_a_salt_kept_in_the_database() {
        let (a, b) = (db(), db());
        let args = serde_json::json!({"to": "someone"});
        record(&a, &entry(RiskTier::Sensitive, args.clone()), 1).unwrap();
        record(&b, &entry(RiskTier::Sensitive, args), 1).unwrap();
        let fa = list(&a, &Filter::default(), 1).unwrap()[0]
            .fingerprint
            .clone();
        let fb = list(&b, &Filter::default(), 1).unwrap()[0]
            .fingerprint
            .clone();
        assert_ne!(fa, fb, "two installs must not share fingerprints");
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
