// SPDX-License-Identifier: Elastic-2.0
//! A [`Host`] for this crate's tests: a database with the tables the Node features use, a
//! keychain in memory (never the real one) and, for a database in a folder, a tool executor
//! that records activity, as the app has.

use crate::error::{IpcError, IpcResult};
use crate::host::{AppState, Host};
use crate::node::NodeState;
use dn_core::Id;
use dn_secrets::{SecretError, SecretStore};
use dn_store::MigrationSet;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

pub struct TestHost {
    db: Mutex<Connection>,
    dir: Option<PathBuf>,
    node: NodeState,
    store: Arc<dyn SecretStore>,
    executor: Option<Arc<dn_tools::Executor>>,
}

fn sets() -> Vec<MigrationSet> {
    vec![
        MigrationSet::new("tool_ledger", dn_tools::migrations()),
        MigrationSet::new("tool_result", dn_tools::results::migrations()),
        MigrationSet::new("sync", dn_sync::migrations()),
        MigrationSet::new("jobs", dn_jobs::migrations()),
        MigrationSet::new("app_node_consents", crate::node_addons::migrations()),
    ]
}

/// A state with its database in memory and no executor.
pub fn in_memory() -> Arc<AppState> {
    Arc::new(TestHost {
        db: Mutex::new(dn_store::open_in_memory(&sets()).unwrap()),
        dir: None,
        node: NodeState::default(),
        store: Arc::new(dn_secrets::MemoryStore::new()),
        executor: None,
    })
}

/// A state with its database at `path`, as the app opens it, and a new keychain.
pub fn open_for_tests(path: &Path) -> Arc<AppState> {
    reopen_for_tests(path, Arc::new(dn_secrets::MemoryStore::new()))
}

/// [`open_for_tests`] again, with the keychain `store`, as a restart does.
pub fn reopen_for_tests(path: &Path, store: Arc<dyn SecretStore>) -> Arc<AppState> {
    let db = dn_store::open(path, &sets()).unwrap();
    let ledger = dn_store::open_connection(path).unwrap();
    let (gate, _approvals) = dn_tools::ApprovalGate::new(16);
    let executor = Arc::new(dn_tools::Executor::new(
        Arc::new(gate),
        Arc::new(Mutex::new(ledger)),
    ));
    executor
        .set_activity_connection(dn_store::open_connection(path).unwrap())
        .unwrap();
    executor.set_activity_key_store(Arc::new(dn_tools::DnSecrets(Arc::clone(&store))));
    Arc::new(TestHost {
        db: Mutex::new(db),
        dir: path.parent().map(Path::to_path_buf),
        node: NodeState::default(),
        store,
        executor: Some(executor),
    })
}

/// What the app's Delete all does for the Node features, in its order.
pub async fn delete_all(state: &Arc<AppState>) {
    crate::node::join_cancel(state.node()).await;
    crate::node_sync::stop_and_wait(state).await;
    crate::node_activity_run::stop_and_wait(state).await;
    let _ = crate::node_sync::leave(state);
    let _ = crate::node_role::delete_all(state);
}

impl Host for TestHost {
    fn db(&self) -> IpcResult<MutexGuard<'_, Connection>> {
        self.db
            .lock()
            .map_err(|_| IpcError::new("storage", "Local database is unavailable."))
    }
    fn db_mutex(&self) -> &Mutex<Connection> {
        &self.db
    }
    fn data_dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }
    fn node(&self) -> &NodeState {
        &self.node
    }
    fn secret_store(&self) -> &Arc<dyn SecretStore> {
        &self.store
    }
    fn executor(&self) -> Option<&Arc<dn_tools::Executor>> {
        self.executor.as_ref()
    }
    fn forget_purged_chat(&self, _conversation_id: Id) -> Vec<&'static str> {
        Vec::new()
    }
    fn keychain_error(&self, _e: &SecretError) -> Option<IpcError> {
        None
    }
    fn connect_catalogue(&self) -> IpcResult<dn_tools::catalogue::Catalogue> {
        Err(IpcError::new(
            "connect_unavailable",
            "No catalogue in tests.",
        ))
    }
    fn connect_catalogue_signed(&self) -> IpcResult<(String, String)> {
        Err(IpcError::new(
            "connect_unavailable",
            "No catalogue in tests.",
        ))
    }
    fn connect_offered(&self, _entry: &dn_tools::catalogue::Entry) -> bool {
        false
    }
    fn safe_sign_in_url(&self, _raw: &str) -> bool {
        false
    }
    fn plan_reminders_shown(&self) -> IpcResult<Vec<String>> {
        Ok(Vec::new())
    }
    fn add_plan_reminder_shown(&self, _key: String) -> IpcResult<()> {
        Ok(())
    }
}
