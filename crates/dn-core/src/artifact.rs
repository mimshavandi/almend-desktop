//! Claude-style artifacts (ADR-0004): append-only versions, model edits by patch or rewrite.

use crate::Id;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArtifactType {
    Html,
    React,
    Svg,
    Mermaid,
    Markdown,
    Code {
        language: String,
    },
    /// A typed document: closed-schema JSON the app draws itself (ADR-0024 Amendment A). Board
    /// joins in its own rollout step.
    Doc,
    /// A typed slide deck, `almend.slides/1`: fixed layouts and themes the app draws itself
    /// (ADR-0024 Amendment A, A.2, and Amendment G, G.2).
    Slides,
    /// A typed workbook, `almend.sheet/1`: tabs of typed cells and formulas from a fixed list
    /// (ADR-0024 Amendment A, A.2 and A.4a).
    Sheet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Author {
    Model,
    User,
}

/// Something an artifact may do beyond rendering, if the person allows it (ADR-0024 §4). The
/// model declares it in the tool call; the app never reads it from the artifact's code. Later
/// rollout steps add `network:<host>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ArtifactCapability {
    /// A key-value store of its own on this computer (`artifact_storage_*`, 5 MB).
    Storage,
    /// The person's own chat model, within a daily budget (`window.almend.model`, ADR-0024 §4.2).
    Model,
    /// The host's open dialog: the person picks a file and the artifact gets its name and
    /// bytes (`window.almend.files.open`, ADR-0024 §4.3).
    #[serde(rename = "files.open")]
    #[cfg_attr(feature = "ts", ts(rename = "files.open"))]
    FilesOpen,
    /// The host's save dialog: the artifact suggests a name and gives bytes; the person picks
    /// where (`window.almend.files.save`, ADR-0024 §4.3).
    #[serde(rename = "files.save")]
    #[cfg_attr(feature = "ts", ts(rename = "files.save"))]
    FilesSave,
    /// The sites the person allowed for this artifact (`window.almend.fetch`, ADR-0024
    /// Amendment E): exact host names, kept in `artifact_sites`; the grant says the list is on.
    Network,
}

/// One file of a multi-file artifact (ADR-0024 §2): a relative path and its content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ArtifactFile {
    /// Relative, `/`-separated (e.g. `components/chart.tsx`); dn-artifacts checks the rules.
    pub path: String,
    #[serde(flatten)]
    pub body: FileBody,
}

/// A file's content: text, or Base64 for a binary asset (an image or a font).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "encoding", content = "content", rename_all = "snake_case")]
pub enum FileBody {
    Text(String),
    Base64(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ArtifactVersion {
    /// 1-based, strictly increasing per artifact.
    pub n: u32,
    /// A single-file version's content. Empty for a multi-file one (its `files`), and the
    /// removal marker for a redacted version of either kind (ADR-0022).
    pub content: String,
    /// A multi-file version's files (ADR-0024 §2, React only, entry `index.tsx`); empty for a
    /// single-file version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ArtifactFile>,
    /// What this version asks to do beyond rendering (ADR-0024 §4), sorted and unique; empty
    /// for one that asks for nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<ArtifactCapability>,
    /// The `DESIGN.md` this version was built from (ADR-0040), for `html` and `react`; `None`
    /// for a version with no design, which looks as it did before designs existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub design: Option<String>,
    pub author: Author,
    /// Version this one was derived from (`None` for v1; a rollback points at the restored version).
    pub parent_n: Option<u32>,
    pub message_id: Option<Id>,
    /// RFC 3339 timestamp.
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Artifact {
    pub id: Id,
    pub conversation_id: Id,
    pub artifact_type: ArtifactType,
    pub title: String,
    pub versions: Vec<ArtifactVersion>,
}

impl Artifact {
    pub fn latest(&self) -> Option<&ArtifactVersion> {
        self.versions.last()
    }
}

/// The three operations models use on artifacts (tool names `artifact_create`, `artifact_update`, `artifact_rewrite`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ArtifactOp {
    /// `content` for a single-file artifact, or `files` (with `content` empty) for a
    /// multi-file one (ADR-0024 §2).
    Create {
        artifact_type: ArtifactType,
        title: String,
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<ArtifactFile>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        capabilities: Vec<ArtifactCapability>,
        /// The artifact's `DESIGN.md` (ADR-0040), for `html` and `react`; `None` for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
    },
    /// Exact-match replacement; `old_str` must occur exactly once in the latest version (in
    /// file `path` of a multi-file version, which requires it).
    Update {
        id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        old_str: String,
        new_str: String,
    },
    /// The whole content, or (with `path`, multi-file only) one file's, added if it's new.
    /// `capabilities` replaces what the version asks for; `None` keeps the previous version's.
    Rewrite {
        id: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capabilities: Option<Vec<ArtifactCapability>>,
        /// A new `DESIGN.md` (ADR-0040); `None` keeps the previous version's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
    },
}
