//! The app's side of the add-on boundary: the `HostBackend` an add-on's `Host` reaches, and
//! the bridge that lets the executor run an add-on's tool (ADR-0013 §2, §4).
//!
//! `dn_plugin_api::Host` has already checked the handle, the access and the permission
//! before any method here runs. This side applies what only the app can see: which chats
//! are in scope, the executor's approval gate and tier checks, holding a job's calls for
//! the person, and the ownership of keychain ids.
//!
//! Services this version doesn't offer add-ons yet fail with a clear message naming the
//! service (`not_offered`); each has a follow-up issue listed in the PR that added this.

use super::{Addons, not_offered, store};
use crate::state::AppState;
pub use dn_addons::guarded;
use dn_addons::runtime::{self as rt, AddonRuntime};
use dn_core::chat::{Role as CoreRole, ToolCall};
use dn_core::origin::Origins;
use dn_plugin_api::{
    BoxFuture, Caller, ChatMessage, ChatScope, ConversationSummary, Embedding, ErrorKind, Grants,
    GrantsHandle, Host, HostBackend, HttpRequest, HttpResponse, Id, JobUsage, KnowledgeHit,
    MemoryItem, ModelPrompt, ModelSlot, NewMemory, Origin, PluginError, PluginManifest, Role, Row,
    SqlValue, ToolHandler, ToolInput, ToolResult,
};
use dn_tools::error::{ToolError, ToolErrorKind};
use dn_tools::{CallContext, JobCall, McpCallOutput, PluginCall};
use std::sync::{Arc, Weak};

/// The `HostBackend` of one add-on run: a tool call, a job run or a deletion. A new one is
/// made for each run.
pub struct AppBackend {
    state: Weak<AppState>,
    /// What the host has handed this run that came from a connected service (ADR-0022
    /// Amendment A): everything the run writes through the host carries it.
    taint: std::sync::Mutex<Origins>,
    /// The run's chat holds third-party text the person attached (ADR-0033 §3.5): a tool this
    /// add-on calls from here is tainted too.
    tainted: std::sync::atomic::AtomicBool,
}

impl AppBackend {
    pub fn new(state: &Arc<AppState>) -> Arc<Self> {
        Arc::new(Self {
            state: Arc::downgrade(state),
            taint: Default::default(),
            tainted: Default::default(),
        })
    }

    /// The context of a tool this add-on calls from here: it starts with what this run read
    /// (ADR-0022 Amendment A) and is tainted if the run's chat is (ADR-0033 §3.5).
    pub(crate) fn nested_context(&self, caller: &Caller, job: Option<String>) -> CallContext {
        CallContext::for_plugin(
            caller.run,
            PluginCall {
                plugin_id: caller.plugin_id.to_string(),
                name: caller.plugin_name.clone(),
                max_tier: caller.max_tool_tier,
                job: job.map(|id| JobCall {
                    name: id.clone(),
                    id,
                    auto_tools: Vec::new(),
                }),
            },
            caller.allowed_tools.clone(),
        )
        .with_origins(self.taint())
        .with_tainted(self.tainted())
    }

    /// Marks the run as called from a tainted chat.
    pub(crate) fn set_tainted(&self, tainted: bool) {
        self.tainted
            .store(tainted, std::sync::atomic::Ordering::Relaxed);
    }

