//! Add-ons in the desktop app (ADR-0013 action item 3): the registry, the ownership table,
//! permissions and consent, and what Settings › Add-ons shows.
//!
//! The regular build links no add-ons: [`crate::run`] passes none, the registry stays
//! empty, and Settings › Add-ons doesn't appear. An add-on build passes its list to
//! [`crate::run_with_addons`].
//!
//! - **Loading** ([`Addons::install`]): each add-on's manifest is checked (API major, ids,
//!   permissions), ids that overlap are refused for both add-ons, `register` runs with a
//!   panic caught, and every tool and job is claimed in the ownership table. An add-on that
//!   fails any step isn't loaded, and Settings says why.
//! - **Consent**: an add-on runs whether or not the person answered; whatever wasn't
//!   allowed stays off and fails clearly when used. A new version that asks for more asks
//!   only for the new permissions.
//! - **Tools** go to the executor through [`backend::ToolBridge`], so they take the same
//!   path as tool-server tools. A handler that panics turns its add-on off until restart.
//! - **Jobs** run through `dn-jobs`' scheduler ([`jobs`]), in this computer's time zone
//!   with daylight saving (#299).

pub mod backend;
pub mod commands;
pub mod db;
pub mod jobs;
pub mod model;
pub mod node_addons;

pub(crate) use dn_addons::not_offered;
pub use dn_addons::{NotRunning, store};
use dn_addons::{grants_for, register};

use crate::state::AppState;
use dn_plugin_api::{
    Consent, Grants, GrantsHandle, Permission, Plugin, PluginId, PluginManifest, Registrations,
};
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, Weak};

/// One add-on as the registry holds it.
pub(crate) struct Entry {
    pub plugin: Arc<dyn Plugin>,
    pub manifest: PluginManifest,
    pub grants: GrantsHandle,
    pub registrations: Option<Registrations>,
    pub not_running: Option<NotRunning>,
}

impl Entry {
    fn loaded(&self) -> bool {
        self.not_running.is_none() && self.registrations.is_some()
    }
}

/// The add-ons of this build.
///
/// **Lock order**, for everything that reaches add-ons, in this order only:
/// 1. `tool_sync`: one whole sync of the executor's add-on tools, with the switch that
///    changed it;
/// 2. an add-on's own database (`db::Dbs`);
/// 3. the app's main database (`AppState::db`);
/// 4. the jobs database (`jobs::Jobs`);
/// 5. this registry's `entries`.
///
/// A lock may be taken while holding one above it in the list, never one below: code that
/// holds `entries` reads nothing from the databases, and code that holds the main database
/// reaches no add-on database. No lock is held while add-on code runs (`register`, a
/// handler). The small locks here (`cloud_consents`, `cloud_refused`) take nothing else
/// while held.
#[derive(Default)]
pub struct Addons {
    /// Held for one whole [`Addons::sync_tools`], and with the switch that changed which
    /// add-ons are on: two syncs can't interleave, so the executor ends up with what was
    /// last switched (the lock order above).
    tool_sync: Mutex<()>,
    entries: Mutex<Vec<Entry>>,
    pub(crate) jobs: jobs::Jobs,
    state: Mutex<Weak<AppState>>,
    /// One-time consents to let an add-on use a cloud model: (token, add-on, the providers
    /// the dialog showed, issued).
    cloud_consents: Mutex<Vec<(String, PluginId, store::CloudProviders, std::time::Instant)>>,
    /// Add-ons whose last model run was refused, by "Local models only" or by a cloud
    /// consent that doesn't cover the model: shown on their page and row until a run gets a
    /// model or the person answers the question.
    cloud_refused: Mutex<std::collections::HashMap<PluginId, Refused>>,
    /// Each add-on's own database, once opened (#600).
    pub(crate) dbs: db::Dbs,
    /// Add-on views: who listens for redraws, and what each view last drew (#534).
    views: Mutex<views::ViewState>,
}

/// Why an add-on's last model run was refused (the warning on its page and row).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// "Local models only" is on and the model of the slot ("Chat" or "Background") is in the
    /// cloud.
    LocalOnly(&'static str),
    /// The cloud model of the slot is of a provider the person's answer didn't cover (none
    /// was allowed for that slot, or another one).
    Provider {
        /// "Chat" or "Background".
        slot: &'static str,
        /// The provider's name.
        provider: String,
    },
}

/// What the add-on's page and row say after "Local models only" refused a run (Design
/// System, AddonsSettings).
pub fn cloud_refused_text(name: &str, slot: &str) -> String {
    format!(
        "{name} didn\u{2019}t run: your {slot} model is in the cloud and \u{201c}Local models \
         only\u{201d} is on. Choose a local {slot} model, or turn off \u{201c}Local models \
         only\u{201d} for {name}."
    )
}

