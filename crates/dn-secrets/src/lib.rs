//! dn-secrets — BYOK provider keys and MCP tokens in the OS keychain (ADR-0007).
//!
//! Values never go to SQLite or logs: [`Secret`] redacts itself in `Debug`/`Display` and
//! wipes its memory on drop (`zeroize`), and errors carry ids, never values. Other crates
//! depend on the [`SecretStore`] trait and use [`MemoryStore`] in tests; the app wires in
//! [`KeyringStore`].
//!
//! **Async callers must not call a store directly from a runtime thread.** The keychain
//! calls block, and on Linux the Secret Service backend runs its own `block_on`, which
//! panics inside a Tokio runtime. Use [`AsyncSecrets`], which runs each call in
//! `spawn_blocking`.

pub mod server;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use zeroize::Zeroizing;

/// Keychain service name all entries live under.
pub const DEFAULT_SERVICE: &str = dn_core::APP_ID;

/// Largest secret every backend can store, in UTF-16 code units: Windows Credential
/// Manager caps the blob at 2560 bytes and `keyring` stores UTF-16. Enforced on every
/// platform so behaviour is the same everywhere (about 1280 ASCII characters).
pub const MAX_SECRET_UTF16_UNITS: usize = 1280;

/// What a secret is for. Part of the keychain account name, so ids never collide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SecretKind {
    /// API key for a BYOK provider or OpenAI-compatible endpoint (`byok:<provider>`).
    ProviderKey,
    /// OAuth / bearer token for an MCP server.
    McpToken,
    /// This device's own private keys for pairing and sync (ADR-0014 §2), e.g.
    /// `device/identity`. Never leaves the device.
    DeviceKey,
    /// A secret an add-on keeps (ADR-0013 §4), `addon/<add-on id>/<name>`. The host owns
    /// these ids and deletes them with the add-on's data.
    AddonSecret,
}

impl SecretKind {
    fn prefix(self) -> &'static str {
        match self {
            Self::ProviderKey => "provider",
            Self::McpToken => "mcp",
            Self::DeviceKey => "device",
            Self::AddonSecret => "addon",
        }
    }
}

/// Identifies one secret, e.g. `provider/openai` or `mcp/github`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SecretId {
    pub kind: SecretKind,
    pub id: String,
}

impl SecretId {
    pub fn provider(id: impl Into<String>) -> Self {
        Self {
            kind: SecretKind::ProviderKey,
            id: id.into(),
        }
    }

    pub fn mcp(id: impl Into<String>) -> Self {
        Self {
            kind: SecretKind::McpToken,
            id: id.into(),
        }
    }

    pub fn device(id: impl Into<String>) -> Self {
        Self {
            kind: SecretKind::DeviceKey,
            id: id.into(),
        }
    }

    /// One of an add-on's secrets: `addon/<plugin_id>/<name>`.
    pub fn addon(plugin_id: &str, name: &str) -> Self {
        Self {
            kind: SecretKind::AddonSecret,
            id: format!("{plugin_id}/{name}"),
        }
    }

    /// Keychain account name: `<kind>/<id>`.
    pub fn account(&self) -> String {
        format!("{}/{}", self.kind.prefix(), self.id)
    }

    fn validate(&self) -> Result<(), SecretError> {
        let part_ok = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        };
        // An add-on's secret is `<plugin_id>/<name>`: two such parts, nothing else.
        let ok = self.id.len() <= 128
            && match self.kind {
                SecretKind::AddonSecret => {
                    matches!(self.id.split_once('/'), Some((p, n)) if part_ok(p) && part_ok(n))
                }
                _ => part_ok(&self.id),
            };
        if ok {
            Ok(())
        } else {
            Err(SecretError::InvalidId(self.account()))
        }
    }
}

impl fmt::Display for SecretId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.account())
    }
}

/// A secret value. `Debug` and `Display` print `***`; call [`expose`](Self::expose) to use it.
/// The buffer is zeroed on drop, including for clones (each clone owns a zeroizing copy).
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub(crate) Zeroizing<String>);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// The raw value. Only pass it straight to where it is needed (e.g. an HTTP header).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

impl From<String> for Secret {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}