    fn tainted(&self) -> bool {
        self.tainted.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// What this run has read from connected services so far.
    pub fn taint(&self) -> Origins {
        self.taint.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// `e` as the add-on and the person see it: in a run holding a ruled service's content
    /// its message may quote that content, and an error carries no origins.
    pub(crate) fn masked(&self, caller: &Caller, e: PluginError) -> PluginError {
        if self.taint().is_empty() {
            return e;
        }
        PluginError::new(e.kind, format!("{} reported an error.", caller.plugin_name))
    }

    pub(crate) fn add_taint(&self, origins: &Origins) {
        if origins.is_empty() {
            return;
        }
        let mut t = self.taint.lock().unwrap_or_else(|p| p.into_inner());
        *t = t.union(origins);
    }

    /// Refuses a write to a store that can't keep an origin (settings, secrets, memory) once
    /// the run has read a ruled service's content: it would keep that content past its rules.
    fn refuse_if_tainted(&self, caller: &Caller, what: &str) -> Result<(), PluginError> {
        let taint = self.taint();
        if taint.is_empty() {
            return Ok(());
        }
        AddonRuntime::refuse_if_tainted(&*self.app()?, caller, &taint, what)
    }

    fn app(&self) -> Result<Arc<AppState>, PluginError> {
        self.state
            .upgrade()
            .ok_or_else(|| PluginError::unavailable("Almend is closing"))
    }

    /// Runs `f` on the database for the caller's add-on, which is always the caller's: an
    /// add-on only reaches its own memory (ADR-0013 §5).
    fn memory<T>(
        &self,
        caller: &Caller,
        f: impl FnOnce(&rusqlite::Connection, &str) -> Result<T, PluginError>,
    ) -> Result<T, PluginError> {
        let app = self.app()?;
        let db = app.db().map_err(|e| PluginError::unavailable(e.message))?;
        f(&db, caller.plugin_id.as_str())
    }

    fn db<T, E: std::fmt::Display>(
        &self,
        f: impl FnOnce(&rusqlite::Connection) -> Result<T, E>,
    ) -> Result<T, PluginError> {
        let app = self.app()?;
        let db = app.db().map_err(|e| PluginError::unavailable(e.message))?;
        f(&db).map_err(|e| PluginError::failed(format!("the local database failed: {e}")))
    }
}

fn ready<'a, T: Send + 'a>(v: T) -> BoxFuture<'a, T> {
    Box::pin(std::future::ready(v))
}

fn in_scope(c: &dn_store::chat::Conversation, scope: &ChatScope) -> bool {
    // An incognito chat is never an add-on's, whatever its consent covers (#346).
    if c.incognito {
        return false;
    }
    match scope {
        ChatScope::All => true,
        ChatScope::Projects(p) => c.project_id.is_some_and(|id| p.contains(&id)),
        _ => false,
    }
}

/// The first ruled origin of `origins` that `plugin` has no grant for.
pub(crate) fn missing_grant(
    db: &rusqlite::Connection,
    settings: &crate::settings::Settings,
    plugin: &dn_plugin_api::PluginId,
    origins: &Origins,
) -> Option<dn_core::origin::OriginId> {
    origins
        .iter()
        .map(|(o, _)| o)
        .find(|o| {
            crate::origins::rule_for(settings, o).is_some()
                && !store::has_origin_grant(db, plugin, o).unwrap_or(false)
        })
        .cloned()
}

/// What an add-on sees instead of stored content from a connected service with a data rule
/// that it has no grant for (ADR-0022 Amendment A). The row keeps its place; `None` when
/// every ruled origin of `origins` is granted to `plugin`, and the add-on may read it.
fn left_out(
    db: &rusqlite::Connection,
    settings: &crate::settings::Settings,
    plugin: &dn_plugin_api::PluginId,
    origins: &Origins,
) -> Option<String> {
    origins
        .iter()
        .map(|(o, _)| o)
        .find(|o| {
            crate::origins::rule_for(settings, o).is_some()
                && !store::has_origin_grant(db, plugin, o).unwrap_or(false)
        })
        .map(|o| {
            format!(
                "[Left out: this came from {}, which this add-on may not read.]",
                crate::origins::service_name(settings, o)
            )
        })
}

impl HostBackend for AppBackend {
    fn list_conversations<'a>(
        &'a self,
        caller: &'a Caller,
        scope: &'a ChatScope,
    ) -> BoxFuture<'a, Result<Vec<ConversationSummary>, PluginError>> {
        let r = self.db(|db| {
            let v = dn_store::chat::list_conversations(db).map_err(|e| e.to_string())?;
            let settings = crate::settings::load(db).map_err(|e| e.to_string())?;
            Ok::<_, String>(
                v.into_iter()
                    .filter(|c| in_scope(c, scope))
                    .map(|c| {
                        let title =
                            match left_out(db, &settings, &caller.plugin_id, &c.title_origins) {
                                Some(marker) => marker,
                                None => {
                                    self.add_taint(&c.title_origins);
                                    c.title
                                }
                            };
                        ConversationSummary::new(c.id, c.project_id, title, c.updated_at)
                    })
                    .collect(),
            )
        });
        ready(r)
    }

    fn read_messages<'a>(
        &'a self,
        caller: &'a Caller,
        scope: &'a ChatScope,
        conversation: Id,
    ) -> BoxFuture<'a, Result<Vec<ChatMessage>, PluginError>> {
        let r = self
            .db(|db| {
                let c = dn_store::chat::list_conversations(db)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .find(|c| c.id == conversation);
                let Some(_) = c.filter(|c| in_scope(c, scope)) else {
                    return Ok::<_, String>(None);
                };
                let msgs =
                    dn_store::chat::list_messages(db, conversation).map_err(|e| e.to_string())?;
                let settings = crate::settings::load(db).map_err(|e| e.to_string())?;
                Ok(Some(
                    msgs.into_iter()
                        .filter_map(|m| {
                            let role = match m.role {
                                CoreRole::User => Role::User,
                                CoreRole::Assistant => Role::Assistant,
                                _ => return None,
                            };
                            let text = match left_out(db, &settings, &caller.plugin_id, &m.origins)
                            {
                                Some(marker) => marker,
                                None => {
                                    self.add_taint(&m.origins);
                                    m.text()
                                }
                            };
                            Some(ChatMessage::new(m.id, role, text, m.created_at))
                        })
                        .collect::<Vec<_>>(),
                ))
            })
            .and_then(|m| {
                m.ok_or_else(|| PluginError::not_allowed("That chat isn't one the add-on may read"))
            });
        ready(r)
    }

    fn memory_list<'a>(
        &'a self,
        caller: &'a Caller,
    ) -> BoxFuture<'a, Result<Vec<MemoryItem>, PluginError>> {
        ready(self.memory(caller, |db, addon| {
            let settings =
                crate::settings::load(db).map_err(|e| PluginError::failed(e.to_string()))?;
            dn_memory::addon_list(db, addon)
                .map_err(memory_err)?
                .into_iter()
                // One made from a service it may no longer read isn't handed back (it goes
                // when the grant does; this covers a removal that hasn't run yet).
                .filter(|(it, _)| {
                    missing_grant(db, &settings, &caller.plugin_id, &it.origins).is_none()
                })
                .map(|(it, chats)| {
                    self.add_taint(&it.origins);
                    Ok(MemoryItem::new(
                        parse_id(&it.id)?,
                        it.text,
                        chats.iter().filter_map(|c| parse_id(c).ok()).collect(),
                        it.created_at / 1000,
                        it.updated_at / 1000,
                    ))
                })
                .collect()
        }))
    }

    fn memory_add<'a>(
        &'a self,
        caller: &'a Caller,
        chats: Option<&'a ChatScope>,
        item: NewMemory,
    ) -> BoxFuture<'a, Result<Id, PluginError>> {
        ready(self.memory(caller, |db, addon| {
            // Under the lock of the write: a grant taken away meanwhile can't slip between.
            let taint = self.taint();
            if !taint.is_empty() {
                let settings = crate::settings::load(db)
                    .map_err(|e| PluginError::failed(e.to_string()))?;
                if let Some(o) = missing_grant(db, &settings, &caller.plugin_id, &taint) {
                    return Err(PluginError::not_allowed(format!(
                        "{} may no longer read {}, so this wasn't saved",
                        caller.plugin_name,
                        crate::origins::service_name(&settings, &o)
                    )));
                }
            }
            // Only chats the add-on may read, and that still exist, can be sources.
            if !item.sources.is_empty() {
                let Some(scope) = chats else {
                    return Err(PluginError::new(
                        ErrorKind::PermissionDenied,
                        format!("{} can't name chats without `chats.read`", caller.plugin_name),
                    ));
                };
                for c in &item.sources {
                    let ok = matches!(dn_store::chat::get_conversation(db, *c), Ok(conv) if in_scope(&conv, scope));
                    if !ok {
                        return Err(PluginError::new(
                            ErrorKind::NotAllowed,
                            format!("Chat {c} isn't one {} may read", caller.plugin_name),
                        ));
                    }
                }
            }
            // Tagged with the add-on's own origin (ADR-0022): revoking or removing the
            // add-on removes what it remembered.
            let origin = dn_core::origin::OriginId::plugin(addon)
                .map_err(|e| PluginError::failed(e.to_string()))?;
            let stamp = dn_store::retention::stamp(db, &origin)
                .map_err(|e| PluginError::failed(e.to_string()))?;
            let chats: Vec<String> = item.sources.iter().map(Id::to_string).collect();
            let it = dn_memory::addon_add(
                db,
                addon,
                &item.text,
                &chats,
                // And what the run read: the memory goes with that content too.
                Origins::one(origin, stamp).union(&taint),
            )
            .map_err(memory_err)?;
            parse_id(&it.id)
        }))
    }

    fn memory_update<'a>(
        &'a self,
        caller: &'a Caller,
        id: Id,
        text: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        // An edit can't take on the run's origins: a new memory can.
        if let Err(e) = self.refuse_if_tainted(caller, "this change to a memory; add a new one") {
            return ready(Err(e));
        }
        ready(self.memory(caller, |db, addon| {
            dn_memory::addon_update(db, addon, &id.to_string(), &text).map_err(memory_err)?;
            Ok(())
        }))
    }

    fn memory_delete<'a>(
        &'a self,
        caller: &'a Caller,
        id: Id,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(self.memory(caller, |db, addon| {
            dn_memory::addon_delete(db, addon, &id.to_string()).map_err(memory_err)?;
            Ok(())
        }))
    }

    fn memory_clear<'a>(&'a self, caller: &'a Caller) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(self.memory(caller, |db, addon| {
            dn_memory::delete_addon(db, addon).map_err(memory_err)?;
            Ok(())
        }))
    }

    fn knowledge_search<'a>(
        &'a self,
        caller: &'a Caller,
        _projects: &'a [Id],
        _query: String,
        _limit: u32,
    ) -> BoxFuture<'a, Result<Vec<KnowledgeHit>, PluginError>> {
        ready(Err(not_offered(caller, "project search")))
    }

    fn run_model<'a>(
        &'a self,
        caller: &'a Caller,
        slot: ModelSlot,
        prompt: ModelPrompt,
    ) -> BoxFuture<'a, Result<String, PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            super::model::run(app, caller.clone(), slot, prompt, self.taint()).await
        })
    }

    fn run_model_with_receipt<'a>(
        &'a self,
        caller: &'a Caller,
        slot: ModelSlot,
        prompt: ModelPrompt,
    ) -> BoxFuture<'a, Result<(String, dn_plugin_api::ReceiptId), PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            super::model::run_with_receipt(app, caller.clone(), slot, prompt, self.taint()).await
        })
    }

    fn view_changed<'a>(
        &'a self,
        caller: &'a Caller,
        view: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            super::Addons::view_changed(&app, &caller.plugin_id, &view)
        })
    }

    fn model_is_local<'a>(
        &'a self,
        caller: &'a Caller,
        slot: ModelSlot,
    ) -> BoxFuture<'a, Result<bool, PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            let caller = caller.clone();
            tauri::async_runtime::spawn_blocking(move || {
                super::model::is_local(&app, &caller, slot)
            })
            .await
            .map_err(|e| PluginError::failed(e.to_string()))?
        })
    }

    fn embed_texts<'a>(
        &'a self,
        caller: &'a Caller,
        texts: Vec<String>,
    ) -> BoxFuture<'a, Result<Embedding, PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            super::model::embed(app, caller.clone(), texts).await
        })
    }

    fn job_usage<'a>(
        &'a self,
        caller: &'a Caller,
        days: u32,
    ) -> BoxFuture<'a, Result<Vec<JobUsage>, PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            // The add-on is the caller's, never an argument: it only sees its own usage.
            let plugin = caller.plugin_id.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let db = app.db().map_err(|e| PluginError::unavailable(e.message))?;
                let usage = app
                    .addons
                    .jobs
                    .usage_of(&db, &plugin, days)
                    .ok_or_else(|| PluginError::unavailable("background jobs aren't running yet"))?
                    .map_err(|e| PluginError::failed(format!("the local database failed: {e}")))?;
                Ok(usage
                    .into_iter()
                    .map(|u| JobUsage::new(u.job_id, u.day, u.tokens, u.runs))
                    .collect())
            })
            .await
            .map_err(|e| PluginError::failed(e.to_string()))?
        })
    }

    fn call_tool<'a>(
        &'a self,
        caller: &'a Caller,
        capability_id: String,
        arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<ToolResult, PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            let exec = app
                .executor
                .clone()
                .ok_or_else(|| PluginError::unavailable("Tools aren't available"))?;
            // A connected service's content reaches an add-on only with its grant for that
            // service (ADR-0022 Amendment A).
            let origin = exec.origin_for(&capability_id);
            if let Some(origin) = &origin {
                let granted =
                    self.db(|db| store::has_origin_grant(db, &caller.plugin_id, origin))?;
                if !granted {
                    return Err(PluginError::not_allowed(format!(
                        "{} can't use {capability_id}: you haven't allowed it to read {}",
                        caller.plugin_name,
                        app.settings()
                            .map(|s| crate::origins::service_name(&s, origin))
                            .unwrap_or_else(|_| origin.to_string()),
                    )));
                }
            }
            let job = match &caller.origin {
                Origin::Job { job_id } => Some(job_id.clone()),
                _ => None,
            };
            // A job's call needs a person, unless the person set that tool to run without
            // asking for this add-on (not offered yet, so every call is held). A call above
            // the job's tier is refused, never held (ADR-0013 §9.1).
            if let Some(job_id) = &job {
                let tier = exec.call_tier(&capability_id).ok_or_else(|| {
                    PluginError::not_allowed(format!("No tool `{capability_id}`"))
                })?;
                if tier > caller.max_tool_tier {
                    return Err(PluginError::new(
                        ErrorKind::TierLimit,
                        format!(
                            "{} can't use this tool from this job: it changes more than the \
                             job may",
                            caller.plugin_name
                        ),
                    ));
                }
                super::jobs::hold_tool(
                    &app,
                    caller,
                    job_id,
                    &capability_id,
                    &arguments,
                    &self.taint(),
                )?;
                return Err(PluginError::new(
                    ErrorKind::Held,
                    "This call waits for your answer in Settings › Add-ons before it runs",
                ));
            }
            let ctx = self.nested_context(caller, job);
            let call = ToolCall {
                id: Id::new().to_string(),
                name: capability_id,
                arguments,
            };
            // Stamped when the call starts: a revocation while it runs refuses its result.
            let stamped = match &origin {
                Some(o) => {
                    let s = self.db(|db| dn_store::retention::stamp(db, o))?;
                    Origins::one(o.clone(), s)
                }
                None => Origins::new(),
            };
            match exec.execute(&ctx, &call).await {
                Ok(out) => {
                    if !stamped.is_empty() {
                        self.db(|db| dn_store::retention::check_writable(db, &stamped))
                            .map_err(|_| {
                                PluginError::not_allowed(
                                    "Access to this service ended while the tool ran",
                                )
                            })?;
                    }
                    // What another add-on's tool returns may hold a ruled service's content:
                    // this add-on needs its own grant for each (ADR-0022 Amendment A).
                    if !out.output.origins.is_empty() {
                        let settings = app
                            .settings()
                            .map_err(|e| PluginError::unavailable(e.message))?;
                        for (o, _) in out.output.origins.iter() {
                            if crate::origins::rule_for(&settings, o).is_none() {
                                continue;
                            }
                            let granted =
                                self.db(|db| store::has_origin_grant(db, &caller.plugin_id, o))?;
                            if !granted {
                                return Err(PluginError::not_allowed(format!(
                                    "{} can't read what this tool returned: it holds content \
                                     from {}, which you haven't allowed it to read",
                                    caller.plugin_name,
                                    crate::origins::service_name(&settings, o)
                                )));
                            }
                        }
                    }
                    self.add_taint(&stamped);
                    self.add_taint(&out.output.origins);
                    Ok(tool_result(&out.output).with_origins(&self.taint()))
                }
                Err(dn_core::CoreError::Cancelled) => {
                    Err(PluginError::cancelled("The tool call was stopped"))
                }
                Err(e) => Err(PluginError::failed(e.to_string())),
            }
        })
    }

    fn notify<'a>(
        &'a self,
        caller: &'a Caller,
        _title: String,
        _body: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(Err(not_offered(caller, "notifications")))
    }

    fn setting_get<'a>(
        &'a self,
        caller: &'a Caller,
        key: String,
    ) -> BoxFuture<'a, Result<Option<serde_json::Value>, PluginError>> {
        ready(
            self.app()
                .and_then(|app| rt::setting_get(&*app, caller, &key)),
        )
    }

    fn setting_set<'a>(
        &'a self,
        caller: &'a Caller,
        key: String,
        value: serde_json::Value,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(
            self.app()
                .and_then(|app| rt::setting_set(&*app, caller, &self.taint(), &key, &value)),
        )
    }

    fn setting_remove<'a>(
        &'a self,
        caller: &'a Caller,
        key: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(
            self.app()
                .and_then(|app| rt::setting_remove(&*app, caller, &key)),
        )
    }

    fn secret_get<'a>(
        &'a self,
        caller: &'a Caller,
        name: String,
    ) -> BoxFuture<'a, Result<Option<String>, PluginError>> {
        ready(
            self.app()
                .and_then(|app| rt::secret_get(&*app, caller, &name)),
        )
    }

    fn secret_set<'a>(
        &'a self,
        caller: &'a Caller,
        name: String,
        value: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(
            self.app()
                .and_then(|app| rt::secret_set(&*app, caller, &self.taint(), &name, value)),
        )
    }

    fn secret_delete<'a>(
        &'a self,
        caller: &'a Caller,
        name: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(
            self.app()
                .and_then(|app| rt::secret_delete(&*app, caller, &name)),
        )
    }

    fn http<'a>(
        &'a self,
        caller: &'a Caller,
        _request: HttpRequest,
    ) -> BoxFuture<'a, Result<HttpResponse, PluginError>> {
        ready(Err(not_offered(caller, "the internet")))
    }

    fn hold_http<'a>(
        &'a self,
        caller: &'a Caller,
        _request: HttpRequest,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(Err(not_offered(caller, "the internet")))
    }

    fn held_list<'a>(
        &'a self,
        caller: &'a Caller,
    ) -> BoxFuture<'a, Result<Vec<dn_plugin_api::HeldCall>, PluginError>> {
        let r = self.app().and_then(|app| {
            let calls = super::jobs::held_of_addon(&app, &caller.plugin_id)?;
            let settings = app
                .settings()
                .map_err(|e| PluginError::unavailable(e.message))?;
            let db = app.db().map_err(|e| PluginError::unavailable(e.message))?;
            Ok(calls
                .into_iter()
                // One holding a service it may no longer read isn't handed back.
                .filter(|(_, o)| missing_grant(&db, &settings, &caller.plugin_id, o).is_none())
                .map(|(c, o)| {
                    // Its arguments hold what the run that queued it read.
                    self.add_taint(&o);
                    c
                })
                .collect())
        });
        ready(r)
    }

    fn held_withdraw<'a>(
        &'a self,
        caller: &'a Caller,
        id: Id,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        let r = self
            .app()
            .and_then(|app| super::jobs::withdraw_held(&app, &caller.plugin_id, id));
        ready(r)
    }

    fn held_replace<'a>(
        &'a self,
        caller: &'a Caller,
        id: Id,
        arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<dn_plugin_api::HeldCall, PluginError>> {
        let r = self
            .app()
            .and_then(|app| super::jobs::replace_held(&app, caller, id, arguments, &self.taint()));
        ready(r)
    }

    fn file_read<'a>(
        &'a self,
        caller: &'a Caller,
        _path: String,
    ) -> BoxFuture<'a, Result<Vec<u8>, PluginError>> {
        ready(Err(not_offered(caller, "files")))
    }

    fn file_write<'a>(
        &'a self,
        caller: &'a Caller,
        _path: String,
        _bytes: Vec<u8>,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(Err(not_offered(caller, "files")))
    }

    fn file_list<'a>(
        &'a self,
        caller: &'a Caller,
        _folder: String,
    ) -> BoxFuture<'a, Result<Vec<String>, PluginError>> {
        // Nothing can have been written: a deletion finds no files.
        if caller.origin == Origin::Deletion {
            return ready(Ok(Vec::new()));
        }
        ready(Err(not_offered(caller, "files")))
    }

    fn file_delete<'a>(
        &'a self,
        caller: &'a Caller,
        _path: String,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        ready(Err(not_offered(caller, "files")))
    }

    fn db_execute<'a>(
        &'a self,
        caller: &'a Caller,
        sql: String,
        params: Vec<SqlValue>,
    ) -> BoxFuture<'a, Result<u64, PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            let taint = self.taint();
            let c = caller.clone();
            let (out, read) = tauri::async_runtime::spawn_blocking(move || {
                // A write keeps what this run read: it needs every grant still, and none of
                // its services revoked (ADR-0022 Amendment A). Checked under the database's
                // lock, so a grant taken away meanwhile has its removal run after this write.
                let allowed = || write_allowed(&app, &c, &taint);
                super::db::execute(&app, &c, &sql, &params, &taint, allowed)
            })
            .await
            .map_err(|e| PluginError::failed(e.to_string()))?;
            // What the statement read is this run's now, whether it worked or not.
            self.add_taint(&read);
            out.map_err(|e| self.masked(caller, e))
        })
    }

    fn db_query<'a>(
        &'a self,
        caller: &'a Caller,
        sql: String,
        params: Vec<SqlValue>,
    ) -> BoxFuture<'a, Result<Vec<Row>, PluginError>> {
        Box::pin(async move {
            let app = self.app()?;
            let c = caller.clone();
            let (out, read, granted) = tauri::async_runtime::spawn_blocking(move || {
                let (out, read) = super::db::query(&app, &c, &sql, &params);
                let granted = read_allowed(&app, &c, &read);
                (out, read, granted)
            })
            .await
            .map_err(|e| PluginError::failed(e.to_string()))?;
            // Rows from a service the add-on may no longer read aren't handed over, even if
            // its database still holds some (a removal still pending).
            granted?;
            self.add_taint(&read);
            out.map_err(|e| self.masked(caller, e))
        })
    }
}

