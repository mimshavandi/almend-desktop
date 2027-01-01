//! The app's calls into the Node features, in a build without the `commercial` feature: the
//! Node isn't in this build, so nothing starts and nothing is paired (see `free_build`).
//! Data a build with the paid features left (a pairing, a Node role) is never read or
//! changed here; Delete all says what it couldn't remove instead.

use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use std::sync::Arc;

pub fn start(_state: &Arc<AppState>) {}

pub fn stop_at_exit(_state: &Arc<AppState>) {}

/// Nothing to hold in this build.
pub struct DeleteGuard;

pub async fn stop_for_delete_all(_state: &Arc<AppState>) -> DeleteGuard {
    DeleteGuard
}

/// A pairing made by a build with the paid features keeps group keys and sync tables only
/// that build knows how to remove; say so rather than leave them silently.
pub fn leave_sync(state: &AppState) -> Result<bool, String> {
    let db = state.db().map_err(|e| e.message)?;
    match dn_sync::link::get(&db) {
        Ok(None) => Ok(true),
        Ok(Some(_)) | Err(_) => Err("this computer's pairing with a Node was made by a copy of \
                                     Almend with the paid features; open that copy to remove it"
            .into()),
    }
}

/// Whether a Node role is on this computer: its folder has a `node.json`, left by a build
/// with the paid features.
pub fn role_active(state: &AppState) -> bool {
    state
        .data_dir()
        .is_some_and(|d| d.join("node").join("node.json").exists())
}

/// A role left by a build with the paid features has its keys in the Node's own keychain
/// entries, which only that build knows how to remove, so this says so.
pub fn delete_role(state: &AppState) -> Result<(), String> {
    if role_active(state) {
        return Err(
            "this computer's Node role was made by a copy of Almend with the paid features; \
             open that copy to delete it"
                .into(),
        );
    }
    Ok(())
}

pub fn activity_deleted(_state: &Arc<AppState>) {}

pub async fn node_jobs_paused(_state: &Arc<AppState>, _answer_secs: u64) -> Option<bool> {
    None
}

/// No Node in this build: the same answer as no Node paired.
pub async fn set_node_paused(
    _state: &Arc<AppState>,
    _paused: bool,
    _answer_secs: u64,
) -> IpcResult<bool> {
    Err(IpcError::new(
        "node_not_paired",
        "This computer isn't paired with a Node.",
    ))
}

/// Where a purchase's claim is kept while it waits for its payment. Delete all still removes
/// one left by a build with the paid features.
pub fn plan_claim_id() -> dn_secrets::SecretId {
    dn_secrets::SecretId::device("plan.claim")
}

pub fn migration_sets() -> Vec<dn_store::MigrationSet> {
    Vec::new()
}

/// What a chat shows about message versions. With no Node in this build, no other device
/// is waited for and no message is continued on two devices: only whether this device keeps
/// versions. Same shape as the paid build's answer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ChatVersions {
    pub on: bool,
    pub max: usize,
    pub behind: Vec<NoEntry>,
    pub forks: Vec<NoEntry>,
}

/// An entry this build never lists.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct NoEntry {}

pub fn chat_versions(
    db: &rusqlite::Connection,
    _conversation_id: dn_core::Id,
) -> Result<ChatVersions, String> {
    Ok(ChatVersions {
        on: dn_store::chat::versions_on(db).map_err(|e| e.to_string())?,
        max: dn_store::chat::MAX_VERSIONS,
        behind: Vec::new(),
        forks: Vec::new(),
    })
}

/// At start-up: message versions turn on, since no other device has to show them. A pairing
/// a build with the paid features made is left as it is.
pub fn versions_at_start(db: &rusqlite::Connection) -> Result<(), String> {
    if dn_sync::link::get(db).map_err(|e| e.to_string())?.is_none() {
        dn_store::chat::turn_versions_on(db).map_err(|e| e.to_string())?;
    }
    Ok(())
}
