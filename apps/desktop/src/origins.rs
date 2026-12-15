//! Data origin and retention in the app (ADR-0022): which rule an origin has, where the
//! chat model runs, and whether content may go to it.

use crate::error::IpcResult;
use crate::settings::Settings;
use dn_core::model::ModelRef;
use dn_core::origin::{Locality, OriginId, Origins, Removal, Rule, Stamp, rule_named};
use dn_store::retention::{PresentFn, RemoveFn};

/// Every store of content from a connected service, copies first and the source last
/// (`dn_store::retention::run`): stored tool results, the tool ledger, held calls, add-on
/// model receipts, the chats' frozen core profiles, memory, artifacts, the knowledge index,
/// then chat messages and titles.
pub const REMOVERS: &[RemoveFn] = &[
    dn_tools::results::remove_by_origin,
    dn_tools::ledger::remove_by_origin,
    dn_tools::activity::remove_by_origin,
    dn_jobs::held::remove_by_origin,
    dn_addons::store::remove_receipts_by_origin,
    // The frozen profiles copy memory items: before memory (#346).
    crate::chat_profile::remove_by_origin,
    dn_memory::remove_by_origin,
    dn_artifacts::store::remove_by_origin,
    dn_knowledge::remove_by_origin,
    dn_store::retention::remove_by_origin,
];

/// The same stores' origins, for the age sweep.
pub const PRESENT: &[PresentFn] = &[
    dn_tools::results::origins_present,
    dn_tools::ledger::origins_present,
    dn_tools::activity::origins_present,
    dn_jobs::held::origins_present,
    dn_addons::store::receipts_origins_present,
    crate::chat_profile::origins_present,
    dn_memory::origins_present,
    dn_artifacts::store::origins_present,
    dn_knowledge::origins_present,
    dn_store::retention::origins_present,
];

/// The last check before a request leaves for a model (ADR-0022 §4, the backstop): every
/// request of a chat run, compaction's summary included, goes through it. A request on a
/// cloud model while the run holds content that needs consent it doesn't have is refused,
/// and nothing is sent. The per-result gate (`artifacts::OriginGate::admit`) and the
/// check before a turn (`chat::check_consent`) come first; this catches what they can't
/// see (the running summary, a model switched mid-chat, a result admitted by mistake).
pub struct ConsentGuard {
    pub inner: std::sync::Arc<dyn dn_core::chat::ChatModel>,
    pub state: std::sync::Arc<crate::state::AppState>,
    pub locality: Locality,
    /// What the run has read so far (the chat's stored content and this run's results).
    pub read: std::sync::Arc<std::sync::Mutex<Origins>>,
    /// Content in the request the run's set doesn't cover: the running summary's.
    pub also: Origins,
}

impl ConsentGuard {
    fn refusal(&self) -> Option<String> {
        if !self.locality.needs_consent() {
            return None;
        }
        // A set that can't be read refuses too: nothing goes out unchecked.
        let Ok(read) = self.read.lock().map(|o| o.clone()) else {
            return Some("This chat's content couldn't be checked, so nothing was sent.".into());
        };
        let all = read.union(&self.also);
        if all.is_empty() {
            return None;
        }
        // Settings that can't be read refuse: nothing goes out unchecked.
        let Ok(settings) = self.state.settings() else {
            return Some("This chat's content couldn't be checked, so nothing was sent.".into());
        };
        missing_consent(&settings, &all, self.locality).map(|o| consent_message(&settings, &o))
    }
}

impl dn_core::chat::ChatModel for ConsentGuard {
    fn chat(&self, req: dn_core::chat::ChatRequest) -> dn_core::chat::EventStream {
        match self.refusal() {
            None => self.inner.chat(req),
            Some(message) => Box::pin(Refused(Some(dn_core::CoreError::ModelUnavailable {
                user_message: message,
                developer_message: "refused: content that needs consent for a cloud model".into(),
                recovery: Vec::new(),
            }))),
        }
    }

    fn limits<'a>(
        &'a self,
        model: &'a ModelRef,
    ) -> dn_core::chat::BoxFuture<'a, dn_core::chat::ModelLimits> {
        self.inner.limits(model)
    }

    fn count_tokens(
        &self,
        req: &dn_core::chat::ChatRequest,
    ) -> Option<Result<u32, dn_core::CoreError>> {
        self.inner.count_tokens(req)
    }
}

/// A stream with one error, then its end.
struct Refused(Option<dn_core::CoreError>);

impl futures_core::Stream for Refused {
    type Item = Result<dn_core::chat::StreamEvent, dn_core::CoreError>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::task::Poll::Ready(self.0.take().map(Err))
    }
}

/// Stores in files of their own (an add-on's database, #600), outside the main database's
/// transaction. They run right after it; a failure is logged, and the removal runs again
/// at the next start (its revocation is recorded) and in the hourly sweep.
pub type FileRemoveFn = fn(&crate::state::AppState, &Removal) -> Result<usize, String>;
/// Their origins, for the age sweep.
pub type FilePresentFn = fn(&crate::state::AppState) -> Result<Vec<(OriginId, Stamp)>, String>;
pub const FILE_REMOVERS: &[FileRemoveFn] = &[crate::addons::db::remove_by_origin];
pub const FILE_PRESENT: &[FilePresentFn] = &[crate::addons::db::present];

/// Runs [`FILE_REMOVERS`] for `removal`. Returns how many rows changed.
pub fn run_file_removers(state: &crate::state::AppState, removal: &Removal) -> usize {
    let mut changed = 0;
    for remove in FILE_REMOVERS {
        match remove(state, removal) {
            Ok(n) => changed += n,
            Err(e) => {
                tracing::warn!("couldn't remove content from a file store, retried later: {e}")
            }
        }
    }
    changed
}

/// The file stores' content past its rule's age goes too (ADR-0022 §2).
fn sweep_files(state: &crate::state::AppState, settings: &Settings) -> usize {
    let Ok(now) = state
        .db()
        .map_err(|e| e.message)
        .and_then(|db| dn_store::retention::clock_now(&db).map_err(|e| e.to_string()))
    else {
        return 0;
    };
    let mut changed = 0;
    for present in FILE_PRESENT {
        let found = match present(state) {
            Ok(f) => f,
            Err(e) => {
                tracing::warn!("couldn't list a file store's origins: {e}");
                continue;
            }
        };
        for (origin, stamp) in found {
            let Some(max) = rule_for(settings, &origin).and_then(|r| r.max_age_ms()) else {
                continue;
            };
            if stamp.first_at_ms <= now - max {
                changed += run_file_removers(
                    state,
                    &Removal::Expire {
                        origin,
                        before_ms: now - max,
                    },
                );
            }
        }
    }
    changed
}