impl From<&str> for Secret {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

/// Errors never contain secret values.
#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum SecretError {
    #[error("invalid secret id `{0}`")]
    InvalidId(String),
    #[error("empty secret value for `{0}`")]
    EmptyValue(String),
    /// Value longer than [`MAX_SECRET_UTF16_UNITS`].
    #[error("secret `{id}` is too large (max {max} UTF-16 code units)")]
    TooLarge { id: String, max: usize },
    /// The user (or OS policy) refused access to the keychain, or it is locked.
    #[error("access to the OS keychain was denied: {0}")]
    Denied(String),
    /// No usable OS keychain (e.g. no Secret Service on a headless Linux box).
    #[error("OS keychain unavailable: {0}")]
    Unavailable(String),
    /// A Node's passphrase-protected store hasn't been unlocked yet (`dn node unlock`).
    #[error("the secret store is locked; unlock it with `dn node unlock`")]
    Locked,
    #[error("OS keychain error for `{id}`: {message}")]
    Backend { id: String, message: String },
}

/// Where secrets are kept. Implementations must be thread-safe and must not log values.
///
/// Calls may block on the OS keychain; from async code, run them in `spawn_blocking`.
pub trait SecretStore: Send + Sync {
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError>;
    fn set(&self, id: &SecretId, value: &Secret) -> Result<(), SecretError>;
    /// Returns whether something was deleted.
    fn delete(&self, id: &SecretId) -> Result<bool, SecretError>;
}

pub(crate) fn check(id: &SecretId, value: Option<&Secret>) -> Result<(), SecretError> {
    id.validate()?;
    if let Some(v) = value {
        if v.0.is_empty() {
            return Err(SecretError::EmptyValue(id.account()));
        }
        if v.0.encode_utf16().count() > MAX_SECRET_UTF16_UNITS {
            return Err(SecretError::TooLarge {
                id: id.account(),
                max: MAX_SECRET_UTF16_UNITS,
            });
        }
    }
    Ok(())
}

/// Set in CI's Rust test job (and by anyone who wants the same check locally): the OS
/// keychain may then only be opened under a test service name, one ending in `.test`, so
/// no test can read, overwrite or delete the app's real keys. `cargo test` of this crate
/// checks the same without it. Tests use [`MemoryStore`].
pub const TEST_KEYCHAIN_ONLY_ENV: &str = "ALMEND_TEST_KEYCHAIN_ONLY";

/// Panics when a test opens the real keychain (see [`TEST_KEYCHAIN_ONLY_ENV`]). A panic,
/// not an error: callers may treat a keychain error as "no key", which would hide it.
fn refuse_real_keychain_in_tests(service: &str) {
    let guarded = cfg!(test) || std::env::var_os(TEST_KEYCHAIN_ONLY_ENV).is_some();
    assert!(
        !guarded || service.ends_with(".test"),
        "a test opened the real OS keychain (service `{service}`): use MemoryStore, or a \
         keychain test under a service name ending in `.test`"
    );
}

/// OS keychain: macOS Keychain, Windows Credential Manager, Linux Secret Service.
#[derive(Clone, Debug)]
pub struct KeyringStore {
    service: String,
}

impl Default for KeyringStore {
    fn default() -> Self {
        Self::new(DEFAULT_SERVICE)
    }
}

impl KeyringStore {
    pub fn new(service: impl Into<String>) -> Self {
        let service = service.into();
        refuse_real_keychain_in_tests(&service);
        Self { service }
    }

    fn entry(&self, id: &SecretId) -> Result<keyring_core::Entry, SecretError> {
        let store = platform_store().map_err(|e| map_err(id, e))?;
        keyring_core::Entry::new_in_store(&store, &self.service, &id.account())
            .map_err(|e| map_err(id, e))
    }
}

/// The OS keychain's store, opened for each call, so a keychain that isn't ready yet (no
/// session bus at login) works on the next call. Each store names and encodes entries as
/// `keyring` 3 did, so keys saved before #1892 are found.
#[cfg(target_os = "macos")]
fn platform_store() -> keyring_core::Result<Arc<keyring_core::CredentialStore>> {
    let store: Arc<keyring_core::CredentialStore> =
        apple_native_keyring_store::keychain::Store::new()?;
    Ok(store)
}

#[cfg(target_os = "ios")]
fn platform_store() -> keyring_core::Result<Arc<keyring_core::CredentialStore>> {
    let store: Arc<keyring_core::CredentialStore> =
        apple_native_keyring_store::protected::Store::new()?;
    Ok(store)
}

#[cfg(target_os = "windows")]
fn platform_store() -> keyring_core::Result<Arc<keyring_core::CredentialStore>> {
    let store: Arc<keyring_core::CredentialStore> = windows_native_keyring_store::Store::new()?;
    Ok(store)
}

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
fn platform_store() -> keyring_core::Result<Arc<keyring_core::CredentialStore>> {
    let store: Arc<keyring_core::CredentialStore> =
        zbus_secret_service_keyring_store::Store::new()?;
    Ok(store)
}

