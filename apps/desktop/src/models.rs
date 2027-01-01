//! Which `ChatModel`s the shell can call, and the catalog the settings screen shows.
//!
//! - BYOK models (`byok:<provider>:<model>`) are `dn-providers` adapters built from the
//!   key in the OS keychain, cached per provider and dropped when the key changes.
//! - OpenAI-compatible servers (`remote:<server>:<model>`, T-PRV-05) are `dn-providers`
//!   adapters for the servers saved in settings, with their optional key from the keychain.
//! - The dev fake (T-SHELL-03, debug builds) is a fixed entry.
//! - Local llama.cpp models (`local:<id>`) come from `dn-inference` (#12).

use crate::secrets::{KeyCheck, KeyState, KeychainStatus, Keys};
use crate::settings::{RemoteServer, SLOTS, Settings, SlotInfo};
use dn_core::chat::ChatModel;
use dn_core::model::{Capability, ModelRef, Readiness};
use dn_core::{CoreError, RecoveryAction};
use dn_providers::{ProviderAdapter, ProviderConfig, ProviderKind, SourceEntry};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// What a fixed model's load waits for, on the blocking thread that loads it.
type LoadWait = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub struct ModelRegistry {
    fixed: HashMap<String, Arc<dyn ChatModel>>,
    /// Fixed models that can't make tool calls: they get no `artifact_*` tools and can't
    /// make artifacts.
    no_tools: std::collections::HashSet<String>,
    /// Fixed models that read pictures (tests of what a send does with them).
    fixed_pictures: std::collections::HashSet<String>,
    /// Fixed models that wait this long to "load" (the dev fake and tests, standing in for a
    /// local model's weights), so the chat's loading state can be seen and tested.
    load_wait: HashMap<String, LoadWait>,
    providers: Mutex<Providers>,
    /// The OpenAI-compatible servers in settings (kept in step by `AppState::save_settings`).
    remotes: Mutex<Vec<RemoteServer>>,
    /// Each provider's listed chat models (settings `provider_models`, kept in step by
    /// `AppState::save_settings`).
    provider_models: Mutex<BTreeMap<String, Vec<String>>>,
    /// The models turned off (settings `models_off`, kept in step by
    /// `AppState::save_settings`).
    off: Mutex<std::collections::BTreeSet<String>>,
    /// Why listing a provider's models failed last, until it next succeeds (provider id →
    /// message). Shown with a retry; never replaced by a built-in list.
    listing_errors: Mutex<HashMap<String, String>>,
    /// Providers whose listing has started since launch (or since their key was saved):
    /// a provider without a list is listed at most once per launch, not on every catalog load.
    listing_started: Mutex<std::collections::HashSet<String>>,
    /// Catalogue models on this device (llama.cpp); `None` in tests that don't need them.
    pub local: Option<Arc<crate::local::LocalModels>>,
    /// Where provider models read a message's pictures (#2053); set once at start
    /// ([`Self::set_images`]). Unset, a request with a picture fails clearly.
    images: std::sync::OnceLock<Arc<dyn dn_providers::ImageSource>>,
}

/// Cached adapters plus a generation per provider: a key change bumps it, so an adapter
/// built from the old key while the change happened is used once but never cached.
#[derive(Default)]
struct Providers {
    adapters: HashMap<String, Arc<dyn ProviderAdapter>>,
    generation: HashMap<String, u64>,
}

impl ModelRegistry {
    /// The registry this build ships with.
    pub fn with_builtin() -> Self {
        #[allow(unused_mut)]
        let mut r = Self::default();
        #[cfg(fake_model)]
        r.register_slow_load(
            crate::fake::FAKE_MODEL_REF.parse().expect("valid ref"),
            Arc::new(crate::fake::FakeChatModel::default()),
            crate::fake::load_delay(),
        );
        r
    }

    /// Registers a fixed backend whose [`Self::get`] takes `delay`, as a local model's
    /// weights do. A zero delay is [`Self::register`].
    pub fn register_slow_load(
        &mut self,
        model: ModelRef,
        backend: Arc<dyn ChatModel>,
        delay: std::time::Duration,
    ) {
        self.register(model.clone(), backend);
        if !delay.is_zero() {
            self.load_wait.insert(
                model.to_string(),
                Arc::new(move || std::thread::sleep(delay)),
            );
        }
    }

    /// Like [`Self::register_slow_load`], but the load ends when `wait` returns: a test holds
    /// the model "loading" until the event it checks has happened, instead of for a time.
    #[cfg(test)]
    pub fn register_loading(
        &mut self,
        model: ModelRef,
        backend: Arc<dyn ChatModel>,
        wait: impl Fn() + Send + Sync + 'static,
    ) {
        self.register(model.clone(), backend);
        self.load_wait.insert(model.to_string(), Arc::new(wait));
    }

    /// Whether [`Self::get`] for `model` can take long (seconds): a local model's weights
    /// are read from disk then. A chat turn loads those off the call that starts it, so the
    /// chat shows the turn at once and says what it is waiting for.
    pub fn loads_slowly(&self, model: &ModelRef) -> bool {
        let key = model.to_string();
        if self.fixed.contains_key(&key) {
            return self.load_wait.contains_key(&key);
        }
        self.local.is_some() && matches!(model, ModelRef::Local { .. })
    }

    /// Registers a fixed backend that supports tool calls (dev fake, tests).
    pub fn register(&mut self, model: ModelRef, backend: Arc<dyn ChatModel>) {
        self.no_tools.remove(&model.to_string());
        self.fixed.insert(model.to_string(), backend);
    }

    /// Registers a fixed backend that can't make tool calls.
    pub fn register_without_tools(&mut self, model: ModelRef, backend: Arc<dyn ChatModel>) {
        self.no_tools.insert(model.to_string());
        self.fixed.insert(model.to_string(), backend);
    }

    /// Registers a fixed backend that supports tool calls and reads pictures (tests).
    #[cfg(test)]
    pub fn register_reading_pictures(&mut self, model: ModelRef, backend: Arc<dyn ChatModel>) {
        self.fixed_pictures.insert(model.to_string());
        self.register(model, backend);
    }

    /// Whether `model` can make tool calls (and so gets the `artifact_*` tools). Exactly
    /// `tool_support(model) == ToolSupport::Supported`.
    pub fn supports_tools(&self, model: &ModelRef) -> bool {
        self.tool_support(model) == ToolSupport::Supported
    }

    /// Tool-call support for `model`:
    /// - BYOK providers support tool calls on every chat model;
    /// - the llama.cpp backend reports it for the models it loads;
    /// - an OpenAI-compatible server's model has what the server reports (Ollama
    ///   `/api/show`, LM Studio `/api/v0/models`, llama.cpp `/props`), or the user's answer
    ///   when the server doesn't say. Nothing is assumed.
    pub fn tool_support(&self, model: &ModelRef) -> ToolSupport {
        let key = model.to_string();
        if self.fixed.contains_key(&key) {
            return ToolSupport::from_bool(!self.no_tools.contains(&key));
        }
        match model {
            ModelRef::Byok { .. } => ToolSupport::Supported,
            ModelRef::Local { .. } => {
                ToolSupport::from_bool(self.local.as_ref().is_some_and(|l| l.tool_calls()))
            }
            ModelRef::Remote {
                endpoint_id,
                model_id,
            } => {
                let remotes = lock(&self.remotes);
                let m = remotes
                    .iter()
                    .find(|r| &r.id == endpoint_id)
                    .and_then(|r| r.model(model_id));
                match m.map(|m| (m.tool_calls, m.tool_calls_user)) {
                    Some((Some(reported), _)) => ToolSupport::from_bool(reported),
                    Some((None, Some(user))) => ToolSupport::from_bool(user),
                    _ => ToolSupport::Unknown,
                }
            }
        }
    }