/// Whether `caller` may read content from every ruled service in `read` (it has the grant).
/// Blocking.
fn read_allowed(app: &AppState, caller: &Caller, read: &Origins) -> Result<(), PluginError> {
    if read.is_empty() {
        return Ok(());
    }
    let settings = app
        .settings()
        .map_err(|e| PluginError::unavailable(e.message))?;
    let db = app.db().map_err(|e| PluginError::unavailable(e.message))?;
    match missing_grant(&db, &settings, &caller.plugin_id, read) {
        Some(o) => Err(PluginError::not_allowed(format!(
            "{} may no longer read {}",
            caller.plugin_name,
            crate::origins::service_name(&settings, &o)
        ))),
        None => Ok(()),
    }
}

/// Whether `caller`'s run, holding `taint`, may write: every ruled service it read is still
/// granted, and none was revoked meanwhile. Blocking.
pub(super) fn write_allowed(
    app: &AppState,
    caller: &Caller,
    taint: &Origins,
) -> Result<(), PluginError> {
    if taint.is_empty() {
        return Ok(());
    }
    let settings = app
        .settings()
        .map_err(|e| PluginError::unavailable(e.message))?;
    let db = app.db().map_err(|e| PluginError::unavailable(e.message))?;
    if let Some(o) = missing_grant(&db, &settings, &caller.plugin_id, taint) {
        return Err(PluginError::not_allowed(format!(
            "{} may no longer read {}, so this wasn't saved",
            caller.plugin_name,
            crate::origins::service_name(&settings, &o)
        )));
    }
    dn_store::retention::check_writable(&db, taint).map_err(|_| {
        PluginError::not_allowed(format!(
            "{} can't save this: access to a service it read ended",
            caller.plugin_name
        ))
    })
}

