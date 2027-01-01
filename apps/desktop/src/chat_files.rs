//! Files attached to a chat (#370): data files (CSV and spreadsheets) the data tools can
//! read in any chat, not only in a project, and documents (PDF and Word) whose text the
//! chat searches for each question ([`document_texts`], [`crate::knowledge::context_for`]). Picked in a native dialog from Rust (the webview
//! never chooses a path), copied in with the project files' size cap and a SHA-256, kept
//! under `<data dir>/chat-files/<conversation id>/<file id>`, and deleted with the chat and
//! by "Delete all local data". App-owned table `app_chat_files`.
//!
//! A file is checked at attach time to read as a table, or to give text (`dn-docs`, which
//! keeps its extracted text next to the copy as `<file id>.txt`), so a chip is never a broken
//! file. Removing is deferred: the row
//! is hidden at once and the copy kept for [`UNDO_MS`], so Undo can bring it back and an
//! answer already running can still read it; after that the copy is deleted and a tool call
//! for it says it was removed.

use crate::error::{IpcError, IpcResult};
use crate::projects::{ImportError, copy_in, display_name, media_type};
use crate::state::AppState;
use dn_core::Id;
use dn_store::Connection;
use rusqlite::params;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Folder of the local copies, inside the data folder.
pub const FILES_DIR: &str = "chat-files";
/// Most files one chat holds.
pub const MAX_FILES: u64 = 20;
/// How long a removed file can be brought back (the Undo toast's 10 seconds).
pub const UNDO_MS: i64 = 10_000;
/// Largest picture (#2053): the image pipeline's own cap, checked before it is read.
pub const MAX_PICTURE_BYTES: u64 = dn_artifacts::assets::MAX_INPUT_BYTES as u64;
/// Largest document, PDF or Word (#2053). Data files keep the copy's 50 MB.
pub const MAX_DOCUMENT_BYTES: u64 = 25 * 1024 * 1024;
/// A picture chip's thumbnail, in pixels on its longer side: the 32 px square at twice the size.
const THUMB_SIDE: u32 = 64;

/// Whether a file is a picture by its name: PNG, JPEG, WebP or GIF (#2053). Its bytes are
/// checked when it is read, whatever the name says.
pub fn is_picture(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    )
}

pub fn migrations() -> &'static [&'static str] {
    &[
        "CREATE TABLE app_chat_files (
        id              TEXT    PRIMARY KEY NOT NULL,
        conversation_id TEXT    NOT NULL,
        name            TEXT    NOT NULL,
        media_type      TEXT    NOT NULL,
        size            INTEGER NOT NULL,
        sha256          TEXT    NOT NULL,
        created_at      INTEGER NOT NULL
    );
    CREATE INDEX app_chat_files_conversation ON app_chat_files (conversation_id);",
        // Deferred removal (Undo): set when removed; the copy is deleted after UNDO_MS.
        "ALTER TABLE app_chat_files ADD COLUMN removed_at INTEGER;",
        // A picture goes with the next message (#2053): NULL while it waits in the composer,
        // then the user message it went with. Only waiting files are listed as the chat's.
        "ALTER TABLE app_chat_files ADD COLUMN message_id TEXT;",
        // The composer's row is the chat's files with no message: looked up by both.
        "CREATE INDEX app_chat_files_message ON app_chat_files (conversation_id, message_id);",
    ]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatFile {
    pub id: Id,
    pub conversation_id: Id,
    /// Display name (the picked file's name). Plain text; never a path.
    pub name: String,
    pub media_type: String,
    pub size: u64,
    pub sha256: String,
    pub created_at: i64,
    /// Its stored copy is gone, so it can't be read any more (rare). Set by
    /// `list_chat_files`; the chip shows a warning.
    pub missing: bool,
    /// A picture's small PNG as a `data:` URL, for its chip; `None` for other files, or when
    /// it can't be read (the chip then shows the picture icon).
    pub thumbnail: Option<String>,
}

/// The chat's folder of copies.
pub fn chat_dir(root: &Path, conversation_id: Id) -> PathBuf {
    root.join(conversation_id.to_string())
}

/// A file's local copy.
pub fn file_path(root: &Path, f: &ChatFile) -> PathBuf {
    chat_dir(root, f.conversation_id).join(f.id.to_string())
}

fn parse_id(s: String) -> rusqlite::Result<Id> {
    serde_json::from_value(serde_json::Value::String(s)).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

/// The chat's files, oldest first (not removed ones). A picture that went with a message is
/// that message's, no longer the chat's.
pub fn list(conn: &Connection, conversation_id: Id) -> dn_store::Result<Vec<ChatFile>> {
    select(
        conn,
        conversation_id,
        "removed_at IS NULL AND message_id IS NULL",
        None,
    )
}

/// The pictures waiting to go with the next message, oldest first.
pub fn waiting_pictures(conn: &Connection, conversation_id: Id) -> dn_store::Result<Vec<ChatFile>> {
    Ok(list(conn, conversation_id)?
        .into_iter()
        .filter(|f| is_picture(&f.name))
        .collect())
}

/// Marks `pictures` as sent with `message_id`, all or none: they leave the composer's row.
pub fn picture_sent(
    conn: &Connection,
    pictures: &[ChatFile],
    message_id: Id,
) -> dn_store::Result<()> {
    if pictures.is_empty() {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    for f in pictures {
        tx.execute(
            "UPDATE app_chat_files SET message_id = ?1 WHERE id = ?2",
            params![message_id.to_string(), f.id.to_string()],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// The pictures sent with message `from` now belong to message `to` (an edit's new text).
pub fn move_pictures(conn: &Connection, from: Id, to: Id) -> dn_store::Result<()> {
    conn.execute(
        "UPDATE app_chat_files SET message_id = ?1 WHERE message_id = ?2",
        params![to.to_string(), from.to_string()],
    )?;
    Ok(())
}

/// The files the data tools may read: the chat's files, and ones removed less than
/// [`UNDO_MS`] ago (an answer already running keeps reading them during Undo).
pub fn readable(
    conn: &Connection,
    conversation_id: Id,
    now: i64,
) -> dn_store::Result<Vec<ChatFile>> {
    select(
        conn,
        conversation_id,
        "(removed_at IS NULL OR removed_at > ?2)",
        Some(now - UNDO_MS),
    )
}

/// Names of files removed from the chat, for a clear error when one is asked for.
pub fn removed_names(conn: &Connection, conversation_id: Id) -> dn_store::Result<Vec<String>> {
    Ok(
        select(conn, conversation_id, "removed_at IS NOT NULL", None)?
            .into_iter()
            .map(|f| f.name)
            .collect(),
    )
}

fn select(
    conn: &Connection,
    conversation_id: Id,
    filter: &str,
    since: Option<i64>,
) -> dn_store::Result<Vec<ChatFile>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id, conversation_id, name, media_type, size, sha256, created_at
         FROM app_chat_files WHERE conversation_id = ?1 AND {filter}
         ORDER BY removed_at IS NOT NULL, created_at, id"
    ))?;
    let row = |r: &rusqlite::Row<'_>| {
        Ok(ChatFile {
            id: parse_id(r.get(0)?)?,
            conversation_id: parse_id(r.get(1)?)?,
            name: r.get(2)?,
            media_type: r.get(3)?,
            size: r.get::<_, i64>(4)?.max(0) as u64,
            sha256: r.get(5)?,
            created_at: r.get(6)?,
            missing: false,
            thumbnail: None,
        })
    };
    let rows = match since {
        Some(t) => stmt
            .query_map(params![conversation_id.to_string(), t], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
        None => stmt
            .query_map([conversation_id.to_string()], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?,
    };
    Ok(rows)
}

/// Deletes the copies of files removed more than [`UNDO_MS`] ago (the rows stay, so a tool
/// call for one says it was removed). Run by every chat-files command and at start.
pub fn expire_removed(conn: &Connection, root: &Path, now: i64) -> dn_store::Result<()> {
    // First, so a database error below never leaves pasted bytes behind.
    forget_stale_pastes(root, std::time::Duration::from_secs(STALE_PASTE_SECS));
    let mut stmt = conn.prepare(
        "SELECT id, conversation_id FROM app_chat_files WHERE removed_at IS NOT NULL AND removed_at <= ?1",
    )?;
    let old: Vec<(String, String)> = stmt
        .query_map([now - UNDO_MS], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, conv) in old {
        let p = root.join(&conv).join(&id);
        for path in [
            p.with_file_name(format!("{id}.txt")),
            p.with_file_name(format!("{id}.thumb.png")),
            p,
        ] {
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!("could not delete a removed chat file's copy: {e}");
            }
        }
    }
    forget_orphan_pictures(conn, Some(root))
}

/// A pasted file's bytes left this long (a paste cut short by a crash) are deleted.
const STALE_PASTE_SECS: u64 = 600;

/// Deletes pasted bytes (`*.paste`) older than `age` in every chat's folder: a paste that was
/// cut short can hold a picture's camera data and place, and nothing else reads them.
fn forget_stale_pastes(root: &Path, age: std::time::Duration) {
    let Ok(chats) = std::fs::read_dir(root) else {
        return;
    };
    // Real folders and files only: a link is never followed.
    for chat in chats.flatten() {
        if !chat.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(chat.path()) else {
            continue;
        };
        for f in files.flatten() {
            if !f.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let path = f.path();
            let old = f
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|e| e >= age);
            if path.extension().is_some_and(|e| e == "paste")
                && old
                && let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!("could not delete pasted bytes left behind: {e}");
            }
        }
    }
}

/// Forgets the pictures sent with a message that is gone (an edit that replaced it, a deleted
/// answer, a synced removal): the row and the kept copy and thumbnail. Run with
/// [`expire_removed`] and after the app drops messages; a chat's deletion takes its pictures
/// with it ([`forget_chat`]).
pub fn forget_orphan_pictures(conn: &Connection, root: Option<&Path>) -> dn_store::Result<()> {
    let mut stmt = conn.prepare(
        "SELECT id, conversation_id, message_id FROM app_chat_files WHERE message_id IS NOT NULL",
    )?;
    let sent: Vec<(String, String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, conv, message) in sent {
        let gone = match parse_id(message) {
            Ok(m) => match dn_store::chat::get_message(conn, m) {
                Ok(_) => false,
                Err(dn_store::StoreError::NotFound(_)) => true,
                Err(e) => return Err(e),
            },
            Err(_) => true,
        };
        if !gone {
            continue;
        }
        if let Some(root) = root {
            let p = root.join(&conv).join(&id);
            for path in [p.with_file_name(format!("{id}.thumb.png")), p] {
                if let Err(e) = std::fs::remove_file(&path)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!("could not delete a sent picture's copy: {e}");
                }
            }
        }
        conn.execute("DELETE FROM app_chat_files WHERE id = ?1", [id])?;
    }
    Ok(())
}

/// Whether the chat has a file the data tools read (decides whether they're offered).
pub fn has_data_files(conn: &Connection, conversation_id: Id) -> bool {
    list(conn, conversation_id)
        .map(|fs| fs.iter().any(|f| dn_data::tool::reads(&f.name)))
        .unwrap_or(false)
}