#[cfg(any(target_os = "android", not(any(unix, target_os = "windows"))))]
fn platform_store() -> keyring_core::Result<Arc<keyring_core::CredentialStore>> {
    Err(keyring_core::Error::NotSupportedByStore(
        "no OS keychain on this platform".to_string(),
    ))
}

fn map_err(id: &SecretId, e: keyring_core::Error) -> SecretError {
    match e {
        keyring_core::Error::PlatformFailure(_) => SecretError::Unavailable(e.to_string()),
        keyring_core::Error::NoStorageAccess(_) => SecretError::Denied(e.to_string()),
        // `keyring` error texts describe the failure, not the stored value.
        other => SecretError::Backend {
            id: id.account(),
            message: other.to_string(),
        },
    }
}

/// Runs `f` where it may block on the keyring: on this thread, or, when this thread is one
/// of a Tokio runtime's, on a short-lived thread of its own. The Linux Secret Service
/// backend blocks with `zbus`'s `block_on`, which panics ("Cannot start a runtime from
/// within a runtime") on a runtime's worker thread, and callers such as the MCP sign-in
/// reach the store from `async` code (#947). A panic in `f` goes on as the same panic.
fn off_runtime<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    if tokio::runtime::Handle::try_current().is_err() {
        return f();
    }
    std::thread::scope(|s| s.spawn(f).join()).unwrap_or_else(|p| std::panic::resume_unwind(p))
}

impl SecretStore for KeyringStore {
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        check(id, None)?;
        off_runtime(|| match self.entry(id)?.get_password() {
            Ok(v) => Ok(Some(Secret::new(v))),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_err(id, e)),
        })
    }

    fn set(&self, id: &SecretId, value: &Secret) -> Result<(), SecretError> {
        check(id, Some(value))?;
        off_runtime(|| {
            self.entry(id)?
                .set_password(value.expose())
                .map_err(|e| map_err(id, e))
        })
    }

    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        check(id, None)?;
        off_runtime(|| match self.entry(id)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring_core::Error::NoEntry) => Ok(false),
            Err(e) => Err(map_err(id, e)),
        })
    }
}

/// Async front for any [`SecretStore`]: every call runs on Tokio's blocking pool, so
/// it is safe inside a runtime (the Linux Secret Service backend panics otherwise).
#[derive(Clone)]
pub struct AsyncSecrets {
    store: Arc<dyn SecretStore>,
}

impl AsyncSecrets {
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        Self { store }
    }

    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dyn SecretStore) -> Result<T, SecretError> + Send + 'static,
    ) -> Result<T, SecretError> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || f(&*store))
            .await
            .map_err(|e| SecretError::Unavailable(format!("keychain task failed: {e}")))?
    }

    pub async fn get(&self, id: SecretId) -> Result<Option<Secret>, SecretError> {
        self.run(move |s| s.get(&id)).await
    }

    pub async fn set(&self, id: SecretId, value: Secret) -> Result<(), SecretError> {
        self.run(move |s| s.set(&id, &value)).await
    }

    pub async fn delete(&self, id: SecretId) -> Result<bool, SecretError> {
        self.run(move |s| s.delete(&id)).await
    }
}