/// MCP-shaped output → what the add-on sees.
fn tool_result(out: &McpCallOutput) -> ToolResult {
    let mut r = if out.is_error {
        ToolResult::error(out.text())
    } else {
        ToolResult::text(out.text())
    };
    if let Some(s) = &out.structured_content {
        r = r.with_structured(s.clone());
    }
    r
}

/// What the add-on returned → the executor's output. `taint` is what the host handed the
/// run: the output carries it whatever the add-on declared, and what it declared too (it
/// can add to its tag, never take from it).
fn mcp_output(r: ToolResult, taint: &Origins) -> McpCallOutput {
    McpCallOutput {
        content: serde_json::json!([{ "type": "text", "text": r.text }]),
        structured_content: r.structured,
        is_error: r.is_error,
        origins: taint.union(&r.origins),
    }
}

/// A `Host` for `delete_all` or `forget_conversation`: a fresh handle (the add-on's own was
/// closed first) that can only read and delete its own data.
pub fn deletion_host(state: &Arc<AppState>, manifest: &PluginManifest) -> Host {
    Host::new(
        AppBackend::new(state),
        GrantsHandle::new(Grants::none()),
        Caller::for_deletion(manifest, Id::new()),
    )
}

/// Runs one add-on tool for the executor: builds the add-on's `Host` for this call (the
/// tool's current tier, the run's allowlists) and calls its handler.
pub struct ToolBridge {
    state: Weak<AppState>,
    manifest: PluginManifest,
    capability_id: String,
    /// The tier the add-on declared (at least its floor). The handler's access follows this,
    /// never the person's override: raising a tool's tier makes it ask more, and must not
    /// give its handler more access.
    declared: dn_plugin_api::RiskTier,
    handler: Arc<dyn ToolHandler>,
    grants: GrantsHandle,
}