/// How often a ruled server's sign-in is checked with the service while content of it is
/// stored (#713): at least this often, so access revoked there is noticed without a call.
pub const TOKEN_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// Whether a server's sign-in check is due: never checked, 24 hours or more since (wall-clock
/// time, so a sleeping or suspended computer counts), or the clock went backwards.
fn check_due(last: Option<std::time::SystemTime>, now: std::time::SystemTime) -> bool {
    match last.map(|t| now.duration_since(t)) {
        None | Some(Err(_)) => true,
        Some(Ok(elapsed)) => elapsed >= TOKEN_CHECK_EVERY,
    }
}

/// How often the age sweep runs while the app is open (it also runs at start-up).
pub const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Removes what came from tool server `server_id` when its access ends (removed, signed
/// out, or its sign-in refused), if its data rule says so (ADR-0022 §3). The revocation is
/// recorded in the same transaction, so content stored later (after signing in again) is
/// kept, and the removal runs again at every start. Returns how many rows changed.
pub fn purge_server(
    db: &mut dn_store::Connection,
    settings: &Settings,
    server_id: &str,
) -> dn_store::Result<usize> {
    let Ok(origin) = OriginId::mcp(server_id) else {
        return Ok(0);
    };
    if !rule_for(settings, &origin).is_some_and(|r| r.purge_on_revoke) {
        return Ok(0);
    }
    dn_store::retention::revoke_and_remove(db, &origin, REMOVERS)
}

/// At start-up: every revocation recorded so far runs again (content synced in after it,
/// or left by work that was interrupted, goes too), then content past its rule's age goes.
/// Returns how many rows changed.
pub fn on_start(db: &mut dn_store::Connection, settings: &Settings) -> dn_store::Result<usize> {
    let mut changed = 0;
    for removal in dn_store::retention::recorded_revocations(db)? {
        changed += dn_store::retention::run(db, &removal, REMOVERS)?;
    }
    Ok(changed + sweep(db, settings)?)
}

/// Removes content past its rule's age (ADR-0022 §2).
pub fn sweep(db: &mut dn_store::Connection, settings: &Settings) -> dn_store::Result<usize> {
    dn_store::retention::sweep(db, |o| rule_for(settings, o), PRESENT, REMOVERS)
}

impl crate::state::AppState {
    /// [`purge_server`] on the app's database. Blocking.
    pub fn purge_server_content(&self, server_id: &str) -> IpcResult<usize> {
        let settings = self.settings()?;
        let n = purge_server(&mut *self.db()?, &settings, server_id)?;
        // The file stores, after the main transaction (its revocation is recorded).
        let mut files = 0;
        // The main database's lock is released before the file stores take theirs: an
        // add-on database's lock is never taken while the main one is held
        // (`crate::addons::db::Dbs`).
        let recorded = dn_store::retention::recorded_revocations(&*self.db()?);
        if let Ok(origin) = OriginId::mcp(server_id)
            && let Ok(Some(removal)) =
                recorded.map(|all| all.into_iter().find(|r| r.origin() == &origin))
        {
            files = run_file_removers(self, &removal);
        }
        Ok(n + files)
    }

    /// [`on_start`] on the app's database: recorded revocations run again (output a call
    /// still running at the revocation wrote afterwards goes too), then the age sweep.
    /// Blocking.
    pub fn sweep_expired(&self) -> IpcResult<usize> {
        // The main database's lock is held across the whole sweep. The activity list sits in
        // the same file but is written on the tool ledger's own connection, so without the
        // lock its delete could land between another caller's read and write on the main
        // connection, which SQLite refuses at once as busy (no timeout applies).
        let mut db = self.db()?;
        // The activity list's 90 days: aged rows go even when no new call is recorded.
        if let Some(exec) = &self.executor
            && let Err(e) = exec.sweep_activity()
        {
            tracing::warn!("could not sweep the activity list: {}", e.developer_message);
        }
        let settings = crate::settings::load(&db)?;
        let n = on_start(&mut db, &settings)?;
        drop(db);
        let mut files = 0;
        if !FILE_REMOVERS.is_empty() {
            // Read under the main lock, released before the file stores take theirs.
            let recorded = dn_store::retention::recorded_revocations(&*self.db()?)?;
            for removal in recorded {
                files += run_file_removers(self, &removal);
            }
            files += sweep_files(self, &settings);
        }
        Ok(n + files)
    }

    /// The servers whose sign-in is worth asking the service about: they sign in with OAuth,
    /// their rule removes content when access ends, and content of theirs is stored now
    /// (ADR-0022 §3). Blocking.
    fn servers_with_content_to_guard(&self) -> IpcResult<Vec<dn_tools::McpServerConfig>> {
        let settings = self.settings()?;
        let mut present: Vec<OriginId> = Vec::new();
        {
            let db = self.db()?;
            for p in PRESENT {
                present.extend(
                    p(&db)
                        .map_err(|e| crate::error::IpcError::new("store", e.to_string()))?
                        .into_iter()
                        .map(|(o, _)| o),
                );
            }
        }
        // Read under the main lock, released above before the file stores take theirs.
        for p in FILE_PRESENT {
            match p(self) {
                Ok(found) => present.extend(found.into_iter().map(|(o, _)| o)),
                Err(e) => tracing::warn!("couldn't list a file store's origins: {e}"),
            }
        }
        Ok(settings
            .mcp_servers
            .iter()
            .filter(|s| crate::mcp::oauth_id(s).is_some())
            .filter(|s| {
                OriginId::mcp(&s.id).is_ok_and(|o| {
                    present.contains(&o)
                        && rule_for(&settings, &o).is_some_and(|r| r.purge_on_revoke)
                })
            })
            .cloned()
            .collect())
    }

    /// Asks the service whether each guarded server's sign-in still stands, at most once
    /// per [`TOKEN_CHECK_EVERY`] per server (and once at start-up), without calling any
    /// tool (#713). A refusal ends access like a refused sign-in at connect does.
    pub(crate) async fn check_ruled_sign_ins(
        self: &std::sync::Arc<Self>,
        last: &mut std::collections::HashMap<String, std::time::SystemTime>,
    ) {
        let st = std::sync::Arc::clone(self);
        let servers =
            match tauri::async_runtime::spawn_blocking(move || st.servers_with_content_to_guard())
                .await
            {
                Ok(Ok(s)) => s,
                Ok(Err(e)) => {
                    tracing::warn!("sign-in check: {}", e.message);
                    return;
                }
                Err(e) => {
                    tracing::warn!("sign-in check: {e}");
                    return;
                }
            };
        last.retain(|id, _| servers.iter().any(|s| &s.id == id));
        for cfg in servers {
            if !check_due(last.get(&cfg.id).copied(), std::time::SystemTime::now()) {
                continue;
            }
            let oauth = dn_tools::OAuthManager::new(self.mcp_secret_store());
            let answer = oauth.check_token(&cfg).await;
            match answer {
                Ok(check) => {
                    if check != dn_tools::TokenCheck::Unreachable {
                        last.insert(cfg.id.clone(), std::time::SystemTime::now());
                    }
                    self.apply_token_check(&cfg, check).await;
                }
                Err(e) => tracing::warn!("sign-in check of `{}`: {e}", cfg.id),
            }
        }
    }

    /// What a [`dn_tools::TokenCheck`] changes: a refusal removes what came from the server
    /// (its revocation recorded), stops its client and says it needs signing in again.
    pub(crate) async fn apply_token_check(
        self: &std::sync::Arc<Self>,
        cfg: &dn_tools::McpServerConfig,
        check: dn_tools::TokenCheck,
    ) {
        if matches!(
            check,
            dn_tools::TokenCheck::Valid | dn_tools::TokenCheck::Unreachable
        ) {
            return;
        }
        // Only a server still saved as it was checked.
        if self.mcp_server(&cfg.id).ok().as_ref() != Some(cfg) {
            return;
        }
        let name = cfg.display_name.clone().unwrap_or_else(|| cfg.id.clone());
        if check == dn_tools::TokenCheck::NeedsSignIn {
            // Nothing says the service revoked anything (another client ID, no refresh
            // token, a changed issuer): the sign-in state shows, and nothing is removed.
            if let Some(exec) = &self.executor {
                exec.remove_server(&cfg.id).await;
            }
            self.set_mcp_status(crate::state::McpServerStatus {
                server_id: cfg.id.clone(),
                name,
                state: "needs_auth",
                message: Some("Sign in to use this server's tools.".to_owned()),
                tools: 0,
                review: 0,
                revision: 0,
            });
            return;
        }
        // The client stops first, so a call still running can't write after the removal.
        if let Some(exec) = &self.executor {
            exec.remove_server(&cfg.id).await;
        }
        let st = std::sync::Arc::clone(self);
        let id = cfg.id.clone();
        let removed =
            tauri::async_runtime::spawn_blocking(move || st.purge_server_content(&id)).await;
        let message = match removed {
            Ok(Ok(0)) => "Sign in to use this server's tools.".to_owned(),
            Ok(Ok(_)) => format!(
                "{}'s sign-in ended, so what came from it was removed. Sign in to use its tools again.",
                name
            ),
            Ok(Err(e)) => {
                tracing::warn!("could not remove content of `{}`: {}", cfg.id, e.message);
                "Sign in to use this server's tools. What came from it earlier couldn't be removed; that's tried again when the app starts."
                    .to_owned()
            }
            Err(e) => {
                tracing::warn!("could not remove content of `{}`: {e}", cfg.id);
                return;
            }
        };
        self.set_mcp_status(crate::state::McpServerStatus {
            server_id: cfg.id.clone(),
            name,
            state: "needs_auth",
            message: Some(message),
            tools: 0,
            review: 0,
            revision: 0,
        });
    }

    /// Runs [`Self::sweep_expired`] every [`SWEEP_EVERY`] while the app is open.
    pub(crate) fn start_retention_sweep(self: &std::sync::Arc<Self>) {
        let state = std::sync::Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            // The file stores weren't reachable before the app's state existed: their part
            // of the start-up removal runs now.
            let mut first = !FILE_REMOVERS.is_empty();
            let mut checked = std::collections::HashMap::new();
            loop {
                if !std::mem::take(&mut first) {
                    tokio::time::sleep(SWEEP_EVERY).await;
                }
                let Some(st) = state.upgrade() else { return };
                match tauri::async_runtime::spawn_blocking(move || st.sweep_expired()).await {
                    Ok(Ok(0)) => {}
                    Ok(Ok(n)) => tracing::info!("removed {n} expired item(s) of content"),
                    Ok(Err(e)) => tracing::warn!("expired content sweep: {}", e.message),
                    Err(e) => tracing::warn!("expired content sweep: {e}"),
                }
                let Some(st) = state.upgrade() else { return };
                st.check_ruled_sign_ins(&mut checked).await;
            }
        });
    }
}

