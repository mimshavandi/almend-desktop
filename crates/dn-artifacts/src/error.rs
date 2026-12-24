use dn_core::Id;

/// Errors from the artifact store and the model protocol.
///
/// The `Display` text of the patch errors is written for the model: it is sent back as the tool
/// result so the model can correct itself (re-read, add context, or fall back to a rewrite).
#[derive(Debug, thiserror::Error)]
pub enum ArtifactError {
    #[error("artifact {id} not found")]
    NotFound { id: Id },

    /// A page the model wrote names a browser storage API the sandbox does not give it.
    #[error(
        "`{api}` does not work in an artifact: the page runs in a sandbox with no browser \
         storage. To remember things between visits, ask for `capabilities: [\"storage\"]` and \
         use `window.almend.storage` (`get(key)`, `set(key, value)`, `delete(key)`, `keys()`; \
         values are strings, so use JSON). Rewrite the page without `{api}`."
    )]
    BrowserStorage { api: &'static str },

    /// The id a model gave is not one of this chat's artifacts. Written for the model: it names
    /// the ids that exist, so the next call can use one.
    #[error("there is no artifact {id} in this chat. {}", known_ids(.known))]
    NotInChat { id: Id, known: Vec<(Id, String)> },

    #[error("That site is already on the list.")]
    SiteListed,

    #[error("That's the most an artifact can reach. Remove one to add another.")]
    SiteLimit,

    #[error("artifact {id} has no version {n}")]
    VersionNotFound { id: Id, n: u32 },

    #[error("old_str must not be empty; use artifact_rewrite to replace the whole content")]
    EmptyOldStr,

    #[error(
        "old_str was not found in artifact {id} (latest version {n}); copy the exact text \
         (including whitespace) from the latest version, or use artifact_rewrite"
    )]
    NoMatch { id: Id, n: u32 },

    #[error(
        "old_str matches {count} times in artifact {id} (latest version {n}); include more \
         surrounding text so it matches exactly once"
    )]
    AmbiguousMatch { id: Id, n: u32, count: usize },

    #[error(
        "{what} is {actual} bytes; artifacts are limited to {max} bytes. Make it smaller or split \
         it into several artifacts"
    )]
    TooLarge {
        what: &'static str,
        max: usize,
        actual: usize,
    },

    #[error("this write is {actual} characters; one write may be at most {max}. {advice}")]
    WriteTooLarge {
        max: usize,
        actual: usize,
        advice: &'static str,
    },

    #[error(
        "the limit of {max} {what} is reached, so this change was not saved; change an existing \
         artifact instead of creating more, or start a new chat"
    )]
    TooMany { what: &'static str, max: usize },

    #[error("title is {actual} characters; use a short title (at most {max})")]
    TitleTooLong { max: usize, actual: usize },

    /// A title that is empty once trimmed.
    #[error("a title can't be empty")]
    EmptyTitle,

    /// A Document breaks a rule (ADR-0024 Amendment A), phrased for the model: finding paths
    /// and fixed rule texts, never the document's own text.
    #[error("{0}")]
    InvalidDoc(String),

    /// `capabilities` on an artifact that runs no code (code, markdown, diagram, image).
    #[error(
        "only `html` and `react` artifacts can ask for `capabilities`: this one runs no code, so \
         leave `capabilities` out"
    )]
    CapabilitiesNeedCode,

    /// A `design` (a DESIGN.md) breaks a rule (ADR-0040), phrased for the model.
    #[error("design: {0}")]
    InvalidDesign(String),

    /// A multi-file artifact's files break a rule (ADR-0024 §2), phrased for the model.
    #[error("{0}")]
    InvalidFiles(String),

    /// A storage request breaks a rule (ADR-0024 §4.1), phrased for the artifact's code.
    #[error("{0}")]
    InvalidStorage(String),

    #[error("this artifact's storage is full: it would need {needed} bytes of {max}")]
    StorageFull { max: usize, needed: usize },

    #[error("invalid input for tool `{tool}`: {reason}")]
    InvalidToolInput { tool: String, reason: String },

    #[error("unknown artifact tool `{0}`")]
    UnknownTool(String),

    /// A stored row could not be decoded (should not happen unless the database was edited by hand).
    #[error("corrupt artifact row: {0}")]
    Corrupt(String),

    #[error(transparent)]
    Db(#[from] rusqlite::Error),
}

pub type Result<T, E = ArtifactError> = std::result::Result<T, E>;

/// What the model is told to do after naming an id this chat does not have.
fn known_ids(known: &[(Id, String)]) -> String {
    if known.is_empty() {
        return "There are none yet: make one with artifact_create first.".into();
    }
    let list: Vec<String> = known
        .iter()
        .map(|(id, title)| format!("`{id}` (\"{title}\")"))
        .collect();
    format!(
        "The artifacts in this chat are {}. Use one of these ids.",
        list.join(", ")
    )
}
