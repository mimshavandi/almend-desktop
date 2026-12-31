//! Conversations and messages. Ids are UUIDv7 ([`dn_core::Id`]); every row carries
//! `created_at` / `updated_at` in Unix milliseconds so selected tables can sync later
//! (ADR-0008). Message content is stored as `dn_core::chat::ContentPart` JSON so the
//! store never lags behind the contract.

use crate::tree::{Node, ROOT, Tree};
use crate::{Result, StoreError, now_ms};
use dn_core::Id;
use dn_core::chat::{ChatMessage, ContentPart, FinishReason, Role, ToolCall, WebCitation};
use dn_core::origin::Origins;
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub(crate) const MIGRATIONS: &[&str] = &[
    "
CREATE TABLE store_conversations (
    id         TEXT    PRIMARY KEY NOT NULL,
    title      TEXT    NOT NULL,
    model      TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
);
CREATE INDEX store_conversations_updated ON store_conversations (updated_at DESC);

CREATE TABLE store_messages (
    id              TEXT    PRIMARY KEY NOT NULL,
    conversation_id TEXT    NOT NULL REFERENCES store_conversations (id) ON DELETE CASCADE,
    role            TEXT    NOT NULL,
    content         TEXT    NOT NULL,
    tool_calls      TEXT    NOT NULL DEFAULT '[]',
    tool_call_id    TEXT,
    model           TEXT,
    status          TEXT    NOT NULL,
    finish_reason   TEXT,
    error           TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);
CREATE INDEX store_messages_conversation ON store_messages (conversation_id, created_at, id);
",
    "
ALTER TABLE store_conversations ADD COLUMN purged_at INTEGER;
",
    // T-STORE-11: a purged conversation keeps no title, model or content; only its id
    // and deletion time stay, so sync can carry the deletion (ADR-0008). `purged_at` is
    // no longer written.
    "
CREATE TABLE store_tombstones (
    id         TEXT    PRIMARY KEY NOT NULL,
    deleted_at INTEGER NOT NULL
);
INSERT OR IGNORE INTO store_tombstones (id, deleted_at)
    SELECT id, deleted_at FROM store_conversations WHERE purged_at IS NOT NULL;
DELETE FROM store_messages WHERE conversation_id IN
    (SELECT id FROM store_conversations WHERE purged_at IS NOT NULL);
DELETE FROM store_conversations WHERE purged_at IS NOT NULL;
",
    crate::project::MIGRATION,
    crate::sync_rows::MIGRATION,
    crate::sync_rows::INCOGNITO_MIGRATION,
    crate::retention::MIGRATION,
    crate::summary::MIGRATION,
    // #369: the web pages a cloud model's own search cited, shown with the answer.
    "ALTER TABLE store_messages ADD COLUMN web_citations TEXT NOT NULL DEFAULT '[]';",
    crate::retention::HINT_MIGRATION,
    // #707: Google's Search Suggestions for a grounded Gemini answer, kept unchanged.
    "ALTER TABLE store_messages ADD COLUMN search_suggestions TEXT;",
    // #1141: pinned projects and chats, kept on this computer.
    crate::pin::MIGRATION,
    // ADR-0034: messages sent from an inline block, and what in them the model wrote.
    crate::block_send::MIGRATION,
    // Message versions (ADR-0007 Amendment A).
    VERSIONS_MIGRATION,
    // The app's own repair requests for a page: marked, so they are known by more than their text.
    crate::repair_ask::MIGRATION,
];

/// A message names the one before it (`parent_id`: `''` for a chat's first message, NULL
/// for one written before this change, whose parent is derived when read). The version
/// shown at each fork is chosen on this device and doesn't sync. Versions start off, and
/// Edit replaces as before until they are turned on ([`set_versions_on`]).
/// Only columns and tables are added: no row changes, so nothing is re-sent.
const VERSIONS_MIGRATION: &str = "
ALTER TABLE store_messages ADD COLUMN parent_id TEXT;
CREATE INDEX store_messages_parent ON store_messages (conversation_id, parent_id);
CREATE TABLE store_message_choice (
    conversation_id TEXT NOT NULL REFERENCES store_conversations (id) ON DELETE CASCADE,
    parent_key      TEXT NOT NULL,
    chosen_id       TEXT NOT NULL,
    PRIMARY KEY (conversation_id, parent_key)
);
CREATE TABLE store_message_versions (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    versions_on INTEGER NOT NULL,
    clock_floor INTEGER NOT NULL
);
INSERT INTO store_message_versions (id, versions_on, clock_floor) VALUES (1, 0, 0);
";

/// The most versions one turn keeps when this device adds one (sync never refuses more).
pub const MAX_VERSIONS: usize = 20;

/// How far past this device's clock a new message may be dated (ADR-0007 Amendment A).
const AHEAD_MS: i64 = 10 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: Id,
    pub title: String,
    /// `ModelRef` string last used in this conversation.
    pub model: Option<String>,
    /// The project this chat belongs to (T-PRJ-01), if any.
    pub project_id: Option<Id>,
    /// An incognito chat (ADR-0020 §4.1): set at creation, never changed. It doesn't read or
    /// add memories, isn't searched or indexed, isn't synced, and is deleted when closed.
    #[serde(default)]
    pub incognito: bool,
    pub created_at: i64,
    pub updated_at: i64,
    /// The origins of a title made from tagged content (ADR-0022): whoever shows the
    /// title passes them on, like any tagged content. Empty for the person's own title.
    #[serde(default, skip_serializing_if = "Origins::is_empty")]
    pub title_origins: Origins,
}

/// Lifecycle of a stored message. Assistant messages start `Streaming` and end in one of
/// the other states; user messages are written `Complete`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    Streaming,
    Complete,
    Cancelled,
    Error,
}

impl MessageStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Streaming => "streaming",
            Self::Complete => "complete",
            Self::Cancelled => "cancelled",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: Id,
    pub conversation_id: Id,
    pub role: Role,
    pub content: Vec<ContentPart>,
    pub tool_calls: Vec<ToolCall>,
    pub tool_call_id: Option<String>,
    pub model: Option<String>,
    pub status: MessageStatus,
    pub finish_reason: Option<FinishReason>,
    pub error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Where its content came from (ADR-0022): a tool result from a connected service with
    /// a data rule, and every message a run wrote after reading one. Empty for most.
    pub origins: Origins,
    /// Its content was removed (expired or its service disconnected) and replaced by a
    /// marker.
    pub redacted: bool,
    /// The web pages the model's own search cited (#369): untrusted, shown as text.
    #[serde(default)]
    pub web_citations: Vec<WebCitation>,
    /// Google's Search Suggestions for a grounded Gemini answer (#707): third-party HTML,
    /// shown only in the sandboxed frame, which loads it by message id. The UI gets only
    /// `has_search_suggestions`, never the HTML. Gone when the message is redacted.
    #[serde(
        rename = "has_search_suggestions",
        serialize_with = "is_some",
        skip_deserializing
    )]
    pub search_suggestions: Option<String>,
    /// Where it sits among the versions of its turn, on the shown path; `None` when the turn
    /// has one version or versions are off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<Versions>,
}

/// A message's place among the versions of its turn ("2 of 3"), with its neighbours.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Versions {
    /// 1-based.
    pub index: u32,
    pub count: u32,
    pub previous: Option<Id>,
    pub next: Option<Id>,
}

fn is_some<S: serde::Serializer>(v: &Option<String>, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_bool(v.is_some())
}

/// Google's Search Suggestions kept for `message_id` (#707), if it has any and isn't
/// redacted.
pub fn search_suggestions(conn: &Connection, message_id: Id) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT search_suggestions FROM store_messages
             WHERE id = ?1 AND redacted_at IS NULL",
            [message_id.to_string()],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

impl StoredMessage {
    /// The plain text of all text parts, concatenated.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|p| match p {
                ContentPart::Text { text } => Some(text.as_str()),
                ContentPart::Image { .. } => None,
            })
            .collect()
    }

    /// The `dn-core` message to send back to a model.
    pub fn to_chat_message(&self) -> ChatMessage {
        ChatMessage {
            role: self.role,
            content: self.content.clone(),
            tool_calls: self.tool_calls.clone(),
            tool_call_id: self.tool_call_id.clone(),
            // Citations and suggestions are for showing the answer, not model input.
            web_citations: vec![],
            search_suggestions: None,
            // Stored messages carry no provider state (it is in memory only).
            provider_state: None,
        }
    }
}

/// What to write for a new message.
#[derive(Clone, Debug)]
pub struct NewMessage {
    pub role: Role,
    pub content: Vec<ContentPart>,
    /// Required when `role == Tool`: the call this message answers.
    pub tool_call_id: Option<String>,
    pub model: Option<String>,
    pub status: MessageStatus,
    /// Where its content came from (ADR-0022).
    pub origins: Origins,
    /// A failed tool result's reason, a fixed code such as `tool_failure:declined`
    /// (`dn_agent::ToolFailure::stored`); `None` for everything else.
    pub error: Option<String>,
}

impl NewMessage {
    /// With the origins of what its content came from.
    pub fn with_origins(mut self, origins: Origins) -> Self {
        self.origins = origins;
        self
    }

    pub fn user_text(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: vec![ContentPart::Text { text: text.into() }],
            tool_call_id: None,
            model: None,
            status: MessageStatus::Complete,
            origins: Origins::new(),
            error: None,
        }
    }

    /// A tool result answering `tool_call_id`.
    pub fn tool_result(tool_call_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            role: Role::Tool,
            content: vec![ContentPart::Text { text: text.into() }],
            tool_call_id: Some(tool_call_id.into()),
            model: None,
            status: MessageStatus::Complete,
            origins: Origins::new(),
            error: None,
        }
    }

    /// An empty assistant message that a stream will fill.
    pub fn assistant_placeholder(model: Option<String>) -> Self {
        Self {
            role: Role::Assistant,
            content: vec![],
            tool_call_id: None,
            model,
            status: MessageStatus::Streaming,
            origins: Origins::new(),
            error: None,
        }
    }
}

/// Final state written when a stream ends.
#[derive(Clone, Debug)]
pub struct MessageOutcome {
    pub content: Vec<ContentPart>,
    pub tool_calls: Vec<ToolCall>,
    pub status: MessageStatus,
    pub finish_reason: Option<FinishReason>,
    pub error: Option<String>,
    /// The pages the model's own search cited (#369); not kept if the message is redacted.
    pub web_citations: Vec<WebCitation>,
    /// Google's Search Suggestions (#707), at most `MAX_SEARCH_SUGGESTIONS` bytes; not kept
    /// if the message is redacted.
    pub search_suggestions: Option<String>,
}

fn enum_str<T: Serialize>(v: &T) -> Result<String> {
    match serde_json::to_value(v)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(StoreError::Invalid(format!("not a unit enum: {other}"))),
    }
}

fn enum_from<T: for<'de> Deserialize<'de>>(s: &str) -> Result<T> {
    Ok(serde_json::from_value(serde_json::Value::String(
        s.to_string(),
    ))?)
}

pub(crate) fn parse_id(s: &str) -> Result<Id> {
    uuid::Uuid::parse_str(s)
        .map(Id)
        .map_err(|e| StoreError::Invalid(format!("id `{s}`: {e}")))
}

