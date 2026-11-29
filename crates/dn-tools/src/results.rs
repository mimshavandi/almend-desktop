//! Full tool results behind a capped one (#510 step 1; ADR-0020 §2.5, ADR-0022).
//!
//! A tool result longer than [`MODEL_CAP`] reaches the model cut, ending with a pointer:
//! "[N more characters: call tool_result.more with ref tr_…]". The full text is kept here,
//! itself capped at [`STORED_CAP`], so the model can read on with `tool_result.more`.
//!
//! - **Origins:** a stored result carries the origins of the call that returned it
//!   (ADR-0022 §1), and what `tool_result.more` reads back carries them again, so the run
//!   inherits them (§2). [`remove_by_origin`] removes a stored result on revocation and
//!   expiry, like every other tagged row; [`origins_present`] reports what's here.
//! - **Scope:** a ref is read only from the conversation that stored it ([`read`]); a ref
//!   from another chat is not found.
//! - **Lifetime:** deleted with its chat, trash included ([`remove_conversation`]).
//!   Incognito chats never store here: their full results stay in memory for the run
//!   (`agent.rs`).
//!
//! Table `tool_result_full`, created by [`migrations`], which `dn-store` composes.

use dn_core::Id;
use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use rusqlite::{Connection, OptionalExtension, params};

/// What the model sees of one tool result, at most, in characters (≈4k tokens).
pub const MODEL_CAP: usize = 16_000;
/// What's kept of a full result, at most, in characters (≈2 MB).
pub const STORED_CAP: usize = 2_000_000;
/// How much `tool_result.more` returns at a time, in characters.
pub const CHUNK: usize = MODEL_CAP;

/// Schema migrations for this module, applied in order by `dn-store`.
pub fn migrations() -> &'static [&'static str] {
    &["
CREATE TABLE tool_result_full (
    ref             TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL,
    capability_id   TEXT NOT NULL,
    content         TEXT NOT NULL,
    total_chars     INTEGER NOT NULL,
    origins         TEXT,
    created_at_ms   INTEGER NOT NULL
);
CREATE INDEX tool_result_full_conversation ON tool_result_full (conversation_id);
CREATE INDEX tool_result_full_origins ON tool_result_full (ref) WHERE origins IS NOT NULL;
"]
}

/// A stored full result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    /// What's kept, at most [`STORED_CAP`] characters.
    pub content: String,
    /// The full result's length, kept or not.
    pub total_chars: usize,
    pub origins: Origins,
}

/// A part of a stored result, from `offset`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub text: String,
    /// Where the next part starts, or `None` at the end of what's kept.
    pub next: Option<usize>,
    /// Characters of the full result that weren't kept (over [`STORED_CAP`]).
    pub not_kept: usize,
    pub origins: Origins,
}

/// The tool that reads on in a capped result. Read-only; only refs of the same chat.
pub const MORE_TOOL: &str = "tool_result_more";

/// [`MORE_TOOL`]'s declaration.
pub fn more_spec() -> dn_core::chat::ToolSpec {
    dn_core::chat::ToolSpec {
        name: MORE_TOOL.into(),
        description: "Reads more of a tool result that was cut short. Use the ref and offset \
                      given at the end of the cut result."
            .into(),
        input_schema: serde_json::json!({
            "type": "object",
            "properties": {
                "ref": {"type": "string", "description": "The ref, like tr_0190…"},
                "offset": {"type": "integer", "minimum": 0, "description": "Where to read from, in characters."}
            },
            "required": ["ref", "offset"],
            "additionalProperties": false
        }),
    }
}

/// The note that ends a cut result.
pub fn more_note(r: &str, offset: usize, left: usize) -> String {
    format!("\n\n[{left} more characters: call {MORE_TOOL} with ref {r} and offset {offset}]")
}

/// A new ref: `tr_` and 32 hex digits.
pub fn new_ref() -> String {
    format!("tr_{}", Id::new().to_string().replace('-', ""))
}

/// Whether `s` is a ref [`new_ref`] could have made.
pub fn is_ref(s: &str) -> bool {
    s.strip_prefix("tr_")
        .is_some_and(|h| h.len() == 32 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The first `n` characters of `s`, and how many there are in all.
pub fn take_chars(s: &str, n: usize) -> (&str, usize) {
    let total = s.chars().count();
    let end = s.char_indices().nth(n).map_or(s.len(), |(i, _)| i);
    (&s[..end], total)
}

fn sql(e: impl std::fmt::Display) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(e.to_string().into())
}

/// Keeps a full result for `conversation_id` (at most [`STORED_CAP`] characters) and
/// returns its ref. Refused for content of an origin generation already revoked
/// (ADR-0022 §3): a call that read it before the revocation can't bring it back.
pub fn store(
    conn: &Connection,
    conversation_id: &str,
    capability_id: &str,
    full: &str,
    origins: &Origins,
) -> dn_store::Result<String> {
    dn_store::retention::check_writable(conn, origins)?;
    // A chat deleted while the call ran keeps nothing: its delete has already run.
    let live: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM store_conversations WHERE id = ?1 AND deleted_at IS NULL)",
        [conversation_id],
        |r| r.get(0),
    )?;
    if !live {
        return Err(dn_store::StoreError::Invalid("the chat was deleted".into()));
    }
    let (kept, total) = take_chars(full, STORED_CAP);
    let r = new_ref();
    conn.execute(
        "INSERT INTO tool_result_full
             (ref, conversation_id, capability_id, content, total_chars, origins, created_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            r,
            conversation_id,
            capability_id,
            kept,
            i64::try_from(total).map_err(sql)?,
            origins.to_json(),
            dn_store::now_ms(),
        ],
    )?;
    Ok(r)
}

