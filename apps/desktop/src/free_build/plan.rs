//! Settings › Plan, in a build without the `commercial` feature: no licence service and no
//! Node role, so every command answers that this build doesn't include them (see
//! `free_build`).

use super::not_in_this_build;
use crate::commands::AppStateRef;
use crate::error::IpcResult;
use dn_secrets::SecretId;
use serde::Serialize;

/// Where a purchase's claim is kept while it waits for its payment. "Delete all local data"
/// still removes one left by a build with the paid features.
pub fn claim_id() -> SecretId {
    SecretId::device("plan.claim")
}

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
pub async fn plan_cancel_payment(_state: AppStateRef<'_>) -> IpcResult<()> {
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
pub async fn plan_subscription_page(_state: AppStateRef<'_>) -> IpcResult<String> {
    Err(not_in_this_build())
}

#[tauri::command]
pub async fn plan_reminder_shown(_state: AppStateRef<'_>, _key: String) -> IpcResult<()> {
    Err(not_in_this_build())
}