/// In-memory store for tests and for other crates' fakes. Same validation as the keychain.
#[derive(Debug, Default)]
pub struct MemoryStore {
    map: Mutex<HashMap<SecretId, Secret>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pre-filled store, e.g. `MemoryStore::with([(SecretId::provider("openai"), "sk-test".into())])`.
    pub fn with(items: impl IntoIterator<Item = (SecretId, Secret)>) -> Self {
        Self {
            map: Mutex::new(items.into_iter().collect()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SecretId, Secret>> {
        self.map.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl SecretStore for MemoryStore {
    fn get(&self, id: &SecretId) -> Result<Option<Secret>, SecretError> {
        check(id, None)?;
        Ok(self.lock().get(id).cloned())
    }

    fn set(&self, id: &SecretId, value: &Secret) -> Result<(), SecretError> {
        check(id, Some(value))?;
        self.lock().insert(id.clone(), value.clone());
        Ok(())
    }

    fn delete(&self, id: &SecretId) -> Result<bool, SecretError> {
        check(id, None)?;
        Ok(self.lock().remove(id).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Secret Service backend's `block_on` panics on a runtime's worker thread; the
    /// helper keeps keyring calls off it (#947). Starting a runtime inside a task is the same
    /// thing `zbus` does.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_keyring_call_from_a_runtime_worker_runs_off_the_runtime() {
        let block = || {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(async { 7 })
        };
        // The trap itself: on a worker thread, blocking on a new runtime panics.
        assert!(std::panic::catch_unwind(block).is_err());
        assert_eq!(off_runtime(block), 7);
    }

    #[test]
    fn outside_a_runtime_the_call_stays_on_this_thread() {
        let here = std::thread::current().id();
        assert_eq!(off_runtime(|| std::thread::current().id()), here);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_panic_in_the_call_is_not_swallowed() {
        let r = std::panic::catch_unwind(|| off_runtime(|| -> u8 { panic!("keyring exploded") }));
        let msg = *r.unwrap_err().downcast::<&str>().unwrap();
        assert_eq!(msg, "keyring exploded");
    }

    /// The store itself, called from a worker thread: with no Secret Service on the runner it
    /// answers with an error, and it must not panic. (A test service name: never the real
    /// keychain.)
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread")]
    async fn the_keyring_store_does_not_panic_on_a_worker_thread() {
        let store = KeyringStore::new("ai.almend.app.test");
        let id = SecretId::device("runtime-check");
        let _ = store.get(&id);
        let _ = store.set(&id, &Secret::new("x"));
        let _ = store.delete(&id);
    }

    /// An add-on's secret is `<plugin_id>/<name>`; the slash is allowed there and nowhere
    /// else, and each part keeps the usual characters.
    #[test]
    fn an_add_on_secret_has_two_parts() {
        let store = MemoryStore::default();
        let id = SecretId::addon("diary.more", "token");
        store.set(&id, &"s".into()).unwrap();
        assert_eq!(store.get(&id).unwrap().unwrap().expose(), "s");
        for bad in [
            SecretId::addon("diary", "a/b"),
            SecretId::addon("", "token"),
            SecretId::addon("diary", ""),
            SecretId::addon("diary", ".. /x"),
        ] {
            assert!(store.get(&bad).is_err(), "{bad}");
        }
        assert!(store.get(&SecretId::provider("a/b")).is_err());
    }

    fn roundtrip(store: &dyn SecretStore) {
        let id = SecretId::provider("openai");
        assert_eq!(store.get(&id).unwrap(), None);
        store.set(&id, &"sk-test-not-real".into()).unwrap();
        assert_eq!(
            store.get(&id).unwrap().unwrap().expose(),
            "sk-test-not-real"
        );
        // Provider and MCP namespaces don't collide.
        assert_eq!(store.get(&SecretId::mcp("openai")).unwrap(), None);
        assert!(store.delete(&id).unwrap());
        assert!(!store.delete(&id).unwrap());
        assert_eq!(store.get(&id).unwrap(), None);
    }

    #[test]
    fn memory_store_roundtrip() {
        roundtrip(&MemoryStore::new());
    }

    #[test]
    fn values_are_redacted() {
        let value = "sk-live-should-not-print-0123456789";
        let s = Secret::new(value);
        #[derive(Debug)]
        #[allow(dead_code)]
        struct Config {
            key: Secret,
        }
        let shown = format!("{s:?} {s} {:?}", Config { key: s.clone() });
        assert!(!shown.contains(value), "{shown}");
        assert_eq!(s.expose(), value);
        // Errors name the id, never the value.
        let store = MemoryStore::new();
        let big = Secret::new(format!("{value}{}", "x".repeat(MAX_SECRET_UTF16_UNITS)));
        let err = store.set(&SecretId::mcp("github"), &big).unwrap_err();
        assert!(!err.to_string().contains(value));
        assert!(err.to_string().contains("mcp/github"));
    }

    #[test]
    fn too_large_is_rejected_on_every_store() {
        let id = SecretId::mcp("github");
        let at_limit = Secret::new("a".repeat(MAX_SECRET_UTF16_UNITS));
        // Non-BMP chars take two UTF-16 units each.
        let over = Secret::new("😀".repeat(MAX_SECRET_UTF16_UNITS / 2 + 1));
        let store = MemoryStore::new();
        store.set(&id, &at_limit).unwrap();
        assert_eq!(
            store.set(&id, &over),
            Err(SecretError::TooLarge {
                id: "mcp/github".into(),
                max: MAX_SECRET_UTF16_UNITS
            })
        );
        // The keychain store validates before touching the OS.
        assert!(matches!(
            KeyringStore::new("ai.almend.app.test").set(&id, &over),
            Err(SecretError::TooLarge { .. })
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn async_wrapper_works_inside_a_runtime() {
        let s = AsyncSecrets::new(Arc::new(MemoryStore::new()));
        let id = SecretId::provider("anthropic");
        s.set(id.clone(), "k-test".into()).await.unwrap();
        assert_eq!(s.get(id.clone()).await.unwrap().unwrap().expose(), "k-test");
        assert!(s.delete(id).await.unwrap());
    }

    /// Headless Linux (CI): no Secret Service → typed `Unavailable`, not a panic or hang.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_without_session_bus_is_unavailable() {
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
            eprintln!("skipped: a session bus is available");
            return;
        }
        let r = KeyringStore::new("ai.almend.app.test").get(&SecretId::provider("openai"));
        assert!(matches!(r, Err(SecretError::Unavailable(_))), "{r:?}");
    }

    #[test]
    fn rejects_bad_ids_and_empty_values() {
        let store = MemoryStore::new();
        assert!(matches!(
            store.get(&SecretId::provider("")),
            Err(SecretError::InvalidId(_))
        ));
        assert!(matches!(
            store.get(&SecretId::mcp("a/b")),
            Err(SecretError::InvalidId(_))
        ));
        assert!(matches!(
            store.set(&SecretId::provider("openai"), &"".into()),
            Err(SecretError::EmptyValue(_))
        ));
        assert_eq!(SecretId::mcp("github").to_string(), "mcp/github");
    }

    #[test]
    #[should_panic(expected = "a test opened the real OS keychain")]
    fn a_test_cant_open_the_apps_real_keychain() {
        let _ = KeyringStore::default();
    }

    /// Touches the real OS keychain; run with `cargo test -p dn-secrets -- --ignored`.
    #[test]
    #[ignore = "uses the real OS keychain"]
    fn keyring_store_roundtrip() {
        roundtrip(&KeyringStore::new("ai.almend.app.test"));
    }

    /// A key saved before #1892, in the format `keyring` 3 used, is still found. CI saves it
    /// first with the OS's own tool ("OS keychain" step in ci.yml); this reads and deletes it.
    #[cfg(not(target_os = "macos"))]
    #[test]
    #[ignore = "uses the real OS keychain; CI saves the entry first"]
    fn a_key_saved_in_the_keyring_3_format_is_found() {
        let store = KeyringStore::new("ai.almend.app.test");
        let id = SecretId::provider("keyring3-check");
        let found = store.get(&id).unwrap().expect("the entry CI saved");
        assert_eq!(found.expose(), "saved-by-keyring-3-format");
        assert!(store.delete(&id).unwrap());
    }

    /// The same on macOS, where the test saves the entry itself, with the call `keyring` 3
    /// made (a generic password in the user's default keychain, by service and account).
    /// macOS asks the person at the screen before a program reads an entry that another
    /// program saved, so an entry from the `security` tool would make this wait for ever.
    ///
    /// It touches one entry only, under a service name no other run or program uses, and
    /// deletes it also when a check fails.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "uses the real OS keychain"]
    fn a_key_saved_in_the_keyring_3_format_is_found() {
        use security_framework::os::macos::keychain::{SecKeychain, SecPreferencesDomain};
        use security_framework::os::macos::passwords::find_generic_password;

        struct Saved {
            keychain: SecKeychain,
            service: String,
            account: String,
        }
        impl Drop for Saved {
            fn drop(&mut self) {
                let keychains = [self.keychain.clone()];
                if let Ok((_, item)) =
                    find_generic_password(Some(&keychains), &self.service, &self.account)
                {
                    item.delete();
                }
            }
        }

        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let service = format!(
            "ai.almend.app.keyring3-{}-{}.test",
            std::process::id(),
            since.as_nanos()
        );
        let id = SecretId::provider("keyring3-check");
        let keychain = SecKeychain::default_for_domain(SecPreferencesDomain::User).unwrap();
        // The guard is made before the entry, so a failed save or check still cleans up.
        let saved = Saved {
            keychain,
            service: service.clone(),
            account: id.account(),
        };
        saved
            .keychain
            .set_generic_password(&service, &saved.account, b"saved-by-keyring-3-format")
            .unwrap();

        let store = KeyringStore::new(service);
        let found = store.get(&id).unwrap().expect("the entry saved above");
        assert_eq!(found.expose(), "saved-by-keyring-3-format");
        // The new store can delete an entry of the old format too.
        assert!(store.delete(&id).unwrap());
        assert!(store.get(&id).unwrap().is_none());
        drop(saved);
    }
}
