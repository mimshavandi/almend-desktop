//! OpenAI-compatible servers (T-PRV-05): Ollama, LM Studio, llama.cpp `llama-server`, vLLM
//! or a hosted gateway, added by base URL with an optional key in the keychain.
//!
//! - The address must pass [`dn_providers::check_server_url`]: https, or http only for this
//!   computer and the local network. Redirects never leave the server's origin.
//! - Adding or refreshing lists the server's models and what it says about tool calls.
//!   A model whose server doesn't say gets no tools until the user turns them on; nothing
//!   falls back to prompt-based tool calls or non-streaming answers.
//! - Chat goes through `dn-providers`' OpenAI-compatible client (see `ModelRegistry`).

use crate::commands::{AppStateRef, catalog};
use crate::error::{IpcError, IpcResult};
use crate::models::{ModelCatalog, remote_config};
use crate::secrets::{Keys, Secret, SecretError};
use crate::settings::{RemoteModel, RemoteServer, remote_key_id};
use crate::state::AppState;
use dn_core::CoreError;
use dn_providers::{ProviderConfig, ProviderKind, ServerFamily, presets};
use std::sync::Arc;

const MAX_NAME: usize = 60;

#[tauri::command]
pub async fn add_remote_server(
    state: AppStateRef<'_>,
    name: String,
    base_url: String,
    api_key: Option<String>,
    forwards: Option<bool>,
) -> IpcResult<ModelCatalog> {
    add_server(&state, name, base_url, api_key, forwards, None).await
}

/// Adds the server of a free-plan preset with the person's key (#854): its address, and
/// only its free models where the preset says so. A key is required.
#[tauri::command]
pub async fn add_free_plan_server(
    state: AppStateRef<'_>,
    preset_id: String,
    api_key: String,
) -> IpcResult<ModelCatalog> {
    let (p, base_url) = server_preset(&preset_id)?;
    if api_key.trim().is_empty() {
        return Err(IpcError::invalid("Paste the key first."));
    }
    add_server(
        &state,
        p.name.into(),
        base_url.into(),
        Some(api_key),
        None,
        Some(p),
    )
    .await
}

async fn add_server(
    state: &AppStateRef<'_>,
    name: String,
    base_url: String,
    api_key: Option<String>,
    forwards: Option<bool>,
    preset: Option<&'static presets::Preset>,
) -> IpcResult<ModelCatalog> {
    let url = dn_providers::check_server_url(&base_url).map_err(|e| IpcError::invalid(e.0))?;
    // Asked only for a local address (ADR-0022 §4a); any other server is cloud anyway.
    let forwards = forwards.filter(|_| address_of(url.as_str()).place != ServerPlace::Cloud);
    let key = clean_key(api_key)?;
    let name = clean_name(&name, url.host_str().unwrap_or("Server"))?;
    let existing = blocking(state, |s| Ok(s.settings()?.remote_servers)).await?;
    if let Some(r) = existing.iter().find(|r| r.base_url == url.as_str()) {
        return Err(IpcError::invalid(format!(
            "This server is already added as “{}”.",
            r.name
        )));
    }
    let id = unique_id(&name, &existing);
    let mut cfg =
        ProviderConfig::new(&id, ProviderKind::OpenAiCompatible).with_base_url(url.as_str());
    if let Some(k) = &key {
        cfg = cfg.with_key(k.clone());
    }
    let (family, models) = probe(cfg, preset).await?;
    let server = RemoteServer {
        id,
        name,
        base_url: url.to_string(),
        family,
        models,
        // `None` (not answered) counts as cloud (ADR-0022 §4a). The answer is about this
        // address: a future "edit address" must reset it to None.
        forwards,
        preset: preset.map(|p| p.id.to_string()),
    };
    blocking(state, move |s| save_new_server(s, server, key)).await
}

/// Stores a newly listed server and its key (if any) and returns the catalog.
fn save_new_server(
    s: &AppState,
    server: RemoteServer,
    key: Option<Secret>,
) -> IpcResult<ModelCatalog> {
    match &key {
        // No keychain: say how to get one. The key is never kept anywhere else.
        Some(k) => s.keys.set(&server.key_id(), k).map_err(key_store_error)?,
        // A key left behind under this id (an earlier server whose removal couldn't
        // delete it) must never be sent to this one.
        None => clear_key(&s.keys, &server.key_id())?,
    }
    let mut settings = s.settings()?;
    let key_id = server.key_id();
    settings.remote_servers.push(server);
    if let Err(e) = s.save_settings(&settings) {
        let _ = s.keys.delete(&key_id);
        return Err(e);
    }
    catalog(s)
}

/// Deletes any key stored for a server. With no keychain at all (`Unavailable`) no key can
/// have been stored, so there is nothing to delete: a server without a key works on a
/// system without a keychain. Every other keychain error (denied, failed) still fails.
fn clear_key(keys: &Keys, key_id: &str) -> Result<(), SecretError> {
    match keys.delete(key_id) {
        Ok(_) | Err(SecretError::Unavailable(_)) => Ok(()),
        Err(e) => Err(e),
    }
}

/// The key stored for a server; none when there is no keychain at all (see [`clear_key`]).
pub(crate) fn stored_key(keys: &Keys, key_id: &str) -> Result<Option<Secret>, SecretError> {
    match keys.get(key_id) {
        Err(SecretError::Unavailable(_)) => Ok(None),
        r => r,
    }
}

