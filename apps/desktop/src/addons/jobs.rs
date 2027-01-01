//! Add-on background jobs in the desktop app, on `dn-jobs` (ADR-0013 §2). This module only
//! connects the app to `dn-jobs`: the scheduler, missed runs, the held-approvals queue and
//! run history are all there.
//!
//! - Jobs at a time of day follow this computer's time zone, daylight saving included
//!   (#299, [`AppClock`]). The scheduler starts only once the zone is read
//!   ([`Jobs::start`]); if it can't be read, no job runs and the window says so, rather
//!   than running at the wrong local time.
//! - Only jobs of add-ons that are loaded, turned on and hold `jobs` are scheduled. Each
//!   job is still off until the person turns it on (dn-jobs' default).
//! - The app has no Node here, so held calls and "Run it now?" questions are answered in
//!   this window only ([`WindowOnly`]).

use super::{Addons, backend};
use crate::state::AppState;
use dn_jobs::JobKey;
use dn_jobs::held::{self, AnswerVerifier, HeldApproval, HoldRequest};
use dn_jobs::scheduler::{Clock, Event, JobHost, ScheduledJob, Scheduler};
use dn_jobs::store::{self, Outcome, RunRecord};
use dn_jobs::zone::Zone;
use dn_plugin_api::{
    BoxFuture, Caller, JobContext, LocalTime, MissedRunRule, Permission, PluginError, PluginId,
    Registrations, Schedule,
};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use tokio::sync::Notify;

/// Who answers in the app's own window.
pub const WINDOW: &str = "this-window";

/// The app with no Node: answers come from its own window, unsigned.
pub struct WindowOnly;

impl AnswerVerifier for WindowOnly {
    fn verify(
        &self,
        answered_by: &str,
        _message: &[u8],
        signature: Option<&[u8]>,
    ) -> Result<(), String> {
        if answered_by == WINDOW && signature.is_none() {
            Ok(())
        } else {
            Err("only this window can answer here".into())
        }
    }
}

/// Unix seconds now.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Where the clock reads the time zone from: the system's ([`Zone::system`]), or a test's.
pub type ZoneSource = dyn Fn() -> Result<Zone, String> + Send + Sync;

/// The time, and this computer's time zone with its daylight-saving rules.
///
/// The zone is read again at every scheduler tick (jiff re-reads the system's at most every
/// 5 minutes), so a job at 07:00 stays at 07:00 local time after the clocks change or the
/// person moves to another zone. If reading it fails later, the zone read last stays and
/// the failure is logged once.
pub struct AppClock {
    zone: RwLock<Zone>,
    source: Box<ZoneSource>,
    failed: Mutex<Option<String>>,
}

impl AppClock {
    /// Reads the zone once; an error when it can't be read.
    pub fn new(source: Box<ZoneSource>) -> Result<Self, String> {
        let zone = source()?;
        Ok(Self {
            zone: RwLock::new(zone),
            source,
            failed: Mutex::new(None),
        })
    }

    fn refresh(&self) {
        match (self.source)() {
            Ok(z) => {
                *self.zone.write().unwrap_or_else(|p| p.into_inner()) = z;
                *lock(&self.failed) = None;
            }
            Err(e) => {
                let mut failed = lock(&self.failed);
                if failed.as_deref() != Some(e.as_str()) {
                    tracing::warn!("add-on jobs: {e}; keeping the time zone read last");
                    *failed = Some(e);
                }
            }
        }
    }

    fn zone(&self) -> std::sync::RwLockReadGuard<'_, Zone> {
        self.zone.read().unwrap_or_else(|p| p.into_inner())
    }
}

impl Clock for AppClock {
    fn now(&self) -> i64 {
        self.refresh();
        now()
    }

    fn time_zone(&self) -> Option<String> {
        self.zone().name().map(str::to_owned)
    }
}

impl LocalTime for AppClock {
    fn to_local(&self, utc: i64) -> i64 {
        self.zone().to_local(utc)
    }

    fn to_utc(&self, local: i64) -> i64 {
        self.zone().to_utc(local)
    }
}

struct Running {
    scheduler: Arc<Scheduler>,
    stop: Arc<Notify>,
}

