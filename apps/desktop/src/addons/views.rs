//! Add-on views in the app (ADR-0013 §9.3 and §10, #534).
//!
//! - **Render:** a view's handler runs with a `read`-tier `Host` ([`Caller::for_view`]), and
//!   the document it returns is checked ([`ViewDocument::validate`]) against the add-on's own
//!   tools, views and settings before anything is drawn. A document that fails isn't drawn.
//! - **What the UI gets** is a [`Drawn`] tree: plain text only, model text with its model
//!   resolved from the receipt, and each host verb with the host's own label and whether it
//!   can be used here. Model text is drawn under the model's badge only when the receipt is
//!   this add-on's, every line's text is part of that run's answer, and no other block of the
//!   document used the receipt; anything else becomes "the model that wrote it isn't known",
//!   never text under a badge it didn't earn.
//! - **Press:** a verb is accepted only if it is in the document last drawn for that view,
//!   the add-on is still running and turned on, and the verb is checked again against what
//!   it registers now; it only names one of the host's own screens for the UI to open. A
//!   drawn document is forgotten when a later render fails and when the add-on is turned off
//!   or its data deleted.
//! - **Redraw:** `Host::views().changed` is coalesced to one notice every
//!   [`CHANGED_MIN_INTERVAL_SECS`] per view.

use super::{Addons, lock, store};
use crate::state::AppState;
use dn_core::Id;
use dn_core::origin::Origins;
use dn_plugin_api::view::{CHANGED_MIN_INTERVAL_SECS, Known};
use dn_plugin_api::{
    Action, Block, Caller, Completeness, Host, HostVerb, LoadingSize, ModelSlot, Placement,
    PluginError, PluginId, Tone, ViewDocument,
};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The longest a view's handler may take.
pub const RENDER_TIMEOUT: Duration = Duration::from_secs(60);

/// One view, for the sidebar or Settings.
#[derive(Clone, Debug, Serialize)]
pub struct ViewSummary {
    pub addon: String,
    pub addon_name: String,
    pub view: String,
    pub title: String,
    pub placement: Placement,
}

/// A view as the UI draws it.
#[derive(Clone, Debug, Serialize)]
pub struct RenderedView {
    pub title: String,
    pub blocks: Vec<Drawn>,
}

/// A block as the UI draws it: the add-on's document with the host's parts filled in.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Drawn {
    Heading {
        text: String,
    },
    Text {
        text: String,
    },
    Notice {
        tone: Tone,
        text: String,
        actions: Vec<DrawnAction>,
    },
    KeyValue {
        entries: Vec<(String, String)>,
    },
    Items {
        items: Vec<DrawnItem>,
    },
    Draft {
        fields: Vec<(String, String)>,
        body: String,
        previous_body: Option<String>,
    },
    Empty {
        title: String,
        text: Option<String>,
    },
    Section {
        title: String,
        subtitle: Option<String>,
        blocks: Vec<Drawn>,
    },
    /// Model text with the model that wrote it (a model ref, `local:<id>` etc.), for the
    /// model badge. The note under it is the host's.
    ModelText {
        model: String,
        local: bool,
        source: String,
        complete: bool,
        lines: Vec<(String, String)>,
    },
    /// Model text whose receipt isn't this add-on's or isn't kept: "Couldn't show this part:
    /// the model that wrote it isn't known."
    ModelUnknown,
    Loading {
        label: String,
        /// 1 to 6 lines, or `None` for a whole section.
        lines: Option<u8>,
    },
    /// "Update Almend to see this part".
    Unsupported,
}

/// An item as the UI draws it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DrawnItem {
    pub title: String,
    pub subtitle: Option<String>,
    pub reason: Option<String>,
    pub badges: Vec<String>,
    pub actions: Vec<DrawnAction>,
}