/// A server key can't be saved: with no keychain at all, name what to install.
fn key_store_error(e: SecretError) -> IpcError {
    match e {
        SecretError::Unavailable(_) => IpcError::new("key_store_unavailable", NO_KEYCHAIN),
        e => e.into(),
    }
}

#[cfg(target_os = "linux")]
const NO_KEYCHAIN: &str = "No system keychain found. Install GNOME Keyring or KWallet to save API keys, or add the server without a key.";
#[cfg(not(target_os = "linux"))]
const NO_KEYCHAIN: &str = "Your system keychain isn't available, so the API key can't be saved. Add the server without a key, or try again.";

/// Lists the server's models again (new or removed models, changed tool support). The
/// user's tool-call answers are kept for models still there.
#[tauri::command]
pub async fn refresh_remote_server(
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<ModelCatalog> {
    let id = server_id.clone();
    let (server, cfg) = blocking(&state, move |s| {
        let server = find(&s.settings()?.remote_servers, &id)?.clone();
        let cfg = remote_config(&server, &s.keys).map_err(core_error)?;
        Ok((server, cfg))
    })
    .await?;
    let preset = server.preset.as_deref().and_then(presets::preset);
    let (family, mut models) = probe(cfg, preset).await?;
    for m in &mut models {
        m.tool_calls_user = server.model(&m.id).and_then(|o| o.tool_calls_user);
    }
    blocking(&state, move |s| {
        let mut settings = s.settings()?;
        let r = find_mut(&mut settings.remote_servers, &server_id)?;
        r.family = family;
        r.models = models;
        s.save_settings(&settings)?;
        s.models.invalidate(&remote_key_id(&server_id));
        catalog(s)
    })
    .await
}

/// Removes the server, its key and any task that used one of its models (the task then
/// shows "choose a model" instead of quietly using another). [`restore_remote_server`] puts
/// all of it back within [`crate::state::KEY_UNDO_WINDOW`].
#[tauri::command]
pub async fn remove_remote_server(
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<ModelCatalog> {
    blocking(&state, move |s| {
        let mut settings = s.settings()?;
        let server = find(&settings.remote_servers, &server_id)?.clone();
        // First, before anything is changed: if a later step fails, the grants are gone,
        // never kept.
        forget_grants_of_chats_using(s, &format!("remote:{server_id}:"));
        let key = stored_key(&s.keys, &server.key_id())?;
        clear_key(&s.keys, &server.key_id())?;
        settings.remote_servers.retain(|r| r.id != server_id);
        let prefix = format!("remote:{server_id}:");
        let cleared: Vec<(String, String)> = settings
            .slots
            .iter()
            .filter(|(_, m)| m.starts_with(&prefix))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        settings.slots.retain(|_, m| !m.starts_with(&prefix));
        s.save_settings(&settings)?;
        s.models.invalidate(&remote_key_id(&server_id));
        s.remember_removed_server(server, key, cleared);
        catalog(s)
    })
    .await
}

/// "Allow for this chat" answers were given with the server behind a chat's model. Removing
/// the server ends them for every chat that used it, so a server added again under the same
/// name (and so the same id) at another address starts without them. `prefix` is
/// `remote:<id>:`.
pub(crate) fn forget_grants_of_chats_using(s: &AppState, prefix: &str) {
    let Some(exec) = &s.executor else {
        return;
    };
    // Fail safe: if the chats can't be listed, every chat's grants go. Losing grants is
    // fine; keeping them for a server added again at another address is not.
    let chats = s
        .db()
        .map_err(|_| ())
        .and_then(|db| dn_store::chat::list_conversations(&db).map_err(|_| ()));
    match chats {
        Ok(chats) => {
            for c in chats
                .iter()
                .filter(|c| c.model.as_deref().is_some_and(|m| m.starts_with(prefix)))
            {
                exec.gate().clear_conversation(&format!("conv:{}", c.id));
                s.forget_grants_model(c.id);
            }
        }
        Err(()) => {
            tracing::warn!("could not list chats to end a removed server's grants; ended all");
            exec.gate().clear_all();
        }
    }
}

/// Undo for [`remove_remote_server`]: the server, its key and its tasks come back.
#[tauri::command]
pub async fn restore_remote_server(
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<ModelCatalog> {
    blocking(&state, move |s| {
        let removed = s.take_removed_server(&server_id).ok_or_else(|| {
            IpcError::new(
                "expired",
                "The server can no longer be restored. Add it again.",
            )
        })?;
        let mut settings = s.settings()?;
        if settings
            .remote_servers
            .iter()
            .any(|r| r.id == server_id || r.base_url == removed.server.base_url)
        {
            return Err(IpcError::invalid(
                "This server was added again in the meantime.",
            ));
        }
        if let Some(k) = &removed.key {
            s.keys
                .set(&removed.server.key_id(), k)
                .map_err(key_store_error)?;
        }
        settings.remote_servers.push(removed.server);
        for (slot, model) in removed.slots {
            settings.slots.entry(slot).or_insert(model);
        }
        s.save_settings(&settings)?;
        catalog(s)
    })
    .await
}

/// Whether the server answers now: shown as a badge on its row.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum ServerStatus {
    Connected {
        models: usize,
    },
    /// 401/403: the server wants a key, or the saved one was refused.
    NeedsKey {
        message: String,
    },
    Unreachable {
        message: String,
    },
}

/// Lists the server's models (no chat request) to see whether it answers. Bounded to 8 s.
#[tauri::command]
pub async fn check_remote_server(
    state: AppStateRef<'_>,
    server_id: String,
) -> IpcResult<ServerStatus> {
    let cfg = blocking(&state, move |s| {
        let server = find(&s.settings()?.remote_servers, &server_id)?.clone();
        remote_config(&server, &s.keys).map_err(core_error)
    })
    .await?;
    let adapter = dn_providers::build(cfg).map_err(core_error)?;
    let r = tokio::time::timeout(std::time::Duration::from_secs(8), adapter.list_models()).await;
    Ok(match r {
        Ok(Ok(list)) => ServerStatus::Connected { models: list.len() },
        Ok(Err(e)) => status_for(&e),
        Err(_) => ServerStatus::Unreachable {
            message: "The server didn't answer within 8 seconds.".into(),
        },
    })
}

fn status_for(e: &CoreError) -> ServerStatus {
    let message = core_message(e);
    match e {
        CoreError::ModelUnavailable { recovery, .. }
            if recovery.contains(&dn_core::RecoveryAction::AddProviderKey) =>
        {
            ServerStatus::NeedsKey { message }
        }
        _ => ServerStatus::Unreachable { message },
    }
}

/// A preset that adds a server, and its address; a provider-key preset (Gemini) is refused.
fn server_preset(id: &str) -> IpcResult<(&'static presets::Preset, &'static str)> {
    let p = presets::preset(id).ok_or_else(|| IpcError::invalid("No such free plan."))?;
    match p.target {
        presets::PresetTarget::Server { base_url, .. } => Ok((p, base_url)),
        presets::PresetTarget::Provider { .. } => Err(IpcError::invalid(
            "This free plan uses a provider key, not a server.",
        )),
    }
}

/// The user's answer for a model whose server doesn't say whether it makes tool calls.
/// Refused when the server does say: its answer wins.
#[tauri::command]
pub async fn set_remote_model_tools(
    state: AppStateRef<'_>,
    server_id: String,
    model_id: String,
    enabled: bool,
) -> IpcResult<ModelCatalog> {
    blocking(&state, move |s| {
        let mut settings = s.settings()?;
        let r = find_mut(&mut settings.remote_servers, &server_id)?;
        let m = r
            .models
            .iter_mut()
            .find(|m| m.id == model_id)
            .ok_or_else(|| {
                IpcError::invalid("This model isn't on the server any more. Refresh the list.")
            })?;
        if m.tool_calls.is_some() {
            return Err(IpcError::invalid(
                "The server already says whether this model makes tool calls.",
            ));
        }
        m.tool_calls_user = Some(enabled);
        s.save_settings(&settings)?;
        catalog(s)
    })
    .await
}

/// The server family and its models, or a clear error if it can't be reached or answers
/// with something other than an OpenAI-compatible model list.
async fn probe(
    mut cfg: ProviderConfig,
    preset: Option<&presets::Preset>,
) -> IpcResult<(ServerFamily, Vec<RemoteModel>)> {
    let (base, suffix) = match preset.map(|p| p.target) {
        Some(presets::PresetTarget::Server {
            base_url,
            model_suffix,
        }) => (Some(base_url), model_suffix),
        _ => (None, None),
    };
    let family = dn_providers::detect_server_family(&cfg).await;
    cfg.server_family = family;
    let adapter = dn_providers::build(cfg).map_err(core_error)?;
    let list = adapter.list_models().await.map_err(|e| {
        IpcError::new(
            "server_unreachable",
            format!("Couldn't list the server's models. {}", core_message(&e)),
        )
    })?;
    let mut models: Vec<RemoteModel> = list
        .into_iter()
        .filter(|m| suffix.is_none_or(|x| m.id.ends_with(x)))
        .map(|m| {
            let embedding = m
                .embedding
                .unwrap_or_else(|| m.id.to_ascii_lowercase().contains("embed"));
            RemoteModel {
                id: m.id,
                // An embedding model never makes tool calls.
                tool_calls: if embedding { Some(false) } else { m.tool_calls },
                tool_calls_user: None,
                embedding,
                vision: m.vision,
                runs_remotely: m.runs_remotely,
                hosts: None,
            }
        })
        .collect();
    if suffix.is_some() && models.is_empty() {
        return Err(IpcError::new(
            "server_unreachable",
            "The key works, but the server lists no free models right now.",
        ));
    }
    // OpenRouter names each model's hosts; a failed lookup leaves `None` ("Unclear").
    if let Some(base) = base.filter(|_| preset.is_some_and(|p| p.id == "openrouter-free")) {
        // At most 8 lookups at a time, however many free models the list has.
        let slots = Arc::new(tokio::sync::Semaphore::new(8));
        let mut lookups = tokio::task::JoinSet::new();
        for (i, m) in models.iter().enumerate() {
            let id = m.id.clone();
            let slots = Arc::clone(&slots);
            lookups.spawn(async move {
                let _slot = slots.acquire_owned().await;
                (i, presets::openrouter_hosts(base, &id).await.ok())
            });
        }
        while let Some(Ok((i, hosts))) = lookups.join_next().await {
            models[i].hosts = hosts;
        }
    }
    Ok((family, models))
}

fn find<'a>(servers: &'a [RemoteServer], id: &str) -> IpcResult<&'a RemoteServer> {
    servers
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| IpcError::invalid("This server was already removed."))
}

