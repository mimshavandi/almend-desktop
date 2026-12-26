//! The artifact bridge (ADR-0024 §4): `window.almend` in an artifact frame, checked in Rust.
//!
//! - **A render record per rendered frame,** made by the host when it renders: the artifact,
//!   its version, the webview the frame lives in, and a random token. Only the host page holds
//!   the token; the frame gets a `MessagePort`, and the host relays its requests here with the
//!   render's id and token. One webview has one live render: opening another ends the one
//!   before, and the host ends it on navigation, reload, a new version and pane close.
//! - **Every request is checked here, against its render** (never against an artifact id or
//!   version the request carries): the render is live, the token and the webview match, the
//!   per-render rate limit, a known method, the version **declares** the item, the chat isn't
//!   incognito, the person **allowed** it for this artifact, and the arguments' shape and size.
//! - **A removal ends it:** a render records its artifact's storage epoch when it opens, and
//!   once a removal of an origin touches that artifact, or the person clears its storage, the
//!   epoch moves on and the render can't read or write (`ended`). So data it still holds in
//!   memory can't be written back without its tag.
//! - **Default deny:** no answer is no. Until the permissions pane exists no grant can exist,
//!   so every `storage` call is refused with a clear error.
//! - **What comes back is data,** never code: strings, a list of keys, or a typed error.

use crate::state::AppState;
use dn_artifacts::{ArtifactData, ArtifactError, ArtifactStore};
use dn_core::Id;
use dn_core::artifact::ArtifactCapability;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Requests one render may make per second.
pub const MAX_CALLS_PER_SECOND: u32 = 50;
/// The largest request arguments (bytes of JSON): a 5 MB value and its key.
pub const MAX_PARAMS_BYTES: usize = 5 * 1024 * 1024 + 4096;
/// `files.save` carries up to 20 MB of bytes, in Base64.
pub const MAX_FILE_PARAMS_BYTES: usize = crate::artifact_files::MAX_SAVE_BYTES / 3 * 4 + 8192;

fn params_limit(item: ArtifactCapability) -> usize {
    if item == ArtifactCapability::FilesSave {
        MAX_FILE_PARAMS_BYTES
    } else {
        MAX_PARAMS_BYTES
    }
}

/// A refused or failed request, as the artifact's code gets it (`error.code`, `error.message`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BridgeError {
    pub code: &'static str,
    pub message: String,
}

impl BridgeError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// What a new render gets: its id and token. The host page keeps both; the frame gets neither.
#[derive(Clone, Debug, Serialize)]
pub struct RenderTicket {
    pub render: String,
    pub token: String,
}

/// The time the rate window reads. A test can hold it still, so the count does not depend on
/// how fast the machine runs the calls.
mod clock {
    use std::time::Instant;

    #[cfg(test)]
    thread_local! {
        pub static FIXED: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
    }

    #[cfg(not(test))]
    pub fn now() -> Instant {
        Instant::now()
    }

    #[cfg(test)]
    pub fn now() -> Instant {
        FIXED.with(|f| f.get()).unwrap_or_else(Instant::now)
    }
}

struct Record {
    token: String,
    webview: String,
    artifact: Id,
    version: u32,
    conversation: Id,
    /// The artifact's storage epoch when the render opened ([`ArtifactData::epoch`]).
    epoch: i64,
    window: (Instant, u32),
    /// Sites this render asked for that weren't on the list, in order, each once. Kept in
    /// memory only: it ends with the render.
    blocked: Vec<String>,
}

/// Most blocked sites kept per render.
const MAX_BLOCKED: usize = 50;

/// The live renders.
#[derive(Default)]
pub struct Renders(
    Mutex<HashMap<String, Record>>,
    Mutex<std::collections::HashSet<Id>>,
    pub crate::artifact_files::Dialogs,
);

fn lock(m: &Mutex<HashMap<String, Record>>) -> std::sync::MutexGuard<'_, HashMap<String, Record>> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn random_token() -> String {
    format!("{}{}", Id::new().0.simple(), Id::new().0.simple())
}

