//! SQLite store for artifacts (ADR-0004). Versions are append-only: every change, including a
//! rollback, inserts a new version; nothing is ever updated in place.

use crate::error::{ArtifactError, Result};
use crate::files::check_files;
use dn_core::Id;
use dn_core::artifact::{
    Artifact, ArtifactCapability, ArtifactFile, ArtifactOp, ArtifactType, ArtifactVersion, Author,
    FileBody,
};
use dn_core::origin::{OriginId, Origins, Removal, Stamp};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

/// Schema migrations for this crate, in order. `dn-store` runs them; each entry is one step.
pub fn migrations() -> &'static [&'static str] {
    &[
        r#"
CREATE TABLE artifact_artifacts (
    id              TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL,
    -- JSON of dn_core::artifact::ArtifactType, e.g. {"kind":"code","language":"rust"}
    artifact_type   TEXT NOT NULL,
    title           TEXT NOT NULL,
    -- Unused since the fenced text format was removed (ADR-0004 amendment); always NULL.
    -- Kept so existing databases need no migration.
    alias           TEXT,
    created_at      TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);
CREATE INDEX artifact_artifacts_by_conversation
    ON artifact_artifacts (conversation_id, created_at);
CREATE UNIQUE INDEX artifact_artifacts_alias
    ON artifact_artifacts (conversation_id, alias) WHERE alias IS NOT NULL;

CREATE TABLE artifact_versions (
    artifact_id TEXT NOT NULL REFERENCES artifact_artifacts (id) ON DELETE CASCADE,
    n           INTEGER NOT NULL CHECK (n >= 1),
    content     TEXT NOT NULL,
    author      TEXT NOT NULL CHECK (author IN ('model', 'user')),
    parent_n    INTEGER CHECK (parent_n IS NULL OR parent_n < n),
    message_id  TEXT,
    created_at  TEXT NOT NULL,
    PRIMARY KEY (artifact_id, n)
) WITHOUT ROWID;

CREATE TRIGGER artifact_versions_append_only
BEFORE UPDATE ON artifact_versions
BEGIN
    SELECT RAISE(ABORT, 'artifact_versions is append-only');
END;

-- Versions can only go away together with their artifact (ON DELETE CASCADE runs after the
-- parent row is gone, so the WHEN clause lets it through).
CREATE TRIGGER artifact_versions_no_delete
BEFORE DELETE ON artifact_versions
WHEN EXISTS (SELECT 1 FROM artifact_artifacts WHERE id = OLD.artifact_id)
BEGIN
    SELECT RAISE(ABORT, 'artifact_versions is append-only; delete the artifact instead');
END;
"#,
        // ADR-0022: where tool or add-on content in a version (or a generated title) came
        // from, and the one update a version may get: its content replaced by a removal
        // marker, once, when that origin's data is removed. The markers are
        // dn_core::origin::MARKER_EXPIRED and MARKER_REVOKED (a test checks they match).
        r#"
ALTER TABLE artifact_versions ADD COLUMN origins TEXT;
ALTER TABLE artifact_versions ADD COLUMN redacted_at TEXT;
ALTER TABLE artifact_artifacts ADD COLUMN title_origins TEXT;
CREATE INDEX artifact_versions_tagged ON artifact_versions (artifact_id, n) WHERE origins IS NOT NULL;
CREATE INDEX artifact_artifacts_title_tagged ON artifact_artifacts (id) WHERE title_origins IS NOT NULL;

DROP TRIGGER artifact_versions_append_only;
CREATE TRIGGER artifact_versions_append_only
BEFORE UPDATE ON artifact_versions
WHEN NOT (
    OLD.redacted_at IS NULL
    AND NEW.redacted_at IS NOT NULL
    AND NEW.content IN (
        'Removed: this came from a connected service and is kept for 30 days.',
        'Removed: the service this came from was disconnected.'
    )
    AND NEW.origins IS NULL
    AND NEW.artifact_id IS OLD.artifact_id
    AND NEW.n IS OLD.n
    AND NEW.author IS OLD.author
    AND NEW.parent_n IS OLD.parent_n
    AND NEW.message_id IS OLD.message_id
    AND NEW.created_at IS OLD.created_at
)
BEGIN
    SELECT RAISE(ABORT, 'artifact_versions is append-only');
END;
"#,
        // ADR-0024 §2: a multi-file version's files (JSON of Vec<dn_core::artifact::ArtifactFile>);
        // NULL for single-file versions, existing rows included. A redaction clears them with
        // the content.
        r#"
ALTER TABLE artifact_versions ADD COLUMN files TEXT;

DROP TRIGGER artifact_versions_append_only;
CREATE TRIGGER artifact_versions_append_only
BEFORE UPDATE ON artifact_versions
WHEN NOT (
    OLD.redacted_at IS NULL
    AND NEW.redacted_at IS NOT NULL
    AND NEW.content IN (
        'Removed: this came from a connected service and is kept for 30 days.',
        'Removed: the service this came from was disconnected.'
    )
    AND NEW.origins IS NULL
    AND NEW.files IS NULL
    AND NEW.artifact_id IS OLD.artifact_id
    AND NEW.n IS OLD.n
    AND NEW.author IS OLD.author
    AND NEW.parent_n IS OLD.parent_n
    AND NEW.message_id IS OLD.message_id
    AND NEW.created_at IS OLD.created_at
)
BEGIN
    SELECT RAISE(ABORT, 'artifact_versions is append-only');
END;
"#,
        // ADR-0024 §4: what a version asks to do (JSON of Vec<ArtifactCapability>, NULL for
        // nothing), the person's answer per artifact and item, and each artifact's own
        // key-value storage. A stored value carries the origins of the version that wrote it
        // (ADR-0022), and a removal deletes it, key and all. Both go with their artifact.
        r#"
ALTER TABLE artifact_versions ADD COLUMN capabilities TEXT;

DROP TRIGGER artifact_versions_append_only;
CREATE TRIGGER artifact_versions_append_only
BEFORE UPDATE ON artifact_versions
WHEN NOT (
    OLD.redacted_at IS NULL
    AND NEW.redacted_at IS NOT NULL
    AND NEW.content IN (
        'Removed: this came from a connected service and is kept for 30 days.',
        'Removed: the service this came from was disconnected.'
    )
    AND NEW.origins IS NULL
    AND NEW.files IS NULL
    AND NEW.capabilities IS OLD.capabilities
    AND NEW.artifact_id IS OLD.artifact_id
    AND NEW.n IS OLD.n
    AND NEW.author IS OLD.author
    AND NEW.parent_n IS OLD.parent_n
    AND NEW.message_id IS OLD.message_id
    AND NEW.created_at IS OLD.created_at
)
BEGIN
    SELECT RAISE(ABORT, 'artifact_versions is append-only');
END;

CREATE TABLE artifact_grants (
    artifact_id TEXT NOT NULL REFERENCES artifact_artifacts (id) ON DELETE CASCADE,
    capability  TEXT NOT NULL,
    allowed     INTEGER NOT NULL CHECK (allowed IN (0, 1)),
    decided_at  TEXT NOT NULL,
    PRIMARY KEY (artifact_id, capability)
) WITHOUT ROWID;

CREATE TABLE artifact_storage (
    artifact_id TEXT NOT NULL REFERENCES artifact_artifacts (id) ON DELETE CASCADE,
    key         TEXT NOT NULL,
    value       TEXT NOT NULL,
    origins     TEXT,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (artifact_id, key)
) WITHOUT ROWID;
CREATE INDEX artifact_storage_tagged ON artifact_storage (artifact_id) WHERE origins IS NOT NULL;
"#,
        // ADR-0024 §4 with ADR-0022: an artifact's storage as a whole. `origins` is every origin
        // its storage has held, kept when the values that carried it are deleted or rewritten,
        // so code that reads tagged data, deletes it and writes it back can't drop the tag; only
        // a removal of that origin or Clear storage takes it out. `epoch` goes up on both, and
        // a render opened before can't read or write any more.
        r#"
CREATE TABLE artifact_storage_state (
    artifact_id TEXT PRIMARY KEY NOT NULL REFERENCES artifact_artifacts (id) ON DELETE CASCADE,
    origins     TEXT,
    epoch       INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
-- What storage already holds: each origin at its oldest stamp.
INSERT INTO artifact_storage_state (artifact_id, origins)
SELECT artifact_id, json_group_object(origin, json_object('generation', g, 'first_at_ms', f))
FROM (
    SELECT s.artifact_id, j.key AS origin,
           MIN(json_extract(j.value, '$.generation')) AS g,
           MIN(json_extract(j.value, '$.first_at_ms')) AS f
    FROM artifact_storage s, json_each(s.origins) j
    WHERE s.origins IS NOT NULL
    GROUP BY s.artifact_id, j.key
)
GROUP BY artifact_id;
"#,
        // ADR-0024 §4.2: what an artifact's model calls used on a local day, for its daily budget.
        r#"
CREATE TABLE artifact_model_use (
    artifact_id TEXT NOT NULL REFERENCES artifact_artifacts (id) ON DELETE CASCADE,
    day         INTEGER NOT NULL,
    calls       INTEGER NOT NULL,
    tokens      INTEGER NOT NULL,
    PRIMARY KEY (artifact_id, day)
) WITHOUT ROWID;
"#,
        // ADR-0024 §4: a version the model wrote pauses the model grant (it is kept, not
        // deleted) until the person answers "Keep its permissions?".
        r#"
ALTER TABLE artifact_grants ADD COLUMN paused INTEGER NOT NULL DEFAULT 0 CHECK (paused IN (0, 1));
"#,
        // ADR-0024 Amendment A: the checked, re-encoded images of typed documents.
        crate::assets::MIGRATION,
        // ADR-0024 Amendment E: the sites an artifact may reach.
        crate::sites::MIGRATION,
        // ADR-0040: the design (a DESIGN.md) a version was built from, NULL for none, and the
        // person's saved design choices per artifact. A redaction clears the design with the
        // content. The overrides are mutable (the person changes them; no version is made).
        r#"
ALTER TABLE artifact_versions ADD COLUMN design TEXT;

DROP TRIGGER artifact_versions_append_only;
CREATE TRIGGER artifact_versions_append_only
BEFORE UPDATE ON artifact_versions
WHEN NOT (
    OLD.redacted_at IS NULL
    AND NEW.redacted_at IS NOT NULL
    AND NEW.content IN (
        'Removed: this came from a connected service and is kept for 30 days.',
        'Removed: the service this came from was disconnected.'
    )
    AND NEW.origins IS NULL
    AND NEW.files IS NULL
    AND NEW.design IS NULL
    AND NEW.capabilities IS OLD.capabilities
    AND NEW.artifact_id IS OLD.artifact_id
    AND NEW.n IS OLD.n
    AND NEW.author IS OLD.author
    AND NEW.parent_n IS OLD.parent_n
    AND NEW.message_id IS OLD.message_id
    AND NEW.created_at IS OLD.created_at
)
BEGIN
    SELECT RAISE(ABORT, 'artifact_versions is append-only');
END;

CREATE TABLE artifact_design_overrides (
    artifact_id TEXT PRIMARY KEY NOT NULL REFERENCES artifact_artifacts (id) ON DELETE CASCADE,
    overrides   TEXT NOT NULL,
    updated_at  TEXT NOT NULL
) WITHOUT ROWID;
"#,
        // The library page: "Delete" hides an artifact for the Undo period; the start of
        // the next session removes it for good.
        r#"
ALTER TABLE artifact_artifacts ADD COLUMN deleted_at TEXT;
"#,
        // ADR-0024 §5 (Install as app): the apps a person installed. An app is a pinned
        // version of an artifact; it has no foreign key, because deleting the artifact can
        // leave the app in place (`purge_removed` skips an artifact that has a live app).
        // `removed_at` is set by Remove; the row stays until the Undo window has passed.
        r#"
CREATE TABLE artifact_app_installed (
    id           TEXT PRIMARY KEY NOT NULL,
    artifact_id  TEXT NOT NULL,
    version_n    INTEGER NOT NULL CHECK (version_n >= 1),
    name         TEXT NOT NULL,
    tile         TEXT NOT NULL,
    installed_at INTEGER NOT NULL,
    -- Where the shortcut was written, or NULL when it has none.
    shortcut     TEXT,
    removed_at   INTEGER
);
-- One live app per artifact, enforced here and not only by the caller.
CREATE UNIQUE INDEX artifact_app_installed_artifact ON artifact_app_installed (artifact_id) WHERE removed_at IS NULL;
"#,
    ]
}

/// The name an artifact is shown under when its generated title is removed (ADR-0022).
pub fn type_name(t: &ArtifactType) -> &'static str {
    match t {
        ArtifactType::Html => "Web page",
        ArtifactType::React => "App",
        ArtifactType::Svg => "Image",
        ArtifactType::Mermaid => "Diagram",
        ArtifactType::Markdown => "Document",
        ArtifactType::Code { .. } => "Code",
        ArtifactType::Doc => "Document",
        ArtifactType::Slides => "Slides",
        ArtifactType::Sheet => "Sheet",
    }
}

/// Largest artifact content, `new_str` or tool argument accepted (bytes).
pub const MAX_CONTENT_BYTES: usize = 2 * 1024 * 1024;
/// Longest title accepted (characters).
pub const MAX_TITLE_CHARS: usize = 200;
/// Artifacts one conversation may hold (a runaway model can't fill the disk).
pub const MAX_ARTIFACTS_PER_CONVERSATION: usize = 100;
/// Versions one artifact may have, including restores.
pub const MAX_VERSIONS_PER_ARTIFACT: u32 = 200;

pub(crate) fn check_content(what: &'static str, s: &str) -> Result<()> {
    if s.len() > MAX_CONTENT_BYTES {
        return Err(ArtifactError::TooLarge {
            what,
            max: MAX_CONTENT_BYTES,
            actual: s.len(),
        });
    }
    Ok(())
}

/// The browser storage APIs an artifact's sandbox does not give it (it has no
/// `allow-same-origin`): a page that uses one fails on its first call.
const BROWSER_STORAGE: [&str; 4] = [
    "localStorage",
    "sessionStorage",
    "indexedDB",
    "document.cookie",
];

/// Refuse model-written page code that names a browser storage API. This is a text search, not a
/// parse: the name inside a string or a comment is refused too. That is on purpose. A page that
/// names one of these almost always uses it, a parser would add a dependency to catch the rare
/// page that only mentions it, and a refused call costs one retry with a message that says what
/// to write instead. The name must stand alone (`mylocalStorage` is not `localStorage`). This is
/// guidance, not the boundary: the sandbox still blocks a page that hides the name.
/// An update checks the text it adds (`new_str`), not the joined result, and the check follows the
/// artifact's type, so a note file in a multi-file page that names one is refused too.
pub(crate) fn check_no_browser_storage(ty: &ArtifactType, text: &str) -> Result<()> {
    if !matches!(
        ty,
        ArtifactType::Html | ArtifactType::React | ArtifactType::Svg
    ) {
        return Ok(());
    }
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    for api in BROWSER_STORAGE {
        let mut from = 0;
        while let Some(i) = text[from..].find(api) {
            let at = from + i;
            let before = text[..at].chars().next_back();
            let after = text[at + api.len()..].chars().next();
            if !before.is_some_and(ident) && !after.is_some_and(ident) {
                return Err(ArtifactError::BrowserStorage { api });
            }
            from = at + api.len();
        }
    }
    Ok(())
}

/// Refuse `capabilities` on an artifact that runs no code: the pane would ask the person for
/// something nothing could use. A document has its own message. Model writes only.
pub(crate) fn check_capabilities_run(ty: &ArtifactType, caps: &[ArtifactCapability]) -> Result<()> {
    let runs_code = matches!(ty, ArtifactType::Html | ArtifactType::React);
    if !caps.is_empty() && !runs_code && !is_typed(ty) {
        return Err(ArtifactError::CapabilitiesNeedCode);
    }
    Ok(())
}

/// Refuse a markdown artifact whose whole text is one JSON object: that is a structured
/// document written into the wrong type, and it would be shown as raw JSON. Model writes only.
pub(crate) fn check_markdown_is_not_json(ty: &ArtifactType, text: &str) -> Result<()> {
    if *ty != ArtifactType::Markdown {
        return Ok(());
    }
    let t = text.trim();
    if t.starts_with('{')
        && matches!(serde_json::from_str::<serde_json::Value>(t), Ok(v) if v.is_object())
    {
        return Err(ArtifactError::InvalidDoc(
            "this markdown is a JSON object, which would be shown as raw text: write the \
             markdown itself (headings, lists, tables), or use type `doc` with a `doc` object \
             (see artifact_guide(\"artifact-doc\"))"
                .into(),
        ));
    }
    Ok(())
}

pub(crate) fn check_title(title: &str) -> Result<()> {
    let n = title.chars().count();
    if n > MAX_TITLE_CHARS {
        return Err(ArtifactError::TitleTooLong {
            max: MAX_TITLE_CHARS,
            actual: n,
        });
    }
    Ok(())
}

/// Artifacts are stored with `\n` line endings, so patches match regardless of how the model
/// or the user's editor wrote them.
pub(crate) fn normalise_newlines(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains('\r') {
        std::borrow::Cow::Owned(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

/// A diagram's content is the diagram itself. Models often wrap it in a Markdown fence
/// (```` ```mermaid … ``` ````, with any info text, or `~~~`), which the renderer then reads as
/// text and refuses. When the content opens with a fence line and closes with a fence line of
/// the same kind (at least as long), both are taken off and the rest is trimmed. Never one half:
/// a lone opener or closer is left for the renderer's error, which names the fix. It is a rule
/// about the input's shape at the write boundary, not a repair of a failure, and the model is told
/// exactly what was removed. Returns the cleaned text and the opener line that was removed.
pub(crate) fn strip_diagram_fence(s: &str) -> Option<(String, String)> {
    let t = s.trim();
    let lines: Vec<&str> = t.lines().collect();
    if lines.len() < 2 {
        return None;
    }
    let opener = lines[0].trim();
    let fence_char = opener.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let run = opener.chars().take_while(|c| *c == fence_char).count();
    if run < 3 {
        return None;
    }
    // A backtick fence's info text may not contain a backtick (so a one-line ```code``` is not one).
    if fence_char == '`' && opener[run..].contains('`') {
        return None;
    }
    let closer = lines[lines.len() - 1].trim();
    let closer_run = closer.chars().take_while(|c| *c == fence_char).count();
    if closer_run < run || closer_run != closer.len() {
        return None;
    }
    let body = lines[1..lines.len() - 1].join("\n");
    Some((body.trim().to_owned(), opener.to_owned()))
}

/// A diagram that begins with the fence's language word left in (`mermaid graph LR …`, or
/// `mermaid` on its own line). No Mermaid diagram starts with that word, so it is the leftover
/// of a fence, not part of the diagram. Returns the rest, or `None` when the content doesn't
/// start that way or nothing would be left.
pub(crate) fn strip_mermaid_word(s: &str) -> Option<String> {
    let t = s.trim_start();
    let word = t.split_whitespace().next()?;
    if !word.eq_ignore_ascii_case("mermaid") {
        return None;
    }
    let rest = t[word.len()..].trim();
    (!rest.is_empty()).then(|| rest.to_owned())
}

/// [`strip_diagram_fence`] for a diagram artifact; anything else passes through. Adds the note
/// for the model, saying what was removed.
fn unfence<'a>(
    artifact_type: &ArtifactType,
    content: std::borrow::Cow<'a, str>,
    notes: &mut Vec<String>,
) -> std::borrow::Cow<'a, str> {
    if *artifact_type != ArtifactType::Mermaid {
        return content;
    }
    let content = match strip_diagram_fence(&content) {
        Some((clean, opener)) => {
            let shown: String = opener.chars().take(24).collect();
            notes.push(format!(
                "The fence around the diagram (`{shown}` and its closing line) was removed: a \
                 diagram's content is the diagram only, starting with its type (for example \
                 `graph TD`), with no fences."
            ));
            std::borrow::Cow::Owned(clean)
        }
        None => content,
    };
    match strip_mermaid_word(&content) {
        Some(clean) => {
            notes.push(
                "The word `mermaid` at the start of the diagram was removed: a diagram's \
                 content starts with its type (for example `graph TD`)."
                    .to_owned(),
            );
            std::borrow::Cow::Owned(clean)
        }
        None => content,
    }
}

/// A write transaction that nests: `BEGIN IMMEDIATE` (takes the write lock up front, so two
/// writers can't both read `MAX(n)`) when the connection is in autocommit mode, otherwise a
/// savepoint inside the caller's transaction. Rolls back on drop unless committed.
pub(crate) struct WriteTx<'c> {
    pub(crate) conn: &'c Connection,
    savepoint: bool,
    done: bool,
}

impl<'c> WriteTx<'c> {
    pub(crate) fn begin(conn: &'c Connection) -> Result<Self> {
        let savepoint = !conn.is_autocommit();
        conn.execute_batch(if savepoint {
            "SAVEPOINT dn_artifact_write"
        } else {
            "BEGIN IMMEDIATE"
        })?;
        Ok(Self {
            conn,
            savepoint,
            done: false,
        })
    }

    /// On failure (e.g. `SQLITE_BUSY` at COMMIT) `done` stays false, so drop rolls back and the
    /// connection is never left inside a half-finished transaction.
    pub(crate) fn commit(mut self) -> Result<()> {
        self.conn.execute_batch(if self.savepoint {
            "RELEASE dn_artifact_write"
        } else {
            "COMMIT"
        })?;
        self.done = true;
        Ok(())
    }
}

impl Drop for WriteTx<'_> {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.conn.execute_batch(if self.savepoint {
                "ROLLBACK TO dn_artifact_write; RELEASE dn_artifact_write"
            } else {
                "ROLLBACK"
            });
        }
    }
}

/// Who made a change and in reply to which message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpContext {
    pub author: Author,
    pub message_id: Option<Id>,
    /// The origins of what the run read (ADR-0022): the version takes them, with the
    /// origins of the version it was made from. A person's edit adds none of its own.
    pub origins: Origins,
}

impl OpContext {
    pub fn model(message_id: Option<Id>) -> Self {
        Self {
            author: Author::Model,
            message_id,
            origins: Origins::new(),
        }
    }

    pub fn user() -> Self {
        Self {
            author: Author::User,
            message_id: None,
            origins: Origins::new(),
        }
    }

    /// The run read content with these origins.
    pub fn with_origins(mut self, origins: Origins) -> Self {
        self.origins = origins;
        self
    }
}

