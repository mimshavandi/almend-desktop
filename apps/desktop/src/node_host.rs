//! The app's side of the Node features in `almend_desktop_node`: its state as their
//! [`Host`], and the few places the app calls them (start-up, Delete all, Stop everything,
//! Delete activity). A build without the `commercial` feature has `free_build::node_host` in
//! its place, with the same functions.

use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use almend_desktop_node::host::{AppState as NodeHost, Host};
use almend_desktop_node::node::NodeState;
use dn_core::Id;
use dn_secrets::{SecretError, SecretStore};
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

impl Host for AppState {
    fn db(&self) -> IpcResult<MutexGuard<'_, Connection>> {
        AppState::db(self)
    }
    fn db_mutex(&self) -> &Mutex<Connection> {
        self.db_handle()
    }
    fn data_dir(&self) -> Option<&Path> {
        AppState::data_dir(self)
    }
    fn node(&self) -> &NodeState {
        &self.node
    }
    fn secret_store(&self) -> &Arc<dyn SecretStore> {
        &self.keys.store
    }
    fn executor(&self) -> Option<&Arc<dn_tools::Executor>> {
        self.executor.as_ref()
    }
    fn forget_purged_chat(&self, conversation_id: Id) -> Vec<&'static str> {
        AppState::forget_purged_chat(self, conversation_id)
    }
    fn keychain_error(&self, e: &SecretError) -> Option<IpcError> {
        crate::secrets::KeychainStatus::from_error(e).error()
    }
    fn connect_catalogue(&self) -> IpcResult<dn_tools::catalogue::Catalogue> {
        crate::connect::load().map_err(|e| crate::connect::unavailable(&e))
    }
    fn connect_catalogue_signed(&self) -> IpcResult<(String, String)> {
        crate::connect::shipped().map_err(|e| crate::connect::unavailable(&e))
    }
    fn connect_offered(&self, entry: &dn_tools::catalogue::Entry) -> bool {
        use crate::connect::EntryExt;
        entry.offered()
    }
    fn safe_sign_in_url(&self, raw: &str) -> bool {
        crate::mcp::safe_sign_in_url(raw)
    }
    fn plan_reminders_shown(&self) -> IpcResult<Vec<String>> {
        Ok(self.settings()?.plan_reminders_shown.into_iter().collect())
    }
    fn add_plan_reminder_shown(&self, key: String) -> IpcResult<()> {
        let mut settings = self.settings()?;
        settings.plan_reminders_shown.insert(key);
        self.save_settings(&settings)
    }
}

fn host(state: &Arc<AppState>) -> Arc<NodeHost> {
    state.clone()
}

/// At start-up: sync and the copying of the Node's activity begin if a Node is paired.
pub fn start(state: &Arc<AppState>) {
    let h = host(state);
    almend_desktop_node::node_sync::start(&h);
    almend_desktop_node::node_activity_run::start(&h);
    // A Node that already has devices paired with it runs with the app.
    almend_desktop_node::node_run::resume(&h);
}

/// The app is closing: this computer's own Node stops and lets go of its port and database.
pub fn stop_at_exit(state: &Arc<AppState>) {
    tauri::async_runtime::block_on(almend_desktop_node::node_run::stop(&*host(state)));
}

/// First step of Delete all: a join waiting on a Node records nothing afterwards, this
/// computer's own Node stops and can't start again, and a sync round or activity copy still
/// running ends before its keys and tables are deleted.
pub async fn stop_for_delete_all(state: &Arc<AppState>) -> DeleteGuard {
    let h = host(state);
    almend_desktop_node::node::join_cancel(&state.node).await;
    let guard = almend_desktop_node::node_run::block_for_delete(&h).await;
    almend_desktop_node::node_sync::stop_and_wait(&h).await;
    almend_desktop_node::node_activity_run::stop_and_wait(&h).await;
    guard
}

/// Held while Delete all runs: this computer's own Node can't start until it is dropped, however
/// the deletion ends.
pub use almend_desktop_node::node_run::DeleteGuard;

/// Ends sync with the Node for Delete all. `Ok(false)`: some group keys may remain.
pub fn leave_sync(state: &AppState) -> Result<bool, String> {
    almend_desktop_node::node_sync::leave(state)
}

/// This computer holds the Node role.
pub fn role_active(state: &AppState) -> bool {
    almend_desktop_node::node_role::is_active(state)
}

/// Delete all for the Node role: its keys, licence, database and folder.
pub fn delete_role(state: &AppState) -> Result<(), String> {
    almend_desktop_node::node_role::delete_all(state)
}

/// The activity list was deleted here: a paired Node is told as soon as it can be reached.
pub fn activity_deleted(state: &Arc<AppState>) {
    almend_desktop_node::node_activity_run::nudge(&host(state));
}

/// Whether the paired Node holds its jobs paused now; `None` when it can't be asked.
pub async fn node_jobs_paused(state: &Arc<AppState>, answer_secs: u64) -> Option<bool> {
    almend_desktop_node::node_addons::jobs_paused(&host(state), answer_secs).await
}

/// Pauses or resumes the paired Node's jobs, waiting `answer_secs` for its answer.
pub async fn set_node_paused(
    state: &Arc<AppState>,
    paused: bool,
    answer_secs: u64,
) -> IpcResult<bool> {
    almend_desktop_node::node_addons::set_paused(&host(state), paused, answer_secs).await
}

/// Where a purchase's claim is kept while it waits for its payment (Delete all removes it).
pub fn plan_claim_id() -> dn_secrets::SecretId {
    almend_desktop_node::plan::claim_id()
}

/// The migrations of the tables the Node features keep in the app's database.
pub fn migration_sets() -> Vec<dn_store::MigrationSet> {
    vec![dn_store::MigrationSet::new(
        "app_node_consents",
        almend_desktop_node::node_addons::migrations(),
    )]
}

/// What a chat shows about message versions (dn-sync.md §6.3.1).
pub use almend_desktop_node::chat_versions::{ChatVersions, chat_versions};

/// At start-up: message versions turn on when no Node is paired; with one, sync turns them
/// on once the group has them on.
pub fn versions_at_start(db: &Connection) -> Result<(), String> {
    almend_desktop_node::chat_versions::versions_when_unpaired(db)
}
