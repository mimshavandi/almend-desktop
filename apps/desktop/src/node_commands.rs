//! The Tauri commands of the Node features (Settings › Devices, the Node role, Connect on
//! the Node, a Node's add-ons and activity) and of Settings › Plan. The work is in `almend_desktop_node`; these
//! only hand it the app's state. A build without the `commercial` feature has
//! `free_build::node_commands` in their place, with the same names.

use crate::addons::ConsentAnswer;
use crate::commands::AppStateRef;
use crate::error::IpcResult;
use almend_desktop_node::host::AppState as NodeHost;
use almend_desktop_node::{
    node, node_activity_run, node_addons, node_connect, node_pair, node_role, plan,
};
use std::sync::Arc;

/// The app's state as the Node features take it.
fn host(state: &AppStateRef<'_>) -> Arc<NodeHost> {
    state.inner().clone()
}

/// The paired Node's status and devices, asked now; `paired: null` when none.
#[tauri::command]
pub async fn node_overview(state: AppStateRef<'_>) -> IpcResult<node::NodeOverview> {
    node::overview(&host(&state)).await
}

/// Starts joining the Node in `link` (from `dn node pair`); returns the check numbers.
#[tauri::command]
pub async fn node_join_begin(state: AppStateRef<'_>, link: String) -> IpcResult<node::JoinStarted> {
    let st = host(&state);
    node::join_begin(&st, st.node(), &link).await
}

/// Waits until the person answers on the Node, then records it.
#[tauri::command]
pub async fn node_join_wait(state: AppStateRef<'_>) -> IpcResult<node::NodeOverview> {
    let st = host(&state);
    node::join_wait(&st, st.node()).await
}

/// "They don't match" or Cancel: nothing is added.
#[tauri::command]
pub async fn node_join_cancel(state: AppStateRef<'_>) -> IpcResult<()> {
    node::join_cancel(&state.node).await;
    Ok(())
}

#[tauri::command]
pub async fn node_remove_device(
    state: AppStateRef<'_>,
    id: String,
) -> IpcResult<node::NodeOverview> {
    node::remove_device(&host(&state), &id).await
}

#[tauri::command]
pub async fn node_unpair(state: AppStateRef<'_>) -> IpcResult<node::NodeOverview> {
    node::unpair(&host(&state)).await
}

/// Asks the paired Node for a code that pairs another device; the Node holds it for ten
/// minutes (ADR-0014 §2).
#[tauri::command]
pub async fn node_pair_start(state: AppStateRef<'_>) -> IpcResult<node_pair::PairOffer> {
    node_pair::start(&host(&state)).await
}

/// Where the pairing this computer opened stands: waiting, the check numbers, or how it ended.
#[tauri::command]
pub async fn node_pair_progress(
    state: AppStateRef<'_>,
) -> IpcResult<dn_sync::transport::PairProgress> {
    node_pair::progress(&host(&state)).await
}

/// "They match" or "They don't match" for the numbers the other device shows; `attempt` and
/// `numbers` are the ones the dialog was showing.
#[tauri::command]
pub async fn node_pair_answer(
    state: AppStateRef<'_>,
    accepted: bool,
    attempt: String,
    numbers: String,
) -> IpcResult<dn_sync::transport::PairProgress> {
    node_pair::answer(&host(&state), accepted, &attempt, &numbers).await
}

/// Closing the dialog: the code stops working.
#[tauri::command]
pub async fn node_pair_cancel(state: AppStateRef<'_>) -> IpcResult<()> {
    node_pair::cancel(&host(&state)).await
}

/// "Sync now": a sync round at once (and sync starts again after it stopped).
#[tauri::command]
pub async fn node_sync_now(state: AppStateRef<'_>) -> IpcResult<node::NodeOverview> {
    node::sync_now(&host(&state)).await
}

/// Whether this computer holds the Node role, and its licence's state (ADR-0025 §1, §9).
#[tauri::command]
pub async fn node_role(state: AppStateRef<'_>) -> IpcResult<node_role::RoleView> {
    node_role::status(&host(&state)).await
}

/// Makes this computer the Node, if the licence file's text is a paid or trial licence in
/// force. Nothing is created otherwise.
#[tauri::command]
pub async fn node_role_activate(
    state: AppStateRef<'_>,
    licence: String,
) -> IpcResult<node_role::RoleView> {
    node_role::activate(&host(&state), licence).await
}

/// Tries again to make this computer the Node with the licence a failed activation kept.
#[tauri::command]
pub async fn node_role_retry(state: AppStateRef<'_>) -> IpcResult<node_role::RoleView> {
    node_role::retry(&host(&state)).await
}

/// Forgets the licence a failed activation kept, when the person chooses to.
#[tauri::command]
pub async fn node_role_discard(state: AppStateRef<'_>) -> IpcResult<node_role::RoleView> {
    node_role::discard(&host(&state)).await
}

/// Forgets the Node on this computer only (a Node that is gone or removed this computer).
#[tauri::command]
pub async fn node_forget(state: AppStateRef<'_>) -> IpcResult<node::NodeOverview> {
    node::forget(&host(&state)).await
}

