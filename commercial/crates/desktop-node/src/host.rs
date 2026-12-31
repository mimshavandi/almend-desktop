// SPDX-License-Identifier: Elastic-2.0
//! What the Node features need from the desktop app: its database, keychain, tool executor
//! and a few of its helpers. The app implements [`Host`] for its state; tests use
//! `test_host`.

use crate::error::{IpcError, IpcResult};
use crate::node::NodeState;
use dn_core::Id;
use dn_secrets::{SecretError, SecretStore};
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

pub trait Host: Send + Sync + 'static {
    /// The main database, locked.
    fn db(&self) -> IpcResult<MutexGuard<'_, Connection>>;
    /// The database itself, for work that takes and lets go of it in batches (sync).
    fn db_mutex(&self) -> &Mutex<Connection>;
    /// The folder the app keeps its data in, or `None` for an in-memory state.
    fn data_dir(&self) -> Option<&Path>;
    /// What the Node features keep while the app runs.
    fn node(&self) -> &NodeState;
    /// The keychain.
    fn secret_store(&self) -> &Arc<dyn SecretStore>;
    /// The tool executor, if the app has one.
    fn executor(&self) -> Option<&Arc<dn_tools::Executor>>;
    /// A chat was purged on another device: stop its reply and remove what the app keeps for
    /// it. Blocking. Returns the parts it could not remove.
    fn forget_purged_chat(&self, conversation_id: Id) -> Vec<&'static str>;
    /// A keychain failure in the user's words, if it is one the app explains.
    fn keychain_error(&self, e: &SecretError) -> Option<IpcError>;
    /// The reviewed services catalogue as shipped with the app, checked.
    fn connect_catalogue(&self) -> IpcResult<dn_tools::catalogue::Catalogue>;
    /// The shipped catalogue's text and signature, for a Node to check itself.
    fn connect_catalogue_signed(&self) -> IpcResult<(String, String)>;
    /// The entry is offered in this app.
    fn connect_offered(&self, entry: &dn_tools::catalogue::Entry) -> bool;
    /// A sign-in page address the app is willing to open.
    fn safe_sign_in_url(&self, raw: &str) -> bool;
    /// The end-of-trial reminders already shown (Settings › Plan).
    fn plan_reminders_shown(&self) -> IpcResult<Vec<String>>;
    /// Records that an end-of-trial reminder was shown.
    fn add_plan_reminder_shown(&self, key: String) -> IpcResult<()>;
}

/// So a `&Arc<AppState>` passes where a `&AppState` is asked for.
impl<H: Host + ?Sized> Host for Arc<H> {
    fn db(&self) -> IpcResult<MutexGuard<'_, Connection>> {
        (**self).db()
    }
    fn db_mutex(&self) -> &Mutex<Connection> {
        (**self).db_mutex()
    }
    fn data_dir(&self) -> Option<&Path> {
        (**self).data_dir()
    }
    fn node(&self) -> &NodeState {
        (**self).node()
    }
    fn secret_store(&self) -> &Arc<dyn SecretStore> {
        (**self).secret_store()
    }
    fn executor(&self) -> Option<&Arc<dn_tools::Executor>> {
        (**self).executor()
    }
    fn forget_purged_chat(&self, conversation_id: Id) -> Vec<&'static str> {
        (**self).forget_purged_chat(conversation_id)
    }
    fn keychain_error(&self, e: &SecretError) -> Option<IpcError> {
        (**self).keychain_error(e)
    }
    fn connect_catalogue(&self) -> IpcResult<dn_tools::catalogue::Catalogue> {
        (**self).connect_catalogue()
    }
    fn connect_catalogue_signed(&self) -> IpcResult<(String, String)> {
        (**self).connect_catalogue_signed()
    }
    fn connect_offered(&self, entry: &dn_tools::catalogue::Entry) -> bool {
        (**self).connect_offered(entry)
    }
    fn safe_sign_in_url(&self, raw: &str) -> bool {
        (**self).safe_sign_in_url(raw)
    }
    fn plan_reminders_shown(&self) -> IpcResult<Vec<String>> {
        (**self).plan_reminders_shown()
    }
    fn add_plan_reminder_shown(&self, key: String) -> IpcResult<()> {
        (**self).add_plan_reminder_shown(key)
    }
}

/// The app's state as the Node features see it.
pub type AppState = dyn Host;