/// Lines around a saved edit, numbered as `artifact_view` numbers them: the lines now at
/// `first..first + count`, three before and three after, at most 40 lines and 2,500 characters.
fn changed_lines(text: &str, first: usize, count: usize, path: Option<&str>) -> String {
    const AROUND: usize = 3;
    const MAX_LINES: usize = 40;
    const MAX_CHARS: usize = 2_500;
    const LINE_CHARS: usize = 300;
    let from = first.saturating_sub(AROUND).max(1);
    let to = (first + count - 1 + AROUND).min(from + MAX_LINES - 1);
    let total = text.lines().count();
    let mut out = String::new();
    let mut last = from - 1;
    let mut cut = false;
    for (i, line) in text.lines().enumerate().skip(from - 1).take(to + 1 - from) {
        let mut shown: String = line.chars().take(LINE_CHARS).collect();
        if line.chars().count() > LINE_CHARS {
            shown.push('…');
            cut = true;
        }
        let row = format!("{}| {shown}\n", i + 1);
        if out.len() + row.len() > MAX_CHARS {
            cut = true;
            break;
        }
        out.push_str(&row);
        last = i + 1;
    }
    let more = if last < (first + count - 1 + AROUND).min(total) {
        "… (more lines changed than shown: use artifact_view for them)\n"
    } else {
        ""
    };
    let note = if cut && more.is_empty() {
        "(a line ending in … is cut here; the page has all of it)\n"
    } else {
        ""
    };
    let of = path.map_or(String::new(), |p| format!(" of `{p}`"));
    format!(
        "Lines {from}-{last}{of} now read (the numbers and `| ` are not part of the text):\n{out}{more}{note}"
    )
}

/// The lines `artifact_view` showed: of which version, of which file (none for the page), from
/// the first line to the last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewSpan {
    pub version: u32,
    pub path: Option<String>,
    pub first: usize,
    pub last: usize,
}

/// Result of a successful change: the artifact and the version just written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    pub artifact_id: Id,
    pub title: String,
    pub version: ArtifactVersion,
    /// What the host did with the call that the model should know (an argument it left out).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// For an update: the changed lines as they now read, numbered, with a few around them, so
    /// the model need not view the artifact again to check its edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<String>,
}

/// One row of [`ArtifactStore::list`] (no contents).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactSummary {
    pub id: Id,
    pub conversation_id: Id,
    pub artifact_type: ArtifactType,
    pub title: String,
    pub latest_n: u32,
    pub created_at: String,
    pub updated_at: String,
}

/// The most lines one `artifact_view` call shows, and the most characters.
pub const VIEW_MAX_LINES: usize = 200;
pub const VIEW_MAX_CHARS: usize = 12_000;

/// An artifact of at most this many lines may be rewritten whole; a larger one is changed with
/// `artifact_update` (ADR-0004 Amendment). A start value, not yet tuned by measurement; the
/// `fix-*` cases of `dn eval artifacts` are what should move it.
pub const REWRITE_SMALL_LINES: usize = 150;

/// Failed `artifact_update` calls on one artifact in a run after which a rewrite is allowed.
pub const REWRITE_AFTER_FAILED_UPDATES: u32 = 2;

/// Artifact store over a connection the app owns. Migrations must have run.
pub struct ArtifactStore<'c> {
    conn: &'c Connection,
}

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

impl<'c> ArtifactStore<'c> {
    pub fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    /// Apply a model operation inside `conversation_id`. Every write checks that the artifact
    /// belongs to the conversation; another conversation's artifact is [`ArtifactError::NotFound`].
    pub fn apply(&self, conversation_id: Id, op: &ArtifactOp, ctx: &OpContext) -> Result<Applied> {
        match op {
            ArtifactOp::Create {
                artifact_type,
                title,
                content,
                files,
                capabilities,
                design,
            } => self.create_with(
                conversation_id,
                artifact_type,
                title,
                content,
                files,
                capabilities,
                design.as_deref(),
                ctx,
            ),
            ArtifactOp::Update {
                id,
                path,
                old_str,
                new_str,
            } => self.update(conversation_id, *id, path.as_deref(), old_str, new_str, ctx),
            ArtifactOp::Rewrite {
                id,
                path,
                content,
                capabilities,
                design,
            } => self.rewrite_with(
                conversation_id,
                *id,
                path.as_deref(),
                content,
                capabilities.as_deref(),
                design.as_deref(),
                ctx,
            ),
        }
    }

    /// Create an artifact with version 1: `content`, or `files` for a multi-file one.
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        &self,
        conversation_id: Id,
        artifact_type: &ArtifactType,
        title: &str,
        content: &str,
        files: &[ArtifactFile],
        capabilities: &[ArtifactCapability],
        ctx: &OpContext,
    ) -> Result<Applied> {
        self.create_with(
            conversation_id,
            artifact_type,
            title,
            content,
            files,
            capabilities,
            None,
            ctx,
        )
    }

    /// [`Self::create`] with the artifact's `DESIGN.md` (ADR-0040), for a `html` or `react` one.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with(
        &self,
        conversation_id: Id,
        artifact_type: &ArtifactType,
        title: &str,
        content: &str,
        files: &[ArtifactFile],
        capabilities: &[ArtifactCapability],
        design: Option<&str>,
        ctx: &OpContext,
    ) -> Result<Applied> {
        check_design(artifact_type, design, ctx.author)?;
        check_title(title)?;
        check_content("content", content)?;
        let content = normalise_newlines(content);
        let files = normalise_files(files);
        let mut typed_notices: Vec<String> = Vec::new();
        // A Document is checked by the host, as written by whoever the write path says wrote it.
        let content = if is_typed(artifact_type) {
            if !files.is_empty() {
                return Err(ArtifactError::InvalidDoc(format!(
                    "{} is one `{}`, not `files`",
                    typed_noun(artifact_type),
                    typed_arg(artifact_type)
                )));
            }
            // A typed artifact has no code, so nothing it could ask the person for would do
            // anything.
            if !capabilities.is_empty() {
                return Err(ArtifactError::InvalidDoc(format!(
                    "{} takes no `capabilities`",
                    typed_noun(artifact_type)
                )));
            }
            // No picture is stored yet for a new artifact, so none can be named.
            let (json, notices) =
                checked_typed(self.conn, None, artifact_type, &content, ctx.author)?;
            typed_notices = notices;
            std::borrow::Cow::Owned(json)
        } else {
            content
        };
        let mut notes = typed_notices;
        let content = unfence(artifact_type, content, &mut notes);
        if !files.is_empty() {
            if !content.is_empty() {
                return Err(ArtifactError::InvalidFiles(
                    "give either `content` or `files`, not both".into(),
                ));
            }
            check_files(artifact_type, &files)?;
        }
        if ctx.author == Author::Model {
            check_capabilities_run(artifact_type, capabilities)?;
            check_markdown_is_not_json(artifact_type, &content)?;
            check_no_browser_storage(artifact_type, &content)?;
            for f in &files {
                if let FileBody::Text(t) = &f.body {
                    check_no_browser_storage(artifact_type, t)?;
                }
            }
        }
        let id = Id::new();
        let type_json = serde_json::to_string(artifact_type)
            .map_err(|e| ArtifactError::Corrupt(e.to_string()))?;
        let tx = WriteTx::begin(self.conn)?;
        let existing: i64 = tx.conn.query_row(
            "SELECT COUNT(*) FROM artifact_artifacts WHERE conversation_id = ?1 AND deleted_at IS NULL",
            [conversation_id.to_string()],
            |r| r.get(0),
        )?;
        if existing as usize >= MAX_ARTIFACTS_PER_CONVERSATION {
            return Err(ArtifactError::TooMany {
                what: "artifacts",
                max: MAX_ARTIFACTS_PER_CONVERSATION,
            });
        }
        tx.conn.execute(
            &format!(
                "INSERT INTO artifact_artifacts
                    (id, conversation_id, artifact_type, title, created_at, updated_at, title_origins)
                 VALUES (?1, ?2, ?3, ?4, {NOW}, {NOW}, ?5)"
            ),
            params![
                id.to_string(),
                conversation_id.to_string(),
                type_json,
                title,
                // A title the model wrote in a run that read tagged content is tagged too.
                (ctx.author == Author::Model)
                    .then(|| ctx.origins.to_json())
                    .flatten()
            ],
        )?;
        let version = insert_version(
            tx.conn,
            id,
            1,
            Body {
                content: &content,
                files: &files,
                capabilities: &normalise_capabilities(capabilities),
                design,
            },
            None,
            ctx,
            &Origins::new(),
        )?;
        tx.commit()?;
        Ok(Applied {
            artifact_id: id,
            title: title.to_owned(),
            version,
            notes,
            changed: None,
        })
    }

    /// Exact-match patch: `old_str` must occur exactly once in the latest version, or in its
    /// file `path` for a multi-file version (occurrences are counted overlapping, so `"aa"` in
    /// `"aaa"` is ambiguous).
    pub fn update(
        &self,
        conversation_id: Id,
        id: Id,
        path: Option<&str>,
        old_str: &str,
        new_str: &str,
        ctx: &OpContext,
    ) -> Result<Applied> {
        if old_str.is_empty() {
            return Err(ArtifactError::EmptyOldStr);
        }
        check_content("new_str", new_str)?;
        let ty = artifact_type_of(self.conn, id)?;
        if is_typed(&ty) {
            return Err(ArtifactError::InvalidDoc(format!(
                "{} can't be patched by text: give the whole `{}` to artifact_rewrite",
                typed_noun(&ty),
                typed_arg(&ty)
            )));
        }
        let old_str = normalise_newlines(old_str);
        let new_str = normalise_newlines(new_str);
        let tx = WriteTx::begin(self.conn)?;
        ensure_in_for_model(tx.conn, id, conversation_id)?;
        let latest = latest_version(tx.conn, id)?;
        let ty = artifact_type_of(tx.conn, id)?;
        let (target, mut notes) = Target::of(&latest, path, entry_name(&ty))?;
        if ctx.author == Author::Model {
            check_no_browser_storage(&ty, &new_str)?;
        }
        let text = target.text(&latest)?;
        if old_str == new_str {
            return Err(ArtifactError::NoChange);
        }
        let (start, end, new_str, how) = match crate::matching::find(text, &old_str, &new_str) {
            crate::matching::Found::None => {
                return Err(ArtifactError::NoMatch {
                    id,
                    n: latest.n,
                    near: crate::matching::nearest_lines(text, &old_str),
                });
            }
            crate::matching::Found::Many(count) => {
                return Err(ArtifactError::AmbiguousMatch {
                    id,
                    n: latest.n,
                    count,
                    near: crate::matching::nearest_lines(text, &old_str),
                });
            }
            crate::matching::Found::One {
                start,
                end,
                new_str,
                how,
            } => (start, end, new_str, how),
        };
        if let Some(why) = crate::matching::repeats_page(text, start, end, &new_str) {
            return Err(ArtifactError::RepeatsPage { id, why });
        }
        notes.extend(how.note().map(str::to_owned));
        let first_line = text[..start].matches('\n').count() + 1;
        let new_line_count = new_str.lines().count().max(1);
        let mut content = String::with_capacity(text.len() - (end - start) + new_str.len());
        content.push_str(&text[..start]);
        content.push_str(&new_str);
        content.push_str(&text[end..]);
        if content == text {
            return Err(ArtifactError::NoChange);
        }
        if ctx.author == Author::Model {
            check_markdown_is_not_json(&ty, &content)?;
        }
        let before_fence = content.clone();
        let content = unfence(&ty, std::borrow::Cow::Owned(content), &mut notes).into_owned();
        if ctx.author == Author::Model && is_entry(&ty, path) {
            crate::shape::check_page_shape(&ty, text, &content)?;
        }
        // A removed opening fence line moves every line number up by one.
        let first_line = if content != before_fence && before_fence.trim_start().starts_with("```")
        {
            first_line.saturating_sub(1).max(1)
        } else {
            first_line
        };
        let content_after = content.clone();
        let (content, files) = target.replace(&latest, content)?;
        let from = origins_of(tx.conn, id, latest.n)?;
        let version = insert_version(
            tx.conn,
            id,
            latest.n + 1,
            Body {
                content: &content,
                files: &files,
                capabilities: &latest.capabilities,
                design: latest.design.as_deref(),
            },
            Some(latest.n),
            ctx,
            &from,
        )?;
        let title = touch(tx.conn, id)?;
        tx.commit()?;
        Ok(Applied {
            artifact_id: id,
            title,
            version,
            notes,
            changed: Some(changed_lines(
                &content_after,
                first_line,
                new_line_count,
                target.file_name(),
            )),
        })
    }

    /// The app's repair of one page: lines `from..=to` of the latest version, which must read
    /// exactly `old_text`, become `new_text`; nothing else is touched, matched or normalised, so
    /// what is saved is the caller's own splice, byte for byte. Holds only while the latest
    /// version is still `base` (checked in the same write as the insert): a version that has
    /// moved is refused and nothing is written. Single-file pages only; a typed artifact is
    /// refused.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_lines_at(
        &self,
        base: u32,
        conversation_id: Id,
        id: Id,
        from: usize,
        to: usize,
        old_text: &str,
        new_text: &str,
        ctx: &OpContext,
        // Asked inside the write, with the origins of the version being repaired: an `Err` stops
        // it (a generation revoked while the repair ran is not saved).
        gate: &dyn Fn(&Origins) -> std::result::Result<(), String>,
    ) -> Result<Applied> {
        check_content("new_text", new_text)?;
        let tx = WriteTx::begin(self.conn)?;
        ensure_in_for_model(tx.conn, id, conversation_id)?;
        // A typed artifact is checked as a whole (ADR-0024 Amendment A): a splice of its lines
        // would skip the check, so it is refused, never stored or redone another way.
        let ty = artifact_type_of(tx.conn, id)?;
        if is_typed(&ty) {
            return Err(ArtifactError::InvalidDoc(format!(
                "{} can't be repaired by lines: give the whole `{}` to artifact_rewrite",
                typed_noun(&ty),
                typed_arg(&ty)
            )));
        }
        let latest = latest_version(tx.conn, id)?;
        if latest.n != base {
            return Err(ArtifactError::VersionMoved {
                id,
                base,
                latest: latest.n,
            });
        }
        let from_origins = origins_of(tx.conn, id, latest.n)?;
        gate(&from_origins).map_err(ArtifactError::Blocked)?;
        let (target, notes) = Target::of(&latest, None, entry_name(&ty))?;
        let text = target.text(&latest)?;
        let lines: Vec<&str> = text.split('\n').collect();
        if from == 0 || to < from || to > lines.len() || lines[from - 1..to].join("\n") != old_text
        {
            return Err(ArtifactError::RegionChanged { id, from, to });
        }
        if ctx.author == Author::Model {
            check_no_browser_storage(&ty, new_text)?;
        }
        let new_lines: Vec<&str> = if new_text.is_empty() {
            vec![]
        } else {
            new_text.split('\n').collect()
        };
        let content = [&lines[..from - 1], &new_lines[..], &lines[to..]]
            .concat()
            .join("\n");
        if content == text {
            return Err(ArtifactError::NoChange);
        }
        if ctx.author == Author::Model {
            check_markdown_is_not_json(&ty, &content)?;
        }
        let (content, files) = target.replace(&latest, content)?;
        let version = insert_version(
            tx.conn,
            id,
            latest.n + 1,
            Body {
                content: &content,
                files: &files,
                capabilities: &latest.capabilities,
                design: latest.design.as_deref(),
            },
            Some(latest.n),
            ctx,
            &from_origins,
        )?;
        let title = touch(tx.conn, id)?;
        tx.commit()?;
        Ok(Applied {
            artifact_id: id,
            title,
            version,
            notes,
            changed: None,
        })
    }

    /// Replace the whole content with a new version, or (multi-file, with `path`) one file's
    /// content, adding the file if it's new.
    pub fn rewrite(
        &self,
        conversation_id: Id,
        id: Id,
        path: Option<&str>,
        content: &str,
        capabilities: Option<&[ArtifactCapability]>,
        ctx: &OpContext,
    ) -> Result<Applied> {
        self.rewrite_with(conversation_id, id, path, content, capabilities, None, ctx)
    }

    /// [`Self::rewrite`] with a new `DESIGN.md` (ADR-0040); `None` keeps the previous version's.
    #[allow(clippy::too_many_arguments)]
    pub fn rewrite_with(
        &self,
        conversation_id: Id,
        id: Id,
        path: Option<&str>,
        content: &str,
        capabilities: Option<&[ArtifactCapability]>,
        design: Option<&str>,
        ctx: &OpContext,
    ) -> Result<Applied> {
        check_content("content", content)?;
        let content = normalise_newlines(content);
        let tx = WriteTx::begin(self.conn)?;
        ensure_in_for_model(tx.conn, id, conversation_id)?;
        let ty = artifact_type_of(tx.conn, id)?;
        check_design(&ty, design, ctx.author)?;
        let mut typed_notices: Vec<String> = Vec::new();
        let content = if is_typed(&ty) {
            if capabilities.is_some_and(|c| !c.is_empty()) {
                return Err(ArtifactError::InvalidDoc(format!(
                    "{} takes no `capabilities`",
                    typed_noun(&ty)
                )));
            }
            let (json, notices) = checked_typed(tx.conn, Some(id), &ty, &content, ctx.author)?;
            typed_notices = notices;
            std::borrow::Cow::Owned(json)
        } else {
            content
        };
        if ctx.author == Author::Model {
            check_capabilities_run(&ty, capabilities.unwrap_or_default())?;
            check_markdown_is_not_json(&ty, &content)?;
            check_no_browser_storage(&ty, &content)?;
        }
        let latest = latest_version(tx.conn, id)?;
        let latest_n = latest.n;
        let (target, mut notes) = Target::of(&latest, path, entry_name(&ty))?;
        notes.extend(typed_notices);
        let content = unfence(&ty, content, &mut notes);
        if ctx.author == Author::Model && is_entry(&ty, path) {
            crate::shape::check_page_shape(&ty, target.text(&latest)?, &content)?;
        }
        let (content, files) = target.replace(&latest, content.into_owned())?;
        // A rewrite is usually made from the version before it, so it keeps its origins.
        let from = origins_of(tx.conn, id, latest_n)?;
        let capabilities =
            capabilities.map_or_else(|| latest.capabilities.clone(), normalise_capabilities);
        let version = insert_version(
            tx.conn,
            id,
            latest_n + 1,
            Body {
                content: &content,
                files: &files,
                capabilities: &capabilities,
                design: design.or(latest.design.as_deref()),
            },
            Some(latest_n),
            ctx,
            &from,
        )?;
        let title = touch(tx.conn, id)?;
        tx.commit()?;
        Ok(Applied {
            artifact_id: id,
            title,
            version,
            notes,
            changed: None,
        })
    }

    /// Restore version `to_n` as a new latest version whose `parent_n` is `to_n`.
    pub fn rollback(
        &self,
        conversation_id: Id,
        id: Id,
        to_n: u32,
        ctx: &OpContext,
    ) -> Result<Applied> {
        let tx = WriteTx::begin(self.conn)?;
        ensure_in(tx.conn, id, conversation_id)?;
        let latest_n = latest_n(tx.conn, id)?;
        let restored = version(tx.conn, id, to_n)?;
        let from = origins_of(tx.conn, id, to_n)?;
        let version = insert_version(
            tx.conn,
            id,
            latest_n + 1,
            Body {
                content: &restored.content,
                files: &restored.files,
                capabilities: &restored.capabilities,
                design: restored.design.as_deref(),
            },
            Some(to_n),
            ctx,
            &from,
        )?;
        let title = touch(tx.conn, id)?;
        tx.commit()?;
        Ok(Applied {
            artifact_id: id,
            title,
            version,
            notes: Vec::new(),
            changed: None,
        })
    }

    /// The artifact with every version, oldest first.
    pub fn get(&self, id: Id) -> Result<Artifact> {
        let (conversation_id, artifact_type, title) = self
            .conn
            .query_row(
                "SELECT conversation_id, artifact_type, title FROM artifact_artifacts WHERE id = ?1",
                [id.to_string()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
            .ok_or(ArtifactError::NotFound { id })?;
        let mut stmt = self.conn.prepare(
            "SELECT n, content, author, parent_n, message_id, created_at, files, capabilities, design
             FROM artifact_versions WHERE artifact_id = ?1 ORDER BY n",
        )?;
        let versions = stmt
            .query_map([id.to_string()], read_version)?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .collect::<Result<Vec<_>>>()?;
        Ok(Artifact {
            id,
            conversation_id: parse_id(&conversation_id)?,
            artifact_type: parse_type(&artifact_type)?,
            title,
            versions,
        })
    }

    pub fn version(&self, id: Id, n: u32) -> Result<ArtifactVersion> {
        version(self.conn, id, n)
    }

    /// The latest version's text with line numbers, for the model (`artifact_view`). Read-only.
    /// At most [`VIEW_MAX_LINES`] lines and [`VIEW_MAX_CHARS`] characters come back; the answer
    /// says where to continue. An artifact of several files lists them until a `path` is given.
    pub fn view(
        &self,
        conversation_id: Id,
        id: Id,
        path: Option<&str>,
        start: Option<usize>,
        end: Option<usize>,
    ) -> Result<String> {
        self.view_span(conversation_id, id, path, start, end)
            .map(|(text, _)| text)
    }

    /// [`Self::view`], and which lines of which version the text shows (none for a list of
    /// files or an empty text), for a caller that keeps track of what the model has been shown.
    pub fn view_span(
        &self,
        conversation_id: Id,
        id: Id,
        path: Option<&str>,
        start: Option<usize>,
        end: Option<usize>,
    ) -> Result<(String, Option<ViewSpan>)> {
        ensure_in_for_model(self.conn, id, conversation_id)?;
        let latest = latest_version(self.conn, id)?;
        let ty = artifact_type_of(self.conn, id)?;
        let title: String = self.conn.query_row(
            "SELECT title FROM artifact_artifacts WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )?;
        let count = |t: &str| t.lines().count();
        if path.is_none_or(|p| p.trim().is_empty()) && !latest.files.is_empty() {
            let list: Vec<String> = latest
                .files
                .iter()
                .map(|f| match &f.body {
                    FileBody::Text(t) => format!("{} ({} lines)", f.path, count(t)),
                    FileBody::Base64(_) => format!("{} (binary, not shown)", f.path),
                })
                .collect();
            return Ok((
                format!(
                    "\"{title}\" ({id}) version {} has several files: {}. Call artifact_view \
                     again with the `path` of one.",
                    latest.n,
                    list.join(", ")
                ),
                None,
            ));
        }
        let (target, _) = Target::of(&latest, path, entry_name(&ty))?;
        let text = target.text(&latest)?;
        let total = count(text);
        let first = start.unwrap_or(1).max(1);
        if total == 0 {
            return Ok((
                format!("\"{title}\" ({id}) version {} is empty.", latest.n),
                None,
            ));
        }
        if first > total {
            return Err(ArtifactError::InvalidToolInput {
                tool: crate::protocol::TOOL_VIEW.into(),
                reason: format!("`start` is {first}, but the text has only {total} lines"),
            });
        }
        let last_wanted = end
            .unwrap_or(first.saturating_add(VIEW_MAX_LINES - 1))
            .min(first.saturating_add(VIEW_MAX_LINES - 1))
            .min(total);
        if last_wanted < first {
            return Err(ArtifactError::InvalidToolInput {
                tool: crate::protocol::TOOL_VIEW.into(),
                reason: format!("`end` {} is before `start` {first}", end.unwrap_or(0)),
            });
        }
        let (mut body, mut last, mut chars, mut cut) = (String::new(), first - 1, 0, false);
        for (i, line) in text
            .lines()
            .enumerate()
            .skip(first - 1)
            .take(last_wanted - first + 1)
        {
            let n = line.chars().count();
            if chars > 0 && chars + n > VIEW_MAX_CHARS {
                break;
            }
            let shown: String = if n > VIEW_MAX_CHARS {
                cut = true;
                line.chars().take(VIEW_MAX_CHARS).collect()
            } else {
                line.to_owned()
            };
            chars += n.min(VIEW_MAX_CHARS);
            body.push_str(&format!("{}| {shown}\n", i + 1));
            last = i + 1;
        }
        let file = match &target {
            Target::File(p) => format!(", file {p}"),
            Target::Content => String::new(),
        };
        let mut out = format!(
            "\"{title}\" ({id}) version {}{file}, lines {first}-{last} of {total}. The numbers \
             and `| ` are not part of the text.\n{body}",
            latest.n
        );
        if cut {
            out.push_str(
                "One very long line was cut at 12,000 characters and the rest is not shown; \
                 artifact_update still works on the whole text.\n",
            );
        }
        if last < total {
            out.push_str(&format!(
                "More: call artifact_view with start={}.\n",
                last + 1
            ));
        }
        let span = ViewSpan {
            version: latest.n,
            path: match &target {
                Target::File(p) => Some((*p).to_owned()),
                Target::Content => None,
            },
            first,
            last,
        };
        Ok((out, Some(span)))
    }

    /// Whether `artifact_rewrite` may replace this artifact (or file) whole. A large one is
    /// changed with `artifact_update` instead; a rewrite is allowed for a small one, after
    /// `failed_updates` reaches two, for a document (it has no update), for a new file, and
    /// when it changes the capabilities (an update can't).
    pub fn check_rewrite(
        &self,
        conversation_id: Id,
        id: Id,
        path: Option<&str>,
        capabilities: Option<&[ArtifactCapability]>,
        failed_updates: u32,
    ) -> Result<()> {
        ensure_in_for_model(self.conn, id, conversation_id)?;
        let latest = latest_version(self.conn, id)?;
        let ty = artifact_type_of(self.conn, id)?;
        if is_typed(&ty) || failed_updates >= REWRITE_AFTER_FAILED_UPDATES {
            return Ok(());
        }
        if capabilities.is_some_and(|c| c != latest.capabilities.as_slice()) {
            return Ok(());
        }
        // Any problem with the target is the write's own error to report.
        let Ok((target, _)) = Target::of(&latest, path, entry_name(&ty)) else {
            return Ok(());
        };
        let Ok(text) = target.text(&latest) else {
            return Ok(());
        };
        let lines = text.lines().count();
        if lines <= REWRITE_SMALL_LINES {
            return Ok(());
        }
        Err(ArtifactError::RewriteTooLarge {
            lines,
            limit: REWRITE_SMALL_LINES,
        })
    }

    pub fn latest(&self, id: Id) -> Result<ArtifactVersion> {
        latest_version(self.conn, id)
    }

    /// The artifact of this chat that a create of `title` is most likely a change to: one of the
    /// same type, a single page (no files), whose name is the same after case, punctuation and a
    /// trailing "v2", "(updated)" or "fixed" are left out, or one name begins with the other
    /// ("Snake Game" and "Snake Game with Records"). Two equal candidates, or two that only
    /// share a beginning, are not a match: the model gets a new artifact then.
    pub fn same_artifact(
        &self,
        conversation_id: Id,
        artifact_type: &ArtifactType,
        title: &str,
    ) -> Result<Option<Id>> {
        let new = name_words(title);
        if new.is_empty() {
            return Ok(None);
        }
        let mut exact = Vec::new();
        let mut shared = Vec::new();
        for a in self.list(conversation_id)? {
            if a.artifact_type != *artifact_type
                || !latest_version(self.conn, a.id)?.files.is_empty()
            {
                continue;
            }
            let old = name_words(&a.title);
            if old == new {
                exact.push(a.id);
            } else if !old.is_empty() && (old.starts_with(&new) || new.starts_with(&old)) {
                shared.push(a.id);
            }
        }
        Ok(match (exact.as_slice(), shared.as_slice()) {
            ([one], _) => Some(*one),
            ([], [one]) => Some(*one),
            _ => None,
        })
    }

    /// Artifacts of a conversation, oldest first.
    pub fn list(&self, conversation_id: Id) -> Result<Vec<ArtifactSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.artifact_type, a.title, a.created_at, a.updated_at,
                    (SELECT MAX(n) FROM artifact_versions v WHERE v.artifact_id = a.id)
             FROM artifact_artifacts a
             WHERE a.conversation_id = ?1 AND a.deleted_at IS NULL
             ORDER BY a.created_at, a.id",
        )?;
        let rows = stmt
            .query_map([conversation_id.to_string()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, u32>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(id, ty, title, created_at, updated_at, latest_n)| {
                Ok(ArtifactSummary {
                    id: parse_id(&id)?,
                    conversation_id,
                    artifact_type: parse_type(&ty)?,
                    title,
                    latest_n,
                    created_at,
                    updated_at,
                })
            })
            .collect()
    }

    /// Permanently deletes every artifact of `conversation_id` with all its versions (when the
    /// conversation is purged). Returns how many artifacts went.
    pub fn delete_conversation(&self, conversation_id: Id) -> Result<usize> {
        self.purge(Some(conversation_id))
    }

    /// The conversations that have artifacts, deleted artifacts included: for the start-up sweep
    /// of what a conversation that no longer exists left behind.
    pub fn conversation_ids(&self) -> Result<Vec<Id>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT conversation_id FROM artifact_artifacts")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(parse_id(&row?)?);
        }
        Ok(out)
    }

    /// Permanently deletes every artifact and version ("Delete all local data"). Returns how
    /// many artifacts went.
    pub fn delete_all(&self) -> Result<usize> {
        self.purge(None)
    }

    fn purge(&self, conversation_id: Option<Id>) -> Result<usize> {
        let tx = WriteTx::begin(self.conn)?;
        let n = match conversation_id {
            // An app the person installed outlives its chat (ADR-0024 §5).
            Some(c) => self.conn.execute(
                "DELETE FROM artifact_artifacts WHERE conversation_id = ?1
                   AND id NOT IN (SELECT artifact_id FROM artifact_app_installed WHERE removed_at IS NULL)",
                [c.to_string()],
            )?,
            // "Delete all local data" takes the apps with everything else.
            None => {
                self.conn.execute("DELETE FROM artifact_app_installed", [])?;
                self.conn.execute("DELETE FROM artifact_artifacts", [])?
            }
        };
        self.drop_orphans()?;
        tx.commit()?;
        Ok(n)
    }

    /// ON DELETE CASCADE removes the versions; this also covers a connection opened without
    /// foreign keys (orphaned versions are allowed to go, see the trigger).
    fn drop_orphans(&self) -> Result<()> {
        for table in [
            "artifact_versions",
            "artifact_grants",
            "artifact_storage",
            "artifact_storage_state",
        ] {
            self.conn.execute(
                &format!(
                    "DELETE FROM {table} WHERE artifact_id NOT IN (SELECT id FROM artifact_artifacts)"
                ),
                [],
            )?;
        }
        Ok(())
    }

    /// How many artifacts and versions are stored (for the "Delete all local data" summary).
    pub fn counts(&self) -> Result<(u64, u64)> {
        Ok(self.conn.query_row(
            "SELECT (SELECT COUNT(*) FROM artifact_artifacts), (SELECT COUNT(*) FROM artifact_versions)",
            [],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )?)
    }

    /// Whether `id` exists and belongs to `conversation_id`.
    pub fn exists_in(&self, id: Id, conversation_id: Id) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM artifact_artifacts WHERE id = ?1 AND conversation_id = ?2 AND deleted_at IS NULL",
                params![id.to_string(), conversation_id.to_string()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Whether `id` was deleted and is waiting for the Undo period to end.
    pub fn is_removed(&self, id: Id) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT deleted_at IS NOT NULL FROM artifact_artifacts WHERE id = ?1",
                [id.to_string()],
                |r| r.get::<_, bool>(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Every artifact of every chat that is not deleted, newest change first (the library page).
    /// The app drops the ones whose chat it hides.
    pub fn list_all(&self) -> Result<Vec<LibraryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.conversation_id, a.artifact_type, a.title, a.created_at, a.updated_at,
                    (SELECT MAX(n) FROM artifact_versions v WHERE v.artifact_id = a.id),
                    COALESCE((SELECT json_array_length(v.files) FROM artifact_versions v
                              WHERE v.artifact_id = a.id AND v.files IS NOT NULL
                              ORDER BY v.n DESC LIMIT 1), 0)
             FROM artifact_artifacts a
             WHERE a.deleted_at IS NULL
             ORDER BY a.updated_at DESC, a.id DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, u32>(6)?,
                    r.get::<_, u32>(7)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(
                |(id, conv, ty, title, created_at, updated_at, latest_n, file_count)| {
                    Ok(LibraryEntry {
                        summary: ArtifactSummary {
                            id: parse_id(&id)?,
                            conversation_id: parse_id(&conv)?,
                            artifact_type: parse_type(&ty)?,
                            title,
                            latest_n,
                            created_at,
                            updated_at,
                        },
                        file_count,
                    })
                },
            )
            .collect()
    }

    /// The start of the text of each of `ids`, for the types that are text (markdown, code,
    /// diagrams): about [`EXCERPT_CHARS`] characters of the latest version, on one line. None
    /// for the others (a page, an app, an image, a document), so no markup or code reaches a card.
    pub fn excerpts(&self, ids: &[Id]) -> Result<std::collections::HashMap<Id, String>> {
        let mut out = std::collections::HashMap::new();
        let mut stmt = self.conn.prepare(
            "SELECT a.artifact_type, v.content FROM artifact_artifacts a
             JOIN artifact_versions v ON v.artifact_id = a.id
             WHERE a.id = ?1 AND v.n = (SELECT MAX(n) FROM artifact_versions WHERE artifact_id = a.id)",
        )?;
        for id in ids {
            let Some((ty, content)) = stmt
                .query_row([id.to_string()], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .optional()?
            else {
                continue;
            };
            if !matches!(
                parse_type(&ty)?,
                ArtifactType::Markdown | ArtifactType::Code { .. } | ArtifactType::Mermaid
            ) {
                continue;
            }
            let text = excerpt(&content);
            if !text.is_empty() {
                out.insert(*id, text);
            }
        }
        Ok(out)
    }

    /// The person's own name for an artifact. The ADR-0022 tag of a generated title goes: the
    /// name is theirs now, and removing its source no longer resets it. Does not move the
    /// artifact in "recent".
    pub fn rename(&self, conversation_id: Id, id: Id, title: &str) -> Result<ArtifactSummary> {
        let title = title.trim();
        if title.is_empty() {
            return Err(ArtifactError::EmptyTitle);
        }
        check_title(title)?;
        let tx = WriteTx::begin(self.conn)?;
        ensure_in(self.conn, id, conversation_id)?;
        self.conn.execute(
            "UPDATE artifact_artifacts SET title = ?2, title_origins = NULL WHERE id = ?1",
            params![id.to_string(), title],
        )?;
        tx.commit()?;
        self.summary(conversation_id, id)
    }

    fn summary(&self, conversation_id: Id, id: Id) -> Result<ArtifactSummary> {
        self.list(conversation_id)?
            .into_iter()
            .find(|a| a.id == id)
            .ok_or(ArtifactError::NotFound { id })
    }

    /// Hides an artifact until [`Self::restore`] or the next [`Self::purge_removed`]. Nothing is
    /// erased yet; the model can't change it meanwhile (it is "not found" to every write).
    pub fn remove(&self, conversation_id: Id, id: Id) -> Result<()> {
        let tx = WriteTx::begin(self.conn)?;
        ensure_in(self.conn, id, conversation_id)?;
        self.conn.execute(
            &format!("UPDATE artifact_artifacts SET deleted_at = {NOW} WHERE id = ?1"),
            [id.to_string()],
        )?;
        // A page of it that is still open can't use its storage any more.
        crate::storage::end_renders(self.conn, &id.to_string())?;
        tx.commit()
    }

    /// Undo for [`Self::remove`]. An artifact that was not removed is [`ArtifactError::NotFound`].
    pub fn restore(&self, conversation_id: Id, id: Id) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE artifact_artifacts SET deleted_at = NULL
             WHERE id = ?1 AND conversation_id = ?2 AND deleted_at IS NOT NULL",
            params![id.to_string(), conversation_id.to_string()],
        )?;
        if n == 0 {
            return Err(ArtifactError::NotFound { id });
        }
        Ok(())
    }

    /// Deletes for good what [`Self::remove`] hid. Run when the app starts, after the Undo period.
    pub fn purge_removed(&self) -> Result<usize> {
        let tx = WriteTx::begin(self.conn)?;
        let n = self.conn.execute(
            "DELETE FROM artifact_artifacts WHERE deleted_at IS NOT NULL
               AND id NOT IN (SELECT artifact_id FROM artifact_app_installed WHERE removed_at IS NULL)",
            [],
        )?;
        self.drop_orphans()?;
        tx.commit()?;
        Ok(n)
    }
}