/// Where a server's address is, for the forwarding question (ADR-0022 §4a).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerPlace {
    ThisComputer,
    Network,
    /// Not a local address: the server counts as cloud and nothing is asked.
    Cloud,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ServerAddress {
    pub place: ServerPlace,
    /// A local address given by a name (`nas`, `studio.local`), which could later point to
    /// another machine; `localhost` and IP addresses aren't.
    pub named: bool,
}

/// Where `base_url` is, by the same test as `origins::locality`
/// ([`dn_providers::is_local_host`]).
pub fn address_of(base_url: &str) -> ServerAddress {
    let cloud = ServerAddress {
        place: ServerPlace::Cloud,
        named: false,
    };
    let Some(host) = url::Url::parse(base_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
    else {
        return cloud;
    };
    if !dn_providers::is_local_host(&host) {
        return cloud;
    }
    let h = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let ip = h.parse::<std::net::IpAddr>().ok();
    let this = h == "localhost"
        || h.ends_with(".localhost")
        || ip.is_some_and(|ip| match ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback(),
            std::net::IpAddr::V6(v6) => {
                v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            }
        });
    ServerAddress {
        place: if this {
            ServerPlace::ThisComputer
        } else {
            ServerPlace::Network
        },
        named: ip.is_none() && !this,
    }
}

