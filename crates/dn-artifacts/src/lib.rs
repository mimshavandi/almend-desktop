//! dn-artifacts — Claude-style artifacts (ADR-0004): an append-only SQLite store with
//! exact-match patching and rollback, and the model tool protocol (artifacts need tool calls; there
//! is no text-format fallback, ADR-0004).
//!
//! The store works on a `&rusqlite::Connection` the app passes in; [`migrations`] creates this
//! crate's `artifact_*` tables and is run by `dn-store`. Contract types live in
//! [`dn_core::artifact`].

pub mod assets;
pub mod context;
pub mod design;
pub mod doc;
pub mod error;
pub mod file_out;
pub mod files;
pub mod guidance;
mod matching;
pub mod model_use;
pub mod protocol;
pub mod save_name;
mod shape;
pub mod sheet;
pub mod sites;
pub mod slides;
pub mod storage;
pub mod store;
pub mod test_report;

pub use error::{ArtifactError, Result};
pub use protocol::{
    ARTIFACT_LIBRARIES, ViewLedger, execute_tool_call, execute_tool_call_in_run, execute_view,
    execute_view_tracked, op_from_tool_call, tool_result, tool_specs, tool_specs_with_design,
};
pub use storage::{ArtifactData, Grant, MAX_KEY_BYTES, MAX_STORAGE_BYTES};
pub use store::{
    Applied, ArtifactStore, ArtifactSummary, EXCERPT_CHARS, LibraryEntry, OpContext, migrations,
    origins_present, remove_by_origin, type_name,
};