/// One artifact in the library: its summary and how many files its latest version has (0 for a
/// single-file one).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub summary: ArtifactSummary,
    pub file_count: u32,
}

/// Characters of an excerpt.
pub const EXCERPT_CHARS: usize = 160;

/// The start of `text` on one line: white space runs become one space, at most
/// [`EXCERPT_CHARS`] characters, cut on a character boundary.
fn excerpt(text: &str) -> String {
    let mut out = String::new();
    let mut n = 0;
    for word in text.split_whitespace() {
        let add = word.chars().count() + usize::from(!out.is_empty());
        if n + add > EXCERPT_CHARS {
            if out.is_empty() {
                out = word.chars().take(EXCERPT_CHARS).collect();
            }
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        n += add;
    }
    out
}

/// The stored canonical JSON of a checked document.
/// Every image it names must already be stored for this artifact (`id`; none for a new one).
/// A typed artifact (ADR-0024 Amendment A): data the host checks and the app draws, with no code.
pub(crate) fn is_typed(ty: &ArtifactType) -> bool {
    matches!(
        ty,
        ArtifactType::Doc | ArtifactType::Slides | ArtifactType::Sheet
    )
}

/// How a typed artifact is named in a refusal, and the tool argument that carries it.
fn typed_noun(ty: &ArtifactType) -> &'static str {
    match ty {
        ArtifactType::Slides => "a deck",
        ArtifactType::Sheet => "a sheet",
        _ => "a document",
    }
}

fn typed_arg(ty: &ArtifactType) -> &'static str {
    match ty {
        ArtifactType::Slides => "deck",
        ArtifactType::Sheet => "sheet",
        _ => "doc",
    }
}

/// Checks a typed artifact's JSON as written by `author`, and that every picture it names is
/// stored for it; returns the canonical JSON to store and what the host filled in or read another
/// way, for the model.
fn checked_typed(
    conn: &Connection,
    id: Option<Id>,
    ty: &ArtifactType,
    content: &str,
    author: Author,
) -> Result<(String, Vec<String>)> {
    let mut notices = Vec::new();
    let (json, assets) = match ty {
        ArtifactType::Slides => {
            // The pictures the stored deck has: a model's rewrite may keep them.
            let kept: Vec<String> = match id {
                Some(id) => {
                    crate::slides::check(latest_version(conn, id)?.content.as_bytes(), Author::User)
                        .map(|c| c.assets().into_iter().map(str::to_owned).collect())
                        .unwrap_or_default()
                }
                None => Vec::new(),
            };
            let c = crate::slides::check_keeping(content.as_bytes(), author, &kept)
                .map_err(|r| ArtifactError::InvalidDoc(r.to_string()))?;
            let assets: Vec<String> = c.assets().into_iter().map(str::to_owned).collect();
            notices = c.notices.clone();
            (c.to_json(), assets)
        }
        // A sheet names no pictures.
        ArtifactType::Sheet => {
            let c = crate::sheet::check(content.as_bytes(), author)
                .map_err(|r| ArtifactError::InvalidDoc(r.to_string()))?;
            (c.to_json(), Vec::new())
        }
        _ => {
            let c = crate::doc::check(content.as_bytes(), author)
                .map_err(|r| ArtifactError::InvalidDoc(r.to_string()))?;
            let assets: Vec<String> = c.assets().into_iter().map(str::to_owned).collect();
            (c.to_json(), assets)
        }
    };
    for hash in &assets {
        let stored = match id {
            Some(id) => conn
                .query_row(
                    "SELECT 1 FROM artifact_assets WHERE artifact_id = ?1 AND hash = ?2",
                    params![id.to_string(), hash],
                    |_| Ok(()),
                )
                .optional()?
                .is_some(),
            None => false,
        };
        if !stored {
            return Err(ArtifactError::InvalidDoc(format!(
                "an image names a picture that isn't stored for this {}",
                if *ty == ArtifactType::Slides {
                    "deck"
                } else {
                    "document"
                }
            )));
        }
    }
    Ok((json, notices))
}

/// Whether a write to `path` (none: the page) is a write to the artifact's entry file.
fn is_entry(ty: &ArtifactType, path: Option<&str>) -> bool {
    path.is_none_or(|p| Some(p) == entry_name(ty))
}

/// The file name an artifact of one file would have, from its type; `None` when the type has no
/// natural one (code in any language, documents).
fn entry_name(ty: &ArtifactType) -> Option<&'static str> {
    match ty {
        ArtifactType::Html => Some("index.html"),
        ArtifactType::React => Some(crate::files::ENTRY),
        ArtifactType::Svg => Some("index.svg"),
        ArtifactType::Mermaid => Some("index.mmd"),
        ArtifactType::Markdown => Some("index.md"),
        ArtifactType::Code { .. }
        | ArtifactType::Doc
        | ArtifactType::Slides
        | ArtifactType::Sheet => None,
    }
}