/// Where an address typed in the add form is, so the form asks the forwarding question
/// only for a local one. Refused for an address the server can't be added at.
#[tauri::command]
pub fn server_address(base_url: String) -> IpcResult<ServerAddress> {
    let url = dn_providers::check_server_url(&base_url).map_err(|e| IpcError::invalid(e.0))?;
    Ok(address_of(url.as_str()))
}

/// The person's answer: whether a server at a local address sends requests on to another
/// service (ADR-0022 §4a). Applies from the next message. Refused for a server that isn't at
/// a local address: it counts as cloud whatever the answer.
#[tauri::command]
pub async fn set_remote_server_forwards(
    state: AppStateRef<'_>,
    server_id: String,
    forwards: bool,
) -> IpcResult<ModelCatalog> {
    blocking(&state, move |s| set_forwards(s, &server_id, forwards)).await
}

fn set_forwards(s: &AppState, server_id: &str, forwards: bool) -> IpcResult<ModelCatalog> {
    let mut settings = s.settings()?;
    let r = find_mut(&mut settings.remote_servers, server_id)?;
    if address_of(&r.base_url).place == ServerPlace::Cloud {
        return Err(IpcError::invalid(
            "This server isn't on this computer or your network, so it counts as cloud.",
        ));
    }
    r.forwards = Some(forwards);
    s.save_settings(&settings)?;
    catalog(s)
}

/// What to do with a server's key when its settings are saved.
#[derive(Debug)]
enum KeyChange {
    Keep,
    Replace(Secret),
    Remove,
}

/// Renames a server and changes or removes its key. A new key is tried first: the server's
/// models are listed with it, and nothing is saved if that fails. The key goes only to the
/// keychain. The address stays: a server at another address is added as a new server.
#[tauri::command]
pub async fn update_remote_server(
    state: AppStateRef<'_>,
    server_id: String,
    name: String,
    api_key: Option<String>,
    remove_key: bool,
) -> IpcResult<ModelCatalog> {
    let change = key_change(api_key, remove_key)?;
    let id = server_id.clone();
    let server = blocking(&state, move |s| {
        Ok(find(&s.settings()?.remote_servers, &id)?.clone())
    })
    .await?;
    // Checked before the key is tried, so a bad name costs no request.
    let name = clean_name(&name, &server.name)?;
    let models = match &change {
        KeyChange::Replace(k) => {
            let cfg = ProviderConfig::new(&server.id, ProviderKind::OpenAiCompatible)
                .with_base_url(&server.base_url)
                .with_key(k.clone());
            let preset = server.preset.as_deref().and_then(presets::preset);
            Some(probe(cfg, preset).await?)
        }
        _ => None,
    };
    let tried_at = server.base_url;
    blocking(&state, move |s| {
        update_server(s, &server_id, &tried_at, &name, change, models)
    })
    .await
}

fn key_change(api_key: Option<String>, remove_key: bool) -> IpcResult<KeyChange> {
    Ok(match (clean_key(api_key)?, remove_key) {
        (Some(_), true) => return Err(IpcError::invalid("Either paste a new key or remove it.")),
        (Some(k), false) => KeyChange::Replace(k),
        (None, true) => KeyChange::Remove,
        (None, false) => KeyChange::Keep,
    })
}