    /// Replaces each provider's listed models (after every settings save).
    pub fn set_provider_models(&self, models: &BTreeMap<String, Vec<String>>) {
        *lock(&self.provider_models) = models.clone();
    }

    /// Replaces the models turned off (after every settings save).
    pub fn set_models_off(&self, off: &std::collections::BTreeSet<String>) {
        *lock(&self.off) = off.clone();
    }

    /// Whether the person turned `model` off (#1964).
    pub fn is_off(&self, model: &str) -> bool {
        lock(&self.off).contains(model)
    }

    /// Records the outcome of listing a provider's models: `None` clears the error.
    pub fn set_listing_error(&self, provider_id: &str, error: Option<String>) {
        let mut e = lock(&self.listing_errors);
        match error {
            Some(m) => e.insert(provider_id.to_string(), m),
            None => e.remove(provider_id),
        };
    }

    /// Whether a provider needs its first listing: it has no list, and none was started
    /// since launch or since its key was saved. Marks it started, so of several callers
    /// only one lists it.
    pub fn start_first_listing(&self, provider_id: &str) -> bool {
        !lock(&self.provider_models).contains_key(provider_id)
            && lock(&self.listing_started).insert(provider_id.to_string())
    }

    /// A key was saved for `provider_id`: its listing is started now.
    pub fn listing_started(&self, provider_id: &str) {
        lock(&self.listing_started).insert(provider_id.to_string());
    }

    /// Whether `model_id` is offered by the provider for the saved key, and if not, why.
    pub fn offer(&self, provider_id: &str, model_id: &str) -> Offer {
        let listed = lock(&self.provider_models)
            .get(provider_id)
            .map(|l| l.iter().any(|m| m == model_id));
        if listed == Some(true) {
            return Offer::Listed;
        }
        if let Some(e) = lock(&self.listing_errors).get(provider_id) {
            return Offer::Failed(e.clone());
        }
        match listed {
            Some(_) => Offer::Gone,
            None => Offer::Listing,
        }
    }

    /// For a provider model that can't be used because it isn't in the provider's list for
    /// the saved key: a short note for the model's row and the message a send fails with.
    /// `None` for every other model, and for a provider whose key isn't saved (that has its
    /// own message).
    pub fn not_offered(&self, model: &ModelRef, keys: &KeyCheck) -> Option<NotOffered> {
        let ModelRef::Byok {
            provider_id,
            model_id,
        } = model
        else {
            return None;
        };
        let name = provider(provider_id)?.name;
        // Turned off is checked first: it holds whether or not the key is saved (#1964).
        if self.is_off(&model.to_string()) {
            return Some(NotOffered {
                note: "Turned off".into(),
                message: format!(
                    "{model_id} is turned off. Turn it on in Settings → Models → {name}, or \
                     choose another model."
                ),
                turned_off: true,
            });
        }
        if self.fixed.contains_key(&model.to_string()) || !keys.saved(provider_id) {
            return None;
        }
        Some(match self.offer(provider_id, model_id) {
            Offer::Listed => return None,
            Offer::Gone => NotOffered {
                note: format!("No longer offered by {name}"),
                message: format!(
                    "{name} no longer offers {model_id} for your key. Choose another model."
                ),
                turned_off: false,
            },
            Offer::Listing => NotOffered {
                note: format!("Still listing {name}'s models"),
                message: format!(
                    "Almend is still listing {name}'s models for your key, so {model_id} can't \
                     be used yet. Try again in a moment, or choose another model."
                ),
                turned_off: false,
            },
            Offer::Failed(e) => NotOffered {
                note: e.clone(),
                message: format!(
                    "{e} Until that works, {model_id} can't be used. Retry in Settings → \
                     Models, or choose another model."
                ),
                turned_off: false,
            },
        })
    }