/// The jobs side of the registry.
#[derive(Default)]
pub struct Jobs {
    /// Set once the time zone is read ([`Jobs::start`]).
    clock: OnceLock<Arc<AppClock>>,
    /// Set by "Delete all local data": nothing is scheduled again until restart.
    deleted: AtomicBool,
    running: Mutex<Option<Running>>,
    notify_ui: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// What a job needs before it can be turned on and the words the UI shows for it.
pub const BUDGET_REQUIRED: &str = "Set a daily token budget before turning on a job, so background jobs can't use more than you planned.";

/// The least a daily token budget can be; the window's field uses the same number.
pub const MIN_BUDGET: u64 = 1_000;

/// The daily token budget as Settings › Add-ons shows it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct BudgetView {
    /// The limit, or `None` when none is set.
    pub tokens: Option<u64>,
    /// Tokens all jobs used today (the person's local day).
    pub used_today: u64,
    /// The most the jobs used on one day in the last 7 days, shown as a hint; `None` when
    /// they used nothing.
    pub suggested: Option<u64>,
    /// Unix seconds when today's use reached the limit, once it has.
    pub reached_at: Option<i64>,
}

fn jobs_db(state: &AppState) -> Result<Arc<Mutex<Connection>>, String> {
    state
        .jobs_db
        .clone()
        .ok_or_else(|| "Background jobs aren't available.".to_owned())
}

fn err(e: dn_jobs::JobsError) -> String {
    e.to_string()
}

impl Jobs {
    /// Tells the UI something changed (set by the app at start).
    /// The cancel token of `key`'s current run, if it's running.
    pub fn cancel_token(&self, key: &JobKey) -> Option<dn_plugin_api::CancelToken> {
        self.scheduler()?.current_cancel(key)
    }

    /// Today as the job budget counts days (the person's time zone), once the job clock runs.
    pub fn local_day_now(&self) -> Option<i64> {
        self.clock
            .get()
            .map(|c| dn_jobs::budget::local_day(now(), c.as_ref()))
    }

    /// What `plugin`'s jobs used over the last `days` local days, today included, in the
    /// person's time zone; `None` until the job clock runs.
    pub fn usage_of(
        &self,
        conn: &rusqlite::Connection,
        plugin: &dn_plugin_api::PluginId,
        days: u32,
    ) -> Option<dn_jobs::Result<Vec<dn_jobs::budget::DayUsage>>> {
        let clock = self.clock.get()?;
        let today = dn_jobs::budget::local_day(now(), clock.as_ref());
        let from = today - i64::from(days.max(1)) + 1;
        Some(dn_jobs::budget::usage_for_plugin(
            conn,
            plugin,
            from,
            today,
            clock.as_ref(),
        ))
    }