/// Saves the key change, then the name and the models listed with a new key.
///
/// - `tried_at`: the address the new key was tried at. A server removed and added again at
///   another address meanwhile is refused, so a key never goes to an address it wasn't tried at.
/// - The user's tool-call answers are read now, not before the key was tried, so an answer
///   given meanwhile is kept.
/// - The keychain goes first. If the settings then can't be saved, a replaced key still
///   works (it was tried) and a removed one is gone: the server answers without it.
fn update_server(
    s: &AppState,
    server_id: &str,
    tried_at: &str,
    name: &str,
    change: KeyChange,
    models: Option<(ServerFamily, Vec<RemoteModel>)>,
) -> IpcResult<ModelCatalog> {
    let mut settings = s.settings()?;
    let r = find_mut(&mut settings.remote_servers, server_id)?;
    if r.base_url != tried_at {
        return Err(IpcError::invalid(
            "This server changed meanwhile. Open its settings again.",
        ));
    }
    let name = clean_name(name, &r.name.clone())?;
    let key_id = r.key_id();
    match &change {
        KeyChange::Keep => {}
        KeyChange::Replace(k) => s.keys.set(&key_id, k).map_err(key_store_error)?,
        KeyChange::Remove if r.preset.is_some() => {
            return Err(IpcError::invalid(
                "This plan needs a key. Remove the server instead.",
            ));
        }
        KeyChange::Remove => clear_key(&s.keys, &key_id)?,
    }
    // The cached client holds the old key: drop it even if the save below fails.
    s.models.invalidate(&remote_key_id(server_id));
    r.name = name;
    if let Some((family, mut models)) = models {
        for m in &mut models {
            m.tool_calls_user = r.model(&m.id).and_then(|o| o.tool_calls_user);
        }
        r.family = family;
        r.models = models;
    }
    s.save_settings(&settings)?;
    catalog(s)
}

fn find_mut<'a>(servers: &'a mut [RemoteServer], id: &str) -> IpcResult<&'a mut RemoteServer> {
    servers
        .iter_mut()
        .find(|r| r.id == id)
        .ok_or_else(|| IpcError::invalid("This server was already removed."))
}

fn clean_key(key: Option<String>) -> IpcResult<Option<Secret>> {
    let Some(k) = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) else {
        return Ok(None);
    };
    if k.len() > 4096 || k.chars().any(char::is_whitespace) {
        return Err(IpcError::invalid(
            "Paste the key as one line without spaces.",
        ));
    }
    Ok(Some(Secret::new(k)))
}

fn clean_name(name: &str, fallback: &str) -> IpcResult<String> {
    let n = name.trim();
    let n = if n.is_empty() { fallback } else { n };
    if n.chars().count() > MAX_NAME || n.chars().any(char::is_control) {
        return Err(IpcError::invalid(format!(
            "Use a name of up to {MAX_NAME} characters."
        )));
    }
    Ok(n.to_string())
}

/// A slug of `name` (`My Ollama` → `my-ollama`) not used by another server.
fn unique_id(name: &str, existing: &[RemoteServer]) -> String {
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let mut base: String = slug.trim_end_matches('-').chars().take(24).collect();
    base = base.trim_end_matches('-').to_string();
    if base.is_empty() {
        base = "server".into();
    }
    let taken = |id: &str| existing.iter().any(|r| r.id == id);
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken(id))
        .expect("an unused id")
}

fn core_message(e: &CoreError) -> String {
    match e {
        CoreError::ModelUnavailable { user_message, .. } => user_message.clone(),
        other => other.to_string(),
    }
}

fn core_error(e: CoreError) -> IpcError {
    IpcError::new("server", core_message(&e))
}