impl ToolBridge {
    pub fn new(
        state: &Arc<AppState>,
        manifest: PluginManifest,
        capability_id: String,
        declared: dn_plugin_api::RiskTier,
        handler: Arc<dyn ToolHandler>,
        grants: GrantsHandle,
    ) -> Self {
        Self {
            state: Arc::downgrade(state),
            manifest,
            capability_id,
            declared,
            handler,
            grants,
        }
    }
}

impl dn_tools::InProcessTool for ToolBridge {
    fn call<'a>(
        &'a self,
        ctx: &'a CallContext,
        arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        Box::pin(async move {
            let id = &self.capability_id;
            let state = self
                .state
                .upgrade()
                .ok_or_else(|| ToolError::new(id, ToolErrorKind::Unavailable, "closing"))?;
            // A second guard behind taking its tools out of the executor: a turned-off
            // add-on's tool doesn't run.
            let on = store::state(
                &*state
                    .db()
                    .map_err(|e| ToolError::new(id, ToolErrorKind::Unavailable, e.message))?,
                &self.manifest.id,
            )
            .map(|s| s.enabled)
            .map_err(|e| ToolError::new(id, ToolErrorKind::Unavailable, e.to_string()))?;
            if !on {
                return Err(ToolError::new(
                    id,
                    ToolErrorKind::Unavailable,
                    format!("{} is turned off in Settings › Add-ons", self.manifest.name),
                ));
            }
            let caller = Caller::for_tool(
                &self.manifest,
                id.clone(),
                self.declared,
                ctx.run_id,
                ctx.allowed_tools.clone(),
            );
            // Called from a run that read a ruled service's content (a chat's, another
            // add-on's, a held call's): its arguments may hold it, so this add-on needs its
            // own grant for it (ADR-0022 Amendment A), and its run starts with it.
            if !ctx.origins.is_empty() {
                let settings = state
                    .settings()
                    .map_err(|e| ToolError::new(id, ToolErrorKind::Unavailable, e.message))?;
                let db = state
                    .db()
                    .map_err(|e| ToolError::new(id, ToolErrorKind::Unavailable, e.message))?;
                for (o, _) in ctx.origins.iter() {
                    if crate::origins::rule_for(&settings, o).is_none() {
                        continue;
                    }
                    if !store::has_origin_grant(&db, &self.manifest.id, o).unwrap_or(false) {
                        let service = crate::origins::service_name(&settings, o);
                        let why = format!(
                            "{} can't be used here: this chat has content from {service}, \
                             which you haven't allowed {} to read.",
                            self.manifest.name, self.manifest.name
                        );
                        return Err(ToolError::new(
                            id,
                            ToolErrorKind::Blocked,
                            format!("the run holds {o}, which this add-on may not read"),
                        )
                        .with_person_message(why.clone())
                        .with_model_message(why));
                    }
                }
            }
            let backend = AppBackend::new(&state);
            backend.add_taint(&ctx.origins);
            backend.set_tainted(ctx.tainted);
            let host = Host::new(
                Arc::clone(&backend) as Arc<dyn HostBackend>,
                self.grants.clone(),
                caller,
            );
            let cancel = dn_plugin_api::CancelToken::new();
            let _cancel_on_drop = CancelOnDrop(cancel.clone());
            let input = ToolInput::new(arguments, cancel);
            match guarded(self.handler.call(&host, input)).await {
                Some(Ok(r)) => Ok(mcp_output(r, &backend.taint())),
                // The message may quote what the run read: a tagged run's isn't passed on
                // (an error carries no origins).
                Some(Err(_)) if !backend.taint().is_empty() => Err(ToolError::new(
                    id,
                    ToolErrorKind::ToolFailed,
                    "the handler failed in a run that holds a connected service's content",
                )
                .with_model_message(format!("{} reported an error.", self.manifest.name))),
                Some(Err(e)) => Err(ToolError::new(id, ToolErrorKind::ToolFailed, &e.message)
                    .with_model_message(e.message)),
                None => {
                    state.addons.stop_after_panic(&self.manifest.id);
                    Err(
                        ToolError::new(id, ToolErrorKind::ToolFailed, "the handler panicked")
                            .with_model_message(format!(
                                "{} stopped after an error and is off until Almend restarts.",
                                self.manifest.name
                            )),
                    )
                }
            }
        })
    }
}