    pub fn on_change(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.notify_ui) = Some(f);
    }

    pub(crate) fn changed(&self) {
        if let Some(f) = lock(&self.notify_ui).clone() {
            f();
        }
    }

    /// Reads this computer's time zone and starts the scheduler. Later calls do nothing.
    /// An error, and no jobs, when the zone can't be read.
    pub fn start(&self, state: &Arc<AppState>) -> Result<(), String> {
        self.start_with(state, Box::new(Zone::system))
    }

    pub(crate) fn start_with(
        &self,
        state: &Arc<AppState>,
        source: Box<ZoneSource>,
    ) -> Result<(), String> {
        if self.clock.get().is_some() {
            return Ok(());
        }
        let clock = Arc::new(AppClock::new(source)?);
        if self.clock.set(clock).is_ok() {
            self.rebuild(state);
        }
        Ok(())
    }

    fn scheduler(&self) -> Option<Arc<Scheduler>> {
        lock(&self.running)
            .as_ref()
            .map(|r| Arc::clone(&r.scheduler))
    }

    /// Stops the current scheduler and starts one with the jobs that may run now: of
    /// add-ons that are loaded, turned on and hold `jobs`.
    pub fn rebuild(&self, state: &Arc<AppState>) {
        if let Some(r) = lock(&self.running).take() {
            r.scheduler.cancel_current();
            r.stop.notify_one();
        }
        let Some(clock) = self.clock.get().cloned() else {
            return;
        };
        if self.deleted.load(Ordering::SeqCst) {
            return;
        }
        let Ok(db) = jobs_db(state) else {
            return;
        };
        let Ok(app_db) = state.db() else {
            return;
        };
        let mut scheduled = Vec::new();
        for (manifest, _, regs) in state.addons.loaded() {
            let ok = super::store::state(&app_db, &manifest.id)
                .is_ok_and(|s| s.enabled && s.allowed.contains(&Permission::Jobs));
            if !ok {
                continue;
            }
            for j in &regs.jobs {
                scheduled.push(ScheduledJob {
                    key: JobKey::new(manifest.id.clone(), j.decl.id.clone()),
                    decl: j.decl.clone(),
                });
            }
        }
        drop(app_db);
        if scheduled.is_empty() {
            return;
        }
        let host = Arc::new(AppJobHost {
            state: Arc::downgrade(state),
        });
        let scheduler = Arc::new(Scheduler::new(host, scheduled, db, clock as Arc<dyn Clock>));
        let stop = Arc::new(Notify::new());
        *lock(&self.running) = Some(Running {
            scheduler: Arc::clone(&scheduler),
            stop: Arc::clone(&stop),
        });
        tauri::async_runtime::spawn(async move {
            if let Err(e) = scheduler.run(&stop).await {
                tracing::warn!("background jobs stopped: {e}");
            }
        });
    }

    /// "Delete all local data": stop the running job and the loop, and schedule nothing
    /// again until restart.
    pub fn stop_for_deletion(&self, _state: &Arc<AppState>) {
        self.deleted.store(true, Ordering::SeqCst);
        if let Some(r) = lock(&self.running).take() {
            r.scheduler.cancel_current();
            r.stop.notify_one();
        }
    }

    /// Whether a background job is running now.
    pub fn is_running(&self) -> bool {
        self.scheduler().is_some_and(|s| s.is_running())
    }

    /// Pause all background jobs.
    pub fn set_paused(&self, state: &AppState, paused: bool) -> Result<(), String> {
        match self.scheduler() {
            Some(s) => s.set_paused(paused).map_err(err)?,
            None => {
                let db = jobs_db(state)?;
                store::set_paused(&lock(&db), paused).map_err(err)?;
            }
        }
        self.changed();
        Ok(())
    }

    pub fn paused(&self, state: &AppState) -> Result<bool, String> {
        let db = jobs_db(state)?;
        store::paused(&lock(&db)).map_err(err)
    }

    /// The daily token budget (ADR-0013, #314) and today's use of it.
    pub fn budget(&self, state: &AppState) -> Result<BudgetView, String> {
        let db = jobs_db(state)?;
        let conn = lock(&db);
        let tokens = dn_jobs::budget::daily_budget(&conn).map_err(err)?;
        // Days are the person's local days; before the job clock runs there is no usage.
        let Some(today) = self.local_day_now() else {
            return Ok(BudgetView {
                tokens,
                used_today: 0,
                suggested: None,
                reached_at: None,
            });
        };
        let used_today = dn_jobs::budget::used(&conn, today).map_err(err)?;
        let mut most = 0;
        for day in today - 6..=today {
            most = most.max(dn_jobs::budget::used(&conn, day).map_err(err)?);
        }
        let reached_at = match tokens {
            Some(t) if used_today >= t => {
                let day_start = self
                    .clock
                    .get()
                    .map_or(0, |c| LocalTime::to_utc(c.as_ref(), today * 86_400));
                dn_jobs::budget::reached_at(&conn, today, day_start, t).map_err(err)?
            }
            _ => None,
        };
        Ok(BudgetView {
            tokens,
            used_today,
            suggested: (most > 0).then_some(most),
            reached_at,
        })
    }

    /// Sets the daily token budget, or removes it with `None` (jobs already on keep running
    /// without a limit; turning one on again needs a budget).
    pub fn set_budget(&self, state: &AppState, tokens: Option<u64>) -> Result<(), String> {
        if tokens.is_some_and(|t| t < MIN_BUDGET) {
            return Err(format!(
                "The daily token budget must be at least {MIN_BUDGET} tokens."
            ));
        }
        let db = jobs_db(state)?;
        dn_jobs::budget::set_daily_budget(&lock(&db), tokens).map_err(err)?;
        if let Some(s) = self.scheduler() {
            s.wake();
        }
        self.changed();
        Ok(())
    }

    /// Turn one job on or off.
    pub fn set_enabled(&self, state: &AppState, key: &JobKey, on: bool) -> Result<(), String> {
        owned_job(state, key)?;
        // One rule for every add-on: no job runs without a daily token budget, so background
        // jobs can't use more than the person planned. Turning one off needs none.
        if on && self.budget(state)?.tokens.is_none() {
            return Err(BUDGET_REQUIRED.to_owned());
        }
        match self.scheduler() {
            Some(s) => s.set_enabled(key, on).map_err(err)?,
            None => {
                let db = jobs_db(state)?;
                let now = now();
                store::set_enabled(&lock(&db), key, on, now).map_err(err)?;
            }
        }
        self.changed();
        Ok(())
    }

    /// The person's missed-run rule for a job (`None`: the add-on's proposal).
    pub fn set_missed_rule(
        &self,
        state: &AppState,
        key: &JobKey,
        rule: Option<MissedRunRule>,
    ) -> Result<(), String> {
        owned_job(state, key)?;
        if let Some(r) = &rule {
            r.validate().map_err(|e| e.message)?;
        }
        let db = jobs_db(state)?;
        store::set_missed_rule(&lock(&db), key, rule).map_err(err)?;
        if let Some(s) = self.scheduler() {
            s.wake();
        }
        self.changed();
        Ok(())
    }

    /// "Run it now?": Run now or Skip.
    pub async fn answer_question(
        &self,
        state: &AppState,
        key: &JobKey,
        run_now: bool,
    ) -> Result<(), String> {
        owned_job(state, key)?;
        let s = self
            .scheduler()
            .ok_or_else(|| "Background jobs aren't running.".to_owned())?;
        s.answer_question(key, run_now).await.map_err(err)?;
        self.changed();
        Ok(())
    }

    /// The person allowed or refused a held call, for the exact arguments the window showed.
    /// An allowed call then runs, once, with that answer as its approval.
    pub async fn answer_held(
        &self,
        state: &Arc<AppState>,
        id: dn_core::Id,
        approve: bool,
        arguments_sha256: String,
    ) -> Result<(), String> {
        let db = jobs_db(state)?;
        let now = now();
        held::answer(
            &lock(&db),
            &WindowOnly,
            &held::Answer {
                approval: id,
                approve,
                arguments_sha256,
                answered_by: WINDOW.into(),
                signature: None,
            },
            now,
        )
        .map_err(err)?;
        self.changed();
        if !approve {
            return Ok(());
        }
        let call = held::take_approved(&lock(&db), id, now).map_err(err)?;
        let result = run_approved(state, call).await;
        held::finish(&lock(&db), id, result.clone()).map_err(err)?;
        self.changed();
        result
    }

    /// The person dismissed a held call: it won't run.
    pub fn dismiss_held(&self, state: &AppState, id: dn_core::Id) -> Result<(), String> {
        let db = jobs_db(state)?;
        held::dismiss(&lock(&db), id).map_err(err)?;
        self.changed();
        Ok(())
    }
}

