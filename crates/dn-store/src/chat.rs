//! Conversations and messages. Ids are UUIDv7 ([`dn_core::Id`]); every row carries
//! `created_at` / `updated_at` in Unix milliseconds so selected tables can sync later
//! (ADR-0008). Message content is stored as `dn_core::chat::ContentPart` JSON so the
//! store never lags behind the contract.

use crate::{Result, StoreError, now_ms};
use dn_core::Id;
use dn_core::chat::{ChatMessage, ContentPart, FinishReason, Role, ToolCall, WebCitation};
use dn_core::origin::Origins;
use rusqlite::{Connection, OptionalExtension, Row, params};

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
];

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

/// The person's own title: it is theirs, so removal never resets it (ADR-0022).
pub fn rename_conversation(conn: &Connection, id: Id, title: &str) -> Result<()> {
    touch(conn, id, "title = ?2, title_origins = NULL", title)
}

pub fn set_conversation_model(conn: &Connection, id: Id, model: &str) -> Result<()> {
    touch(conn, id, "model = ?2", model)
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
    insert_message(conn, conversation_id, m, None)
}

/// Adds `m` right after the message `after` in its chat (#484: content put back after
/// the marker it replaces), rather than at the end.
pub fn add_message_after(conn: &Connection, after: Id, m: NewMessage) -> Result<StoredMessage> {
    let (conversation_id, at): (String, i64) = conn
        .query_row(
            "SELECT conversation_id, created_at FROM store_messages WHERE id = ?1",
            [after.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| StoreError::NotFound(format!("message {after}")))?;
    insert_message(conn, parse_id(&conversation_id)?, m, Some(at + 1))
}

fn insert_message(
    conn: &Connection,
    conversation_id: Id,
    m: NewMessage,
    created_at: Option<i64>,
) -> Result<StoredMessage> {
    let tx = conn.unchecked_transaction()?;
    let msg = insert_message_in(&tx, conversation_id, m, created_at)?;
    tx.commit()?;
    Ok(msg)
}

/// [`insert_message`] inside a transaction the caller owns and commits.
pub(crate) fn insert_message_in(
    tx: &Connection,
    conversation_id: Id,
    m: NewMessage,
    created_at: Option<i64>,
) -> Result<StoredMessage> {
    // Fail with NotFound rather than a foreign-key error.
    get_conversation(tx, conversation_id)?;
    crate::retention::check_writable(tx, &m.origins)?;
    let now = now_ms();
    let created = created_at.unwrap_or(now);
    let msg = StoredMessage {
        id: Id::new(),
        conversation_id,
        role: m.role,
        content: m.content,
        tool_calls: vec![],
        tool_call_id: m.tool_call_id,
        model: m.model,
        status: m.status,
        finish_reason: None,
        error: None,
        created_at: created,
        updated_at: now,
        origins: m.origins,
        redacted: false,
        web_citations: vec![],
        search_suggestions: None,
    };
    let inserted = tx.execute(
        // `incognito` is copied from the chat (a trigger checks it matches).
        "INSERT INTO store_messages
           (id, conversation_id, role, content, tool_calls, tool_call_id, model, status,
            finish_reason, error, created_at, updated_at, incognito, origins)
         SELECT ?1, ?2, ?3, ?4, '[]', ?5, ?6, ?7, NULL, NULL, ?10, ?8, incognito, ?9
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
        ],
    )?;
    // The INSERT … SELECT writes nothing for a missing chat: never report that as done.
    if inserted != 1 {
        return Err(StoreError::NotFound(format!(
            "conversation {conversation_id}"
        )));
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

/// Messages of a conversation in order (UUIDv7 ids sort by creation time).
/// One stored message by id (any conversation that is not purged).
pub fn get_message(conn: &Connection, message_id: Id) -> Result<StoredMessage> {
    let conversation: Option<String> = conn
        .query_row(
            "SELECT conversation_id FROM store_messages WHERE id = ?1",
            [message_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    let conversation =
        conversation.ok_or_else(|| StoreError::NotFound(format!("message {message_id}")))?;
    list_messages(conn, parse_id(&conversation)?)?
        .into_iter()
        .find(|m| m.id == message_id)
        .ok_or_else(|| StoreError::NotFound(format!("message {message_id}")))
}

pub fn list_messages(conn: &Connection, conversation_id: Id) -> Result<Vec<StoredMessage>> {
    let mut stmt = conn.prepare(
        "SELECT id, conversation_id, role, content, tool_calls, tool_call_id, model, status,
                finish_reason, error, created_at, updated_at, origins, redacted_at, web_citations,
                search_suggestions
         FROM store_messages WHERE conversation_id = ?1 ORDER BY created_at, id",
    )?;
    let mut rows = stmt.query([conversation_id.to_string()])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let role: String = r.get(2)?;
        let content: String = r.get(3)?;
        let tool_calls: String = r.get(4)?;
        let status: String = r.get(7)?;
        let finish: Option<String> = r.get(8)?;
        out.push(StoredMessage {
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
        });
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

/// Deletes `from` and every later message in its conversation (used by regenerate and
/// edit-and-resend). Returns how many rows were removed.
pub fn truncate_from(conn: &Connection, conversation_id: Id, from: Id) -> Result<usize> {
    let tx = conn.unchecked_transaction()?;
    let pos: Option<(i64, String)> = tx
        .query_row(
            "SELECT created_at, id FROM store_messages WHERE id = ?1 AND conversation_id = ?2",
            params![from.to_string(), conversation_id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (created_at, id) = pos.ok_or_else(|| {
        StoreError::NotFound(format!("message {from} in conversation {conversation_id}"))
    })?;
    let n = tx.execute(
        "DELETE FROM store_messages
         WHERE conversation_id = ?1 AND (created_at, id) >= (?2, ?3)",
        params![conversation_id.to_string(), created_at, id],
    )?;
    // A running summary whose first verbatim message went with them no longer matches
    // the chat (#510): it goes now, not at the next turn.
    tx.execute(
        "DELETE FROM store_summaries WHERE conversation_id = ?1 AND first_verbatim NOT IN
             (SELECT id FROM store_messages WHERE conversation_id = ?1)",
        [conversation_id.to_string()],
    )?;
    bump_conversation(&tx, conversation_id, now_ms())?;
    tx.commit()?;
    Ok(n)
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
    use super::*;
    use crate::open_in_memory;

    fn text(t: &str) -> Vec<ContentPart> {
        vec![ContentPart::Text { text: t.into() }]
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
}