/// The names of the chat's documents still on record (removed ones too, until they expire).
/// Each is a read the chat made; the ledger keeps it after that (ADR-0033 §3.5).
pub fn document_names(conn: &Connection, conversation_id: Id) -> dn_store::Result<Vec<String>> {
    Ok(select(conn, conversation_id, "1 = 1", None)?
        .into_iter()
        .filter(|f| dn_docs::kind_of(&f.name).is_some())
        .map(|f| f.name)
        .collect())
}

/// The extracted text of a document's copy.
fn text_path(root: &Path, f: &ChatFile) -> PathBuf {
    file_path(root, f).with_file_name(format!("{}.txt", f.id))
}

/// A picture's thumbnail, next to its copy.
fn thumb_path(root: &Path, f: &ChatFile) -> PathBuf {
    file_path(root, f).with_file_name(format!("{}.thumb.png", f.id))
}

/// A picture's thumbnail as a `data:` URL, or `None` when it can't be read.
fn thumbnail_of(root: &Path, f: &ChatFile) -> Option<String> {
    use base64::Engine as _;
    let bytes = std::fs::read(thumb_path(root, f)).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

/// A document attached to a chat, with the text taken from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentText {
    pub file_id: Id,
    pub name: String,
    pub text: String,
}

/// The chat's documents (PDF and Word files, not removed) with their text, oldest first.
/// A document whose text can't be read is an error, not a document left out: the answer
/// would otherwise go on as if it weren't attached.
pub fn document_texts(
    state: &AppState,
    db: &Connection,
    conversation_id: Id,
) -> IpcResult<Vec<DocumentText>> {
    let files: Vec<ChatFile> = list(db, conversation_id)?
        .into_iter()
        .filter(|f| dn_docs::kind_of(&f.name).is_some())
        .collect();
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let root = root(state)?;
    files
        .into_iter()
        .map(|f| {
            let text = std::fs::read_to_string(text_path(&root, &f)).map_err(|e| {
                tracing::warn!("could not read a chat document's text: {e}");
                IpcError::new(
                    "chat_files",
                    format!(
                        "\"{}\" can't be read any more. Remove it and attach it again.",
                        f.name
                    ),
                )
            })?;
            Ok(DocumentText {
                file_id: f.id,
                name: f.name,
                text,
            })
        })
        .collect()
}

#[derive(Debug, Serialize)]
pub struct SkippedFile {
    pub name: String,
    pub reason: String,
    /// Set for a refusal the window words itself (#2079); the others show `reason` until the
    /// app's messages are localised (#2075).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
}

/// Why a file wasn't kept: plain words, and the code of a refusal the window words itself.
#[derive(Debug, PartialEq)]
struct Refused {
    reason: String,
    code: Option<&'static str>,
}

impl From<String> for Refused {
    fn from(reason: String) -> Self {
        Self { reason, code: None }
    }
}

impl From<&str> for Refused {
    fn from(reason: &str) -> Self {
        reason.to_string().into()
    }
}

/// Something to know about an attached document: what was left out of its text.
#[derive(Debug, Serialize)]
pub struct FileNote {
    pub name: String,
    pub note: String,
}

#[derive(Debug, Serialize)]
pub struct AddedFiles {
    /// The user closed the dialog without picking anything.
    pub cancelled: bool,
    pub added: Vec<ChatFile>,
    pub skipped: Vec<SkippedFile>,
    /// What was left out of an attached document's text (images, pages), for the person.
    pub notes: Vec<FileNote>,
    /// The chat the files are in: the one given, or the one created for them (a new chat has
    /// no conversation until something is in it). `None` when cancelled without a chat.
    pub conversation_id: Option<Id>,
}

fn root(state: &AppState) -> IpcResult<PathBuf> {
    state
        .chat_files_root()
        .map(Path::to_path_buf)
        .ok_or_else(|| IpcError::new("unavailable", "Chat files aren't available here."))
}

/// [`add`] into `conversation_id`, or into a new chat (in `project_id`, if given) created for
/// the picked files, with `model` as its own when one was picked (#944). The new chat stays
/// even if every file was refused: the person picked something, and the reasons show in it.
pub fn add_to(
    state: &std::sync::Arc<AppState>,
    conversation_id: Option<Id>,
    project_id: Option<Id>,
    model: Option<&str>,
    paths: &[PathBuf],
    on_progress: &dyn Fn(Progress),
) -> IpcResult<AddedFiles> {
    // Check before creating the chat, so a failure leaves no empty chat behind.
    root(state)?;
    let c = match conversation_id {
        Some(c) => c,
        None => crate::chat::create_chat(state, project_id, false, model)?.id,
    };
    add_with(state, c, paths, on_progress)
}

/// The chat's files with [`ChatFile::missing`] set from their copies (`list_chat_files`).
pub fn list_for_ui(state: &AppState, conversation_id: Id) -> IpcResult<Vec<ChatFile>> {
    let mut files = list(&*state.db()?, conversation_id)?;
    if let Some(root) = state.chat_files_root() {
        for f in &mut files {
            // A document is also missing when the text taken from it is gone.
            f.missing = !file_path(root, f).is_file()
                || (dn_docs::kind_of(&f.name).is_some() && !text_path(root, f).is_file());
            if is_picture(&f.name) {
                f.thumbnail = thumbnail_of(root, f);
            }
        }
    }
    Ok(files)
}

/// Copies picked files into the chat, in order; files that aren't data files or are past
/// the limits are skipped with a reason.
pub fn add(state: &AppState, conversation_id: Id, paths: &[PathBuf]) -> IpcResult<AddedFiles> {
    add_with(state, conversation_id, paths, &|_| {})
}

/// [`add`], telling `on_progress` about each file as it goes: copying, then attached or
/// skipped. Pictures are taken only when the chat's model reads them.
pub fn add_with(
    state: &AppState,
    conversation_id: Id,
    paths: &[PathBuf],
    on_progress: &dyn Fn(Progress),
) -> IpcResult<AddedFiles> {
    let items: Vec<Incoming> = paths
        .iter()
        .map(|p| Incoming {
            name: display_name(p),
            path: p.clone(),
            pasted: false,
        })
        .collect();
    let pictures = crate::models::chat_reads_pictures(state, conversation_id)?;
    add_items(state, conversation_id, &items, pictures, on_progress)
}

/// A file to attach: its name as the person sees it, and where its bytes are now.
pub(crate) struct Incoming {
    pub name: String,
    pub path: PathBuf,
    /// Pasted (⌘V): a name already in the chat gets a number rather than a refusal, since a
    /// pasted screenshot always has the same name.
    pub pasted: bool,
}

/// The reason a file of a kind the chat doesn't take is refused.
const UNSUPPORTED: &str = "only PDF, Word, data files and pictures can be attached.";
/// The reason a picture is refused while the chat's model can't read pictures.
const NO_VISION: &str =
    "this model can't read pictures. Choose a model that can, or attach a document.";

pub(crate) fn add_items(
    state: &AppState,
    conversation_id: Id,
    items: &[Incoming],
    reads_pictures: bool,
    on_progress: &dyn Fn(Progress),
) -> IpcResult<AddedFiles> {
    let root = root(state)?;
    // Fails with "not found" if the chat is gone. Nothing of an incognito chat is stored (#346).
    if dn_store::chat::get_conversation(&*state.db()?, conversation_id)?.incognito {
        return Err(IpcError::new(
            "incognito",
            "Files can't be attached in an incognito chat.",
        ));
    }
    let mut out = AddedFiles {
        cancelled: false,
        added: vec![],
        skipped: vec![],
        notes: vec![],
        conversation_id: Some(conversation_id),
    };
    // The file in progress, settled (attached or skipped) when the next one starts and at
    // the end, by whether `out.added` grew.
    let mut current: Option<(String, usize)> = None;
    let settle = |current: &mut Option<(String, usize)>, out: &AddedFiles| {
        if let Some((name, before)) = current.take() {
            let state = if out.added.len() > before {
                FileState::Attached
            } else {
                FileState::Skipped
            };
            on_progress(Progress {
                conversation_id,
                name,
                state,
            });
        }
    };
    for item in items {
        settle(&mut current, &out);
        let p = &item.path;
        let mut name = item.name.clone();
        // A dropped folder (the picker offers none): its files are dropped one by one.
        if p.is_dir() {
            out.skipped.push(SkippedFile {
                name,
                reason: "a folder can't be attached. Drop the files inside it.".into(),
                code: None,
            });
            continue;
        }
        let picture = is_picture(&name);
        let document = dn_docs::kind_of(&name).is_some();
        if !picture && !document && !dn_data::tool::reads(&name) {
            let reason = if dn_docs::is_old_word(&name) {
                dn_docs::DocError::OldWord.to_string()
            } else {
                UNSUPPORTED.to_string()
            };
            out.skipped.push(SkippedFile {
                name,
                reason,
                code: None,
            });
            continue;
        }
        if picture && !reads_pictures {
            out.skipped.push(SkippedFile {
                name,
                reason: NO_VISION.into(),
                code: None,
            });
            continue;
        }
        let existing = list(&*state.db()?, conversation_id)?;
        let taken = |n: &str| existing.iter().any(|f| f.name.eq_ignore_ascii_case(n));
        if taken(&name) && item.pasted {
            name = free_name(&name, taken);
        }
        let skip = |reason: &str| SkippedFile {
            name: name.clone(),
            reason: reason.into(),
            code: None,
        };
        // One file per name, so the data tools never have to pick between two silently.
        if taken(&name) {
            out.skipped.push(skip(
                "a file with this name is already attached. Remove it first, or rename the new one.",
            ));
            continue;
        }
        let count = existing.len() as u64;
        if count >= MAX_FILES {
            out.skipped
                .push(skip(&format!("a chat holds at most {MAX_FILES} files.")));
            continue;
        }
        // The cap for the kind, checked on the size before anything is read.
        let cap = if picture {
            Some((MAX_PICTURE_BYTES, "it's larger than 20 MB."))
        } else if document {
            Some((MAX_DOCUMENT_BYTES, "it's larger than 25 MB."))
        } else {
            None
        };
        if let Some((cap, reason)) = cap
            && std::fs::metadata(p).is_ok_and(|m| m.len() > cap)
        {
            out.skipped.push(skip(reason));
            continue;
        }
        let dir = chat_dir(&root, conversation_id);
        // Only a file that passed the checks above is reported, so a refused one never shows
        // as copying.
        on_progress(Progress {
            conversation_id,
            name: name.clone(),
            state: FileState::Copying,
        });
        current = Some((name.clone(), out.added.len()));
        let kept = if picture {
            keep_picture(&dir, p).map(|(id, size, sha256, media_type)| {
                (id, size, sha256, media_type.to_string(), Vec::new())
            })
        } else {
            keep_file(state, &dir, &name, p, document)
                .map(|(id, size, sha256, notes)| {
                    (id, size, sha256, media_type(&name).into(), notes)
                })
                .map_err(Refused::from)
        };
        let (id, size, sha256, media_type, doc_notes) = match kept {
            Ok(k) => k,
            Err(Refused { reason, code }) => {
                out.skipped.push(SkippedFile {
                    name: name.clone(),
                    reason,
                    code,
                });
                continue;
            }
        };
        // A document is third-party text: the chat counts as having read from outside,
        // for good, before the file is listed (ADR-0033 §3.5).
        if document && let Some(exec) = &state.executor {
            exec.note_document_read(&format!("conv:{conversation_id}"), &name);
        }
        let mut f = ChatFile {
            id,
            conversation_id,
            media_type,
            name: name.clone(),
            size,
            sha256,
            created_at: dn_store::now_ms(),
            missing: false,
            thumbnail: None,
        };
        let stored = state.db()?.execute(
            "INSERT INTO app_chat_files (id, conversation_id, name, media_type, size, sha256, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                f.id.to_string(),
                f.conversation_id.to_string(),
                f.name,
                f.media_type,
                i64::try_from(f.size).unwrap_or(i64::MAX),
                f.sha256,
                f.created_at
            ],
        );
        match stored {
            Ok(_) => {
                out.notes.extend(doc_notes.into_iter().map(|note| FileNote {
                    name: name.clone(),
                    note,
                }));
                if picture {
                    f.thumbnail = thumbnail_of(&root, &f);
                }
                out.added.push(f);
            }
            Err(e) => {
                for path in [
                    file_path(&root, &f),
                    text_path(&root, &f),
                    thumb_path(&root, &f),
                ] {
                    let _ = std::fs::remove_file(path);
                }
                tracing::warn!("could not record a chat file: {e}");
                out.skipped.push(skip("it couldn't be saved."));
            }
        }
    }
    settle(&mut current, &out);
    Ok(out)
}