async fn blocking<T: Send + 'static>(
    state: &AppStateRef<'_>,
    f: impl FnOnce(&Arc<AppState>) -> IpcResult<T> + Send + 'static,
) -> IpcResult<T> {
    let st = Arc::clone(state.inner());
    tauri::async_runtime::spawn_blocking(move || f(&st))
        .await
        .map_err(|e| {
            tracing::warn!("blocking task failed: {e}");
            IpcError::new("internal", "Something went wrong. Try again.")
        })?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(id: &str) -> RemoteServer {
        RemoteServer {
            id: id.into(),
            name: id.into(),
            base_url: "http://localhost:11434/v1".into(),
            family: ServerFamily::Unknown,
            models: vec![],
            forwards: None,
            preset: None,
        }
    }

    /// A keychain that always fails with one error, like Linux without a Secret Service.
    struct Broken(fn() -> SecretError);
    impl dn_secrets::SecretStore for Broken {
        fn get(&self, _: &dn_secrets::SecretId) -> Result<Option<Secret>, SecretError> {
            Err((self.0)())
        }
        fn set(&self, _: &dn_secrets::SecretId, _: &Secret) -> Result<(), SecretError> {
            Err((self.0)())
        }
        fn delete(&self, _: &dn_secrets::SecretId) -> Result<bool, SecretError> {
            Err((self.0)())
        }
    }

    fn state_with(err: fn() -> SecretError) -> (AppState, Keys) {
        let keys = Keys::over(Arc::new(Broken(err)), "broken (tests)");
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let st = AppState::new(conn, crate::models::ModelRegistry::default(), keys.clone());
        (st, keys)
    }

    fn no_keychain() -> SecretError {
        SecretError::Unavailable("no Secret Service".into())
    }

    const LOCAL: &str = "http://localhost:11434/v1";

    fn memory_state() -> AppState {
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        AppState::new(
            conn,
            crate::models::ModelRegistry::default(),
            Keys::memory(),
        )
    }

    #[test]
    fn a_server_is_renamed_and_keeps_its_key() {
        let st = memory_state();
        save_new_server(&st, server("ol"), Some(Secret::new("k1"))).unwrap();
        update_server(&st, "ol", LOCAL, "  Studio  ", KeyChange::Keep, None).unwrap();
        let r = st.settings().unwrap().remote_servers.remove(0);
        assert_eq!(r.name, "Studio");
        assert_eq!(
            stored_key(&st.keys, &r.key_id()).unwrap().unwrap().expose(),
            "k1"
        );
        // An empty name keeps the current one; a long one or one with a control character is refused.
        update_server(&st, "ol", LOCAL, " ", KeyChange::Keep, None).unwrap();
        assert_eq!(st.settings().unwrap().remote_servers[0].name, "Studio");
        assert!(update_server(&st, "ol", LOCAL, &"x".repeat(61), KeyChange::Keep, None).is_err());
        assert!(update_server(&st, "ol", LOCAL, "a\nb", KeyChange::Keep, None).is_err());
        assert!(update_server(&st, "gone", LOCAL, "X", KeyChange::Keep, None).is_err());
    }

    #[test]
    fn a_key_is_replaced_or_removed_in_the_keychain() {
        let st = memory_state();
        save_new_server(&st, server("ol"), Some(Secret::new("k1"))).unwrap();
        let listed = vec![RemoteModel {
            id: "m".into(),
            ..Default::default()
        }];
        update_server(
            &st,
            "ol",
            LOCAL,
            "ol",
            KeyChange::Replace(Secret::new("k2")),
            Some((ServerFamily::Ollama, listed)),
        )
        .unwrap();
        let r = st.settings().unwrap().remote_servers.remove(0);
        assert_eq!(
            stored_key(&st.keys, &r.key_id()).unwrap().unwrap().expose(),
            "k2"
        );
        assert_eq!(r.family, ServerFamily::Ollama);
        assert_eq!(r.models.len(), 1);
        update_server(&st, "ol", LOCAL, "ol", KeyChange::Remove, None).unwrap();
        assert!(stored_key(&st.keys, &r.key_id()).unwrap().is_none());
        // Never stored in the settings.
        assert!(
            !serde_json::to_string(&st.settings().unwrap())
                .unwrap()
                .contains("k2")
        );
    }

    #[test]
    fn a_new_key_keeps_tool_answers_and_only_goes_to_the_address_it_was_tried_at() {
        let st = memory_state();
        let mut s = server("ol");
        s.models = vec![RemoteModel {
            id: "m".into(),
            tool_calls_user: Some(true),
            ..Default::default()
        }];
        save_new_server(&st, s, Some(Secret::new("k1"))).unwrap();
        let listed = || {
            Some((
                ServerFamily::Ollama,
                vec![RemoteModel {
                    id: "m".into(),
                    ..Default::default()
                }],
            ))
        };
        let other = "http://192.168.1.9:11434/v1";
        assert!(
            update_server(
                &st,
                "ol",
                other,
                "ol",
                KeyChange::Replace(Secret::new("k2")),
                listed()
            )
            .is_err()
        );
        let r = st.settings().unwrap().remote_servers.remove(0);
        assert_eq!(
            stored_key(&st.keys, &r.key_id()).unwrap().unwrap().expose(),
            "k1"
        );
        update_server(
            &st,
            "ol",
            LOCAL,
            "ol",
            KeyChange::Replace(Secret::new("k2")),
            listed(),
        )
        .unwrap();
        let r = st.settings().unwrap().remote_servers.remove(0);
        assert_eq!(r.models[0].tool_calls_user, Some(true));
    }

    #[test]
    fn a_free_plan_server_keeps_its_key() {
        let st = memory_state();
        let mut s = server("or");
        s.preset = Some("openrouter-free".into());
        save_new_server(&st, s, Some(Secret::new("k1"))).unwrap();
        assert!(update_server(&st, "or", LOCAL, "or", KeyChange::Remove, None).is_err());
        let r = st.settings().unwrap().remote_servers.remove(0);
        assert_eq!(
            stored_key(&st.keys, &r.key_id()).unwrap().unwrap().expose(),
            "k1"
        );
    }

    #[test]
    fn a_new_key_and_remove_key_are_not_asked_together() {
        assert!(key_change(Some("k".into()), true).is_err());
        assert!(matches!(
            key_change(Some(" k ".into()), false),
            Ok(KeyChange::Replace(_))
        ));
        assert!(matches!(
            key_change(Some("  ".into()), false),
            Ok(KeyChange::Keep)
        ));
        assert!(matches!(key_change(None, true), Ok(KeyChange::Remove)));
        assert!(key_change(Some("a b".into()), false).is_err());
    }

    #[test]
    fn an_address_is_on_this_computer_the_network_or_the_cloud() {
        let at = |u: &str| {
            let a = address_of(u);
            (a.place, a.named)
        };
        use ServerPlace::*;
        assert_eq!(at("http://localhost:11434/v1"), (ThisComputer, false));
        assert_eq!(at("http://127.0.0.1:1234/v1"), (ThisComputer, false));
        assert_eq!(at("http://[::1]:8080/v1"), (ThisComputer, false));
        assert_eq!(at("http://192.168.1.20:11434/v1"), (Network, false));
        assert_eq!(at("http://studio.local:11434/v1"), (Network, true));
        assert_eq!(at("http://nas:11434/v1"), (Network, true));
        assert_eq!(at("https://api.example.com/v1"), (Cloud, false));
    }

    #[test]
    fn the_answer_decides_whether_a_local_server_counts_as_local() {
        use dn_core::origin::Locality;
        let (st, _) = state_with(no_keychain);
        let mut lan = server("lan");
        lan.base_url = "http://192.168.1.20:11434/v1".into();
        lan.models = vec![
            RemoteModel {
                id: "llama3".into(),
                ..Default::default()
            },
            RemoteModel {
                id: "gpt-oss:120b-cloud".into(),
                ..Default::default()
            },
        ];
        save_new_server(&st, lan, None).unwrap();
        let mut far = server("far");
        far.base_url = "https://api.example.com/v1".into();
        save_new_server(&st, far, None).unwrap();
        let where_ = |model: &str| {
            crate::origins::locality(
                &st.settings().unwrap(),
                &dn_core::model::ModelRef::Remote {
                    endpoint_id: "lan".into(),
                    model_id: model.into(),
                },
            )
        };

        assert_eq!(
            where_("llama3"),
            Locality::Cloud,
            "not answered counts as cloud"
        );
        let c = set_forwards(&st, "lan", false).unwrap();
        assert_eq!(
            where_("gpt-oss:120b-cloud"),
            Locality::Cloud,
            "Ollama's cloud"
        );
        // A server listing a cloud model counts as cloud as a whole (`server_is_cloud`).
        assert_eq!(where_("llama3"), Locality::Cloud);
        let mut settings = st.settings().unwrap();
        settings.remote_servers[0]
            .models
            .retain(|m| m.id == "llama3");
        st.save_settings(&settings).unwrap();
        assert_eq!(where_("llama3"), Locality::LocalNetwork);
        let view = c.remote_servers.iter().find(|r| r.id == "lan").unwrap();
        assert_eq!(view.forwards, Some(false));
        assert_eq!(view.address.place, ServerPlace::Network);
        assert!(view.models.iter().any(|m| m.ollama_cloud));

        set_forwards(&st, "lan", true).unwrap();
        assert_eq!(where_("llama3"), Locality::Cloud, "passes requests on");
        assert!(
            set_forwards(&st, "far", false).is_err(),
            "nothing to ask a cloud server"
        );
    }

    #[test]
    fn an_ollama_model_counts_as_local_only_once_ollama_said_it_runs_it_there() {
        use dn_core::origin::Locality;
        let (st, _) = state_with(no_keychain);
        let mut ol = server("ol");
        ol.family = ServerFamily::Ollama;
        let model = |id: &str, runs_remotely| RemoteModel {
            id: id.into(),
            runs_remotely,
            ..Default::default()
        };
        // `mine` was made with `ollama create` FROM a cloud model: no `-cloud` in its name.
        ol.models = vec![
            model("mine", Some(true)),
            model("qwen3:8b", Some(false)),
            model("unchecked", None),
        ];
        save_new_server(&st, ol, None).unwrap();
        let c = set_forwards(&st, "ol", false).unwrap();
        let where_ = |m: &str| {
            crate::origins::locality(
                &st.settings().unwrap(),
                &dn_core::model::ModelRef::Remote {
                    endpoint_id: "ol".into(),
                    model_id: m.into(),
                },
            )
        };
        // A server listing a cloud model counts as cloud as a whole (`server_is_cloud`).
        assert_eq!(where_("qwen3:8b"), Locality::Cloud);
        assert!(c.remote_servers[0].cloud);
        assert_eq!(
            where_("mine"),
            Locality::Cloud,
            "Ollama runs it on its cloud"
        );
        assert_eq!(where_("unchecked"), Locality::Cloud, "never guessed local");
        let view = &c.remote_servers[0].models;
        let flags = |id: &str| {
            let m = view.iter().find(|m| m.id == id).unwrap();
            (m.ollama_cloud, m.ollama_unchecked)
        };
        assert_eq!(flags("mine"), (true, false));
        assert_eq!(flags("unchecked"), (false, true));
        assert_eq!(flags("qwen3:8b"), (false, false));

        // Once Ollama said every model runs on it, the server is local.
        let mut settings = st.settings().unwrap();
        settings.remote_servers[0]
            .models
            .retain(|m| m.runs_remotely == Some(false));
        st.save_settings(&settings).unwrap();
        assert_eq!(where_("qwen3:8b"), Locality::LocalNetwork);
    }

    #[test]
    fn a_server_without_a_key_needs_no_keychain() {
        let (st, keys) = state_with(no_keychain);
        let c = save_new_server(&st, server("ollama"), None).expect("added without a keychain");
        assert_eq!(c.remote_servers.len(), 1);
        // The key state is unknown, with the keychain's reason, not "no key" (#200).
        assert_eq!(c.remote_servers[0].key, crate::secrets::KeyState::Unknown);
        assert!(matches!(
            c.keychain,
            crate::secrets::KeychainStatus::Unavailable { .. }
        ));
        // Chat builds its config without a key, and the server can be removed again.
        let cfg = crate::models::remote_config(&server("ollama"), &keys).expect("no key needed");
        assert!(cfg.api_key.is_none());
        assert!(
            stored_key(&keys, &server("ollama").key_id())
                .unwrap()
                .is_none()
        );
        clear_key(&keys, &server("ollama").key_id()).expect("nothing stored, nothing to delete");
    }

    #[test]
    fn a_key_without_a_keychain_is_refused_and_says_how_to_fix_it() {
        let (st, _) = state_with(no_keychain);
        let e = save_new_server(&st, server("vllm"), Some(Secret::new("k"))).unwrap_err();
        assert_eq!(e.code, "key_store_unavailable");
        #[cfg(target_os = "linux")]
        assert!(
            e.message.contains("GNOME Keyring or KWallet"),
            "{}",
            e.message
        );
        // Not saved anywhere else, and the server isn't added without its key.
        assert!(st.settings().unwrap().remote_servers.is_empty());
    }

    #[test]
    fn other_keychain_errors_still_fail() {
        // Only "no keychain at all" means nothing was stored; a denied or failing keychain
        // may still hold an old key, which must not be sent to a new server.
        let (st, keys) = state_with(|| SecretError::Denied("locked".into()));
        let e = save_new_server(&st, server("ollama"), None).unwrap_err();
        assert_eq!(e.code, "key_store_denied");
        assert!(st.settings().unwrap().remote_servers.is_empty());
        assert!(stored_key(&keys, "x").is_err());
        assert!(crate::models::remote_config(&server("ollama"), &keys).is_err());
    }

    #[test]
    fn ids_are_slugs_and_unique() {
        assert_eq!(unique_id("My Ollama", &[]), "my-ollama");
        assert_eq!(unique_id("  LM Studio (Mac) ", &[]), "lm-studio-mac");
        assert_eq!(unique_id("ÄÖÜ", &[]), "server");
        assert_eq!(unique_id("ollama", &[server("ollama")]), "ollama-2");
        assert_eq!(
            unique_id("ollama", &[server("ollama"), server("ollama-2")]),
            "ollama-3"
        );
        let long = unique_id("a very long server name that goes on", &[]);
        assert!(
            long.len() <= 24 && crate::settings::valid_server_id(&long),
            "{long}"
        );
    }

    #[test]
    fn status_tells_a_missing_key_from_an_unreachable_server() {
        let unavailable = |recovery| CoreError::ModelUnavailable {
            user_message: "msg".into(),
            developer_message: "dev".into(),
            recovery,
        };
        assert!(matches!(
            status_for(&unavailable(vec![dn_core::RecoveryAction::AddProviderKey])),
            ServerStatus::NeedsKey { .. }
        ));
        assert!(matches!(
            status_for(&unavailable(vec![dn_core::RecoveryAction::Retry { after_seconds: None }])),
            ServerStatus::Unreachable { ref message } if message == "msg"
        ));
        let json = serde_json::to_value(ServerStatus::Connected { models: 2 }).unwrap();
        assert_eq!(json, serde_json::json!({"state": "connected", "models": 2}));
    }

    #[test]
    fn keys_and_names_are_checked() {
        assert!(clean_key(None).unwrap().is_none());
        assert!(clean_key(Some("  ".into())).unwrap().is_none());
        assert!(clean_key(Some("sk 1".into())).is_err());
        assert_eq!(
            clean_key(Some(" sk-1 ".into())).unwrap().unwrap().expose(),
            "sk-1"
        );
        assert_eq!(clean_name("", "localhost").unwrap(), "localhost");
        assert!(clean_name(&"x".repeat(61), "h").is_err());
    }

    /// A local server that answers every request: `/models` with `models`, others 404.
    async fn models_server(models: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", l.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = l.accept().await {
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.split_whitespace().nth(1).unwrap_or("");
                    let (status, body) = if path.ends_with("/models") {
                        ("200 OK", models)
                    } else {
                        ("404 Not Found", "{}")
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(body.as_bytes()).await;
                });
            }
        });
        base
    }

    fn free_only(base: String) -> &'static presets::Preset {
        let mut p = *presets::preset("openrouter-free").unwrap();
        p.id = "test-free";
        p.target = presets::PresetTarget::Server {
            base_url: Box::leak(base.into_boxed_str()),
            model_suffix: Some(":free"),
        };
        Box::leak(Box::new(p))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_free_plan_keeps_only_its_free_models() {
        let base =
            models_server(r#"{"data":[{"id":"a/one:free"},{"id":"a/two"},{"id":"b/three:free"}]}"#)
                .await;
        let p = free_only(base.clone());
        let cfg = ProviderConfig::new("t", ProviderKind::OpenAiCompatible).with_base_url(&base);
        let (_, models) = probe(cfg, Some(p)).await.unwrap();
        let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a/one:free", "b/three:free"]);
        assert!(
            models.iter().all(|m| m.hosts.is_none()),
            "only OpenRouter is asked"
        );
    }

    #[test]
    fn only_server_presets_add_a_server() {
        assert!(server_preset("groq").is_ok());
        assert!(server_preset("gemini-free").is_err());
        assert!(server_preset("nope").is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_free_plan_with_no_free_models_says_so() {
        let base = models_server(r#"{"data":[{"id":"a/two"}]}"#).await;
        let p = free_only(base.clone());
        let cfg = ProviderConfig::new("t", ProviderKind::OpenAiCompatible).with_base_url(&base);
        let e = probe(cfg, Some(p)).await.unwrap_err();
        assert!(e.message.contains("no free models"), "{}", e.message);
    }
}