/// How long the "Let ‹add-on› use a cloud model?" dialog's consent stays valid.
pub const CLOUD_CONSENT_TTL: std::time::Duration = std::time::Duration::from_secs(120);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Addons {
    /// True when this build has add-ons (Settings › Add-ons is shown).
    pub fn any(&self) -> bool {
        !lock(&self.entries).is_empty()
    }

    fn app(&self) -> Option<Arc<AppState>> {
        lock(&self.state).upgrade()
    }

    /// Loads `plugins` into the registry. Called once, after the app state is open.
    pub fn install(state: &Arc<AppState>, plugins: Vec<Arc<dyn Plugin>>) {
        let me = &state.addons;
        *lock(&me.state) = Arc::downgrade(state);
        let mut entries: Vec<Entry> = plugins
            .into_iter()
            .map(|plugin| {
                let manifest = plugin.manifest().clone();
                let not_running = manifest.validate().err().map(|e| match e.kind {
                    dn_plugin_api::ErrorKind::Incompatible => {
                        NotRunning::Incompatible { message: e.message }
                    }
                    _ => NotRunning::FailedToStart { message: e.message },
                });
                Entry {
                    plugin,
                    manifest,
                    grants: GrantsHandle::new(Grants::none()),
                    registrations: None,
                    not_running,
                }
            })
            .collect();
        // Overlapping ids: refuse both, so neither can look like the other.
        for i in 0..entries.len() {
            for j in i + 1..entries.len() {
                if entries[i]
                    .manifest
                    .id
                    .conflicts_with(&entries[j].manifest.id)
                {
                    let msg = format!(
                        "its id overlaps with the add-on `{}`",
                        entries[j].manifest.id
                    );
                    let other = format!(
                        "its id overlaps with the add-on `{}`",
                        entries[i].manifest.id
                    );
                    entries[i]
                        .not_running
                        .get_or_insert(NotRunning::FailedToStart { message: msg });
                    entries[j]
                        .not_running
                        .get_or_insert(NotRunning::FailedToStart { message: other });
                }
            }
        }
        // Every add-on's `register` runs before any lock is taken (the lock order).
        let registered: Vec<Option<Registrations>> = entries
            .iter_mut()
            .map(|e| {
                if e.not_running.is_some() {
                    return None;
                }
                match register(&e.plugin, &e.manifest) {
                    Ok(r) => Some(r),
                    Err(message) => {
                        e.not_running = Some(NotRunning::FailedToStart { message });
                        None
                    }
                }
            })
            .collect();
        let db = state.db().ok();
        for (e, regs) in entries.iter_mut().zip(registered) {
            let Some(regs) = regs else {
                continue;
            };
            let Some(db) = db.as_deref() else {
                e.not_running = Some(NotRunning::FailedToStart {
                    message: "the local database is unavailable".into(),
                });
                continue;
            };
            let claims = regs
                .tools
                .iter()
                .map(|t| (store::Owned::Tool, t.capability_id.clone()))
                .chain(regs.jobs.iter().map(|j| {
                    (
                        store::Owned::Job,
                        format!("{}/{}", e.manifest.id, j.decl.id),
                    )
                }));
            let mut refused = None;
            for (kind, key) in claims {
                if let Err(m) = store::claim(db, kind, &key, &e.manifest.id) {
                    refused = Some(m);
                    break;
                }
            }
            if let Some(message) = refused {
                e.not_running = Some(NotRunning::FailedToStart { message });
                continue;
            }
            match store::state(db, &e.manifest.id) {
                Ok(st) => e.grants = GrantsHandle::new(grants_for(&e.manifest, &st)),
                Err(err) => {
                    e.not_running = Some(NotRunning::FailedToStart {
                        message: format!("its saved choices can't be read ({err})"),
                    });
                    continue;
                }
            }
            e.registrations = Some(regs);
        }
        // An add-on no longer in this build keeps its data (deleting it is a deliberate
        // choice in Settings › Add-ons), but not what the person allowed it: a later build
        // under the same id asks again. A build without add-ons doesn't touch them.
        if let Some(db) = db.as_deref().filter(|_| !entries.is_empty()) {
            let present: Vec<&str> = entries.iter().map(|e| e.manifest.id.as_str()).collect();
            for gone in store::known_plugins(db).unwrap_or_default() {
                if !present.contains(&gone.as_str()) {
                    forget_plugin(db, &gone);
                }
            }
        }
        drop(db);
        // What add-ons' own databases still hold from services they may no longer read:
        // a removal left from before, or the ones just recorded for add-ons that left.
        db::retry_pending(state);
        *lock(&me.entries) = entries;
        me.drop_stale_grants(state);
        me.forget_drawn(None);
        me.sync_tools(state);
        me.jobs.rebuild(state);
    }

    /// Takes away the service grants that were not given for this build, or whose build isn't
    /// reviewed any more, with what the add-on kept from them (ADR-0022 amendment 11). The
    /// person is asked again on the add-on's page. An add-on whose stale grant can't be taken
    /// away doesn't run, so it never reads with a grant it no longer has.
    fn drop_stale_grants(&self, state: &Arc<AppState>) {
        let manifests: Vec<dn_plugin_api::PluginManifest> = lock(&self.entries)
            .iter()
            .map(|e| e.manifest.clone())
            .collect();
        for m in manifests {
            let stale = match state.db().map_err(|e| e.message).and_then(|db| {
                if m.ruled_origins_reviewed {
                    store::stale_origin_grants(&db, &m.id, &dn_plugin_api::manifest_sha256(&m))
                } else {
                    store::origin_grants(&db, &m.id)
                        .map(|g| g.into_iter().map(|(o, _)| o).collect())
                }
            }) {
                Ok(s) => s,
                Err(e) => {
                    self.stop_with(&m.id, format!("its service grants can't be read ({e})"));
                    continue;
                }
            };
            for origin in stale {
                if let Err(e) = self.set_origin_grant(state, m.id.as_str(), origin.as_str(), false)
                {
                    self.stop_with(&m.id, e);
                    break;
                }
            }
        }
    }

    fn stop_with(&self, id: &dn_plugin_api::PluginId, message: String) {
        if let Some(e) = lock(&self.entries)
            .iter_mut()
            .find(|e| e.manifest.id == *id)
        {
            e.not_running = Some(NotRunning::FailedToStart { message });
        }
    }

    /// Lets add-on `id` read content from the connected service `origin`, or takes that
    /// away (ADR-0022 Amendment A). Taking it away removes what the add-on kept from it:
    /// its memories, held calls and model receipts holding that content. Blocking.
    pub fn set_origin_grant(
        &self,
        state: &Arc<AppState>,
        id: &str,
        origin: &str,
        allowed: bool,
    ) -> Result<(), String> {
        let (manifest, _, _) = self.find(id)?;
        let origin = dn_core::origin::OriginId::new(origin).map_err(|e| e.to_string())?;
        let settings = state.settings().map_err(|e| e.message)?;
        // Turning a grant off works for a service that's gone too.
        if allowed {
            if !settings.data_rules.contains_key(origin.as_str()) {
                return Err(format!(
                    "{origin} isn't a connected service with data rules"
                ));
            }
            // Only a reviewed build is offered a grant, and only for a service its tools
            // reach (ADR-0022 amendment 11).
            if !manifest.ruled_origins_reviewed {
                return Err(format!(
                    "{} hasn't been reviewed for reading a connected service's content",
                    manifest.name
                ));
            }
            if !reaches(&manifest, &origin) {
                return Err(format!(
                    "{} doesn't list any tool of {origin}",
                    manifest.name
                ));
            }
        }
        let db = state.db().map_err(|e| e.message)?;
        if allowed {
            return store::grant_origin(
                &db,
                &manifest.id,
                &origin,
                dn_store::now_ms(),
                &dn_plugin_api::manifest_sha256(&manifest),
            )
            .map_err(|e| e.to_string());
        }
        // The grant and what the add-on kept from it go together, or neither does: a
        // failure leaves the grant on, so taking it away again retries the removal.
        let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
        let revoked =
            store::revoke_origin(&tx, &manifest.id, &origin).map_err(|e| e.to_string())?;
        if revoked {
            forget_origin(&tx, &manifest.id, &origin)?;
            // Its own database is a file outside this transaction: recorded here, done
            // right after, and retried until it's done (`db::retry_pending`).
            store::add_pending_removal(&tx, &manifest.id, &origin).map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            drop(db);
            self.restart_host(state, &manifest.id)?;
        } else {
            drop(tx);
            drop(db);
        }
        // It runs on every "take it away", granted or not, so taking it away again retries
        // a removal that failed (a missing key, say), as do the next start and the sweep.
        db::remove_origin(state, &manifest.id, &origin).map_err(|e| {
            format!(
                "{} can no longer read {origin}, but what it kept from it in its database \
                 couldn't be removed yet ({e}). It's tried again later, or take it away again.",
                manifest.name
            )
        })?;
        Ok(())
    }

    /// Starts the host side of an add-on again (ADR-0022 Amendment A, after a grant it used
    /// was taken away): every `Host` made before, by a run still going or kept by the
    /// add-on, is closed, so nothing it read before can be written through it afterwards.
    /// Its tools and jobs get a new handle. What the add-on keeps in its own memory the host
    /// can't reach (Amendment A says so).
    fn restart_host(&self, state: &Arc<AppState>, plugin: &PluginId) -> Result<(), String> {
        let st = store::state(&*state.db().map_err(|e| e.message)?, plugin)
            .map_err(|e| e.to_string())?;
        {
            let mut entries = lock(&self.entries);
            let e = entries
                .iter_mut()
                .find(|e| &e.manifest.id == plugin)
                .ok_or_else(|| format!("There is no add-on `{plugin}`."))?;
            e.grants.close();
            // One that's stopped (a panic, deleted) stays closed until Almend restarts.
            if e.loaded() {
                e.grants = GrantsHandle::new(grants_for(&e.manifest, &st));
            }
        }
        self.sync_tools(state);
        self.jobs.rebuild(state);
        Ok(())
    }

    /// Puts the tools of every loaded, enabled add-on into the executor, and takes out the
    /// rest.
    fn sync_tools(&self, state: &Arc<AppState>) {
        let _sync = lock(&self.tool_sync);
        self.sync_tools_held(state);
    }

    /// [`Self::sync_tools`] with `tool_sync` already held.
    fn sync_tools_held(&self, state: &Arc<AppState>) {
        let Some(exec) = state.executor.clone() else {
            return;
        };
        // Which are on, read before the registry is locked (the lock order on `Addons`).
        let ids: Vec<PluginId> = lock(&self.entries)
            .iter()
            .map(|e| e.manifest.id.clone())
            .collect();
        let enabled: BTreeSet<PluginId> = match state.db() {
            Ok(db) => ids
                .into_iter()
                .filter(|id| store::state(&db, id).is_ok_and(|s| s.enabled))
                .collect(),
            Err(_) => BTreeSet::new(),
        };
        let entries = lock(&self.entries);
        for e in entries.iter() {
            exec.remove_plugin(e.manifest.id.as_str());
            if !e.loaded() || !enabled.contains(&e.manifest.id) {
                continue;
            }
            let Some(regs) = &e.registrations else {
                continue;
            };
            let floor = dn_plugin_api::risk_floor(&e.manifest);
            let tools = regs
                .tools
                .iter()
                .map(|t| dn_tools::PluginTool {
                    name: t.decl.name.clone(),
                    title: t.decl.title.clone(),
                    description: t.decl.description.clone(),
                    input_schema: t.decl.input_schema.clone(),
                    output_schema: t.decl.output_schema.clone(),
                    risk: t.decl.risk,
                    floor,
                    idempotency_key_field: t.decl.idempotency_key_field.clone(),
                    approval_required: t.decl.approval_required,
                    handler: Arc::new(backend::ToolBridge::new(
                        state,
                        e.manifest.clone(),
                        t.capability_id.clone(),
                        t.decl.risk,
                        Arc::clone(&t.handler),
                        e.grants.clone(),
                    )),
                })
                .collect();
            if let Err(err) = exec.add_plugin(e.manifest.id.as_str(), tools) {
                tracing::warn!("could not add the tools of {}: {err}", e.manifest.id);
            }
        }
    }

    /// Turns an add-on off until restart after its handler panicked.
    pub(crate) fn stop_after_panic(&self, plugin: &PluginId) {
        {
            let mut entries = lock(&self.entries);
            if let Some(e) = entries.iter_mut().find(|e| &e.manifest.id == plugin) {
                e.not_running = Some(NotRunning::Stopped {
                    message: "a handler panicked".into(),
                });
                e.grants.close();
            }
        }
        if let Some(state) = self.app() {
            if let Some(exec) = &state.executor {
                exec.remove_plugin(plugin.as_str());
            }
            self.jobs.rebuild(&state);
        }
    }

    /// Calls `f` with the entry of `plugin`.
    pub(crate) fn with_entry<T>(
        &self,
        plugin: &PluginId,
        f: impl FnOnce(&Entry) -> T,
    ) -> Option<T> {
        lock(&self.entries)
            .iter()
            .find(|e| &e.manifest.id == plugin)
            .map(f)
    }

    /// Every loaded add-on's id, manifest, grants and registrations.
    pub(crate) fn loaded(&self) -> Vec<(PluginManifest, GrantsHandle, Registrations)> {
        lock(&self.entries)
            .iter()
            .filter(|e| e.loaded())
            .filter_map(|e| {
                e.registrations
                    .clone()
                    .map(|r| (e.manifest.clone(), e.grants.clone(), r))
            })
            .collect()
    }

    /// The time records each add-on in this build declared that Delete all keeps
    /// (`Registrar::kept_time`), whether or not it runs now: Delete all marks every add-on
    /// stopped before the host wipes.
    pub(crate) fn kept_times(&self) -> std::collections::BTreeMap<String, BTreeSet<String>> {
        lock(&self.entries)
            .iter()
            .filter_map(|e| {
                let r = e.registrations.as_ref()?;
                Some((
                    e.manifest.id.as_str().to_owned(),
                    r.kept_times.iter().cloned().collect(),
                ))
            })
            .collect()
    }

    /// The migrations of loaded add-on `id`, for its database.
    pub(crate) fn migrations_of(&self, id: &PluginId) -> Option<&'static [&'static str]> {
        lock(&self.entries)
            .iter()
            .find(|e| e.manifest.id == *id && e.loaded())
            .map(|e| e.plugin.migrations())
    }

    fn find(&self, id: &str) -> Result<(PluginManifest, GrantsHandle, bool), String> {
        lock(&self.entries)
            .iter()
            .find(|e| e.manifest.id.as_str() == id)
            .map(|e| (e.manifest.clone(), e.grants.clone(), e.loaded()))
            .ok_or_else(|| format!("There is no add-on `{id}` in this copy of Almend."))
    }

    /// Settings › Add-ons: the list.
    pub fn list(&self, state: &AppState) -> Result<Vec<AddonSummary>, String> {
        let db = state.db().map_err(|e| e.message)?;
        let waiting = jobs::waiting_counts(state);
        let reached = self.budget_reached(state);
        let entries = lock(&self.entries);
        let mut v = Vec::new();
        for e in entries.iter() {
            let st = store::state(&db, &e.manifest.id).map_err(|e| e.to_string())?;
            let mut s = summary(
                e,
                &st,
                waiting.get(e.manifest.id.as_str()).copied().unwrap_or(0),
                self.refused(&e.manifest.id).as_ref(),
            );
            s.budget_reached = reached
                .at
                .filter(|_| reached.job_on.contains(&e.manifest.id));
            v.push(s);
        }
        v.sort_by_key(|a| a.name.to_lowercase());
        Ok(v)
    }

    /// Settings › Add-ons: one add-on's page.
    /// Starts the "Let ‹add-on› use a cloud model?" dialog: a one-time consent for `id`,
    /// valid for [`CLOUD_CONSENT_TTL`], that [`Addons::set_models_local_only`] takes to turn
    /// "Local models only" off. 16 random bytes, hex. `providers` are the ones the dialog
    /// shows: allowing records exactly these, whatever the settings say by then.
    pub fn begin_cloud_consent(
        &self,
        id: &str,
        providers: store::CloudProviders,
    ) -> Result<String, String> {
        let plugin = self.installed(id)?;
        let bytes = dn_sync::change::GroupId::random()
            .map_err(|e| format!("couldn't make the consent: {e}"))?
            .0;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut c = lock(&self.cloud_consents);
        c.retain(|(_, _, _, at)| at.elapsed() < CLOUD_CONSENT_TTL);
        c.push((token.clone(), plugin, providers, std::time::Instant::now()));
        Ok(token)
    }

    /// Records whether `plugin`'s last model run was refused by "Local models only".
    pub(crate) fn note_cloud_refused(&self, plugin: &PluginId, refused: Option<Refused>) {
        let mut s = lock(&self.cloud_refused);
        let changed = match refused {
            Some(r) => s.insert(plugin.clone(), r.clone()) != Some(r),
            None => s.remove(plugin).is_some(),
        };
        drop(s);
        if changed {
            self.jobs.changed();
        }
    }

    fn refused(&self, plugin: &PluginId) -> Option<Refused> {
        lock(&self.cloud_refused).get(plugin).cloned()
    }

    fn installed(&self, id: &str) -> Result<PluginId, String> {
        lock(&self.entries)
            .iter()
            .find(|e| e.manifest.id.as_str() == id)
            .map(|e| e.manifest.id.clone())
            .ok_or_else(|| format!("There is no add-on `{id}` in this copy of Almend."))
    }

    /// Sets "Local models only" for an installed add-on. Turning it off needs `consent`, the
    /// token of a dialog the person confirmed ([`Addons::begin_cloud_consent`]): for this
    /// add-on, unexpired, and used once. A bare `false` is refused.
    pub fn set_models_local_only(
        &self,
        state: &AppState,
        id: &str,
        on: bool,
        consent: Option<&str>,
    ) -> Result<(), String> {
        let plugin = self.installed(id)?;
        let db = state.db().map_err(|e| e.message)?;
        if on {
            return store::keep_models_local(&db, &plugin).map_err(|e| e.to_string());
        }
        let confirmed = consent.and_then(|token| {
            let mut c = lock(&self.cloud_consents);
            c.retain(|(_, _, _, at)| at.elapsed() < CLOUD_CONSENT_TTL);
            let i = c
                .iter()
                .position(|(t, p, _, _)| t == token && *p == plugin)?;
            Some(c.remove(i).2)
        });
        let Some(providers) = confirmed else {
            return Err(format!(
                "Letting {id} use a cloud model needs your consent: confirm it in the dialog."
            ));
        };
        store::allow_cloud_models(&db, &plugin, &providers).map_err(|e| e.to_string())?;
        self.note_cloud_refused(&plugin, None);
        Ok(())
    }

    /// When today's use reached the daily token budget, and which add-ons have a job turned
    /// on. Read before the registry is locked (the lock order on `Addons`).
    fn budget_reached(&self, state: &AppState) -> BudgetReached {
        let at = self.jobs.budget(state).ok().and_then(|b| b.reached_at);
        let job_on = if at.is_some() {
            self.loaded()
                .into_iter()
                .filter(|(_, _, regs)| !regs.jobs.is_empty())
                .filter(|(m, _, regs)| jobs::any_on(state, &m.id, regs))
                .map(|(m, _, _)| m.id)
                .collect()
        } else {
            BTreeSet::new()
        };
        BudgetReached { at, job_on }
    }

    pub fn detail(&self, state: &AppState, id: &str) -> Result<AddonDetail, String> {
        let (mut detail, manifest) = self.detail_without_origins(state, id)?;
        // After the registry lock is released: the rows read the settings and the main
        // database, which come before it in the lock order.
        detail.origins = origin_rows(state, &manifest, true)?;
        Ok(detail)
    }

    fn detail_without_origins(
        &self,
        state: &AppState,
        id: &str,
    ) -> Result<(AddonDetail, dn_plugin_api::PluginManifest), String> {
        let db = state.db().map_err(|e| e.message)?;
        let waiting = jobs::waiting_counts(state);
        let reached = self.budget_reached(state);
        let entries = lock(&self.entries);
        let e = entries
            .iter()
            .find(|e| e.manifest.id.as_str() == id)
            .ok_or_else(|| format!("There is no add-on `{id}` in this copy of Almend."))?;
        let st = store::state(&db, &e.manifest.id).map_err(|e| e.to_string())?;
        let models_local_only =
            store::models_local_only(&db, &e.manifest.id).map_err(|e| e.to_string())?;
        let cloud_covers_background = store::cloud_consent(&db, &e.manifest.id)
            .map_err(|e| e.to_string())?
            .1
            .background
            .is_some();
        drop(db);
        let permissions = e
            .manifest
            .permissions
            .iter()
            .map(|r| {
                let p = r.permission();
                PermissionView {
                    permission: p.as_str(),
                    asked: st.asked.contains(&p),
                    allowed: st.allowed.contains(&p),
                    tools: match r {
                        dn_plugin_api::PermissionRequest::ToolsCall { tools } => tools.clone(),
                        _ => Vec::new(),
                    },
                    hosts: match r {
                        dn_plugin_api::PermissionRequest::Network { hosts } => hosts.clone(),
                        _ => Vec::new(),
                    },
                }
            })
            .collect();
        let mut summary = summary(
            e,
            &st,
            waiting.get(e.manifest.id.as_str()).copied().unwrap_or(0),
            self.refused(&e.manifest.id).as_ref(),
        );
        summary.budget_reached = reached
            .at
            .filter(|_| reached.job_on.contains(&e.manifest.id));
        let plugin = e.manifest.id.clone();
        let registrations = e.registrations.clone();
        let manifest = e.manifest.clone();
        // The registry lock ends here: the jobs database comes before it in the lock order.
        drop(entries);
        let jobs = match &registrations {
            Some(r) => jobs::views(state, &plugin, r),
            None => Ok(Vec::new()),
        }?;
        Ok((
            AddonDetail {
                summary,
                chats_all: matches!(st.chats, dn_plugin_api::ChatScope::All),
                chats_projects: match &st.chats {
                    dn_plugin_api::ChatScope::Projects(p) => p.clone(),
                    _ => Vec::new(),
                },
                knowledge_projects: st.knowledge.clone(),
                permissions,
                tools: tool_views(state, &plugin, registrations.as_ref())?,
                origins: Vec::new(),
                jobs,
                held: jobs::held_for(state, &plugin)?,
                models_local_only,
                cloud_covers_background,
            },
            manifest,
        ))
    }

    /// Marks one of an add-on's tools "always ask first", or takes the person's own mark off
    /// (#740). A mark in the add-on's own code can't be taken off here. Taking it off also
    /// clears the stored choice, so the tool asks again.
    pub fn set_tool_always_ask(
        &self,
        state: &Arc<AppState>,
        id: &str,
        tool: &str,
        on: bool,
    ) -> Result<(), String> {
        let (manifest, _, _) = self.find(id)?;
        let regs = lock(&self.entries)
            .iter()
            .find(|e| e.manifest.id == manifest.id)
            .and_then(|e| e.registrations.clone())
            .ok_or_else(|| {
                format!(
                    "{} isn't loaded, so it has no tools to mark.",
                    manifest.name
                )
            })?;
        let t = regs
            .tools
            .iter()
            .find(|t| t.decl.name == tool)
            .ok_or_else(|| "That tool isn't offered any more.".to_owned())?;
        if !on && t.decl.approval_required {
            return Err(format!(
                "{} requires approval for this tool itself, so it can't be turned off here.",
                manifest.name
            ));
        }
        let mut settings = state.settings().map_err(|e| e.message)?;
        crate::tool_review::mark_always_ask(&mut settings, &t.capability_id, on);
        state.save_settings(&settings).map_err(|e| e.message)?;
        // In force at once: the executor reads the same overrides as every other tool.
        if let Some(exec) = state.executor.clone() {
            state
                .apply_tool_policy(&exec, None)
                .map_err(|e| e.message)?;
        }
        Ok(())
    }

    /// The add-ons whose consent dialog should open: never answered, or a new version asks
    /// for more. Only loaded add-ons ask.
    pub fn pending_consent(&self, state: &AppState) -> Result<Vec<ConsentRequest>, String> {
        let db = state.db().map_err(|e| e.message)?;
        let mut out = Vec::new();
        let mut with_origins = Vec::new();
        for e in lock(&self.entries).iter().filter(|e| e.loaded()) {
            let st = store::state(&db, &e.manifest.id).map_err(|e| e.to_string())?;
            let new: Vec<Permission> = store::not_asked(&st, &e.manifest);
            if new.is_empty() && st.asked_version.is_some() {
                continue;
            }
            out.push(ConsentRequest {
                id: e.manifest.id.to_string(),
                name: e.manifest.name.clone(),
                version: e.manifest.version.clone(),
                first: st.asked_version.is_none(),
                permissions: e
                    .manifest
                    .permissions
                    .iter()
                    .filter(|r| new.contains(&r.permission()))
                    .map(|r| PermissionView {
                        permission: r.permission().as_str(),
                        asked: false,
                        allowed: false,
                        tools: match r {
                            dn_plugin_api::PermissionRequest::ToolsCall { tools } => tools.clone(),
                            _ => Vec::new(),
                        },
                        hosts: match r {
                            dn_plugin_api::PermissionRequest::Network { hosts } => hosts.clone(),
                            _ => Vec::new(),
                        },
                    })
                    .collect(),
                origins: Vec::new(),
            });
            if new.contains(&Permission::ToolsCall) {
                with_origins.push((out.len() - 1, e.manifest.clone()));
            }
        }
        // After the loop: the rows take the database lock themselves.
        drop(db);
        for (i, manifest) in with_origins {
            out[i].origins = origin_rows(state, &manifest, false)?;
        }
        Ok(out)
    }

    /// Saves the consent dialog's answer for the permissions it showed, and applies it at
    /// once to every `Host` of the add-on.
    pub fn consent(
        &self,
        state: &Arc<AppState>,
        id: &str,
        asked: &[&str],
        consent: ConsentAnswer,
    ) -> Result<(), String> {
        let (manifest, grants, _) = self.find(id)?;
        let parse = |s: &&str| {
            Permission::ALL
                .into_iter()
                .find(|p| p.as_str() == *s)
                .filter(|p| manifest.asks_for(*p))
                .ok_or_else(|| format!("`{s}` isn't a permission {} asks for", manifest.name))
        };
        let asked: Vec<Permission> = asked.iter().map(parse).collect::<Result<_, _>>()?;
        let allowed: BTreeSet<Permission> = consent
            .allowed
            .iter()
            .map(|s| parse(&s.as_str()))
            .collect::<Result<_, _>>()?;
        if let Some(p) = allowed.iter().find(|p| !asked.contains(p)) {
            return Err(format!("`{}` wasn't part of this question", p.as_str()));
        }
        let c = Consent::new(allowed)
            .with_chats(if consent.chats_all {
                dn_plugin_api::ChatScope::All
            } else {
                dn_plugin_api::ChatScope::Projects(consent.chats_projects)
            })
            .with_knowledge_projects(consent.knowledge_projects);
        let db = state.db().map_err(|e| e.message)?;
        store::save_consent(&db, &manifest, &asked, &c).map_err(|e| e.to_string())?;
        let st = store::state(&db, &manifest.id).map_err(|e| e.to_string())?;
        drop(db);
        grants.replace(grants_for(&manifest, &st));
        self.jobs.rebuild(state);
        Ok(())
    }

    /// Turns one permission off (at once, for every `Host`), or back on.
    pub fn set_permission(
        &self,
        state: &Arc<AppState>,
        id: &str,
        permission: &str,
        on: bool,
    ) -> Result<(), String> {
        let (manifest, grants, _) = self.find(id)?;
        let p = Permission::ALL
            .into_iter()
            .find(|p| p.as_str() == permission && manifest.asks_for(*p))
            .ok_or_else(|| {
                format!(
                    "`{permission}` isn't a permission {} asks for",
                    manifest.name
                )
            })?;
        let db = state.db().map_err(|e| e.message)?;
        store::set_permission(&db, &manifest.id, p, on)?;
        let st = store::state(&db, &manifest.id).map_err(|e| e.to_string())?;
        drop(db);
        grants.replace(grants_for(&manifest, &st));
        if !on {
            // Marked as turned off, so the add-on's next use says so, not "not granted".
            grants.revoke(p);
        }
        self.jobs.rebuild(state);
        Ok(())
    }

    /// "Use ‹add-on›": off takes its tools out of the model's list and stops its jobs; its
    /// data stays.
    pub fn set_enabled(&self, state: &Arc<AppState>, id: &str, on: bool) -> Result<(), String> {
        let (manifest, _, _) = self.find(id)?;
        {
            // The switch and the sync it needs, as one: a sync running meanwhile can't put
            // back tools this one takes out.
            let _sync = lock(&self.tool_sync);
            let db = state.db().map_err(|e| e.message)?;
            store::set_enabled(&db, &manifest.id, on).map_err(|e| e.to_string())?;
            drop(db);
            if !on {
                self.forget_drawn(Some(manifest.id.as_str()));
            }
            self.sync_tools_held(state);
        }
        self.jobs.rebuild(state);
        Ok(())
    }

    /// "Delete all local data", step by step as ADR-0013 §5 orders it: stop the scheduler
    /// and revoke every `Host` first; then each add-on's own `delete_all`, with a `Host`
    /// that can only delete its own data; then the host deletes the rest whether or not that
    /// worked. Returns what couldn't be deleted, in the person's words.
    pub async fn delete_all(&self, state: &Arc<AppState>) -> Vec<String> {
        let mut failed = Vec::new();
        self.jobs.stop_for_deletion(state);
        self.forget_drawn(None);
        let loaded: Vec<(Arc<dyn Plugin>, PluginManifest)> = {
            let mut entries = lock(&self.entries);
            for e in entries.iter_mut() {
                e.grants.close();
                if e.not_running.is_none() {
                    e.not_running = Some(NotRunning::DataDeleted);
                }
            }
            entries
                .iter()
                .filter(|e| e.registrations.is_some())
                .map(|e| (Arc::clone(&e.plugin), e.manifest.clone()))
                .collect()
        };
        if let Some(exec) = &state.executor {
            for (_, m) in &loaded {
                exec.remove_plugin(m.id.as_str());
            }
        }
        for (plugin, manifest) in loaded {
            let host = backend::deletion_host(state, &manifest);
            let run = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                backend::guarded(plugin.delete_all(&host)),
            )
            .await;
            match run {
                Ok(Some(Ok(()))) => {}
                Ok(None) => {
                    tracing::warn!(
                        "{} stopped with an internal error while deleting",
                        manifest.id
                    );
                    failed.push(format!("part of {}'s data", manifest.name));
                }
                Ok(Some(Err(e))) => {
                    tracing::warn!("{} couldn't delete its data: {e}", manifest.id);
                    failed.push(format!("part of {}'s data", manifest.name));
                }
                Err(_) => {
                    tracing::warn!("{} didn't finish deleting its data in time", manifest.id);
                    failed.push(format!("part of {}'s data", manifest.name));
                }
            }
        }
        // Then everything the host keeps for add-ons, known to this build or not.
        let st = Arc::clone(state);
        let more = tokio::task::spawn_blocking(move || wipe(&st)).await;
        match more {
            Ok(v) => failed.extend(v),
            Err(_) => failed.push("add-on data".into()),
        }
        failed
    }
}

