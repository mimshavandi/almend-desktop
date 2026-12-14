//! What differs between the app and a Node, as the shared add-on backend meets it, and the
//! `HostBackend` calls that are the same on both: settings and secrets. Each runtime
//! implements [`AddonRuntime`]; its `HostBackend` calls these functions, so the ownership
//! claims, the taint rule and the error wording exist once.

use crate::store;
use dn_core::origin::Origins;
use dn_plugin_api::{Caller, PluginError};
use dn_secrets::{Secret, SecretId, SecretStore};
use rusqlite::Connection;
use std::ops::Deref;
use std::sync::Arc;

/// The runtime's database connection, held for the duration of one call.
pub type Db<'a> = Box<dyn Deref<Target = Connection> + 'a>;

/// The runtime an add-on's calls run on: the app or a Node.
pub trait AddonRuntime: Send + Sync {
    /// The runtime's database (blocking). An error says why it isn't available.
    fn db(&self) -> Result<Db<'_>, PluginError>;

    /// The runtime's secret store: the OS keychain on the desktop, the server store on a Node.
    fn secrets(&self) -> Result<Arc<dyn SecretStore>, PluginError>;

    /// Refuses a write to a store that can't keep an origin (settings, secrets) when the run
    /// holds `taint`, content of a service whose rules forbid keeping it (ADR-0022
    /// Amendment A). `what` is the thing refused ("a setting"). Only the runtime knows the
    /// rules, so the runtime decides.
    fn refuse_if_tainted(
        &self,
        caller: &Caller,
        taint: &Origins,
        what: &str,
    ) -> Result<(), PluginError>;
}

fn with_db<T, E: std::fmt::Display>(
    rt: &dyn AddonRuntime,
    f: impl FnOnce(&Connection) -> Result<T, E>,
) -> Result<T, PluginError> {
    let db = rt.db()?;
    f(&db).map_err(|e| PluginError::failed(format!("the local database failed: {e}")))
}

fn keychain(e: impl std::fmt::Display) -> PluginError {
    PluginError::unavailable(format!("The system keychain failed: {e}"))
}

pub fn setting_get(
    rt: &dyn AddonRuntime,
    caller: &Caller,
    key: &str,
) -> Result<Option<serde_json::Value>, PluginError> {
    with_db(rt, |db| store::setting_get(db, &caller.plugin_id, key))
}

pub fn setting_set(
    rt: &dyn AddonRuntime,
    caller: &Caller,
    taint: &Origins,
    key: &str,
    value: &serde_json::Value,
) -> Result<(), PluginError> {
    rt.refuse_if_tainted(caller, taint, "a setting")?;
    with_db(rt, |db| {
        store::setting_set(db, &caller.plugin_id, key, value)
    })
}

pub fn setting_remove(
    rt: &dyn AddonRuntime,
    caller: &Caller,
    key: &str,
) -> Result<(), PluginError> {
    with_db(rt, |db| store::setting_remove(db, &caller.plugin_id, key))
}

pub fn secret_get(
    rt: &dyn AddonRuntime,
    caller: &Caller,
    name: &str,
) -> Result<Option<String>, PluginError> {
    rt.secrets()?
        .get(&SecretId::addon(caller.plugin_id.as_str(), name))
        .map(|v| v.map(|s| s.expose().to_owned()))
        .map_err(keychain)
}

pub fn secret_set(
    rt: &dyn AddonRuntime,
    caller: &Caller,
    taint: &Origins,
    name: &str,
    value: String,
) -> Result<(), PluginError> {
    rt.refuse_if_tainted(caller, taint, "a secret")?;
    // Claimed first, so "Delete all" finds it even if the store's write half-fails.
    with_db(rt, |db| {
        Ok::<_, rusqlite::Error>(store::claim(
            db,
            store::Owned::Secret,
            &format!("{}/{name}", caller.plugin_id),
            &caller.plugin_id,
        ))
    })?
    .map_err(PluginError::not_allowed)?;
    rt.secrets()?
        .set(
            &SecretId::addon(caller.plugin_id.as_str(), name),
            &Secret::new(value),
        )
        .map_err(keychain)
}

pub fn secret_delete(
    rt: &dyn AddonRuntime,
    caller: &Caller,
    name: &str,
) -> Result<(), PluginError> {
    rt.secrets()?
        .delete(&SecretId::addon(caller.plugin_id.as_str(), name))
        .map(|_| ())
        .map_err(keychain)
}