/// `name` with the first number that makes it free: "image 2.png", "image 3.png"…
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = path.extension().and_then(|e| e.to_str());
    (2..)
        .map(|n| match ext {
            Some(e) => format!("{stem} {n}.{e}"),
            None => format!("{stem} {n}"),
        })
        .find(|n| !taken(n))
        .unwrap_or_else(|| name.to_string())
}

/// Copies a document or data file in and checks it gives something to read: its id, size,
/// SHA-256 and the notes about what its text left out. The reason is plain words.
fn keep_file(
    state: &AppState,
    dir: &Path,
    name: &str,
    src: &Path,
    document: bool,
) -> Result<(Id, u64, String, Vec<String>), String> {
    let (id, size, sha256) = copy_in(dir, src).map_err(|e| {
        if let ImportError::Unreadable(io) = &e {
            tracing::warn!("could not add a chat file: {io}");
        }
        match e {
            ImportError::NotAFile => "it isn't a file.",
            ImportError::TooLarge => "it's larger than 50 MB.",
            ImportError::Unreadable(_) => "it couldn't be read.",
            ImportError::Store(_) => "it couldn't be saved.",
        }
        .to_string()
    })?;
    let copy = dir.join(id.to_string());
    let text = dir.join(format!("{id}.txt"));
    // Checked now, so a chip is never a file that gives nothing to read.
    let check = if document {
        read_document(&state.docs, name, &copy, &text)
    } else {
        std::fs::read(&copy)
            .map_err(|_| "it couldn't be read.".to_string())
            .and_then(|b| {
                dn_data::read(name, &b, &dn_data::Limits::default())
                    .map(|_| Vec::new())
                    .map_err(|e| match e {
                        dn_data::DataError::Empty => {
                            "it can't be read as a table (the file is empty).".to_string()
                        }
                        dn_data::DataError::TooLarge(_) => "it's larger than 50 MB.".to_string(),
                        dn_data::DataError::Unreadable(why) => {
                            format!("it can't be read as a table ({why}).")
                        }
                        dn_data::DataError::Unsupported(_) => UNSUPPORTED.to_string(),
                    })
            })
    };
    match check {
        Ok(notes) => Ok((id, size, sha256, notes)),
        Err(reason) => {
            let _ = std::fs::remove_file(&copy);
            let _ = std::fs::remove_file(&text);
            Err(reason)
        }
    }
}

/// Reads a picture (at most [`MAX_PICTURE_BYTES`]), re-encodes it through the image pipeline
/// (downscaled to 2,560 px, metadata dropped, the original never kept) and keeps that with a
/// thumbnail: its id, size, SHA-256 and media type. The reason is plain words.
fn keep_picture(dir: &Path, src: &Path) -> Result<(Id, u64, String, &'static str), Refused> {
    use dn_artifacts::assets::{self, AssetError, StoredFormat};
    use std::io::Read as _;
    let mut input = std::fs::File::open(src).map_err(|_| "it couldn't be read.".to_string())?;
    // The opened handle's size, so the file can't be swapped in between.
    let meta = input
        .metadata()
        .map_err(|_| "it couldn't be read.".to_string())?;
    if !meta.is_file() {
        return Err("it isn't a file.".into());
    }
    let mut bytes = Vec::new();
    // One byte past the cap: the file may have grown since the check.
    (&mut input)
        .take(MAX_PICTURE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "it couldn't be read.".to_string())?;
    let processed =
        assets::process_with_timeout(bytes, assets::DECODE_TIMEOUT).map_err(|e| match e {
            AssetError::TooLarge => "it's larger than 20 MB.".to_string(),
            AssetError::UnsupportedFormat => {
                "it isn't a PNG, JPEG, WebP or GIF picture.".to_string()
            }
            AssetError::TooBig => "it's over 40 megapixels or 16,000 pixels on a side.".to_string(),
            AssetError::TimedOut => "reading it took too long.".to_string(),
            _ => "it can't be read as a picture.".to_string(),
        })?;
    fits_a_request(processed.bytes().len() as u64)?;
    let thumb = processed
        .thumbnail(THUMB_SIDE)
        .map_err(|_| "it can't be read as a picture.".to_string())?;
    crate::projects::private_dir(dir).map_err(|_| "it couldn't be saved.".to_string())?;
    let id = Id::new();
    let copy = dir.join(id.to_string());
    let thumb_at = dir.join(format!("{id}.thumb.png"));
    let write = |path: &Path, data: &[u8]| -> std::io::Result<()> {
        let mut f = crate::projects::create_private_file(path)?;
        std::io::Write::write_all(&mut f, data)?;
        f.sync_all()
    };
    if let Err(e) = write(&copy, processed.bytes()).and_then(|()| write(&thumb_at, &thumb)) {
        tracing::warn!("could not keep a picture: {e}");
        let _ = std::fs::remove_file(&copy);
        let _ = std::fs::remove_file(&thumb_at);
        return Err("it couldn't be saved.".into());
    }
    let media_type = match processed.format() {
        StoredFormat::Png => "image/png",
        StoredFormat::Jpeg => "image/jpeg",
    };
    Ok((
        id,
        processed.bytes().len() as u64,
        processed.hash().to_string(),
        media_type,
    ))
}

/// Takes the text out of a document's copy and keeps it at `text`; the notes about what was
/// left out. The reason a document can't be attached is plain words.
fn read_document(
    docs: &dn_docs::Client,
    name: &str,
    copy: &Path,
    text: &Path,
) -> Result<Vec<String>, String> {
    let bytes = std::fs::read(copy).map_err(|_| "it couldn't be read.".to_string())?;
    let got = docs.extract(name, &bytes).map_err(|e| e.to_string())?;
    // Private to this user, like the copy; a half-written text is removed with the failure.
    let kept = crate::projects::create_private_file(text)
        .and_then(|mut f| std::io::Write::write_all(&mut f, got.text.as_bytes()));
    if let Err(e) = kept {
        tracing::warn!("could not keep a document's text: {e}");
        let _ = std::fs::remove_file(text);
        return Err("it couldn't be saved.".to_string());
    }
    Ok(got.notes.iter().map(ToString::to_string).collect())
}

/// Where one file is (`add_chat_files`' `onProgress`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileState {
    Copying,
    Attached,
    Skipped,
}

/// One file's progress, sent as each file goes.
#[derive(Clone, Debug, Serialize)]
pub struct Progress {
    pub conversation_id: Id,
    pub name: String,
    pub state: FileState,
}

/// A removed file, until [`UNDO_MS`] has passed.
#[derive(Debug, Serialize)]
pub struct RemovedFile {
    pub id: Id,
    pub name: String,
    /// Until when [`restore`] brings it back (Unix ms).
    pub undo_until: i64,
}

/// Removes one file from a chat: hidden at once, its copy kept for [`UNDO_MS`] so Undo can
/// bring it back and an answer already running can still read it. `None` if it wasn't there.
pub fn remove(
    state: &AppState,
    conversation_id: Id,
    file_id: Id,
) -> IpcResult<Option<RemovedFile>> {
    let root = root(state)?;
    let db = state.db()?;
    let now = dn_store::now_ms();
    expire_removed(&db, &root, now)?;
    let Some(f) = list(&db, conversation_id)?
        .into_iter()
        .find(|f| f.id == file_id)
    else {
        return Ok(None);
    };
    db.execute(
        "UPDATE app_chat_files SET removed_at = ?3 WHERE id = ?1 AND conversation_id = ?2 AND removed_at IS NULL",
        params![f.id.to_string(), conversation_id.to_string(), now],
    )
    .map_err(dn_store::StoreError::from)?;
    Ok(Some(RemovedFile {
        id: f.id,
        name: f.name,
        undo_until: now + UNDO_MS,
    }))
}

/// Undo: brings back a file removed less than [`UNDO_MS`] ago, as it was.
pub fn restore(state: &AppState, conversation_id: Id, file_id: Id) -> IpcResult<ChatFile> {
    let root = root(state)?;
    let db = state.db()?;
    let now = dn_store::now_ms();
    let gone = || IpcError::new("not_found", "This file can't be brought back any more.");
    let Some(f) = select(
        &db,
        conversation_id,
        "removed_at IS NOT NULL AND removed_at > ?2",
        Some(now - UNDO_MS),
    )?
    .into_iter()
    .find(|f| f.id == file_id) else {
        return Err(gone());
    };
    if !file_path(&root, &f).is_file() {
        return Err(gone());
    }
    if list(&db, conversation_id)?
        .iter()
        .any(|x| x.name.eq_ignore_ascii_case(&f.name))
    {
        return Err(IpcError::new(
            "conflict",
            "A file with this name was attached since. Remove it first.",
        ));
    }
    db.execute(
        "UPDATE app_chat_files SET removed_at = NULL WHERE id = ?1 AND conversation_id = ?2",
        params![f.id.to_string(), conversation_id.to_string()],
    )
    .map_err(dn_store::StoreError::from)?;
    Ok(f)
}