/// The rule for content of `origin`: the one saved with its server (from its Connect
/// entry's `data_rules`). Tagged content of a tool server without a saved rule follows
/// [`ORPHAN_RULE`]: only a server with a rule tags its content, so it had one. That covers
/// a server that's gone (removed by an older build, or content synced in from a device
/// that has it) and one added again under the same id without its rule.
pub fn rule_for(settings: &Settings, origin: &OriginId) -> Option<Rule> {
    if let Some(rule) = settings
        .data_rules
        .get(origin.as_str())
        .and_then(|name| rule_named(name))
    {
        return Some(rule);
    }
    origin
        .as_str()
        .starts_with("mcp:")
        .then(|| rule_named(ORPHAN_RULE))
        .flatten()
}

/// The rule of tagged tool-server content without a saved rule: the strictest there is.
pub const ORPHAN_RULE: &str = "provider_mail";

/// Where `model` runs: in this app, on a server on this computer or the local network
/// (an endpoint `dn_providers::is_local_host` accepts), or in the cloud.
/// (ADR-0022 §4a) A server at a local address counts as local only once the person said
/// it answers by itself: one not answered, or that passes requests on, counts as cloud,
/// and so does a model Ollama runs on its cloud (a name ending in `-cloud`), wherever.
pub fn locality(settings: &Settings, model: &ModelRef) -> Locality {
    match model {
        ModelRef::Local { .. } => Locality::OnDevice,
        ModelRef::Remote {
            endpoint_id,
            model_id,
        } => {
            let Some(server) = settings
                .remote_servers
                .iter()
                .find(|s| &s.id == endpoint_id)
            else {
                return Locality::Cloud;
            };
            if runs_on_ollama_cloud(server, model_id) != OllamaCloud::No || server_is_cloud(server)
            {
                Locality::Cloud
            } else {
                Locality::LocalNetwork
            }
        }
        ModelRef::Byok { .. } => Locality::Cloud,
    }
}

/// Whether a server's model runs on Ollama's cloud.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OllamaCloud {
    No,
    /// By its name, or as Ollama's `/api/show` says (a model made from a cloud model).
    Yes,
    /// An Ollama server whose `/api/show` for it couldn't be read: counted as cloud.
    Unchecked,
}