/// Removes what `plugin` kept from `origin` (its grant was taken away): its memories and
/// held calls holding that content.
fn forget_origin(
    db: &rusqlite::Connection,
    plugin: &PluginId,
    origin: &dn_core::origin::OriginId,
) -> Result<(), String> {
    let items = dn_memory::addon_list(db, plugin.as_str()).map_err(|e| e.to_string())?;
    for (it, _) in items {
        if it.origins.get(origin).is_some() {
            dn_memory::addon_delete(db, plugin.as_str(), &it.id).map_err(|e| e.to_string())?;
        }
    }
    dn_jobs::held::remove_plugin_origin(db, plugin, origin).map_err(|e| e.to_string())?;
    store::remove_plugin_receipts(db, plugin, origin).map_err(|e| e.to_string())?;
    // Its own database (#600) is a file outside this transaction: `set_origin_grant`
    // removes its rows of `origin` after the commit (`db::remove_origin`).
    Ok(())
}

/// Forgets what the person allowed an add-on that's no longer in this build: its consent,
/// scopes and grants. Its data stays (content from a ruled service still follows its
/// rules). Runs at every start while it's missing; idempotent.
fn forget_plugin(db: &rusqlite::Connection, plugin: &str) {
    // What it kept from a service it had a grant for goes with that grant, in one go.
    let r = (|| {
        let id = PluginId::new(plugin).map_err(|e| e.to_string())?;
        let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
        for (origin, _) in store::origin_grants(&tx, &id)? {
            forget_origin(&tx, &id, &origin)?;
            // Its own database's rows go too, right after (`db::retry_pending`).
            store::add_pending_removal(&tx, &id, &origin).map_err(|e| e.to_string())?;
        }
        store::forget_consent(&tx, plugin).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    })();
    if let Err(e) = r {
        tracing::warn!(
            "could not forget the choices of add-on {plugin}, tried again next start: {e}"
        );
    }
}