fn conversation_from_row(r: &Row<'_>) -> Result<Conversation> {
    Ok(Conversation {
        id: parse_id(&r.get::<_, String>(0)?)?,
        title: r.get(1)?,
        model: r.get(2)?,
        created_at: r.get(3)?,
        updated_at: r.get(4)?,
        project_id: r
            .get::<_, Option<String>>(5)?
            .as_deref()
            .map(parse_id)
            .transpose()?,
        incognito: r.get::<_, i64>(6)? == 1,
        title_origins: Origins::from_json(r.get::<_, Option<String>>(7)?.as_deref())
            .map_err(|e| StoreError::Invalid(e.to_string()))?,
    })
}

const CONVERSATION_COLS: &str =
    "id, title, model, created_at, updated_at, project_id, incognito, title_origins";

pub fn create_conversation(conn: &Connection, title: &str) -> Result<Conversation> {
    create_conversation_in(conn, title, None)
}

/// Creates a conversation, in `project_id` when given (which must be a live project).
pub fn create_conversation_in(
    conn: &Connection,
    title: &str,
    project_id: Option<Id>,
) -> Result<Conversation> {
    create_conversation_with(conn, title, project_id, false)
}

/// Creates a conversation, incognito or not; that can't change afterwards.
pub fn create_conversation_with(
    conn: &Connection,
    title: &str,
    project_id: Option<Id>,
    incognito: bool,
) -> Result<Conversation> {
    let tx = conn.unchecked_transaction()?;
    if let Some(p) = project_id {
        crate::project::get_project(&tx, p)?;
    }
    let now = now_ms();
    let c = Conversation {
        id: Id::new(),
        title: title.to_string(),
        model: None,
        project_id,
        incognito,
        created_at: now,
        updated_at: now,
        title_origins: Origins::new(),
    };
    tx.execute(
        "INSERT INTO store_conversations
           (id, title, model, created_at, updated_at, project_id, incognito)
         VALUES (?1, ?2, NULL, ?3, ?3, ?4, ?5)",
        params![
            c.id.to_string(),
            c.title,
            now,
            project_id.map(|p| p.to_string()),
            incognito as i64
        ],
    )?;
    tx.commit()?;
    Ok(c)
}

/// Moves a live conversation into `project_id` (a live project) or, with `None`, out of
/// any project (#136). Returns the project it was in before, so the move can be undone.
/// Its next message uses the new project's instructions; earlier answers stay as they are.
pub fn set_conversation_project(
    conn: &Connection,
    id: Id,
    project_id: Option<Id>,
) -> Result<Option<Id>> {
    let tx = conn.unchecked_transaction()?;
    let before = get_conversation(&tx, id)?.project_id;
    if let Some(p) = project_id {
        crate::project::get_project(&tx, p)?;
    }
    tx.execute(
        "UPDATE store_conversations SET project_id = ?2, updated_at = ?3
         WHERE id = ?1 AND deleted_at IS NULL",
        params![id.to_string(), project_id.map(|p| p.to_string()), now_ms()],
    )?;
    tx.commit()?;
    Ok(before)
}

/// Live conversations of a live project, most recently updated first.
pub fn list_project_conversations(conn: &Connection, project_id: Id) -> Result<Vec<Conversation>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {CONVERSATION_COLS} FROM store_conversations
         WHERE deleted_at IS NULL AND project_id = ?1 ORDER BY updated_at DESC, id DESC"
    ))?;
    let mut rows = stmt.query([project_id.to_string()])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        out.push(conversation_from_row(r)?);
    }
    Ok(out)
}

/// Live (not deleted) conversations, most recently updated first.
pub fn list_conversations(conn: &Connection) -> Result<Vec<Conversation>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {CONVERSATION_COLS} FROM store_conversations
         WHERE deleted_at IS NULL ORDER BY updated_at DESC, id DESC"
    ))?;
    let mut rows = stmt.query([])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        out.push(conversation_from_row(r)?);
    }
    Ok(out)
}

pub fn get_conversation(conn: &Connection, id: Id) -> Result<Conversation> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {CONVERSATION_COLS} FROM store_conversations
         WHERE id = ?1 AND deleted_at IS NULL"
    ))?;
    let mut rows = stmt.query([id.to_string()])?;
    match rows.next()? {
        Some(r) => conversation_from_row(r),
        None => Err(StoreError::NotFound(format!("conversation {id}"))),
    }
}

/// Whether the chat is an incognito one, found even when it was deleted and is waiting for its
/// purge (unlike [`get_conversation`]). `NotFound` when there is no such row at all.
pub fn is_incognito_chat(conn: &Connection, id: Id) -> Result<bool> {
    conn.query_row(
        "SELECT incognito FROM store_conversations WHERE id = ?1",
        [id.to_string()],
        |r| r.get::<_, i64>(0),
    )
    .optional()?
    .map(|v| v == 1)
    .ok_or_else(|| StoreError::NotFound(format!("conversation {id}")))
}

/// Whether a conversation row exists, deleted or not.
pub fn conversation_exists(conn: &Connection, id: Id) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM store_conversations WHERE id = ?1",
            [id.to_string()],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The person's own title: it is theirs, so removal never resets it (ADR-0022).
pub fn rename_conversation(conn: &Connection, id: Id, title: &str) -> Result<()> {
    touch(conn, id, "title = ?2, title_origins = NULL", title)
}

/// How many live (not deleted) chats name each model (model ref → chats).
pub fn model_uses(conn: &Connection) -> Result<std::collections::BTreeMap<String, u32>> {
    let mut stmt = conn.prepare(
        "SELECT model, COUNT(*) FROM store_conversations WHERE model IS NOT NULL AND deleted_at IS NULL \
         GROUP BY model",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

pub fn set_conversation_model(conn: &Connection, id: Id, model: &str) -> Result<()> {
    touch(conn, id, "model = ?2", model)
}

/// Every chat that holds the model `old` holds `new` instead, for a model whose id changed. The chats' times
/// don't change: nothing happened in them. Returns how many chats were changed.
pub fn rename_conversation_model(conn: &Connection, old: &str, new: &str) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE store_conversations SET model = ?2 WHERE model = ?1",
        rusqlite::params![old, new],
    )?)
}

fn touch(conn: &Connection, id: Id, set: &str, value: &str) -> Result<()> {
    let n = conn.execute(
        &format!(
            "UPDATE store_conversations SET {set}, updated_at = ?3
             WHERE id = ?1 AND deleted_at IS NULL"
        ),
        params![id.to_string(), value, now_ms()],
    )?;
    if n == 0 {
        return Err(StoreError::NotFound(format!("conversation {id}")));
    }
    Ok(())
}

/// Soft-deletes a conversation: it disappears from lists and can be brought back with
/// [`restore_conversation`] until [`purge_deleted`] removes it for good.
pub fn delete_conversation(conn: &Connection, id: Id) -> Result<()> {
    let now = now_ms();
    let n = conn.execute(
        "UPDATE store_conversations SET deleted_at = ?2, updated_at = ?2
         WHERE id = ?1 AND deleted_at IS NULL",
        params![id.to_string(), now],
    )?;
    if n == 0 {
        return Err(StoreError::NotFound(format!("conversation {id}")));
    }
    Ok(())
}

/// Undoes [`delete_conversation`] if the conversation has not been purged yet.
pub fn restore_conversation(conn: &Connection, id: Id) -> Result<()> {
    let n = conn.execute(
        "UPDATE store_conversations SET deleted_at = NULL, updated_at = ?2
         WHERE id = ?1 AND deleted_at IS NOT NULL",
        params![id.to_string(), now_ms()],
    )?;
    if n == 0 {
        return Err(StoreError::NotFound(format!("deleted conversation {id}")));
    }
    Ok(())
}

/// Permanently removes conversations deleted at or before `before_ms`: the row and its
/// messages go, and only `store_tombstones(id, deleted_at)` stays, with no title, model or
/// content, so sync can carry the deletion (ADR-0008). Returns the purged ids, so other
/// crates can drop their rows for them.
pub fn purge_deleted(conn: &Connection, before_ms: i64) -> Result<Vec<Id>> {
    let tx = conn.unchecked_transaction()?;
    let ids = {
        let mut stmt = tx.prepare(
            "SELECT id FROM store_conversations
             WHERE deleted_at IS NOT NULL AND deleted_at <= ?1",
        )?;
        let rows = stmt.query_map([before_ms], |r| r.get::<_, String>(0))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(parse_id(&row?)?);
        }
        ids
    };
    tx.execute(
        "INSERT OR REPLACE INTO store_tombstones (id, deleted_at, kind)
         SELECT id, deleted_at, 'conversation' FROM store_conversations
         WHERE deleted_at IS NOT NULL AND deleted_at <= ?1 AND incognito = 0",
        [before_ms],
    )?;
    tx.execute(
        "DELETE FROM store_messages WHERE conversation_id IN (
             SELECT id FROM store_conversations
             WHERE deleted_at IS NOT NULL AND deleted_at <= ?1)",
        [before_ms],
    )?;
    tx.execute(
        "DELETE FROM store_summaries WHERE conversation_id IN (
             SELECT id FROM store_conversations
             WHERE deleted_at IS NOT NULL AND deleted_at <= ?1)",
        [before_ms],
    )?;
    tx.execute(
        "DELETE FROM store_conversations
         WHERE deleted_at IS NOT NULL AND deleted_at <= ?1",
        [before_ms],
    )?;
    tx.commit()?;
    if !ids.is_empty() {
        crate::checkpoint(conn);
    }
    Ok(ids)
}

/// Deletes every incognito chat for good, with its messages, and leaves no tombstone: they
/// were never synced, so there's nothing to tell other devices. Run at start, before sync
/// and indexing, for chats left open when the app quit. Returns their ids, so other crates
/// drop their rows (artifacts, chat files).
pub fn purge_incognito(conn: &Connection) -> Result<Vec<Id>> {
    let tx = conn.unchecked_transaction()?;
    let ids = {
        let mut stmt = tx.prepare("SELECT id FROM store_conversations WHERE incognito = 1")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(parse_id(&row?)?);
        }
        ids
    };
    tx.execute("DELETE FROM store_messages WHERE incognito = 1", [])?;
    tx.execute(
        "DELETE FROM store_summaries WHERE conversation_id IN
             (SELECT id FROM store_conversations WHERE incognito = 1)",
        [],
    )?;
    tx.execute("DELETE FROM store_conversations WHERE incognito = 1", [])?;
    tx.commit()?;
    Ok(ids)
}

/// The ids of every incognito chat, including one that was deleted and is waiting for its
/// purge: for the sweep at quit.
pub fn incognito_chat_ids(conn: &Connection) -> Result<Vec<Id>> {
    let mut stmt = conn.prepare("SELECT id FROM store_conversations WHERE incognito = 1")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut ids = Vec::new();
    for row in rows {
        ids.push(parse_id(&row?)?);
    }
    Ok(ids)
}

/// Deletes one incognito chat for good, with its messages and summaries, as [`purge_incognito`]
/// does for all of them, and leaves no tombstone. Returns false, and deletes nothing, when
/// `id` is not an incognito chat: no other chat is ever deleted this way. The caller runs
/// [`crate::checkpoint`] afterwards, when it can afford the wait (it may wait for readers), so
/// the deleted text doesn't linger in old WAL frames.
pub fn purge_incognito_chat(conn: &Connection, id: Id) -> Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let id = id.to_string();
    let incognito: Option<i64> = tx
        .query_row(
            "SELECT incognito FROM store_conversations WHERE id = ?1",
            [&id],
            |r| r.get(0),
        )
        .optional()?;
    if incognito != Some(1) {
        return Ok(false);
    }
    tx.execute(
        "DELETE FROM store_messages WHERE conversation_id = ?1",
        [&id],
    )?;
    tx.execute(
        "DELETE FROM store_summaries WHERE conversation_id = ?1",
        [&id],
    )?;
    tx.execute(
        "DELETE FROM store_conversations WHERE id = ?1 AND incognito = 1",
        [&id],
    )?;
    tx.commit()?;
    Ok(true)
}