/// The stored result `r` of `conversation_id`; `None` for an unknown ref or one from
/// another conversation.
pub fn get(conn: &Connection, conversation_id: &str, r: &str) -> dn_store::Result<Option<Stored>> {
    let row: Option<(String, i64, Option<String>)> = conn
        .query_row(
            "SELECT content, total_chars, origins FROM tool_result_full
             WHERE ref = ?1 AND conversation_id = ?2",
            params![r, conversation_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    row.map(|(content, total, o)| {
        Ok(Stored {
            content,
            total_chars: usize::try_from(total).map_err(sql)?,
            origins: Origins::from_json(o.as_deref())
                .map_err(|e| dn_store::StoreError::Invalid(e.to_string()))?,
        })
    })
    .transpose()
}

/// The part of `s` from character `offset`, at most [`CHUNK`] long.
pub fn chunk_of(s: &Stored, offset: usize) -> Chunk {
    let rest: String = s.content.chars().skip(offset).collect();
    let (text, left) = take_chars(&rest, CHUNK);
    let kept = s.content.chars().count();
    Chunk {
        text: text.to_owned(),
        next: (left > CHUNK).then_some(offset + CHUNK),
        not_kept: s.total_chars.saturating_sub(kept),
        origins: s.origins.clone(),
    }
}

/// Reads the part of stored result `r` of `conversation_id` from `offset`.
pub fn read(
    conn: &Connection,
    conversation_id: &str,
    r: &str,
    offset: usize,
) -> dn_store::Result<Option<Chunk>> {
    Ok(get(conn, conversation_id, r)?.map(|s| chunk_of(&s, offset)))
}

/// Deletes the stored results of a chat (deleted, purged from the trash, or incognito).
pub fn remove_conversation(conn: &Connection, conversation_id: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM tool_result_full WHERE conversation_id = ?1",
        [conversation_id],
    )
}

/// Deletes every stored result (Delete all local data).
pub fn delete_all(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute("DELETE FROM tool_result_full", [])
}

/// Removes stored results of `removal`'s origin (ADR-0022): they're copies of tool output,
/// so they go entirely. Idempotent.
pub fn remove_by_origin(conn: &Connection, removal: &Removal) -> rusqlite::Result<usize> {
    let key = removal.origin().as_str();
    let rows: Vec<(String, Option<String>)> = conn
        .prepare(
            "SELECT ref, origins FROM tool_result_full WHERE origins IS NOT NULL AND EXISTS \
             (SELECT 1 FROM json_each(tool_result_full.origins) WHERE json_each.key = ?1)",
        )?
        .query_map([key], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut changed = 0;
    for (r, stored) in rows {
        let o = Origins::from_json(stored.as_deref()).map_err(sql)?;
        if o.matches(removal) {
            changed += conn.execute("DELETE FROM tool_result_full WHERE ref = ?1", [r])?;
        }
    }
    Ok(changed)
}

/// Origins in the stored results, with their oldest time and lowest generation.
pub fn origins_present(conn: &Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>> {
    let mut all = Origins::new();
    let mut stmt =
        conn.prepare("SELECT origins FROM tool_result_full WHERE origins IS NOT NULL")?;
    for stored in stmt.query_map([], |r| r.get::<_, Option<String>>(0))? {
        all = all.union(&Origins::from_json(stored?.as_deref()).map_err(sql)?);
    }
    Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
}

/// Test seam for the workspace's no-leftovers test (ADR-0022 §4): a stored result in
/// `conversation_id` whose text is `text`, tagged `origin`.
#[cfg(any(test, feature = "test-seams"))]
#[doc(hidden)]
pub fn seed_sentinel_for_tests(
    conn: &Connection,
    conversation_id: Id,
    origin: &OriginId,
    text: &str,
) -> rusqlite::Result<()> {
    let origins = Origins::one(
        origin.clone(),
        Stamp {
            generation: 0,
            first_at_ms: 0,
        },
    );
    conn.execute(
        "INSERT INTO tool_result_full
             (ref, conversation_id, capability_id, content, total_chars, origins, created_at_ms)
         VALUES (?1, ?2, 'seed', ?3, ?4, ?5, 0)",
        params![
            new_ref(),
            conversation_id.to_string(),
            text,
            i64::try_from(text.chars().count()).map_err(sql)?,
            origins.to_json(),
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