/// Every chat that has files: by a row, or by a folder of copies (one a failed deletion left
/// without its rows). For the start-up sweep of what a chat that no longer exists left behind.
pub fn conversation_ids(conn: &Connection, root: Option<&Path>) -> dn_store::Result<Vec<Id>> {
    let mut stmt = conn.prepare("SELECT DISTINCT conversation_id FROM app_chat_files")?;
    // A row whose id doesn't read as one can't be matched to a chat: left alone, not fatal.
    let mut out: Vec<Id> = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .filter_map(|id| parse_id(id.ok()?).ok())
        .collect();
    if let Some(root) = root {
        let dirs = match std::fs::read_dir(root) {
            Ok(dirs) => dirs,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => {
                return Err(dn_store::StoreError::Invalid(format!(
                    "the chat files folder couldn't be read: {e}"
                )));
            }
        };
        for entry in dirs.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && let Some(id) = entry
                    .file_name()
                    .to_str()
                    .and_then(|n| parse_id(n.to_string()).ok())
                && !out.contains(&id)
            {
                out.push(id);
            }
        }
    }
    Ok(out)
}

/// Forgets a purged chat's files: rows and the folder of copies. Idempotent.
pub fn forget_chat(
    conn: &Connection,
    root: Option<&Path>,
    conversation_id: Id,
) -> dn_store::Result<()> {
    conn.execute(
        "DELETE FROM app_chat_files WHERE conversation_id = ?1",
        [conversation_id.to_string()],
    )?;
    if let Some(root) = root {
        let dir = chat_dir(root, conversation_id);
        if let Err(e) = std::fs::remove_dir_all(&dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(dn_store::StoreError::Invalid(format!(
                "the chat's files couldn't be deleted: {e}"
            )));
        }
    }
    Ok(())
}

/// Delete all local data: every row and every copy.
pub fn delete_all(conn: &Connection, root: Option<&Path>) -> dn_store::Result<()> {
    conn.execute("DELETE FROM app_chat_files", [])?;
    if let Some(root) = root
        && let Err(e) = std::fs::remove_dir_all(root)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(dn_store::StoreError::Invalid(format!(
            "chat files couldn't be deleted: {e}"
        )));
    }
    Ok(())
}

type AppStateRef<'a> = tauri::State<'a, std::sync::Arc<AppState>>;