fn artifact_type_of(conn: &Connection, id: Id) -> Result<ArtifactType> {
    let ty: String = conn
        .query_row(
            "SELECT artifact_type FROM artifact_artifacts WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(ArtifactError::NotFound { id })?;
    parse_type(&ty)
}

fn ensure_in(conn: &Connection, id: Id, conversation_id: Id) -> Result<()> {
    conn.query_row(
        "SELECT 1 FROM artifact_artifacts WHERE id = ?1 AND conversation_id = ?2 AND deleted_at IS NULL",
        params![id.to_string(), conversation_id.to_string()],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(ArtifactError::NotFound { id })
}

/// [`ensure_in`] for a call the model made: an id this chat does not have comes back naming the
/// ids it does have (a small model that invents an id can correct itself from the answer).
fn ensure_in_for_model(conn: &Connection, id: Id, conversation_id: Id) -> Result<()> {
    match ensure_in(conn, id, conversation_id) {
        Err(ArtifactError::NotFound { id }) => {
            let mut stmt = conn.prepare(
                "SELECT id, title FROM artifact_artifacts WHERE conversation_id = ?1
                 AND deleted_at IS NULL ORDER BY created_at, id LIMIT 5",
            )?;
            let known = stmt
                .query_map([conversation_id.to_string()], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
                .into_iter()
                .map(|(i, t)| parse_id(&i).map(|i| (i, t)))
                .collect::<Result<Vec<_>>>()?;
            Err(ArtifactError::NotInChat { id, known })
        }
        other => other,
    }
}

/// Text files with `\n` line endings, like single-file content.
fn normalise_files(files: &[ArtifactFile]) -> Vec<ArtifactFile> {
    files
        .iter()
        .map(|f| match &f.body {
            FileBody::Text(t) => ArtifactFile {
                path: f.path.clone(),
                body: FileBody::Text(normalise_newlines(t).into_owned()),
            },
            FileBody::Base64(_) => f.clone(),
        })
        .collect()
}

fn capabilities_json(c: &[ArtifactCapability]) -> Result<Option<String>> {
    if c.is_empty() {
        return Ok(None);
    }
    serde_json::to_string(c)
        .map(Some)
        .map_err(|e| ArtifactError::Corrupt(e.to_string()))
}

fn files_json(files: &[ArtifactFile]) -> Result<Option<String>> {
    if files.is_empty() {
        return Ok(None);
    }
    serde_json::to_string(files)
        .map(Some)
        .map_err(|e| ArtifactError::Corrupt(e.to_string()))
}

/// What a patch or rewrite changes: the content of a single-file version, or one file of a
/// multi-file version (which needs its `path`).
enum Target<'p> {
    Content,
    File(&'p str),
}

impl<'p> Target<'p> {
    /// The file's path, for a multi-file artifact.
    fn file_name(&self) -> Option<&str> {
        match self {
            Self::Content => None,
            Self::File(p) => Some(p),
        }
    }

    /// A `path` that is empty or only whitespace names no file: it is the same as none.
    /// The target. An artifact of one file stores no file name, so `entry` is the name its type
    /// implies (`index.html`, `index.tsx`, ...). A `path` that names it is allowed, with a note
    /// that it was not needed (matched exactly, no case folding or trimming); any other `path` is
    /// refused, never taken for the one file.
    fn of(
        latest: &ArtifactVersion,
        path: Option<&'p str>,
        entry: Option<&str>,
    ) -> Result<(Self, Vec<String>)> {
        // An empty `path` names no file: it is the same as leaving `path` out.
        let path = path.filter(|p| !p.trim().is_empty());
        match (latest.files.is_empty(), path) {
            (true, None) => Ok((Self::Content, Vec::new())),
            (true, Some(p)) if entry == Some(p) => Ok((
                Self::Content,
                vec![format!(
                    "`path` `{p}` was not needed: this artifact is one file, so its whole \
                     content was changed. Leave out `path` next time."
                )],
            )),
            (true, Some(p)) => Err(ArtifactError::InvalidFiles(format!(
                "this artifact is one file{}; `{p}` is not in it. To change it, leave out `path`.",
                entry.map_or_else(String::new, |e| format!(" (`{e}`)"))
            ))),
            (false, Some(p)) => Ok((Self::File(p), Vec::new())),
            (false, None) => Err(ArtifactError::InvalidFiles(format!(
                "this artifact has several files ({}): give the `path` of the one to change",
                latest
                    .files
                    .iter()
                    .map(|f| f.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    /// The text a patch applies to.
    fn text<'v>(&self, latest: &'v ArtifactVersion) -> Result<&'v str> {
        match self {
            Self::Content => Ok(&latest.content),
            Self::File(p) => match latest.files.iter().find(|f| f.path == *p).map(|f| &f.body) {
                Some(FileBody::Text(t)) => Ok(t),
                Some(FileBody::Base64(_)) => Err(ArtifactError::InvalidFiles(format!(
                    "file `{p}` is binary: it can't be patched"
                ))),
                None => Err(ArtifactError::InvalidFiles(format!(
                    "there is no file `{p}`"
                ))),
            },
        }
    }

    /// The new version's (content, files) with `text` in place; checked against the limits.
    fn replace(
        &self,
        latest: &ArtifactVersion,
        text: String,
    ) -> Result<(String, Vec<ArtifactFile>)> {
        match self {
            Self::Content => {
                check_content("the new content", &text)?;
                Ok((text, Vec::new()))
            }
            Self::File(p) => {
                let mut files = latest.files.clone();
                let body = FileBody::Text(text);
                match files.iter_mut().find(|f| f.path == *p) {
                    Some(f) => f.body = body,
                    None => files.push(ArtifactFile {
                        path: (*p).to_owned(),
                        body,
                    }),
                }
                check_files(&ArtifactType::React, &files)?;
                Ok((String::new(), files))
            }
        }
    }
}

/// What a version holds: its content, or its files, and what it asks to do.
struct Body<'b> {
    content: &'b str,
    files: &'b [ArtifactFile],
    capabilities: &'b [ArtifactCapability],
    design: Option<&'b str>,
}

/// Sorted and unique, so versions compare as sets.
fn normalise_capabilities(c: &[ArtifactCapability]) -> Vec<ArtifactCapability> {
    let mut v = c.to_vec();
    v.sort_unstable();
    v.dedup();
    v
}

fn insert_version(
    conn: &Connection,
    id: Id,
    n: u32,
    body: Body<'_>,
    parent_n: Option<u32>,
    ctx: &OpContext,
    from: &Origins,
) -> Result<ArtifactVersion> {
    if n > MAX_VERSIONS_PER_ARTIFACT {
        return Err(ArtifactError::TooMany {
            what: "versions of one artifact",
            max: MAX_VERSIONS_PER_ARTIFACT as usize,
        });
    }
    let created_at: String = conn.query_row(
        &format!(
            "INSERT INTO artifact_versions
                (artifact_id, n, content, author, parent_n, message_id, created_at, origins, files, capabilities, design)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, {NOW}, ?7, ?8, ?9, ?10)
             RETURNING created_at"
        ),
        params![
            id.to_string(),
            n,
            body.content,
            author_str(ctx.author),
            parent_n,
            ctx.message_id.map(|m| m.to_string()),
            ctx.origins.union(from).to_json(),
            files_json(body.files)?,
            capabilities_json(body.capabilities)?,
            body.design,
        ],
        |r| r.get(0),
    )?;
    // A version the model wrote pauses the model and files.save grants (ADR-0024 §4) until the
    // person confirms: its code may send other text to the model, or write other bytes to a file,
    // than the version the person allowed. Storage and files.open stay (they only read what the
    // person chose). A version the person edited or restored keeps them.
    if ctx.author == Author::Model && n > 1 {
        conn.execute(
            "UPDATE artifact_grants SET paused = 1
             WHERE artifact_id = ?1 AND capability IN ('model', 'files.save', 'network') AND allowed = 1",
            [id.to_string()],
        )?;
    }
    Ok(ArtifactVersion {
        n,
        content: body.content.to_owned(),
        files: body.files.to_vec(),
        capabilities: body.capabilities.to_vec(),
        design: body.design.map(str::to_owned),
        author: ctx.author,
        parent_n,
        message_id: ctx.message_id,
        created_at,
    })
}

/// A design rides only on a page that runs: `html` or `react`. A model's design is parsed (the
/// error names what to fix) and must reach 4.5:1 for page text, muted text and the button label
/// (ADR-0040 §5.2).
fn check_design(ty: &ArtifactType, design: Option<&str>, author: Author) -> Result<()> {
    let Some(text) = design else {
        return Ok(());
    };
    if !matches!(ty, ArtifactType::Html | ArtifactType::React) {
        return Err(ArtifactError::InvalidDesign(
            "only `html` and `react` artifacts take a `design`".into(),
        ));
    }
    let d = crate::design::parse(text).map_err(|e| ArtifactError::InvalidDesign(e.0))?;
    if author == Author::Model {
        let bad = crate::design::required_findings(&d);
        if !bad.is_empty() {
            let list: Vec<String> = bad.iter().map(crate::design::Finding::message).collect();
            return Err(ArtifactError::InvalidDesign(format!(
                "these colours are hard to read: {}. Change the colours, or start from a preset",
                list.join("; ")
            )));
        }
    }
    Ok(())
}

/// Bump `updated_at` and return the title.
fn touch(conn: &Connection, id: Id) -> Result<String> {
    conn.query_row(
        &format!("UPDATE artifact_artifacts SET updated_at = {NOW} WHERE id = ?1 RETURNING title"),
        [id.to_string()],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(ArtifactError::NotFound { id })
}

fn latest_n(conn: &Connection, id: Id) -> Result<u32> {
    conn.query_row(
        "SELECT MAX(n) FROM artifact_versions WHERE artifact_id = ?1",
        [id.to_string()],
        |r| r.get::<_, Option<u32>>(0),
    )?
    .ok_or(ArtifactError::NotFound { id })
}

/// The words of an artifact's name for comparing two names: lower case, no punctuation, and
/// without a trailing "v2", "version 2", "updated", "fixed", "new", "revised" or "final".
fn name_words(title: &str) -> Vec<String> {
    let lower = title.to_lowercase();
    let mut words: Vec<String> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect();
    loop {
        let drop = match words.as_slice() {
            [.., w]
                if matches!(
                    w.as_str(),
                    "updated" | "fixed" | "new" | "revised" | "final"
                ) =>
            {
                1
            }
            [.., v, n]
                if matches!(v.as_str(), "v" | "ver" | "version")
                    && n.chars().all(|c| c.is_ascii_digit()) =>
            {
                2
            }
            [.., w]
                if w.len() > 1
                    && w.starts_with('v')
                    && w[1..].chars().all(|c| c.is_ascii_digit()) =>
            {
                1
            }
            _ => 0,
        };
        if drop == 0 || drop >= words.len() {
            break;
        }
        words.truncate(words.len() - drop);
    }
    words
}

fn latest_version(conn: &Connection, id: Id) -> Result<ArtifactVersion> {
    conn.query_row(
        "SELECT n, content, author, parent_n, message_id, created_at, files, capabilities, design
         FROM artifact_versions WHERE artifact_id = ?1 ORDER BY n DESC LIMIT 1",
        [id.to_string()],
        read_version,
    )
    .optional()?
    .ok_or(ArtifactError::NotFound { id })?
}

fn version(conn: &Connection, id: Id, n: u32) -> Result<ArtifactVersion> {
    conn.query_row(
        "SELECT n, content, author, parent_n, message_id, created_at, files, capabilities, design
         FROM artifact_versions WHERE artifact_id = ?1 AND n = ?2",
        params![id.to_string(), n],
        read_version,
    )
    .optional()?
    .ok_or(ArtifactError::VersionNotFound { id, n })?
}

/// Row → version. The outer `rusqlite::Result` is for column access, the inner for decoding.
fn read_version(r: &Row<'_>) -> rusqlite::Result<Result<ArtifactVersion>> {
    let n: u32 = r.get(0)?;
    let content: String = r.get(1)?;
    let author: String = r.get(2)?;
    let parent_n: Option<u32> = r.get(3)?;
    let message_id: Option<String> = r.get(4)?;
    let created_at: String = r.get(5)?;
    let files: Option<String> = r.get(6)?;
    let capabilities: Option<String> = r.get(7)?;
    let design: Option<String> = r.get(8)?;
    Ok((|| {
        Ok(ArtifactVersion {
            n,
            content,
            files: match files {
                None => Vec::new(),
                Some(j) => serde_json::from_str(&j)
                    .map_err(|e| ArtifactError::Corrupt(format!("files: {e}")))?,
            },
            capabilities: match capabilities {
                None => Vec::new(),
                Some(j) => serde_json::from_str(&j)
                    .map_err(|e| ArtifactError::Corrupt(format!("capabilities: {e}")))?,
            },
            design,
            author: parse_author(&author)?,
            parent_n,
            message_id: message_id.as_deref().map(parse_id).transpose()?,
            created_at,
        })
    })())
}

fn author_str(a: Author) -> &'static str {
    match a {
        Author::Model => "model",
        Author::User => "user",
    }
}

fn parse_author(s: &str) -> Result<Author> {
    match s {
        "model" => Ok(Author::Model),
        "user" => Ok(Author::User),
        other => Err(ArtifactError::Corrupt(format!("author `{other}`"))),
    }
}

fn parse_id(s: &str) -> Result<Id> {
    uuid::Uuid::parse_str(s)
        .map(Id)
        .map_err(|e| ArtifactError::Corrupt(format!("id `{s}`: {e}")))
}

fn parse_type(s: &str) -> Result<ArtifactType> {
    serde_json::from_str(s).map_err(|e| ArtifactError::Corrupt(format!("artifact_type `{s}`: {e}")))
}

/// A version's origins (empty for one made from nothing tagged, or already redacted).
fn origins_of(conn: &Connection, id: Id, n: u32) -> Result<Origins> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT origins FROM artifact_versions WHERE artifact_id = ?1 AND n = ?2",
            params![id.to_string(), n],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Origins::from_json(stored.as_deref()).map_err(|e| ArtifactError::Corrupt(e.to_string()))
}

fn corrupt_sql(e: impl std::fmt::Display) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(e.to_string())))
}

impl ArtifactStore<'_> {
    /// The origins of version `n` (ADR-0022): a caller putting its content into a run adds
    /// them to the run.
    /// The person's saved design choices for an artifact, checked again on the way out.
    pub fn design_overrides(&self, id: Id) -> Result<Option<crate::design::Overrides>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT overrides FROM artifact_design_overrides WHERE artifact_id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        json.map(|j| crate::design::parse_overrides(&j).map_err(|e| ArtifactError::Corrupt(e.0)))
            .transpose()
    }

    /// Save the person's design choices (replacing the last), after checking them. Makes no version.
    pub fn set_design_overrides(&self, id: Id, overrides: &crate::design::Overrides) -> Result<()> {
        let json =
            serde_json::to_string(overrides).map_err(|e| ArtifactError::Corrupt(e.to_string()))?;
        crate::design::parse_overrides(&json).map_err(|e| ArtifactError::InvalidDesign(e.0))?;
        // Make sure the artifact exists, so the foreign key never decides.
        artifact_type_of(self.conn, id)?;
        self.conn.execute(
            &format!(
                "INSERT INTO artifact_design_overrides (artifact_id, overrides, updated_at)
                 VALUES (?1, ?2, {NOW})
                 ON CONFLICT (artifact_id) DO UPDATE SET overrides = ?2, updated_at = {NOW}"
            ),
            params![id.to_string(), json],
        )?;
        Ok(())
    }

    /// The CSS for version `n`'s design with the person's choices on top, or `None` when the
    /// version has no design (it then looks as it did before designs existed).
    pub fn design_css(
        &self,
        id: Id,
        n: u32,
        mode: crate::design::Mode,
    ) -> Result<Option<crate::design::Compiled>> {
        let v = version(self.conn, id, n)?;
        let Some(text) = v.design else {
            return Ok(None);
        };
        let mut d = crate::design::parse(&text).map_err(|e| ArtifactError::Corrupt(e.0))?;
        if let Some(o) = self.design_overrides(id)? {
            d = d
                .with_overrides(&o)
                .map_err(|e| ArtifactError::Corrupt(e.0))?;
        }
        Ok(Some(crate::design::compile(&d, mode)))
    }

    pub fn version_origins(&self, id: Id, n: u32) -> Result<Origins> {
        origins_of(self.conn, id, n)
    }

    /// What reading the latest version (and the title shown with it) puts into a run: the
    /// version's origins and the title's (ADR-0022).
    pub fn view_origins(&self, id: Id) -> Result<Origins> {
        let n = latest_version(self.conn, id)?.n;
        Ok(origins_of(self.conn, id, n)?.union(&self.title_origins(id)?))
    }

    /// The origins of a title the model wrote in a tagged run (ADR-0022): a caller putting
    /// the title into a run adds them too.
    pub fn title_origins(&self, id: Id) -> Result<Origins> {
        let stored: Option<String> = self
            .conn
            .query_row(
                "SELECT title_origins FROM artifact_artifacts WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(ArtifactError::NotFound { id })?;
        Origins::from_json(stored.as_deref()).map_err(|e| ArtifactError::Corrupt(e.to_string()))
    }
}

/// Removes the content of `removal`'s origin from artifacts (ADR-0022): each matching
/// version keeps its place in the history, with its content replaced by the removal marker
/// (the one update the append-only trigger allows), and a title the model wrote in a tagged
/// run becomes the type's name. Idempotent, inside the caller's transaction (a savepoint).
/// Returns how many versions and titles changed.
pub fn remove_by_origin(conn: &Connection, removal: &Removal) -> rusqlite::Result<usize> {
    let sp = dn_store::savepoint(conn, "artifact_origin")?;
    let r = (|| {
        let key = removal.origin().as_str();
        let mut changed = 0;
        // Artifacts whose versions or storage the removal touched: their live renders end.
        let mut touched = std::collections::BTreeSet::new();
        let versions: Vec<(String, u32, Option<String>)> = conn
            .prepare(
                "SELECT artifact_id, n, origins FROM artifact_versions \
                 WHERE origins IS NOT NULL AND redacted_at IS NULL AND EXISTS \
                 (SELECT 1 FROM json_each(artifact_versions.origins) WHERE json_each.key = ?1)",
            )?
            .query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, n, stored) in versions {
            let o = Origins::from_json(stored.as_deref()).map_err(corrupt_sql)?;
            if o.matches(removal) {
                changed += conn.execute(
                    &format!(
                        "UPDATE artifact_versions SET content = ?3, redacted_at = {NOW}, \
                         origins = NULL, files = NULL, design = NULL WHERE artifact_id = ?1 AND n = ?2"
                    ),
                    params![id, n, removal.marker()],
                )?;
                touched.insert(id);
            }
        }
        // An artifact's stored values carry the origins of the version that wrote them: a
        // matching one goes, key and all (keys are content too).
        let stored: Vec<(String, String, Option<String>)> = conn
            .prepare(
                "SELECT artifact_id, key, origins FROM artifact_storage \
                 WHERE origins IS NOT NULL AND EXISTS \
                 (SELECT 1 FROM json_each(artifact_storage.origins) WHERE json_each.key = ?1)",
            )?
            .query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, k, o) in stored {
            if Origins::from_json(o.as_deref())
                .map_err(corrupt_sql)?
                .matches(removal)
            {
                changed += conn.execute(
                    "DELETE FROM artifact_storage WHERE artifact_id = ?1 AND key = ?2",
                    params![id, k],
                )?;
                touched.insert(id);
            }
        }
        // The storage's sticky origins lose the removed one only when nothing left in that
        // artifact (its values, or versions not redacted) carries it; otherwise it stays, at the
        // oldest stamp that survives, so data written back later is still caught by the next
        // removal that catches what it came from.
        let sticky: Vec<(String, Option<String>)> = conn
            .prepare(
                "SELECT artifact_id, origins FROM artifact_storage_state \
                 WHERE origins IS NOT NULL AND EXISTS \
                 (SELECT 1 FROM json_each(artifact_storage_state.origins) WHERE json_each.key = ?1)",
            )?
            .query_map([key], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, o) in sticky {
            let o = Origins::from_json(o.as_deref()).map_err(corrupt_sql)?;
            if o.matches(removal) {
                let mut kept = Origins::new();
                for (origin, stamp) in o.iter().filter(|(origin, _)| *origin != removal.origin()) {
                    kept.add(origin.clone(), *stamp);
                }
                for sql in [
                    "SELECT origins FROM artifact_storage WHERE artifact_id = ?1 AND origins IS NOT NULL",
                    "SELECT origins FROM artifact_versions \
                     WHERE artifact_id = ?1 AND origins IS NOT NULL AND redacted_at IS NULL",
                ] {
                    let mut st = conn.prepare(sql)?;
                    for left in st.query_map([&id], |r| r.get::<_, String>(0))? {
                        let left = Origins::from_json(Some(&left?)).map_err(corrupt_sql)?;
                        if let Some(stamp) = left.get(removal.origin()) {
                            kept.add(removal.origin().clone(), stamp);
                        }
                    }
                }
                conn.execute(
                    "UPDATE artifact_storage_state SET origins = ?2 WHERE artifact_id = ?1",
                    params![id, kept.to_json()],
                )?;
                touched.insert(id);
            }
        }
        for id in touched {
            crate::storage::end_renders(conn, &id)?;
        }
        let titles: Vec<(String, String, Option<String>)> = conn
            .prepare(
                "SELECT id, artifact_type, title_origins FROM artifact_artifacts \
                 WHERE title_origins IS NOT NULL AND EXISTS \
                 (SELECT 1 FROM json_each(artifact_artifacts.title_origins) WHERE json_each.key = ?1)",
            )?
            .query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, ty, stored) in titles {
            let o = Origins::from_json(stored.as_deref()).map_err(corrupt_sql)?;
            if o.matches(removal) {
                let t = parse_type(&ty).map_err(corrupt_sql)?;
                changed += conn.execute(
                    "UPDATE artifact_artifacts SET title = ?2, title_origins = NULL WHERE id = ?1",
                    params![id, type_name(&t)],
                )?;
            }
        }
        Ok(changed)
    })();
    match r {
        Ok(n) => {
            sp.release()?;
            Ok(n)
        }
        Err(e) => {
            let _ = sp.rollback();
            Err(e)
        }
    }
}