/// Equal without stopping at the first difference.
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl Renders {
    /// A new render of `artifact` at `version` in `webview`, at the artifact's storage
    /// `epoch`. Ends any other render in that webview (it has one frame).
    pub fn open(
        &self,
        webview: &str,
        artifact: Id,
        version: u32,
        conversation: Id,
        epoch: i64,
    ) -> RenderTicket {
        let render = Id::new().to_string();
        let token = random_token();
        let mut m = lock(&self.0);
        m.retain(|_, r| r.webview != webview);
        m.insert(
            render.clone(),
            Record {
                token: token.clone(),
                webview: webview.to_owned(),
                artifact,
                version,
                conversation,
                epoch,
                window: (Instant::now(), 0),
                blocked: Vec::new(),
            },
        );
        RenderTicket { render, token }
    }

    /// Ends a render (the frame was replaced or closed). Only with its token.
    pub fn close(&self, webview: &str, render: &str, token: &str) {
        let mut m = lock(&self.0);
        if m.get(render)
            .is_some_and(|r| same(&r.token, token) && r.webview == webview)
        {
            m.remove(render);
        }
    }

    /// Notes a site the render asked for that wasn't allowed (host names only, at most
    /// [`MAX_BLOCKED`]).
    pub(crate) fn note_blocked(&self, render: &str, host: &str) {
        if let Some(r) = lock(&self.0).get_mut(render)
            && r.blocked.len() < MAX_BLOCKED
            && !r.blocked.iter().any(|h| h == host)
        {
            r.blocked.push(host.to_owned());
        }
    }

    /// The sites `artifact`'s live renders asked for that weren't allowed, since they opened.
    pub fn blocked(&self, artifact: Id) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in lock(&self.0).values().filter(|r| r.artifact == artifact) {
            for h in &r.blocked {
                if !out.contains(h) {
                    out.push(h.clone());
                }
            }
        }
        out
    }

    /// Whether `render` is still the live render of `webview`, with this token (no count).
    pub(crate) fn live(&self, webview: &str, render: &str, token: &str) -> bool {
        lock(&self.0)
            .get(render)
            .is_some_and(|r| same(&r.token, token) && r.webview == webview)
    }

    /// The render's artifact, version, chat and epoch, after the render, token, webview and
    /// rate checks.
    fn check(
        &self,
        webview: &str,
        render: &str,
        token: &str,
    ) -> Result<(Id, u32, Id, i64), BridgeError> {
        let mut m = lock(&self.0);
        let r = m
            .get_mut(render)
            .filter(|r| same(&r.token, token) && r.webview == webview)
            .ok_or_else(|| BridgeError::new("ended", "This artifact was closed or shown again"))?;
        let now = clock::now();
        if now.duration_since(r.window.0) >= Duration::from_secs(1) {
            r.window = (now, 0);
        }
        r.window.1 += 1;
        if r.window.1 > MAX_CALLS_PER_SECOND {
            return Err(BridgeError::new(
                "rate_limited",
                format!("Too many requests: at most {MAX_CALLS_PER_SECOND} a second"),
            ));
        }
        Ok((r.artifact, r.version, r.conversation, r.epoch))
    }
}

/// The item a method needs.
fn needs(method: &str) -> Option<ArtifactCapability> {
    match method {
        "storage.get" | "storage.set" | "storage.delete" | "storage.keys" => {
            Some(ArtifactCapability::Storage)
        }
        "model.complete" => Some(ArtifactCapability::Model),
        "files.open" => Some(ArtifactCapability::FilesOpen),
        "files.save" => Some(ArtifactCapability::FilesSave),
        "network.fetch" => Some(ArtifactCapability::Network),
        _ => None,
    }
}

fn param<'a>(params: &'a Value, name: &str) -> Result<&'a str, BridgeError> {
    params
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| BridgeError::new("invalid", format!("`{name}` must be a string")))
}

fn store_error(e: ArtifactError) -> BridgeError {
    match e {
        ArtifactError::StorageFull { .. } => BridgeError::new("full", e.to_string()),
        ArtifactError::InvalidStorage(_) => BridgeError::new("invalid", e.to_string()),
        ArtifactError::NotFound { .. } => BridgeError::new("ended", "This artifact was deleted"),
        other => {
            tracing::warn!("artifact storage: {other}");
            BridgeError::new("failed", "Couldn't read or write this artifact's storage")
        }
    }
}