/// The chat's files.
#[tauri::command]
pub async fn list_chat_files(
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<Vec<ChatFile>> {
    crate::commands::blocking(&state, move |s| {
        let db = s.db()?;
        if let Some(root) = s.chat_files_root() {
            expire_removed(&db, root, dn_store::now_ms())?;
        }
        drop(db);
        list_for_ui(s, conversation_id)
    })
    .await
}

/// Opens the system file picker (from Rust; the webview never chooses a path) and copies
/// the picked data files into the chat.
#[tauri::command]
pub async fn add_chat_files(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: AppStateRef<'_>,
    conversation_id: Option<Id>,
    project_id: Option<Id>,
    model: Option<String>,
    on_progress: tauri::ipc::Channel<Progress>,
) -> IpcResult<AddedFiles> {
    use tauri_plugin_dialog::DialogExt;
    let pick = move || {
        let (tx, rx) = std::sync::mpsc::channel();
        app.dialog()
            .file()
            .set_parent(&window)
            .add_filter(
                "Documents, data files and pictures",
                &[
                    "pdf", "docx", "csv", "tsv", "txt", "xlsx", "xlsm", "xlsb", "xls", "ods",
                    "png", "jpg", "jpeg", "webp", "gif",
                ],
            )
            .pick_files(move |picked| {
                let _ = tx.send(picked);
            });
        rx.recv().ok().flatten().map(|picked| {
            picked
                .into_iter()
                .filter_map(|p| p.into_path().ok())
                .collect()
        })
    };
    crate::commands::blocking(&state, move |s| {
        pick_and_add(
            s,
            conversation_id,
            project_id,
            model.as_deref(),
            pick,
            &|a| {
                let _ = on_progress.send(a);
            },
        )
    })
    .await
}

/// The chat pane follows drags of files onto the window (#2053): where the pointer is and how
/// many files, never their paths ([`crate::file_drop`]).
#[tauri::command]
pub async fn watch_file_drags(
    drops: tauri::State<'_, crate::file_drop::FileDrops>,
    on_event: tauri::ipc::Channel<crate::file_drop::FileDrag>,
) -> IpcResult<()> {
    drops.watch(std::sync::Arc::new(move |ev| on_event.send(ev).is_ok()));
    Ok(())
}

/// Attaches the files of the drop `token` (they landed on the chat pane), as `add_chat_files`
/// does with picked files. The paths come from the window's drop, never from the page; a token
/// that was already used, or replaced by a newer drag, is refused.
#[tauri::command]
pub async fn add_dropped_files(
    state: AppStateRef<'_>,
    drops: tauri::State<'_, crate::file_drop::FileDrops>,
    token: u64,
    conversation_id: Option<Id>,
    project_id: Option<Id>,
    model: Option<String>,
    on_progress: tauri::ipc::Channel<Progress>,
) -> IpcResult<AddedFiles> {
    let drops = drops.inner().clone();
    crate::commands::blocking(&state, move |s| {
        add_drop(
            s,
            &drops,
            token,
            conversation_id,
            project_id,
            model.as_deref(),
            &|a| {
                let _ = on_progress.send(a);
            },
        )
    })
    .await
}

/// Most bytes one paste may carry, all files together: a data file's 50 MB, twice.
pub const MAX_PASTE_BYTES: usize = 2 * crate::projects::MAX_FILE_BYTES as usize;

/// One pasted file as the page describes it, in the order of the body.
#[derive(Debug, serde::Deserialize)]
struct PastedFile {
    name: String,
    size: usize,
}

/// Attaches the files pasted into the message box (⌘V, #2053) through the same checks as
/// `add_chat_files`. The body is the files' bytes one after another; the `x-almend-paste`
/// header is base64 JSON: `{ "files": [{ "name", "size" }], "conversation_id", "project_id",
/// "model" }`. The page has the bytes, never a path: each file is written to a private file in
/// the chat's folder, attached by the name given, and that file removed.
#[tauri::command]
pub async fn add_pasted_files(
    request: tauri::ipc::Request<'_>,
    state: AppStateRef<'_>,
) -> IpcResult<AddedFiles> {
    let tauri::ipc::InvokeBody::Raw(body) = request.body() else {
        return Err(IpcError::invalid("The pasted files must be sent as bytes."));
    };
    let header = request
        .headers()
        .get("x-almend-paste")
        .and_then(|h| h.to_str().ok())
        .ok_or_else(|| IpcError::invalid("The pasted files aren't described."))?;
    let paste = read_paste(header, body.len())?;
    let body = body.clone();
    crate::commands::blocking(&state, move |s| add_paste(s, paste, &body)).await
}

#[derive(Debug, serde::Deserialize)]
struct Paste {
    files: Vec<PastedFile>,
    conversation_id: Option<Id>,
    project_id: Option<Id>,
    model: Option<String>,
}

/// The paste's description, checked against the body's length.
fn read_paste(header: &str, body_len: usize) -> IpcResult<Paste> {
    use base64::Engine as _;
    let bad = || IpcError::invalid("The pasted files aren't described.");
    let json = base64::engine::general_purpose::STANDARD
        .decode(header)
        .map_err(|_| bad())?;
    let paste: Paste = serde_json::from_slice(&json).map_err(|_| bad())?;
    if body_len > MAX_PASTE_BYTES {
        return Err(IpcError::new(
            "too_large",
            "Those files are too large to paste. Attach them with + › Attach files… instead.",
        ));
    }
    let total = paste
        .files
        .iter()
        .try_fold(0usize, |t, f| t.checked_add(f.size))
        .ok_or_else(bad)?;
    if total != body_len || paste.files.is_empty() {
        return Err(bad());
    }
    Ok(paste)
}

/// [`add_pasted_files`] without the window.
fn add_paste(state: &std::sync::Arc<AppState>, paste: Paste, body: &[u8]) -> IpcResult<AddedFiles> {
    let root = root(state)?;
    match (paste.conversation_id, paste.model.as_deref()) {
        (Some(c), _) => {
            dn_store::chat::get_conversation(&*state.db()?, c)?;
        }
        (None, Some(m)) => {
            crate::chat::check_new_chat_model(state, m)?;
        }
        (None, None) => {}
    }
    let c = match paste.conversation_id {
        Some(c) => c,
        None => {
            crate::chat::create_chat(state, paste.project_id, false, paste.model.as_deref())?.id
        }
    };
    // Nothing of an incognito chat touches the disk, not even for a moment (#346).
    if dn_store::chat::get_conversation(&*state.db()?, c)?.incognito {
        return Err(IpcError::new(
            "incognito",
            "Files can't be attached in an incognito chat.",
        ));
    }
    // Decided before any byte is written: a picture the model can't read never touches disk.
    let pictures = crate::models::chat_reads_pictures(state, c)?;
    let dir = chat_dir(&root, c);
    crate::projects::private_dir(&dir)
        .map_err(|_| IpcError::new("chat_files", "The pasted files couldn't be saved."))?;
    let mut items = Vec::new();
    let mut at = 0;
    let written = paste.files.iter().try_for_each(|f| {
        let bytes = &body[at..at + f.size];
        at += f.size;
        // Only the last part of the name: a pasted name is never a path.
        let name = display_name(Path::new(&f.name));
        let path = dir.join(format!("{}.paste", Id::new()));
        let refused = is_picture(&name) && !pictures;
        // In the list first, so the clean-up below removes a half-written one too. A refused
        // picture is listed unwritten: `add_items` refuses it before reading its path.
        items.push(Incoming {
            name,
            path: path.clone(),
            pasted: true,
        });
        if !refused {
            let mut out = crate::projects::create_private_file(&path)?;
            std::io::Write::write_all(&mut out, bytes)?;
        }
        Ok::<_, std::io::Error>(())
    });
    let result = match written {
        Ok(()) => add_items(state, c, &items, pictures, &|_| {}),
        Err(e) => {
            tracing::warn!("could not keep a pasted file: {e}");
            Err(IpcError::new(
                "chat_files",
                "The pasted files couldn't be saved.",
            ))
        }
    };
    for i in &items {
        let _ = std::fs::remove_file(&i.path);
    }
    result
}

/// A picture sent with a message: its name, and its thumbnail as a `data:` URL (`None` when it
/// can't be read any more).
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct SentPicture {
    pub name: String,
    pub thumbnail: Option<String>,
}

/// A picture sent with a message in this chat; `None` when it is no longer kept.
#[tauri::command]
pub async fn chat_picture(
    state: AppStateRef<'_>,
    conversation_id: Id,
    file_id: Id,
) -> IpcResult<Option<SentPicture>> {
    crate::commands::blocking(&state, move |s| {
        picture_thumbnail(s, conversation_id, file_id)
    })
    .await
}

fn picture_thumbnail(
    state: &AppState,
    conversation_id: Id,
    file_id: Id,
) -> IpcResult<Option<SentPicture>> {
    let root = root(state)?;
    // Among the chat's own files only, so another chat's picture is never read.
    let found = select(&*state.db()?, conversation_id, "1 = 1", None)?
        .into_iter()
        .find(|f| f.id == file_id && is_picture(&f.name));
    Ok(found.map(|f| SentPicture {
        thumbnail: thumbnail_of(&root, &f),
        name: f.name,
    }))
}

/// Lets a drop go without attaching it: it landed off the chat, or the chat can't take files.
#[tauri::command]
pub fn release_dropped_files(drops: tauri::State<'_, crate::file_drop::FileDrops>, token: u64) {
    drops.release(token);
}

/// [`add_dropped_files`] without the window: the drop `token`'s paths, through [`pick_and_add`].
fn add_drop(
    state: &std::sync::Arc<AppState>,
    drops: &crate::file_drop::FileDrops,
    token: u64,
    conversation_id: Option<Id>,
    project_id: Option<Id>,
    model: Option<&str>,
    on_progress: &dyn Fn(Progress),
) -> IpcResult<AddedFiles> {
    let paths = drops.take(token).ok_or_else(|| {
        IpcError::new(
            "drop_gone",
            "Those files can't be attached any more. Drop them again.",
        )
    })?;
    pick_and_add(
        state,
        conversation_id,
        project_id,
        model,
        move || Some(paths),
        on_progress,
    )
}

/// [`add_to`] with the files `pick` returns (`None` or none picked: cancelled). What can be
/// refused is checked before `pick` runs, so no one picks files only to get an error: a
/// given chat must exist, and the model picked for a new one must be able to answer (#944).
/// A new chat is only created once something was picked, so a cancelled picker leaves none.
fn pick_and_add(
    state: &std::sync::Arc<AppState>,
    conversation_id: Option<Id>,
    project_id: Option<Id>,
    model: Option<&str>,
    pick: impl FnOnce() -> Option<Vec<PathBuf>>,
    on_progress: &dyn Fn(Progress),
) -> IpcResult<AddedFiles> {
    match (conversation_id, model) {
        (Some(c), _) => {
            dn_store::chat::get_conversation(&*state.db()?, c)?;
        }
        (None, Some(m)) => {
            crate::chat::check_new_chat_model(state, m)?;
        }
        (None, None) => {}
    }
    let Some(paths) = pick().filter(|p| !p.is_empty()) else {
        return Ok(AddedFiles {
            cancelled: true,
            added: vec![],
            skipped: vec![],
            notes: vec![],
            conversation_id,
        });
    };
    add_to(
        state,
        conversation_id,
        project_id,
        model,
        &paths,
        on_progress,
    )
}

/// Removes a file (Undo with `restore_chat_file` for [`UNDO_MS`]). The same shape as
/// `remove_project_file`; a file that isn't there is "not found".
#[tauri::command]
pub async fn remove_chat_file(
    state: AppStateRef<'_>,
    conversation_id: Id,
    file_id: Id,
) -> IpcResult<()> {
    crate::commands::blocking(&state, move |s| {
        match remove(s, conversation_id, file_id)? {
            Some(_) => Ok(()),
            None => Err(IpcError::new("not_found", "This file isn't in this chat.")),
        }
    })
    .await
}

/// Undo of `remove_chat_file` (like `restore_project_file`).
#[tauri::command]
pub async fn restore_chat_file(
    state: AppStateRef<'_>,
    conversation_id: Id,
    file_id: Id,
) -> IpcResult<()> {
    crate::commands::blocking(&state, move |s| {
        restore(s, conversation_id, file_id).map(|_| ())
    })
    .await
}

/// Reads a picture's copy for a provider model, by the file id its message's `Image` part
/// carries (#2053). Both ids are checked to be ids, so the path stays inside the chat's
/// folder. The size is checked before the copy is read ([`dn_providers::MAX_PICTURE_BYTES`]);
/// the type comes from the copy's bytes and must match the type it was saved as. A picture
/// whose copy is gone, too large, or not a picture type the providers read is a clear error,
/// never sent without it.
pub fn picture(
    conn: &Connection,
    root: &Path,
    attachment_id: &str,
) -> Result<dn_providers::Picture, dn_core::CoreError> {
    use base64::Engine as _;
    let refused = |user: String, detail: String| dn_core::CoreError::ModelUnavailable {
        user_message: user,
        developer_message: detail,
        recovery: vec![],
    };
    let gone = |detail: String| {
        refused(
            "A picture in this chat can't be read any more. Edit the message without it, or \
             start a new chat."
                .into(),
            detail,
        )
    };
    let id = parse_id(attachment_id.to_owned()).map_err(|e| gone(format!("picture id: {e}")))?;
    let (conv, name, saved_as): (String, String, String) = conn
        .query_row(
            "SELECT conversation_id, name, media_type FROM app_chat_files WHERE id = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|e| gone(format!("picture {id}: {e}")))?;
    let conv = parse_id(conv).map_err(|e| gone(format!("picture {id} chat: {e}")))?;
    let path = chat_dir(root, conv).join(id.to_string());
    let len = std::fs::metadata(&path)
        .map_err(|e| gone(format!("picture {id} copy: {e}")))?
        .len();
    if len > dn_providers::MAX_PICTURE_BYTES {
        return Err(dn_providers::too_large(&name, &id.to_string()));
    }
    let bytes = std::fs::read(&path).map_err(|e| gone(format!("picture {id} copy: {e}")))?;
    let Some(mime_type) = dn_providers::picture_type(&bytes).filter(|t| *t == saved_as) else {
        return Err(refused(
            format!("“{name}” isn't a JPEG, PNG, GIF or WebP picture, so it can't be sent."),
            format!("picture {id}: saved as {saved_as}, bytes don't match a supported type"),
        ));
    };
    Ok(dn_providers::Picture {
        name,
        mime_type: mime_type.into(),
        base64: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

/// The pictures provider models read ([`picture`]), through the app's state. Weak, so
/// the model registry inside the state doesn't keep it alive.
#[derive(Debug)]
pub struct Pictures(pub std::sync::Weak<AppState>);

impl dn_providers::ImageSource for Pictures {
    fn read(&self, attachment_id: &str) -> Result<dn_providers::Picture, dn_core::CoreError> {
        let closed = || dn_core::CoreError::ModelUnavailable {
            user_message: "Pictures can't be read while Almend is closing.".into(),
            developer_message: "app state gone or without a chat-files folder".into(),
            recovery: vec![],
        };
        let state = self.0.upgrade().ok_or_else(closed)?;
        let root = state.chat_files_root().ok_or_else(closed)?;
        let db = state
            .db()
            .map_err(|e| dn_core::CoreError::ModelUnavailable {
                user_message: e.message.clone(),
                developer_message: format!("pictures: {}", e.message),
                recovery: vec![],
            })?;
        picture(&db, root, attachment_id)
    }
}

/// A kept picture must fit what a model can be sent ([`dn_providers::MAX_PICTURE_BYTES`]), so
/// it's refused when attached rather than when the message goes.
fn fits_a_request(kept_bytes: u64) -> Result<(), Refused> {
    if kept_bytes > dn_providers::MAX_PICTURE_BYTES {
        return Err(Refused {
            reason: "even made smaller, it's over 3.75 MB, the most a model can be sent.".into(),
            code: Some("picture_too_large"),
        });
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn state() -> (std::sync::Arc<AppState>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("dn-chat-files-{}", Id::new()));
        (
            AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap(),
            dir,
        )
    }

    /// A 1×1 PNG.
    pub(crate) fn tiny_png() -> Vec<u8> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
            .unwrap()
    }

    fn pictures_in(st: &AppState, conv: Id, paths: &[PathBuf], pasted: bool) -> AddedFiles {
        let items: Vec<Incoming> = paths
            .iter()
            .map(|p| Incoming {
                name: display_name(p),
                path: p.clone(),
                pasted,
            })
            .collect();
        add_items(st, conv, &items, true, &|_| {}).unwrap()
    }

    #[test]
    fn a_picture_is_kept_re_encoded_with_a_thumbnail_and_waits_for_the_next_message() {
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let p = src(&dir, "Photo.PNG", &tiny_png());
        let r = pictures_in(&st, conv.id, &[p], false);
        assert!(r.skipped.is_empty(), "{:?}", r.skipped);
        let f = &r.added[0];
        assert_eq!(
            (f.name.as_str(), f.media_type.as_str()),
            ("Photo.PNG", "image/png")
        );
        assert!(
            f.thumbnail
                .as_deref()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        let root = st.chat_files_root().unwrap();
        let kept = std::fs::read(file_path(root, f)).unwrap();
        // What is kept is the pipeline's re-encoding (named by its hash), not the original.
        assert_eq!(f.size, kept.len() as u64);
        assert_ne!(kept, tiny_png());
        assert_eq!(f.sha256.len(), 64);
        // Listed with its thumbnail, and waiting for the next message.
        let listed = list_for_ui(&st, conv.id).unwrap();
        assert_eq!(listed[0].thumbnail, f.thumbnail);
        let db = st.db().unwrap();
        let waiting = waiting_pictures(&db, conv.id).unwrap();
        assert_eq!(waiting.len(), 1);
        // Sent: it is the message's now, and leaves the chat's files; its thumbnail still reads.
        picture_sent(&db, &waiting, Id::new()).unwrap();
        assert!(list(&db, conv.id).unwrap().is_empty());
        assert!(waiting_pictures(&db, conv.id).unwrap().is_empty());
        drop(db);
        assert_eq!(
            picture_thumbnail(&st, conv.id, f.id).unwrap(),
            Some(SentPicture {
                name: f.name.clone(),
                thumbnail: f.thumbnail.clone()
            })
        );
        // Never through another chat.
        let other = st.create_conversation().unwrap();
        assert_eq!(picture_thumbnail(&st, other.id, f.id).unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_message_column_comes_in_forward_and_files_already_attached_stay_in_the_chat() {
        let conn = Connection::open_in_memory().unwrap();
        let all = migrations();
        // The two steps this change adds: the column, then its index.
        let (old, new) = all.split_at(all.len() - 2);
        for m in old {
            conn.execute_batch(m).unwrap();
        }
        let conv = Id::new();
        conn.execute(
            "INSERT INTO app_chat_files (id, conversation_id, name, media_type, size, sha256, created_at)
             VALUES (?1, ?2, 'orders.csv', 'text/csv', 8, 'x', 0)",
            params![Id::new().to_string(), conv.to_string()],
        )
        .unwrap();
        for m in new {
            conn.execute_batch(m).unwrap();
        }
        let message: Option<String> = conn
            .query_row("SELECT message_id FROM app_chat_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(message, None, "an old row belongs to no message");
        assert_eq!(list(&conn, conv).unwrap().len(), 1, "and stays the chat's");
    }

    #[test]
    fn a_sent_picture_belongs_to_its_message_and_goes_with_the_message_or_the_chat() {
        use dn_store::chat::{self as store, NewMessage};
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let p = src(&dir, "plan.png", &tiny_png());
        let pic = pictures_in(&st, conv.id, std::slice::from_ref(&p), false)
            .added
            .remove(0);
        let root = st.chat_files_root().unwrap().to_path_buf();
        let message =
            store::add_message(&st.db().unwrap(), conv.id, NewMessage::user_text("hi")).unwrap();
        picture_sent(&st.db().unwrap(), std::slice::from_ref(&pic), message.id).unwrap();
        let recorded: Option<String> = st
            .db()
            .unwrap()
            .query_row(
                "SELECT message_id FROM app_chat_files WHERE id = ?1",
                [pic.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(recorded, Some(message.id.to_string()), "sending sets it");
        // While its message is there, the sweep keeps it.
        forget_orphan_pictures(&st.db().unwrap(), Some(&root)).unwrap();
        assert!(file_path(&root, &pic).is_file());
        // The message goes (an edit that replaced it): the picture, its copy and thumbnail go too.
        store::truncate_from(&st.db().unwrap(), conv.id, message.id).unwrap();
        forget_orphan_pictures(&st.db().unwrap(), Some(&root)).unwrap();
        assert!(!file_path(&root, &pic).exists());
        assert!(!thumb_path(&root, &pic).exists());
        let rows: i64 = st
            .db()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM app_chat_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        // A chat that is deleted takes its sent pictures with it.
        let pic = pictures_in(&st, conv.id, &[p], false).added.remove(0);
        let message =
            store::add_message(&st.db().unwrap(), conv.id, NewMessage::user_text("again")).unwrap();
        picture_sent(&st.db().unwrap(), std::slice::from_ref(&pic), message.id).unwrap();
        forget_chat(&st.db().unwrap(), Some(&root), conv.id).unwrap();
        assert!(!file_path(&root, &pic).exists());
        let rows: i64 = st
            .db()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM app_chat_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_paste_into_an_incognito_chat_writes_nothing() {
        use base64::Engine as _;
        let (st, dir) = state();
        let conv = st.create_conversation_with(None, true).unwrap().id;
        let h = base64::engine::general_purpose::STANDARD.encode(
            serde_json::json!({ "files": [{ "name": "a.csv", "size": 4 }], "conversation_id": conv }).to_string(),
        );
        let e = add_paste(&st, read_paste(&h, 4).unwrap(), b"a,b\n").unwrap_err();
        assert_eq!(e.code, "incognito");
        assert!(!chat_dir(st.chat_files_root().unwrap(), conv).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_picture_that_is_not_one_or_is_too_large_is_refused_with_its_reason() {
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let fake = src(&dir, "fake.png", b"%PDF-1.7 not a picture");
        let big = src(&dir, "big.jpg", b"");
        std::fs::File::options()
            .write(true)
            .open(&big)
            .unwrap()
            .set_len(MAX_PICTURE_BYTES + 1)
            .unwrap();
        let doc = src(&dir, "big.pdf", b"");
        std::fs::File::options()
            .write(true)
            .open(&doc)
            .unwrap()
            .set_len(MAX_DOCUMENT_BYTES + 1)
            .unwrap();
        let r = pictures_in(&st, conv.id, &[fake, big, doc], false);
        assert!(r.added.is_empty());
        let reasons: Vec<&str> = r.skipped.iter().map(|s| s.reason.as_str()).collect();
        assert_eq!(
            reasons,
            [
                "it isn't a PNG, JPEG, WebP or GIF picture.",
                "it's larger than 20 MB.",
                "it's larger than 25 MB.",
            ]
        );
        // Nothing left behind.
        let root = st.chat_files_root().unwrap();
        let left = std::fs::read_dir(chat_dir(root, conv.id))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pasted_file_with_a_name_already_in_the_chat_gets_a_number() {
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let a = src(&dir, "image.png", &tiny_png());
        let first = pictures_in(&st, conv.id, std::slice::from_ref(&a), true);
        let second = pictures_in(&st, conv.id, std::slice::from_ref(&a), true);
        assert_eq!(first.added[0].name, "image.png");
        assert_eq!(second.added[0].name, "image 2.png");
        // Dropped or picked, the same name is still refused.
        let third = pictures_in(&st, conv.id, &[a], false);
        assert_eq!(
            third.skipped[0].reason,
            "a file with this name is already attached. Remove it first, or rename the new one."
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_pasted_picture_the_model_cant_read_is_refused_without_being_written() {
        use base64::Engine as _;
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let png = tiny_png();
        let h = base64::engine::general_purpose::STANDARD.encode(
            serde_json::json!({
                "files": [{ "name": "image.png", "size": png.len() }, { "name": "a.csv", "size": 4 }],
                "conversation_id": conv.id
            })
            .to_string(),
        );
        let body = [png.as_slice(), b"a,b\n"].concat();
        let r = add_paste(&st, read_paste(&h, body.len()).unwrap(), &body).unwrap();
        assert_eq!(r.added.len(), 1, "the data file is attached");
        assert_eq!(r.skipped[0].reason, NO_VISION);
        let left: Vec<String> = std::fs::read_dir(chat_dir(st.chat_files_root().unwrap(), conv.id))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left.len(), 1, "only the data file's copy: {left:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pasted_bytes_left_behind_by_a_cut_short_paste_are_swept() {
        let dir = std::env::temp_dir().join(format!("dn-pastes-{}", Id::new()));
        let chat = dir.join(Id::new().to_string());
        std::fs::create_dir_all(&chat).unwrap();
        let old = chat.join("a.paste");
        let fresh = chat.join("b.paste");
        let kept = chat.join("c");
        for p in [&old, &fresh, &kept] {
            std::fs::write(p, b"x").unwrap();
        }
        let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(an_hour_ago)
            .unwrap();
        // A link named like a paste, to an old file outside: neither is touched.
        #[cfg(unix)]
        let (outside, link) = {
            let outside = dir.join("outside.paste");
            std::fs::write(&outside, b"x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&outside)
                .unwrap()
                .set_modified(an_hour_ago)
                .unwrap();
            let link = chat.join("d.paste");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            (outside, link)
        };
        forget_stale_pastes(&dir, std::time::Duration::from_secs(STALE_PASTE_SECS));
        #[cfg(unix)]
        {
            assert!(outside.exists(), "a link's target is never deleted");
            assert!(link.symlink_metadata().is_ok(), "nor the link");
        }
        assert!(!old.exists(), "an old paste is deleted");
        assert!(fresh.exists(), "a paste that may still be running stays");
        assert!(kept.exists(), "a kept copy is never touched");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_paste_is_attached_by_the_names_given_and_its_bytes_checked_against_its_list() {
        use base64::Engine as _;
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let header = |files: serde_json::Value| {
            base64::engine::general_purpose::STANDARD.encode(
                serde_json::json!({ "files": files, "conversation_id": conv.id }).to_string(),
            )
        };
        let body = b"a,b\n1,2\nc,d\n3,4\n";
        // A name is only ever a name: the last part of a path given as one.
        let h = header(serde_json::json!([
            { "name": "../../sales.csv", "size": 8 },
            { "name": "sales.csv", "size": 8 }
        ]));
        let paste = read_paste(&h, body.len()).unwrap();
        let r = add_paste(&st, paste, body).unwrap();
        let names: Vec<&str> = r.added.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["sales.csv", "sales 2.csv"]);
        // The written files are gone; only the copies stay.
        let root = st.chat_files_root().unwrap();
        let left: Vec<String> = std::fs::read_dir(chat_dir(root, conv.id))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(left.iter().all(|n| !n.ends_with(".paste")), "{left:?}");
        assert_eq!(left.len(), 2);
        // Sizes that don't add up to the body, no files, or a body past the cap: refused.
        let wrong = header(serde_json::json!([{ "name": "a.csv", "size": 3 }]));
        assert_eq!(
            read_paste(&wrong, body.len()).unwrap_err().code,
            "invalid_input"
        );
        assert_eq!(
            read_paste(&header(serde_json::json!([])), 0)
                .unwrap_err()
                .code,
            "invalid_input"
        );
        assert_eq!(
            read_paste("not base64!", 1).unwrap_err().code,
            "invalid_input"
        );
        assert_eq!(
            read_paste(&h, MAX_PASTE_BYTES + 1).unwrap_err().code,
            "too_large"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    fn src(dir: &Path, name: &str, content: &[u8]) -> PathBuf {
        let s = dir.join("src");
        std::fs::create_dir_all(&s).unwrap();
        let p = s.join(name);
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn a_drop_attaches_through_its_token_once_then_says_it_is_gone() {
        use tauri::DragDropEvent;
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let csv = src(&dir, "sales.csv", b"a,b\n1,2\n");
        let drops = crate::file_drop::FileDrops::default();
        let token = std::sync::Arc::new(std::sync::Mutex::new(0));
        let t = token.clone();
        drops.watch(std::sync::Arc::new(move |d| {
            if let crate::file_drop::FileDrag::Drop { token, .. } = d {
                *t.lock().unwrap() = token;
            }
            true
        }));
        drops.on_event(
            &DragDropEvent::Drop {
                paths: vec![csv],
                position: tauri::PhysicalPosition { x: 0.0, y: 0.0 },
            },
            1.0,
        );
        let token = *token.lock().unwrap();
        let r = add_drop(&st, &drops, token, Some(conv.id), None, None, &|_| {}).unwrap();
        assert_eq!(r.added.len(), 1);
        assert_eq!(r.added[0].name, "sales.csv");
        let e = add_drop(&st, &drops, token, Some(conv.id), None, None, &|_| {}).unwrap_err();
        assert_eq!(e.code, "drop_gone");
        assert_eq!(
            e.message,
            "Those files can't be attached any more. Drop them again."
        );
        assert_eq!(
            list(&st.db().unwrap(), conv.id).unwrap().len(),
            1,
            "nothing attached twice"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_to_a_file_attaches_a_copy_of_the_file_under_the_links_name() {
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let target = src(&dir, "real.csv", b"a,b\n1,2\n");
        let link = dir.join("src").join("linked.csv");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let r = add(&st, conv.id, std::slice::from_ref(&link)).unwrap();
        assert_eq!(r.added.len(), 1);
        assert_eq!(r.added[0].name, "linked.csv");
        assert_eq!(r.added[0].size, 8);
        // A copy, not the link: the chat keeps it when the original goes.
        std::fs::remove_file(&target).unwrap();
        let copies = chat_dir(st.chat_files_root().unwrap(), conv.id);
        let kept: Vec<_> = std::fs::read_dir(&copies).unwrap().flatten().collect();
        assert!(kept.iter().all(|e| !e.file_type().unwrap().is_symlink()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_dropped_folder_is_refused_with_a_reason_and_the_files_beside_it_attach() {
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let folder = dir.join("Invoices.csv");
        std::fs::create_dir_all(&folder).unwrap();
        let csv = src(&dir, "sales.csv", b"a,b\n1,2\n");
        let r = add(&st, conv.id, &[folder, csv]).unwrap();
        assert_eq!(r.added.len(), 1);
        assert_eq!(r.skipped.len(), 1);
        assert_eq!(r.skipped[0].name, "Invoices.csv");
        assert_eq!(
            r.skipped[0].reason,
            "a folder can't be attached. Drop the files inside it."
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn data_files_are_copied_in_and_others_are_refused_with_a_reason() {
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let csv = src(&dir, "sales.csv", b"a,b\n1,2\n");
        let pages = src(&dir, "notes.pages", b"PK");
        let png = src(&dir, "photo.png", &tiny_png());
        let r = add(&st, conv.id, &[csv, pages, png]).unwrap();
        assert_eq!(r.added.len(), 1);
        assert_eq!(r.added[0].name, "sales.csv");
        assert_eq!(r.added[0].size, 8);
        let reasons: Vec<&str> = r.skipped.iter().map(|s| s.reason.as_str()).collect();
        assert_eq!(
            reasons,
            [
                "only PDF, Word, data files and pictures can be attached.",
                // No model reads pictures yet: refused, never attached to go unread.
                "this model can't read pictures. Choose a model that can, or attach a document.",
            ]
        );
        let root = st.chat_files_root().unwrap();
        assert_eq!(
            std::fs::read(file_path(root, &r.added[0])).unwrap(),
            b"a,b\n1,2\n"
        );
        assert!(has_data_files(&st.db().unwrap(), conv.id));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A one-page PDF drawing `text` in Helvetica (`None`: a page with no text, like a scan).
    pub(crate) fn pdf(text: Option<&str>) -> Vec<u8> {
        let content = match text {
            Some(t) => format!("BT /F1 12 Tf 72 720 Td ({t}) Tj ET"),
            None => "0 0 10 10 re f".to_string(),
        };
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_string(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R /Resources << /Font << /F1 3 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
        for o in &offsets {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
        );
        out
    }

    #[test]
    fn a_document_is_attached_with_its_text_and_the_others_are_refused_by_name() {
        let (st, dir) = state();
        let c = st.create_conversation().unwrap();
        let sentence = "The launch is on the fourteenth of May in Berlin";
        let out = add(
            &st,
            c.id,
            &[
                src(&dir, "plan.pdf", &pdf(Some(sentence))),
                src(&dir, "scan.pdf", &pdf(None)),
                src(&dir, "broken.pdf", b"%PDF-1.4 nothing here"),
                src(&dir, "old.DOC", b"\xD0\xCF\x11\xE0"),
                src(&dir, "broken.docx", b"not a zip"),
            ],
        )
        .unwrap();
        assert_eq!(out.added.len(), 1);
        assert_eq!(out.added[0].name, "plan.pdf");
        assert_eq!(out.added[0].media_type, "application/pdf");
        let reasons: Vec<(&str, &str)> = out
            .skipped
            .iter()
            .map(|s| (s.name.as_str(), s.reason.as_str()))
            .collect();
        assert_eq!(
            reasons,
            vec![
                (
                    "scan.pdf",
                    "there is no text in it. It looks scanned, and images of text can't be read yet."
                ),
                (
                    "broken.pdf",
                    "it can't be read (it's damaged or isn't a PDF)."
                ),
                (
                    "old.DOC",
                    "old Word files (.doc) can't be read. Save it as .docx and attach that."
                ),
                (
                    "broken.docx",
                    "it can't be read (it's damaged or isn't a Word file)."
                ),
            ]
        );
        // The text is kept next to the copy and read back for the chat.
        let docs = document_texts(&st, &st.db().unwrap(), c.id).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].name, "plan.pdf");
        assert!(docs[0].text.starts_with("[page 1]\n"), "{}", docs[0].text);
        assert!(docs[0].text.contains(sentence), "{}", docs[0].text);
        // A document isn't a data file: the data tools aren't offered for it.
        assert!(!has_data_files(&st.db().unwrap(), c.id));
        // Nothing is left behind for the refused ones: the copy and the text of one file.
        let root = st.chat_files_root().unwrap();
        assert_eq!(std::fs::read_dir(chat_dir(root, c.id)).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_document_counts_as_outside_content_the_chat_read_for_good() {
        let (st, dir) = state();
        let exec = st.executor.clone().expect("the app has an executor");
        let c = st.create_conversation().unwrap();
        let reads = |id: Id| exec.gate().reads(&format!("conv:{id}"));
        add(&st, c.id, &[src(&dir, "sales.csv", b"a,b\n1,2\n")]).unwrap();
        assert!(reads(c.id).is_empty(), "a table is the person's own data");
        let f = add(
            &st,
            c.id,
            &[src(
                &dir,
                "plan.pdf",
                &pdf(Some("A sentence with more than twenty letters")),
            )],
        )
        .unwrap()
        .added
        .remove(0);
        let r = reads(c.id);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].kind, dn_tools::ReadKind::Document);
        assert_eq!(r[0].name, "plan.pdf");
        remove(&st, c.id, f.id).unwrap().unwrap();
        assert_eq!(
            reads(c.id).len(),
            1,
            "removed: its text is still in the chat"
        );
        // Kept across a restart: the record is in the ledger, not only in memory.
        exec.gate().forget_all_reads();
        exec.load_reads(&format!("conv:{}", c.id)).unwrap();
        assert_eq!(reads(c.id)[0].kind, dn_tools::ReadKind::Document);
        // Not another chat.
        let other = st.create_conversation().unwrap();
        assert!(reads(other.id).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn removing_a_document_takes_its_text_with_it_after_the_undo_window() {
        let (st, dir) = state();
        let c = st.create_conversation().unwrap();
        let f = add(
            &st,
            c.id,
            &[src(
                &dir,
                "plan.pdf",
                &pdf(Some("A sentence with more than twenty letters")),
            )],
        )
        .unwrap()
        .added
        .remove(0);
        let root = st.chat_files_root().unwrap().to_path_buf();
        assert!(text_path(&root, &f).is_file());
        remove(&st, c.id, f.id).unwrap().unwrap();
        // Removed: the next question doesn't read it, but Undo still can bring it back.
        assert!(
            document_texts(&st, &st.db().unwrap(), c.id)
                .unwrap()
                .is_empty()
        );
        expire_removed(&st.db().unwrap(), &root, dn_store::now_ms() + UNDO_MS + 1).unwrap();
        assert!(!text_path(&root, &f).exists() && !file_path(&root, &f).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_sweep_lists_chat_folders_only_and_skips_a_row_it_cannot_read() {
        let (st, dir) = state();
        let root = st.chat_files_root().unwrap().to_path_buf();
        let by_folder = Id::new();
        std::fs::create_dir_all(root.join(by_folder.to_string())).unwrap();
        // A plain file named like a chat is not a chat's folder; a row with a bad id is skipped.
        let by_file = Id::new();
        std::fs::write(root.join(by_file.to_string()), b"x").unwrap();
        let db = st.db().unwrap();
        db.execute(
            "INSERT INTO app_chat_files (id, conversation_id, name, media_type, size, sha256, created_at)
             VALUES ('f', 'not-an-id', 'a.csv', 'text/csv', 1, 'x', 0)",
            [],
        )
        .unwrap();
        let ids = conversation_ids(&db, Some(&root)).unwrap();
        assert_eq!(ids, vec![by_folder]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nothing_is_attached_to_an_incognito_chat() {
        let (st, dir) = state();
        let conv = st.create_conversation_with(None, true).unwrap();
        let csv = src(&dir, "sales.csv", b"a,b\n1,2\n");
        let e = add(&st, conv.id, &[csv]).unwrap_err();
        assert_eq!(e.code, "incognito");
        assert_eq!(e.message, "Files can't be attached in an incognito chat.");
        assert!(list(&st.db().unwrap(), conv.id).unwrap().is_empty());
        let copies = chat_dir(st.chat_files_root().unwrap(), conv.id);
        assert!(!copies.exists(), "no copy is written");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_go_with_their_chat_and_with_delete_all() {
        let (st, dir) = state();
        let (a, b) = (
            st.create_conversation().unwrap(),
            st.create_conversation().unwrap(),
        );
        let csv = src(&dir, "x.csv", b"a\n1\n");
        let fa = add(&st, a.id, std::slice::from_ref(&csv))
            .unwrap()
            .added
            .remove(0);
        let fb = add(&st, b.id, &[csv]).unwrap().added.remove(0);
        let root = st.chat_files_root().unwrap().to_path_buf();
        // Removing one file: hidden at once, the copy kept for Undo, deleted after.
        let r = remove(&st, a.id, fa.id).unwrap().unwrap();
        assert!(list(&st.db().unwrap(), a.id).unwrap().is_empty());
        assert!(file_path(&root, &fa).exists(), "kept for Undo");
        expire_removed(&st.db().unwrap(), &root, r.undo_until + 1).unwrap();
        assert!(!file_path(&root, &fa).exists());
        assert!(remove(&st, a.id, fa.id).unwrap().is_none(), "already gone");
        // Another chat's file can't be removed through this chat.
        assert!(remove(&st, a.id, fb.id).unwrap().is_none());
        // Purging chat b deletes its rows and folder.
        forget_chat(&st.db().unwrap(), Some(&root), b.id).unwrap();
        assert!(list(&st.db().unwrap(), b.id).unwrap().is_empty());
        assert!(!chat_dir(&root, b.id).exists());
        // Delete all.
        add(&st, a.id, &[src(&dir, "y.csv", b"a\n1\n")]).unwrap();
        delete_all(&st.db().unwrap(), Some(&root)).unwrap();
        assert!(list(&st.db().unwrap(), a.id).unwrap().is_empty());
        assert!(!root.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_second_file_with_the_same_name_is_refused() {
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let a = src(&dir, "Sales.csv", b"a\n1\n");
        add(&st, conv.id, &[a]).unwrap();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("sales.CSV"), b"a\n2\n").unwrap();
        let r = add(&st, conv.id, &[other.join("sales.CSV")]).unwrap();
        assert!(r.added.is_empty());
        assert!(r.skipped[0].reason.contains("already attached"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_chat_holds_at_most_twenty_files_and_a_gone_chat_none() {
        let (st, dir) = state();
        let conv = st.create_conversation().unwrap();
        let paths: Vec<PathBuf> = (0..MAX_FILES + 1)
            .map(|i| src(&dir, &format!("f{i}.csv"), b"a\n1\n"))
            .collect();
        let r = add(&st, conv.id, &paths).unwrap();
        assert_eq!(r.added.len() as u64, MAX_FILES);
        assert!(r.skipped[0].reason.contains("at most 20"));
        assert_eq!(
            add(&st, Id::new(), &paths[..1]).unwrap_err().code,
            "not_found"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn undo_brings_a_removed_file_back_and_a_running_answer_can_still_read_it() {
        let (st, dir) = state();
        let c = st.create_conversation().unwrap();
        let f = add(&st, c.id, &[src(&dir, "sales.csv", b"a,b\n1,2\n")])
            .unwrap()
            .added
            .remove(0);
        let r = remove(&st, c.id, f.id).unwrap().unwrap();
        assert_eq!(r.name, "sales.csv");
        let db = st.db().unwrap();
        let now = dn_store::now_ms();
        assert_eq!(
            readable(&db, c.id, now).unwrap().len(),
            1,
            "still readable during Undo"
        );
        assert!(readable(&db, c.id, r.undo_until + 1).unwrap().is_empty());
        drop(db);
        let back = restore(&st, c.id, f.id).unwrap();
        assert_eq!(back.id, f.id);
        assert_eq!(list(&st.db().unwrap(), c.id).unwrap().len(), 1);
        // After the Undo time, it can't come back, and its name is known as removed.
        let r = remove(&st, c.id, f.id).unwrap().unwrap();
        st.db()
            .unwrap()
            .execute(
                "UPDATE app_chat_files SET removed_at = ?1 WHERE id = ?2",
                rusqlite::params![r.undo_until - 2 * UNDO_MS, f.id.to_string()],
            )
            .unwrap();
        assert!(restore(&st, c.id, f.id).is_err());
        assert_eq!(
            removed_names(&st.db().unwrap(), c.id).unwrap(),
            ["sales.csv"]
        );
        // A new file with the same name can be attached once the old one is removed, and it
        // comes first for the data tools, even while the old one is still in its Undo time.
        let new = add(&st, c.id, &[src(&dir, "sales.csv", b"x\n1\n")])
            .unwrap()
            .added
            .remove(0);
        st.db()
            .unwrap()
            .execute(
                "UPDATE app_chat_files SET removed_at = ?1 WHERE id = ?2",
                rusqlite::params![dn_store::now_ms(), f.id.to_string()],
            )
            .unwrap();
        let r = readable(&st.db().unwrap(), c.id, dn_store::now_ms()).unwrap();
        assert_eq!((r.len(), r[0].id), (2, new.id));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_doesnt_read_as_a_table_isnt_attached_and_reasons_follow_the_design() {
        let (st, dir) = state();
        let c = st.create_conversation().unwrap();
        let out = add(
            &st,
            c.id,
            &[
                src(&dir, "export.csv", b""),
                src(&dir, "broken.xlsx", b"not a workbook"),
                src(&dir, "notes.pages", b"PK"),
            ],
        )
        .unwrap();
        assert!(out.added.is_empty());
        let reasons: Vec<&str> = out.skipped.iter().map(|s| s.reason.as_str()).collect();
        assert_eq!(
            reasons[0],
            "it can't be read as a table (the file is empty)."
        );
        assert!(
            reasons[1].starts_with("it can't be read as a table ("),
            "{}",
            reasons[1]
        );
        assert_eq!(
            reasons[2],
            "only PDF, Word, data files and pictures can be attached."
        );
        // Nothing left behind for the refused files.
        let root = st.chat_files_root().unwrap();
        let left = std::fs::read_dir(chat_dir(root, c.id))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(left, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_picked_for_a_new_chat_with_a_model_that_cant_answer_create_nothing() {
        let (st, dir) = state();
        let e = add_to(
            &st,
            None,
            None,
            Some("local:removed"),
            &[src(&dir, "a.csv", b"x\n1\n")],
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(e.code, "model_unavailable");
        let db = st.db().unwrap();
        assert!(dn_store::chat::list_conversations(&db).unwrap().is_empty());
        let files: i64 = db
            .query_row("SELECT COUNT(*) FROM app_chat_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(files, 0);
        let copies = std::fs::read_dir(st.chat_files_root().unwrap())
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(copies, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_picker_does_not_open_for_a_new_chat_whose_model_cant_answer() {
        let (st, dir) = state();
        let opened = std::cell::Cell::new(false);
        let e = pick_and_add(
            &st,
            None,
            None,
            Some("local:removed"),
            || {
                opened.set(true);
                None
            },
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(e.code, "model_unavailable");
        assert!(!opened.get());
        // Nor for a chat that isn't there.
        let e = pick_and_add(
            &st,
            Some(Id::new()),
            None,
            None,
            || {
                opened.set(true);
                None
            },
            &|_| {},
        )
        .unwrap_err();
        assert_eq!(e.code, "not_found");
        assert!(!opened.get());
        // Without a model it opens, and a cancel creates nothing.
        let out = pick_and_add(
            &st,
            None,
            None,
            None,
            || {
                opened.set(true);
                None
            },
            &|_| {},
        )
        .unwrap();
        assert!(opened.get() && out.cancelled);
        assert!(
            dn_store::chat::list_conversations(&st.db().unwrap())
                .unwrap()
                .is_empty()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn files_picked_in_a_new_chat_create_it_in_its_project() {
        let (st, dir) = state();
        let p = dn_store::project::create_project(&st.db().unwrap(), "Trips").unwrap();
        let out = add_to(
            &st,
            None,
            Some(p.id),
            None,
            &[src(&dir, "a.csv", b"x\n1\n")],
            &|_| {},
        )
        .unwrap();
        let c = out.conversation_id.unwrap();
        assert_eq!(out.added.len(), 1);
        let conv = dn_store::chat::get_conversation(&st.db().unwrap(), c).unwrap();
        assert_eq!(conv.project_id, Some(p.id));
        // An unknown (or deleted) project is refused, and no chat is left behind.
        let before = dn_store::chat::list_conversations(&st.db().unwrap())
            .unwrap()
            .len();
        assert!(
            add_to(
                &st,
                None,
                Some(Id::new()),
                None,
                &[src(&dir, "c.csv", b"x\n1\n")],
                &|_| {}
            )
            .is_err()
        );
        assert_eq!(
            dn_store::chat::list_conversations(&st.db().unwrap())
                .unwrap()
                .len(),
            before
        );
        // An existing chat is used as given.
        let again = add_to(
            &st,
            Some(c),
            None,
            None,
            &[src(&dir, "b.csv", b"x\n1\n")],
            &|_| {},
        )
        .unwrap();
        assert_eq!(again.conversation_id, Some(c));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_ui_hears_which_files_are_being_added_and_which_copies_are_missing() {
        let (st, dir) = state();
        let c = st.create_conversation().unwrap();
        let heard = std::cell::RefCell::new(Vec::new());
        let out = add_to(
            &st,
            Some(c.id),
            None,
            None,
            &[
                src(&dir, "a.csv", b"x\n1\n"),
                src(&dir, "b.csv", b"y\n2\n"),
                src(&dir, "notes.png", b"%PDF"),
                src(&dir, "empty.csv", b""),
            ],
            &|a| heard.borrow_mut().push(a),
        )
        .unwrap();
        let h = heard.into_inner();
        let h: Vec<(String, FileState)> = h.into_iter().map(|p| (p.name, p.state)).collect();
        let n = |s: &str| s.to_string();
        assert_eq!(
            h,
            [
                (n("a.csv"), FileState::Copying),
                (n("a.csv"), FileState::Attached),
                (n("b.csv"), FileState::Copying),
                (n("b.csv"), FileState::Attached),
                (n("empty.csv"), FileState::Copying),
                (n("empty.csv"), FileState::Skipped),
            ],
            "notes.png is refused by type before copying, so it sends no progress"
        );
        let root = st.chat_files_root().unwrap().to_path_buf();
        std::fs::remove_file(file_path(&root, &out.added[0])).unwrap();
        let files = list_for_ui(&st, c.id).unwrap();
        assert_eq!(
            files.iter().map(|f| f.missing).collect::<Vec<_>>(),
            [true, false]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sent_picture_is_read_by_its_id_and_nothing_outside_the_chat_folder_is() {
        use dn_providers::ImageSource as _;
        let (st, dir) = state();
        let root = st.chat_files_root().unwrap().to_path_buf();
        let conv = st.create_conversation().unwrap();
        let png = b"\x89PNG\r\n\x1a\n";
        let save = |name: &str, saved_as: &str, bytes: &[u8]| {
            let id = Id::new();
            std::fs::create_dir_all(chat_dir(&root, conv.id)).unwrap();
            std::fs::write(chat_dir(&root, conv.id).join(id.to_string()), bytes).unwrap();
            st.db()
                .unwrap()
                .execute(
                    "INSERT INTO app_chat_files (id, conversation_id, name, media_type, size, sha256, created_at)
                     VALUES (?1, ?2, ?3, ?4, 8, 'x', 0)",
                    params![id.to_string(), conv.id.to_string(), name, saved_as],
                )
                .unwrap();
            id.to_string()
        };
        let pictures = Pictures(std::sync::Arc::downgrade(&st));
        let said = |r: Result<dn_providers::Picture, dn_core::CoreError>| match r {
            Err(dn_core::CoreError::ModelUnavailable { user_message, .. }) => user_message,
            other => panic!("not refused: {other:?}"),
        };
        let kitchen = save("kitchen.png", "image/png", png);
        assert_eq!(
            pictures.read(&kitchen).unwrap(),
            dn_providers::Picture {
                name: "kitchen.png".into(),
                mime_type: "image/png".into(),
                base64: "iVBORw0KGgo=".into(),
            }
        );
        // Not an id, an id with no row, a row whose copy is gone: each a clear error.
        for bad in ["../../db.sqlite3".to_string(), Id::new().to_string()] {
            assert!(
                said(pictures.read(&bad))
                    .starts_with("A picture in this chat can't be read any more."),
                "{bad}"
            );
        }
        // The type comes from the bytes and must match the type it was saved as.
        let svg = save(
            "logo.png",
            "image/png",
            b"<svg xmlns='http://www.w3.org/2000/svg'/>",
        );
        let jpeg_as_png = save("photo.png", "image/png", &[0xFF, 0xD8, 0xFF, 0xE0]);
        for wrong in [svg, jpeg_as_png] {
            assert!(
                said(pictures.read(&wrong))
                    .ends_with("isn't a JPEG, PNG, GIF or WebP picture, so it can't be sent.")
            );
        }
        // Too large is refused by its size, before the copy is read, and names the picture.
        let mut huge = png.to_vec();
        huge.resize(dn_providers::MAX_PICTURE_BYTES as usize + 1, 0);
        let huge = save("huge.png", "image/png", &huge);
        assert_eq!(
            said(pictures.read(&huge)),
            "“huge.png” is too large to send (the most is 3.75 MB a picture)."
        );
        std::fs::remove_file(chat_dir(&root, conv.id).join(&kitchen)).unwrap();
        assert!(
            said(pictures.read(&kitchen))
                .starts_with("A picture in this chat can't be read any more.")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A skipped file carries a code only for a refusal the window words itself (#2079).
    #[test]
    fn a_skipped_file_without_a_code_sends_none() {
        let skipped = |code| {
            serde_json::to_value(SkippedFile {
                name: "a.png".into(),
                reason: "why".into(),
                code,
            })
            .unwrap()
        };
        assert_eq!(
            skipped(None),
            serde_json::json!({ "name": "a.png", "reason": "why" })
        );
        assert_eq!(
            skipped(Some("picture_too_large"))["code"],
            "picture_too_large"
        );
    }

    #[test]
    fn a_kept_picture_must_fit_what_a_model_can_be_sent() {
        assert!(fits_a_request(dn_providers::MAX_PICTURE_BYTES).is_ok());
        assert_eq!(
            fits_a_request(dn_providers::MAX_PICTURE_BYTES + 1).unwrap_err(),
            Refused {
                reason: "even made smaller, it's over 3.75 MB, the most a model can be sent."
                    .into(),
                code: Some("picture_too_large"),
            }
        );
    }
}