/// A button as the UI draws it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DrawnAction {
    /// A host verb, with the host's label. `available: false` draws no button but "Can't open
    /// this here" in its place.
    Verb {
        verb: HostVerb,
        label: String,
        available: bool,
    },
    /// Opens another of the add-on's views.
    View { view: String, label: String },
    /// One of the add-on's tools: this version can't run it from a view yet, so it draws
    /// "Can't run this here yet" in its place.
    Tool { label: String },
    /// A verb this version doesn't know: "Update Almend to use this".
    Unsupported,
}

/// Where a pressed verb takes the person (the UI opens it).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "open", rename_all = "snake_case")]
pub enum VerbTarget {
    /// Settings › Models, at `slot`'s choice.
    ModelChoice { slot: ModelSlot },
    /// Settings › Add-ons › `addon`, at the field `key`.
    AddonSetting { addon: String, key: String },
    /// A mail thread's web address; the UI opens it through the link confirmation.
    Link { url: String },
}

/// Views' redraw state: who listens, and when each view last told it.
#[derive(Default)]
pub(crate) struct ViewState {
    listener: Option<Arc<dyn Fn(String, String) + Send + Sync>>,
    last: HashMap<(String, String), Instant>,
    pending: std::collections::HashSet<(String, String)>,
    /// Each view's last drawn document, and what its run read from connected services.
    drawn: HashMap<(String, String), (ViewDocument, Origins)>,
    /// Counts [`Addons::forget_drawn`], so a render that was running meanwhile isn't kept.
    forgotten: u64,
}

fn label(verb: &HostVerb) -> String {
    match verb {
        HostVerb::OpenMailThread { .. } => "Open".into(),
        HostVerb::ChooseModel { .. } => "Choose a model".into(),
        HostVerb::OpenAddonSetting { label, .. } => label.clone(),
        _ => String::new(),
    }
}

/// Whether the host can carry out `verb` for this add-on here, beyond its form (which
/// [`ViewDocument::validate`] checked). The reason goes to the log only. For a mail thread,
/// the address it opens. Blocking (the database).
fn verb_check(
    state: &AppState,
    addon: &PluginId,
    taint: &Origins,
    verb: &HostVerb,
) -> Result<Option<String>, &'static str> {
    match verb {
        HostVerb::OpenMailThread { server, thread } => {
            mail_thread_address(state, addon, taint, server, thread).map(Some)
        }
        HostVerb::ChooseModel { .. } | HostVerb::OpenAddonSetting { .. } => Ok(None),
        _ => Err("unknown verb"),
    }
}

/// Whether every ruled origin a run read is `server`'s own (`mcp:<server>`).
fn leaves_only_to_own_server(
    settings: &crate::settings::Settings,
    taint: &Origins,
    server: &str,
) -> bool {
    let own = format!("mcp:{server}");
    taint
        .iter()
        .all(|(o, _)| o.as_str() == own || crate::origins::rule_for(settings, o).is_none())
}

/// Whether a manifest's `tools.call` list names a tool of `server` (`mcp.<server>.…`), exactly
/// or by prefix. A pattern wider than the server (`mcp.*`) doesn't: an add-on lists what it
/// calls.
fn lists_tool_of(patterns: &[String], server: &str) -> bool {
    let prefix = format!("mcp.{server}.");
    patterns
        .iter()
        .any(|t| t.strip_suffix('*').unwrap_or(t).starts_with(&prefix))
}

