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

    /// A change would give a page the wrong shape (#2048): only JavaScript as an `html` page, a
    /// whole HTML page as a `react` component, no default export, or most of the lines gone.
    /// Written for the model.
    #[error("{0}")]
    ShapeRefused(String),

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

    /// A write that a check run inside it refused (the text says why).
    #[error("{0}")]
    Blocked(String),

    /// The lines a repair was made for no longer read as they did.
    #[error(
        "lines {from}-{to} of artifact {id} are not what the repair was made from: nothing was changed"
    )]
    RegionChanged { id: Id, from: usize, to: usize },

    /// A change made from version `base` while the artifact is already at `latest`.
    #[error("artifact {id} is at version {latest} now, not {base}: nothing was changed")]
    VersionMoved { id: Id, base: u32, latest: u32 },

    #[error("old_str must not be empty; use artifact_rewrite to replace the whole content")]
    EmptyOldStr,

    #[error(
        "old_str was not found in artifact {id} (latest version {n}).{} Copy the text exactly, \
         or call artifact_view to see the current lines",
        near_lines(.near)
    )]
    NoMatch { id: Id, n: u32, near: String },

    /// `new_str` is what `old_str` already says: nothing would change, so it is not a success.
    #[error(
        "old_str and new_str are the same text, so nothing would change. Give the new text in \
         `new_str`"
    )]
    NoChange,

    /// A whole-artifact rewrite of a large artifact that no update has failed on yet.
    #[error(
        "this artifact is {lines} lines, too large to rewrite in one call (the limit is \
         {limit}). Change one part with artifact_update (artifact_view for lines you have not seen). \
         artifact_rewrite is for artifacts under {limit} lines, or after two artifact_update \
         calls on it fail"
    )]
    RewriteTooLarge { lines: usize, limit: usize },

    #[error(
        "old_str matches {count} times in artifact {id} (latest version {n}).{} Include more \
         surrounding text, such as the tag around it, so it matches exactly once; to change \
         each place, make one call per place",
        near_lines(.near)
    )]
    AmbiguousMatch {
        id: Id,
        n: u32,
        count: usize,
        near: String,
    },

    /// `new_str` would put page text in twice (the usual mistake: the whole corrected page as
    /// `new_str`, or a second copy of a function).
    #[error(
        "new_str {why}, so page text would be there twice and nothing was changed. \
         artifact_update puts new_str in the place of old_str only: give old_str the part you \
         replace and new_str only its replacement"
    )]
    RepeatsPage { id: Id, why: String },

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

impl ArtifactError {
    /// Whether the tool refused what the model asked for (a deck that doesn't fit, an id that
    /// isn't there, text that wasn't found): the host's own words about the call, which a stop
    /// note may repeat. Not a failure of storage, a conflict with a newer version, a check run
    /// inside the write, a full list or a damaged record. Every variant is placed here.
    pub fn is_invalid_input(&self) -> bool {
        match self {
            Self::NotFound { .. }
            | Self::BrowserStorage { .. }
            | Self::ShapeRefused(_)
            | Self::NotInChat { .. }
            | Self::VersionNotFound { .. }
            | Self::EmptyOldStr
            | Self::NoMatch { .. }
            | Self::NoChange
            | Self::RewriteTooLarge { .. }
            | Self::AmbiguousMatch { .. }
            | Self::RepeatsPage { .. }
            | Self::TooLarge { .. }
            | Self::WriteTooLarge { .. }
            | Self::TooMany { .. }
            | Self::TitleTooLong { .. }
            | Self::EmptyTitle
            | Self::InvalidDoc(_)
            | Self::CapabilitiesNeedCode
            | Self::InvalidDesign(_)
            | Self::InvalidFiles(_)
            | Self::InvalidStorage(_)
            | Self::InvalidToolInput { .. }
            | Self::UnknownTool(_) => true,
            Self::SiteListed
            | Self::SiteLimit
            | Self::Blocked(_)
            | Self::RegionChanged { .. }
            | Self::VersionMoved { .. }
            | Self::StorageFull { .. }
            | Self::Corrupt(_)
            | Self::Db(_) => false,
        }
    }
}

pub type Result<T, E = ArtifactError> = std::result::Result<T, E>;

/// The nearest-lines hint of a failed match, as a sentence of its own (empty when none).
fn near_lines(near: &str) -> String {
    if near.is_empty() {
        String::new()
    } else {
        format!(" The nearest lines are below; copy these lines exactly.\n{near}\n")
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_refusal_of_the_input_counts_as_one() {
        assert!(ArtifactError::InvalidDoc("x".into()).is_invalid_input());
        assert!(ArtifactError::EmptyOldStr.is_invalid_input());
        assert!(
            ArtifactError::NotInChat {
                id: Id::new(),
                known: Vec::new()
            }
            .is_invalid_input()
        );
        assert!(!ArtifactError::Corrupt("x".into()).is_invalid_input());
        assert!(!ArtifactError::Blocked("x".into()).is_invalid_input());
        assert!(
            !ArtifactError::VersionMoved {
                id: Id::new(),
                base: 1,
                latest: 2
            }
            .is_invalid_input()
        );
        assert!(!ArtifactError::SiteLimit.is_invalid_input());
    }
}