/// The origins in artifacts (versions not yet redacted, and generated titles), each with
/// its lowest generation and oldest content, for the sweep's next run.
pub fn origins_present(conn: &Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>> {
    let mut all = Origins::new();
    for sql in [
        "SELECT origins FROM artifact_versions WHERE origins IS NOT NULL",
        "SELECT title_origins FROM artifact_artifacts WHERE title_origins IS NOT NULL",
        "SELECT origins FROM artifact_storage WHERE origins IS NOT NULL",
        "SELECT origins FROM artifact_storage_state WHERE origins IS NOT NULL",
    ] {
        let mut st = conn.prepare(sql)?;
        for stored in st.query_map([], |r| r.get::<_, String>(0))? {
            all = all.union(&Origins::from_json(Some(&stored?)).map_err(corrupt_sql)?);
        }
    }
    Ok(all.iter().map(|(id, s)| (id.clone(), *s)).collect())
}

/// Test seam for the workspace's no-leftovers test (ADR-0022 §4): an artifact in
/// `conversation_id` whose title and content are `text`, made by a run tagged `origin`.
#[cfg(any(test, feature = "test-seams"))]
#[doc(hidden)]
pub fn seed_sentinel_for_tests(
    conn: &Connection,
    conversation_id: Id,
    origin: &OriginId,
    text: &str,
) -> rusqlite::Result<()> {
    let ctx = OpContext::model(None).with_origins(Origins::one(
        origin.clone(),
        Stamp {
            generation: 0,
            first_at_ms: 0,
        },
    ));
    ArtifactStore::new(conn)
        .create(
            conversation_id,
            &ArtifactType::Markdown,
            text,
            text,
            &[],
            &[],
            &ctx,
        )
        .map(|_| ())
        .map_err(corrupt_sql)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for m in migrations() {
            conn.execute_batch(m).unwrap();
        }
        conn
    }

    #[test]
    fn changed_lines_marks_what_it_cuts_and_names_the_file() {
        let long = "x".repeat(400);
        let text = format!("a\n{long}\nc\n");
        let out = changed_lines(&text, 2, 1, None);
        assert!(out.contains("2| ") && out.contains('…'), "{out}");
        assert!(out.contains("a line ending in …"), "{out}");
        assert!(changed_lines("a\nb\n", 1, 1, Some("src/app.js")).contains("of `src/app.js`"));
        let many: String = (1..=100).map(|i| format!("line {i}\n")).collect();
        let out = changed_lines(&many, 10, 60, None);
        assert!(out.contains("more lines changed than shown"), "{out}");
        assert!(out.contains("Lines 7-46"), "{out}");
        // CRLF text numbers lines the same way.
        let crlf = "one\r\ntwo\r\nthree\r\n";
        assert!(changed_lines(crlf, 2, 1, None).contains("2| two"));
    }

    #[test]
    fn a_created_artifact_is_listed_and_names_its_message_after_the_database_is_reopened() {
        let path = std::env::temp_dir().join(format!("almend-artifacts-{}.db", Id::new()));
        let (conv, message) = (Id::new(), Id::new());
        let id;
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
            for m in migrations() {
                conn.execute_batch(m).unwrap();
            }
            let store = ArtifactStore::new(&conn);
            let made = store
                .apply(
                    conv,
                    &ArtifactOp::Create {
                        design: None,
                        capabilities: Vec::new(),
                        files: Vec::new(),
                        artifact_type: ArtifactType::Html,
                        title: "Snake".into(),
                        content: "<p>a</p>".into(),
                    },
                    &OpContext::model(Some(message)),
                )
                .unwrap();
            id = made.artifact_id;
        }
        // A new process: a new connection, no migrations run again.
        let conn = Connection::open(&path).unwrap();
        let store = ArtifactStore::new(&conn);
        let list = store.list(conv).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id, list[0].latest_n), (id, 1));
        assert!(store.exists_in(id, conv).unwrap());
        let a = store.get(id).unwrap();
        assert_eq!(a.versions[0].message_id, Some(message));
        drop(conn);
        let _ = std::fs::remove_file(&path);
    }

    fn create(store: &ArtifactStore<'_>, conv: Id, content: &str) -> Id {
        store
            .apply(
                conv,
                &ArtifactOp::Create {
                    design: None,
                    capabilities: Vec::new(),
                    files: Vec::new(),
                    artifact_type: ArtifactType::Html,
                    title: "Page".into(),
                    content: content.into(),
                },
                &OpContext::model(None),
            )
            .unwrap()
            .artifact_id
    }

    fn update(
        store: &ArtifactStore<'_>,
        conv: Id,
        id: Id,
        old: &str,
        new: &str,
    ) -> Result<Applied> {
        store.apply(
            conv,
            &ArtifactOp::Update {
                path: None,
                id,
                old_str: old.into(),
                new_str: new.into(),
            },
            &OpContext::model(None),
        )
    }

    const DIAGRAM: &str =
        "graph TD\n  A[Question] --> B[Words become numbers]\n  B --> C[Guess the next word]";

    fn diagram_op(store: &ArtifactStore<'_>, conv: Id, content: &str) -> Applied {
        store
            .apply(
                conv,
                &ArtifactOp::Create {
                    design: None,
                    capabilities: Vec::new(),
                    files: Vec::new(),
                    artifact_type: ArtifactType::Mermaid,
                    title: "How LLMs work".into(),
                    content: content.into(),
                },
                &OpContext::model(None),
            )
            .unwrap()
    }

    #[test]
    fn a_fence_around_a_diagram_is_taken_off_and_the_model_is_told() {
        // The shapes a model wraps a diagram in: a named fence, a bare one, other case, CRLF,
        // surrounding blank lines, another language or title, a longer fence, and tildes.
        let fenced = [
            format!("```mermaid\n{DIAGRAM}\n```"),
            format!("```\n{DIAGRAM}\n```"),
            format!("```Mermaid\n{DIAGRAM}\n```\n"),
            format!("\n\n```mmd\n{DIAGRAM}\n```  \n\n"),
            format!("```mermaid\r\n{}\r\n```", DIAGRAM.replace('\n', "\r\n")),
            format!("```js\n{DIAGRAM}\n```"),
            format!("```mermaid title=\"How it works\"\n{DIAGRAM}\n```"),
            format!("````mermaid\n{DIAGRAM}\n````"),
            format!("~~~mermaid\n{DIAGRAM}\n~~~"),
        ];
        for (i, content) in fenced.iter().enumerate() {
            let conn = db();
            let store = ArtifactStore::new(&conn);
            let conv = Id::new();
            let applied = diagram_op(&store, conv, content);
            assert_eq!(
                store.latest(applied.artifact_id).unwrap().content,
                DIAGRAM,
                "case {i}"
            );
            assert_eq!(applied.notes.len(), 1, "case {i}");
            // The note says which fence it was.
            let opener: String = content
                .trim()
                .lines()
                .next()
                .unwrap()
                .trim()
                .chars()
                .take(24)
                .collect();
            assert!(
                applied.notes[0].contains(&opener),
                "case {i}: {}",
                applied.notes[0]
            );
        }
    }

    #[test]
    fn the_fences_language_word_left_at_the_start_is_taken_off_and_the_model_is_told() {
        for (i, content) in [
            format!("mermaid {}", DIAGRAM.replace('\n', " ; ")),
            format!("mermaid\n{DIAGRAM}"),
            format!("Mermaid {DIAGRAM}"),
            format!("```mermaid\nmermaid\n{DIAGRAM}\n```"),
        ]
        .iter()
        .enumerate()
        {
            let conn = db();
            let store = ArtifactStore::new(&conn);
            let applied = diagram_op(&store, Id::new(), content);
            let stored = store.latest(applied.artifact_id).unwrap().content;
            assert!(
                stored.starts_with("graph") || stored.starts_with("flowchart"),
                "case {i}: {stored}"
            );
            assert!(
                applied.notes.iter().any(|n| n.contains("`mermaid`")),
                "case {i}: {:?}",
                applied.notes
            );
        }
        // A diagram that merely mentions the word, or is only the word, is left alone.
        assert_eq!(strip_mermaid_word("graph TD\nA[mermaid] --> B"), None);
        assert_eq!(strip_mermaid_word("mermaid"), None);
        assert_eq!(strip_mermaid_word("mermaidish graph TD"), None);
    }

    #[test]
    fn half_a_fence_is_never_taken_off() {
        // A lone opener, a lone closer, a closer shorter than the opener, a different kind of
        // fence at each end, and an inline ```code```: all left as written, with no note.
        for (i, content) in [
            format!("```mermaid\n{DIAGRAM}"),
            format!("{DIAGRAM}\n```"),
            format!("````mermaid\n{DIAGRAM}\n```"),
            format!("```mermaid\n{DIAGRAM}\n~~~"),
            "```graph TD```".to_owned(),
        ]
        .iter()
        .enumerate()
        {
            let conn = db();
            let store = ArtifactStore::new(&conn);
            let applied = diagram_op(&store, Id::new(), content);
            assert_eq!(
                store.latest(applied.artifact_id).unwrap().content,
                content.trim(),
                "case {i}"
            );
            assert!(applied.notes.is_empty(), "case {i}");
        }
    }

    /// The two contents the owner's report shows (v1 to v6 of one chat): the source wrapped in a
    /// ```mermaid fence, the body indented under it and the closing fence indented by four spaces.
    #[test]
    fn the_owner_reported_diagrams_lose_their_fence_and_keep_their_lines() {
        let subgraphs = "```mermaid\n    graph TD\n        subgraph Training\n            A[Large Dataset of Text] --> B[Model]\n            B --> C[Identifies Patterns]\n        end\n        subgraph Generation\n            D[Prompt] --> E[Model]\n            E --> F[Generates Text]\n        end\n        subgraph Context\n            G[Previous Interactions] --> H[Model]\n            H --> I[Understands Context]\n        end\n        B -->|Learns from| C\n        E -->|Uses| C\n        H -->|Uses| I\n    ```";
        let flat = "```mermaid\n    graph TD\n        A[Large Dataset of Text] --> B[Model]\n        B --> C[Identifies Patterns]\n        D[Prompt] --> E[Model]\n        E --> F[Generates Text]\n        G[Previous Interactions] --> H[Model]\n        H --> I[Understands Context]\n        B -->|Learns from| C\n        E -->|Uses| C\n        H -->|Uses| I\n    ```";
        for (name, content) in [("subgraphs", subgraphs), ("flat", flat)] {
            let conn = db();
            let store = ArtifactStore::new(&conn);
            let applied = diagram_op(&store, Id::new(), content);
            let stored = store.latest(applied.artifact_id).unwrap().content;
            assert!(stored.starts_with("graph TD\n"), "{name}: {stored:?}");
            assert!(!stored.contains("```"), "{name}");
            // Every line after the type is the model's own, indentation and all.
            let body: Vec<&str> = content
                .lines()
                .skip(2)
                .take_while(|l| l.trim() != "```")
                .collect();
            assert_eq!(stored.lines().skip(1).collect::<Vec<_>>(), body, "{name}");
            assert_eq!(applied.notes.len(), 1, "{name}");
        }
    }

    #[test]
    fn a_diagram_without_a_fence_is_stored_as_written_with_no_note() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let applied = diagram_op(&store, Id::new(), DIAGRAM);
        assert_eq!(store.latest(applied.artifact_id).unwrap().content, DIAGRAM);
        assert!(applied.notes.is_empty());
        assert_eq!(strip_diagram_fence("graph TD\n  A --> B"), None);
    }

    #[test]
    fn rewrite_and_update_take_the_fence_off_too_and_other_types_are_left_alone() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = diagram_op(&store, conv, DIAGRAM).artifact_id;
        let r = store
            .apply(
                conv,
                &ArtifactOp::Rewrite {
                    design: None,
                    id,
                    path: None,
                    content: format!("```mermaid\n{DIAGRAM}\n```"),
                    capabilities: None,
                },
                &OpContext::model(None),
            )
            .unwrap();
        assert_eq!(r.version.n, 2);
        assert_eq!(store.latest(id).unwrap().content, DIAGRAM);
        assert_eq!(r.notes.len(), 1);
        // A patch whose result is fenced leaves a diagram without the fence.
        let u = update(
            &store,
            conv,
            id,
            DIAGRAM,
            &format!("```mermaid\n{DIAGRAM}\n```"),
        )
        .unwrap();
        assert_eq!(u.version.n, 3);
        assert_eq!(store.latest(id).unwrap().content, DIAGRAM);
        assert_eq!(u.notes.len(), 1);
        // A page's own backticks are never touched.
        let page = create(&store, conv, "```mermaid\n<p>x</p>\n```");
        assert!(
            store
                .latest(page)
                .unwrap()
                .content
                .starts_with("```mermaid")
        );
    }

    fn model_create(
        store: &ArtifactStore<'_>,
        artifact_type: ArtifactType,
        content: &str,
        capabilities: Vec<ArtifactCapability>,
    ) -> Result<Applied> {
        store.apply(
            Id::new(),
            &ArtifactOp::Create {
                design: None,
                capabilities,
                files: Vec::new(),
                artifact_type,
                title: "Meal Plan".into(),
                content: content.into(),
            },
            &OpContext::model(None),
        )
    }

    #[test]
    fn markdown_that_is_one_json_object_is_refused_and_says_what_to_do() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let json = r#"{"title": "Plan", "sections": [{"heading": "Meal Plan"}]}"#;
        let e = model_create(&store, ArtifactType::Markdown, json, vec![]).unwrap_err();
        let text = e.to_string();
        assert!(
            text.contains("JSON object") && text.contains("type `doc`"),
            "{text}"
        );
        assert!(!text.contains("Meal Plan"), "the text isn't echoed: {text}");
        // Real markdown, and markdown that merely mentions braces, are kept.
        for ok in [
            "# Plan\n\n- eggs",
            "{not json} is fine",
            "[1, 2]",
            "{\"a\": 1} and more",
        ] {
            model_create(&store, ArtifactType::Markdown, ok, vec![]).unwrap();
        }
        // Code in JSON is code, not markdown.
        model_create(
            &store,
            ArtifactType::Code {
                language: "json".into(),
            },
            json,
            vec![],
        )
        .unwrap();
    }

    #[test]
    fn the_update_path_keeps_the_same_two_rules() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let made = |ty, content: &str, caps| {
            store
                .apply(
                    conv,
                    &ArtifactOp::Create {
                        design: None,
                        capabilities: caps,
                        files: Vec::new(),
                        artifact_type: ty,
                        title: "T".into(),
                        content: content.into(),
                    },
                    &OpContext::user(),
                )
                .unwrap()
                .artifact_id
        };
        // Markdown turned into a JSON object by an edit, or by a rewrite, is refused.
        let md = made(ArtifactType::Markdown, "# Plan\nTODO", vec![]);
        let edit = |old: &str, new: &str| {
            store.apply(
                conv,
                &ArtifactOp::Update {
                    id: md,
                    path: None,
                    old_str: old.into(),
                    new_str: new.into(),
                },
                &OpContext::model(None),
            )
        };
        assert!(edit("# Plan\nTODO", "{\"a\": 1}").is_err());
        edit("TODO", "- eggs").unwrap();
        let rewrite = |content: &str, caps: Option<Vec<ArtifactCapability>>, id| {
            store.apply(
                conv,
                &ArtifactOp::Rewrite {
                    design: None,
                    id,
                    path: None,
                    content: content.into(),
                    capabilities: caps,
                },
                &OpContext::model(None),
            )
        };
        assert!(rewrite("{\"a\": 1}", None, md).is_err());
        // Capabilities on a code artifact are refused on a rewrite; none passes, even on an
        // artifact an older version stored with some.
        let code = made(
            ArtifactType::Code {
                language: "text".into(),
            },
            "x",
            vec![ArtifactCapability::Storage],
        );
        let e = rewrite("y", Some(vec![ArtifactCapability::Storage]), code).unwrap_err();
        assert!(matches!(e, ArtifactError::CapabilitiesNeedCode), "{e}");
        rewrite("y", None, code).unwrap();
        rewrite("z", Some(vec![]), code).unwrap();
    }

    #[test]
    fn a_document_with_capabilities_is_refused_on_create_and_rewrite() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let doc = r#"{"schema":"almend.doc/1","title":"T","blocks":[{"type":"paragraph","content":[{"type":"text","text":"hi"}]}]}"#;
        let e = model_create(
            &store,
            ArtifactType::Doc,
            doc,
            vec![ArtifactCapability::Storage],
        )
        .unwrap_err();
        assert!(e.to_string().contains("takes no `capabilities`"), "{e}");
    }

    #[test]
    fn capabilities_on_an_artifact_that_runs_no_code_are_refused() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let storage = vec![ArtifactCapability::Storage];
        for ty in [
            ArtifactType::Code {
                language: "text".into(),
            },
            ArtifactType::Markdown,
            ArtifactType::Svg,
            ArtifactType::Mermaid,
        ] {
            let e = model_create(&store, ty, "x", storage.clone()).unwrap_err();
            assert!(matches!(e, ArtifactError::CapabilitiesNeedCode), "{e}");
        }
        for ty in [ArtifactType::Html, ArtifactType::React] {
            model_create(&store, ty, "x", storage.clone()).unwrap();
        }
    }

    #[test]
    fn create_writes_v1_without_parent() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let msg = Id::new();
        let applied = store
            .apply(
                conv,
                &ArtifactOp::Create {
                    design: None,
                    capabilities: Vec::new(),
                    files: Vec::new(),
                    artifact_type: ArtifactType::Code {
                        language: "rust".into(),
                    },
                    title: "main.rs".into(),
                    content: "fn main() {}".into(),
                },
                &OpContext::model(Some(msg)),
            )
            .unwrap();
        assert_eq!(applied.version.n, 1);
        assert_eq!(applied.version.parent_n, None);
        let a = store.get(applied.artifact_id).unwrap();
        assert_eq!(a.conversation_id, conv);
        assert_eq!(
            a.artifact_type,
            ArtifactType::Code {
                language: "rust".into()
            }
        );
        assert_eq!(a.versions.len(), 1);
        assert_eq!(a.versions[0].message_id, Some(msg));
        assert_eq!(a.versions[0].author, Author::Model);
        assert!(a.versions[0].created_at.ends_with('Z'));
    }

    #[test]
    fn update_with_one_match_appends_version() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "<h1>Hello</h1><p>world</p>");
        let applied = update(&store, conv, id, "Hello", "Hi").unwrap();
        assert_eq!(applied.version.n, 2);
        assert_eq!(applied.version.parent_n, Some(1));
        assert_eq!(applied.version.content, "<h1>Hi</h1><p>world</p>");
        // v1 is untouched.
        assert_eq!(
            store.version(id, 1).unwrap().content,
            "<h1>Hello</h1><p>world</p>"
        );
        assert_eq!(store.latest(id).unwrap().n, 2);
    }

    #[test]
    fn a_deck_with_an_id_and_layout_left_out_is_stored_whole_and_the_result_says_so() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let deck = r#"{"schema":"almend.slides/1","lang":"en","title":"Deck","theme":"ink","slides":[{"layout":"title","title":"Hello"},{"title":"Points","bullets":["a"]}]}"#;
        let applied = store
            .create(
                Id::new(),
                &ArtifactType::Slides,
                "Deck",
                deck,
                &[],
                &[],
                &OpContext::model(None),
            )
            .unwrap();
        let stored = store.latest(applied.artifact_id).unwrap().content;
        assert!(
            stored.contains(r#""id":"s1""#) && stored.contains(r#""layout":"content""#),
            "{stored}"
        );
        let notes = applied.notes.join("\n");
        assert!(
            notes.contains("slides[1]: no `layout`, read as `content`"),
            "{notes}"
        );
        assert!(
            notes.contains("no `id`, given: slides[0] `s1`, slides[1] `s2`"),
            "{notes}"
        );
    }

    #[test]
    fn replace_lines_at_refuses_every_typed_artifact_and_writes_nothing() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let doc = r#"{"schema":"almend.doc/1","lang":"en","title":"T","blocks":[{"type":"paragraph","content":[{"type":"text","text":"hi"}]}]}"#;
        let deck = r#"{"schema":"almend.slides/1","lang":"en","title":"Deck","theme":"ink","slides":[{"id":"s1","layout":"title","title":"Hello"}]}"#;
        let sheet = r#"{"schema":"almend.sheet/1","lang":"en","title":"T","sheets":[{"name":"S","cells":{"A1":{"t":"number","v":1}}}]}"#;
        for (ty, content) in [
            (ArtifactType::Doc, doc),
            (ArtifactType::Slides, deck),
            (ArtifactType::Sheet, sheet),
        ] {
            let id = store
                .apply(
                    conv,
                    &ArtifactOp::Create {
                        design: None,
                        capabilities: Vec::new(),
                        files: Vec::new(),
                        artifact_type: ty.clone(),
                        title: "Typed".into(),
                        content: content.into(),
                    },
                    &OpContext::model(None),
                )
                .unwrap()
                .artifact_id;
            // The stored JSON is one line, so line 1 is all of it.
            let stored = store.latest(id).unwrap().content;
            for new_text in ["not json", "{}"] {
                let e = store
                    .replace_lines_at(
                        1,
                        conv,
                        id,
                        1,
                        1,
                        &stored,
                        new_text,
                        &OpContext::model(None),
                        &|_| Ok(()),
                    )
                    .unwrap_err();
                assert!(matches!(e, ArtifactError::InvalidDoc(_)), "{ty:?}: {e}");
                assert!(e.to_string().contains("can't be repaired by lines"), "{e}");
            }
            assert_eq!(store.latest(id).unwrap().n, 1, "{ty:?}");
            assert_eq!(store.latest(id).unwrap().content, stored);
        }
    }

    #[test]
    fn replace_lines_at_saves_the_callers_splice_only_on_the_version_it_was_made_from() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "a\n  );\nb\n  );\nc");
        let ctx = OpContext::model(None);
        // A line that occurs twice is no trouble: the lines are named, not searched for.
        let a = store
            .replace_lines_at(1, conv, id, 4, 4, "  );", "  ));", &ctx, &|_| Ok(()))
            .unwrap();
        assert_eq!(a.version.n, 2);
        assert_eq!(a.version.content, "a\n  );\nb\n  ));\nc");
        // From a version that has moved: refused, and nothing is written.
        let err = store
            .replace_lines_at(1, conv, id, 1, 1, "a", "z", &ctx, &|_| Ok(()))
            .unwrap_err();
        assert!(
            matches!(
                err,
                ArtifactError::VersionMoved {
                    base: 1,
                    latest: 2,
                    ..
                }
            ),
            "{err:?}"
        );
        // Lines that no longer read as expected, or are out of range, are refused.
        for (f, t, old) in [(1, 1, "x"), (4, 9, "  ));"), (0, 1, "a")] {
            let e = store
                .replace_lines_at(2, conv, id, f, t, old, "z", &ctx, &|_| Ok(()))
                .unwrap_err();
            assert!(matches!(e, ArtifactError::RegionChanged { .. }), "{e:?}");
        }
        // A change that changes nothing is not a version, and deleting lines works.
        assert!(matches!(
            store
                .replace_lines_at(2, conv, id, 1, 1, "a", "a", &ctx, &|_| Ok(()))
                .unwrap_err(),
            ArtifactError::NoChange
        ));
        let d = store
            .replace_lines_at(2, conv, id, 2, 3, "  );\nb", "", &ctx, &|_| Ok(()))
            .unwrap();
        assert_eq!(d.version.content, "a\n  ));\nc");
        assert_eq!(store.latest(id).unwrap().n, 3);
        // The gate is asked inside the write, and a refusal writes nothing.
        let e = store
            .replace_lines_at(
                3,
                conv,
                id,
                1,
                1,
                "a",
                "q",
                &ctx,
                &|_| Err("revoked".into()),
            )
            .unwrap_err();
        assert!(matches!(e, ArtifactError::Blocked(_)), "{e:?}");
        assert_eq!(store.latest(id).unwrap().n, 3);
    }

    #[test]
    fn update_with_zero_matches_fails_and_writes_nothing() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "<h1>Hello</h1>");
        let err = update(&store, conv, id, "hello", "x").unwrap_err();
        assert!(
            matches!(err, ArtifactError::NoMatch { n: 1, .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("artifact_view"));
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
    }

    #[test]
    fn update_with_many_matches_fails_with_count() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "<li>a</li><li>b</li><li>c</li>");
        let err = update(&store, conv, id, "<li>", "<li class=x>").unwrap_err();
        assert!(
            matches!(err, ArtifactError::AmbiguousMatch { count: 3, n: 1, .. }),
            "{err:?}"
        );
        assert!(err.to_string().contains("3 times"));
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
    }

    #[test]
    fn update_counts_overlapping_matches() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "xaaay");
        let err = update(&store, conv, id, "aa", "b").unwrap_err();
        assert!(matches!(
            err,
            ArtifactError::AmbiguousMatch { count: 2, .. }
        ));
    }

    #[test]
    fn an_ambiguous_update_shows_where_the_matches_are() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(
            &store,
            conv,
            "<title>Weekly plan</title>\n<h1>Weekly plan</h1>\n",
        );
        let msg = update(&store, conv, id, "Weekly plan", "Quarterly plan")
            .unwrap_err()
            .to_string();
        assert!(msg.contains("2 times"), "{msg}");
        assert!(msg.contains("1: <title>Weekly plan</title>"), "{msg}");
        assert!(msg.contains("2: <h1>Weekly plan</h1>"), "{msg}");
    }

    fn page_of(lines: usize) -> String {
        (0..lines)
            .map(|i| format!("  const value{i} = compute({i}) + offset;"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    }

    #[test]
    fn an_update_that_carries_the_whole_page_is_refused_and_changes_nothing() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let page = page_of(40);
        let id = create(&store, conv, &page);
        // old_str is one small piece; new_str is the whole corrected page.
        let err = update(
            &store,
            conv,
            id,
            "  const value3 = compute(3) + offset;",
            &page,
        )
        .unwrap_err();
        assert!(matches!(err, ArtifactError::RepeatsPage { .. }), "{err:?}");
        assert!(err.to_string().contains("only its replacement"), "{err}");
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
    }

    #[test]
    fn an_update_that_reuses_common_lines_is_not_refused() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let page = format!("{}\nfunction old() {{\n  return null;\n}}\n", page_of(30));
        let id = create(&store, conv, &page);
        // A new function made of lines the page already has in a few places (braces, a return,
        // two real lines) and of new ones: seven of ten distinct lines are new.
        let new = "function added() {\n  const value1 = compute(1) + offset;\n  const value2 = compute(2) + offset;\n  const fresh = load(\"data\");\n  const second = parse(fresh, offset);\n  const third = merge(second, fresh);\n  const total = sum(third, second);\n  return null;\n}\n";
        let ok = update(
            &store,
            conv,
            id,
            "function old() {\n  return null;\n}\n",
            new,
        )
        .unwrap();
        assert_eq!(ok.version.n, 2);
        assert!(ok.version.content.contains("function added()"));
        // Replacing a block with a slightly changed copy of itself is an edit, not a repeat.
        let block = "  const value10 = compute(10) + offset;\n";
        update(
            &store,
            conv,
            id,
            block,
            "  const value10 = compute(10) * offset;\n",
        )
        .unwrap();
    }

    #[test]
    fn a_saved_update_returns_its_changed_lines_numbered() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let text = (1..=20)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let id = create(&store, conv, &text);
        let ap = update(&store, conv, id, "line 10", "line ten\nline ten and a half").unwrap();
        let changed = ap.changed.unwrap();
        assert!(changed.starts_with("Lines 7-14 now read"), "{changed}");
        assert!(
            changed.contains("10| line ten\n11| line ten and a half\n12| line 11\n"),
            "{changed}"
        );
        assert!(!changed.contains("6| line 6"), "{changed}");
    }

    #[test]
    fn update_handles_multibyte_text() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "سلام 👋 world");
        let v = update(&store, conv, id, "👋", "🌍").unwrap();
        assert_eq!(v.version.content, "سلام 🌍 world");
        assert!(matches!(
            update(&store, conv, id, "", "x").unwrap_err(),
            ArtifactError::EmptyOldStr
        ));
    }

    #[test]
    fn update_applies_against_latest_version() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "one");
        update(&store, conv, id, "one", "two").unwrap();
        // "one" is gone in v2, so patching it again is a no-match against v2.
        let err = update(&store, conv, id, "one", "three").unwrap_err();
        assert!(matches!(err, ArtifactError::NoMatch { n: 2, .. }));
        let v3 = update(&store, conv, id, "two", "three").unwrap();
        assert_eq!((v3.version.n, v3.version.parent_n), (3, Some(2)));
    }

    #[test]
    fn rewrite_replaces_content() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "old");
        let v = store
            .apply(
                conv,
                &ArtifactOp::Rewrite {
                    design: None,
                    capabilities: None,
                    path: None,
                    id,
                    content: "new".into(),
                },
                &OpContext::model(None),
            )
            .unwrap();
        assert_eq!((v.version.n, v.version.parent_n), (2, Some(1)));
        assert_eq!(store.latest(id).unwrap().content, "new");
    }

    #[test]
    fn rollback_is_a_new_version_pointing_at_the_restored_one() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "v1");
        update(&store, conv, id, "v1", "v2").unwrap();
        update(&store, conv, id, "v2", "v3").unwrap();
        let rb = store.rollback(conv, id, 1, &OpContext::user()).unwrap();
        assert_eq!(rb.version.n, 4);
        assert_eq!(rb.version.parent_n, Some(1));
        assert_eq!(rb.version.content, "v1");
        assert_eq!(rb.version.author, Author::User);
        let a = store.get(id).unwrap();
        let contents: Vec<_> = a.versions.iter().map(|v| v.content.as_str()).collect();
        assert_eq!(contents, ["v1", "v2", "v3", "v1"]);
        assert_eq!(a.latest().unwrap().n, 4);
        // Patching after a rollback works on the restored content.
        let v5 = update(&store, conv, id, "v1", "v5").unwrap();
        assert_eq!((v5.version.n, v5.version.parent_n), (5, Some(4)));
    }

    #[test]
    fn rollback_to_missing_version_fails() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "v1");
        let err = store.rollback(conv, id, 7, &OpContext::user()).unwrap_err();
        assert!(matches!(err, ArtifactError::VersionNotFound { n: 7, .. }));
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
    }

    #[test]
    fn versions_are_append_only_in_sql() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "v1");
        let err = conn
            .execute(
                "UPDATE artifact_versions SET content = 'hacked' WHERE artifact_id = ?1",
                [id.to_string()],
            )
            .unwrap_err();
        assert!(err.to_string().contains("append-only"));
    }

    #[test]
    fn ops_on_other_conversations_or_unknown_ids_are_not_found() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let (conv_a, conv_b) = (Id::new(), Id::new());
        let id = create(&store, conv_a, "secret");
        let err = update(&store, conv_b, id, "secret", "x").unwrap_err();
        // Another chat's id is no id here, and the answer names none of that chat's ids.
        assert!(matches!(&err, ArtifactError::NotInChat { known, .. } if known.is_empty()));
        assert!(err.to_string().contains("make one with artifact_create"));
        let err = store
            .apply(
                conv_a,
                &ArtifactOp::Rewrite {
                    design: None,
                    capabilities: None,
                    path: None,
                    id: Id::new(),
                    content: "x".into(),
                },
                &OpContext::model(None),
            )
            .unwrap_err();
        // An invented id: the answer names the id this chat really has.
        assert!(matches!(&err, ArtifactError::NotInChat { known, .. } if known.len() == 1));
        assert!(err.to_string().contains(&id.to_string()), "{err}");
        assert!(matches!(
            store.get(Id::new()).unwrap_err(),
            ArtifactError::NotFound { .. }
        ));
    }

    #[test]
    fn list_returns_conversation_artifacts_in_creation_order() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let (conv, other) = (Id::new(), Id::new());
        let a = create(&store, conv, "a");
        let b = create(&store, conv, "b");
        create(&store, other, "c");
        update(&store, conv, b, "b", "bb").unwrap();
        let list = store.list(conv).unwrap();
        let ids: Vec<_> = list.iter().map(|s| s.id).collect();
        assert_eq!(ids, [a, b]);
        assert_eq!(list[1].latest_n, 2);
        assert!(store.list(Id::new()).unwrap().is_empty());
    }

    #[test]
    fn rollback_checks_the_conversation() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let (conv, other) = (Id::new(), Id::new());
        let id = create(&store, conv, "v1");
        update(&store, conv, id, "v1", "v2").unwrap();
        let err = store
            .rollback(other, id, 1, &OpContext::user())
            .unwrap_err();
        assert!(matches!(err, ArtifactError::NotFound { .. }));
        assert_eq!(store.get(id).unwrap().versions.len(), 2);
    }

    fn make(
        s: &ArtifactStore<'_>,
        conv: Id,
        ty: &ArtifactType,
        content: &str,
        ctx: &OpContext,
    ) -> Result<Applied> {
        s.create(conv, ty, "T", content, &[], &[], ctx)
    }

    #[test]
    fn a_page_that_uses_browser_storage_is_refused_and_told_what_to_use() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let m = OpContext::model(None);
        for (ty, code) in [
            (
                ArtifactType::React,
                "const t = JSON.parse(window.localStorage.getItem('t'))",
            ),
            (
                ArtifactType::Html,
                "<script>sessionStorage.setItem('a','b')</script>",
            ),
            (ArtifactType::Html, "<script>indexedDB.open('x')</script>"),
            (
                ArtifactType::Svg,
                "<script>document.cookie = 'a=b'</script>",
            ),
        ] {
            let e = make(&s, conv, &ty, code, &m).unwrap_err().to_string();
            assert!(
                e.contains("almend.storage") && e.contains("does not work"),
                "{e}"
            );
        }
        assert!(
            s.list(conv).unwrap().is_empty(),
            "a refused create stores nothing"
        );

        // A name that only contains one of them is not one; the real API is fine.
        for code in [
            "const mylocalStorage = 1; const localStorageKey = 2; document.cookies",
            "window.almend.storage.get('k')",
        ] {
            make(&s, conv, &ArtifactType::React, code, &m).unwrap();
        }
        // Prose and code in other types may name it; a person's own edit is not checked.
        make(&s, conv, &ArtifactType::Markdown, "use localStorage", &m).unwrap();
        make(
            &s,
            conv,
            &ArtifactType::Code {
                language: "js".into(),
            },
            "localStorage.x",
            &m,
        )
        .unwrap();
        make(
            &s,
            conv,
            &ArtifactType::Html,
            "<script>localStorage.x</script>",
            &OpContext::user(),
        )
        .unwrap();
    }

    /// The Snake game of #2048: v1 is a page whose script throws; the "fix" saved plain
    /// JavaScript as the page. The store refuses it, by update and by rewrite, and keeps v1.
    #[test]
    fn a_fix_that_turns_the_page_into_bare_javascript_is_refused_and_v1_stays() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let m = OpContext::model(None);
        let v1 = "<!doctype html>\n<html><body><canvas id=\"c\"></canvas>\n<script>\nctx.nothere.x = 1;\n</script></body></html>\n";
        let a = make(&s, conv, &ArtifactType::Html, v1, &m).unwrap();
        let id = a.artifact_id;
        let bare =
            "const ctx = document.getElementById('c').getContext('2d');\nsetInterval(tick, 100);\n";
        let err = s.rewrite(conv, id, None, bare, None, &m).unwrap_err();
        assert!(matches!(err, ArtifactError::ShapeRefused(_)), "{err:?}");
        assert!(err.to_string().contains("<script> tag"), "{err}");
        // An update that swaps the whole page for the code is the same refusal.
        let err = s
            .update(conv, id, None, v1.trim_end(), bare.trim_end(), &m)
            .unwrap_err();
        assert!(matches!(err, ArtifactError::ShapeRefused(_)), "{err:?}");
        assert_eq!(s.latest(id).unwrap().n, 1);
        // The honest fix, a change inside the script, is saved.
        s.update(
            conv,
            id,
            None,
            "ctx.nothere.x = 1;",
            "const ctx = document.getElementById('c').getContext('2d');",
            &m,
        )
        .unwrap();
        assert_eq!(s.latest(id).unwrap().n, 2);
        // A person's own edit is not checked.
        s.rewrite(conv, id, None, bare, None, &OpContext::user())
            .unwrap();
    }

    #[test]
    fn rewrite_update_and_files_are_checked_too() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let m = OpContext::model(None);
        let a = make(&s, conv, &ArtifactType::Html, "<p>hi</p>", &m).unwrap();
        let id = a.artifact_id;
        assert!(matches!(
            s.rewrite(conv, id, None, "<script>localStorage.a</script>", None, &m),
            Err(ArtifactError::BrowserStorage {
                api: "localStorage"
            })
        ));
        assert!(matches!(
            s.update(
                conv,
                id,
                None,
                "hi",
                "<script>sessionStorage.a</script>",
                &m
            ),
            Err(ArtifactError::BrowserStorage {
                api: "sessionStorage"
            })
        ));
        assert_eq!(s.get(id).unwrap().versions.len(), 1, "nothing was written");
        s.update(conv, id, None, "hi", "window.almend.storage", &m)
            .unwrap();

        let file = ArtifactFile {
            path: "index.tsx".into(),
            body: FileBody::Text("localStorage.setItem('a','b')".into()),
        };
        let e = s
            .create(conv, &ArtifactType::React, "T", "", &[file], &[], &m)
            .unwrap_err();
        assert!(matches!(e, ArtifactError::BrowserStorage { .. }), "{e}");
    }

    #[test]
    fn an_old_str_that_differs_only_in_indentation_is_found_once_and_said_so() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let m = OpContext::model(None);
        let file = "export default function A() {\n  const [a, setA] = useState(1);\n  const [b, setB] = useState(2);\n  return <p>{a}</p>;\n}\n";
        let id = make(&s, conv, &ArtifactType::React, file, &m)
            .unwrap()
            .artifact_id;
        // The model wrote four spaces; the file has two.
        let r = s
            .update(
                conv,
                id,
                None,
                "    const [a, setA] = useState(1);",
                "    const [a, setA] = useState(5);\n    const [c, setC] = useState(3);",
                &m,
            )
            .unwrap();
        assert!(
            r.notes[0].contains("matched once the indentation and trailing spaces were ignored"),
            "{:?}",
            r.notes
        );
        assert_eq!(
            r.version.content,
            "export default function A() {\n  const [a, setA] = useState(5);\n  const [c, setC] = useState(3);\n  const [b, setB] = useState(2);\n  return <p>{a}</p>;\n}\n"
        );
        // Text that is not there at all is still an error, and so is a loose match found twice.
        assert!(matches!(
            s.update(conv, id, None, "const [zz] = 1;", "x", &m),
            Err(ArtifactError::NoMatch { .. })
        ));
        // Found loosely twice (and not at all exactly): ambiguous, and nothing is written.
        let two = make(
            &s,
            conv,
            &ArtifactType::React,
            "  a(1);\nb();\n  a(1);\n",
            &m,
        )
        .unwrap()
        .artifact_id;
        assert!(matches!(
            s.update(conv, two, None, "    a(1);", "    a(2);", &m),
            Err(ArtifactError::AmbiguousMatch { count: 2, .. })
        ));
        assert_eq!(s.get(two).unwrap().versions.len(), 1);
    }

    #[test]
    fn writes_nest_inside_a_callers_transaction() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        let id = create(&store, conv, "v1");
        // A failed write inside the caller's transaction rolls back only itself.
        assert!(update(&store, conv, id, "missing", "x").is_err());
        update(&store, conv, id, "v1", "v2").unwrap();
        assert!(!conn.is_autocommit());
        conn.execute_batch("ROLLBACK").unwrap();
        // The caller rolled back, so nothing was kept.
        assert!(store.list(conv).unwrap().is_empty());
    }

    /// A file database (two connections need one); removed on drop.
    struct TempDb(std::path::PathBuf);
    impl TempDb {
        fn new(journal_mode: &str) -> Self {
            let path = std::env::temp_dir().join(format!("dn-artifacts-test-{}.db", Id::new()));
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "journal_mode", journal_mode)
                .unwrap();
            for m in migrations() {
                conn.execute_batch(m).unwrap();
            }
            Self(path)
        }
        fn open(&self) -> Connection {
            Connection::open(&self.0).unwrap()
        }
    }
    impl Drop for TempDb {
        fn drop(&mut self) {
            for ext in ["", "-wal", "-shm", "-journal"] {
                let _ = std::fs::remove_file(format!("{}{ext}", self.0.display()));
            }
        }
    }

    #[test]
    fn failed_commit_rolls_back_and_leaves_no_open_transaction() {
        // Rollback-journal mode: COMMIT needs an exclusive lock, so a reader holding a shared
        // lock makes it fail with SQLITE_BUSY.
        let db = TempDb::new("DELETE");
        let writer = db.open();
        writer.busy_timeout(std::time::Duration::ZERO).unwrap();
        let reader = db.open();
        reader
            .execute_batch("BEGIN; SELECT COUNT(*) FROM artifact_artifacts;")
            .unwrap();
        let store = ArtifactStore::new(&writer);
        let conv = Id::new();
        let err = store
            .create(
                conv,
                &ArtifactType::Html,
                "t",
                "x",
                &[],
                &[],
                &OpContext::user(),
            )
            .unwrap_err();
        assert!(err.to_string().contains("locked"), "{err}");
        assert!(
            writer.is_autocommit(),
            "transaction left open after failed COMMIT"
        );
        reader.execute_batch("COMMIT").unwrap();
        assert!(store.list(conv).unwrap().is_empty());
        // The connection is usable again.
        store
            .create(
                conv,
                &ArtifactType::Html,
                "t",
                "x",
                &[],
                &[],
                &OpContext::user(),
            )
            .unwrap();
    }

    #[test]
    fn writes_take_the_write_lock_before_reading() {
        // WAL mode. Another connection holds the write lock and commits a change while our
        // update waits. With BEGIN IMMEDIATE our update waits for the lock and then reads fresh
        // data, so it succeeds. With a DEFERRED transaction it would read a stale snapshot first
        // and fail with SQLITE_BUSY_SNAPSHOT when upgrading to write.
        let db = TempDb::new("WAL");
        let conv = Id::new();
        let (a, b) = {
            let c = db.open();
            let s = ArtifactStore::new(&c);
            (create(&s, conv, "a1"), create(&s, conv, "b1"))
        };
        let other = db.open();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        ArtifactStore::new(&other)
            .rewrite(conv, b, None, "b2", None, &OpContext::user())
            .unwrap();
        let path = db.0.clone();
        let handle = std::thread::spawn(move || {
            let conn = Connection::open(path).unwrap();
            conn.busy_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            ArtifactStore::new(&conn)
                .update(conv, a, None, "a1", "a2", &OpContext::user())
                .map(|v| v.version.n)
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        other.execute_batch("COMMIT").unwrap();
        assert_eq!(handle.join().unwrap().unwrap(), 2);
    }

    #[test]
    fn versions_cannot_be_deleted_but_cascade_with_their_artifact() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "v1");
        let err = conn
            .execute(
                "DELETE FROM artifact_versions WHERE artifact_id = ?1",
                [id.to_string()],
            )
            .unwrap_err();
        assert!(err.to_string().contains("append-only"));
        conn.execute(
            "DELETE FROM artifact_artifacts WHERE id = ?1",
            [id.to_string()],
        )
        .unwrap();
        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM artifact_versions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn deletes_a_conversation_or_everything() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let (a, b) = (Id::new(), Id::new());
        let x = create(&store, a, "x");
        store
            .update(a, x, None, "x", "y", &OpContext::model(None))
            .unwrap();
        create(&store, a, "z");
        let kept = create(&store, b, "w");
        assert_eq!(store.counts().unwrap(), (3, 4));

        assert_eq!(store.delete_conversation(a).unwrap(), 2);
        assert!(store.list(a).unwrap().is_empty());
        assert!(store.get(kept).is_ok());
        assert_eq!(store.counts().unwrap(), (1, 1));

        assert_eq!(store.delete_all().unwrap(), 1);
        assert_eq!(store.counts().unwrap(), (0, 0));
    }

    #[test]
    fn delete_all_also_clears_versions_without_foreign_keys() {
        let conn = db();
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        let store = ArtifactStore::new(&conn);
        create(&store, Id::new(), "x");
        store.delete_all().unwrap();
        assert_eq!(store.counts().unwrap(), (0, 0));
    }

    #[test]
    fn artifacts_and_versions_are_capped() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        for _ in 0..MAX_ARTIFACTS_PER_CONVERSATION {
            create(&store, conv, "x");
        }
        let err = store
            .create(conv, &ArtifactType::Html, "one more", "y", &[], &[], &ctx)
            .unwrap_err();
        assert!(
            matches!(
                err,
                ArtifactError::TooMany {
                    what: "artifacts",
                    ..
                }
            ),
            "{err}"
        );
        assert!(
            !err.to_string().contains("artifact_"),
            "no tool names: {err}"
        );
        // Another conversation is unaffected; one artifact's versions are capped too.
        let other = Id::new();
        let id = create(&store, other, "v1");
        for i in 2..=MAX_VERSIONS_PER_ARTIFACT {
            store
                .rewrite(other, id, None, &format!("v{i}"), None, &ctx)
                .unwrap();
        }
        let err = store
            .rewrite(other, id, None, "too many", None, &ctx)
            .unwrap_err();
        assert!(matches!(err, ArtifactError::TooMany { .. }), "{err}");
        let err = store
            .rollback(other, id, 1, &OpContext::user())
            .unwrap_err();
        assert!(matches!(err, ArtifactError::TooMany { .. }), "{err}");
        assert_eq!(store.latest(id).unwrap().n, MAX_VERSIONS_PER_ARTIFACT);
    }

    #[test]
    fn size_limits_are_enforced_with_clear_errors() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let big = "x".repeat(MAX_CONTENT_BYTES + 1);
        let err = store
            .create(conv, &ArtifactType::Html, "t", &big, &[], &[], &ctx)
            .unwrap_err();
        assert!(matches!(err, ArtifactError::TooLarge { .. }));
        assert!(err.to_string().contains("limited to"));
        let long_title = "t".repeat(MAX_TITLE_CHARS + 1);
        assert!(matches!(
            store
                .create(conv, &ArtifactType::Html, &long_title, "x", &[], &[], &ctx)
                .unwrap_err(),
            ArtifactError::TitleTooLong { .. }
        ));
        // The patched result is capped too, not only new_str.
        let id = create(
            &store,
            conv,
            &format!("a{}", "y".repeat(MAX_CONTENT_BYTES - 2)),
        );
        let err = update(&store, conv, id, "a", "aaaa").unwrap_err();
        assert!(matches!(err, ArtifactError::TooLarge { .. }));
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
    }

    #[test]
    fn crlf_is_normalised_so_patches_match() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = create(&store, conv, "a\r\nb\r\n");
        assert_eq!(store.latest(id).unwrap().content, "a\nb\n");
        let v = update(&store, conv, id, "a\r\nb", "c\r\nd").unwrap();
        assert_eq!(v.version.content, "c\nd\n");
    }
}

