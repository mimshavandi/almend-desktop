//! What a build without the `commercial` feature has in place of the paid features'
//! commands (docs/licensing.md, "Building without the paid code"). Each command keeps its
//! name and arguments, so the UI and the command list stay the same, and answers that this
//! build doesn't include the feature. Nothing here reads or changes paid features' data.

use crate::error::IpcError;

pub mod node_connect;
pub mod node_role;
pub mod plan;

pub(crate) fn not_in_this_build() -> IpcError {
    IpcError::new(
        "not_in_this_build",
        "This copy of Almend was built without the paid features, so this isn't available. \
         Nothing was changed.",
    )
}