/// Takes away every add-on's grant for `origin`, whose service is gone with its rules: a
/// new server under the same id asks again (ADR-0022 Amendment A). What the add-ons kept
/// from it went with the service's own removal.
pub fn forget_origin_grants(
    db: &rusqlite::Connection,
    origin: &dn_core::origin::OriginId,
) -> Result<(), String> {
    for p in store::known_plugins(db).map_err(|e| e.to_string())? {
        if let Ok(id) = PluginId::new(&p) {
            store::revoke_origin(db, &id, origin).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// The host's own part of "Delete all" for add-ons: their secrets, settings, consent,
/// ownership, jobs and held calls. Blocking.
pub fn wipe(state: &AppState) -> Vec<String> {
    // The add-on databases first, before the main database's lock is taken: an add-on
    // database's lock is never taken while the main one is held (`db::Dbs`).
    let mut failed = db::delete_every(state);
    let Ok(db) = state.db() else {
        return vec!["add-on data".into()];
    };
    let plugins = store::known_plugins(&db).unwrap_or_default();
    let declared = state.addons.kept_times();
    let mut kept = Vec::new();
    for p in plugins {
        if let Ok(id) = PluginId::new(&p) {
            for key in store::owned(&db, store::Owned::Secret, &id).unwrap_or_default() {
                // Keys are `<add-on id>/<name>`.
                let name = key.rsplit('/').next().unwrap_or(&key);
                let sid = dn_secrets::SecretId::addon(id.as_str(), name);
                // A time record the add-on declared, still holding only a time, stays.
                if declared.get(id.as_str()).is_some_and(|d| d.contains(name))
                    && holds_a_time(state, &sid)
                {
                    kept.push((id.clone(), key.clone()));
                    continue;
                }
                if let Err(e) = state.keys.store.delete(&sid) {
                    tracing::warn!("could not delete an add-on secret: {e}");
                    failed.push("add-on secrets in the system keychain".into());
                }
            }
        }
    }
    if let Err(e) = store::delete_all(&db) {
        tracing::warn!("could not delete add-on settings: {e}");
        failed.push("add-on settings".into());
    }
    // Kept records stay owned, so a later Delete all still finds them once the add-on no
    // longer declares them or is gone. One that can't be tracked is deleted after all.
    for (id, key) in kept {
        if let Err(e) = store::claim(&db, store::Owned::Secret, &key, &id) {
            tracing::warn!("could not keep track of a kept add-on time record: {e}");
            let name = key.rsplit('/').next().unwrap_or(&key);
            if let Err(e) = state
                .keys
                .store
                .delete(&dn_secrets::SecretId::addon(id.as_str(), name))
            {
                tracing::warn!("could not delete an add-on secret: {e}");
                failed.push("add-on secrets in the system keychain".into());
            }
        }
    }
    if let Err(e) = dn_jobs::store::delete_all(&db).and_then(|()| dn_jobs::held::delete_all(&db)) {
        tracing::warn!("could not delete background jobs: {e}");
        failed.push("background jobs and waiting calls".into());
    }
    failed.dedup();
    failed
}

/// Whether the secret `sid` holds only a time (`dn_plugin_api::is_kept_time`). One that
/// can't be read is not kept.
fn holds_a_time(state: &AppState, sid: &dn_secrets::SecretId) -> bool {
    matches!(state.keys.store.get(sid), Ok(Some(v)) if dn_plugin_api::is_kept_time(v.expose()))
}

/// The answer from the consent dialog.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct ConsentAnswer {
    pub allowed: Vec<String>,
    #[serde(default)]
    pub chats_all: bool,
    #[serde(default)]
    pub chats_projects: Vec<dn_core::Id>,
    #[serde(default)]
    pub knowledge_projects: Vec<dn_core::Id>,
    /// A Node's dialog: the services (`mcp:<server>`) whose results the add-on may read there.
    #[serde(default)]
    pub origins: Vec<String>,
}

/// What the list and an add-on's page need to show "Budget reached".
struct BudgetReached {
    at: Option<i64>,
    job_on: BTreeSet<PluginId>,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AddonSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    /// `running`, `off` or `not_running`.
    pub state: &'static str,
    /// Why it isn't running, in words, when `state` is `not_running`.
    pub reason: Option<String>,
    /// Never answered, or a new version asks for more.
    pub needs_consent: bool,
    /// Held calls and "Run now?" questions.
    pub waiting: usize,
    pub has_jobs: bool,
    /// Set when "Local models only" refused its last model run: the warning on its page
    /// and row.
    pub cloud_refused: Option<String>,
    /// `cloud_refused` is the one the "Review…" button answers: the question about the cloud
    /// models of both providers.
    pub cloud_review: bool,
    /// Unix seconds when today's use reached the daily token budget, for an add-on with a job
    /// turned on: its row's "Budget reached" badge and the message on its page.
    pub budget_reached: Option<i64>,
}

fn summary(
    e: &Entry,
    st: &store::AddonState,
    waiting: usize,
    refused: Option<&Refused>,
) -> AddonSummary {
    let state = if e.not_running.is_some() {
        "not_running"
    } else if !st.enabled {
        "off"
    } else {
        "running"
    };
    AddonSummary {
        id: e.manifest.id.to_string(),
        name: e.manifest.name.clone(),
        version: e.manifest.version.clone(),
        state,
        reason: e.not_running.as_ref().map(|r| r.message(&e.manifest.name)),
        needs_consent: e.loaded()
            && (st.asked_version.is_none() || !store::not_asked(st, &e.manifest).is_empty()),
        waiting,
        has_jobs: e.registrations.as_ref().is_some_and(|r| !r.jobs.is_empty()),
        cloud_refused: refused.map(|r| match r {
            Refused::LocalOnly(slot) => cloud_refused_text(&e.manifest.name, slot),
            Refused::Provider { slot, provider } => {
                model::needs_new_consent(&e.manifest.name, slot, provider)
            }
        }),
        cloud_review: matches!(refused, Some(Refused::Provider { .. })),
        budget_reached: None,
    }
}

/// One permission on the add-on's page or in the consent dialog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PermissionView {
    pub permission: &'static str,
    pub asked: bool,
    pub allowed: bool,
    /// For `tools.call`: the tools the add-on listed.
    pub tools: Vec<String>,
    /// For `network`: the hosts the add-on listed.
    pub hosts: Vec<String>,
}

/// The tools of an add-on, in its order, with who marked each "always ask first". An
/// add-on's own mark shows as such and wins; the person's is theirs to undo.
fn tool_views(
    state: &AppState,
    plugin: &PluginId,
    regs: Option<&dn_plugin_api::Registrations>,
) -> Result<Vec<AddonToolView>, String> {
    let Some(regs) = regs else {
        return Ok(Vec::new());
    };
    let settings = state.settings().map_err(|e| e.message)?;
    Ok(regs
        .tools
        .iter()
        .map(|t| {
            let by_you = settings
                .tool_overrides
                .get(&plugin.tool_capability_id(&t.decl.name))
                .is_some_and(|o| o.approval_required);
            let by = if t.decl.approval_required {
                Some(ToolMark::Addon)
            } else {
                by_you.then_some(ToolMark::You)
            };
            AddonToolView {
                name: t.decl.name.clone(),
                description: t.decl.description.clone(),
                tier: t.decl.risk,
                approval_required: by.is_some(),
                approval_required_by: by,
            }
        })
        .collect())
}

/// An add-on's page.
#[derive(Clone, Debug, Serialize)]
pub struct AddonDetail {
    pub summary: AddonSummary,
    pub permissions: Vec<PermissionView>,
    /// The connected services whose content it may read: one switch each (Amendment A).
    pub origins: Vec<OriginView>,
    pub chats_all: bool,
    pub chats_projects: Vec<dn_core::Id>,
    pub knowledge_projects: Vec<dn_core::Id>,
    /// The tools it gives models to call, with who marked each "always ask first" (#740).
    pub tools: Vec<AddonToolView>,
    pub jobs: Vec<jobs::JobView>,
    pub held: Vec<jobs::HeldView>,
    /// "Local models only" for its use of the person's models (#272).
    pub models_local_only: bool,
    /// The cloud consent names both the Chat and the Background model's providers (the
    /// help under "Local models only" says which).
    pub cloud_covers_background: bool,
}

/// A tool an add-on adds, as its page shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AddonToolView {
    pub name: String,
    pub description: String,
    /// The tier the add-on declared: its claim.
    pub tier: dn_core::capability::RiskTier,
    /// It always needs a fresh approval (ADR-0013 §9.4).
    pub approval_required: bool,
    /// Who marked it: the person (can undo), or the add-on's own code (can't be undone here).
    pub approval_required_by: Option<ToolMark>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolMark {
    You,
    Addon,
}

/// One consent dialog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConsentRequest {
    pub id: String,
    pub name: String,
    pub version: String,
    /// First start (true) or a new version asking for more (false).
    pub first: bool,
    pub permissions: Vec<PermissionView>,
    /// Services with data rules that its tools reach, to be asked with the rest.
    pub origins: Vec<OriginView>,
}