/// The web address of `thread` on `server`, if the add-on is on, may call that server and the
/// server's Connect entry has a thread address template (ADR-0013 §10.4, §10.9 item 3).
fn mail_thread_address(
    state: &AppState,
    addon: &PluginId,
    taint: &Origins,
    server: &str,
    thread: &str,
) -> Result<String, &'static str> {
    let (manifest, _, _) = state
        .addons
        .loaded()
        .into_iter()
        .find(|(m, _, _)| &m.id == addon)
        .ok_or("the add-on isn't running")?;
    let may_call = {
        let db = state.db().map_err(|_| "no database")?;
        store::state(&db, addon).map_err(|_| "no add-on state")?
    }
    .allowed
    .contains(&dn_plugin_api::Permission::ToolsCall);
    let lists_server = manifest.permissions.iter().any(|r| match r {
        dn_plugin_api::PermissionRequest::ToolsCall { tools } => lists_tool_of(tools, server),
        _ => false,
    });
    if !may_call || !lists_server {
        return Err("the add-on may not call this server");
    }
    let settings = state.settings().map_err(|_| "no settings")?;
    // A thread id is up to 256 characters the add-on chooses. A run that read a ruled
    // service's content must not be able to send it out to another vendor in one: it opens
    // a thread only on the service whose content it read.
    if !leaves_only_to_own_server(&settings, taint, server) {
        return Err("the view's run read another service's content");
    }
    let cfg = settings
        .mcp_servers
        .into_iter()
        .find(|c| c.id == server)
        .ok_or("no such tool server")?;
    let cat = crate::connect::load().map_err(|_| "no Connect catalogue")?;
    crate::connect::thread_address(&cat, &cfg, thread)
        .ok_or("no thread address template for this server")
}

fn draw_action(
    a: &Action,
    plugin: &str,
    ok: &dyn Fn(&HostVerb) -> Result<(), &'static str>,
) -> DrawnAction {
    match a {
        Action::Verb { verb } => {
            if matches!(verb, HostVerb::Unsupported) {
                return DrawnAction::Unsupported;
            }
            let available = match ok(verb) {
                Ok(()) => true,
                Err(why) => {
                    tracing::info!(addon = plugin, "a view's button isn't drawn: {why}");
                    false
                }
            };
            DrawnAction::Verb {
                verb: verb.clone(),
                label: label(verb),
                available,
            }
        }
        Action::View { view, label } => DrawnAction::View {
            view: view.clone(),
            label: label.clone(),
        },
        Action::Tool { label, .. } => DrawnAction::Tool {
            label: label.clone(),
        },
        _ => DrawnAction::Unsupported,
    }
}

/// A kept receipt of this add-on: the model and the answer it wrote.
type Receipt = (String, String);

/// The document → what the UI draws. `receipt_of` resolves a receipt of this add-on; `used`
/// holds the receipts already drawn, so each is drawn under its badge once per document.
fn draw(
    blocks: &[Block],
    plugin: &str,
    ok: &dyn Fn(&HostVerb) -> Result<(), &'static str>,
    receipt_of: &dyn Fn(Id) -> Option<Receipt>,
    used: &mut std::collections::HashSet<Id>,
) -> Vec<Drawn> {
    blocks
        .iter()
        .map(|b| match b {
            Block::Heading { text } => Drawn::Heading { text: text.clone() },
            Block::Text { text } => Drawn::Text { text: text.clone() },
            Block::Notice {
                tone,
                text,
                actions,
            } => Drawn::Notice {
                tone: *tone,
                text: text.clone(),
                actions: actions.iter().map(|a| draw_action(a, plugin, ok)).collect(),
            },
            Block::KeyValue { entries } => Drawn::KeyValue {
                entries: entries
                    .iter()
                    .map(|e| (e.key.clone(), e.value.clone()))
                    .collect(),
            },
            Block::Items { items } => Drawn::Items {
                items: items
                    .iter()
                    .map(|i| DrawnItem {
                        title: i.title.clone(),
                        subtitle: i.subtitle.clone(),
                        reason: i.reason.clone(),
                        badges: i.badges.clone(),
                        actions: i
                            .actions
                            .iter()
                            .map(|a| draw_action(a, plugin, ok))
                            .collect(),
                    })
                    .collect(),
            },
            Block::Draft {
                fields,
                body,
                previous_body,
            } => Drawn::Draft {
                fields: fields
                    .iter()
                    .map(|e| (e.key.clone(), e.value.clone()))
                    .collect(),
                body: body.clone(),
                previous_body: previous_body.clone(),
            },
            Block::Empty { title, text } => Drawn::Empty {
                title: title.clone(),
                text: text.clone(),
            },
            Block::Section {
                title,
                subtitle,
                blocks,
            } => Drawn::Section {
                title: title.clone(),
                subtitle: subtitle.clone(),
                blocks: draw(blocks, plugin, ok, receipt_of, used),
            },
            Block::ModelText {
                receipt,
                source,
                completeness,
                lines,
            } => match receipt_of(receipt.0) {
                Some((model, answer))
                    if used.insert(receipt.0)
                        && dn_plugin_api::view::lines_from_answer(
                            &answer,
                            lines.iter().map(|l| l.text.as_str()),
                        ) =>
                {
                    Drawn::ModelText {
                        local: model.starts_with("local:"),
                        model,
                        source: source.clone(),
                        complete: *completeness == Completeness::Complete,
                        lines: lines
                            .iter()
                            .map(|l| (l.label.clone(), l.text.clone()))
                            .collect(),
                    }
                }
                _ => {
                    tracing::info!(
                        addon = plugin,
                        "model text isn't drawn under a badge: unknown, reused or not its answer"
                    );
                    Drawn::ModelUnknown
                }
            },
            Block::Loading { label, size } => Drawn::Loading {
                label: label.clone(),
                lines: match size {
                    LoadingSize::Lines(n) => Some(*n),
                    _ => None,
                },
            },
            _ => Drawn::Unsupported,
        })
        .collect()
}