    fn listed_models(&self, provider_id: &str) -> Vec<String> {
        lock(&self.provider_models)
            .get(provider_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Replaces the known OpenAI-compatible servers (after every settings save). Cached
    /// adapters of servers whose address or family changed, or that were removed, are dropped.
    pub fn set_remote_servers(&self, servers: &[RemoteServer]) {
        let old = std::mem::replace(&mut *lock(&self.remotes), servers.to_vec());
        for o in old {
            let same = servers
                .iter()
                .any(|n| n.id == o.id && n.base_url == o.base_url && n.family == o.family);
            if !same {
                self.invalidate(&o.key_id());
            }
        }
    }

    pub fn remote_server(&self, id: &str) -> Option<RemoteServer> {
        lock(&self.remotes).iter().find(|r| r.id == id).cloned()
    }

    /// Sets where provider models read pictures, before any adapter is built. A second call
    /// changes nothing.
    pub fn set_images(&self, images: Arc<dyn dn_providers::ImageSource>) {
        let _ = self.images.set(images);
    }

    /// `cfg` with the picture source, if one is set.
    fn with_images(&self, cfg: ProviderConfig) -> ProviderConfig {
        match self.images.get() {
            Some(i) => cfg.with_images(Arc::clone(i)),
            None => cfg,
        }
    }

    pub fn contains_fixed(&self, model: &str) -> bool {
        self.fixed.contains_key(model)
    }

    /// The backend for `model`. Blocking: may read the key from the keychain.
    pub fn get(&self, model: &ModelRef, keys: &Keys) -> Result<Arc<dyn ChatModel>, CoreError> {
        self.get_with(model, keys, &AtomicBool::new(false), dn_providers::build)
    }

    /// [`Self::get`] for a turn that can be stopped: a local model whose load is still
    /// running when `abandoned` is set is unloaded when it finishes, not kept.
    pub fn get_unless(
        &self,
        model: &ModelRef,
        keys: &Keys,
        abandoned: &AtomicBool,
    ) -> Result<Arc<dyn ChatModel>, CoreError> {
        self.get_with(model, keys, abandoned, dn_providers::build)
    }

    /// The cheap checks that say a local model can't load, with no I/O: refused before a turn
    /// reserves its chat. `Ok` for every other model.
    pub fn preflight(&self, model: &ModelRef) -> Result<(), CoreError> {
        match (&self.local, model) {
            (Some(local), ModelRef::Local { model_id })
                if !self.fixed.contains_key(&model.to_string()) =>
            {
                local.preflight_chat(model_id).map(drop)
            }
            _ => Ok(()),
        }
    }

    /// [`Self::get`] with the adapter constructor passed in (tests use it to change the key
    /// mid-build). The cache logic is the same code path either way.
    fn get_with(
        &self,
        model: &ModelRef,
        keys: &Keys,
        abandoned: &AtomicBool,
        build: impl FnOnce(ProviderConfig) -> Result<Arc<dyn ProviderAdapter>, CoreError>,
    ) -> Result<Arc<dyn ChatModel>, CoreError> {
        if let Some(m) = self.fixed.get(&model.to_string()) {
            if let Some(wait) = self.load_wait.get(&model.to_string()) {
                wait();
            }
            return Ok(Arc::clone(m));
        }
        if let (Some(local), ModelRef::Local { model_id }) = (&self.local, model) {
            // Called on a blocking thread (chat turns run in spawn_blocking): loading the
            // weights can take seconds.
            let r = tauri::async_runtime::block_on(local.chat_model_unless(model_id, abandoned));
            // A Hub or cache file that fails to load may have changed or gone on disk: re-scan
            // so the list shows what is there now.
            if r.is_err() && local.is_external(model_id) {
                local.refresh_externals();
            }
            return r;
        }
        if let ModelRef::Remote { endpoint_id, .. } = model {
            return self.remote_adapter(endpoint_id, keys, build);
        }
        let ModelRef::Byok { provider_id, .. } = model else {
            return Err(unavailable(
                format!("`{model}` isn't available in this build yet."),
                vec![choose_chat_model()],
            ));
        };
        let def = provider(provider_id)
            .ok_or_else(|| unavailable(format!("Unknown provider `{provider_id}`."), vec![]))?;
        let generation = {
            let p = lock(&self.providers);
            if let Some(a) = p.adapters.get(provider_id) {
                let a: Arc<dyn ChatModel> = a.clone();
                return Ok(a);
            }
            p.generation.get(provider_id).copied().unwrap_or(0)
        };
        let key = keys
            .get(provider_id)
            .map_err(|e| unavailable(crate::error::IpcError::from(e).message, vec![]))?
            .ok_or_else(|| {
                unavailable(
                    format!(
                        "Add your {} key in Settings → Models to use this model.",
                        def.name
                    ),
                    vec![RecoveryAction::AddProviderKey],
                )
            })?;
        let adapter =
            build(self.with_images(ProviderConfig::new(provider_id, def.kind).with_key(key)))?;
        self.cache_if_current(provider_id, generation, &adapter);
        let a: Arc<dyn ChatModel> = adapter;
        Ok(a)
    }

    /// The adapter for an OpenAI-compatible server, cached under its keychain id.
    fn remote_adapter(
        &self,
        server_id: &str,
        keys: &Keys,
        build: impl FnOnce(ProviderConfig) -> Result<Arc<dyn ProviderAdapter>, CoreError>,
    ) -> Result<Arc<dyn ChatModel>, CoreError> {
        let server = self.remote_server(server_id).ok_or_else(|| {
            unavailable(
                "This model's server was removed. Choose another model in Settings → Models."
                    .into(),
                vec![choose_chat_model()],
            )
        })?;
        let cache_id = server.key_id();
        let generation = {
            let p = lock(&self.providers);
            if let Some(a) = p.adapters.get(&cache_id) {
                let a: Arc<dyn ChatModel> = a.clone();
                return Ok(a);
            }
            p.generation.get(&cache_id).copied().unwrap_or(0)
        };
        let adapter = build(self.with_images(remote_config(&server, keys)?))?;
        self.cache_if_current(&cache_id, generation, &adapter);
        let a: Arc<dyn ChatModel> = adapter;
        Ok(a)
    }

    /// Caches `adapter` only if no key change happened since `generation` was read: an
    /// adapter built from an old key is used for this one call and never cached.
    fn cache_if_current(
        &self,
        provider_id: &str,
        generation: u64,
        adapter: &Arc<dyn ProviderAdapter>,
    ) {
        let mut p = lock(&self.providers);
        if p.generation.get(provider_id).copied().unwrap_or(0) == generation {
            p.adapters
                .insert(provider_id.to_string(), Arc::clone(adapter));
        }
    }

    /// Forget a cached adapter (its key was replaced or removed).
    pub fn invalidate(&self, provider_id: &str) {
        let mut p = lock(&self.providers);
        p.adapters.remove(provider_id);
        *p.generation.entry(provider_id.to_string()).or_default() += 1;
    }

    #[cfg(test)]
    fn cached(&self, provider_id: &str) -> bool {
        lock(&self.providers).adapters.contains_key(provider_id)
    }

    /// What the resolver may pick from, given which provider keys are saved. A provider whose
    /// key state is unknown (keychain failed) is not picked; callers report the keychain
    /// problem instead of "add a key".
    pub fn sources(&self, keys: &KeyCheck) -> Vec<SourceEntry> {
        let mut out: Vec<SourceEntry> = self
            .fixed
            .keys()
            .filter_map(|r| r.parse().ok())
            .map(|model| SourceEntry {
                model,
                capabilities: vec![Capability::Chat],
                readiness: Readiness::Ready,
            })
            .collect();
        if let Some(local) = &self.local {
            for e in local.entries() {
                out.push(SourceEntry {
                    model: ModelRef::Local {
                        model_id: e.id.clone(),
                    },
                    capabilities: e.capabilities.clone(),
                    // A model too big for this machine is never picked automatically.
                    readiness: if !local.is_ready(&e.id) {
                        Readiness::Missing
                    } else if local.wont_fit(&e.id) {
                        Readiness::Disabled
                    } else {
                        Readiness::Ready
                    },
                });
            }
        }
        for r in lock(&self.remotes).iter() {
            for m in &r.models {
                out.push(SourceEntry {
                    model: ModelRef::Remote {
                        endpoint_id: r.id.clone(),
                        model_id: m.id.clone(),
                    },
                    capabilities: vec![remote_capability(m)],
                    readiness: Readiness::Ready,
                });
            }
        }
        for p in PROVIDERS {
            let ready = keys.saved(p.id);
            for m in self.listed_models(p.id) {
                out.push(SourceEntry {
                    model: ModelRef::Byok {
                        provider_id: p.id.into(),
                        model_id: m,
                    },
                    capabilities: vec![Capability::Chat],
                    readiness: if ready {
                        Readiness::Ready
                    } else {
                        Readiness::Missing
                    },
                });
            }
        }
        out
    }
}

/// Whether a provider model is in the provider's list for the saved key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    Listed,
    /// The list has come back without it.
    Gone,
    /// No list yet (the first listing hasn't finished).
    Listing,
    /// The last listing failed, with its message.
    Failed(String),
}

/// See [`ModelRegistry::not_offered`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotOffered {
    pub note: String,
    pub message: String,
    /// The person turned the model off (#1964), rather than the provider not offering it.
    pub turned_off: bool,
}

/// How sure the app is that a model makes tool calls (see [`ModelRegistry::tool_support`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolSupport {
    /// The provider or server says so, or the user said so for a server that doesn't say.
    Supported,
    /// The server says the model has no tool calls (or the user said so).
    Unsupported,
    /// The server doesn't say and the user hasn't answered: treated as no tool calls.
    Unknown,
}

impl ToolSupport {
    fn from_bool(b: bool) -> Self {
        if b {
            Self::Supported
        } else {
            Self::Unsupported
        }
    }
}