/// Ids and deletion times of purged conversations, oldest first.
pub fn list_tombstones(conn: &Connection) -> Result<Vec<(Id, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT id, deleted_at FROM store_tombstones WHERE kind = 'conversation'
         ORDER BY deleted_at, id",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (s, at) = row?;
        out.push((parse_id(&s)?, at));
    }
    Ok(out)
}

/// Whether the conversation with this id (as stored, e.g. from another crate's scope
/// string) has been purged.
pub fn is_purged(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM store_tombstones WHERE id = ?1 AND kind = 'conversation'",
            [id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Deletes every conversation, message, project, project file and tombstone ("Delete
/// all local data"). The app deletes the project files' local copies itself.
pub fn delete_all(conn: &Connection) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM store_messages", [])?;
    tx.execute("DELETE FROM store_summaries", [])?;
    tx.execute("DELETE FROM store_conversations", [])?;
    tx.execute("DELETE FROM store_project_files", [])?;
    tx.execute("DELETE FROM store_projects", [])?;
    tx.execute("DELETE FROM store_tombstones", [])?;
    // A local wipe is never sent to other devices as deletions.
    tx.execute("DELETE FROM store_sync_log", [])?;
    tx.commit()?;
    crate::checkpoint(conn);
    Ok(())
}

pub fn add_message(conn: &Connection, conversation_id: Id, m: NewMessage) -> Result<StoredMessage> {
    insert_message(conn, conversation_id, m, Place::End)
}

/// Adds `m` right after the message `after` in its chat (#484: content put back after
/// the marker it replaces), rather than at the end.
///
/// `m` takes `after`'s time and the id `after.id + 1`, so no row can sort between them, and
/// what followed `after` now follows `m` (ADR-0007 Amendment A). It fails, writing nothing,
/// if that id is taken or the addition would change the id's version or variant bits.
pub fn add_message_after(conn: &Connection, after: Id, m: NewMessage) -> Result<StoredMessage> {
    let conversation_id: String = conn
        .query_row(
            "SELECT conversation_id FROM store_messages WHERE id = ?1",
            [after.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("message {after}")))?;
    insert_message(conn, parse_id(&conversation_id)?, m, Place::After(after))
}

/// Adds `m` as a new version of `of`, a message on the shown path: it follows the same
/// message `of` follows, and is shown from now on. Refused while versions are off, while an
/// answer is streaming, and past [`MAX_VERSIONS`].
pub fn edit_message(
    conn: &Connection,
    conversation_id: Id,
    of: Id,
    m: NewMessage,
) -> Result<StoredMessage> {
    insert_message(conn, conversation_id, m, Place::VersionOf(of))
}

/// Shows `id` and the answers below it: the choice is kept on this device only. Refused
/// while versions are off (a choice row would mean this device holds versions) and while an
/// answer is being written.
pub fn choose_version(conn: &Connection, conversation_id: Id, id: Id) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    if !versions_on(&tx)? {
        return Err(StoreError::Invalid("message versions are off".into()));
    }
    refuse_while_streaming(&tx, conversation_id)?;
    let view = View::load(&tx, conversation_id)?;
    let key = view
        .tree
        .parent_of(&id.to_string())
        .ok_or_else(|| {
            StoreError::NotFound(format!("message {id} in conversation {conversation_id}"))
        })?
        .to_owned();
    set_choice(&tx, conversation_id, &key, &id.to_string())?;
    drop_summary_off_path(&tx, conversation_id)?;
    tx.commit()?;
    Ok(())
}

/// Whether message `id` is on the path shown now (every message, with versions off).
pub fn is_shown(conn: &Connection, conversation_id: Id, id: Id) -> Result<bool> {
    let view = View::load(conn, conversation_id)?;
    let id = id.to_string();
    Ok(view.path().contains(&id.as_str()))
}

/// A message on the shown path, read without its content: for checks that only need to know
/// what the chat shows (the memory source check, ADR-0046 §4.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub id: Id,
    pub redacted: bool,
    pub updated_at: i64,
}

