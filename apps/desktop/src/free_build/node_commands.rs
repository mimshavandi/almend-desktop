//! The Node features' commands, in a build without the `commercial` feature: the Node isn't
//! in this build, so each answers that (see `free_build`), except the role, which is simply
//! not on this computer. Names and arguments are those of `node_commands`, so the command
//! list and the UI stay the same.

use super::not_in_this_build;
use crate::commands::AppStateRef;
use crate::error::IpcResult;
use serde::{Deserialize, Serialize};

/// What these commands would send. Never sent by this build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotInThisBuild {}

/// What the add-on consent dialog showed. Not read by this build.
#[derive(Debug, Clone, Deserialize)]
pub struct Shown {}

/// What Settings › Devices shows about the role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum RoleView {
    NotActive,
}

#[tauri::command]
pub async fn node_overview(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_join_begin(_state: AppStateRef<'_>, _link: String) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_join_wait(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_join_cancel(_state: AppStateRef<'_>) -> IpcResult<()> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_remove_device(_state: AppStateRef<'_>, _id: String) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_unpair(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_pair_start(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_pair_progress(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_pair_answer(
    _state: AppStateRef<'_>,
    _accepted: bool,
    _attempt: String,
    _numbers: String,
) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_pair_cancel(_state: AppStateRef<'_>) -> IpcResult<()> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_sync_now(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_role(_state: AppStateRef<'_>) -> IpcResult<RoleView> {
    Ok(RoleView::NotActive)
}

#[tauri::command]
pub async fn node_role_activate(_state: AppStateRef<'_>, _licence: String) -> IpcResult<RoleView> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_role_retry(_state: AppStateRef<'_>) -> IpcResult<RoleView> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_role_discard(_state: AppStateRef<'_>) -> IpcResult<RoleView> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_forget(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_activity_status(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn retry_node_activity(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_connect_servers(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_connect_add(
    _state: AppStateRef<'_>,
    _entry_id: String,
) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_connect_remove(
    _state: AppStateRef<'_>,
    _server: String,
) -> IpcResult<NotInThisBuild> {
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

#[tauri::command]
pub async fn node_connect_cancel_signin(_server: String) -> IpcResult<()> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_addons(_state: AppStateRef<'_>) -> IpcResult<NotInThisBuild> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_addons_set_paused(_state: AppStateRef<'_>, _paused: bool) -> IpcResult<bool> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn node_addon_consent(
    _state: AppStateRef<'_>,
    _id: String,
    _shown: Shown,
    _answer: crate::addons::ConsentAnswer,
) -> IpcResult<()> {
    Err(not_in_this_build())
}

// Settings › Plan.

/// What Settings › Plan shows. Never sent by this build.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanView {}

#[tauri::command]
pub async fn plan_view(_state: AppStateRef<'_>) -> IpcResult<PlanView> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_send_code(_email: String, _restore: bool) -> IpcResult<()> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_start_trial(
    _state: AppStateRef<'_>,
    _email: String,
    _code: String,
) -> IpcResult<PlanView> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_buy(_state: AppStateRef<'_>) -> IpcResult<String> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_check_payment(_state: AppStateRef<'_>) -> IpcResult<bool> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_cancel_payment(_state: AppStateRef<'_>) -> IpcResult<bool> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_enter_licence(_state: AppStateRef<'_>, _licence: String) -> IpcResult<PlanView> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_restore(
    _state: AppStateRef<'_>,
    _email: String,
    _code: String,
) -> IpcResult<PlanView> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_refresh(_state: AppStateRef<'_>) -> IpcResult<PlanView> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_open_subscription_page(
    _app: tauri::AppHandle,
    _state: AppStateRef<'_>,
) -> IpcResult<()> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_reminder_shown(_state: AppStateRef<'_>, _key: String) -> IpcResult<()> {
    Err(not_in_this_build())
}