/// Refuses a job key no loaded add-on owns.
fn owned_job(state: &AppState, key: &JobKey) -> Result<(), String> {
    let db = state.db().map_err(|e| e.message)?;
    match super::store::owner(&db, super::store::Owned::Job, &key.to_string()) {
        Ok(Some(o)) if o == key.plugin.as_str() => Ok(()),
        _ => Err(format!("There is no background job `{key}`.")),
    }
}

/// Runs a held call the person allowed: through the executor, with this answer as its only
/// approval for this one call. A tool that always needs a fresh approval (ADR-0013 §9.4)
/// runs with the one-time approval made from this answer; "run without asking" never
/// counts for it.
async fn run_approved(state: &Arc<AppState>, approved: held::Approved) -> Result<(), String> {
    let call: &HeldApproval = &approved;
    // What was turned off since the call was held takes effect now too: the add-on must
    // still be running and on, and still hold `tools.call` for a tool that isn't its own.
    let plugin = &call.job.plugin.clone();
    let (manifest, _, _) = state
        .addons
        .loaded()
        .into_iter()
        .find(|(m, _, _)| &m.id == plugin)
        .ok_or_else(|| "The add-on isn't running, so the call wasn't run.".to_owned())?;
    let st = super::store::state(&*state.db().map_err(|e| e.message)?, plugin)
        .map_err(|e| e.to_string())?;
    if !st.enabled {
        return Err(format!("{} is off, so the call wasn't run.", manifest.name));
    }
    let own = call
        .tool
        .strip_prefix(&format!("plugin.{plugin}."))
        .is_some_and(|n| !n.contains('.'));
    if !own && !st.allowed.contains(&Permission::ToolsCall) {
        return Err(format!(
            "{} can't use other tools any more, so the call wasn't run.",
            manifest.name
        ));
    }
    let exec = state
        .executor
        .clone()
        .ok_or_else(|| "Tools aren't available.".to_owned())?;
    // A connected service's tool runs for an add-on only while it has the grant (ADR-0022
    // Amendment A): taken away since the call was held, it doesn't run.
    {
        let settings = state.settings().map_err(|e| e.message)?;
        let db = state.db().map_err(|e| e.message)?;
        if let Some(origin) = exec.origin_for(&call.tool)
            && !super::store::has_origin_grant(&db, plugin, &origin).map_err(|e| e.to_string())?
        {
            return Err(format!(
                "{} may no longer read {}, so the call wasn't run.",
                manifest.name, call.tool
            ));
        }
        // Its arguments hold what the run that queued it read: that needs the grant still.
        if let Some(o) = backend::missing_grant(&db, &settings, plugin, &call.origins) {
            return Err(format!(
                "{} may no longer read {}, so the call wasn't run.",
                manifest.name,
                crate::origins::service_name(&settings, &o)
            ));
        }
    }
    let name = state
        .addons
        .with_entry(&call.job.plugin, |e| e.manifest.name.clone())
        .ok_or_else(|| "The add-on is gone.".to_owned())?;
    let run = call.run;
    let (call, tc, token) = exec
        .approval_for_held(approved)
        .map_err(|e| e.to_string())?;
    let ctx = dn_tools::CallContext::for_plugin(
        call.run,
        dn_tools::PluginCall {
            plugin_id: call.job.plugin.to_string(),
            name,
            // The job's own tier (ADR-0013 §9.1); declared without one: today's access.
            max_tier: state
                .addons
                .loaded()
                .into_iter()
                .find(|(m, _, _)| &m.id == plugin)
                .and_then(|(_, _, r)| {
                    r.jobs
                        .iter()
                        .find(|j| j.decl.id == call.job.job)
                        .map(|j| j.decl.tier)
                })
                .ok_or_else(|| "The job is gone, so the call wasn't run.".to_owned())?
                .unwrap_or(dn_core::capability::RiskTier::Sensitive),
            job: Some(dn_tools::JobCall {
                id: call.job.job.clone(),
                name: call.job.job.clone(),
                auto_tools: vec![call.tool.clone()],
            }),
        },
        Vec::new(),
    )
    .with_approval(token)
    // An add-on tool it calls starts with what the run that queued it read.
    .with_origins(call.origins.clone());
    let result = exec
        .execute(&ctx, &tc)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string());
    // Unused (a tool outside the class runs on its "run without asking" choice): gone.
    exec.revoke_held_approval(run, call.id);
    result
}