/// The adapter config for a saved server, with its key from the keychain if it has one.
/// Blocking (keychain).
pub fn remote_config(server: &RemoteServer, keys: &Keys) -> Result<ProviderConfig, CoreError> {
    let mut cfg = ProviderConfig::new(&server.id, ProviderKind::OpenAiCompatible)
        .with_base_url(&server.base_url);
    cfg.server_family = server.family;
    // No keychain at all: a server without a key still works (see `remote::stored_key`).
    let key = crate::remote::stored_key(keys, &server.key_id())
        .map_err(|e| unavailable(crate::error::IpcError::from(e).message, vec![]))?;
    Ok(match key {
        Some(k) => cfg.with_key(k),
        None => cfg,
    })
}

fn remote_capability(m: &crate::settings::RemoteModel) -> Capability {
    if m.embedding {
        Capability::Embedding
    } else {
        Capability::Chat
    }
}

fn provider_of(model: &ModelRef) -> Option<&'static ProviderDef> {
    match model {
        ModelRef::Byok { provider_id, .. } => provider(provider_id),
        _ => None,
    }
}

fn choose_chat_model() -> RecoveryAction {
    RecoveryAction::ChooseModelForSlot {
        agent_id: crate::agent::AGENT_ID.into(),
        slot_id: "primary".into(),
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn unavailable(user_message: String, recovery: Vec<RecoveryAction>) -> CoreError {
    CoreError::ModelUnavailable {
        developer_message: user_message.clone(),
        user_message,
        recovery,
    }
}

/// A BYOK provider the settings screen offers a key field for.
pub struct ProviderDef {
    pub id: &'static str,
    pub name: &'static str,
    /// The provider's own terms, linked from the consent question (#484).
    pub terms_url: &'static str,
    pub kind: ProviderKind,
}

pub const PROVIDERS: &[ProviderDef] = &[
    ProviderDef {
        id: "anthropic",
        name: "Anthropic",
        terms_url: "https://www.anthropic.com/legal/commercial-terms",
        kind: ProviderKind::Anthropic,
    },
    ProviderDef {
        id: "openai",
        name: "OpenAI",
        terms_url: "https://openai.com/policies/business-terms/",
        kind: ProviderKind::OpenAi,
    },
    ProviderDef {
        id: "gemini",
        name: "Google Gemini",
        terms_url: "https://ai.google.dev/gemini-api/terms",
        kind: ProviderKind::Gemini,
    },
    ProviderDef {
        id: "moonshot",
        name: "Moonshot (Kimi)",
        terms_url: "https://platform.kimi.ai/docs/agreement/modeluse",
        kind: ProviderKind::Moonshot,
    },
];

/// The thinking levels a chat on `model` can pick: the same lists the model list shows. Empty: the
/// model has no thinking control here (a local or remote model, until their lists are added here).
pub fn thinking_levels_of(model: &ModelRef) -> Vec<dn_core::chat::ThinkingLevel> {
    match model {
        ModelRef::Byok {
            provider_id,
            model_id,
        } => provider(provider_id)
            .map(|p| dn_providers::thinking_levels(p.kind, model_id))
            .unwrap_or_default(),
        ModelRef::Local { .. } | ModelRef::Remote { .. } => vec![],
    }
}

pub fn provider(id: &str) -> Option<&'static ProviderDef> {
    PROVIDERS.iter().find(|p| p.id == id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    Local,
    Byok,
    Remote,
    Dev,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelOption {
    pub model_ref: String,
    pub label: String,
    pub source: ModelSource,
    pub capabilities: Vec<Capability>,
    /// Whether a backend in this build can answer it right now.
    pub available: bool,
    /// Why it is not available, if it is not.
    pub note: Option<String>,
    /// The thinking levels a chat can pick for this model, in menu order; empty: no control.
    pub thinking_levels: Vec<dn_core::chat::ThinkingLevel>,
    /// Whether the model thinks at its lowest level too (it lists no `off`).
    pub thinking_always_on: bool,
    /// The person turned this provider model off (#1964): pickers leave it out, except where
    /// it's the current choice, shown as turned off.
    pub off: bool,
    /// For a dated version whose name the provider lists too, that name's ref: Settings shows
    /// it in that model's group.
    pub dated_of: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub key: KeyState,
    pub terms_url: String,
    /// Why listing this provider's models failed, if it did: the Models screen shows it
    /// with a retry.
    pub models_error: Option<String>,
    /// The key is saved but its models haven't been listed yet.
    pub models_listing: bool,
}

/// An OpenAI-compatible server as the settings screen shows it.
#[derive(Clone, Debug, Serialize)]
pub struct RemoteServerView {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub key: KeyState,
    /// Where its address is, and whether it's a name (ADR-0022 §4a).
    pub address: crate::remote::ServerAddress,
    /// The person's answer: `Some(true)` it passes requests on, `Some(false)` it answers by
    /// itself, `None` not answered.
    pub forwards: Option<bool>,
    /// Chats on it can send content to a cloud (ADR-0022 §4a), by the same rule as `origins::locality`.
    pub cloud: bool,
    /// The free-plan preset it was added from (#854).
    pub preset: Option<String>,
    pub models: Vec<RemoteModelView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct RemoteModelView {
    pub id: String,
    pub model_ref: String,
    pub embedding: bool,
    pub tool_support: ToolSupport,
    /// Whether the server reported tool support itself (else the user's answer counts).
    pub tool_support_reported: bool,
    /// A model Ollama runs on its own cloud: cloud whatever the server's answer.
    pub ollama_cloud: bool,
    /// An Ollama model whose `/api/show` couldn't be read: counted as cloud.
    pub ollama_unchecked: bool,
    /// The hosts OpenRouter names for it (free-plan preset, #854); `None`: not known.
    pub hosts: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelCatalog {
    pub slots: Vec<SlotInfo>,
    pub models: Vec<ModelOption>,
    pub providers: Vec<ProviderInfo>,
    /// OpenAI-compatible servers (T-PRV-05).
    pub remote_servers: Vec<RemoteServerView>,
    /// Catalogue models: download state and fit per row (live updates via
    /// `watch_local_models`).
    pub local_models: Vec<crate::local::LocalModelRow>,
    pub key_store: String,
    /// Whether the keychain answered; when not, key states are unknown and Settings says why
    /// and what to do (#200).
    pub keychain: KeychainStatus,
    pub settings: Settings,
    /// The model chat uses now: the Chat slot's model when it resolves (#219: never an
    /// automatic pick); `None` otherwise.
    pub chat_model: Option<String>,
    /// The `model_ref`s in `models` that make no tool calls (or aren't known to): without
    /// them a model can't make artifacts. The artifact pane checks the open chat's own model.
    pub models_without_tools: Vec<String>,
    /// Where local models run on this computer (T-INF-24): shown above the local models, so
    /// running on the processor is a stated mode. `None` when local models are off.
    pub compute: Option<LocalCompute>,
}

/// [`dn_models::compute::Compute`] with its sentence for the UI.
#[derive(Clone, Debug, Serialize)]
pub struct LocalCompute {
    #[serde(flatten)]
    pub compute: dn_models::compute::Compute,
    pub description: String,
}

/// Which provider keys are saved, for model resolution. Blocking (keychain).
pub fn provider_keys(keys: &Keys) -> KeyCheck {
    KeyCheck::run(keys, PROVIDERS.iter().map(|p| p.id))
}

/// Every keychain id the catalog shows a key state for: provider keys and server keys.
pub fn key_ids(settings: &Settings) -> Vec<String> {
    PROVIDERS
        .iter()
        .map(|p| p.id.to_string())
        .chain(settings.remote_servers.iter().map(|r| r.key_id()))
        .collect()
}

/// Whether `model` reads pictures (#2053), so a picture may go to it: a provider's model by
/// its vision capability ([`dn_providers::reads_pictures`]); an OpenAI-compatible server's by
/// what the server said when its models were last listed, kept with the saved server, or by
/// its name when it didn't say (#2079). An on-device model doesn't yet (#2063): its engine
/// takes no pictures.
pub fn reads_pictures(registry: &ModelRegistry, model: &ModelRef) -> bool {
    let key = model.to_string();
    if registry.fixed.contains_key(&key) {
        return registry.fixed_pictures.contains(&key);
    }
    match model {
        ModelRef::Local { .. } => false,
        ModelRef::Byok {
            provider_id,
            model_id,
        } => provider(provider_id)
            .is_some_and(|d| dn_providers::reads_pictures(d.kind, model_id, None)),
        ModelRef::Remote {
            endpoint_id,
            model_id,
        } => {
            let reported = lock(&registry.remotes)
                .iter()
                .find(|r| &r.id == endpoint_id)
                .and_then(|r| r.model(model_id))
                .and_then(|m| m.vision);
            dn_providers::reads_pictures(ProviderKind::OpenAiCompatible, model_id, reported)
        }
    }
}

/// Whether the chat's model, or the Chat task's while the chat has none, reads pictures.
pub fn chat_reads_pictures(
    state: &crate::state::AppState,
    conversation_id: dn_core::Id,
) -> crate::error::IpcResult<bool> {
    let model = match crate::chat::chat_model(state, conversation_id)? {
        Some(m) => Some(m),
        None => state.settings()?.slot("chat"),
    };
    Ok(model.is_some_and(|m| reads_pictures(&state.models, &m)))
}

pub fn catalog(
    registry: &ModelRegistry,
    key_store: &str,
    keys: &KeyCheck,
    settings: &Settings,
) -> ModelCatalog {
    let mut models = vec![];
    if registry.contains_fixed("local:dev-fake") {
        models.push(ModelOption {
            model_ref: "local:dev-fake".into(),
            label: "Dev fake model (canned replies)".into(),
            source: ModelSource::Dev,
            capabilities: vec![Capability::Chat],
            available: true,
            note: None,
            thinking_levels: vec![],
            thinking_always_on: false,
            off: false,
            dated_of: None,
        });
    }
    if let Some(local) = &registry.local {
        for e in local.ready() {
            let fits = !local.wont_fit(&e.id);
            models.push(ModelOption {
                model_ref: format!("local:{}", e.id),
                label: format!("{} · {}", e.name, e.quant),
                source: ModelSource::Local,
                capabilities: e.capabilities.clone(),
                available: fits,
                note: (!fits).then(|| "Won't fit in this computer's memory".into()),
                thinking_levels: vec![],
                thinking_always_on: false,
                off: false,
                dated_of: None,
            });
        }
    }
    let providers: Vec<ProviderInfo> = PROVIDERS
        .iter()
        .map(|p| {
            let models_error = lock(&registry.listing_errors).get(p.id).cloned();
            let has_list = lock(&registry.provider_models).contains_key(p.id);
            ProviderInfo {
                id: p.id.into(),
                name: p.name.into(),
                key: keys.state(p.id),
                terms_url: p.terms_url.into(),
                models_listing: keys.saved(p.id) && !has_list && models_error.is_none(),
                models_error,
            }
        })
        .collect();
    for (p, info) in PROVIDERS.iter().zip(&providers) {
        if info.key != KeyState::Saved {
            continue;
        }
        let listed = registry.listed_models(p.id);
        for m in &listed {
            let levels = dn_providers::thinking_levels(p.kind, m);
            let model_ref = format!("byok:{}:{m}", p.id);
            let off = registry.is_off(&model_ref);
            let dated_of = dn_providers::listing::dated_alias(m)
                .filter(|a| listed.iter().any(|l| l == a))
                .map(|a| format!("byok:{}:{a}", p.id));
            models.push(ModelOption {
                label: format!("{} · {m}", p.name),
                available: !off,
                note: off.then(|| "Turned off".into()),
                off,
                dated_of,
                model_ref,
                source: ModelSource::Byok,
                capabilities: vec![Capability::Chat],
                thinking_always_on: dn_providers::thinking_always_on(&levels),
                thinking_levels: levels,
            });
        }
    }
    // A task's chosen model that the provider doesn't list for the key stays in view,
    // marked, so it's never swapped for another without the person seeing it.
    for chosen in settings.slots.keys().filter_map(|k| settings.slot(k)) {
        let Some(n) = registry.not_offered(&chosen, keys) else {
            continue;
        };
        let r = chosen.to_string();
        if models.iter().any(|m| m.model_ref == r) {
            continue;
        }
        let (ModelRef::Byok { model_id, .. }, Some(def)) = (&chosen, provider_of(&chosen)) else {
            continue;
        };
        let levels = dn_providers::thinking_levels(def.kind, model_id);
        models.push(ModelOption {
            label: format!("{} · {model_id}", def.name),
            available: false,
            note: Some(n.note),
            model_ref: r,
            source: ModelSource::Byok,
            capabilities: vec![Capability::Chat],
            thinking_always_on: dn_providers::thinking_always_on(&levels),
            thinking_levels: levels,
            off: false,
            dated_of: None,
        });
    }
    let mut remote_servers = Vec::new();
    for r in &settings.remote_servers {
        let mut views = Vec::new();
        for m in &r.models {
            let model = ModelRef::Remote {
                endpoint_id: r.id.clone(),
                model_id: m.id.clone(),
            };
            models.push(ModelOption {
                model_ref: model.to_string(),
                label: format!("{} · {}", r.name, m.id),
                source: ModelSource::Remote,
                capabilities: vec![remote_capability(m)],
                available: true,
                note: None,
                thinking_levels: vec![],
                thinking_always_on: false,
                off: false,
                dated_of: None,
            });
            views.push(RemoteModelView {
                id: m.id.clone(),
                model_ref: model.to_string(),
                embedding: m.embedding,
                tool_support: registry.tool_support(&model),
                tool_support_reported: m.tool_calls.is_some(),
                ollama_cloud: crate::origins::runs_on_ollama_cloud(r, &m.id)
                    == crate::origins::OllamaCloud::Yes,
                ollama_unchecked: crate::origins::runs_on_ollama_cloud(r, &m.id)
                    == crate::origins::OllamaCloud::Unchecked,
                hosts: m.hosts.clone(),
            });
        }
        remote_servers.push(RemoteServerView {
            id: r.id.clone(),
            name: r.name.clone(),
            base_url: r.base_url.clone(),
            key: keys.state(&r.key_id()),
            address: crate::remote::address_of(&r.base_url),
            forwards: r.forwards,
            cloud: crate::origins::server_is_cloud(r),
            preset: r.preset.clone(),
            models: views,
        });
    }
    let local_models = registry
        .local
        .as_ref()
        .map(|l| l.rows())
        .unwrap_or_default();
    let models_without_tools = models
        .iter()
        .filter(|m| {
            m.model_ref
                .parse()
                .map_or(true, |r: ModelRef| !registry.supports_tools(&r))
        })
        .map(|m| m.model_ref.clone())
        .collect();
    ModelCatalog {
        slots: SLOTS.iter().filter(|s| s.shown).cloned().collect(),
        models,
        providers,
        remote_servers,
        local_models,
        key_store: key_store.into(),
        keychain: keys.status.clone(),
        settings: settings.clone(),
        chat_model: None,
        models_without_tools,
        compute: registry
            .local
            .as_ref()
            .and_then(|l| l.compute())
            .map(|c| LocalCompute {
                description: c.describe(),
                compute: c,
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secret;

    fn check(keys: &Keys, settings: &Settings) -> KeyCheck {
        KeyCheck::run(keys, key_ids(settings))
    }

    #[test]
    fn byok_models_appear_only_with_a_key() {
        let keys = Keys::memory();
        let reg = ModelRegistry::default();
        let c = catalog(
            &reg,
            "test",
            &check(&keys, &Settings::default()),
            &Settings::default(),
        );
        assert!(c.models.iter().all(|m| m.source != ModelSource::Byok));
        assert!(c.providers.iter().all(|p| p.key == KeyState::None));
        // Chat and Background (saved as "fast"), in that order: project search has no slot.
        let ids: Vec<_> = c.slots.iter().map(|s| s.slot_id).collect();
        assert_eq!(ids, ["chat", "fast"]);

        keys.set("anthropic", &Secret::new("x")).unwrap();
        // Not listed yet: no models, and none made up.
        let c = catalog(
            &reg,
            "test",
            &check(&keys, &Settings::default()),
            &Settings::default(),
        );
        assert!(c.models.iter().all(|m| m.source != ModelSource::Byok));
        reg.set_provider_models(&BTreeMap::from([(
            "anthropic".to_string(),
            vec!["claude-opus-5-5".to_string()],
        )]));
        let c = catalog(
            &reg,
            "test",
            &check(&keys, &Settings::default()),
            &Settings::default(),
        );
        let byok: Vec<_> = c
            .models
            .iter()
            .filter(|m| m.source == ModelSource::Byok)
            .collect();
        assert_eq!(
            byok.iter()
                .map(|m| m.model_ref.as_str())
                .collect::<Vec<_>>(),
            ["byok:anthropic:claude-opus-5-5"]
        );
        assert!(byok.iter().all(|m| m.available));
        assert!(
            c.providers
                .iter()
                .any(|p| p.id == "anthropic" && p.key == KeyState::Saved)
        );
    }

    #[test]
    fn a_failed_listing_is_shown_and_keeps_the_last_list() {
        let keys = Keys::memory();
        keys.set("openai", &Secret::new("x")).unwrap();
        let reg = ModelRegistry::default();
        reg.set_provider_models(&BTreeMap::from([(
            "openai".to_string(),
            vec!["gpt-5.2".to_string()],
        )]));
        reg.set_listing_error(
            "openai",
            Some("Couldn't list OpenAI's models: offline".into()),
        );
        let settings = Settings::default();
        let c = catalog(&reg, "test", &check(&keys, &settings), &settings);
        let openai = c.providers.iter().find(|p| p.id == "openai").unwrap();
        assert_eq!(
            openai.models_error.as_deref(),
            Some("Couldn't list OpenAI's models: offline")
        );
        assert!(
            c.models
                .iter()
                .any(|m| m.model_ref == "byok:openai:gpt-5.2")
        );
        // A provider with a list isn't listed again on its own; one without is, once.
        assert!(!reg.start_first_listing("openai"));
        assert!(reg.start_first_listing("gemini"));
        assert!(!reg.start_first_listing("gemini"));
        reg.set_listing_error("openai", None);
        let c = catalog(&reg, "test", &check(&keys, &settings), &settings);
        assert!(c.providers.iter().all(|p| p.models_error.is_none()));
    }

    /// A chosen model the provider no longer lists, or hasn't listed yet, stays in the
    /// catalog, marked and not selectable; nothing takes its place.
    #[test]
    fn a_chosen_model_missing_from_the_list_stays_in_view_marked() {
        let keys = Keys::memory();
        keys.set("openai", &Secret::new("x")).unwrap();
        let reg = ModelRegistry::default();
        let mut settings = Settings::default();
        settings
            .slots
            .insert("chat".into(), "byok:openai:gpt-5".into());
        let row = |reg: &ModelRegistry| {
            catalog(reg, "test", &check(&keys, &settings), &settings)
                .models
                .into_iter()
                .find(|m| m.model_ref == "byok:openai:gpt-5")
                .unwrap()
        };
        // No list yet.
        let r = row(&reg);
        assert!(!r.available);
        assert_eq!(r.note.as_deref(), Some("Still listing OpenAI's models"));
        let c = catalog(&reg, "test", &check(&keys, &settings), &settings);
        assert!(
            c.providers
                .iter()
                .any(|p| p.id == "openai" && p.models_listing)
        );
        // Listed, without it.
        reg.set_provider_models(&BTreeMap::from([(
            "openai".to_string(),
            vec!["gpt-5.2".to_string()],
        )]));
        let r = row(&reg);
        assert!(!r.available);
        assert_eq!(r.note.as_deref(), Some("No longer offered by OpenAI"));
        // The listing failed.
        reg.set_listing_error(
            "openai",
            Some("Couldn't list OpenAI's models: offline".into()),
        );
        assert_eq!(
            row(&reg).note.as_deref(),
            Some("Couldn't list OpenAI's models: offline")
        );
        // Listed again, with it: an ordinary row.
        reg.set_listing_error("openai", None);
        reg.set_provider_models(&BTreeMap::from([(
            "openai".to_string(),
            vec!["gpt-5".to_string()],
        )]));
        let r = row(&reg);
        assert!(r.available && r.note.is_none());
    }

    #[test]
    fn catalog_models_list_their_thinking_levels() {
        use dn_core::chat::ThinkingLevel::*;
        let keys = Keys::memory();
        keys.set("anthropic", &Secret::new("x")).unwrap();
        keys.set("gemini", &Secret::new("x")).unwrap();
        let settings = Settings {
            remote_servers: vec![remote(
                "box",
                "http://localhost:11434/v1",
                vec![rm("qwen3:8b", Some(true), None)],
            )],
            ..Default::default()
        };
        let reg = ModelRegistry::default();
        reg.set_remote_servers(&settings.remote_servers);
        reg.set_provider_models(&BTreeMap::from([
            (
                "anthropic".to_string(),
                vec!["claude-sonnet-5-5".to_string()],
            ),
            ("gemini".to_string(), vec!["gemini-2.5-flash".to_string()]),
        ]));
        let c = catalog(&reg, "test", &check(&keys, &settings), &settings);
        let of = |r: &str| {
            let m = c.models.iter().find(|m| m.model_ref == r).expect(r);
            (m.thinking_levels.clone(), m.thinking_always_on)
        };
        assert_eq!(
            of("byok:anthropic:claude-sonnet-5-5"),
            (vec![Low, Medium, High, Max], true)
        );
        assert_eq!(
            of("byok:gemini:gemini-2.5-flash"),
            (vec![Off, Low, Medium, High], false)
        );
        let remote = c
            .models
            .iter()
            .find(|m| m.source == ModelSource::Remote)
            .unwrap();
        assert!(remote.thinking_levels.is_empty() && !remote.thinking_always_on);
        // Present on every model, also when empty.
        let json = serde_json::to_value(remote).unwrap();
        assert_eq!(json["thinking_levels"], serde_json::json!([]));
    }

    #[test]
    fn a_failing_keychain_shows_unknown_keys_with_the_reason_not_no_key() {
        use crate::secrets::{SecretError, tests::failing};
        let reg = ModelRegistry::default();
        let settings = Settings::default();
        for err in [
            (|| SecretError::Unavailable("no secret service".into())) as fn() -> SecretError,
            || SecretError::Denied("locked".into()),
        ] {
            let keys = failing(err);
            let c = catalog(&reg, "test", &check(&keys, &settings), &settings);
            assert!(c.providers.iter().all(|p| p.key == KeyState::Unknown));
            assert!(c.keychain.is_problem() && c.keychain.message().is_some());
            // The list itself is still there; only provider models wait for the keychain.
            assert!(c.models.iter().all(|m| m.source != ModelSource::Byok));
            assert!(!c.slots.is_empty());
        }
    }

    #[test]
    fn adapters_are_cached_per_key_and_never_from_an_old_key() {
        let keys = Keys::memory();
        let reg = ModelRegistry::default();
        let m: ModelRef = "byok:anthropic:claude-sonnet-5-5".parse().unwrap();
        let e = reg.get(&m, &keys).err().expect("no key yet");
        assert!(
            matches!(e, CoreError::ModelUnavailable { ref recovery, .. } if recovery.contains(&RecoveryAction::AddProviderKey))
        );
        keys.set("anthropic", &Secret::new("first")).unwrap();
        reg.get(&m, &keys).unwrap();
        assert!(reg.cached("anthropic"));
        reg.invalidate("anthropic");
        assert!(!reg.cached("anthropic"));
        // The key changes while the real get() builds the adapter: it's not cached.
        reg.get_with(&m, &keys, &AtomicBool::new(false), |cfg| {
            reg.invalidate("anthropic");
            dn_providers::build(cfg)
        })
        .unwrap();
        assert!(!reg.cached("anthropic"));
        reg.get(&m, &keys).unwrap();
        assert!(reg.cached("anthropic"));
    }

    /// Provider and server models read pictures by their vision capability; on-device ones
    /// don't yet (#2053).
    #[test]
    fn models_read_pictures_by_their_vision_capability() {
        let reg = ModelRegistry::default();
        let reads = |m: &str| reads_pictures(&reg, &m.parse().unwrap());
        assert!(reads("byok:anthropic:claude-sonnet-5-5"));
        assert!(reads("byok:openai:gpt-4o-mini"));
        assert!(reads("byok:gemini:gemini-2.5-flash"));
        assert!(
            !reads("byok:moonshot:kimi-k2"),
            "pictures aren't sent to Kimi"
        );
        assert!(!reads("byok:openai:text-embedding-3-small"));
        assert!(reads("remote:home:llava:13b"));
        assert!(!reads("remote:home:llama3:8b"));
        assert!(!reads("local:qwen3-8b"));
    }

    /// Provider adapters are built with the picture source once it's set (#2053).
    #[test]
    fn provider_adapters_get_the_picture_source() {
        #[derive(Debug)]
        struct NoPictures;
        impl dn_providers::ImageSource for NoPictures {
            fn read(&self, _: &str) -> Result<dn_providers::Picture, CoreError> {
                unreachable!()
            }
        }
        let keys = Keys::memory();
        keys.set("anthropic", &Secret::new("k")).unwrap();
        let m: ModelRef = "byok:anthropic:claude-sonnet-5-5".parse().unwrap();
        let built_with = |reg: &ModelRegistry| {
            let mut has = None;
            reg.get_with(&m, &keys, &AtomicBool::new(false), |cfg| {
                has = Some(cfg.images.is_some());
                dn_providers::build(cfg)
            })
            .unwrap();
            has.unwrap()
        };
        assert!(!built_with(&ModelRegistry::default()));
        let reg = ModelRegistry::default();
        reg.set_images(Arc::new(NoPictures));
        assert!(built_with(&reg));
    }

    fn remote(id: &str, base_url: &str, models: Vec<crate::settings::RemoteModel>) -> RemoteServer {
        RemoteServer {
            id: id.into(),
            name: format!("{id} server"),
            base_url: base_url.into(),
            family: dn_providers::ServerFamily::Unknown,
            models,
            forwards: None,
            preset: None,
        }
    }

    fn rm(id: &str, reported: Option<bool>, user: Option<bool>) -> crate::settings::RemoteModel {
        crate::settings::RemoteModel {
            id: id.into(),
            tool_calls: reported,
            tool_calls_user: user,
            embedding: false,
            vision: None,
            runs_remotely: None,
            hosts: None,
        }
    }

    /// A saved server's model reads pictures as the server said when it was listed, and by its
    /// name only when the server didn't say (#2079). Nothing asks the server per turn.
    #[test]
    fn a_server_model_reads_pictures_as_its_server_said() {
        let said = |id: &str, vision| crate::settings::RemoteModel {
            vision,
            ..rm(id, None, None)
        };
        let reg = ModelRegistry::default();
        reg.set_remote_servers(&[remote(
            "lan",
            "http://192.168.1.2:11434/v1",
            vec![
                said("minicpm-v:8b", Some(true)),
                said("llava:13b", Some(false)),
                said("llava-phi3:latest", None),
            ],
        )]);
        let reads = |m: &str| reads_pictures(&reg, &format!("remote:lan:{m}").parse().unwrap());
        assert!(
            reads("minicpm-v:8b"),
            "the server says so, though the name doesn't"
        );
        assert!(
            !reads("llava:13b"),
            "the server says not, though the name does"
        );
        assert!(
            reads("llava-phi3:latest"),
            "the server didn't say: the name decides"
        );
        assert!(
            !reads("minicpm-v:2b"),
            "not in the saved list: the name decides"
        );
    }

    #[test]
    fn remote_tool_support_is_what_the_server_or_user_says() {
        let reg = ModelRegistry::default();
        reg.set_remote_servers(&[remote(
            "lan",
            "http://192.168.1.2:11434/v1",
            vec![
                rm("tools", Some(true), None),
                rm("plain", Some(false), Some(true)),
                rm("quiet", None, None),
                rm("quiet-on", None, Some(true)),
                rm("quiet-off", None, Some(false)),
            ],
        )]);
        let ts = |m: &str| reg.tool_support(&format!("remote:lan:{m}").parse().unwrap());
        assert_eq!(ts("tools"), ToolSupport::Supported);
        // The server's "no" wins over a stale user answer.
        assert_eq!(ts("plain"), ToolSupport::Unsupported);
        assert_eq!(ts("quiet"), ToolSupport::Unknown);
        assert_eq!(ts("quiet-on"), ToolSupport::Supported);
        assert_eq!(ts("quiet-off"), ToolSupport::Unsupported);
        assert_eq!(ts("not-listed"), ToolSupport::Unknown);
        assert!(!reg.supports_tools(&"remote:gone:m".parse().unwrap()));
        assert!(reg.supports_tools(&"remote:lan:tools".parse().unwrap()));
        assert!(reg.supports_tools(&"byok:openai:gpt-5".parse().unwrap()));
    }

    #[test]
    fn the_catalog_names_the_models_that_make_no_tool_calls() {
        let keys = Keys::memory();
        keys.set("anthropic", &Secret::new("x")).unwrap();
        let reg = ModelRegistry::default();
        let settings = Settings {
            remote_servers: vec![remote(
                "lan",
                "http://192.168.1.2:11434/v1",
                vec![
                    rm("tools", Some(true), None),
                    rm("plain", Some(false), None),
                ],
            )],
            ..Default::default()
        };
        reg.set_remote_servers(&settings.remote_servers);
        reg.set_provider_models(&BTreeMap::from([(
            "anthropic".to_string(),
            vec!["claude-opus-5-5".to_string()],
        )]));
        let c = catalog(&reg, "test", &check(&keys, &settings), &settings);
        assert!(
            c.models
                .iter()
                .any(|m| m.model_ref.starts_with("byok:anthropic:"))
        );
        assert_eq!(c.models_without_tools, vec!["remote:lan:plain".to_string()]);
    }

    #[test]
    fn remote_models_are_listed_and_a_removed_server_is_an_error() {
        let keys = Keys::memory();
        let reg = ModelRegistry::default();
        let settings = Settings {
            remote_servers: vec![remote(
                "box",
                "http://localhost:11434/v1",
                vec![rm("qwen3:8b", Some(true), None), {
                    let mut e = rm("nomic-embed-text", Some(false), None);
                    e.embedding = true;
                    e
                }],
            )],
            ..Default::default()
        };
        reg.set_remote_servers(&settings.remote_servers);
        let c = catalog(&reg, "test", &check(&keys, &settings), &settings);
        let refs: Vec<_> = c
            .models
            .iter()
            .filter(|m| m.source == ModelSource::Remote)
            .map(|m| (m.model_ref.as_str(), m.capabilities.clone()))
            .collect();
        assert_eq!(
            refs,
            [
                ("remote:box:qwen3:8b", vec![Capability::Chat]),
                ("remote:box:nomic-embed-text", vec![Capability::Embedding]),
            ]
        );
        assert_eq!(
            c.remote_servers[0].models[0].tool_support,
            ToolSupport::Supported
        );
        assert_eq!(c.remote_servers[0].key, KeyState::None);
        assert!(
            reg.sources(&check(&keys, &settings))
                .iter()
                .any(|s| s.model.to_string() == "remote:box:qwen3:8b"
                    && s.readiness == Readiness::Ready)
        );
        // The adapter is built (no request yet) and cached under the server's key id.
        reg.get(&"remote:box:qwen3:8b".parse().unwrap(), &keys)
            .unwrap();
        assert!(reg.cached("remote.box"));
        // Moving the server drops the cached adapter; removing it makes the model an error.
        reg.set_remote_servers(&[remote("box", "http://localhost:1234/v1", vec![])]);
        assert!(!reg.cached("remote.box"));
        reg.set_remote_servers(&[]);
        let e = reg
            .get(&"remote:box:qwen3:8b".parse().unwrap(), &keys)
            .err()
            .unwrap();
        assert!(
            matches!(e, CoreError::ModelUnavailable { ref user_message, .. } if user_message.contains("removed"))
        );
    }

    /// One canned SSE answer from a local "server"; returns its base URL and the request.
    async fn one_shot_server(
        sse: &'static str,
    ) -> (String, tokio::sync::oneshot::Receiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", l.local_addr().unwrap());
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut sock, _) = l.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 8192];
            loop {
                let n = sock.read(&mut tmp).await.unwrap();
                buf.extend_from_slice(&tmp[..n]);
                let text = String::from_utf8_lossy(&buf);
                if let Some(end) = text.find("\r\n\r\n") {
                    let len: usize = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse().unwrap())
                        })
                        .unwrap_or(0);
                    if buf.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).to_string());
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                sse.len()
            );
            sock.write_all(head.as_bytes()).await.unwrap();
            sock.write_all(sse.as_bytes()).await.unwrap();
        });
        (base, rx)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_remote_model_streams_text_and_tool_calls_with_its_key() {
        use dn_core::chat::{ChatMessage, ChatRequest, Role, StreamEvent};
        let sse = concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"clock__now\",\"arguments\":\"{}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let (base, req) = one_shot_server(sse).await;
        let keys = Keys::memory();
        keys.set(
            "remote.lan",
            &crate::secrets::Secret::new("sk-test-not-real"),
        )
        .unwrap();
        let reg = ModelRegistry::default();
        reg.set_remote_servers(&[remote("lan", &base, vec![rm("m1", Some(true), None)])]);
        let model: ModelRef = "remote:lan:m1".parse().unwrap();
        let backend = tokio::task::spawn_blocking({
            let keys = keys.clone();
            let model = model.clone();
            move || reg.get(&model, &keys)
        })
        .await
        .unwrap()
        .unwrap();
        let mut stream = backend.chat(ChatRequest {
            thinking: None,
            model,
            messages: vec![ChatMessage::text(Role::User, "hi")],
            tools: vec![dn_core::chat::ToolSpec {
                name: "clock__now".into(),
                description: "time".into(),
                input_schema: serde_json::json!({"type": "object"}),
            }],
            max_tokens: None,
            temperature: None,
            response_schema: None,
            reasoning: Default::default(),
            caller: "chat.reply".into(),
            cache_prefix: None,
            adapter: None,
            native_web_search: None,
        });
        let mut text = String::new();
        let mut calls = vec![];
        while let Some(ev) = dn_providers::next_event(&mut stream).await {
            match ev.unwrap() {
                StreamEvent::TextDelta { text: t } => text.push_str(&t),
                StreamEvent::ToolCall { call } => calls.push(call.name),
                _ => {}
            }
        }
        assert_eq!(text, "Hello");
        assert_eq!(calls, ["clock__now"]);
        let raw = req.await.unwrap();
        assert!(raw.starts_with("POST /v1/chat/completions"), "{raw}");
        assert!(
            raw.to_ascii_lowercase()
                .contains("authorization: bearer sk-test-not-real")
        );
        assert!(raw.contains("\"stream\":true"), "streaming is always on");
        assert!(
            raw.contains("\"tools\""),
            "tools are sent as real tool definitions"
        );
    }

    #[cfg(fake_model)]
    #[test]
    fn builtin_has_fake() {
        let reg = ModelRegistry::with_builtin();
        assert!(
            reg.get(&"local:dev-fake".parse().unwrap(), &Keys::memory())
                .is_ok()
        );
    }
}