/// ADR-0022 §4a: a model Ollama runs on its cloud counts as cloud whatever the server's
/// answer, and so does an Ollama model it couldn't check. Nothing is guessed local.
pub fn runs_on_ollama_cloud(server: &crate::settings::RemoteServer, model_id: &str) -> OllamaCloud {
    if is_ollama_cloud(model_id) {
        return OllamaCloud::Yes;
    }
    match server.model(model_id).and_then(|m| m.runs_remotely) {
        Some(true) => OllamaCloud::Yes,
        Some(false) => OllamaCloud::No,
        None if server.family == dn_providers::ServerFamily::Ollama => OllamaCloud::Unchecked,
        None => OllamaCloud::No,
    }
}

/// Whether a chat on `server` can reach a cloud: it is not at a local address, or hasn't
/// been answered as answering by itself, or lists a model Ollama runs on its cloud (or
/// couldn't check).
pub fn server_is_cloud(server: &crate::settings::RemoteServer) -> bool {
    let local_address = url::Url::parse(&server.base_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .is_some_and(|h| dn_providers::is_local_host(&h));
    !(local_address && server.forwards == Some(false))
        || server
            .models
            .iter()
            .any(|m| runs_on_ollama_cloud(server, &m.id) != OllamaCloud::No)
}

/// A model Ollama runs on its own cloud: `gpt-oss:120b-cloud`, `qwen3-coder:cloud`, in any
/// case, with spaces around or a `:latest` tag after.
pub fn is_ollama_cloud(model_id: &str) -> bool {
    let id = model_id.trim().to_ascii_lowercase();
    let id = id.strip_suffix(":latest").unwrap_or(&id);
    id.ends_with("-cloud") || id.ends_with(":cloud")
}

/// The first origin of `origins` whose content needs consent to go to a model at
/// `locality` and doesn't have it.
pub fn missing_consent(
    settings: &Settings,
    origins: &Origins,
    locality: Locality,
) -> Option<OriginId> {
    if !locality.needs_consent() {
        return None;
    }
    origins
        .iter()
        .map(|(id, _)| id)
        .find(|id| {
            rule_for(settings, id).is_some_and(|r| r.cloud_consent)
                && !settings.cloud_consent.contains(id.as_str())
        })
        .cloned()
}

/// A tool server's consent state, when its data rule asks for consent. A server without
/// its own saved rule has none to show: only a ruled server is asked (Connect saves it).
pub fn consent_view(settings: &Settings, server_id: &str) -> Option<crate::mcp::CloudConsentView> {
    let origin = format!("mcp:{server_id}");
    let ruled = settings
        .data_rules
        .get(&origin)
        .and_then(|n| dn_core::origin::rule_named(n))
        .is_some_and(|r| r.cloud_consent);
    ruled.then(|| crate::mcp::CloudConsentView {
        allowed: settings.cloud_consent.contains(&origin),
        asked: settings.cloud_consent_asked.contains(&origin),
    })
}

impl crate::state::AppState {
    /// Records the person's answer for one service: allow (or stop allowing) its content
    /// going to cloud chat models. Only a server with a consent rule can be set. Marks it
    /// asked either way. Blocking (settings).
    pub fn set_cloud_consent(
        &self,
        server_id: &str,
        allowed: bool,
    ) -> crate::error::IpcResult<crate::mcp::CloudConsentView> {
        let mut settings = self.settings()?;
        if !settings.mcp_servers.iter().any(|s| s.id == server_id) {
            return Err(crate::error::IpcError::new(
                "not_found",
                "That server no longer exists.",
            ));
        }
        if consent_view(&settings, server_id).is_none() {
            return Err(crate::error::IpcError::invalid(
                "That service's content isn't held back, so there's nothing to allow.",
            ));
        }
        let origin = format!("mcp:{server_id}");
        if allowed {
            settings.cloud_consent.insert(origin.clone());
        } else {
            settings.cloud_consent.remove(&origin);
        }
        settings.cloud_consent_asked.insert(origin);
        self.save_settings(&settings)?;
        Ok(crate::mcp::CloudConsentView {
            allowed,
            asked: true,
        })
    }
}

/// The service's name for the person: the tool server's name, or the connector's.
pub fn service_name(settings: &Settings, origin: &OriginId) -> String {
    let id = origin.as_str();
    if let Some(server) = id.strip_prefix("mcp:")
        && let Some(s) = settings.mcp_servers.iter().find(|s| s.id == server)
    {
        return s.display_name.clone().unwrap_or_else(|| s.id.clone());
    }
    match id {
        "plugin:outlook" => "Outlook".into(),
        _ => id.split_once(':').map_or(id, |(_, rest)| rest).to_owned(),
    }
}

/// What the person sees when content can't go to their cloud model.
pub fn consent_message(settings: &Settings, origin: &OriginId) -> String {
    let name = service_name(settings, origin);
    format!(
        "This chat has content from {name}. Allow {name}'s content to go to cloud models in \
         Settings › Tools › {name}, or choose a local model."
    )
}

/// The refusal for `origin`'s content, with what the chat needs to offer to allow it.
pub fn consent_error(settings: &Settings, origin: &OriginId) -> crate::error::IpcError {
    let mut e = crate::error::IpcError::new("consent_needed", consent_message(settings, origin));
    e.consent = Some(crate::error::ConsentNeeded {
        server_id: origin.as_str().strip_prefix("mcp:").map(str::to_owned),
        name: service_name(settings, origin),
    });
    e
}

/// The origins of a chat's stored content (messages not yet removed, and a generated
/// title): what a turn in it puts in front of the model.
pub fn chat_origins(
    db: &dn_store::Connection,
    conversation_id: dn_core::Id,
) -> dn_store::Result<Origins> {
    let mut all = dn_store::chat::get_conversation(db, conversation_id)?.title_origins;
    for m in dn_store::chat::list_messages(db, conversation_id)? {
        if !m.redacted {
            all = all.union(&m.origins);
        }
    }
    Ok(all)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use dn_core::origin::Stamp;

    fn tagged(id: &str) -> Origins {
        Origins::one(
            OriginId::new(id).unwrap(),
            Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        )
    }

    /// Content of a server that's gone still needs consent for a cloud model.
    #[test]
    fn content_of_a_server_thats_gone_keeps_the_strictest_rule() {
        let mut s = Settings::default();
        let gone = OriginId::new("mcp:oldmail").unwrap();
        assert_eq!(rule_for(&s, &gone), rule_named(ORPHAN_RULE));
        assert!(missing_consent(&s, &tagged("mcp:oldmail"), Locality::Cloud).is_some());
        s.mcp_servers
            .push(dn_tools::McpServerConfig::stdio("oldmail", "x", vec![]));
        assert_eq!(
            rule_for(&s, &gone),
            rule_named(ORPHAN_RULE),
            "review of #650: added again under the same id, without its rule"
        );
        assert_eq!(
            rule_for(&s, &OriginId::new("plugin:outlook").unwrap()),
            None
        );
    }

    #[test]
    fn consent_is_needed_only_for_ruled_origins_on_a_cloud_model() {
        let mut s = Settings::default();
        let gmail = tagged("mcp:gmail");
        // An add-on's own origin has no rule: nothing to ask.
        assert_eq!(
            missing_consent(&s, &tagged("plugin:notes"), Locality::Cloud),
            None
        );
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        assert_eq!(
            missing_consent(&s, &gmail, Locality::Cloud).map(|o| o.to_string()),
            Some("mcp:gmail".into())
        );
        assert_eq!(missing_consent(&s, &gmail, Locality::OnDevice), None);
        assert_eq!(missing_consent(&s, &gmail, Locality::LocalNetwork), None);
        s.cloud_consent.insert("mcp:gmail".into());
        assert_eq!(missing_consent(&s, &gmail, Locality::Cloud), None);
        assert!(consent_message(&s, &OriginId::new("mcp:gmail").unwrap()).contains("gmail"));
    }

    #[test]
    fn where_a_model_runs() {
        let mut s = Settings::default();
        let server = |id: &str, url: &str, forwards: Option<bool>| {
            let mut v = serde_json::json!({ "id": id, "name": id, "base_url": url });
            if let Some(f) = forwards {
                v["forwards"] = f.into();
            }
            serde_json::from_value(v).unwrap()
        };
        s.remote_servers
            .push(server("ollama", "http://localhost:11434/v1", Some(false)));
        s.remote_servers
            .push(server("unasked", "http://localhost:1234/v1", None));
        s.remote_servers
            .push(server("proxy", "http://llm.corp.internal/v1", Some(true)));
        s.remote_servers
            .push(server("hosted", "https://vllm.example.com/v1", Some(false)));
        let m = |r: &str| r.parse::<ModelRef>().unwrap();
        // The built-in engine, and a local server the person said answers by itself: local.
        assert_eq!(locality(&s, &m("local:qwen")), Locality::OnDevice);
        assert_eq!(
            locality(&s, &m("remote:ollama:llama")),
            Locality::LocalNetwork
        );
        // ADR-0022 §4a: Ollama's cloud models, a server not answered yet, one that passes
        // requests on, and one at an address that isn't local all count as cloud.
        for cloud in [
            "remote:ollama:gpt-oss:120b-cloud",
            "remote:ollama:qwen3-coder:cloud",
            "remote:ollama:model-cloud:latest",
            "remote:ollama:x:cloud ",
            "remote:ollama:X:CLOUD",
            "remote:ollama:a:b-cloud:latest",
            "remote:unasked:llama",
            "remote:proxy:llama",
            "remote:hosted:llama",
            "remote:gone:llama",
            "byok:openai:gpt",
        ] {
            assert_eq!(locality(&s, &m(cloud)), Locality::Cloud, "{cloud}");
        }
        // And so need consent for a ruled service's content.
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        let mail = tagged("mcp:gmail");
        assert!(missing_consent(&s, &mail, locality(&s, &m("remote:unasked:llama"))).is_some());
        assert!(missing_consent(&s, &mail, locality(&s, &m("remote:ollama:llama"))).is_none());
    }

    // ---- removal of connected services' content (ADR-0022 §3, #484)

    const MAIL: &str = "zebrafinch";

    /// `text` from `origin` in every store: a chat message and its title, a stored tool
    /// result, a ledger row, a memory, an artifact and the knowledge index.
    pub(crate) fn seed_everywhere(db: &dn_store::Connection, origin: &OriginId, text: &str) {
        tagged_message(db, origin, text);
        let conv = dn_store::chat::create_conversation(db, "y").unwrap();
        // Like the crates' sentinels: generation 0, at time 0.
        let tag = Origins::one(
            origin.clone(),
            Stamp {
                generation: 0,
                first_at_ms: 0,
            },
        );
        dn_tools::results::seed_sentinel_for_tests(db, conv.id, origin, text).unwrap();
        let cap = format!("mcp.{}.search", origin.as_str().trim_start_matches("mcp:"));
        let key = format!("{cap}|conv:{}|field:id={text}", conv.id);
        dn_tools::ledger::claim(
            db,
            &key,
            &cap,
            &format!("conv:{}", conv.id),
            &serde_json::json!({ "q": text }),
        )
        .unwrap();
        dn_tools::ledger::succeed(db, &key, &serde_json::json!(text)).unwrap();
        // Tagged by hand: a claim refuses generation 0 once anything is revoked, and this
        // row stands for one written before (or synced in after) a revocation.
        db.execute(
            "UPDATE tool_ledger_runs SET origins = ?2 WHERE idempotency_key = ?1",
            rusqlite::params![key, tag.to_json()],
        )
        .unwrap();
        dn_memory::seed_sentinel_for_tests(db, origin, text).unwrap();
        dn_jobs::held::hold_tagged(
            db,
            &dn_jobs::held::HoldRequest {
                job: dn_jobs::JobKey::new(dn_plugin_api::PluginId::new("brief").unwrap(), "daily"),
                run: dn_core::Id::new(),
                tool: "plugin.brief.send_mail".into(),
                arguments: serde_json::json!({ "body": text }),
                summary: format!("Send {text}"),
            },
            &tag,
            None,
            0,
        )
        .unwrap();
        dn_addons::store::add_receipt(
            db,
            &dn_plugin_api::PluginId::new("brief").unwrap(),
            dn_core::Id::new(),
            &"local:test.gguf".parse().unwrap(),
            &format!("Brief: {text}"),
            &tag,
        )
        .unwrap();
        dn_artifacts::store::seed_sentinel_for_tests(db, conv.id, origin, text).unwrap();
        // Its seam records a citation under a fixed id: once per database.
        let cited: i64 = db
            .query_row("SELECT count(*) FROM knowledge_sources", [], |r| r.get(0))
            .unwrap();
        if cited == 0 {
            dn_knowledge::seed_sentinel_for_tests(db, &format!("src-{}", conv.id), origin, text)
                .unwrap();
        }
    }

    /// Every table with `text` anywhere in a row.
    pub(crate) fn tables_holding(db: &dn_store::Connection, text: &str) -> Vec<String> {
        let tables: Vec<String> = db
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut found = Vec::new();
        for t in tables {
            let mut st = db.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
            let cols = st.column_count();
            let mut rows = st.query([]).unwrap();
            'rows: while let Some(row) = rows.next().unwrap() {
                for i in 0..cols {
                    let hit = match row.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => {
                            String::from_utf8_lossy(b).contains(text)
                        }
                        _ => false,
                    };
                    if hit {
                        found.push(t.clone());
                        break 'rows;
                    }
                }
            }
        }
        found
    }

    fn ruled(st: &crate::state::AppState, server: &str) {
        let mut s = st.settings().unwrap();
        s.data_rules
            .insert(format!("mcp:{server}"), "provider_mail".into());
        st.save_settings(&s).unwrap();
    }

    fn app() -> std::sync::Arc<crate::state::AppState> {
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        std::sync::Arc::new(crate::state::AppState::new(
            conn,
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        ))
    }

    fn server(st: &std::sync::Arc<crate::state::AppState>, id: &str) {
        let input = crate::mcp::ServerInput {
            id: id.into(),
            name: None,
            transport: crate::mcp::TransportInput::StreamableHttp {
                url: format!("https://{id}.example.test/mcp"),
                headers: vec![],
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
                auth_hosts: vec![],
            },
        };
        st.save_mcp_server(&input, None).unwrap();
    }

    /// A receipt written from a ruled service's content goes with that content: when access
    /// ends, and when the add-on's grant is taken away. An untainted one stays.
    #[test]
    fn a_tagged_receipt_goes_with_its_origin_and_an_untainted_one_stays() {
        let mut db = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let gmail = OriginId::mcp("gmail").unwrap();
        let tag = Origins::one(
            gmail.clone(),
            Stamp {
                generation: 0,
                first_at_ms: 0,
            },
        );
        let brief = dn_plugin_api::PluginId::new("brief").unwrap();
        let model: ModelRef = "local:test.gguf".parse().unwrap();
        let add = |db: &dn_store::Connection, origins: &Origins| {
            let id = dn_core::Id::new();
            dn_addons::store::add_receipt(db, &brief, id, &model, "Ann: invoice", origins).unwrap();
            id
        };
        let kept = |db: &dn_store::Connection, id| {
            dn_addons::store::receipt(db, &brief, id).unwrap().is_some()
        };
        let tagged = add(&db, &tag);
        let plain = add(&db, &Origins::new());
        assert!(
            dn_addons::store::receipts_origins_present(&db)
                .unwrap()
                .iter()
                .any(|(o, _)| *o == gmail),
            "the age sweep sees it"
        );

        dn_store::retention::revoke_and_remove(&mut db, &gmail, REMOVERS).unwrap();
        assert!(!kept(&db, tagged), "access ended: the answer goes");
        assert!(kept(&db, plain), "an untainted receipt stays");

        // The grant taken away: only its add-on's receipts of that origin go.
        let calendar = OriginId::mcp("calendar").unwrap();
        let cal = Origins::one(
            calendar.clone(),
            Stamp {
                generation: 0,
                first_at_ms: 0,
            },
        );
        let tagged = add(&db, &cal);
        dn_addons::store::remove_plugin_receipts(&db, &brief, &calendar).unwrap();
        assert!(!kept(&db, tagged));
        assert!(kept(&db, plain));
    }

    #[test]
    fn removing_a_ruled_server_removes_its_content_from_every_store() {
        let st = app();
        server(&st, "gmail");
        server(&st, "notes");
        ruled(&st, "gmail");
        {
            let db = st.db().unwrap();
            seed_everywhere(&db, &OriginId::mcp("gmail").unwrap(), MAIL);
            assert!(
                tables_holding(&db, MAIL).len() >= 6,
                "{:?}",
                tables_holding(&db, MAIL)
            );
        }
        st.remove_mcp_server_for_undo("gmail").unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
        // The rule went with the server; Undo brings the server back, not the content.
        st.restore_mcp_server_config("gmail").unwrap();
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
        assert_eq!(
            st.settings()
                .unwrap()
                .data_rules
                .get("mcp:gmail")
                .map(String::as_str),
            Some("provider_mail"),
            "Undo restores the rule"
        );
        // Content stored after the removal (a later generation) is kept when the
        // removal runs again at start-up.
        let settings = st.settings().unwrap();
        let mut db = st.db().unwrap();
        tagged_message(&db, &OriginId::mcp("gmail").unwrap(), "afterwards");
        on_start(&mut db, &settings).unwrap();
        assert_eq!(
            tables_holding(&db, "afterwards"),
            vec!["store_messages".to_owned()]
        );
    }

    #[test]
    fn signing_out_removes_tagged_content_and_keeps_the_rest() {
        let st = app();
        server(&st, "gmail");
        server(&st, "notes");
        ruled(&st, "gmail");
        {
            let db = st.db().unwrap();
            seed_everywhere(&db, &OriginId::mcp("gmail").unwrap(), MAIL);
            // A server without a rule never tags its results: its content is untagged.
            let conv = dn_store::chat::create_conversation(&db, "n").unwrap();
            dn_store::chat::add_message(
                &db,
                conv.id,
                dn_store::chat::NewMessage::user_text("notetext from my notes"),
            )
            .unwrap();
            // Left tagged by "notes" under a rule it no longer has (added again under the
            // same id): it still goes when access ends (review of #650).
            tagged_message(&db, &OriginId::mcp("notes").unwrap(), "leftover");
        }
        st.sign_out_mcp_server("notes").unwrap();
        st.sign_out_mcp_server("gmail").unwrap();
        let db = st.db().unwrap();
        assert_eq!(tables_holding(&db, MAIL), Vec::<String>::new());
        assert_eq!(tables_holding(&db, "leftover"), Vec::<String>::new());
        assert_eq!(
            tables_holding(&db, "notetext"),
            vec!["store_messages".to_owned()]
        );
    }

    /// Security review: moving a ruled server to another address ends the access its
    /// content was read with (its sign-in goes too); renaming it doesn't.
    #[test]
    fn moving_a_ruled_server_removes_its_content_and_renaming_it_keeps_it() {
        let st = app();
        server(&st, "gmail");
        ruled(&st, "gmail");
        tagged_message(&st.db().unwrap(), &OriginId::mcp("gmail").unwrap(), MAIL);
        let edit = |name: Option<&str>, host: &str| crate::mcp::ServerInput {
            id: "gmail".into(),
            name: name.map(str::to_owned),
            transport: crate::mcp::TransportInput::StreamableHttp {
                url: format!("https://{host}/mcp"),
                headers: vec![],
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
                auth_hosts: vec![],
            },
        };
        st.set_cloud_consent("gmail", true).unwrap();
        st.save_mcp_server(&edit(Some("Mail"), "gmail.example.test"), Some("gmail"))
            .unwrap();
        assert!(
            st.settings().unwrap().cloud_consent.contains("mcp:gmail"),
            "a rename keeps the answer"
        );
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            vec!["store_messages".to_owned()]
        );
        st.save_mcp_server(&edit(Some("Mail"), "elsewhere.example.test"), Some("gmail"))
            .unwrap();
        let after = st.settings().unwrap();
        assert!(!after.cloud_consent.contains("mcp:gmail"));
        assert!(!after.cloud_consent_asked.contains("mcp:gmail"));
        let view = consent_view(&after, "gmail").unwrap();
        assert!(!view.allowed && !view.asked, "Connect asks again");
        assert_eq!(
            missing_consent(&after, &tagged("mcp:gmail"), Locality::Cloud).map(|o| o.to_string()),
            Some("mcp:gmail".to_owned()),
            "and chat refuses"
        );
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
    }

    /// The sign-in check is due when never done, 24 hours or more ago by the wall clock (a
    /// sleeping computer counts), or when the clock went backwards.
    #[test]
    fn the_sign_in_check_is_due_by_wall_clock() {
        use std::time::{Duration, SystemTime};
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000_000);
        let ago = |s: u64| Some(now - Duration::from_secs(s));
        assert!(check_due(None, now));
        assert!(!check_due(ago(60), now));
        assert!(!check_due(ago(24 * 3600 - 1), now));
        assert!(check_due(ago(24 * 3600), now));
        assert!(check_due(ago(3 * 24 * 3600), now));
        assert!(check_due(Some(now + Duration::from_secs(5)), now));
    }

    /// #713: only a ruled OAuth server with content stored is asked about; one refused by the
    /// service loses its content with no tool called, and one that couldn't be asked, or was
    /// accepted, keeps it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_check_removes_content_and_other_answers_change_nothing() {
        let st = app();
        server(&st, "gmail");
        server(&st, "other");
        ruled(&st, "gmail");
        // Nothing stored yet: nothing to guard.
        assert!(st.servers_with_content_to_guard().unwrap().is_empty());
        seed_everywhere(&st.db().unwrap(), &OriginId::mcp("gmail").unwrap(), MAIL);
        let guarded = st.servers_with_content_to_guard().unwrap();
        assert_eq!(
            guarded.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            ["gmail"]
        );
        let cfg = guarded[0].clone();

        for kept in [
            dn_tools::TokenCheck::Valid,
            dn_tools::TokenCheck::Unreachable,
            // Another client ID, no refresh token, a changed issuer: no revocation.
            dn_tools::TokenCheck::NeedsSignIn,
        ] {
            st.apply_token_check(&cfg, kept).await;
            assert_ne!(
                tables_holding(&st.db().unwrap(), MAIL),
                Vec::<String>::new()
            );
        }

        st.apply_token_check(&cfg, dn_tools::TokenCheck::Refused)
            .await;
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
        let status = &st.mcp_statuses()["gmail"];
        assert_eq!(status.state, "needs_auth");
        assert!(
            status
                .message
                .as_deref()
                .unwrap_or("")
                .contains("sign-in ended"),
            "{:?}",
            status.message
        );
        // The revocation is recorded: nothing left to guard.
        assert!(st.servers_with_content_to_guard().unwrap().is_empty());
    }

    /// A ruled server whose sign-in is gone or refused at connect (needs_auth) loses its
    /// content: the service's access ended.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_ruled_server_that_needs_sign_in_again_loses_its_content() {
        let mut st = crate::state::AppState::new(
            dn_store::open_in_memory(&crate::state::migration_sets()).unwrap(),
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        );
        let ledger = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let (gate, _rx) = dn_tools::ApprovalGate::new(4);
        let exec = std::sync::Arc::new(dn_tools::Executor::new(
            std::sync::Arc::new(gate),
            std::sync::Arc::new(std::sync::Mutex::new(ledger)),
        ));
        st.executor = Some(std::sync::Arc::clone(&exec));
        let st = std::sync::Arc::new(st);
        server(&st, "gmail");
        ruled(&st, "gmail");
        seed_everywhere(&st.db().unwrap(), &OriginId::mcp("gmail").unwrap(), MAIL);
        let cfg = st.mcp_server("gmail").unwrap();
        let epoch = st.mcp_epoch_now();
        st.connect_mcp_server(&exec, cfg, epoch).await;
        let status = &st.mcp_statuses()["gmail"];
        assert_eq!(status.state, "needs_auth");
        assert!(
            status
                .message
                .as_deref()
                .unwrap_or("")
                .contains("sign-in ended, so what came from it was removed"),
            "{:?}",
            status.message
        );
        assert_eq!(
            tables_holding(&st.db().unwrap(), MAIL),
            Vec::<String>::new()
        );
    }

    /// At start-up, a revocation recorded earlier runs again (content synced in after it),
    /// and content past its rule's age goes, also of a server that's gone (its rule went
    /// with it) or one here without its saved rule.
    #[test]
    fn start_up_repeats_revocations_and_removes_expired_content() {
        let dir = std::env::temp_dir().join(format!("dn-app-retention-{}", dn_core::Id::new()));
        let path = dir.join("db.sqlite3");
        {
            let mut c = dn_store::open(&path, &crate::state::migration_sets()).unwrap();
            let mut s = Settings::default();
            s.data_rules
                .insert("mcp:gmail".into(), "provider_mail".into());
            s.data_rules
                .insert("mcp:calendar".into(), "provider_mail".into());
            s.mcp_servers.push(dn_tools::McpServerConfig::stdio(
                "notes",
                "notes-server",
                vec![],
            ));
            crate::settings::save(&c, &s).unwrap();
            let gmail = OriginId::mcp("gmail").unwrap();
            dn_store::retention::revoke_and_remove(&mut c, &gmail, REMOVERS).unwrap();
            // Arrived after the revocation, from before it (generation 0, as from a sync).
            seed_everywhere(&c, &gmail, MAIL);
            // Old content of a ruled origin that was never revoked (seeded at time 0), and
            // of a server here without a saved rule (added again under the same id).
            seed_everywhere(&c, &OriginId::mcp("calendar").unwrap(), "meetingtext");
            seed_everywhere(&c, &OriginId::mcp("notes").unwrap(), "notetext");
            // A server that's gone, with no rule left: content synced in from elsewhere.
            seed_everywhere(&c, &OriginId::mcp("oldmail").unwrap(), "orphantext");
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let st = crate::state::AppState::open_for_tests(&path).unwrap();
            let db = st.db().unwrap();
            // The revoked origin's reply was stamped at its current generation: kept.
            assert_eq!(tables_holding(&db, MAIL), vec!["store_messages".to_owned()]);
            // Calendar's content stamped at time 0 is gone; its reply and memory, stamped
            // now, are kept.
            let kept = tables_holding(&db, "meetingtext");
            assert!(kept.contains(&"store_messages".to_owned()), "{kept:?}");
            assert!(
                kept.iter()
                    .all(|t| t == "store_messages" || t.starts_with("memory_")),
                "{kept:?}"
            );
            for text in ["notetext", "orphantext"] {
                let left = tables_holding(&db, text);
                assert!(
                    left.iter()
                        .all(|t| t == "store_messages" || t.starts_with("memory_")),
                    "{text}: only what was stamped now is left: {left:?}"
                );
            }
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A chat reply with `text`, stamped as content of `origin` stored now.
    fn tagged_message(db: &dn_store::Connection, origin: &OriginId, text: &str) {
        let conv = dn_store::chat::create_conversation(db, "x").unwrap();
        let tag = Origins::one(
            origin.clone(),
            dn_store::retention::stamp(db, origin).unwrap(),
        );
        let a = dn_store::chat::add_message(
            db,
            conv.id,
            dn_store::chat::NewMessage::assistant_placeholder(None),
        )
        .unwrap();
        dn_store::chat::finish_message_with_origins(
            db,
            a.id,
            dn_store::chat::MessageOutcome {
                content: vec![dn_core::chat::ContentPart::Text {
                    text: format!("{text} in a reply"),
                }],
                tool_calls: vec![],
                status: dn_store::chat::MessageStatus::Complete,
                finish_reason: None,
                error: None,
                web_citations: vec![],
                search_suggestions: None,
            },
            &tag,
        )
        .unwrap();
    }

    /// #478: only a server with a consent rule can be asked about; the answer is kept and
    /// marks it asked either way; the refusal names the server so the chat can offer it.
    #[test]
    fn the_person_can_allow_and_withdraw_a_services_content_for_cloud_models() {
        let st = app();
        server(&st, "gmail");
        server(&st, "plain");
        ruled(&st, "gmail");
        let shown = |id: &str| {
            st.mcp_servers_view()
                .unwrap()
                .servers
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
                .cloud_consent
        };
        assert_eq!(shown("plain"), None, "no rule, nothing to ask");
        assert_eq!(
            st.set_cloud_consent("plain", true).unwrap_err().code,
            "invalid_input"
        );
        assert_eq!(
            st.set_cloud_consent("gone", true).unwrap_err().code,
            "not_found"
        );
        use crate::mcp::CloudConsentView as V;
        assert_eq!(
            shown("gmail"),
            Some(V {
                allowed: false,
                asked: false
            })
        );

        let settings = st.settings().unwrap();
        let e = consent_error(&settings, &OriginId::new("mcp:gmail").unwrap());
        assert_eq!(e.code, "consent_needed");
        assert_eq!(
            e.consent.as_ref().unwrap().server_id.as_deref(),
            Some("gmail")
        );

        assert_eq!(
            st.set_cloud_consent("gmail", false).unwrap(),
            V {
                allowed: false,
                asked: true
            }
        );
        assert_eq!(
            shown("gmail"),
            Some(V {
                allowed: false,
                asked: true
            }),
            "Not now: asked, not allowed"
        );
        assert_eq!(
            st.set_cloud_consent("gmail", true).unwrap(),
            V {
                allowed: true,
                asked: true
            }
        );
        let settings = st.settings().unwrap();
        assert!(missing_consent(&settings, &tagged("mcp:gmail"), Locality::Cloud).is_none());
        st.set_cloud_consent("gmail", false).unwrap();
        let settings = st.settings().unwrap();
        assert!(missing_consent(&settings, &tagged("mcp:gmail"), Locality::Cloud).is_some());
    }

    /// ADR-0022 §4, the backstop: a request on a cloud model that holds content needing
    /// consent isn't sent, whether it came with the run (a result, the chat's content) or
    /// in the summary; a local model, or consent, lets it through.
    #[test]
    fn the_backstop_refuses_a_cloud_request_holding_content_without_consent() {
        use dn_core::chat::ChatModel;
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Count(AtomicUsize);
        impl ChatModel for Count {
            fn chat(&self, _: dn_core::chat::ChatRequest) -> dn_core::chat::EventStream {
                self.0.fetch_add(1, Ordering::SeqCst);
                Box::pin(Refused(None))
            }
        }
        let st = app();
        server(&st, "gmail");
        ruled(&st, "gmail");
        let gmail = tagged("mcp:gmail");
        let inner = std::sync::Arc::new(Count(AtomicUsize::new(0)));
        let read = std::sync::Arc::new(std::sync::Mutex::new(Origins::new()));
        let guard = |locality, also: Origins| ConsentGuard {
            inner: inner.clone(),
            state: std::sync::Arc::clone(&st),
            locality,
            read: std::sync::Arc::clone(&read),
            also,
        };
        let sent = || inner.0.load(Ordering::SeqCst);
        let req = crate::fake::test_support::request("hi");

        // Only the summary holds Gmail: refused on a cloud model, nothing sent.
        let g = guard(Locality::Cloud, gmail.clone());
        assert!(g.refusal().unwrap().contains("gmail"));
        let _ = g.chat(req.clone());
        assert_eq!(sent(), 0);
        // #369: the model's own search changes nothing: the query would go out too.
        let mut searching = req.clone();
        searching.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 5 });
        let _ = g.chat(searching);
        assert_eq!(sent(), 0);
        // The same on this computer: sent.
        let _ = guard(Locality::OnDevice, gmail.clone()).chat(req.clone());
        assert_eq!(sent(), 1);
        // A result this run read: refused too.
        *read.lock().unwrap() = gmail.clone();
        let _ = guard(Locality::Cloud, Origins::new()).chat(req.clone());
        assert_eq!(sent(), 1);
        // With Gmail's consent: sent.
        let mut s = st.settings().unwrap();
        s.cloud_consent.insert("mcp:gmail".into());
        st.save_settings(&s).unwrap();
        let _ = guard(Locality::Cloud, gmail).chat(req);
        assert_eq!(sent(), 2);
    }
}