/// Cancels the handler's token when the executor stops waiting (the person stopped the run).
struct CancelOnDrop(dn_plugin_api::CancelToken);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Addons {
    /// A `Host` for one run of `job` (used by [`super::jobs`]), limited to the tier the job
    /// declared (`None`: declared without one, ADR-0013 §9.1, #300).
    pub(crate) fn job_host(
        state: &Arc<AppState>,
        manifest: &PluginManifest,
        grants: GrantsHandle,
        job_id: &str,
        tier: Option<dn_core::capability::RiskTier>,
        run: Id,
    ) -> (Host, Arc<AppBackend>) {
        let backend = AppBackend::new(state);
        let host = Host::new(
            Arc::clone(&backend) as Arc<dyn HostBackend>,
            grants,
            Caller::for_job_at(manifest, job_id, run, tier),
        );
        (host, backend)
    }
}

fn parse_id(s: &str) -> Result<Id, PluginError> {
    serde_json::from_value(serde_json::Value::String(s.to_owned()))
        .map_err(|_| PluginError::failed(format!("a stored id `{s}` is damaged")))
}

fn memory_err(e: dn_memory::MemoryError) -> PluginError {
    use dn_memory::MemoryError as M;
    match e {
        M::Off => PluginError::unavailable("Memory is off, so nothing is remembered"),
        M::NotFound(_) => PluginError::new(
            ErrorKind::NotAllowed,
            "That isn't one of this add-on's memories",
        ),
        M::Invalid(m) => PluginError::invalid(m),
        M::OriginRemoved => PluginError::new(
            ErrorKind::NotAllowed,
            "This add-on's data was removed, so it can't be remembered again",
        ),
        other => PluginError::failed(format!("the local database failed: {other}")),
    }
}