/// SHA-256 of a version's `content`, lower-case hex: what the host says it renders. A
/// version's content never changes except when a removal replaces it with the marker (its
/// files go then too), so a host whose copy is from before a removal is told apart.
pub fn content_hash(content: &str) -> String {
    <sha2::Sha256 as sha2::Digest>::digest(content.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What a new render of `artifact` at `version` records: its chat and storage epoch. Refused
/// ("stale") when the host's copy, by [`content_hash`], isn't the stored content: it is from
/// before a removal, and must be fetched again, not run at the new epoch. Blocking.
pub fn render_facts(
    db: &rusqlite::Connection,
    artifact: Id,
    version: u32,
    content_sha256: &str,
) -> Result<(Id, i64), crate::error::IpcError> {
    use crate::error::IpcError;
    let a = ArtifactStore::new(db)
        .get(artifact)
        .map_err(|_| IpcError::new("not_found", "No such artifact"))?;
    let stored = a
        .versions
        .iter()
        .find(|v| v.n == version)
        .ok_or_else(|| IpcError::new("not_found", "No such version"))?;
    if content_hash(&stored.content) != content_sha256 {
        return Err(IpcError::new(
            "stale",
            "Some of this artifact was removed: showing it again",
        ));
    }
    let epoch = ArtifactData::new(db)
        .epoch(artifact)
        .map_err(|_| IpcError::new("storage", "Couldn't read this artifact"))?;
    Ok((a.conversation_id, epoch))
}

/// The checks every method passes after the render's own: the storage epoch hasn't moved, the
/// version declared the item, the chat isn't incognito, and the person allowed it. Checked under
/// the caller's database lock.
fn gate(
    db: &rusqlite::Connection,
    artifact: Id,
    version: u32,
    conversation: Id,
    epoch: i64,
    item: ArtifactCapability,
) -> Result<(), BridgeError> {
    // The words the artifact's own code shows to the person.
    let (didnt_ask, incognito_msg, not_allowed) = match item {
        ArtifactCapability::Storage => (
            "This artifact didn't ask for storage, so it can't use it",
            "Storage isn't available in an incognito chat",
            "Storage isn't allowed for this artifact",
        ),
        ArtifactCapability::Model => (
            "This artifact didn't ask for your model, so it can't use it",
            "Your model isn't available to artifacts in an incognito chat",
            "Your model isn't allowed for this artifact",
        ),
        ArtifactCapability::FilesOpen => (
            "This artifact didn't ask to open files, so it can't",
            "Files aren't available to artifacts in an incognito chat",
            "Opening files isn't allowed for this artifact",
        ),
        ArtifactCapability::FilesSave => (
            "This artifact didn't ask to save files, so it can't",
            "Files aren't available to artifacts in an incognito chat",
            "Saving files isn't allowed for this artifact",
        ),
        ArtifactCapability::Network => (
            "This artifact didn't ask to reach any site, so it can't",
            "Sites aren't available to artifacts in an incognito chat",
            "Reaching sites isn't allowed for this artifact",
        ),
    };
    // Checked under the same database lock as the read or write that follows.
    if ArtifactData::new(db).epoch(artifact).map_err(store_error)? != epoch {
        return Err(BridgeError::new(
            "ended",
            "Some of this artifact's data was removed: show it again",
        ));
    }
    let declared = ArtifactStore::new(db)
        .version(artifact, version)
        .map_err(store_error)?
        .capabilities
        .contains(&item);
    if !declared {
        return Err(BridgeError::new("not_declared", didnt_ask));
    }
    let incognito =
        dn_store::chat::get_conversation(db, conversation).map_or(true, |c| c.incognito);
    if incognito {
        return Err(BridgeError::new("incognito", incognito_msg));
    }
    let data = ArtifactData::new(db);
    if !data.is_allowed(artifact, item).map_err(store_error)? {
        // No answer yet is not a no: the pane holds the call until the person answers.
        if data.is_undecided(artifact, item).map_err(store_error)? {
            return Err(BridgeError::new(
                "awaiting_answer",
                "Waiting for the person to answer",
            ));
        }
        return Err(BridgeError::new("not_allowed", not_allowed));
    }
    Ok(())
}

/// The render's own checks, the size limit and the gate, for a method that needs `item`: the
/// artifact and version it is for. Blocking (the database).
fn checked(
    state: &AppState,
    renders: &Renders,
    webview: &str,
    render: &str,
    token: &str,
    params: &Value,
    item: ArtifactCapability,
) -> Result<(Id, u32, i64), BridgeError> {
    let (artifact, version, conversation, epoch) = renders.check(webview, render, token)?;
    if serde_json::to_string(params).map_or(true, |s| s.len() > params_limit(item)) {
        return Err(BridgeError::new("too_large", "The request is too large"));
    }
    let db = state
        .db()
        .map_err(|_| BridgeError::new("failed", "Couldn't read this artifact"))?;
    gate(&db, artifact, version, conversation, epoch, item)?;
    Ok((artifact, version, epoch))
}

/// [`call`] for the host's async command: `model.complete` runs on the person's model, the
/// rest in a blocking task. Every check is the same.
pub async fn call_async(
    state: std::sync::Arc<AppState>,
    renders: std::sync::Arc<Renders>,
    webview: String,
    render: String,
    token: String,
    method: String,
    params: Value,
) -> Result<Value, BridgeError> {
    let failed = |_| BridgeError::new("failed", "Something went wrong. Try again.");
    if method == "network.fetch" {
        return fetch(state, renders, webview, render, token, params).await;
    }
    if method != "model.complete" {
        return tauri::async_runtime::spawn_blocking(move || {
            call(
                &state, &renders, &webview, &render, &token, &method, &params,
            )
        })
        .await
        .map_err(failed)?;
    }
    let (artifact, version, epoch) = {
        let (state, renders, params) = (
            std::sync::Arc::clone(&state),
            std::sync::Arc::clone(&renders),
            params.clone(),
        );
        let (webview, render, token) = (webview.clone(), render.clone(), token.clone());
        tauri::async_runtime::spawn_blocking(move || {
            checked(
                &state,
                &renders,
                &webview,
                &render,
                &token,
                &params,
                ArtifactCapability::Model,
            )
        })
        .await
        .map_err(failed)??
    };
    // One request in flight per artifact: a loop can't take over the shared local model.
    let _one = crate::artifact_model::begin(&renders.1, artifact)?;
    // While it runs: the render is still the live one, the person's answer is still yes, and
    // nothing was removed from the artifact. Otherwise the call stops.
    let alive: crate::artifact_model::Alive = {
        let (state, renders) = (
            std::sync::Arc::clone(&state),
            std::sync::Arc::clone(&renders),
        );
        std::sync::Arc::new(move || {
            renders.live(&webview, &render, &token)
                && state.db().is_ok_and(|db| {
                    let data = ArtifactData::new(&db);
                    data.epoch(artifact).is_ok_and(|e| e == epoch)
                        && data
                            .is_allowed(artifact, ArtifactCapability::Model)
                            .unwrap_or(false)
                })
        })
    };
    crate::artifact_model::complete(state, artifact, version, params, alive).await
}

/// `network.fetch`: every check, then the request through the artifact's own egress proxy. The
/// site list is asked again for the first request and for every redirect hop, and the render and
/// the person's yes are asked again each time, so a site removed mid-request stops the next hop.
async fn fetch(
    state: std::sync::Arc<AppState>,
    renders: std::sync::Arc<Renders>,
    webview: String,
    render: String,
    token: String,
    params: Value,
) -> Result<Value, BridgeError> {
    let failed = |_| BridgeError::new("failed", "Something went wrong. Try again.");
    let (artifact, request) = {
        let (state, renders, params) = (
            std::sync::Arc::clone(&state),
            std::sync::Arc::clone(&renders),
            params.clone(),
        );
        let (webview, render, token) = (webview.clone(), render.clone(), token.clone());
        tauri::async_runtime::spawn_blocking(move || {
            let (artifact, _, _) = checked(
                &state,
                &renders,
                &webview,
                &render,
                &token,
                &params,
                ArtifactCapability::Network,
            )?;
            let request = crate::artifact_net::parse_request(&params)
                .map_err(|e| BridgeError::new(e.code, e.message))?;
            Ok::<_, BridgeError>((artifact, request))
        })
        .await
        .map_err(failed)??
    };
    let on_list = move |host: &str| {
        renders.live(&webview, &render, &token)
            && state.db().is_ok_and(|db| {
                if !ArtifactData::new(&db)
                    .is_allowed(artifact, ArtifactCapability::Network)
                    .unwrap_or(false)
                {
                    return false;
                }
                let listed = dn_artifacts::sites::Sites::new(&db)
                    .allows(artifact, host)
                    .unwrap_or(false);
                if !listed {
                    renders.note_blocked(&render, host);
                }
                listed
            })
    };
    crate::artifact_net::Net::system()
        .fetch(request, &on_list)
        .await
        .map_err(|e| BridgeError::new(e.code, e.message))
}

/// `files.open` and `files.save`: every check, then the host's dialogs (they wait for the
/// person, so these run on the async route like `model.complete`).
#[allow(clippy::too_many_arguments)] // the command's own arguments, passed through
pub async fn call_files(
    app: tauri::AppHandle,
    state: std::sync::Arc<AppState>,
    renders: std::sync::Arc<Renders>,
    webview: String,
    render: String,
    token: String,
    method: String,
    params: Value,
) -> Result<Value, BridgeError> {
    let failed = |_| BridgeError::new("failed", "Something went wrong. Try again.");
    let item = needs(&method)
        .filter(|i| {
            matches!(
                i,
                ArtifactCapability::FilesOpen | ArtifactCapability::FilesSave
            )
        })
        .ok_or_else(|| {
            BridgeError::new("unknown_method", format!("`{method}` isn't a files method"))
        })?;
    let (artifact, version, epoch) = {
        let (state, renders, params) = (
            std::sync::Arc::clone(&state),
            std::sync::Arc::clone(&renders),
            params.clone(),
        );
        let (webview, render, token) = (webview.clone(), render.clone(), token.clone());
        tauri::async_runtime::spawn_blocking(move || {
            checked(&state, &renders, &webview, &render, &token, &params, item)
        })
        .await
        .map_err(failed)??
    };
    // Asked again after the dialogs: the render is live, the person's yes stands, nothing was
    // removed, and (for a save) the service's consent still holds.
    let alive: crate::artifact_model::Alive = {
        let (state, renders) = (
            std::sync::Arc::clone(&state),
            std::sync::Arc::clone(&renders),
        );
        std::sync::Arc::new(move || {
            renders.live(&webview, &render, &token)
                && state.db().is_ok_and(|db| {
                    let data = ArtifactData::new(&db);
                    data.epoch(artifact).is_ok_and(|e| e == epoch)
                        && data.is_allowed(artifact, item).unwrap_or(false)
                })
                && (item != ArtifactCapability::FilesSave
                    || crate::artifact_model::consent_ok(
                        &state,
                        artifact,
                        version,
                        dn_core::origin::Locality::Cloud,
                    ))
        })
    };
    if item == ArtifactCapability::FilesOpen {
        crate::artifact_files::open(&app, &state, &renders.2, artifact, &alive).await
    } else {
        crate::artifact_files::save(&app, &state, &renders.2, artifact, version, &params, &alive)
            .await
    }
}

/// One request from a render: every check, then the store. Blocking (the database).
pub fn call(
    state: &AppState,
    renders: &Renders,
    webview: &str,
    render: &str,
    token: &str,
    method: &str,
    params: &Value,
) -> Result<Value, BridgeError> {
    let (artifact, version, conversation, epoch) = renders.check(webview, render, token)?;
    let item = needs(method).ok_or_else(|| {
        BridgeError::new(
            "unknown_method",
            format!("`{method}` isn't part of window.almend"),
        )
    })?;
    if serde_json::to_string(params).map_or(true, |s| s.len() > params_limit(item)) {
        return Err(BridgeError::new("too_large", "The request is too large"));
    }
    let db = state
        .db()
        .map_err(|_| BridgeError::new("failed", "Couldn't read this artifact"))?;
    gate(&db, artifact, version, conversation, epoch, item)?;
    let data = ArtifactData::new(&db);
    match method {
        "storage.get" => Ok(data
            .get(artifact, param(params, "key")?)
            .map_err(store_error)?
            .map_or(Value::Null, Value::String)),
        "storage.set" => {
            let origins = ArtifactStore::new(&db)
                .version_origins(artifact, version)
                .map_err(store_error)?;
            data.set(
                artifact,
                param(params, "key")?,
                param(params, "value")?,
                &origins,
            )
            .map_err(store_error)?;
            Ok(Value::Null)
        }
        "storage.delete" => Ok(json!(
            data.delete(artifact, param(params, "key")?)
                .map_err(store_error)?
        )),
        "storage.keys" => Ok(json!(data.keys(artifact).map_err(store_error)?)),
        // The dialogs are the host's, and wait for the person: only the async route has them.
        "files.open" | "files.save" => Err(BridgeError::new(
            "unavailable",
            "Files aren't available to artifacts in this window yet",
        )),
        // The request waits on the network: only the async route has it.
        "network.fetch" => Err(BridgeError::new(
            "unavailable",
            "Sites can't be reached from this route",
        )),
        _ => unreachable!("checked by needs()"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_artifacts::OpContext;
    use dn_core::artifact::ArtifactType;

    fn with_state(f: impl FnOnce(&AppState)) {
        let dir = std::env::temp_dir().join(format!("dn-bridge-{}", Id::new()));
        let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
        f(&st);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn artifact(st: &AppState, incognito: bool, caps: &[ArtifactCapability]) -> (Id, Id) {
        let db = st.db().unwrap();
        let conv = dn_store::chat::create_conversation_with(&db, "Chat", None, incognito)
            .unwrap()
            .id;
        let a = ArtifactStore::new(&db)
            .create(
                conv,
                &ArtifactType::React,
                "App",
                "x",
                &[],
                caps,
                &OpContext::model(None),
            )
            .unwrap();
        (a.artifact_id, conv)
    }

    fn set(st: &AppState, r: &Renders, t: &RenderTicket, key: &str) -> Result<Value, BridgeError> {
        call(
            st,
            r,
            "main",
            &t.render,
            &t.token,
            "storage.set",
            &json!({"key": key, "value": "v"}),
        )
    }

    /// The file methods meet the same checks as storage, each for its own item, before any dialog.
    #[test]
    fn files_are_refused_until_declared_and_allowed() {
        with_state(|st| {
            let r = Renders::default();
            let code = |t: &RenderTicket, m: &str| {
                call(
                    st,
                    &r,
                    "main",
                    &t.render,
                    &t.token,
                    m,
                    &json!({"name": "a.txt", "bytes": ""}),
                )
                .unwrap_err()
                .code
            };
            let (id, conv) = artifact(st, false, &[ArtifactCapability::FilesOpen]);
            let t = r.open("main", id, 1, conv, 0);
            assert_eq!(code(&t, "files.save"), "not_declared", "its own item");
            assert_eq!(code(&t, "files.open"), "awaiting_answer");
            ArtifactData::new(&st.db().unwrap())
                .set_grant(id, ArtifactCapability::FilesOpen, true)
                .unwrap();
            // Allowed: the dialog is the async route's, never this one.
            assert_eq!(code(&t, "files.open"), "unavailable");
            let (secret, conv) = artifact(st, true, &[ArtifactCapability::FilesSave]);
            let t = r.open("main", secret, 1, conv, 0);
            assert_eq!(code(&t, "files.save"), "incognito");
            // Allowed, then a model-written version pauses saving: refused, not run.
            let (saver, conv) = artifact(st, false, &[ArtifactCapability::FilesSave]);
            ArtifactData::new(&st.db().unwrap())
                .set_grant(saver, ArtifactCapability::FilesSave, true)
                .unwrap();
            ArtifactStore::new(&st.db().unwrap())
                .update(conv, saver, None, "x", "y", &OpContext::model(None))
                .unwrap();
            let t = r.open("main", saver, 2, conv, 0);
            assert_eq!(code(&t, "files.save"), "awaiting_answer", "paused");
        });
    }

    /// `network.fetch` meets the same checks, then the site list: nothing is reached without the
    /// grant, and a model-written version pauses it.
    #[test]
    fn blocked_sites_are_kept_per_render_once_and_end_with_it() {
        let r = Renders::default();
        let (a, conv) = (Id::new(), Id::new());
        let t = r.open("main", a, 1, conv, 0);
        r.note_blocked(&t.render, "x.example.com");
        r.note_blocked(&t.render, "x.example.com");
        r.note_blocked(&t.render, "y.example.com");
        assert_eq!(r.blocked(a), ["x.example.com", "y.example.com"]);
        assert!(r.blocked(Id::new()).is_empty());
        r.close("main", &t.render, &t.token);
        assert!(r.blocked(a).is_empty());
    }

    #[test]
    fn the_network_is_refused_until_declared_and_allowed_and_paused_by_a_model_version() {
        with_state(|st| {
            let r = Renders::default();
            let code = |t: &RenderTicket| {
                call(
                    st,
                    &r,
                    "main",
                    &t.render,
                    &t.token,
                    "network.fetch",
                    &json!({"url": "https://a.example.com/"}),
                )
                .unwrap_err()
                .code
            };
            let (none, conv) = artifact(st, false, &[]);
            assert_eq!(code(&r.open("main", none, 1, conv, 0)), "not_declared");
            let (id, conv) = artifact(st, false, &[ArtifactCapability::Network]);
            // No answer yet is waiting, not a no; a "no" is the refusal.
            assert_eq!(code(&r.open("main", id, 1, conv, 0)), "awaiting_answer");
            ArtifactData::new(&st.db().unwrap())
                .set_grant(id, ArtifactCapability::Network, false)
                .unwrap();
            assert_eq!(code(&r.open("main", id, 1, conv, 0)), "not_allowed");
            ArtifactData::new(&st.db().unwrap())
                .set_grant(id, ArtifactCapability::Network, true)
                .unwrap();
            // Allowed: the request itself is the async route's.
            assert_eq!(code(&r.open("main", id, 1, conv, 0)), "unavailable");
            ArtifactStore::new(&st.db().unwrap())
                .update(conv, id, None, "x", "y", &OpContext::model(None))
                .unwrap();
            assert_eq!(
                code(&r.open("main", id, 2, conv, 0)),
                "awaiting_answer",
                "paused: waiting for the person to keep it"
            );
            let (secret, conv) = artifact(st, true, &[ArtifactCapability::Network]);
            assert_eq!(code(&r.open("main", secret, 1, conv, 0)), "incognito");
        });
    }

    /// `model.complete` meets the same checks as storage, before any model is asked.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_model_is_refused_until_declared_and_allowed() {
        let dir = std::env::temp_dir().join(format!("dn-bridge-{}", Id::new()));
        let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
        let renders = std::sync::Arc::new(Renders::default());
        let ask = |t: &RenderTicket| {
            call_async(
                st.clone(),
                renders.clone(),
                "main".into(),
                t.render.clone(),
                t.token.clone(),
                "model.complete".into(),
                json!({"messages": [{"role": "user", "content": "hi"}]}),
            )
        };
        // Declared storage only: the model wasn't asked for.
        let (only_storage, conv) = artifact(&st, false, &[ArtifactCapability::Storage]);
        let t = renders.open("main", only_storage, 1, conv, 0);
        assert_eq!(ask(&t).await.unwrap_err().code, "not_declared");
        // Declared, not allowed: never by default.
        let (id, conv) = artifact(&st, false, &[ArtifactCapability::Model]);
        let t = renders.open("main", id, 1, conv, 0);
        assert_eq!(ask(&t).await.unwrap_err().code, "awaiting_answer");
        // Incognito.
        let (secret, conv) = artifact(&st, true, &[ArtifactCapability::Model]);
        let t = renders.open("main", secret, 1, conv, 0);
        assert_eq!(ask(&t).await.unwrap_err().code, "incognito");
        // A render that isn't live, or has a wrong token.
        let t = renders.open("main", id, 1, conv, 0);
        let wrong = RenderTicket {
            render: t.render.clone(),
            token: "nope".into(),
        };
        assert_eq!(ask(&wrong).await.unwrap_err().code, "ended");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn default_deny_every_check_in_order() {
        with_state(|st| {
            let r = Renders::default();
            let (id, conv) = artifact(st, false, &[ArtifactCapability::Storage]);
            let t = r.open("main", id, 1, conv, 0);
            // No answer yet: refused, never allowed by default, and said to be waiting so the
            // pane holds the call under the open prompt instead of failing it.
            assert_eq!(set(st, &r, &t, "k").unwrap_err().code, "awaiting_answer");
            // The person's "no" is the artifact's error.
            ArtifactData::new(&st.db().unwrap())
                .set_grant(id, ArtifactCapability::Storage, false)
                .unwrap();
            assert_eq!(set(st, &r, &t, "k").unwrap_err().code, "not_allowed");
            // With the person's Allow (the pane, later), it works.
            ArtifactData::new(&st.db().unwrap())
                .set_grant(id, ArtifactCapability::Storage, true)
                .unwrap();
            set(st, &r, &t, "k").unwrap();
            let got = call(
                st,
                &r,
                "main",
                &t.render,
                &t.token,
                "storage.get",
                &json!({"key": "k"}),
            )
            .unwrap();
            assert_eq!(got, json!("v"));
            assert_eq!(
                call(
                    st,
                    &r,
                    "main",
                    &t.render,
                    &t.token,
                    "storage.keys",
                    &json!({})
                )
                .unwrap(),
                json!(["k"])
            );
            // The wrong token, webview or render; an unknown method; a bad argument.
            assert_eq!(
                call(st, &r, "main", &t.render, "x", "storage.keys", &json!({}))
                    .unwrap_err()
                    .code,
                "ended"
            );
            assert_eq!(
                call(
                    st,
                    &r,
                    "artifact",
                    &t.render,
                    &t.token,
                    "storage.keys",
                    &json!({})
                )
                .unwrap_err()
                .code,
                "ended"
            );
            assert_eq!(
                call(st, &r, "main", "nope", &t.token, "storage.keys", &json!({}))
                    .unwrap_err()
                    .code,
                "ended"
            );
            assert_eq!(
                call(
                    st,
                    &r,
                    "main",
                    &t.render,
                    &t.token,
                    "network.open",
                    &json!({})
                )
                .unwrap_err()
                .code,
                "unknown_method"
            );
            assert_eq!(
                call(
                    st,
                    &r,
                    "main",
                    &t.render,
                    &t.token,
                    "storage.get",
                    &json!({"key": 1})
                )
                .unwrap_err()
                .code,
                "invalid"
            );
        });
    }

    /// A host whose copy is from before a removal can't open a render for it: it must fetch
    /// the version again (whose content is then the marker, which opens).
    #[test]
    fn a_render_of_content_from_before_a_removal_is_refused() {
        use dn_core::origin::{OriginId, Origins, Removal, Stamp};
        assert_eq!(
            content_hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        with_state(|st| {
            let (id, conv) = artifact(st, false, &[ArtifactCapability::Storage]);
            let db = st.db().unwrap();
            let s = ArtifactStore::new(&db);
            let gmail = Origins::one(
                OriginId::mcp("gmail").unwrap(),
                Stamp {
                    generation: 0,
                    // Current: the first retention sweep runs at start-up, and expires older content.
                    first_at_ms: dn_store::now_ms(),
                },
            );
            let v2 = s
                .rewrite(
                    conv,
                    id,
                    None,
                    "lease ends May",
                    None,
                    &OpContext::model(None).with_origins(gmail),
                )
                .unwrap()
                .version;
            let cached = content_hash(&v2.content);
            assert_eq!(render_facts(&db, id, v2.n, &cached).unwrap(), (conv, 0));
            dn_artifacts::remove_by_origin(
                &db,
                &Removal::Revoke {
                    origin: OriginId::mcp("gmail").unwrap(),
                    up_to_generation: 0,
                },
            )
            .unwrap();
            assert_eq!(
                render_facts(&db, id, v2.n, &cached).unwrap_err().code,
                "stale"
            );
            let fresh = s.version(id, v2.n).unwrap();
            assert_ne!(fresh.content, v2.content);
            let (_, epoch) = render_facts(&db, id, v2.n, &content_hash(&fresh.content)).unwrap();
            assert!(epoch > 0);
            assert_eq!(
                render_facts(&db, id, 9, &cached).unwrap_err().code,
                "not_found"
            );
        });
    }

    /// A revoke racing a live render: the frame still holds the mail data in memory, but its
    /// next autosave is refused, so it can't store it again untagged.
    #[test]
    fn a_removal_or_clear_ends_live_renders() {
        use dn_core::origin::{OriginId, Origins, Removal, Stamp};
        with_state(|st| {
            let r = Renders::default();
            let (id, conv) = artifact(st, false, &[ArtifactCapability::Storage]);
            let gmail = Origins::one(
                OriginId::mcp("gmail").unwrap(),
                Stamp {
                    generation: 0,
                    // Current: the first retention sweep runs at start-up, and expires older content.
                    first_at_ms: dn_store::now_ms(),
                },
            );
            {
                let db = st.db().unwrap();
                let d = ArtifactData::new(&db);
                d.set_grant(id, ArtifactCapability::Storage, true).unwrap();
                d.set(id, "mail", "lease ends May", &gmail).unwrap();
            }
            let t = r.open("main", id, 1, conv, 0);
            set(st, &r, &t, "autosave").unwrap();
            dn_artifacts::remove_by_origin(
                &st.db().unwrap(),
                &Removal::Revoke {
                    origin: OriginId::mcp("gmail").unwrap(),
                    up_to_generation: 0,
                },
            )
            .unwrap();
            assert_eq!(set(st, &r, &t, "autosave").unwrap_err().code, "ended");
            assert!(
                ArtifactData::new(&st.db().unwrap())
                    .keys(id)
                    .unwrap()
                    .is_empty()
            );

            // Shown again, at the new epoch, it works; Clear storage ends it too.
            let epoch = ArtifactData::new(&st.db().unwrap()).epoch(id).unwrap();
            let t = r.open("main", id, 1, conv, epoch);
            set(st, &r, &t, "k").unwrap();
            ArtifactData::new(&st.db().unwrap()).clear(id).unwrap();
            assert_eq!(set(st, &r, &t, "k").unwrap_err().code, "ended");
        });
    }

    #[test]
    fn a_render_ends_when_another_opens_or_it_closes() {
        with_state(|st| {
            let r = Renders::default();
            let (id, conv) = artifact(st, false, &[ArtifactCapability::Storage]);
            let first = r.open("main", id, 1, conv, 0);
            let second = r.open("main", id, 1, conv, 0);
            assert_eq!(
                set(st, &r, &first, "k").unwrap_err().code,
                "ended",
                "replaced in its webview"
            );
            assert_eq!(
                set(st, &r, &second, "k").unwrap_err().code,
                "awaiting_answer"
            );
            // Another webview's render stays.
            let other = r.open("artifact", id, 1, conv, 0);
            r.close("main", &second.render, "wrong");
            assert_eq!(
                set(st, &r, &second, "k").unwrap_err().code,
                "awaiting_answer",
                "not closed without the token"
            );
            r.close("main", &second.render, &second.token);
            assert_eq!(set(st, &r, &second, "k").unwrap_err().code, "ended");
            assert_eq!(
                call(
                    st,
                    &r,
                    "artifact",
                    &other.render,
                    &other.token,
                    "storage.keys",
                    &json!({})
                )
                .unwrap_err()
                .code,
                "awaiting_answer"
            );
        });
    }

    #[test]
    fn undeclared_incognito_and_rate_limited_requests_are_refused() {
        with_state(|st| {
            let r = Renders::default();
            let (plain, conv) = artifact(st, false, &[]);
            let t = r.open("main", plain, 1, conv, 0);
            assert_eq!(set(st, &r, &t, "k").unwrap_err().code, "not_declared");
            let (secret, conv) = artifact(st, true, &[ArtifactCapability::Storage]);
            ArtifactData::new(&st.db().unwrap())
                .set_grant(secret, ArtifactCapability::Storage, true)
                .unwrap();
            let t = r.open("main", secret, 1, conv, 0);
            assert_eq!(
                set(st, &r, &t, "k").unwrap_err().code,
                "incognito",
                "even when allowed"
            );
            // One window however slow the machine is: the clock stands still for the calls.
            clock::FIXED.with(|f| f.set(Some(Instant::now())));
            let codes: Vec<&str> = (0..=MAX_CALLS_PER_SECOND)
                .map(|_| set(st, &r, &t, "k").unwrap_err().code)
                .collect();
            clock::FIXED.with(|f| f.set(None));
            // Refused as incognito until the window is full, then as rate limited.
            let first = codes.iter().position(|c| *c == "rate_limited").unwrap();
            assert!(codes[..first].iter().all(|c| *c == "incognito"));
            assert!(codes[first..].iter().all(|c| *c == "rate_limited"));
            assert_eq!(codes.last(), Some(&"rate_limited"));
        });
    }
}

/// The commands, for the main webview only (its capability). The frame never calls them: the
/// host page does, with the render's id and token, relaying the frame's port.
pub mod commands {
    use super::{BridgeError, RenderTicket, Renders};
    use crate::commands::AppStateRef;
    use crate::error::{IpcError, IpcResult};
    use dn_core::Id;

    /// The webview a frame of this window lives in: the main webview, or on Windows the
    /// artifact webview (ADR-0012), which renders the frames for it.
    fn frame_webview(in_child: bool) -> &'static str {
        if in_child && cfg!(windows) {
            crate::artifact_child::LABEL
        } else {
            "main"
        }
    }

    /// The sites this artifact's open renders asked for that aren't on its list, since they
    /// opened: host names only, for the pane's notice and "Blocked since this page opened".
    #[tauri::command]
    pub async fn artifact_blocked_sites(
        renders: tauri::State<'_, std::sync::Arc<Renders>>,
        artifact_id: Id,
    ) -> IpcResult<Vec<String>> {
        Ok(renders.blocked(artifact_id))
    }

    /// A new render of `artifact_id` at `version`: the host calls it for each frame it
    /// creates, with [`super::content_hash`] of the content it is about to run.
    #[tauri::command]
    pub async fn artifact_render_open(
        state: AppStateRef<'_>,
        renders: tauri::State<'_, std::sync::Arc<Renders>>,
        artifact_id: Id,
        version: u32,
        content_sha256: String,
        in_child: bool,
    ) -> IpcResult<RenderTicket> {
        let st = std::sync::Arc::clone(state.inner());
        let (conversation, epoch) = tauri::async_runtime::spawn_blocking(move || {
            super::render_facts(&*st.db()?, artifact_id, version, &content_sha256)
        })
        .await
        .map_err(|_| IpcError::new("internal", "Something went wrong. Try again."))??;
        Ok(renders.open(
            frame_webview(in_child),
            artifact_id,
            version,
            conversation,
            epoch,
        ))
    }

    /// Ends a render: the frame was replaced or the pane closed.
    #[tauri::command]
    pub async fn artifact_render_close(
        renders: tauri::State<'_, std::sync::Arc<Renders>>,
        render: String,
        token: String,
        in_child: bool,
    ) -> IpcResult<()> {
        renders.close(frame_webview(in_child), &render, &token);
        Ok(())
    }

    /// One request from a frame in the main webview, relayed by the host. The answer is data;
    /// a refusal is `{ ok: false, error }` for the artifact to show.
    #[tauri::command]
    pub async fn artifact_bridge_call(
        app: tauri::AppHandle,
        state: AppStateRef<'_>,
        renders: tauri::State<'_, std::sync::Arc<Renders>>,
        render: String,
        token: String,
        method: String,
        params: serde_json::Value,
    ) -> IpcResult<Result<serde_json::Value, BridgeError>> {
        let st = std::sync::Arc::clone(state.inner());
        let renders = std::sync::Arc::clone(renders.inner());
        let webview = "main".into();
        Ok(if matches!(method.as_str(), "files.open" | "files.save") {
            super::call_files(app, st, renders, webview, render, token, method, params).await
        } else {
            super::call_async(st, renders, webview, render, token, method, params).await
        })
    }
}
