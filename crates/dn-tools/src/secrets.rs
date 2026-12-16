//! Minimal secret-store seam. The app passes [`DnSecrets`] (the OS keychain via `dn-secrets`);
//! tests use [`MemorySecretStore`].
//!
//! Values are looked up by *secret id* (e.g. `mcp.github.token`). Server configs only ever carry
//! ids, never the values themselves.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
#[error("secret store: {0}")]
pub struct SecretError(pub String);

/// Read/write access to secrets by id. Implementations must not log values.
pub trait SecretStore: Send + Sync {
    fn get(&self, secret_id: &str) -> Result<Option<String>, SecretError>;
    fn set(&self, secret_id: &str, value: &str) -> Result<(), SecretError>;
    fn delete(&self, secret_id: &str) -> Result<(), SecretError>;
}

impl<T: SecretStore + ?Sized> SecretStore for Arc<T> {
    fn get(&self, secret_id: &str) -> Result<Option<String>, SecretError> {
        (**self).get(secret_id)
    }
    fn set(&self, secret_id: &str, value: &str) -> Result<(), SecretError> {
        (**self).set(secret_id, value)
    }
    fn delete(&self, secret_id: &str) -> Result<(), SecretError> {
        (**self).delete(secret_id)
    }
}

/// Runs a keychain call on Tokio's blocking pool and waits for it without holding a runtime
/// worker. Async code uses this instead of calling the store directly: a keychain call can wait
/// for a long time (a gnome-keyring unlock prompt waits for the person), and on a runtime thread
/// that stalls every task on it (#949).
///
/// If the caller is dropped while the call waits (a cancelled sign-in, say), the call is not
/// stopped: it stays on its blocking thread until the keychain answers, and its result is
/// discarded.
pub async fn blocking<T: Send + 'static>(
    store: &Arc<dyn SecretStore>,
    f: impl FnOnce(&dyn SecretStore) -> Result<T, SecretError> + Send + 'static,
) -> Result<T, SecretError> {
    let store = store.clone();
    tokio::task::spawn_blocking(move || f(&*store))
        .await
        // A fixed text: the join error's own can carry the panic's message.
        .map_err(|_| SecretError("keychain task failed".into()))?
}

/// [`SecretStore`] over `dn-secrets` (OS keychain). dn-tools ids (`mcp.github.token`,
/// `mcp.github.oauth`) map to `SecretId::mcp(id)`, i.e. keychain account `mcp/<id>`.
///
/// Keychain calls may block briefly; they happen at connect / sign-in time, not per tool call.
#[derive(Clone)]
pub struct DnSecrets(pub Arc<dyn dn_secrets::SecretStore>);

impl std::fmt::Debug for DnSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DnSecrets")
    }
}

impl SecretStore for DnSecrets {
    fn get(&self, secret_id: &str) -> Result<Option<String>, SecretError> {
        self.0
            .get(&dn_secrets::SecretId::mcp(secret_id))
            .map(|v| v.map(|s| s.expose().to_owned()))
            .map_err(|e| SecretError(e.to_string()))
    }
    fn set(&self, secret_id: &str, value: &str) -> Result<(), SecretError> {
        self.0
            .set(
                &dn_secrets::SecretId::mcp(secret_id),
                &dn_secrets::Secret::new(value),
            )
            .map_err(|e| SecretError(e.to_string()))
    }
    fn delete(&self, secret_id: &str) -> Result<(), SecretError> {
        self.0
            .delete(&dn_secrets::SecretId::mcp(secret_id))
            .map(|_| ())
            .map_err(|e| SecretError(e.to_string()))
    }
}

/// In-memory store for tests. Not persistent.
#[derive(Default, Clone)]
pub struct MemorySecretStore {
    values: Arc<Mutex<HashMap<String, String>>>,
}

impl MemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for MemorySecretStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.values.lock().map(|v| v.len()).unwrap_or(0);
        f.debug_struct("MemorySecretStore")
            .field("entries", &n)
            .finish()
    }
}