/// What the screen shows about the paired Node's rows: reachable, unreachable (with the
/// reason), a Delete the Node hasn't heard yet.
#[tauri::command]
pub async fn node_activity_status(state: AppStateRef<'_>) -> IpcResult<node_activity_run::Status> {
    Ok(state.node.activity.status())
}

/// "Retry": a try now; the status after it.
#[tauri::command]
pub async fn retry_node_activity(state: AppStateRef<'_>) -> IpcResult<node_activity_run::Status> {
    Ok(node_activity_run::run_once(&host(&state)).await)
}

#[tauri::command]
pub async fn node_connect_servers(state: AppStateRef<'_>) -> IpcResult<node_connect::NodeConnect> {
    node_connect::node_connect_servers(&host(&state)).await
}

#[tauri::command]
pub async fn node_connect_add(
    state: AppStateRef<'_>,
    entry_id: String,
) -> IpcResult<node_connect::NodeConnectDone> {
    node_connect::node_connect_add(&host(&state), entry_id).await
}

#[tauri::command]
pub async fn node_connect_remove(
    state: AppStateRef<'_>,
    server: String,
) -> IpcResult<node_connect::NodeConnectDone> {
    node_connect::node_connect_remove(&host(&state), server).await
}

#[tauri::command]
pub async fn node_connect_signin(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    server: String,
) -> IpcResult<()> {
    node_connect::node_connect_signin(app, &host(&state), server).await
}

#[tauri::command]
pub async fn node_connect_cancel_signin(server: String) -> IpcResult<()> {
    node_connect::node_connect_cancel_signin(server).await
}

/// The add-ons the paired Node reports (the "On ‹Node›" card), asked now.
#[tauri::command]
pub async fn node_addons(state: AppStateRef<'_>) -> IpcResult<node_addons::NodeAddons> {
    node_addons::list(&host(&state)).await
}

/// Pauses or resumes every background job on the Node; `Ok` is the state the Node now holds.
#[tauri::command]
pub async fn node_addons_set_paused(state: AppStateRef<'_>, paused: bool) -> IpcResult<bool> {
    node_addons::set_paused_now(&host(&state), paused).await
}

/// The person's choice for a Node's add-on, signed here and sent once to the Node.
#[tauri::command]
pub async fn node_addon_consent(
    state: AppStateRef<'_>,
    id: String,
    shown: node_addons::Shown,
    answer: ConsentAnswer,
) -> IpcResult<()> {
    node_addons::consent(&host(&state), id, shown, answer).await
}

// Settings › Plan.

#[tauri::command]
pub async fn plan_view(state: AppStateRef<'_>) -> IpcResult<plan::PlanView> {
    plan::plan_view(&host(&state)).await
}

#[tauri::command]
pub async fn plan_send_code(email: String, restore: bool) -> IpcResult<()> {
    plan::plan_send_code(email, restore).await
}

#[tauri::command]
pub async fn plan_start_trial(
    state: AppStateRef<'_>,
    email: String,
    code: String,
) -> IpcResult<plan::PlanView> {
    plan::plan_start_trial(&host(&state), email, code).await
}

#[tauri::command]
pub async fn plan_buy(state: AppStateRef<'_>) -> IpcResult<String> {
    plan::plan_buy(&host(&state)).await
}

#[tauri::command]
pub async fn plan_check_payment(state: AppStateRef<'_>) -> IpcResult<bool> {
    plan::plan_check_payment(&host(&state)).await
}

#[tauri::command]
pub async fn plan_cancel_payment(state: AppStateRef<'_>) -> IpcResult<bool> {
    plan::plan_cancel_payment(&host(&state)).await
}

#[tauri::command]
pub async fn plan_enter_licence(
    state: AppStateRef<'_>,
    licence: String,
) -> IpcResult<plan::PlanView> {
    plan::plan_enter_licence(&host(&state), licence).await
}

#[tauri::command]
pub async fn plan_restore(
    state: AppStateRef<'_>,
    email: String,
    code: String,
) -> IpcResult<plan::PlanView> {
    plan::plan_restore(&host(&state), email, code).await
}

#[tauri::command]
pub async fn plan_refresh(state: AppStateRef<'_>) -> IpcResult<plan::PlanView> {
    plan::plan_refresh(&host(&state)).await
}

/// Opens the subscription page in the browser at once. Its address comes from the licence
/// service over https, never from the webview, so it is trusted by where it comes from; it
/// carries a sign-in token, so it is never returned to the webview or logged (#2033).
#[tauri::command]
pub async fn plan_open_subscription_page(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
) -> IpcResult<()> {
    let url = plan::plan_subscription_page(&host(&state)).await?;
    let u = crate::links::check_link(&url).map_err(|r| crate::error::IpcError::new("plan", r.0))?;
    if u.scheme() != "https" {
        return Err(crate::error::IpcError::new(
            "plan",
            "The subscription page isn't an https address.",
        ));
    }
    crate::commands::open_in_browser(&app, &u)
}

#[tauri::command]
pub async fn plan_reminder_shown(state: AppStateRef<'_>, key: String) -> IpcResult<()> {
    plan::plan_reminder_shown(&host(&state), key).await
}