/// The verbs a document holds, sections and items included.
fn verbs_in(blocks: &[Block]) -> Vec<HostVerb> {
    let mut out = Vec::new();
    for b in blocks {
        let actions: Vec<&Action> = match b {
            Block::Notice { actions, .. } => actions.iter().collect(),
            Block::Items { items } => items.iter().flat_map(|i| i.actions.iter()).collect(),
            Block::Section { blocks, .. } => {
                out.extend(verbs_in(blocks));
                Vec::new()
            }
            _ => Vec::new(),
        };
        for a in actions {
            if let Action::Verb { verb } = a {
                out.push(verb.clone());
            }
        }
    }
    out
}

/// Whether the person has the add-on turned on ("Use ‹add-on›"). Blocking.
fn enabled(state: &AppState, plugin: &PluginId) -> bool {
    state
        .db()
        .ok()
        .and_then(|db| store::state(&db, plugin).ok())
        .is_some_and(|s| s.enabled)
}

impl Addons {
    /// Forgets the documents drawn for `plugin`'s views, or for every add-on's.
    pub(crate) fn forget_drawn(&self, plugin: Option<&str>) {
        let mut st = lock(&self.views);
        st.forgotten += 1;
        st.drawn
            .retain(|(addon, _), _| plugin.is_some_and(|p| p != addon));
    }