#[cfg(test)]
mod vector_tests {
    use super::tests::db;
    use super::*;

    /// Shared with `ui/artifact-sandbox` so both stores patch the same way.
    #[test]
    fn update_vectors() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../tests/vectors/update.json")).unwrap();
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        for case in v["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let created = store
                .create(
                    conv,
                    &ArtifactType::Markdown,
                    name,
                    case["content"].as_str().unwrap(),
                    &[],
                    &[],
                    &OpContext::user(),
                )
                .unwrap();
            let got = store.update(
                conv,
                created.artifact_id,
                None,
                case["old_str"].as_str().unwrap(),
                case["new_str"].as_str().unwrap(),
                &OpContext::user(),
            );
            let expect = &case["expect"];
            match (expect["ok"].as_str(), got) {
                (Some(want), Ok(a)) => assert_eq!(a.version.content, want, "{name}"),
                (None, Err(e)) => {
                    let code = match e {
                        ArtifactError::NoMatch { .. } => "no_match",
                        ArtifactError::AmbiguousMatch { count, .. } => {
                            assert_eq!(Some(count as u64), expect["count"].as_u64(), "{name}");
                            "ambiguous"
                        }
                        ArtifactError::EmptyOldStr => "empty_old_str",
                        other => panic!("{name}: unexpected {other:?}"),
                    };
                    assert_eq!(Some(code), expect["error"].as_str(), "{name}");
                }
                (_, got) => panic!("{name}: expected {expect}, got {got:?}"),
            }
        }
    }
}

#[cfg(test)]
mod origin_tests {
    use super::tests::db;
    use super::*;
    use dn_core::origin::{MARKER_EXPIRED, MARKER_REVOKED};

    fn mail() -> OriginId {
        OriginId::mcp("gmail").unwrap()
    }

    fn tagged_run(generation: u32, first_at_ms: i64) -> OpContext {
        OpContext::model(None).with_origins(Origins::one(
            mail(),
            Stamp {
                generation,
                first_at_ms,
            },
        ))
    }