/// Refuses to hold a call whose arguments hold content of a ruled service the add-on has
/// no grant for (any more), or of a revoked generation. Run it in the write's transaction,
/// so a grant taken away meanwhile can't slip between the check and the write.
fn holdable(
    conn: &rusqlite::Connection,
    caller: &Caller,
    taint: &dn_core::origin::Origins,
) -> Result<(), PluginError> {
    if taint.is_empty() {
        return Ok(());
    }
    let settings = crate::settings::load(conn).map_err(|e| PluginError::failed(e.to_string()))?;
    if let Some(o) = backend::missing_grant(conn, &settings, &caller.plugin_id, taint) {
        return Err(PluginError::not_allowed(format!(
            "{} may no longer read {}, so this wasn't held",
            caller.plugin_name,
            crate::origins::service_name(&settings, &o)
        )));
    }
    dn_store::retention::check_writable(conn, taint).map_err(|_| {
        PluginError::not_allowed("Access to a service this run read from ended, so it wasn't held")
    })
}

fn immediate(conn: &rusqlite::Connection) -> Result<rusqlite::Transaction<'_>, PluginError> {
    rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| PluginError::failed(e.to_string()))
}

/// Holds a job's tool call for the person (the app's part of `HostBackend::call_tool`).
pub(crate) fn hold_tool(
    state: &AppState,
    caller: &Caller,
    job_id: &str,
    tool: &str,
    arguments: &serde_json::Value,
    taint: &dn_core::origin::Origins,
) -> Result<(), PluginError> {
    let db = jobs_db(state).map_err(PluginError::unavailable)?;
    let summary = state
        .executor
        .as_ref()
        .and_then(|e| e.resolve(tool))
        .map(|c| c.title.unwrap_or(c.tool_name))
        .unwrap_or_else(|| tool.to_owned());
    // The call keeps what its run read (ADR-0022 §2), checked in the same transaction.
    let conn = lock(&db);
    let tx = immediate(&conn)?;
    holdable(&tx, caller, taint)?;
    held::hold_tagged(
        &tx,
        &HoldRequest {
            job: JobKey::new(caller.plugin_id.clone(), job_id),
            run: caller.run,
            tool: tool.to_owned(),
            arguments: arguments.clone(),
            summary,
        },
        taint,
        None,
        now(),
    )
    .map_err(|e| PluginError::failed(e.to_string()))?;
    tx.commit()
        .map_err(|e| PluginError::failed(e.to_string()))?;
    drop(conn);
    state.addons.jobs.changed();
    Ok(())
}

