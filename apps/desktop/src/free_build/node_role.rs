//! This computer's Node role, in a build without the `commercial` feature: the Node isn't
//! in this build, so this computer never takes the role (see `free_build`).

use super::not_in_this_build;
use crate::error::IpcResult;
use crate::state::AppState;
use serde::Serialize;

/// What Settings › Devices shows about the role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum RoleView {
    NotActive,
}

/// Whether a Node role is on this computer: its folder has a `node.json`, left by a build
/// with the paid features.
pub fn is_active(state: &AppState) -> bool {
    state
        .data_dir()
        .is_some_and(|d| d.join("node").join("node.json").exists())
}

/// "Delete all local data" for the role. With no role there is nothing to do. A role left by
/// a build with the paid features has its keys in the Node's own keychain entries, which only
/// that build knows how to remove, so this says so instead of leaving them behind silently.
pub fn delete_all(state: &AppState) -> Result<(), String> {
    if is_active(state) {
        return Err(
            "this computer's Node role was made by a copy of Almend with the paid \
                    features; open that copy to delete it"
                .into(),
        );
    }
    Ok(())
}

pub async fn status(_state: &AppState) -> IpcResult<RoleView> {
    Ok(RoleView::NotActive)
}

pub async fn activate(_state: &AppState, _licence: String) -> IpcResult<RoleView> {
    Err(not_in_this_build())
}