    fn revoke(g: u32) -> Removal {
        Removal::Revoke {
            origin: mail(),
            up_to_generation: g,
        }
    }

    #[test]
    fn the_migration_allows_exactly_the_core_markers() {
        let m = migrations().join("\n");
        assert!(m.contains(&format!("'{MARKER_EXPIRED}'")));
        assert!(m.contains(&format!("'{MARKER_REVOKED}'")));
    }

    #[test]
    fn viewing_a_tagged_version_carries_its_origins() {
        let conn = db();
        let s = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = tagged_run(1, 1_000);
        let a = s
            .create(conv, &ArtifactType::Html, "T", "<p>x</p>", &[], &[], &ctx)
            .unwrap();
        assert!(
            s.view_origins(a.artifact_id)
                .unwrap()
                .get(&mail())
                .is_some()
        );
        let plain = s
            .create(
                conv,
                &ArtifactType::Html,
                "U",
                "<p>y</p>",
                &[],
                &[],
                &OpContext::model(None),
            )
            .unwrap();
        assert!(s.view_origins(plain.artifact_id).unwrap().is_empty());
    }

    #[test]
    fn removal_redacts_tagged_versions_in_place_and_resets_a_generated_title() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let a = s
            .create(
                conv,
                &ArtifactType::Markdown,
                "Alice's lease",
                "Lease ends May SECRET",
                &[],
                &[],
                &tagged_run(1, 10),
            )
            .unwrap();
        // The person edits it: the edit keeps the origin.
        let b = s
            .update(conv, a.artifact_id, None, "May", "June", &OpContext::user())
            .unwrap();
        assert_eq!(
            s.title_origins(a.artifact_id).unwrap().len(),
            1,
            "the generated title"
        );
        assert_eq!(
            s.version_origins(a.artifact_id, b.version.n).unwrap().len(),
            1
        );
        let mine = s
            .create(
                conv,
                &ArtifactType::Markdown,
                "Mine",
                "untagged",
                &[],
                &[],
                &OpContext::user(),
            )
            .unwrap();
        assert_eq!(
            remove_by_origin(&c, &revoke(0)).unwrap(),
            0,
            "a newer generation stays"
        );
        assert_eq!(
            remove_by_origin(&c, &revoke(1)).unwrap(),
            3,
            "two versions and the title"
        );
        let got = s.get(a.artifact_id).unwrap();
        assert_eq!(got.versions.len(), 2, "history keeps its place");
        assert!(got.versions.iter().all(|v| v.content == MARKER_REVOKED));
        assert_eq!(got.title, "Document");
        assert!(s.title_origins(a.artifact_id).unwrap().is_empty());
        assert_eq!(
            s.get(mine.artifact_id).unwrap().versions[0].content,
            "untagged"
        );
        assert_eq!(remove_by_origin(&c, &revoke(1)).unwrap(), 0, "idempotent");
        assert!(origins_present(&c).unwrap().is_empty());
        let leftovers: i64 = c
            .query_row(
                "SELECT (SELECT COUNT(*) FROM artifact_versions WHERE content LIKE '%SECRET%') + \
                 (SELECT COUNT(*) FROM artifact_artifacts WHERE title LIKE '%lease%')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn a_rollback_to_a_tagged_version_is_tagged_and_expiry_includes_the_exact_age() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let a = s
            .create(
                conv,
                &ArtifactType::Html,
                "Page",
                "<p>tagged</p>",
                &[],
                &[],
                &tagged_run(0, 1_000),
            )
            .unwrap();
        s.rewrite(
            conv,
            a.artifact_id,
            None,
            "<p>clean</p>",
            None,
            &OpContext::user(),
        )
        .unwrap();
        let back = s
            .rollback(conv, a.artifact_id, 1, &OpContext::user())
            .unwrap();
        assert_eq!(
            s.version_origins(a.artifact_id, back.version.n)
                .unwrap()
                .len(),
            1,
            "restoring tagged content restores its tag"
        );
        let expire = |before_ms| Removal::Expire {
            origin: mail(),
            before_ms,
        };
        assert_eq!(remove_by_origin(&c, &expire(999)).unwrap(), 0);
        assert!(remove_by_origin(&c, &expire(1_000)).unwrap() >= 3, "<=");
        let got = s.get(a.artifact_id).unwrap();
        assert!(got.versions.iter().all(|v| v.content == MARKER_EXPIRED));
        assert_eq!(got.title, "Web page");
    }

    #[test]
    fn the_trigger_allows_only_the_one_redaction() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let a = s
            .create(
                Id::new(),
                &ArtifactType::Markdown,
                "T",
                "text",
                &[],
                &[],
                &tagged_run(0, 1),
            )
            .unwrap();
        let id = a.artifact_id.to_string();
        let bad = [
            "UPDATE artifact_versions SET content = 'other' WHERE artifact_id = ?1",
            "UPDATE artifact_versions SET content = 'other', redacted_at = 'x', origins = NULL WHERE artifact_id = ?1",
            "UPDATE artifact_versions SET author = 'user' WHERE artifact_id = ?1",
        ];
        for sql in bad {
            assert!(c.execute(sql, [&id]).is_err(), "{sql}");
        }
        remove_by_origin(&c, &revoke(0)).unwrap();
        // Once redacted, nothing more: not even a second marker.
        assert!(
            c.execute(
                &format!(
                    "UPDATE artifact_versions SET content = '{MARKER_EXPIRED}', redacted_at = 'y' WHERE artifact_id = ?1"
                ),
                [&id]
            )
            .is_err()
        );
    }

    #[test]
    fn the_seed_seam_is_cleared_by_removal() {
        let c = db();
        seed_sentinel_for_tests(&c, Id::new(), &mail(), "SENTINEL-art").unwrap();
        remove_by_origin(&c, &revoke(0)).unwrap();
        let n: i64 = c
            .query_row(
                "SELECT (SELECT COUNT(*) FROM artifact_versions WHERE content LIKE '%SENTINEL%') + \
                 (SELECT COUNT(*) FROM artifact_artifacts WHERE title LIKE '%SENTINEL%')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
    }
}

#[cfg(test)]
mod multi_file_tests {
    use super::tests::db;
    use super::*;
    use dn_core::origin::MARKER_REVOKED;

    fn text(path: &str, t: &str) -> ArtifactFile {
        ArtifactFile {
            path: path.into(),
            body: FileBody::Text(t.into()),
        }
    }

    fn app() -> Vec<ArtifactFile> {
        vec![
            text(
                "index.tsx",
                "import Chart from './chart';\r\nexport default () => <Chart />;",
            ),
            text("chart.tsx", "export default () => <p>v1</p>;"),
            ArtifactFile {
                path: "img/dot.png".into(),
                body: FileBody::Base64("iVBORw==".into()),
            },
        ]
    }

    fn body<'v>(v: &'v ArtifactVersion, path: &str) -> &'v FileBody {
        &v.files.iter().find(|f| f.path == path).unwrap().body
    }

    /// The shape check is for the page (the entry file); another file of the artifact is not held
    /// to it.
    #[test]
    fn the_shape_check_applies_to_the_entry_file_and_not_to_the_others() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let a = s
            .create(conv, &ArtifactType::React, "App", "", &app(), &[], &ctx)
            .unwrap();
        let id = a.artifact_id;
        // chart.tsx is a helper: losing its default export is not the page losing its own.
        s.update(
            conv,
            id,
            Some("chart.tsx"),
            "export default () => <p>v1</p>;",
            "export const Chart = () => <p>v2</p>;",
            &ctx,
        )
        .unwrap();
        let err = s
            .update(
                conv,
                id,
                Some("index.tsx"),
                "export default () => <Chart />;",
                "export const Page = () => <Chart />;",
                &ctx,
            )
            .unwrap_err();
        assert!(matches!(err, ArtifactError::ShapeRefused(_)), "{err:?}");
    }

    #[test]
    fn create_patch_add_and_restore_files() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let a = s
            .create(conv, &ArtifactType::React, "App", "", &app(), &[], &ctx)
            .unwrap();
        let id = a.artifact_id;
        assert_eq!(a.version.content, "");
        // Text files get `\n` line endings, like single-file content.
        assert_eq!(
            body(&a.version, "index.tsx"),
            &FileBody::Text("import Chart from './chart';\nexport default () => <Chart />;".into())
        );
        // Stored and read back exactly.
        assert_eq!(s.latest(id).unwrap(), a.version);

        // A patch needs the file's path, and changes only that file.
        assert!(matches!(
            s.update(conv, id, None, "v1", "v2", &ctx),
            Err(ArtifactError::InvalidFiles(_))
        ));
        let v2 = s
            .update(conv, id, Some("chart.tsx"), "v1", "v2", &ctx)
            .unwrap();
        assert_eq!(
            body(&v2.version, "chart.tsx"),
            &FileBody::Text("export default () => <p>v2</p>;".into())
        );
        assert_eq!(
            body(&v2.version, "index.tsx"),
            body(&a.version, "index.tsx")
        );
        assert!(
            s.update(conv, id, Some("nope.tsx"), "a", "b", &ctx)
                .is_err()
        );
        assert!(
            s.update(conv, id, Some("img/dot.png"), "i", "j", &ctx)
                .is_err(),
            "binary"
        );

        // A blank `path` is no path: on several files it is refused like a missing one.
        for blank in ["", "  "] {
            assert!(matches!(
                s.update(conv, id, Some(blank), "a", "b", &ctx),
                Err(ArtifactError::InvalidFiles(_))
            ));
        }

        // A rewrite with a new path adds a file; the rules still hold.
        let v3 = s
            .rewrite(conv, id, Some("data/rows.csv"), "a,b\n1,2", None, &ctx)
            .unwrap();
        assert_eq!(v3.version.files.len(), 4);
        assert!(
            s.rewrite(conv, id, Some("../x.ts"), "", None, &ctx)
                .is_err()
        );
        assert!(
            s.rewrite(conv, id, Some("Chart.tsx"), "", None, &ctx)
                .is_err(),
            "same path ignoring case"
        );
        assert!(
            s.rewrite(conv, id, Some("img/dot.png"), "text", None, &ctx)
                .is_err(),
            "binary stays Base64"
        );
        assert!(s.rewrite(conv, id, None, "one file", None, &ctx).is_err());

        // Restoring v1 restores its file table.
        let r = s.rollback(conv, id, 1, &OpContext::user()).unwrap();
        assert_eq!(r.version.files, a.version.files);
        assert_eq!(r.version.parent_n, Some(1));
    }

    #[test]
    fn single_file_rules_are_unchanged() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let a = s
            .create(conv, &ArtifactType::Html, "P", "<p>a</p>", &[], &[], &ctx)
            .unwrap();
        assert!(a.version.files.is_empty());
        // The artifact's own entry name is allowed, with a note; another path is refused.
        let u = s
            .update(conv, a.artifact_id, Some("index.html"), "a", "b", &ctx)
            .unwrap();
        assert_eq!(u.version.content, "<p>b</p>");
        assert!(
            u.notes[0].contains("`index.html` was not needed"),
            "{:?}",
            u.notes
        );
        let r = s
            .rewrite(
                conv,
                a.artifact_id,
                Some("index.html"),
                "<p>c</p>",
                None,
                &ctx,
            )
            .unwrap();
        assert_eq!(r.notes.len(), 1);
        // An empty or blank `path` names no file, so it is the same as none; the entry name is
        // matched exactly, not loosely.
        for blank in ["", "  "] {
            let u = s
                .update(conv, a.artifact_id, Some(blank), "c", "d", &ctx)
                .unwrap();
            assert!(u.notes.is_empty(), "{:?}", u.notes);
            s.update(conv, a.artifact_id, None, "d", "c", &ctx).unwrap();
        }
        assert!(
            s.update(conv, a.artifact_id, Some("index.html.bak"), "c", "d", &ctx)
                .is_err()
        );
        for loose in ["INDEX.HTML", " index.html "] {
            assert!(
                matches!(
                    s.update(conv, a.artifact_id, Some(loose), "c", "d", &ctx),
                    Err(ArtifactError::InvalidFiles(_))
                ),
                "{loose}"
            );
        }
        // Code has no implied file name: any path is refused.
        let code = s
            .create(
                conv,
                &ArtifactType::Code {
                    language: "rust".into(),
                },
                "C",
                "fn a() {}",
                &[],
                &[],
                &ctx,
            )
            .unwrap();
        assert!(
            s.update(conv, code.artifact_id, Some("main.rs"), "a", "b", &ctx)
                .is_err()
        );
        for other in ["logo.svg", "index.tsx"] {
            let e = s
                .rewrite(conv, a.artifact_id, Some(other), "<svg/>", None, &ctx)
                .unwrap_err()
                .to_string();
            assert!(
                e.contains("one file (`index.html`)") && e.contains(other),
                "{e}"
            );
            assert!(
                s.update(conv, a.artifact_id, Some(other), "c", "d", &ctx)
                    .is_err()
            );
        }
        // Nothing was changed by the refused calls.
        assert_eq!(s.get(a.artifact_id).unwrap().versions.len(), 7);
        assert!(
            s.update(conv, a.artifact_id, None, "c", "d", &ctx)
                .unwrap()
                .notes
                .is_empty(),
            "no path, no note"
        );
        // Not both, and only React can have files.
        assert!(
            s.create(conv, &ArtifactType::React, "A", "x", &app(), &[], &ctx)
                .is_err()
        );
        assert!(
            s.create(conv, &ArtifactType::Html, "A", "", &app(), &[], &ctx)
                .is_err()
        );
        let json: Option<String> = c
            .query_row(
                "SELECT files FROM artifact_versions WHERE artifact_id = ?1",
                [a.artifact_id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(json, None, "single-file versions store no files");
    }

    #[test]
    fn a_redaction_clears_the_files_too() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let tagged = OpContext::model(None).with_origins(Origins::one(
            OriginId::mcp("gmail").unwrap(),
            Stamp {
                generation: 0,
                first_at_ms: 1,
            },
        ));
        let a = s
            .create(
                Id::new(),
                &ArtifactType::React,
                "App",
                "",
                &app(),
                &[],
                &tagged,
            )
            .unwrap();
        remove_by_origin(
            &c,
            &Removal::Revoke {
                origin: OriginId::mcp("gmail").unwrap(),
                up_to_generation: 0,
            },
        )
        .unwrap();
        let v = s.latest(a.artifact_id).unwrap();
        assert_eq!(v.content, MARKER_REVOKED);
        assert!(v.files.is_empty());
        // The trigger allows only that: files can't be changed otherwise.
        let other = s
            .create(
                Id::new(),
                &ArtifactType::React,
                "B",
                "",
                &app(),
                &[],
                &OpContext::user(),
            )
            .unwrap();
        assert!(
            c.execute(
                "UPDATE artifact_versions SET files = '[]' WHERE artifact_id = ?1",
                [other.artifact_id.to_string()]
            )
            .is_err()
        );
    }

    /// The start-up sweep of what a chat that no longer exists left behind relies on this: an
    /// artifact always names its chat, so none is standalone (library, project or space). If one
    /// ever may, the sweep must be limited before this test is changed.
    #[test]
    fn an_artifact_always_names_its_conversation() {
        let c = db();
        let err = c.execute(
            "INSERT INTO artifact_artifacts (id, conversation_id, artifact_type, title, created_at, updated_at)
             VALUES ('a', NULL, '{\"kind\":\"react\"}', 'A', 't', 't')",
            [],
        );
        assert!(err.is_err(), "a null conversation_id must be refused");
        let s = ArtifactStore::new(&c);
        let (a, b) = (Id::new(), Id::new());
        for chat in [a, a, b] {
            s.create(
                chat,
                &dn_core::artifact::ArtifactType::Html,
                "T",
                "<p>x</p>",
                &[],
                &[],
                &OpContext::model(None),
            )
            .unwrap();
        }
        let mut ids = s.conversation_ids().unwrap();
        ids.sort_by_key(|i| i.to_string());
        let mut want = vec![a, b];
        want.sort_by_key(|i| i.to_string());
        assert_eq!(ids, want);
    }

    /// The new column is additive: a database from before it keeps its rows, which read back
    /// as single-file versions, and the append-only rule still holds.
    #[test]
    fn the_files_migration_keeps_existing_rows() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        let all = migrations();
        for m in &all[..all.len() - 1] {
            c.execute_batch(m).unwrap();
        }
        c.execute_batch(
            "INSERT INTO artifact_artifacts (id, conversation_id, artifact_type, title, created_at, updated_at)
               VALUES ('00000000-0000-4000-8000-000000000001', '00000000-0000-4000-8000-000000000002', '{\"kind\":\"react\"}', 'Old', 't', 't');
             INSERT INTO artifact_versions (artifact_id, n, content, author, created_at)
               VALUES ('00000000-0000-4000-8000-000000000001', 1, 'export default () => null;', 'model', 't');",
        )
        .unwrap();
        c.execute_batch(all[all.len() - 1]).unwrap();
        let s = ArtifactStore::new(&c);
        let id = Id(uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap());
        let v = s.latest(id).unwrap();
        assert_eq!(v.content, "export default () => null;");
        assert!(v.files.is_empty());
        assert!(
            c.execute("UPDATE artifact_versions SET content = 'x'", [])
                .is_err()
        );
        // And it carries on: a single-file patch on the old row works.
        let conv = Id(uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000002").unwrap());
        assert!(
            s.update(conv, id, None, "null", "1", &OpContext::user())
                .is_ok()
        );
    }
}

#[cfg(test)]
mod capability_tests {
    use super::tests::db;
    use super::*;