/// A connected service with data rules whose content an add-on may be allowed to read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OriginView {
    pub origin: String,
    pub service: String,
    pub granted: bool,
    /// Why a row stands as it does ("Removed from ‹Node›"), when it isn't an ordinary offer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// False for a grant in force that nothing the add-on asks for reaches any more: it is
    /// shown so it isn't dropped unseen, and it can't be kept.
    pub keepable: bool,
}

/// Whether the tool pattern `pattern` (an exact id or a prefix ending in `*`) can match a
/// tool of tool server `server`.
pub(crate) fn pattern_reaches(pattern: &str, server: &str) -> bool {
    // A tool of `server` is `mcp.<server>.<tool>`, and a tool's own name has no dot, so what
    // follows the probe must have none: `mcp.a.b.x` is a tool of `a.b`, not of `a`.
    let probe = format!("mcp.{server}.");
    let own = |rest: &str| !rest.contains('.');
    match pattern.strip_suffix('*') {
        Some(prefix) => prefix
            .strip_prefix(&probe)
            .map_or_else(|| probe.starts_with(prefix), own),
        None => pattern.strip_prefix(&probe).is_some_and(own),
    }
}

/// Whether the add-on's `tools.call` patterns can reach a tool of the service `origin`
/// (`mcp:<server>`).
fn reaches(manifest: &dn_plugin_api::PluginManifest, origin: &dn_core::origin::OriginId) -> bool {
    let Some(server) = origin.as_str().strip_prefix("mcp:") else {
        return false;
    };
    manifest
        .tool_patterns()
        .iter()
        .any(|p| pattern_reaches(p, server))
}