/// The messages on the path shown now (every message, with versions off), in order, without
/// parsing their content.
pub fn shown(conn: &Connection, conversation_id: Id) -> Result<Vec<Shown>> {
    let view = View::load(conn, conversation_id)?;
    let mut stmt = conn.prepare(
        "SELECT id, redacted_at IS NOT NULL, updated_at FROM store_messages
         WHERE conversation_id = ?1",
    )?;
    let mut by_id: HashMap<String, (bool, i64)> = stmt
        .query_map([conversation_id.to_string()], |r| {
            Ok((r.get(0)?, (r.get(1)?, r.get(2)?)))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for id in view.path() {
        if let Some((redacted, updated_at)) = by_id.remove(id) {
            out.push(Shown {
                id: parse_id(id)?,
                redacted,
                updated_at,
            });
        }
    }
    Ok(out)
}

/// Whether message `id` was redacted; `None` when there's no such message.
pub fn is_redacted(conn: &Connection, id: Id) -> Result<Option<bool>> {
    Ok(conn
        .query_row(
            "SELECT redacted_at IS NOT NULL FROM store_messages WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()?)
}

/// Whether Edit keeps versions on this device (ADR-0007 Amendment A, point 3).
pub fn versions_on(conn: &Connection) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT versions_on FROM store_message_versions WHERE id = 1",
        [],
        |r| r.get::<_, i64>(0),
    )? != 0)
}

/// Turns versions on or off: the one switch. They start off; the app turns them on when this
/// device is in no sync group, and sync turns them on once its group has them on
/// (`dn_sync::versions`), or off while it doesn't and this device holds none.
pub fn set_versions_on(conn: &Connection, on: bool) -> Result<()> {
    conn.execute(
        "UPDATE store_message_versions SET versions_on = ?1 WHERE id = 1",
        [i64::from(on)],
    )?;
    Ok(())
}

/// Turns versions on, and leaves them on if they are.
pub fn turn_versions_on(conn: &Connection) -> Result<()> {
    set_versions_on(conn, true)
}

/// Whether this device keeps message versions: a turn with more than one version, or a
/// version chosen here. Such a device doesn't join a group where versions are off.
pub fn holds_versions(conn: &Connection) -> Result<bool> {
    let held: Option<i64> = conn
        .query_row(
            "SELECT 1 WHERE EXISTS (SELECT 1 FROM store_message_choice)
                OR EXISTS (SELECT 1 FROM store_messages WHERE parent_id IS NOT NULL
                           GROUP BY conversation_id, parent_id HAVING count(*) > 1)",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(held.is_some())
}

/// Raises the clock the bound on a new message's time counts from: sync's local HLC time,
/// which is at least the HLC of every change applied here. It never goes back, and the row
/// is written only when the value moves.
pub fn raise_clock_floor(conn: &Connection, hlc_ms: i64) -> Result<()> {
    conn.execute(
        "UPDATE store_message_versions SET clock_floor = ?1 WHERE id = 1 AND clock_floor < ?1",
        [hlc_ms],
    )?;
    Ok(())
}

fn refuse_while_streaming(conn: &Connection, conversation_id: Id) -> Result<()> {
    let streaming: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM store_messages WHERE conversation_id = ?1 AND status = 'streaming'",
            [conversation_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    match streaming {
        Some(_) => Err(StoreError::Invalid(
            "an answer is still being written".into(),
        )),
        None => Ok(()),
    }
}

/// The latest time a new message may have: this device's clock (or its HLC, if that is
/// ahead) plus ten minutes and one millisecond.
fn time_bound(conn: &Connection, now: i64) -> Result<i64> {
    let floor: i64 = conn.query_row(
        "SELECT clock_floor FROM store_message_versions WHERE id = 1",
        [],
        |r| r.get(0),
    )?;
    Ok(now.max(floor) + AHEAD_MS + 1)
}

/// This device's messages dated past the bound on a new message's time (`now`, or the
/// latest clock seen in sync if later, + 10 minutes + 1 ms), oldest first: written while its
/// clock was wrong. A put-back (dated as the message it follows) isn't one of them: its time
/// is defined by that message. Sync re-dates those it hasn't sent with [`redate`].
pub fn dated_past_bound(conn: &Connection, now: i64) -> Result<Vec<String>> {
    let bound = time_bound(conn, now)?;
    let mut stmt = conn.prepare(
        "SELECT m.id FROM store_messages m
         LEFT JOIN store_messages p ON p.id = m.parent_id
         WHERE m.created_at > ?1 AND m.incognito = 0
           AND (p.id IS NULL OR p.created_at <> m.created_at)
         ORDER BY m.created_at, m.id",
    )?;
    let rows = stmt.query_map([bound], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The put-backs (`add_message_after`) that follow `ids`, as (put-back, the message it
/// follows): dated as that message, so they move with it when it is re-dated.
pub fn put_backs_of(conn: &Connection, ids: &[String]) -> Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT m.id, p.id FROM store_messages m JOIN store_messages p ON p.id = m.parent_id
         WHERE p.id = ?1 AND m.created_at = p.created_at AND m.id <> p.id",
    )?;
    let mut out = Vec::new();
    for id in ids {
        for row in stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))? {
            out.push(row?);
        }
    }
    Ok(out)
}

/// Re-dates `ids` (from [`dated_past_bound`], in its order), parents first: each gets
/// `min(max(now, its parent's time + 1), bound)`, so a parent still sorts before its
/// children. A put-back in `put_backs` (from [`put_backs_of`]) takes the new time of the
/// message it follows, as it did the old one, so it still sorts right after it. Returns how
/// many changed.
pub fn redate(
    conn: &Connection,
    ids: &[String],
    put_backs: &[(String, String)],
    now: i64,
) -> Result<usize> {
    let tx = conn.unchecked_transaction()?;
    let mut n = 0;
    for id in ids {
        let parent_at: Option<i64> = tx
            .query_row(
                "SELECT p.created_at FROM store_messages m
                 JOIN store_messages p ON p.id = m.parent_id
                 WHERE m.id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let at = writer_time(&tx, now, parent_at)?;
        let moved = tx.execute(
            "UPDATE store_messages SET created_at = ?2 WHERE id = ?1 AND created_at > ?2",
            params![id, at],
        )?;
        n += moved;
        if moved > 0 {
            for (put_back, _) in put_backs.iter().filter(|(_, after)| after == id) {
                n += tx.execute(
                    "UPDATE store_messages SET created_at = ?2 WHERE id = ?1",
                    params![put_back, at],
                )?;
            }
        }
    }
    tx.commit()?;
    Ok(n)
}

/// The time of a new message that follows a message dated `parent_at`: after its parent,
/// within the bound.
fn writer_time(conn: &Connection, now: i64, parent_at: Option<i64>) -> Result<i64> {
    let wanted = parent_at.map_or(now, |p| now.max(p.saturating_add(1)));
    Ok(wanted.min(time_bound(conn, now)?))
}

/// Where a new message goes.
pub(crate) enum Place {
    /// After the end of the shown path.
    End,
    /// Right after this message (#484).
    After(Id),
    /// As a new version of this message.
    VersionOf(Id),
}

/// The tree of one chat, the choices made on this device, and whether versions are on.
struct View {
    tree: Tree,
    choices: HashMap<String, String>,
    on: bool,
}

impl View {
    fn load(conn: &Connection, conversation_id: Id) -> Result<Self> {
        let mut stmt = conn.prepare(
            "SELECT id, created_at, parent_id FROM store_messages WHERE conversation_id = ?1",
        )?;
        let nodes = stmt
            .query_map([conversation_id.to_string()], |r| {
                Ok(Node {
                    id: r.get(0)?,
                    created_at: r.get(1)?,
                    parent_id: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut stmt = conn.prepare(
            "SELECT parent_key, chosen_id FROM store_message_choice WHERE conversation_id = ?1",
        )?;
        let choices = stmt
            .query_map([conversation_id.to_string()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<HashMap<String, String>>>()?;
        Ok(Self {
            tree: Tree::new(nodes),
            choices,
            on: versions_on(conn)?,
        })
    }

    fn path(&self) -> Vec<&str> {
        self.tree.shown_path(&self.choices, self.on)
    }

    fn versions_of(&self, id: &str) -> Option<Versions> {
        if !self.on {
            return None;
        }
        let all = self.tree.siblings(id);
        if all.len() < 2 {
            return None;
        }
        let i = all.iter().position(|s| *s == id)?;
        let at = |k: Option<usize>| k.and_then(|k| all.get(k)).and_then(|s| parse_id(s).ok());
        Some(Versions {
            index: u32::try_from(i + 1).unwrap_or(u32::MAX),
            count: u32::try_from(all.len()).unwrap_or(u32::MAX),
            previous: at(i.checked_sub(1)),
            next: at(Some(i + 1)),
        })
    }
}

fn set_choice(conn: &Connection, conversation_id: Id, key: &str, chosen: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO store_message_choice (conversation_id, parent_key, chosen_id)
         VALUES (?1, ?2, ?3)
         ON CONFLICT (conversation_id, parent_key) DO UPDATE SET chosen_id = excluded.chosen_id",
        params![conversation_id.to_string(), key, chosen],
    )?;
    Ok(())
}

/// Before `id` is deleted: if it is on the shown path and other versions of its turn stay,
/// the fork keeps naming it, so no hidden version is promoted in its place.
pub(crate) fn keep_place(conn: &Connection, conversation_id: Id, id: &str) -> Result<()> {
    if !versions_on(conn)? {
        return Ok(());
    }
    let view = View::load(conn, conversation_id)?;
    if !view.path().contains(&id) || view.tree.siblings(id).len() < 2 {
        return Ok(());
    }
    let key = view.tree.parent_of(id).unwrap_or(ROOT);
    conn.execute(
        "INSERT OR IGNORE INTO store_message_choice (conversation_id, parent_key, chosen_id)
         VALUES (?1, ?2, ?3)",
        params![conversation_id.to_string(), key, id],
    )?;
    Ok(())
}

/// A running summary whose first verbatim message isn't on the shown path no longer matches
/// the chat (#510): it goes now, not at the next turn.
pub(crate) fn drop_summary_off_path(conn: &Connection, conversation_id: Id) -> Result<()> {
    if !versions_on(conn)? {
        // Every message is shown: the summary goes only if its first message is gone.
        conn.execute(
            "DELETE FROM store_summaries WHERE conversation_id = ?1 AND first_verbatim NOT IN
                 (SELECT id FROM store_messages WHERE conversation_id = ?1)",
            [conversation_id.to_string()],
        )?;
        return Ok(());
    }
    let view = View::load(conn, conversation_id)?;
    let path: HashSet<&str> = view.path().into_iter().collect();
    let first: Option<String> = conn
        .query_row(
            "SELECT first_verbatim FROM store_summaries WHERE conversation_id = ?1",
            [conversation_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    if first.is_some_and(|f| !path.contains(f.as_str())) {
        conn.execute(
            "DELETE FROM store_summaries WHERE conversation_id = ?1",
            [conversation_id.to_string()],
        )?;
    }
    Ok(())
}

/// The id right after `id`: one more as a 128-bit value, with the same version and variant.
fn next_id(id: Id) -> Result<Id> {
    let next = id
        .0
        .as_u128()
        .checked_add(1)
        .map(uuid::Uuid::from_u128)
        .filter(|n| {
            n.get_version_num() == id.0.get_version_num() && n.get_variant() == id.0.get_variant()
        });
    next.map(Id)
        .ok_or_else(|| StoreError::Invalid(format!("no id is free right after message {id}")))
}

fn created_at_of(conn: &Connection, id: &str) -> Result<i64> {
    conn.query_row(
        "SELECT created_at FROM store_messages WHERE id = ?1",
        [id],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| StoreError::NotFound(format!("message {id}")))
}

fn insert_message(
    conn: &Connection,
    conversation_id: Id,
    m: NewMessage,
    place: Place,
) -> Result<StoredMessage> {
    let tx = conn.unchecked_transaction()?;
    let msg = insert_message_in(&tx, conversation_id, m, place)?;
    tx.commit()?;
    Ok(msg)
}

/// [`insert_message`] inside a transaction the caller owns and commits.
pub(crate) fn insert_message_in(
    tx: &Connection,
    conversation_id: Id,
    m: NewMessage,
    place: Place,
) -> Result<StoredMessage> {
    // Fail with NotFound rather than a foreign-key error.
    get_conversation(tx, conversation_id)?;
    crate::retention::check_writable(tx, &m.origins)?;
    let now = now_ms();
    let on = versions_on(tx)?;
    // The new row's id, the message it follows ('' for the first; None derives it), and
    // its time. With versions off no tree is built: the end is the last row, as before.
    let (id, parent, created): (Id, Option<String>, i64) = match place {
        Place::End if !on => {
            let last: Option<(String, i64)> = tx
                .query_row(
                    "SELECT id, created_at FROM store_messages WHERE conversation_id = ?1
                     ORDER BY created_at DESC, id DESC LIMIT 1",
                    [conversation_id.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let parent_at = last.as_ref().map(|(_, at)| *at);
            let parent = last.map_or(String::new(), |(id, _)| id);
            (Id::new(), Some(parent), writer_time(tx, now, parent_at)?)
        }
        Place::End => {
            let view = View::load(tx, conversation_id)?;
            let parent = view
                .path()
                .last()
                .map_or(String::new(), |p| (*p).to_owned());
            let parent_at = (!parent.is_empty())
                .then(|| created_at_of(tx, &parent))
                .transpose()?;
            (Id::new(), Some(parent), writer_time(tx, now, parent_at)?)
        }
        // As before: right after `after` in time, with a new id. Its parent is derived; the
        // adjacent-id put-back that keeps a tree in place comes with versions.
        Place::After(after) if !on => (Id::new(), None, created_at_of(tx, &after.to_string())? + 1),
        Place::After(after) => {
            let key = after.to_string();
            let at = created_at_of(tx, &key)?;
            let id = next_id(after)?;
            let taken: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM store_messages WHERE id = ?1",
                    [id.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            // Every row that followed `after` must sort after `m`; with adjacent ids, only a
            // row with `m`'s own id could not.
            if taken.is_some() {
                return Err(StoreError::Invalid(format!(
                    "no id is free right after message {after}"
                )));
            }
            (id, Some(key), at)
        }
        Place::VersionOf(_) if !on => {
            return Err(StoreError::Invalid(
                "versions are off: editing replaces the message instead".into(),
            ));
        }
        Place::VersionOf(of) => {
            let key = of.to_string();
            let view = View::load(tx, conversation_id)?;
            if !view.path().contains(&key.as_str()) {
                return Err(StoreError::Invalid(
                    "only a message that is shown can be edited".into(),
                ));
            }
            refuse_while_streaming(tx, conversation_id)?;
            if view.tree.siblings(&key).len() >= MAX_VERSIONS {
                return Err(StoreError::Invalid(format!(
                    "this message has {MAX_VERSIONS} versions, the most it can keep"
                )));
            }
            let parent = view.tree.parent_of(&key).unwrap_or(ROOT).to_owned();
            let parent_at = (!parent.is_empty())
                .then(|| created_at_of(tx, &parent))
                .transpose()?;
            (Id::new(), Some(parent), writer_time(tx, now, parent_at)?)
        }
    };
    let msg = StoredMessage {
        id,
        conversation_id,
        role: m.role,
        content: m.content,
        tool_calls: vec![],
        tool_call_id: m.tool_call_id,
        model: m.model,
        status: m.status,
        finish_reason: None,
        error: m.error,
        created_at: created,
        updated_at: now,
        origins: m.origins,
        redacted: false,
        web_citations: vec![],
        search_suggestions: None,
        versions: None,
    };
    let inserted = tx.execute(
        // `incognito` is copied from the chat (a trigger checks it matches).
        "INSERT INTO store_messages
           (id, conversation_id, role, content, tool_calls, tool_call_id, model, status,
            finish_reason, error, created_at, updated_at, incognito, origins, parent_id)
         SELECT ?1, ?2, ?3, ?4, '[]', ?5, ?6, ?7, NULL, ?11, ?10, ?8, incognito, ?9, ?12
         FROM store_conversations WHERE id = ?2",
        params![
            msg.id.to_string(),
            conversation_id.to_string(),
            enum_str(&msg.role)?,
            serde_json::to_string(&msg.content)?,
            msg.tool_call_id,
            msg.model,
            msg.status.as_str(),
            now,
            msg.origins.to_json(),
            created,
            msg.error,
            parent,
        ],
    )?;
    // The INSERT … SELECT writes nothing for a missing chat: never report that as done.
    if inserted != 1 {
        return Err(StoreError::NotFound(format!(
            "conversation {conversation_id}"
        )));
    }
    match place {
        Place::After(_) | Place::End if !on => {}
        Place::After(after) => {
            // What followed `after` by its stored parent now follows `m`; a row whose parent
            // is derived already does, as `m` sorts right after `after`.
            tx.execute(
                "UPDATE store_messages SET parent_id = ?3
                 WHERE conversation_id = ?1 AND parent_id = ?2 AND id <> ?3",
                params![
                    conversation_id.to_string(),
                    after.to_string(),
                    msg.id.to_string()
                ],
            )?;
        }
        Place::VersionOf(_) => {
            let key = parent.as_deref().unwrap_or(ROOT);
            set_choice(tx, conversation_id, key, &msg.id.to_string())?;
            drop_summary_off_path(tx, conversation_id)?;
        }
        Place::End => {
            // A version chosen here earlier must not hide what is written now.
            tx.execute(
                "UPDATE store_message_choice SET chosen_id = ?3
                 WHERE conversation_id = ?1 AND parent_key = ?2",
                params![conversation_id.to_string(), parent, msg.id.to_string()],
            )?;
        }
    }
    bump_conversation(tx, conversation_id, now)?;
    Ok(msg)
}

/// Writes the final content and status of a (streamed) message.
pub fn finish_message(conn: &Connection, id: Id, o: MessageOutcome) -> Result<()> {
    finish_message_with_origins(conn, id, o, &Origins::new())
}

/// [`finish_message`] for a reply that read tagged content: its origins are added in the
/// same transaction, so the content is never stored without them. If one of them was
/// revoked meanwhile, the reply is stored as the marker instead (ADR-0022).
pub fn finish_message_with_origins(
    conn: &Connection,
    id: Id,
    mut o: MessageOutcome,
    origins: &Origins,
) -> Result<()> {
    if o.search_suggestions
        .as_ref()
        .is_some_and(|h| h.len() > dn_core::chat::MAX_SEARCH_SUGGESTIONS)
    {
        return Err(StoreError::Invalid(
            "search suggestions larger than 64 KiB".into(),
        ));
    }
    let now = now_ms();
    let finish = o.finish_reason.as_ref().map(enum_str).transpose()?;
    let tx = conn.unchecked_transaction()?;
    if !origins.is_empty() {
        match crate::retention::check_writable(&tx, origins) {
            Ok(()) => {}
            Err(StoreError::OriginRemoved(_)) => {
                o.content = vec![ContentPart::Text {
                    text: dn_core::origin::MARKER_REVOKED.into(),
                }];
                for c in &mut o.tool_calls {
                    c.arguments = serde_json::json!({});
                }
                o.error = None;
                tx.execute(
                    "UPDATE store_messages SET content = ?3, web_citations = '[]', search_suggestions = NULL, redacted_at = coalesce(redacted_at, ?2)
                     WHERE id = ?1",
                    params![id.to_string(), now, serde_json::to_string(&o.content)?],
                )?;
            }
            Err(e) => return Err(e),
        }
        let stored: Option<String> = tx
            .query_row(
                "SELECT origins FROM store_messages WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let merged = Origins::from_json(stored.as_deref())
            .map_err(|e| StoreError::Invalid(e.to_string()))?
            .union(origins);
        tx.execute(
            "UPDATE store_messages SET origins = ?2 WHERE id = ?1",
            params![id.to_string(), merged.to_json()],
        )?;
    }
    let n = tx.execute(
        // A message redacted while it streamed (its origin removed, ADR-0022) keeps the
        // marker: the stream's content doesn't come back.
        "UPDATE store_messages
         SET content = CASE WHEN redacted_at IS NULL THEN ?2 ELSE content END,
             tool_calls = CASE WHEN redacted_at IS NULL THEN ?3 ELSE tool_calls END,
             status = ?4, finish_reason = ?5,
             error = CASE WHEN redacted_at IS NULL THEN ?6 ELSE NULL END,
             web_citations = CASE WHEN redacted_at IS NULL THEN ?8 ELSE '[]' END,
             search_suggestions = CASE WHEN redacted_at IS NULL THEN ?9 ELSE NULL END,
             updated_at = ?7
         WHERE id = ?1",
        params![
            id.to_string(),
            serde_json::to_string(&o.content)?,
            serde_json::to_string(&o.tool_calls)?,
            o.status.as_str(),
            finish,
            o.error,
            now,
            serde_json::to_string(&o.web_citations)?,
            o.search_suggestions,
        ],
    )?;
    if n == 0 {
        return Err(StoreError::NotFound(format!("message {id}")));
    }
    let conv: String = tx.query_row(
        "SELECT conversation_id FROM store_messages WHERE id = ?1",
        [id.to_string()],
        |r| r.get(0),
    )?;
    bump_conversation(&tx, parse_id(&conv)?, now)?;
    tx.commit()?;
    Ok(())
}

fn bump_conversation(conn: &Connection, id: Id, now: i64) -> Result<()> {
    conn.execute(
        "UPDATE store_conversations SET updated_at = ?2 WHERE id = ?1",
        params![id.to_string(), now],
    )?;
    Ok(())
}

const MESSAGE_COLS: &str = "id, conversation_id, role, content, tool_calls, tool_call_id, model,
    status, finish_reason, error, created_at, updated_at, origins, redacted_at, web_citations,
    search_suggestions";

fn message_from_row(r: &Row<'_>) -> Result<StoredMessage> {
    let role: String = r.get(2)?;
    let content: String = r.get(3)?;
    let tool_calls: String = r.get(4)?;
    let status: String = r.get(7)?;
    let finish: Option<String> = r.get(8)?;
    Ok(StoredMessage {
        id: parse_id(&r.get::<_, String>(0)?)?,
        conversation_id: parse_id(&r.get::<_, String>(1)?)?,
        role: enum_from(&role)?,
        content: serde_json::from_str(&content)?,
        tool_calls: serde_json::from_str(&tool_calls)?,
        tool_call_id: r.get(5)?,
        model: r.get(6)?,
        status: enum_from(&status)?,
        finish_reason: finish.as_deref().map(enum_from).transpose()?,
        error: r.get(9)?,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
        origins: Origins::from_json(r.get::<_, Option<String>>(12)?.as_deref())
            .map_err(|e| StoreError::Invalid(e.to_string()))?,
        redacted: r.get::<_, Option<i64>>(13)?.is_some(),
        web_citations: serde_json::from_str(&r.get::<_, String>(14)?)?,
        search_suggestions: r.get(15)?,
        versions: None,
    })
}

/// One stored message by id, shown or not (redaction, sync, retention and the report need
/// hidden versions too).
pub fn get_message(conn: &Connection, message_id: Id) -> Result<StoredMessage> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {MESSAGE_COLS} FROM store_messages WHERE id = ?1"
    ))?;
    let mut rows = stmt.query([message_id.to_string()])?;
    match rows.next()? {
        Some(r) => message_from_row(r),
        None => Err(StoreError::NotFound(format!("message {message_id}"))),
    }
}

/// Every message of a conversation, hidden versions included, in `(created_at, id)` order:
/// for sync, retention, purge, expiry and redaction (ADR-0007 Amendment A, point 5).
pub fn list_all_messages(conn: &Connection, conversation_id: Id) -> Result<Vec<StoredMessage>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {MESSAGE_COLS} FROM store_messages WHERE conversation_id = ?1
         ORDER BY created_at, id"
    ))?;
    let mut rows = stmt.query([conversation_id.to_string()])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        out.push(message_from_row(r)?);
    }
    Ok(out)
}

/// The messages of a conversation that are shown, in order: at each fork, the version
/// chosen on this device, or the newest. Hidden versions never reach a model, the search
/// index, memory or an export. With versions off, every message in order, as before.
pub fn list_messages(conn: &Connection, conversation_id: Id) -> Result<Vec<StoredMessage>> {
    if !versions_on(conn)? {
        return list_all_messages(conn, conversation_id);
    }
    let view = View::load(conn, conversation_id)?;
    let mut by_id: HashMap<String, StoredMessage> = list_all_messages(conn, conversation_id)?
        .into_iter()
        .map(|m| (m.id.to_string(), m))
        .collect();
    let mut out = vec![];
    for id in view.path() {
        if let Some(mut m) = by_id.remove(id) {
            m.versions = view.versions_of(id);
            out.push(m);
        }
    }
    Ok(out)
}

/// Adds `origins` to a message already stored (an answer that read a tagged tool result
/// after it was created): the message keeps the union, oldest time per origin. If one of
/// them was revoked meanwhile, the message is redacted to the marker in the same
/// transaction (its content may come from that origin) and `OriginRemoved` is returned.
pub fn add_message_origins(conn: &Connection, message_id: Id, origins: &Origins) -> Result<()> {
    if origins.is_empty() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    let refused = match crate::retention::check_writable(&tx, origins) {
        Ok(()) => None,
        Err(e @ StoreError::OriginRemoved(_)) => Some(e),
        Err(e) => return Err(e),
    };
    if refused.is_some() {
        let marker = serde_json::to_string(&[ContentPart::Text {
            text: dn_core::origin::MARKER_REVOKED.into(),
        }])?;
        let now = now_ms();
        tx.execute(
            "UPDATE store_messages SET
                 content = ?2,
                 tool_calls = (SELECT coalesce(json_group_array(json_set(value, '$.arguments', json('{}'))), '[]')
                               FROM json_each(store_messages.tool_calls)),
                 error = NULL,
                 web_citations = '[]',
                 search_suggestions = NULL,
                 redacted_at = coalesce(redacted_at, ?3),
                 updated_at = ?3
             WHERE id = ?1",
            params![message_id.to_string(), marker, now],
        )?;
    }
    let stored: Option<Option<String>> = tx
        .query_row(
            "SELECT origins FROM store_messages WHERE id = ?1",
            [message_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    let stored = stored.ok_or_else(|| StoreError::NotFound(format!("message {message_id}")))?;
    let merged = Origins::from_json(stored.as_deref())
        .map_err(|e| StoreError::Invalid(e.to_string()))?
        .union(origins);
    tx.execute(
        "UPDATE store_messages SET origins = ?2 WHERE id = ?1",
        params![message_id.to_string(), merged.to_json()],
    )?;
    tx.commit()?;
    match refused {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Deletes `from` and what follows it (used by regenerate, and by edit while versions are
/// off). With versions off, every later message, as before; with them on, only `from`'s
/// own branch, and other versions stay. Returns how many rows were removed.
pub fn truncate_from(conn: &Connection, conversation_id: Id, from: Id) -> Result<usize> {
    let tx = conn.unchecked_transaction()?;
    let here: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM store_messages WHERE id = ?1 AND conversation_id = ?2",
            params![from.to_string(), conversation_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    if here.is_none() {
        return Err(StoreError::NotFound(format!(
            "message {from} in conversation {conversation_id}"
        )));
    }
    if !versions_on(&tx)? {
        // The chat is one list, as before: `from` and every later message go.
        let (created_at, id): (i64, String) = tx.query_row(
            "SELECT created_at, id FROM store_messages WHERE id = ?1",
            [from.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let n = tx.execute(
            "DELETE FROM store_messages
             WHERE conversation_id = ?1 AND (created_at, id) >= (?2, ?3)",
            params![conversation_id.to_string(), created_at, id],
        )?;
        drop_summary_off_path(&tx, conversation_id)?;
        bump_conversation(&tx, conversation_id, now_ms())?;
        tx.commit()?;
        return Ok(n);
    }
    // `from` and what follows it on its own branch, never another version (ADR-0007
    // Amendment A, point 6).
    let doomed: Vec<String> = View::load(&tx, conversation_id)?
        .tree
        .descendants(&from.to_string())
        .into_iter()
        .map(str::to_owned)
        .collect();
    keep_place(&tx, conversation_id, &from.to_string())?;
    for id in &doomed {
        tx.execute(
            "DELETE FROM store_messages WHERE id = ?1 AND conversation_id = ?2",
            params![id, conversation_id.to_string()],
        )?;
    }
    drop_summary_off_path(&tx, conversation_id)?;
    bump_conversation(&tx, conversation_id, now_ms())?;
    tx.commit()?;
    Ok(doomed.len())
}

/// Marks assistant messages left `streaming` by a crash or forced quit as cancelled.
/// Call once at startup.
pub fn recover_interrupted(conn: &Connection) -> Result<usize> {
    Ok(conn.execute(
        "UPDATE store_messages SET status = 'cancelled', finish_reason = 'cancelled',
                updated_at = ?1
         WHERE status = 'streaming'",
        [now_ms()],
    )?)
}

#[cfg(test)]
mod tests {

    #[test]
    fn model_uses_counts_live_chats_per_model() {
        let c = crate::open_in_memory(&[]).unwrap();
        let a = create_conversation(&c, "a").unwrap();
        let b = create_conversation(&c, "b").unwrap();
        let gone = create_conversation(&c, "c").unwrap();
        for id in [a.id, b.id, gone.id] {
            set_conversation_model(&c, id, "byok:openai:gpt-4.1").unwrap();
        }
        delete_conversation(&c, gone.id).unwrap();
        create_conversation(&c, "no model").unwrap();
        assert_eq!(
            model_uses(&c).unwrap(),
            std::collections::BTreeMap::from([("byok:openai:gpt-4.1".to_string(), 2)])
        );
    }

    use super::*;
    use crate::open_in_memory;

    fn text(t: &str) -> Vec<ContentPart> {
        vec![ContentPart::Text { text: t.into() }]
    }

    /// A chat with versions on.
    fn versioned() -> (Connection, Id) {
        let c = crate::open_in_memory(&[]).unwrap();
        set_versions_on(&c, true).unwrap();
        let conv = create_conversation(&c, "t").unwrap().id;
        (c, conv)
    }

    fn shown(c: &Connection, conv: Id) -> Vec<String> {
        list_messages(c, conv)
            .unwrap()
            .iter()
            .map(|m| m.text())
            .collect()
    }

    fn stored_parent(c: &Connection, id: Id) -> Option<String> {
        c.query_row(
            "SELECT parent_id FROM store_messages WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// A row written straight to the table, at a chosen time, with a chosen stored parent.
    fn raw(c: &Connection, conv: Id, id: &str, at: i64, parent: Option<&str>, t: &str) {
        c.execute(
            "INSERT INTO store_messages (id, conversation_id, role, content, status, created_at,
                 updated_at, parent_id)
             VALUES (?1, ?2, 'user', ?3, 'complete', ?4, ?4, ?5)",
            params![
                id,
                conv.to_string(),
                serde_json::to_string(&text(t)).unwrap(),
                at,
                parent
            ],
        )
        .unwrap();
    }

    #[test]
    fn shown_lists_the_shown_path_like_list_messages_without_content() {
        let (c, conv) = versioned();
        let q = add_message(&c, conv, NewMessage::user_text("q1")).unwrap();
        let a = add_message(&c, conv, NewMessage::user_text("a1")).unwrap();
        let q2 = edit_message(&c, conv, q.id, NewMessage::user_text("q2")).unwrap();
        let ids = |c: &Connection| -> Vec<Id> {
            super::shown(c, conv)
                .unwrap()
                .iter()
                .map(|m| m.id)
                .collect()
        };
        let listed: Vec<Id> = list_messages(&c, conv)
            .unwrap()
            .iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids(&c), listed);
        assert_eq!(ids(&c), vec![q2.id]);
        choose_version(&c, conv, q.id).unwrap();
        assert_eq!(ids(&c), vec![q.id, a.id]);
        c.execute(
            "UPDATE store_messages SET redacted_at = 5 WHERE id = ?1",
            [a.id.to_string()],
        )
        .unwrap();
        assert!(super::shown(&c, conv).unwrap()[1].redacted);
        assert_eq!(is_redacted(&c, a.id).unwrap(), Some(true));
        assert_eq!(is_redacted(&c, q.id).unwrap(), Some(false));
        assert_eq!(is_redacted(&c, Id::new()).unwrap(), None);
        // Versions off: every message.
        set_versions_on(&c, false).unwrap();
        assert_eq!(ids(&c).len(), 3);
    }

    #[test]
    fn a_new_message_names_the_one_before_it() {
        let (c, conv) = versioned();
        let a = add_message(&c, conv, NewMessage::user_text("one")).unwrap();
        let b = add_message(&c, conv, NewMessage::user_text("two")).unwrap();
        assert_eq!(stored_parent(&c, a.id).as_deref(), Some(""));
        assert_eq!(stored_parent(&c, b.id), Some(a.id.to_string()));
        assert!(b.created_at > a.created_at);
    }

    #[test]
    fn an_edit_keeps_the_old_version_and_its_answer() {
        let (c, conv) = versioned();
        add_message(&c, conv, NewMessage::user_text("q1")).unwrap();
        add_message(&c, conv, NewMessage::user_text("a1")).unwrap();
        let q2 = add_message(&c, conv, NewMessage::user_text("q2")).unwrap();
        add_message(&c, conv, NewMessage::user_text("a2")).unwrap();
        let q2b = edit_message(&c, conv, q2.id, NewMessage::user_text("q2b")).unwrap();
        assert_eq!(shown(&c, conv), ["q1", "a1", "q2b"]);
        add_message(&c, conv, NewMessage::user_text("a2b")).unwrap();
        assert_eq!(shown(&c, conv), ["q1", "a1", "q2b", "a2b"]);
        let path = list_messages(&c, conv).unwrap();
        let v = path[2].versions.clone().unwrap();
        assert_eq!(
            (v.index, v.count, v.previous, v.next),
            (2, 2, Some(q2.id), None)
        );
        assert_eq!(path[0].versions, None);
        // Switching back shows the old version with its own answer; nothing is lost.
        choose_version(&c, conv, q2.id).unwrap();
        assert_eq!(shown(&c, conv), ["q1", "a1", "q2", "a2"]);
        assert_eq!(list_all_messages(&c, conv).unwrap().len(), 6);
        choose_version(&c, conv, q2b.id).unwrap();
        assert_eq!(shown(&c, conv), ["q1", "a1", "q2b", "a2b"]);
    }

    #[test]
    fn edit_is_refused_while_versions_are_off_streaming_or_past_the_cap() {
        let c = crate::open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap().id;
        let q = add_message(&c, conv, NewMessage::user_text("q")).unwrap();
        assert!(edit_message(&c, conv, q.id, NewMessage::user_text("x")).is_err());
        set_versions_on(&c, true).unwrap();
        add_message(&c, conv, NewMessage::assistant_placeholder(None)).unwrap();
        assert!(edit_message(&c, conv, q.id, NewMessage::user_text("x")).is_err());
        c.execute("UPDATE store_messages SET status = 'complete'", [])
            .unwrap();
        let mut last = q.id;
        for i in 1..MAX_VERSIONS {
            last = edit_message(&c, conv, last, NewMessage::user_text(format!("v{i}")))
                .unwrap()
                .id;
        }
        let err = edit_message(&c, conv, last, NewMessage::user_text("one too many")).unwrap_err();
        assert!(err.to_string().contains("20 versions"), "{err}");
    }

    #[test]
    fn regenerate_deletes_only_its_own_branch() {
        let (c, conv) = versioned();
        add_message(&c, conv, NewMessage::user_text("q1")).unwrap();
        let q2 = add_message(&c, conv, NewMessage::user_text("q2")).unwrap();
        let a2 = add_message(&c, conv, NewMessage::user_text("a2")).unwrap();
        edit_message(&c, conv, q2.id, NewMessage::user_text("q2b")).unwrap();
        let a2b = add_message(&c, conv, NewMessage::user_text("a2b")).unwrap();
        assert_eq!(truncate_from(&c, conv, a2b.id).unwrap(), 1);
        assert!(
            get_message(&c, a2.id).is_ok(),
            "the other version's answer stays"
        );
        add_message(&c, conv, NewMessage::user_text("a2c")).unwrap();
        assert_eq!(shown(&c, conv), ["q1", "q2b", "a2c"]);
    }

    #[test]
    fn deleting_a_shown_version_promotes_no_hidden_one_and_a_new_message_shows() {
        let (c, conv) = versioned();
        add_message(&c, conv, NewMessage::user_text("q1")).unwrap();
        let q2 = add_message(&c, conv, NewMessage::user_text("q2")).unwrap();
        let q2b = edit_message(&c, conv, q2.id, NewMessage::user_text("q2b")).unwrap();
        truncate_from(&c, conv, q2b.id).unwrap();
        assert_eq!(shown(&c, conv), ["q1"], "q2 isn't promoted");
        // The arrows still offer q2.
        choose_version(&c, conv, q2.id).unwrap();
        assert_eq!(shown(&c, conv), ["q1", "q2"]);
        truncate_from(&c, conv, q2.id).unwrap();
        add_message(&c, conv, NewMessage::user_text("q2c")).unwrap();
        assert_eq!(shown(&c, conv), ["q1", "q2c"]);
    }

    /// With versions off, a row that names an early parent (from a hostile device) still
    /// goes when what came before it is regenerated: the chat is one list, as before.
    #[test]
    fn with_versions_off_truncate_deletes_every_later_message() {
        let c = crate::open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap().id;
        let q = add_message(&c, conv, NewMessage::user_text("q")).unwrap();
        let a = add_message(&c, conv, NewMessage::user_text("a")).unwrap();
        raw(
            &c,
            conv,
            "0190a000-0000-7000-8000-0000000000ff",
            a.created_at + 5,
            Some(""),
            "planted",
        );
        truncate_from(&c, conv, a.id).unwrap();
        let left: Vec<Id> = list_all_messages(&c, conv)
            .unwrap()
            .iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(left, [q.id]);
    }

    #[test]
    fn get_message_finds_a_hidden_version() {
        let (c, conv) = versioned();
        let q = add_message(&c, conv, NewMessage::user_text("q")).unwrap();
        edit_message(&c, conv, q.id, NewMessage::user_text("q2")).unwrap();
        assert_eq!(get_message(&c, q.id).unwrap().text(), "q");
    }

    #[test]
    fn a_reply_to_a_parent_dated_ahead_sorts_after_it_within_the_bound() {
        let (c, conv) = versioned();
        let now = now_ms();
        // Five minutes ahead (a peer's clock): the reply still sorts after it.
        raw(
            &c,
            conv,
            "0190a000-0000-7000-8000-000000000001",
            now + 300_000,
            Some(""),
            "p",
        );
        let r = add_message(&c, conv, NewMessage::user_text("r")).unwrap();
        assert_eq!(r.created_at, now + 300_001);
        // A parent far ahead can't push its reply past the bound.
        raw(
            &c,
            conv,
            "0190a000-0000-7000-8000-000000000002",
            now + 86_400_000,
            None,
            "far",
        );
        let r2 = add_message(&c, conv, NewMessage::user_text("r2")).unwrap();
        assert!(r2.created_at <= now_ms() + AHEAD_MS + 1);
        // Its stored parent doesn't sort first, so it is derived instead; no cycle.
        assert_eq!(shown(&c, conv).len(), 4);
    }

    /// Messages written while the clock ran far ahead are re-dated parent first, within the
    /// bound; a put-back keeps its time.
    #[test]
    fn messages_dated_past_the_bound_are_re_dated_parent_first() {
        let (c, conv) = versioned();
        let q = add_message(&c, conv, NewMessage::user_text("q")).unwrap();
        let r = add_message(&c, conv, NewMessage::user_text("r")).unwrap();
        let ahead = now_ms() + 365 * 86_400_000;
        for (id, at) in [(q.id, ahead), (r.id, ahead + 1)] {
            c.execute(
                "UPDATE store_messages SET created_at = ?2 WHERE id = ?1",
                params![id.to_string(), at],
            )
            .unwrap();
        }
        let back = add_message_after(&c, r.id, NewMessage::user_text("back")).unwrap();
        let now = now_ms();
        let ids = dated_past_bound(&c, now).unwrap();
        assert_eq!(
            ids,
            [q.id.to_string(), r.id.to_string()],
            "the put-back is exempt"
        );
        // Without its put-backs, the put-back keeps its time…
        let c2 = {
            let at = |id: Id| get_message(&c, id).unwrap().created_at;
            (at(q.id), at(r.id))
        };
        let put_backs = put_backs_of(&c, &ids).unwrap();
        assert_eq!(put_backs, [(back.id.to_string(), r.id.to_string())]);
        // …with them, it moves with the message it follows.
        assert_eq!(redate(&c, &ids, &put_backs, now).unwrap(), 3);
        let at = |id: Id| get_message(&c, id).unwrap().created_at;
        assert!(at(q.id) <= now + AHEAD_MS + 1 && at(q.id) < c2.0);
        assert!(at(q.id) < at(r.id), "a parent still sorts first");
        assert_eq!(
            at(back.id),
            at(r.id),
            "the put-back is dated as what it follows"
        );
        assert!(dated_past_bound(&c, now).unwrap().is_empty());
    }

    /// The put-back's place holds with rows at `A` and `A + 1` below `after`, and a row at `A`
    /// that isn't below `after` keeps its parent.
    #[test]
    fn a_put_back_sorts_before_everything_that_followed_it() {
        let (c, conv) = versioned();
        let after = "0190a000-0000-7000-8000-000000000010";
        raw(&c, conv, after, 1000, Some(""), "after");
        // A child at A (stored parent), one at A + 1, and a row at A above `after`'s id that
        // follows another message.
        raw(
            &c,
            conv,
            "0190a000-0000-7000-8000-000000000020",
            1000,
            Some(after),
            "child at A",
        );
        raw(
            &c,
            conv,
            "0190a000-0000-7000-8000-000000000030",
            1001,
            Some(after),
            "child at A+1",
        );
        raw(
            &c,
            conv,
            "0190a000-0000-7000-8000-000000000025",
            1000,
            Some("0190a000-0000-7000-8000-000000000020"),
            "other at A",
        );
        let m = add_message_after(
            &c,
            parse_id(after).unwrap(),
            NewMessage::user_text("put back"),
        )
        .unwrap();
        assert_eq!(m.created_at, 1000);
        for child in [
            "0190a000-0000-7000-8000-000000000020",
            "0190a000-0000-7000-8000-000000000030",
        ] {
            assert_eq!(
                stored_parent(&c, parse_id(child).unwrap()),
                Some(m.id.to_string())
            );
        }
        assert_eq!(
            stored_parent(
                &c,
                parse_id("0190a000-0000-7000-8000-000000000025").unwrap()
            )
            .as_deref(),
            Some("0190a000-0000-7000-8000-000000000020")
        );
        let view = View::load(&c, conv).unwrap();
        assert_eq!(
            view.tree.parent_of("0190a000-0000-7000-8000-000000000020"),
            Some(m.id.to_string().as_str())
        );
        assert_eq!(
            view.tree.parent_of("0190a000-0000-7000-8000-000000000030"),
            Some(m.id.to_string().as_str())
        );
        // A second put-back after the same message has no free id: it fails, writing nothing.
        let before = list_all_messages(&c, conv).unwrap().len();
        assert!(
            add_message_after(&c, parse_id(after).unwrap(), NewMessage::user_text("again"))
                .is_err()
        );
        assert_eq!(list_all_messages(&c, conv).unwrap().len(), before);
    }

    /// The put-back's id is `after + 1` only while that keeps the UUID's version and variant;
    /// otherwise it fails, writing nothing.
    #[test]
    fn a_put_back_id_that_would_change_the_variant_fails() {
        // The 62 random bits after the variant are all ones: one more carries into it.
        let edge = Id(uuid::Uuid::from_u128(
            0x0190a000_0000_7000_bfff_ffffffffffff,
        ));
        assert!(next_id(edge).is_err());
        let fine = Id(uuid::Uuid::from_u128(
            0x0190a000_0000_7000_8000_000000000001,
        ));
        assert_eq!(next_id(fine).unwrap().0.as_u128(), fine.0.as_u128() + 1);
        let (c, conv) = versioned();
        raw(&c, conv, &edge.to_string(), 1, Some(""), "after");
        let before = list_all_messages(&c, conv).unwrap().len();
        assert!(add_message_after(&c, edge, NewMessage::user_text("put back")).is_err());
        assert_eq!(list_all_messages(&c, conv).unwrap().len(), before);
    }

    #[test]
    fn leaving_the_shown_path_drops_the_summary() {
        let (c, conv) = versioned();
        let q1 = add_message(&c, conv, NewMessage::user_text("q1")).unwrap();
        let q2 = add_message(&c, conv, NewMessage::user_text("q2")).unwrap();
        c.execute(
            "INSERT INTO store_summaries (conversation_id, first_verbatim, text, origins, model, updated_at)
             VALUES (?1, ?2, 's', NULL, 'm', 0)",
            params![conv.to_string(), q2.id.to_string()],
        )
        .unwrap();
        let _ = q1;
        edit_message(&c, conv, q2.id, NewMessage::user_text("q2b")).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM store_summaries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    /// #484: content put back goes right after the message it replaces, not at the end.
    #[test]
    fn a_message_added_after_another_sits_right_after_it() {
        let c = crate::open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap().id;
        let first = add_message(&c, conv, NewMessage::user_text("one")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        add_message(&c, conv, NewMessage::user_text("three")).unwrap();
        let put = add_message_after(&c, first.id, NewMessage::user_text("two")).unwrap();
        // With versions off, as before: right after `first` in time, with a new id, and no
        // other row is touched.
        assert_eq!(put.created_at, first.created_at + 1);
        let texts: Vec<String> = list_messages(&c, conv)
            .unwrap()
            .iter()
            .map(|m| m.text())
            .collect();
        assert_eq!(texts, ["one", "two", "three"]);
        assert!(matches!(
            add_message_after(&c, dn_core::Id::new(), NewMessage::user_text("x")),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn conversation_round_trip() {
        let c = open_in_memory(&[]).unwrap();
        let a = create_conversation(&c, "First").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = create_conversation(&c, "Second").unwrap();
        assert_eq!(a.id.0.get_version_num(), 7);
        let list = list_conversations(&c).unwrap();
        assert_eq!(list.iter().map(|c| c.id).collect::<Vec<_>>(), [b.id, a.id]);

        std::thread::sleep(std::time::Duration::from_millis(2));
        rename_conversation(&c, a.id, "Renamed").unwrap();
        set_conversation_model(&c, a.id, "local:fake").unwrap();
        let got = get_conversation(&c, a.id).unwrap();
        assert_eq!(got.title, "Renamed");
        assert_eq!(got.model.as_deref(), Some("local:fake"));
        assert!(got.updated_at > a.updated_at);
        assert_eq!(list_conversations(&c).unwrap()[0].id, a.id);

        delete_conversation(&c, a.id).unwrap();
        assert!(matches!(
            get_conversation(&c, a.id),
            Err(StoreError::NotFound(_))
        ));
        assert_eq!(list_conversations(&c).unwrap().len(), 1);
    }

    #[test]
    fn a_models_chats_follow_it_to_its_new_id_without_changing_their_times() {
        let c = open_in_memory(&[]).unwrap();
        let a = create_conversation(&c, "A").unwrap();
        let b = create_conversation(&c, "B").unwrap();
        let other = create_conversation(&c, "Other").unwrap();
        set_conversation_model(&c, a.id, "local:old").unwrap();
        set_conversation_model(&c, b.id, "local:old").unwrap();
        set_conversation_model(&c, other.id, "local:keep").unwrap();
        let before = get_conversation(&c, a.id).unwrap().updated_at;
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_eq!(
            rename_conversation_model(&c, "local:old", "local:new").unwrap(),
            2
        );
        let a2 = get_conversation(&c, a.id).unwrap();
        assert_eq!(a2.model.as_deref(), Some("local:new"));
        assert_eq!(a2.updated_at, before);
        assert_eq!(
            get_conversation(&c, b.id).unwrap().model.as_deref(),
            Some("local:new")
        );
        assert_eq!(
            get_conversation(&c, other.id).unwrap().model.as_deref(),
            Some("local:keep")
        );
        assert_eq!(
            rename_conversation_model(&c, "local:old", "local:new").unwrap(),
            0
        );
    }

    /// #707: Google's Search Suggestions are kept with the answer, given to the UI only as a
    /// flag, never sent to a model, refused over 64 KiB, and gone when the message is
    /// redacted.
    #[test]
    fn search_suggestions_are_kept_capped_and_redacted() {
        let c = open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap();
        let a = add_message(
            &c,
            conv.id,
            NewMessage::assistant_placeholder(Some("byok:gemini:g".into())),
        )
        .unwrap();
        let outcome = |html: String| MessageOutcome {
            content: text("Rust 1.99 is out."),
            tool_calls: vec![],
            status: MessageStatus::Complete,
            finish_reason: Some(FinishReason::Stop),
            error: None,
            web_citations: vec![],
            search_suggestions: Some(html),
        };
        assert!(matches!(
            finish_message(
                &c,
                a.id,
                outcome("x".repeat(dn_core::chat::MAX_SEARCH_SUGGESTIONS + 1))
            ),
            Err(StoreError::Invalid(_))
        ));
        finish_message(&c, a.id, outcome("<div>chips</div>".into())).unwrap();
        assert_eq!(
            search_suggestions(&c, a.id).unwrap().as_deref(),
            Some("<div>chips</div>")
        );
        let m = list_messages(&c, conv.id).unwrap().pop().unwrap();
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["has_search_suggestions"], true);
        assert!(!v.to_string().contains("chips"));
        assert!(m.to_chat_message().search_suggestions.is_none());

        c.execute(
            "UPDATE store_messages SET redacted_at = 1 WHERE id = ?1",
            [a.id.to_string()],
        )
        .unwrap();
        assert_eq!(search_suggestions(&c, a.id).unwrap(), None);
    }

    #[test]
    fn streamed_message_lifecycle() {
        let c = open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap();
        let u = add_message(&c, conv.id, NewMessage::user_text("hi")).unwrap();
        let a = add_message(
            &c,
            conv.id,
            NewMessage::assistant_placeholder(Some("local:fake".into())),
        )
        .unwrap();
        assert_eq!(a.status, MessageStatus::Streaming);
        finish_message(
            &c,
            a.id,
            MessageOutcome {
                content: text("hello **there**"),
                tool_calls: vec![],
                status: MessageStatus::Complete,
                finish_reason: Some(FinishReason::Stop),
                error: None,
                web_citations: vec![],
                search_suggestions: None,
            },
        )
        .unwrap();
        let msgs = list_messages(&c, conv.id).unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].id, u.id);
        assert_eq!(msgs[0].text(), "hi");
        assert_eq!(msgs[1].text(), "hello **there**");
        assert_eq!(msgs[1].finish_reason, Some(FinishReason::Stop));
        assert_eq!(msgs[1].to_chat_message().role, Role::Assistant);

        // #369: the pages its search cited are kept with it, and never sent back to a model.
        let cited = dn_core::chat::WebCitation {
            url: "https://example.org/".into(),
            title: Some("Example".into()),
            cited_text: None,
        };
        let b = add_message(&c, conv.id, NewMessage::assistant_placeholder(None)).unwrap();
        finish_message(
            &c,
            b.id,
            MessageOutcome {
                content: text("cited"),
                tool_calls: vec![],
                status: MessageStatus::Complete,
                finish_reason: Some(FinishReason::Stop),
                error: None,
                web_citations: vec![cited.clone()],
                search_suggestions: None,
            },
        )
        .unwrap();
        let got = list_messages(&c, conv.id).unwrap();
        assert_eq!(got[2].web_citations, vec![cited]);
        assert!(got[2].to_chat_message().web_citations.is_empty());
        assert!(got[1].web_citations.is_empty());

        assert_eq!(truncate_from(&c, conv.id, a.id).unwrap(), 2);
        assert_eq!(list_messages(&c, conv.id).unwrap().len(), 1);
    }

    #[test]
    fn recovers_interrupted_streams() {
        let c = open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap();
        add_message(&c, conv.id, NewMessage::assistant_placeholder(None)).unwrap();
        assert_eq!(recover_interrupted(&c).unwrap(), 1);
        let m = &list_messages(&c, conv.id).unwrap()[0];
        assert_eq!(m.status, MessageStatus::Cancelled);
        assert_eq!(m.finish_reason, Some(FinishReason::Cancelled));
    }

    #[test]
    fn add_message_to_missing_conversation_is_not_found() {
        let c = open_in_memory(&[]).unwrap();
        let err = add_message(&c, Id::new(), NewMessage::user_text("x")).unwrap_err();
        assert!(matches!(err, StoreError::NotFound(_)));
    }

    #[test]
    fn delete_restore_and_purge() {
        let c = open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap();
        add_message(&c, conv.id, NewMessage::user_text("keep")).unwrap();
        delete_conversation(&c, conv.id).unwrap();
        assert!(list_conversations(&c).unwrap().is_empty());
        assert!(matches!(
            delete_conversation(&c, conv.id),
            Err(StoreError::NotFound(_))
        ));
        restore_conversation(&c, conv.id).unwrap();
        assert_eq!(list_messages(&c, conv.id).unwrap()[0].text(), "keep");

        delete_conversation(&c, conv.id).unwrap();
        assert_eq!(purge_deleted(&c, now_ms()).unwrap(), vec![conv.id]);
        assert!(list_messages(&c, conv.id).unwrap().is_empty());
        assert!(restore_conversation(&c, conv.id).is_err());
        assert!(purge_deleted(&c, now_ms()).unwrap().is_empty());
    }

    #[test]
    fn purge_keeps_only_a_tombstone() {
        let c = open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "secret title").unwrap();
        add_message(&c, conv.id, NewMessage::user_text("secret")).unwrap();
        let other = create_conversation(&c, "kept").unwrap();
        delete_conversation(&c, conv.id).unwrap();
        purge_deleted(&c, now_ms()).unwrap();

        let rows: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM store_conversations WHERE id = ?1",
                [conv.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0, "the conversation row is gone");
        let msgs: i64 = c
            .query_row("SELECT COUNT(*) FROM store_messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(msgs, 0);
        let t = list_tombstones(&c).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].0, conv.id);
        assert!(is_purged(&c, &conv.id.to_string()).unwrap());
        assert!(!is_purged(&c, &other.id.to_string()).unwrap());
        assert!(get_conversation(&c, other.id).is_ok());
    }

    /// Raw bytes of the database file and its WAL/SHM, for "is the text really gone".
    fn file_bytes(path: &std::path::Path) -> Vec<u8> {
        let mut out = Vec::new();
        for suffix in ["", "-wal", "-shm"] {
            let mut p = path.as_os_str().to_owned();
            p.push(suffix);
            if let Ok(b) = std::fs::read(std::path::PathBuf::from(p)) {
                out.extend(b);
            }
        }
        out
    }

    fn contains(hay: &[u8], needle: &str) -> bool {
        hay.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    #[test]
    fn purged_and_wiped_text_is_not_left_in_the_file() {
        let dir = std::env::temp_dir().join(format!("dn-store-scrub-{}", Id::new()));
        let path = dir.join("db.sqlite3");
        let c = crate::open(&path, &[]).unwrap();
        let gone = create_conversation(&c, "TITLE-gone-7f3a").unwrap();
        add_message(&c, gone.id, NewMessage::user_text("BODY-gone-9c1e")).unwrap();
        let kept = create_conversation(&c, "TITLE-kept-41bd").unwrap();
        add_message(&c, kept.id, NewMessage::user_text("BODY-kept-c0de")).unwrap();
        // As in real use: some content has already been checkpointed into the main file.
        crate::checkpoint(&c);
        assert!(contains(&file_bytes(&path), "BODY-gone-9c1e"));

        delete_conversation(&c, gone.id).unwrap();
        purge_deleted(&c, now_ms()).unwrap();
        let bytes = file_bytes(&path);
        assert!(
            !contains(&bytes, "TITLE-gone-7f3a"),
            "title left in the file"
        );
        assert!(
            !contains(&bytes, "BODY-gone-9c1e"),
            "message left in the file"
        );
        assert!(contains(&bytes, "BODY-kept-c0de"));

        delete_all(&c).unwrap();
        let bytes = file_bytes(&path);
        assert!(!contains(&bytes, "TITLE-kept-41bd"));
        assert!(!contains(&bytes, "BODY-kept-c0de"));
        drop(c);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn purge_ignores_recent_deletions() {
        let c = open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap();
        delete_conversation(&c, conv.id).unwrap();
        assert!(purge_deleted(&c, 0).unwrap().is_empty());
        restore_conversation(&c, conv.id).unwrap();
    }

    #[test]
    fn delete_all_clears_conversations_messages_and_tombstones() {
        let c = open_in_memory(&[]).unwrap();
        let a = create_conversation(&c, "a").unwrap();
        add_message(&c, a.id, NewMessage::user_text("x")).unwrap();
        let b = create_conversation(&c, "b").unwrap();
        delete_conversation(&c, b.id).unwrap();
        purge_deleted(&c, now_ms()).unwrap();
        delete_all(&c).unwrap();
        assert!(list_conversations(&c).unwrap().is_empty());
        assert!(list_tombstones(&c).unwrap().is_empty());
        let msgs: i64 = c
            .query_row("SELECT COUNT(*) FROM store_messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(msgs, 0);
    }

    #[test]
    fn migration_moves_old_purged_rows_to_tombstones() {
        // A database purged by the old code still has the row with its title.
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(MIGRATIONS[0]).unwrap();
        c.execute_batch(MIGRATIONS[1]).unwrap();
        c.execute(
            "INSERT INTO store_conversations (id, title, model, created_at, updated_at, deleted_at, purged_at)
             VALUES ('0190a000-0000-7000-8000-000000000001', 'old', 'm', 1, 2, 3, 4)",
            [],
        )
        .unwrap();
        c.execute_batch(MIGRATIONS[2]).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM store_conversations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        let (id, at): (String, i64) = c
            .query_row("SELECT id, deleted_at FROM store_tombstones", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(id, "0190a000-0000-7000-8000-000000000001");
        assert_eq!(at, 3);
    }

    #[test]
    fn get_message_by_id() {
        let c = open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap();
        let m = add_message(&c, conv.id, NewMessage::user_text("hi")).unwrap();
        assert_eq!(get_message(&c, m.id).unwrap().text(), "hi");
        assert!(matches!(
            get_message(&c, Id::new()),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn tool_call_id_round_trips() {
        let c = open_in_memory(&[]).unwrap();
        let conv = create_conversation(&c, "t").unwrap();
        add_message(&c, conv.id, NewMessage::tool_result("call_1", "42")).unwrap();
        let m = &list_messages(&c, conv.id).unwrap()[0];
        assert_eq!(m.tool_call_id.as_deref(), Some("call_1"));
        let cm = m.to_chat_message();
        assert_eq!(cm.role, Role::Tool);
        assert_eq!(cm.tool_call_id.as_deref(), Some("call_1"));
    }

    #[test]
    fn truncate_rejects_message_from_another_conversation() {
        let c = open_in_memory(&[]).unwrap();
        let a = create_conversation(&c, "a").unwrap();
        let b = create_conversation(&c, "b").unwrap();
        add_message(&c, a.id, NewMessage::user_text("a1")).unwrap();
        let b1 = add_message(&c, b.id, NewMessage::user_text("b1")).unwrap();
        add_message(&c, a.id, NewMessage::user_text("a2")).unwrap();
        assert!(matches!(
            truncate_from(&c, a.id, b1.id),
            Err(StoreError::NotFound(_))
        ));
        assert_eq!(list_messages(&c, a.id).unwrap().len(), 2);
        assert_eq!(list_messages(&c, b.id).unwrap().len(), 1);
    }

    #[test]
    fn foreign_keys_are_enforced() {
        let c = open_in_memory(&[]).unwrap();
        let err = c.execute(
            "INSERT INTO store_messages (id, conversation_id, role, content, status, created_at, updated_at)
             VALUES ('x', 'missing', 'user', '[]', 'complete', 0, 0)",
            [],
        );
        assert!(err.is_err());
    }

    /// Removes the directory even when the test fails.
    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn history_persists_across_reopen() {
        let dir = TempDir(std::env::temp_dir().join(format!("dn-store-test-{}", Id::new())));
        let path = dir.0.join("db.sqlite3");
        let id = {
            let c = crate::open(&path, &[]).unwrap();
            let conv = create_conversation(&c, "kept").unwrap();
            add_message(&c, conv.id, NewMessage::user_text("remember me")).unwrap();
            conv.id
        };
        let c = crate::open(&path, &[]).unwrap();
        assert_eq!(get_conversation(&c, id).unwrap().title, "kept");
        assert_eq!(list_messages(&c, id).unwrap()[0].text(), "remember me");
    }

    #[test]
    fn composes_other_crates_migrations() {
        const OTHER: &[&str] = &["CREATE TABLE artifact_things (id TEXT PRIMARY KEY)"];
        let c = open_in_memory(&[crate::MigrationSet::new("artifact", OTHER)]).unwrap();
        assert_eq!(crate::migrate::applied_version(&c, "artifact").unwrap(), 1);
        assert_eq!(
            crate::migrate::applied_version(&c, "store").unwrap(),
            MIGRATIONS.len() as i64
        );
    }

    #[test]
    fn one_incognito_chat_is_deleted_for_good_and_no_other_chat_is() {
        let c = open_in_memory(&[]).unwrap();
        let incognito = create_conversation_with(&c, "i", None, true).unwrap();
        let other_incognito = create_conversation_with(&c, "j", None, true).unwrap();
        let normal = create_conversation(&c, "n").unwrap();
        for id in [incognito.id, other_incognito.id, normal.id] {
            add_message(&c, id, NewMessage::user_text("hello")).unwrap();
        }
        // A chat that is not incognito is refused and left whole.
        assert!(!purge_incognito_chat(&c, normal.id).unwrap());
        assert_eq!(list_messages(&c, normal.id).unwrap().len(), 1);
        // The incognito one goes with its messages, even after a soft delete; the rest stay.
        delete_conversation(&c, incognito.id).unwrap();
        // The quit sweep lists it still, and never the normal chat.
        let mut ids = incognito_chat_ids(&c).unwrap();
        ids.sort();
        let mut want = vec![incognito.id, other_incognito.id];
        want.sort();
        assert_eq!(ids, want);
        assert!(purge_incognito_chat(&c, incognito.id).unwrap());
        let left: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM store_messages WHERE conversation_id = ?1",
                [incognito.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
        assert!(get_conversation(&c, incognito.id).is_err());
        assert!(
            c.query_row(
                "SELECT 1 FROM store_conversations WHERE id = ?1",
                [incognito.id.to_string()],
                |r| r.get::<_, i64>(0)
            )
            .optional()
            .unwrap()
            .is_none()
        );
        assert_eq!(list_messages(&c, other_incognito.id).unwrap().len(), 1);
        // Nothing is left to tell another device.
        assert!(list_tombstones(&c).unwrap().is_empty());
        // A chat that isn't there is no incognito chat either.
        assert!(!purge_incognito_chat(&c, Id::new()).unwrap());
    }
}