impl AddonRuntime for AppState {
    fn db(&self) -> Result<dn_addons::runtime::Db<'_>, PluginError> {
        let g = AppState::db(self).map_err(|e| PluginError::unavailable(e.message))?;
        Ok(Box::new(g))
    }

    fn secrets(&self) -> Result<Arc<dyn dn_secrets::SecretStore>, PluginError> {
        Ok(self.keys.store.clone())
    }

    fn refuse_if_tainted(
        &self,
        caller: &Caller,
        taint: &Origins,
        what: &str,
    ) -> Result<(), PluginError> {
        if taint.is_empty() {
            return Ok(());
        }
        let settings = self
            .settings()
            .map_err(|e| PluginError::unavailable(e.message))?;
        match taint
            .iter()
            .map(|(o, _)| o)
            .find(|o| crate::origins::rule_for(&settings, o).is_some())
        {
            Some(o) => Err(PluginError::holds_ruled_content(format!(
                "{} can't save {what}: this run holds content from {}",
                caller.plugin_name,
                crate::origins::service_name(&settings, o)
            ))),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn an_incognito_chat_is_never_in_an_add_ons_scope() {
        let c = dn_store::open_in_memory(&[]).unwrap();
        let p = dn_store::project::create_project(&c, "Trips").unwrap();
        let normal = dn_store::chat::create_conversation_with(&c, "a", Some(p.id), false).unwrap();
        let secret = dn_store::chat::create_conversation_with(&c, "b", Some(p.id), true).unwrap();
        for scope in [ChatScope::All, ChatScope::Projects(vec![p.id])] {
            assert!(in_scope(&normal, &scope));
            assert!(!in_scope(&secret, &scope), "{scope:?}");
        }
    }
}