    /// A version the model writes asks again for the model; storage and the person's own
    /// edits keep their grants.
    #[test]
    fn a_new_model_version_asks_again_for_the_model() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let (storage, model) = (ArtifactCapability::Storage, ArtifactCapability::Model);
        let ctx = OpContext::model(None);
        let id = s
            .create(
                conv,
                &ArtifactType::React,
                "A",
                "x",
                &[],
                &[storage, model],
                &ctx,
            )
            .unwrap()
            .artifact_id;
        let d = crate::ArtifactData::new(&c);
        d.set_grant(id, storage, true).unwrap();
        d.set_grant(id, model, true).unwrap();
        let (save, open) = (ArtifactCapability::FilesSave, ArtifactCapability::FilesOpen);
        d.set_grant(id, save, true).unwrap();
        d.set_grant(id, open, true).unwrap();
        // The person's edit keeps all of them.
        s.update(conv, id, None, "x", "y", &OpContext::user())
            .unwrap();
        assert!(d.is_allowed(id, model).unwrap() && d.is_allowed(id, storage).unwrap());
        assert!(d.is_allowed(id, save).unwrap());
        // The model's new version pauses the model and files.save grants only.
        s.update(conv, id, None, "y", "z", &ctx).unwrap();
        assert!(!d.is_allowed(id, model).unwrap(), "paused");
        assert!(!d.is_allowed(id, save).unwrap(), "files.save paused");
        assert!(d.is_allowed(id, storage).unwrap(), "storage stays");
        assert!(d.is_allowed(id, open).unwrap(), "files.open stays");
        let g = d.grants(id).unwrap();
        assert!(g.iter().any(|g| g.capability == model && g.paused));
        assert!(g.iter().all(|g| g.capability != storage || !g.paused));
        // Keep restores exactly what was paused.
        let kept = d.keep_paused(id).unwrap();
        assert_eq!(kept.len(), 2);
        assert!(kept.contains(&save) && kept.contains(&model));
        assert!(d.is_allowed(id, model).unwrap() && d.is_allowed(id, save).unwrap());
    }

    /// Whether a model-written version pauses a capability's grant. Exhaustive on purpose: a new
    /// capability does not compile here until someone decides, and the test below holds the
    /// store's pause statement to the same answers.
    fn paused_by_a_model_version(c: ArtifactCapability) -> bool {
        match c {
            ArtifactCapability::Model
            | ArtifactCapability::FilesSave
            | ArtifactCapability::Network => true,
            ArtifactCapability::Storage | ArtifactCapability::FilesOpen => false,
        }
    }

    #[test]
    fn every_capability_has_a_pause_decision_and_the_store_follows_it() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let d = crate::ArtifactData::new(&c);
        let ctx = OpContext::model(None);
        for name in crate::protocol::CAPABILITY_NAMES {
            let cap: ArtifactCapability = serde_json::from_value(serde_json::json!(name)).unwrap();
            let id = s
                .create(Id::new(), &ArtifactType::React, "A", "x", &[], &[cap], &ctx)
                .unwrap()
                .artifact_id;
            d.set_grant(id, cap, true).unwrap();
            s.update(s.get(id).unwrap().conversation_id, id, None, "x", "y", &ctx)
                .unwrap();
            assert_eq!(
                !d.is_allowed(id, cap).unwrap(),
                paused_by_a_model_version(cap),
                "{name}"
            );
        }
    }

    #[test]
    fn a_version_keeps_what_it_asks_for() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let storage = ArtifactCapability::Storage;
        let a = s
            .create(
                conv,
                &ArtifactType::React,
                "A",
                "x",
                &[],
                &[storage, storage],
                &ctx,
            )
            .unwrap();
        assert_eq!(a.version.capabilities, [storage], "sorted and unique");
        assert_eq!(s.latest(a.artifact_id).unwrap().capabilities, [storage]);
        let id = a.artifact_id;
        // A patch and a rewrite without capabilities keep them; a rewrite can change them.
        assert_eq!(
            s.update(conv, id, None, "x", "y", &ctx)
                .unwrap()
                .version
                .capabilities,
            [storage]
        );
        assert_eq!(
            s.rewrite(conv, id, None, "z", None, &ctx)
                .unwrap()
                .version
                .capabilities,
            [storage]
        );
        assert!(
            s.rewrite(conv, id, None, "w", Some(&[]), &ctx)
                .unwrap()
                .version
                .capabilities
                .is_empty()
        );
        // Restoring v1 restores what it asked for.
        assert_eq!(
            s.rollback(conv, id, 1, &OpContext::user())
                .unwrap()
                .version
                .capabilities,
            [storage]
        );
        // Stored as part of the version: no update in place, and a redaction keeps it.
        assert!(
            c.execute(
                "UPDATE artifact_versions SET capabilities = NULL WHERE artifact_id = ?1",
                [id.to_string()]
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod library_tests {
    use super::tests::db;
    use super::*;

    fn new(s: &ArtifactStore<'_>, conv: Id, ty: &ArtifactType, title: &str, content: &str) -> Id {
        s.create(conv, ty, title, content, &[], &[], &OpContext::user())
            .unwrap()
            .artifact_id
    }

    #[test]
    fn list_all_spans_chats_newest_first_and_counts_files() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let (c1, c2) = (Id::new(), Id::new());
        let a = new(&s, c1, &ArtifactType::Markdown, "First", "# one");
        let b = new(&s, c2, &ArtifactType::Html, "Second", "<p>x</p>");
        // Same-millisecond timestamps tie-break on the id, so force an order.
        c.execute(
            "UPDATE artifact_artifacts SET updated_at = '2026-01-01T00:00:00.000Z' WHERE id = ?1",
            [a.to_string()],
        )
        .unwrap();
        c.execute(
            "UPDATE artifact_artifacts SET updated_at = '2026-02-01T00:00:00.000Z' WHERE id = ?1",
            [b.to_string()],
        )
        .unwrap();
        let all = s.list_all().unwrap();
        assert_eq!(
            all.iter().map(|e| e.summary.id).collect::<Vec<_>>(),
            vec![b, a]
        );
        assert_eq!(all[0].summary.conversation_id, c2);
        assert!(all.iter().all(|e| e.file_count == 0));
        let multi = s
            .create(
                c1,
                &ArtifactType::React,
                "App",
                "",
                &[
                    ArtifactFile {
                        path: "index.tsx".into(),
                        body: FileBody::Text("export default () => null".into()),
                    },
                    ArtifactFile {
                        path: "util.ts".into(),
                        body: FileBody::Text("export {}".into()),
                    },
                ],
                &[],
                &OpContext::user(),
            )
            .unwrap()
            .artifact_id;
        let e = s
            .list_all()
            .unwrap()
            .into_iter()
            .find(|e| e.summary.id == multi)
            .unwrap();
        assert_eq!(e.file_count, 2);
    }

    #[test]
    fn excerpts_are_plain_one_line_text_for_text_types_only() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let long = format!("# Title\n\n{}", "word ".repeat(100));
        let md = new(&s, conv, &ArtifactType::Markdown, "Doc", &long);
        let code = new(
            &s,
            conv,
            &ArtifactType::Code {
                language: "rust".into(),
            },
            "Code",
            "fn main() {\n    println!(\"hi\");\n}",
        );
        let html = new(&s, conv, &ArtifactType::Html, "Page", "<script>x</script>");
        let svg = new(&s, conv, &ArtifactType::Svg, "Img", "<svg/>");
        let ex = s.excerpts(&[md, code, html, svg]).unwrap();
        assert_eq!(ex.len(), 2, "html and svg have none");
        assert!(ex[&md].starts_with("# Title word word"));
        assert!(ex[&md].chars().count() <= EXCERPT_CHARS);
        assert!(!ex[&md].contains('\n'));
        assert_eq!(ex[&code], "fn main() { println!(\"hi\"); }");
        // One long unbroken word is cut, not dropped.
        assert_eq!(excerpt(&"x".repeat(500)).chars().count(), EXCERPT_CHARS);
        assert_eq!(
            excerpt("é".repeat(200).as_str()).chars().count(),
            EXCERPT_CHARS
        );
    }

    #[test]
    fn rename_is_the_persons_name_and_ends_the_generated_title_tag() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let a = s
            .create(
                conv,
                &ArtifactType::Markdown,
                "Alice's lease",
                "x",
                &[],
                &[],
                &OpContext::model(None).with_origins(Origins::one(
                    OriginId::mcp("gmail").unwrap(),
                    Stamp {
                        generation: 1,
                        first_at_ms: 10,
                    },
                )),
            )
            .unwrap()
            .artifact_id;
        assert_eq!(s.title_origins(a).unwrap().len(), 1);
        let before = s.list(conv).unwrap()[0].updated_at.clone();
        let renamed = s.rename(conv, a, "  My lease  ").unwrap();
        assert_eq!(renamed.title, "My lease");
        assert_eq!(renamed.updated_at, before, "a rename doesn't move it up");
        assert!(s.title_origins(a).unwrap().is_empty());
        assert!(matches!(
            s.rename(conv, a, "   "),
            Err(ArtifactError::EmptyTitle)
        ));
        assert!(matches!(
            s.rename(conv, a, &"x".repeat(MAX_TITLE_CHARS + 1)),
            Err(ArtifactError::TitleTooLong { .. })
        ));
        // Another chat can't rename it.
        assert!(matches!(
            s.rename(Id::new(), a, "Mine now"),
            Err(ArtifactError::NotFound { .. })
        ));
    }

    #[test]
    fn removed_artifacts_vanish_everywhere_and_come_back_on_restore() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let a = new(&s, conv, &ArtifactType::Markdown, "Gone", "text");
        let keep = new(&s, conv, &ArtifactType::Markdown, "Kept", "text");
        s.remove(conv, a).unwrap();
        assert!(s.is_removed(a).unwrap());
        assert!(!s.exists_in(a, conv).unwrap());
        assert_eq!(
            s.list(conv)
                .unwrap()
                .iter()
                .map(|x| x.id)
                .collect::<Vec<_>>(),
            vec![keep]
        );
        assert_eq!(s.list_all().unwrap().len(), 1);
        // The model (or the person) can't change it while it is hidden.
        assert!(matches!(
            s.update(conv, a, None, "text", "new", &OpContext::user()),
            Err(ArtifactError::NotFound { .. } | ArtifactError::NotInChat { .. })
        ));
        assert!(s.rollback(conv, a, 1, &OpContext::user()).is_err());
        assert!(s.remove(conv, a).is_err(), "not removed twice");
        // Its storage is closed while it is hidden.
        assert!(
            crate::storage::ArtifactData::new(&c)
                .set(a, "k", "v", &Origins::new())
                .is_err()
        );
        s.restore(conv, a).unwrap();
        assert!(!s.is_removed(a).unwrap());
        assert_eq!(s.list(conv).unwrap().len(), 2);
        // Restoring one that is not removed is an error, and not another chat's call.
        assert!(s.restore(conv, a).is_err());
        s.remove(conv, a).unwrap();
        assert!(s.restore(Id::new(), a).is_err());
    }

    #[test]
    fn a_removed_artifact_does_not_count_towards_the_chats_limit() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let first = new(&s, conv, &ArtifactType::Markdown, "0", "x");
        for i in 1..MAX_ARTIFACTS_PER_CONVERSATION {
            new(&s, conv, &ArtifactType::Markdown, &i.to_string(), "x");
        }
        assert!(
            s.create(
                conv,
                &ArtifactType::Markdown,
                "over",
                "x",
                &[],
                &[],
                &OpContext::user()
            )
            .is_err()
        );
        s.remove(conv, first).unwrap();
        new(&s, conv, &ArtifactType::Markdown, "fits now", "x");
    }

    #[test]
    fn purge_removed_deletes_only_the_removed_with_their_versions() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let gone = new(&s, conv, &ArtifactType::Markdown, "Gone", "text");
        let kept = new(&s, conv, &ArtifactType::Markdown, "Kept", "text");
        s.update(conv, gone, None, "text", "more", &OpContext::user())
            .unwrap();
        s.remove(conv, gone).unwrap();
        assert_eq!(s.purge_removed().unwrap(), 1);
        assert_eq!(s.counts().unwrap(), (1, 1));
        assert!(s.latest(kept).is_ok());
        assert!(s.latest(gone).is_err());
        assert_eq!(s.purge_removed().unwrap(), 0);
    }

    #[test]
    fn an_artifact_with_a_live_app_is_not_purged_but_is_once_the_app_is_removed() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let app = new(&s, conv, &ArtifactType::Markdown, "Snake", "text");
        c.execute(
            "INSERT INTO artifact_app_installed (id, artifact_id, version_n, name, tile, installed_at)
             VALUES ('a', ?1, 1, 'Snake', 'accent', 0)",
            [app.to_string()],
        )
        .unwrap();
        s.remove(conv, app).unwrap();
        assert_eq!(s.purge_removed().unwrap(), 0, "the app keeps its artifact");
        assert!(s.latest(app).is_ok());
        c.execute("UPDATE artifact_app_installed SET removed_at = 1", [])
            .unwrap();
        assert_eq!(s.purge_removed().unwrap(), 1);
        assert!(s.latest(app).is_err());
    }

    #[test]
    fn deleting_a_chat_keeps_an_app_from_it_and_delete_all_takes_the_apps() {
        let c = db();
        let s = ArtifactStore::new(&c);
        let conv = Id::new();
        let app = new(&s, conv, &ArtifactType::Markdown, "Snake", "text");
        let plain = new(&s, conv, &ArtifactType::Markdown, "Plain", "text");
        c.execute(
            "INSERT INTO artifact_app_installed (id, artifact_id, version_n, name, tile, installed_at)
             VALUES ('a', ?1, 1, 'Snake', 'accent', 0)",
            [app.to_string()],
        )
        .unwrap();
        assert_eq!(s.delete_conversation(conv).unwrap(), 1);
        assert!(s.latest(app).is_ok());
        assert!(s.latest(plain).is_err());
        assert_eq!(s.delete_all().unwrap(), 1);
        let left: i64 = c
            .query_row("SELECT COUNT(*) FROM artifact_app_installed", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(left, 0);
    }
}

#[cfg(test)]
mod design_tests {
    use super::tests::db;
    use super::*;
    use crate::design::{Mode, Overrides};
    use dn_core::origin::MARKER_REVOKED;

    const WARM: &str = "---\nname: Trip\ncolors:\n  primary: \"#A8501C\"\nspacing: { density: roomy }\n---\n## Overview\nWarm.\n";

    fn make(
        store: &ArtifactStore<'_>,
        conv: Id,
        ty: ArtifactType,
        design: Option<&str>,
    ) -> Result<Id> {
        store
            .create_with(
                conv,
                &ty,
                "Page",
                "<p>x</p>",
                &[],
                &[],
                design,
                &OpContext::model(None),
            )
            .map(|a| a.artifact_id)
    }

    #[test]
    fn a_design_is_stored_with_its_version_and_carried_forward() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = make(&store, conv, ArtifactType::Html, Some(WARM)).unwrap();
        assert_eq!(store.latest(id).unwrap().design.as_deref(), Some(WARM));
        // An edit, a rewrite with no design, and a rollback keep it.
        let u = store
            .update(conv, id, None, "x", "y", &OpContext::model(None))
            .unwrap();
        assert_eq!(u.version.design.as_deref(), Some(WARM));
        let r = store
            .rewrite(conv, id, None, "<p>z</p>", None, &OpContext::model(None))
            .unwrap();
        assert_eq!(r.version.design.as_deref(), Some(WARM));
        // A rewrite with a new design replaces it for that version only.
        let preset = crate::design::preset("forest").unwrap();
        let r2 = store
            .rewrite_with(
                conv,
                id,
                None,
                "<p>w</p>",
                None,
                Some(preset),
                &OpContext::model(None),
            )
            .unwrap();
        assert_eq!(r2.version.design.as_deref(), Some(preset));
        let back = store
            .rollback(conv, id, 1, &OpContext::model(None))
            .unwrap();
        assert_eq!(back.version.design.as_deref(), Some(WARM));
        assert_eq!(
            store.get(id).unwrap().versions[0].design.as_deref(),
            Some(WARM)
        );
    }

    #[test]
    fn an_artifact_with_no_design_has_none() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let id = make(&store, Id::new(), ArtifactType::React, None).unwrap();
        assert!(store.latest(id).unwrap().design.is_none());
        assert!(store.design_css(id, 1, Mode::System).unwrap().is_none());
    }

    #[test]
    fn a_bad_design_is_refused_with_a_reason_for_the_model() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let e = make(&store, conv, ArtifactType::Html, Some("name: x")).unwrap_err();
        assert!(
            matches!(&e, ArtifactError::InvalidDesign(m) if m.contains("---")),
            "{e}"
        );
        let hard =
            "---\nname: X\ncolors:\n  primary: \"#FFFF00\"\n  on-primary: \"#FFFFFF\"\n---\n";
        let e = make(&store, conv, ArtifactType::Html, Some(hard)).unwrap_err();
        assert!(e.to_string().contains("4.5:1"), "{e}");
        // Only pages that run take one.
        let e = make(&store, conv, ArtifactType::Markdown, Some(WARM)).unwrap_err();
        assert!(e.to_string().contains("only `html` and `react`"), "{e}");
        let e = make(&store, conv, ArtifactType::Svg, Some(WARM)).unwrap_err();
        assert!(matches!(e, ArtifactError::InvalidDesign(_)));
        // A rewrite is checked the same way.
        let id = make(&store, conv, ArtifactType::Html, None).unwrap();
        let e = store
            .rewrite_with(
                conv,
                id,
                None,
                "x",
                None,
                Some("nope"),
                &OpContext::model(None),
            )
            .unwrap_err();
        assert!(matches!(e, ArtifactError::InvalidDesign(_)));
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
    }

    #[test]
    fn the_css_is_the_designs_with_the_persons_choices_on_top() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let id = make(&store, Id::new(), ArtifactType::Html, Some(WARM)).unwrap();
        let css = store.design_css(id, 1, Mode::Light).unwrap().unwrap().css;
        assert!(css.contains("--dn-color-accent:#A8501C;"));
        assert!(css.contains("--dn-space-8:40px;"));
        let o = Overrides {
            primary: Some("#1F7A4D".into()),
            density: Some(crate::design::Density::Compact),
            ..Overrides::default()
        };
        store.set_design_overrides(id, &o).unwrap();
        assert_eq!(store.design_overrides(id).unwrap(), Some(o.clone()));
        let css = store.design_css(id, 1, Mode::Light).unwrap().unwrap().css;
        assert!(css.contains("--dn-color-accent:#1F7A4D;"));
        assert!(css.contains("--dn-space-8:32px;"));
        // Saving again replaces; no version was made.
        store
            .set_design_overrides(id, &Overrides::default())
            .unwrap();
        assert_eq!(
            store.design_overrides(id).unwrap(),
            Some(Overrides::default())
        );
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
        // A value that is not a colour is refused, and so is an unknown artifact.
        let bad = Overrides {
            primary: Some("red".into()),
            ..Overrides::default()
        };
        assert!(matches!(
            store.set_design_overrides(id, &bad),
            Err(ArtifactError::InvalidDesign(_))
        ));
        assert!(matches!(
            store.set_design_overrides(Id::new(), &Overrides::default()),
            Err(ArtifactError::NotFound { .. })
        ));
    }

    #[test]
    fn a_blob_changed_behind_the_stores_back_is_not_trusted_on_read() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let id = make(&store, Id::new(), ArtifactType::Html, Some(WARM)).unwrap();
        store
            .set_design_overrides(id, &Overrides::default())
            .unwrap();
        conn.execute(
            "UPDATE artifact_design_overrides SET overrides = '{\"primary\":\"url(x)\"}'",
            [],
        )
        .unwrap();
        assert!(matches!(
            store.design_overrides(id),
            Err(ArtifactError::Corrupt(_))
        ));
        assert!(store.design_css(id, 1, Mode::Light).is_err());
    }

    #[test]
    fn deleting_the_artifact_deletes_its_overrides_and_a_redaction_clears_the_design() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let origin = OriginId::mcp("gmail").unwrap();
        let tagged = OpContext::model(None).with_origins(Origins::one(
            origin.clone(),
            Stamp {
                generation: 0,
                first_at_ms: 1,
            },
        ));
        let a = store
            .create_with(
                conv,
                &ArtifactType::Html,
                "T",
                "mail text",
                &[],
                &[],
                Some(WARM),
                &tagged,
            )
            .unwrap();
        store
            .set_design_overrides(a.artifact_id, &Overrides::default())
            .unwrap();
        remove_by_origin(
            &conn,
            &Removal::Revoke {
                origin,
                up_to_generation: 0,
            },
        )
        .unwrap();
        let v = store.latest(a.artifact_id).unwrap();
        assert_eq!(v.content, MARKER_REVOKED);
        assert!(v.design.is_none(), "the design goes with the content");
        store.delete_conversation(conv).unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM artifact_design_overrides", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn a_version_still_cannot_be_changed_after_it_is_written() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let id = make(&store, Id::new(), ArtifactType::Html, Some(WARM)).unwrap();
        assert!(
            conn.execute(
                "UPDATE artifact_versions SET design = 'other' WHERE artifact_id = ?1",
                [id.to_string()]
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod edit_tests {
    use super::tests::db;
    use super::*;

    fn make(store: &ArtifactStore<'_>, conv: Id, content: &str) -> Id {
        store
            .create(
                conv,
                &ArtifactType::Html,
                "Page",
                content,
                &[],
                &[],
                &OpContext::model(None),
            )
            .unwrap()
            .artifact_id
    }

    fn update(
        store: &ArtifactStore<'_>,
        conv: Id,
        id: Id,
        old: &str,
        new: &str,
    ) -> Result<Applied> {
        store.update(conv, id, None, old, new, &OpContext::model(None))
    }

    fn lines(n: usize) -> String {
        (1..=n).map(|i| format!("<p>line {i}</p>\n")).collect()
    }

    #[test]
    fn an_update_with_an_indentation_slip_lands_once_and_says_so() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = make(
            &store,
            conv,
            "<ul>\n    <li>a</li>\n    <li>b</li>\n</ul>\n",
        );
        let a = update(
            &store,
            conv,
            id,
            "  <li>a</li>\n  <li>b</li>",
            "  <li>A</li>\n  <li>B</li>",
        )
        .unwrap();
        assert_eq!(
            a.version.content,
            "<ul>\n    <li>A</li>\n    <li>B</li>\n</ul>\n"
        );
        assert!(
            a.notes.iter().any(|n| n.contains("indentation")),
            "{:?}",
            a.notes
        );
    }

    #[test]
    fn a_slip_that_fits_two_places_is_refused_not_guessed() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = make(
            &store,
            conv,
            "<div>\n  <b>x</b>\n</div>\n<div>\n    <b>x</b>\n</div>\n",
        );
        let err = update(&store, conv, id, "<b>x</b>\n", "<i>x</i>\n").unwrap_err();
        assert!(
            matches!(err, ArtifactError::AmbiguousMatch { count: 2, .. }),
            "{err:?}"
        );
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
    }

    #[test]
    fn a_failed_match_names_the_nearest_real_lines() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = make(
            &store,
            conv,
            "<script>\nfunction onKey(e) {\n  if (e.key === 'ArrowLeft') prev();\n}\n</script>\n",
        );
        let err = update(&store, conv, id, "if (e.key == \"ArrowLeft\") back();", "x").unwrap_err();
        let text = err.to_string();
        assert!(matches!(err, ArtifactError::NoMatch { .. }));
        assert!(
            text.contains("3:   if (e.key === 'ArrowLeft') prev();"),
            "{text}"
        );
        assert!(text.contains("copy these lines exactly"), "{text}");
    }

    #[test]
    fn a_no_op_is_never_a_success() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = make(&store, conv, "<p>a</p>\n");
        let err = update(&store, conv, id, "<p>a</p>", "<p>a</p>").unwrap_err();
        assert!(matches!(err, ArtifactError::NoChange), "{err:?}");
        // Also when the slip rung matches and the result is the same text.
        let err = update(&store, conv, id, "  <p>a</p>", "<p>a</p>").unwrap_err();
        assert!(matches!(err, ArtifactError::NoChange), "{err:?}");
        assert_eq!(store.get(id).unwrap().versions.len(), 1);
    }

    #[test]
    fn view_numbers_the_lines_pages_a_long_file_and_refuses_what_is_not_there() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let id = make(&store, conv, &lines(450));
        let first = store.view(conv, id, None, None, None).unwrap();
        assert!(first.contains("lines 1-200 of 450"), "{}", &first[..120]);
        assert!(first.contains("\n1| <p>line 1</p>\n"));
        assert!(first.contains("\n200| <p>line 200</p>\n"));
        assert!(!first.contains("201|"));
        assert!(first.contains("start=201"));
        let last = store.view(conv, id, None, Some(401), None).unwrap();
        assert!(last.contains("lines 401-450 of 450"));
        assert!(!last.contains("More:"));
        let some = store.view(conv, id, None, Some(10), Some(12)).unwrap();
        assert!(some.contains("lines 10-12 of 450"));
        assert!(store.view(conv, id, None, Some(451), None).is_err());
        assert!(store.view(conv, id, None, Some(12), Some(10)).is_err());
        assert!(matches!(
            store.view(Id::new(), id, None, None, None).unwrap_err(),
            ArtifactError::NotInChat { .. } | ArtifactError::NotFound { .. }
        ));
    }

    #[test]
    fn view_is_capped_by_characters_and_lists_files_until_one_is_named() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let wide = format!("{}\n", "x".repeat(3000));
        let id = make(&store, conv, &wide.repeat(10));
        let v = store.view(conv, id, None, None, None).unwrap();
        assert!(v.contains("lines 1-4 of 10"), "{}", &v[..80]);
        assert!(v.contains("start=5"));
        let files = store
            .create(
                conv,
                &ArtifactType::React,
                "Multi",
                "",
                &[
                    ArtifactFile {
                        path: "index.tsx".into(),
                        body: FileBody::Text("export default function A() {}\nb\n".into()),
                    },
                    ArtifactFile {
                        path: "data.ts".into(),
                        body: FileBody::Text("c\n".into()),
                    },
                ],
                &[],
                &OpContext::model(None),
            )
            .unwrap()
            .artifact_id;
        let list = store.view(conv, files, None, None, None).unwrap();
        assert!(
            list.contains("index.tsx (2 lines)") && list.contains("data.ts (1 lines)"),
            "{list}"
        );
        let one = store
            .view(conv, files, Some("index.tsx"), None, None)
            .unwrap();
        assert!(
            one.contains("file index.tsx") && one.contains("2| b"),
            "{one}"
        );
    }

    #[test]
    fn a_large_artifact_is_not_rewritten_until_two_updates_failed() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let small = make(&store, conv, &lines(REWRITE_SMALL_LINES));
        store.check_rewrite(conv, small, None, None, 0).unwrap();
        let big = make(&store, conv, &lines(REWRITE_SMALL_LINES + 1));
        let err = store.check_rewrite(conv, big, None, None, 0).unwrap_err();
        assert!(
            matches!(
                err,
                ArtifactError::RewriteTooLarge {
                    lines: 151,
                    limit: 150
                }
            ),
            "{err:?}"
        );
        assert!(err.to_string().contains("artifact_view"));
        store.check_rewrite(conv, big, None, None, 1).unwrap_err();
        store.check_rewrite(conv, big, None, None, 2).unwrap();
        // A change of capabilities can only be made by a rewrite.
        store
            .check_rewrite(conv, big, None, Some(&[ArtifactCapability::Storage]), 0)
            .unwrap();
    }
}