/// A held call as the add-on sees it (ADR-0013 §9.2).
fn held_call(h: HeldApproval) -> Result<dn_plugin_api::HeldCall, PluginError> {
    let arguments =
        serde_json::from_str(&h.arguments).map_err(|e| PluginError::failed(e.to_string()))?;
    Ok(dn_plugin_api::HeldCall::new(
        h.id,
        h.tool,
        arguments,
        h.summary,
        h.created_at,
        h.replaces,
    ))
}

/// What an add-on is told when the queue refuses a withdrawal or a replacement.
fn held_error(e: dn_jobs::JobsError) -> PluginError {
    use dn_jobs::JobsError as E;
    match e {
        E::UnknownApproval => PluginError::not_allowed("There is no held call with that id"),
        E::NotHeld | E::Expired | E::Withdrawn { .. } => {
            PluginError::not_allowed(format!("That call isn't waiting any more: {e}"))
        }
        other => PluginError::failed(other.to_string()),
    }
}

/// The add-on's own calls waiting for the person's answer, each with the origins of what
/// its arguments hold.
pub(crate) fn held_of_addon(
    state: &AppState,
    plugin: &PluginId,
) -> Result<Vec<(dn_plugin_api::HeldCall, dn_core::origin::Origins)>, PluginError> {
    let db = jobs_db(state).map_err(PluginError::unavailable)?;
    let now = now();
    held::waiting_for(&lock(&db), plugin, now)
        .map_err(held_error)?
        .into_iter()
        .map(|h| {
            let origins = h.origins.clone();
            held_call(h).map(|c| (c, origins))
        })
        .collect()
}

/// The add-on takes back its own held call.
pub(crate) fn withdraw_held(
    state: &AppState,
    plugin: &PluginId,
    id: dn_core::Id,
) -> Result<(), PluginError> {
    let db = jobs_db(state).map_err(PluginError::unavailable)?;
    let now = now();
    held::withdraw(&lock(&db), plugin, id, now).map_err(held_error)?;
    state.addons.jobs.changed();
    Ok(())
}