/// The ruled services (`data_rules`) whose tools `manifest` lists, plus any it holds a grant
/// for, so a grant can always be taken away. `reached_only` is false for the consent
/// dialog, which lists only what its tools reach.
fn origin_rows(
    state: &AppState,
    manifest: &dn_plugin_api::PluginManifest,
    with_granted: bool,
) -> Result<Vec<OriginView>, String> {
    let settings = state.settings().map_err(|e| e.message)?;
    let db = state.db().map_err(|e| e.message)?;
    let held: Vec<String> = if with_granted {
        store::origin_grants(&db, &manifest.id)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|(o, _)| o.to_string())
            .collect()
    } else {
        Vec::new()
    };
    let mut out: Vec<OriginView> = Vec::new();
    for origin in settings.data_rules.keys() {
        if !origin.starts_with("mcp:") {
            continue;
        }
        let offered = manifest.ruled_origins_reviewed
            && reaches(
                manifest,
                &dn_core::origin::OriginId::new(origin).map_err(|e| e.to_string())?,
            );
        if !offered && !held.contains(origin) {
            continue;
        }
        let id = dn_core::origin::OriginId::new(origin).map_err(|e| e.to_string())?;
        out.push(OriginView {
            origin: origin.clone(),
            service: crate::origins::service_name(&settings, &id),
            granted: store::has_origin_grant(&db, &manifest.id, &id).map_err(|e| e.to_string())?,
            note: None,
            keepable: true,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
pub mod views;