impl SecretStore for MemorySecretStore {
    fn get(&self, secret_id: &str) -> Result<Option<String>, SecretError> {
        let values = self
            .values
            .lock()
            .map_err(|_| SecretError("poisoned".into()))?;
        Ok(values.get(secret_id).cloned())
    }
    fn set(&self, secret_id: &str, value: &str) -> Result<(), SecretError> {
        let mut values = self
            .values
            .lock()
            .map_err(|_| SecretError("poisoned".into()))?;
        values.insert(secret_id.to_owned(), value.to_owned());
        Ok(())
    }
    fn delete(&self, secret_id: &str) -> Result<(), SecretError> {
        let mut values = self
            .values
            .lock()
            .map_err(|_| SecretError("poisoned".into()))?;
        values.remove(secret_id);
        Ok(())
    }
}

/// A store that waits in every call until it is released, like a keychain waiting for the
/// person to answer an unlock prompt, and notes which thread the call ran on. Tests of async
/// code run on a current-thread runtime: a call made on the runtime's thread can never be
/// released by another task there, so it times out instead (#949).
#[cfg(test)]
pub(crate) struct GatedStore {
    inner: MemorySecretStore,
    gate: Mutex<std::sync::mpsc::Receiver<()>>,
    pub threads: Mutex<Vec<std::thread::ThreadId>>,
}

#[cfg(test)]
impl GatedStore {
    /// The store and the sender that lets one call through per message.
    pub fn new() -> (Arc<Self>, std::sync::mpsc::Sender<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let store = Arc::new(Self {
            inner: MemorySecretStore::new(),
            gate: Mutex::new(rx),
            threads: Mutex::default(),
        });
        (store, tx)
    }

    fn wait(&self) -> Result<(), SecretError> {
        self.threads
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        self.gate
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| SecretError("the keychain call was never released".into()))
    }
}

#[cfg(test)]
impl SecretStore for GatedStore {
    fn get(&self, secret_id: &str) -> Result<Option<String>, SecretError> {
        self.wait()?;
        self.inner.get(secret_id)
    }
    fn set(&self, secret_id: &str, value: &str) -> Result<(), SecretError> {
        self.wait()?;
        self.inner.set(secret_id, value)
    }
    fn delete(&self, secret_id: &str) -> Result<(), SecretError> {
        self.wait()?;
        self.inner.delete(secret_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A waiting keychain call doesn't hold the runtime: another task on the same one-thread
    /// runtime runs meanwhile and lets it through.
    #[tokio::test(flavor = "current_thread")]
    async fn blocking_leaves_the_runtime_free_while_a_call_waits() {
        let (store, release) = GatedStore::new();
        let store: Arc<dyn SecretStore> = store;
        let releaser = tokio::spawn(async move { release.send(()).unwrap() });
        let got = blocking(&store, |s| s.get("mcp.x")).await;
        releaser.await.unwrap();
        assert_eq!(got.unwrap(), None);
    }

    /// A keychain call that panics comes back as a fixed message, not the panic's text.
    #[tokio::test]
    async fn a_panicking_keychain_call_gives_a_fixed_message() {
        let store: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());
        let got: Result<(), SecretError> =
            blocking(&store, |_| panic!("the value was hunter2")).await;
        assert_eq!(got.unwrap_err(), SecretError("keychain task failed".into()));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn blocking_runs_the_call_off_the_runtime_thread() {
        let (store, release) = GatedStore::new();
        release.send(()).unwrap();
        let dynstore: Arc<dyn SecretStore> = store.clone();
        blocking(&dynstore, |s| s.get("mcp.x")).await.unwrap();
        let threads = store.threads.lock().unwrap();
        assert_eq!(threads.len(), 1);
        assert_ne!(threads[0], std::thread::current().id());
    }

    #[test]
    fn dn_secrets_adapter_round_trip() {
        let inner = Arc::new(dn_secrets::MemoryStore::new());
        let s = DnSecrets(inner.clone());
        assert_eq!(s.get("mcp.gh.token").unwrap(), None);
        s.set("mcp.gh.token", "v1").unwrap();
        assert_eq!(s.get("mcp.gh.token").unwrap().as_deref(), Some("v1"));
        let raw = dn_secrets::SecretStore::get(
            inner.as_ref(),
            &dn_secrets::SecretId::mcp("mcp.gh.token"),
        );
        assert!(raw.unwrap().is_some());
        s.delete("mcp.gh.token").unwrap();
        assert_eq!(s.get("mcp.gh.token").unwrap(), None);
        assert!(s.get("bad id with spaces").is_err());
    }
}