/// The add-on replaces its own held call with new arguments. The handler must be allowed
/// to call the tool itself (ADR-0013 §9.1): replacing is asking for the call again.
pub(crate) fn replace_held(
    state: &AppState,
    caller: &Caller,
    id: dn_core::Id,
    arguments: serde_json::Value,
    taint: &dn_core::origin::Origins,
) -> Result<dn_plugin_api::HeldCall, PluginError> {
    let db = jobs_db(state).map_err(PluginError::unavailable)?;
    let now = now();
    let conn = lock(&db);
    let current = held::get(&conn, id).map_err(held_error)?;
    if current.job.plugin != caller.plugin_id {
        return Err(held_error(dn_jobs::JobsError::UnknownApproval));
    }
    let tier = state
        .executor
        .as_ref()
        .and_then(|e| e.call_tier(&current.tool))
        .ok_or_else(|| PluginError::not_allowed(format!("No tool `{}`", current.tool)))?;
    if tier > caller.max_tool_tier {
        return Err(PluginError::new(
            dn_plugin_api::ErrorKind::TierLimit,
            format!(
                "{} can't ask for this call from here: it changes more than this part may",
                caller.plugin_name
            ),
        ));
    }
    let tx = immediate(&conn)?;
    holdable(&tx, caller, taint)?;
    let new = held::replace_tagged(&tx, &caller.plugin_id, id, &arguments, taint, now)
        .map_err(held_error)?;
    tx.commit()
        .map_err(|e| PluginError::failed(e.to_string()))?;
    drop(conn);
    state.addons.jobs.changed();
    held_call(new)
}

/// Held calls and "Run it now?" questions, per add-on.
pub fn waiting_counts(state: &AppState) -> HashMap<String, usize> {
    let mut out = HashMap::new();
    let Ok(db) = jobs_db(state) else {
        return out;
    };
    let conn = lock(&db);
    let now = now();
    for h in held::waiting(&conn, now).unwrap_or_default() {
        *out.entry(h.job.plugin.to_string()).or_default() += 1;
    }
    for q in store::questions(&conn).unwrap_or_default() {
        *out.entry(q.job.plugin.to_string()).or_default() += 1;
    }
    out
}

/// What a job's runs used on one local day, for the add-on's page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DayUsageView {
    /// The local calendar day, as days since 1970-01-01.
    pub day: i64,
    /// Runs that started that day (a skip isn't a run).
    pub runs: u64,
    pub tokens: u64,
}

/// How many days of use an add-on's page shows.
pub const USAGE_DAYS: u32 = 7;

