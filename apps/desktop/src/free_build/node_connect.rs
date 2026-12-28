//! Connect on the Node, in a build without the `commercial` feature: the Node isn't in this
//! build, so every command answers that (see `free_build`).

use super::not_in_this_build;
use crate::commands::AppStateRef;
use crate::error::IpcResult;
use serde::Serialize;

/// The Node's Connect servers. Never sent by this build.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NodeConnect {}

/// What adding or removing a server did. Never sent by this build.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NodeConnectDone {}

#[tauri::command]
pub async fn node_connect_servers(_state: AppStateRef<'_>) -> IpcResult<NodeConnect> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_connect_add(
    _state: AppStateRef<'_>,
    _entry_id: String,
) -> IpcResult<NodeConnectDone> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_connect_remove(
    _state: AppStateRef<'_>,
    _server: String,
) -> IpcResult<NodeConnectDone> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_connect_cancel_signin(_server: String) -> IpcResult<()> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_connect_signin(
    _app: tauri::AppHandle,
    _state: AppStateRef<'_>,
    _server: String,
) -> IpcResult<()> {
    Err(not_in_this_build())
}