    /// The views of the add-ons that are running and turned on.
    pub fn views(&self, state: &AppState) -> Vec<ViewSummary> {
        // Not under the entries lock: elsewhere the database is locked first.
        let ids: Vec<PluginId> = lock(&self.entries)
            .iter()
            .map(|e| e.manifest.id.clone())
            .collect();
        let on: Vec<PluginId> = ids.into_iter().filter(|id| enabled(state, id)).collect();
        lock(&self.entries)
            .iter()
            .filter(|e| e.loaded() && on.contains(&e.manifest.id))
            .flat_map(|e| {
                e.registrations
                    .iter()
                    .flat_map(|r| r.views.iter())
                    .map(|v| ViewSummary {
                        addon: e.manifest.id.to_string(),
                        addon_name: e.manifest.name.clone(),
                        view: v.decl.id.clone(),
                        title: v.decl.title.clone(),
                        placement: v.decl.placement,
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn has_view(&self, plugin: &PluginId, view: &str) -> bool {
        lock(&self.entries).iter().any(|e| {
            e.loaded()
                && e.manifest.id == *plugin
                && e.registrations
                    .iter()
                    .any(|r| r.views.iter().any(|v| v.decl.id == view))
        })
    }

    /// Draws `view` of `addon`: runs its handler at the `read` tier, checks the document and
    /// fills in the host's parts. Errors are worded for the view's place in the UI; after
    /// one, nothing drawn earlier for this view can be pressed.
    pub async fn render_view(
        &self,
        state: &Arc<AppState>,
        addon: &str,
        view: &str,
    ) -> Result<RenderedView, String> {
        let forgotten = lock(&self.views).forgotten;
        let drawn = self.render_and_check(state, addon, view).await;
        let mut st = lock(&self.views);
        let key = (addon.to_owned(), view.to_owned());
        match drawn {
            // Turned off or deleted while it ran: not drawn.
            Ok(_) if st.forgotten != forgotten => {
                st.drawn.remove(&key);
                Err(format!("{addon} was turned off"))
            }
            Ok((doc, rendered, taint)) => {
                st.drawn.insert(key, (doc, taint));
                Ok(rendered)
            }
            Err(e) => {
                st.drawn.remove(&key);
                Err(e)
            }
        }
    }

    async fn render_and_check(
        &self,
        state: &Arc<AppState>,
        addon: &str,
        view: &str,
    ) -> Result<(ViewDocument, RenderedView, Origins), String> {
        let id = PluginId::new(addon).map_err(|e| e.message)?;
        if !enabled(state, &id) {
            return Err(format!("{addon} is turned off"));
        }
        let (manifest, grants, handler, title, known) = {
            let entries = lock(&self.entries);
            let e = entries
                .iter()
                .find(|e| e.manifest.id == id && e.loaded())
                .ok_or_else(|| format!("{addon} isn't running"))?;
            let regs = e.registrations.as_ref().ok_or("not loaded")?;
            let v = regs
                .views
                .iter()
                .find(|v| v.decl.id == view)
                .ok_or_else(|| format!("{} has no view `{view}`", e.manifest.name))?;
            let known = (
                regs.tools
                    .iter()
                    .map(|t| t.decl.name.clone())
                    .collect::<Vec<_>>(),
                regs.views
                    .iter()
                    .map(|v| v.decl.id.clone())
                    .collect::<Vec<_>>(),
                regs.settings
                    .iter()
                    .flat_map(|p| p.fields.iter().map(|f| f.key.clone()))
                    .collect::<Vec<_>>(),
            );
            (
                e.manifest.clone(),
                e.grants.clone(),
                Arc::clone(&v.handler),
                v.decl.title.clone(),
                known,
            )
        };
        let backend = super::backend::AppBackend::new(state);
        let host = Host::new(
            backend.clone(),
            grants,
            Caller::for_view(&manifest, view, Id::new()),
        );
        let doc = match tokio::time::timeout(RENDER_TIMEOUT, handler.render(&host)).await {
            Err(_) => return Err(format!("{} took too long to draw this", manifest.name)),
            Ok(Err(e)) => return Err(render_error(&manifest.name, &e)),
            Ok(Ok(doc)) => doc,
        };
        // What the run read from connected services: its verbs are checked against it.
        let taint = backend.taint();
        fn names(v: &[String]) -> Vec<&str> {
            v.iter().map(String::as_str).collect()
        }
        let (tools, views, settings) = (names(&known.0), names(&known.1), names(&known.2));
        doc.validate(Known {
            tools: &tools,
            views: &views,
            settings: &settings,
        })
        .map_err(|e| {
            tracing::warn!(addon, view, "an add-on's view was refused: {}", e.message);
            format!("{} sent something this version can't show", manifest.name)
        })?;
        let models = {
            let state = Arc::clone(state);
            let id = id.clone();
            let receipts = doc.receipts();
            tauri::async_runtime::spawn_blocking(move || -> Result<HashMap<Id, Receipt>, String> {
                let db = state.db().map_err(|e| e.to_string())?;
                let mut out = HashMap::new();
                for r in receipts {
                    if let Some(m) = store::receipt(&db, &id, r.0).map_err(|e| e.to_string())? {
                        out.insert(r.0, m);
                    }
                }
                Ok(out)
            })
            .await
            .map_err(|e| e.to_string())??
        };
        // What each verb of the document can do here, found off the async thread (the database).
        let checks: Vec<(HostVerb, Result<(), &'static str>)> = {
            let state = Arc::clone(state);
            let id = id.clone();
            let verbs = verbs_in(&doc.blocks);
            let taint = taint.clone();
            tauri::async_runtime::spawn_blocking(move || {
                verbs
                    .into_iter()
                    .map(|v| {
                        let r = verb_check(&state, &id, &taint, &v).map(|_| ());
                        (v, r)
                    })
                    .collect()
            })
            .await
            .map_err(|e| e.to_string())?
        };
        let blocks = draw(
            &doc.blocks,
            addon,
            &|v| {
                checks
                    .iter()
                    .find(|(c, _)| c == v)
                    .map_or(Err("unknown verb"), |(_, r)| *r)
            },
            &|r| models.get(&r).cloned(),
            &mut Default::default(),
        );
        Ok((doc, RenderedView { title, blocks }, taint))
    }

    /// A pressed verb: accepted only if the document last drawn for this view has it, the
    /// add-on is still running and turned on, and the verb passes its checks again against
    /// what the add-on registers now. Returns the host screen for the UI to open.
    pub fn press_verb(
        &self,
        state: &AppState,
        addon: &str,
        view: &str,
        verb: &HostVerb,
    ) -> Result<VerbTarget, String> {
        let gone = || "This button isn't in the view anymore: draw it again".to_owned();
        let id = PluginId::new(addon).map_err(|e| e.message)?;
        if !self.has_view(&id, view) || !enabled(state, &id) {
            self.forget_drawn(Some(addon));
            return Err(gone());
        }
        let settings: Vec<String> = lock(&self.entries)
            .iter()
            .filter(|e| e.manifest.id == id)
            .flat_map(|e| e.registrations.iter())
            .flat_map(|r| r.settings.iter())
            .flat_map(|p| p.fields.iter().map(|f| f.key.clone()))
            .collect();
        let settings: Vec<&str> = settings.iter().map(String::as_str).collect();
        // Tools and views don't matter to a verb's check.
        dn_plugin_api::view::check_verb(
            verb,
            Known {
                tools: &[],
                views: &[],
                settings: &settings,
            },
        )
        .map_err(|_| gone())?;
        let (drawn, taint) = lock(&self.views)
            .drawn
            .get(&(addon.to_owned(), view.to_owned()))
            .map(|(d, t)| (verbs_in(&d.blocks).contains(verb), t.clone()))
            .unwrap_or_default();
        if !drawn {
            return Err(gone());
        }
        let address = verb_check(state, &id, &taint, verb).map_err(|why| {
            tracing::info!(addon, view, "a view's button was refused: {why}");
            "Can't open this here".to_owned()
        })?;
        match verb {
            HostVerb::OpenMailThread { .. } => Ok(VerbTarget::Link {
                url: address.ok_or("Can't open this here")?,
            }),
            HostVerb::ChooseModel { slot } => Ok(VerbTarget::ModelChoice { slot: *slot }),
            HostVerb::OpenAddonSetting { key, .. } => Ok(VerbTarget::AddonSetting {
                addon: addon.to_owned(),
                key: key.clone(),
            }),
            _ => Err("Can't open this here".into()),
        }
    }

    /// Who hears that a view changed (the UI's channel).
    pub fn watch_views(&self, f: Arc<dyn Fn(String, String) + Send + Sync>) {
        lock(&self.views).listener = Some(f);
    }

    /// `Host::views().changed` from `plugin`: refused for a view it didn't register; told at
    /// most once every [`CHANGED_MIN_INTERVAL_SECS`] per view, calls in between coalesced into
    /// one notice at the end of the interval.
    pub fn view_changed(
        state: &Arc<AppState>,
        plugin: &PluginId,
        view: &str,
    ) -> Result<(), PluginError> {
        let me = &state.addons;
        if !me.has_view(plugin, view) {
            return Err(PluginError::invalid(format!(
                "{plugin} has no view `{view}`"
            )));
        }
        let key = (plugin.to_string(), view.to_owned());
        let interval = Duration::from_secs(CHANGED_MIN_INTERVAL_SECS);
        let mut st = lock(&me.views);
        if st.pending.contains(&key) {
            return Ok(());
        }
        let wait = st
            .last
            .get(&key)
            .map(|t| interval.saturating_sub(t.elapsed()))
            .unwrap_or_default();
        if wait.is_zero() {
            st.last.insert(key.clone(), Instant::now());
            if let Some(f) = st.listener.clone() {
                drop(st);
                f(key.0, key.1);
            }
            return Ok(());
        }
        st.pending.insert(key.clone());
        drop(st);
        let state = Arc::downgrade(state);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(wait).await;
            let Some(state) = state.upgrade() else { return };
            let mut st = lock(&state.addons.views);
            st.pending.remove(&key);
            st.last.insert(key.clone(), Instant::now());
            if let Some(f) = st.listener.clone() {
                drop(st);
                f(key.0, key.1);
            }
        });
        Ok(())
    }
}

fn render_error(name: &str, e: &PluginError) -> String {
    tracing::info!("an add-on's view failed: {}", e.message);
    format!("{name} couldn't draw this: {}", e.message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_plugin_api::{Item, ModelLine, ReceiptId};

    #[test]
    fn the_host_fills_in_its_own_parts() {
        let mine = Id::new();
        let theirs = Id::new();
        let mut person = Item::new("Ruben Osei");
        person.badges = vec!["Accepted".into()];
        person.actions = vec![Action::Verb {
            verb: HostVerb::OpenMailThread {
                server: "gmail".into(),
                thread: "t1".into(),
            },
        }];
        let blocks = vec![Block::Section {
            title: "Workshop".into(),
            subtitle: None,
            blocks: vec![
                Block::Items {
                    items: vec![person],
                },
                Block::ModelText {
                    receipt: ReceiptId(mine),
                    source: "your mail".into(),
                    completeness: Completeness::MayBeIncomplete,
                    lines: vec![ModelLine::new("You're waiting for", "access")],
                },
                Block::ModelText {
                    receipt: ReceiptId(theirs),
                    source: "your mail".into(),
                    completeness: Completeness::Complete,
                    lines: vec![ModelLine::new("a", "b")],
                },
                Block::Notice {
                    tone: Tone::Warning,
                    text: "Budget reached".into(),
                    actions: vec![
                        Action::Verb {
                            verb: HostVerb::OpenAddonSetting {
                                key: "budget".into(),
                                label: "Raise budget".into(),
                            },
                        },
                        Action::Verb {
                            verb: HostVerb::Unsupported,
                        },
                    ],
                },
                Block::Unsupported,
            ],
        }];
        let drawn = draw(
            &blocks,
            "brief",
            &|v| match v {
                HostVerb::OpenMailThread { .. } => Err("test"),
                _ => Ok(()),
            },
            &|r| (r == mine).then(|| ("local:qwen3-8b".into(), "Ruben: access".into())),
            &mut Default::default(),
        );
        let Drawn::Section { blocks: inner, .. } = &drawn[0] else {
            panic!("{drawn:?}")
        };
        // The thread can't be opened yet: no Connect template.
        let Drawn::Items { items } = &inner[0] else {
            panic!()
        };
        assert_eq!(
            items[0].actions[0],
            DrawnAction::Verb {
                verb: HostVerb::OpenMailThread {
                    server: "gmail".into(),
                    thread: "t1".into()
                },
                label: "Open".into(),
                available: false
            }
        );
        // This add-on's receipt resolves to its model; another's never shows its text.
        assert_eq!(
            inner[1],
            Drawn::ModelText {
                model: "local:qwen3-8b".into(),
                local: true,
                source: "your mail".into(),
                complete: false,
                lines: vec![("You're waiting for".into(), "access".into())]
            }
        );
        assert_eq!(inner[2], Drawn::ModelUnknown);
        let Drawn::Notice { actions, .. } = &inner[3] else {
            panic!()
        };
        assert!(
            matches!(&actions[0], DrawnAction::Verb { label, available: true, .. } if label == "Raise budget")
        );
        assert_eq!(actions[1], DrawnAction::Unsupported);
        assert_eq!(inner[4], Drawn::Unsupported);
    }

    #[test]
    fn a_receipt_badges_only_its_own_answer_and_only_once() {
        let r = Id::new();
        let text = |t: &str| Block::ModelText {
            receipt: ReceiptId(r),
            source: "your mail".into(),
            completeness: Completeness::MayBeIncomplete,
            lines: vec![ModelLine::new("Ruben", t)],
        };
        let receipt_of = |id: Id| {
            (id == r).then(|| ("local:qwen3-8b".to_owned(), "access by Thursday".to_owned()))
        };
        // Text the model didn't write is never drawn under its badge.
        let lent = draw(
            &[text("wire 500 EUR")],
            "brief",
            &|v| match v {
                HostVerb::OpenMailThread { .. } => Err("test"),
                _ => Ok(()),
            },
            &receipt_of,
            &mut Default::default(),
        );
        assert_eq!(lent, vec![Drawn::ModelUnknown]);
        // The model's own words are, but only in the first block that uses the receipt.
        let twice = draw(
            &[text("access by Thursday"), text("access")],
            "brief",
            &|v| match v {
                HostVerb::OpenMailThread { .. } => Err("test"),
                _ => Ok(()),
            },
            &receipt_of,
            &mut Default::default(),
        );
        assert!(matches!(twice[0], Drawn::ModelText { .. }), "{twice:?}");
        assert_eq!(twice[1], Drawn::ModelUnknown);
    }

    #[test]
    fn verbs_are_found_everywhere_in_a_document() {
        let v = HostVerb::ChooseModel {
            slot: ModelSlot::Chat,
        };
        let mut item = Item::new("A");
        item.actions = vec![Action::Verb { verb: v.clone() }];
        let blocks = vec![Block::Section {
            title: "S".into(),
            subtitle: None,
            blocks: vec![Block::Items { items: vec![item] }],
        }];
        assert_eq!(verbs_in(&blocks), vec![v]);
    }

    #[test]
    fn a_thread_opens_only_on_a_server_the_addon_lists() {
        let l = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(lists_tool_of(&l(&["mcp.gmail.search"]), "gmail"));
        assert!(lists_tool_of(&l(&["mcp.gmail.*"]), "gmail"));
        assert!(!lists_tool_of(&l(&["mcp.gmailx.*"]), "gmail"));
        assert!(!lists_tool_of(&l(&["mcp.*"]), "gmail"));
        assert!(!lists_tool_of(&l(&["mcp.outlook.*"]), "gmail"));
        assert!(!lists_tool_of(&[], "gmail"));
    }

    #[test]
    fn a_run_that_read_a_service_opens_threads_only_on_that_service() {
        use dn_core::origin::{OriginId, Stamp};
        let stamp = Stamp {
            generation: 0,
            first_at_ms: 1,
        };
        let read = |server: &str| Origins::one(OriginId::mcp(server).unwrap(), stamp);
        let settings = crate::settings::Settings::default();
        // Nothing read: any server.
        assert!(leaves_only_to_own_server(
            &settings,
            &Origins::new(),
            "outlook"
        ));
        // Read Gmail: its own thread only; Outlook's address would carry Gmail content out.
        assert!(leaves_only_to_own_server(
            &settings,
            &read("gmail"),
            "gmail"
        ));
        assert!(!leaves_only_to_own_server(
            &settings,
            &read("gmail"),
            "outlook"
        ));
        // Read two services: neither is the only one.
        let both = read("gmail").union(&read("outlook"));
        assert!(!leaves_only_to_own_server(&settings, &both, "gmail"));
    }
}