/// One job on the add-on's page.
#[derive(Clone, Debug, Serialize)]
pub struct JobView {
    pub id: String,
    pub name: String,
    pub schedule: Schedule,
    pub enabled: bool,
    /// The rule in force, and whether it is the add-on's proposal.
    pub missed_rule: MissedRunRule,
    pub missed_rule_is_default: bool,
    pub proposed_rule: MissedRunRule,
    pub last_success: Option<i64>,
    /// Newest first, at most 20.
    pub history: Vec<RunRecord>,
    /// "Run it now?", if one is waiting.
    pub question: Option<QuestionView>,
    pub running: bool,
    /// The last [`USAGE_DAYS`] local days, newest first, today included; a day with no use
    /// is there with zeros. Empty before the job clock runs.
    pub usage: Vec<DayUsageView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct QuestionView {
    pub scheduled_for: i64,
    pub missed: u64,
}

/// A held call on the add-on's page.
#[derive(Clone, Debug, Serialize)]
pub struct HeldView {
    pub id: dn_core::Id,
    pub job_id: String,
    pub tool: String,
    pub summary: String,
    /// The exact arguments, as stored.
    pub arguments: String,
    pub arguments_sha256: String,
    pub created_at: i64,
}

pub fn views(
    state: &AppState,
    plugin: &PluginId,
    regs: &Registrations,
) -> Result<Vec<JobView>, String> {
    if regs.jobs.is_empty() {
        return Ok(Vec::new());
    }
    let db = jobs_db(state)?;
    let conn = lock(&db);
    let questions = store::questions(&conn).map_err(err)?;
    let today = state.addons.jobs.local_day_now();
    let used = state
        .addons
        .jobs
        .usage_of(&conn, plugin, USAGE_DAYS)
        .transpose()
        .map_err(err)?
        .unwrap_or_default();
    regs.jobs
        .iter()
        .map(|j| {
            let usage = today.map_or_else(Vec::new, |today| {
                (0..i64::from(USAGE_DAYS))
                    .map(|back| {
                        let day = today - back;
                        let u = used.iter().find(|u| u.job_id == j.decl.id && u.day == day);
                        DayUsageView {
                            day,
                            runs: u.map_or(0, |u| u.runs),
                            tokens: u.map_or(0, |u| u.tokens),
                        }
                    })
                    .collect()
            });
            let key = JobKey::new(plugin.clone(), j.decl.id.clone());
            let st = store::job_state(&conn, &key).map_err(err)?;
            let history = store::history(&conn, &key, 20).map_err(err)?;
            Ok(JobView {
                id: j.decl.id.clone(),
                name: j.decl.name.clone(),
                schedule: j.decl.schedule,
                enabled: st.enabled,
                missed_rule: st.missed_rule.unwrap_or(j.decl.missed_run),
                missed_rule_is_default: st.missed_rule.is_none(),
                proposed_rule: j.decl.missed_run,
                last_success: st.last_success,
                running: history
                    .first()
                    .is_some_and(|r| r.outcome == Outcome::Running),
                history,
                question: questions
                    .iter()
                    .find(|q| q.job == key)
                    .map(|q| QuestionView {
                        scheduled_for: q.scheduled_for,
                        missed: q.missed,
                    }),
                usage,
            })
        })
        .collect()
}

/// Whether any of `plugin`'s jobs is turned on.
pub fn any_on(state: &AppState, plugin: &PluginId, regs: &Registrations) -> bool {
    let Ok(db) = jobs_db(state) else {
        return false;
    };
    let conn = lock(&db);
    regs.jobs.iter().any(|j| {
        store::job_state(&conn, &JobKey::new(plugin.clone(), j.decl.id.clone()))
            .is_ok_and(|s| s.enabled)
    })
}

pub fn held_for(state: &AppState, plugin: &PluginId) -> Result<Vec<HeldView>, String> {
    let Ok(db) = jobs_db(state) else {
        return Ok(Vec::new());
    };
    let now = now();
    let all = held::waiting(&lock(&db), now).map_err(err)?;
    Ok(all
        .into_iter()
        .filter(|h| &h.job.plugin == plugin)
        .map(|h| HeldView {
            id: h.id,
            job_id: h.job.job,
            tool: h.tool,
            summary: h.summary,
            arguments: h.arguments,
            arguments_sha256: h.arguments_sha256,
            created_at: h.created_at,
        })
        .collect())
}

/// dn-jobs' host: runs a job by building the add-on's `Host` and calling its handler.
struct AppJobHost {
    state: Weak<AppState>,
}

impl JobHost for AppJobHost {
    fn run_job<'a>(
        &'a self,
        job: &'a JobKey,
        ctx: &'a JobContext,
    ) -> BoxFuture<'a, Result<dn_plugin_api::JobOutcome, PluginError>> {
        Box::pin(async move {
            let state = self
                .state
                .upgrade()
                .ok_or_else(|| PluginError::unavailable("Almend is closing"))?;
            let found = state
                .addons
                .loaded()
                .into_iter()
                .find(|(m, _, _)| m.id == job.plugin)
                .and_then(|(m, g, r)| {
                    r.jobs
                        .iter()
                        .find(|j| j.decl.id == job.job)
                        .map(|j| (m, g, j.decl.tier, Arc::clone(&j.handler)))
                });
            let Some((manifest, grants, tier, handler)) = found else {
                return Err(PluginError::unavailable("The add-on isn't running"));
            };
            let (host, backend) =
                Addons::job_host(&state, &manifest, grants, &job.job, tier, ctx.run);
            match backend::guarded(handler.run(&host, ctx)).await {
                // The run's error is kept with the run (`jobs_runs`), which holds no origins:
                // a run that read a ruled service keeps no text of it there.
                Some(Err(e)) => Err(backend.masked(host.caller(), e)),
                Some(r) => r,
                None => {
                    state.addons.stop_after_panic(&manifest.id);
                    Err(PluginError::failed(format!(
                        "{} stopped after an error and is off until Almend restarts.",
                        manifest.name
                    )))
                }
            }
        })
    }

    fn changed(&self, _event: Event) {
        if let Some(state) = self.state.upgrade() {
            state.addons.jobs.changed();
        }
    }
}
