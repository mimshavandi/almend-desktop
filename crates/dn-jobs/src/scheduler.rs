//! The scheduler loop: decides what's due, runs it through the host, and records the
//! outcome. One scheduler runs per device group: the Node when one is paired, otherwise
//! the desktop app while it's open (ADR-0013 §2). The host decides which one starts it.
//!
//! - **One run at a time.** Catch-ups never start a burst, and a job never overlaps itself.
//! - **Time budget and cancel:** each run gets the job's budget. When the budget ends, or
//!   pause-all or "Delete all" cancels the run, the host's future is dropped and the run
//!   is recorded as `timed_out` or `cancelled`.
//! - **Daily token budget:** checked just before a run starts, in the same step as the
//!   other start checks. A run that doesn't fit is recorded as skipped with the reason and
//!   never started ([`crate::budget`]).
//! - **Pause-all and quiet hours:** nothing starts, not even a catch-up or a "Run now"
//!   answer, while either is on. A run that comes due on time inside quiet hours is held
//!   and runs, late, when they end, whatever the missed-run rule says (ADR-0013: it
//!   waits). After pause-all, the missed-run rule decides: the person stopped jobs.
//! - **"Not now":** a job that returns [`JobOutcome::Defer`] didn't run: its run is removed
//!   and its scheduled time runs again, late, at the time it asked for (at least a minute
//!   on, never past its next scheduled time). See [`store::defer`].

use crate::budget;
use crate::decide::{Decision, decide, in_quiet_hours, next_after};
use crate::store::{self, Outcome};
use crate::{JobKey, JobsError, Result};
use dn_plugin_api::LocalTime;
use dn_plugin_api::{BoxFuture, CancelToken, JobContext, JobDecl, JobOutcome, PluginError};
use rusqlite::Connection;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// How often the loop looks for due jobs when nothing wakes it, in seconds.
pub const TICK_SECS: u64 = 30;

/// The soonest a deferred run tries again, in seconds.
pub const MIN_DEFER_SECS: i64 = 60;

/// How many days of token usage are kept, for the usage view and each job's expected need.
pub const USAGE_KEPT_DAYS: i64 = 30;

/// The time source and the local time zone (the app's from the OS; the Node's from
/// `node.json`), with its daylight-saving rules.
pub trait Clock: LocalTime + Send + Sync {
    /// Unix seconds.
    fn now(&self) -> i64;
    /// The zone's IANA name (`Europe/Berlin`), given to each run in its `JobContext`;
    /// `None` when the system's zone has none.
    fn time_zone(&self) -> Option<String>;
}

/// What the scheduler tells the host, so its UI and notifications can follow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Started {
        job: JobKey,
        run: dn_core::Id,
        late: bool,
    },
    Finished {
        job: JobKey,
        run: dn_core::Id,
        outcome: Outcome,
    },
    Skipped {
        job: JobKey,
        missed: u64,
        not_fresh: bool,
    },
    Asked {
        job: JobKey,
        missed: u64,
    },
    /// The job said "not now": its run was removed, and its time runs again at `until`.
    Deferred {
        job: JobKey,
        run: dn_core::Id,
        until: i64,
    },
    /// A run didn't start because it didn't fit in the daily token budget
    /// ([`crate::budget`]). It's recorded as skipped, with the reason.
    OverBudget {
        job: JobKey,
        used: u64,
        budget: u64,
    },
    /// A run didn't start because no daily token budget is set. It's recorded as skipped,
    /// with the reason ([`crate::budget::no_budget_message`]).
    NoBudget {
        job: JobKey,
    },
}

/// What the start check decided.
enum Start {
    Run(dn_core::Id, Option<i64>),
    OverBudget { used: u64, budget: u64 },
    NoBudget,
}

/// The host boundary: the desktop app and `dn node run` each implement it.
pub trait JobHost: Send + Sync {
    /// Runs one run of `job`: build the add-on's `Host` for this job (its held-approvals
    /// scope included) and call its `JobHandler`. The scheduler enforces the time budget
    /// and the cancel token around this future.
    fn run_job<'a>(
        &'a self,
        job: &'a JobKey,
        ctx: &'a JobContext,
    ) -> BoxFuture<'a, std::result::Result<JobOutcome, PluginError>>;

    /// Something changed. Called on the scheduler's task, so keep it quick.
    fn changed(&self, event: Event);
}

/// A registered job, as the host's add-on registry knows it.
#[derive(Clone, Debug)]
pub struct ScheduledJob {
    pub key: JobKey,
    pub decl: JobDecl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Planned {
    scheduled_for: i64,
    late: bool,
    covers_runs: u64,
    /// The user's "Run now" answer; asking already settled its time.
    answered: bool,
}

/// The scheduler. The host keeps it in an `Arc`, calls [`Scheduler::run`] on a task, and
/// calls the other methods from its commands.
pub struct Scheduler {
    host: Arc<dyn JobHost>,
    jobs: Vec<ScheduledJob>,
    db: Arc<Mutex<Connection>>,
    clock: Arc<dyn Clock>,
    wake: Notify,
    current: Mutex<Option<(JobKey, CancelToken)>>,
}

impl Scheduler {
    pub fn new(
        host: Arc<dyn JobHost>,
        jobs: Vec<ScheduledJob>,
        db: Arc<Mutex<Connection>>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            host,
            jobs,
            db,
            clock,
            wake: Notify::new(),
            current: Mutex::new(None),
        }
    }

    fn with_db<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let conn = self.db.lock().unwrap_or_else(|p| p.into_inner());
        f(&conn)
    }

    fn quiet_or_paused(&self, conn: &Connection, now: i64) -> Result<bool> {
        Ok(store::paused(conn)? || self.quiet(conn, now)?)
    }

    fn quiet(&self, conn: &Connection, now: i64) -> Result<bool> {
        let (start, end) = store::quiet_hours(conn)?;
        Ok(in_quiet_hours(now, &*self.clock, start, end))
    }

    /// Inside quiet hours: records each on-time run that comes due, so it runs when they
    /// end. Nothing starts.
    fn hold_for_quiet_hours(&self, conn: &Connection, now: i64) -> Result<()> {
        for job in &self.jobs {
            let state = store::job_state(conn, &job.key)?;
            let Some(since) = state.since().filter(|_| state.enabled) else {
                continue;
            };
            let rule = state.missed_rule.unwrap_or(job.decl.missed_run);
            if let Decision::Run {
                scheduled_for,
                late: false,
                ..
            } = decide(&job.decl.schedule, &rule, since, now, &*self.clock)
            {
                store::hold_for_quiet_hours(conn, &job.key, scheduled_for)?;
            }
        }
        Ok(())
    }

    /// Decides for every enabled job, records skips and questions, and returns the runs
    /// to start, on-time ones first.
    fn plan(&self) -> Result<Vec<(usize, Planned)>> {
        let now = self.clock.now();
        let mut runs = Vec::new();
        let mut events = Vec::new();
        self.with_db(|conn| {
            if store::paused(conn)? {
                return Ok(());
            }
            if self.quiet(conn, now)? {
                return self.hold_for_quiet_hours(conn, now);
            }
            for (i, job) in self.jobs.iter().enumerate() {
                let state = store::job_state(conn, &job.key)?;
                let Some(since) = state.since().filter(|_| state.enabled) else {
                    continue;
                };
                let rule = state.missed_rule.unwrap_or(job.decl.missed_run);
                let mut decision = decide(&job.decl.schedule, &rule, since, now, &*self.clock);
                // A time held for quiet hours runs now, whatever the rule says, unless a
                // newer time came due since.
                if let Some(held) = state.held_for.filter(|h| *h > since) {
                    decision = match decision {
                        Decision::Ask {
                            scheduled_for,
                            missed,
                        }
                        | Decision::Skip {
                            scheduled_for,
                            missed,
                            ..
                        } if scheduled_for == held => Decision::Run {
                            scheduled_for,
                            late: true,
                            covers_runs: missed,
                        },
                        other => other,
                    };
                }
                match decision {
                    // Nothing newer is due: a deferred run's time comes round again.
                    Decision::Wait => {
                        if let Some((scheduled_for, until)) = state.deferred
                            && now >= until
                        {
                            runs.push((
                                i,
                                Planned {
                                    scheduled_for,
                                    late: true,
                                    covers_runs: 1,
                                    answered: true,
                                },
                            ));
                        }
                    }
                    Decision::Run {
                        scheduled_for,
                        late,
                        covers_runs,
                    } => runs.push((
                        i,
                        Planned {
                            scheduled_for,
                            late,
                            covers_runs,
                            answered: false,
                        },
                    )),
                    Decision::Ask {
                        scheduled_for,
                        missed,
                    } => {
                        store::ask(conn, &job.key, scheduled_for, missed, now)?;
                        events.push(Event::Asked {
                            job: job.key.clone(),
                            missed,
                        });
                    }
                    Decision::Skip {
                        scheduled_for,
                        missed,
                        not_fresh,
                    } => {
                        store::record_skip(conn, &job.key, scheduled_for, missed, not_fresh, now)?;
                        events.push(Event::Skipped {
                            job: job.key.clone(),
                            missed,
                            not_fresh,
                        });
                    }
                }
            }
            Ok(())
        })?;
        for e in events {
            self.host.changed(e);
        }
        runs.sort_by_key(|(_, p)| p.late);
        Ok(runs)
    }

    /// Starts one planned run, or returns `None` when it may not start any more (pause-all
    /// or quiet hours began, the job was turned off or removed, or its time was settled
    /// meanwhile) or when the job deferred it. The cancel token is registered before that check, so pause-all can
    /// always reach a run that does start.
    async fn run_planned(&self, index: usize, planned: Planned) -> Result<Option<Outcome>> {
        let job = &self.jobs[index];
        let cancel = CancelToken::new();
        *self.current.lock().unwrap_or_else(|p| p.into_inner()) =
            Some((job.key.clone(), cancel.clone()));
        let now = self.clock.now();
        let started = self.with_db(|conn| {
            if self.quiet_or_paused(conn, now)? || cancel.is_cancelled() {
                return Ok(None);
            }
            let state = store::job_state(conn, &job.key)?;
            let settled =
                !planned.answered && state.since().is_some_and(|s| s >= planned.scheduled_for);
            if !state.enabled || settled {
                return Ok(None);
            }
            let day = budget::local_day(now, &*self.clock);
            match budget::check(conn, &job.key, day)? {
                budget::Check::Fits => {}
                budget::Check::NoBudget => {
                    store::record_budget_skip(
                        conn,
                        &job.key,
                        planned.scheduled_for,
                        planned.covers_runs,
                        &budget::no_budget_message(),
                        now,
                    )?;
                    return Ok(Some(Start::NoBudget));
                }
                budget::Check::Over {
                    used,
                    budget: limit,
                    expected,
                } => {
                    store::record_budget_skip(
                        conn,
                        &job.key,
                        planned.scheduled_for,
                        planned.covers_runs,
                        &budget::over_budget_message(used, limit, expected),
                        now,
                    )?;
                    return Ok(Some(Start::OverBudget {
                        used,
                        budget: limit,
                    }));
                }
            }
            match store::start_run(
                conn,
                &job.key,
                planned.scheduled_for,
                planned.late,
                planned.covers_runs,
                now,
            ) {
                Ok(run) => Ok(Some(Start::Run(run, state.last_success))),
                Err(JobsError::JobOff) => Ok(None),
                Err(e) => Err(e),
            }
        });
        let (run, last_success) = match started {
            Ok(Some(Start::Run(run, last_success))) => (run, last_success),
            Ok(Some(Start::NoBudget)) => {
                *self.current.lock().unwrap_or_else(|p| p.into_inner()) = None;
                self.host.changed(Event::NoBudget {
                    job: job.key.clone(),
                });
                return Ok(Some(Outcome::Skipped));
            }
            Ok(Some(Start::OverBudget { used, budget })) => {
                *self.current.lock().unwrap_or_else(|p| p.into_inner()) = None;
                self.host.changed(Event::OverBudget {
                    job: job.key.clone(),
                    used,
                    budget,
                });
                return Ok(Some(Outcome::Skipped));
            }
            other => {
                *self.current.lock().unwrap_or_else(|p| p.into_inner()) = None;
                return other.map(|_| None);
            }
        };
        self.host.changed(Event::Started {
            job: job.key.clone(),
            run,
            late: planned.late,
        });
        let budget = job.decl.budget_secs.max(1);
        let ctx = JobContext::new(
            job.key.job.clone(),
            run,
            planned.scheduled_for,
            last_success,
            planned.late,
            planned.covers_runs,
            now.saturating_add(i64::try_from(budget).unwrap_or(i64::MAX)),
            cancel.clone(),
        )
        .with_time(
            now,
            self.clock.time_zone(),
            dn_plugin_api::LocalNow::from_instant(now, &*self.clock),
        );
        let work = self.host.run_job(&job.key, &ctx);
        let stopped = async {
            while !cancel.is_cancelled() {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        let (outcome, error) = tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(budget), work) => match result {
                Ok(Ok(JobOutcome::Done)) => (Outcome::Succeeded, None),
                Ok(Ok(JobOutcome::Defer { until })) => {
                    *self.current.lock().unwrap_or_else(|p| p.into_inner()) = None;
                    let earliest = self.clock.now().saturating_add(MIN_DEFER_SECS);
                    let mut until = until.max(earliest);
                    if let Some(next) =
                        next_after(&job.decl.schedule, planned.scheduled_for, &*self.clock)
                    {
                        until = until.min(next);
                    }
                    if self.with_db(|conn| store::defer(conn, run, until))? {
                        self.host.changed(Event::Deferred {
                            job: job.key.clone(),
                            run,
                            until,
                        });
                    }
                    return Ok(None);
                }
                Ok(Ok(_)) => (
                    Outcome::Failed,
                    Some("the job returned an outcome this version doesn't know".to_owned()),
                ),
                Ok(Err(e)) => (Outcome::Failed, Some(e.to_string())),
                Err(_) => {
                    cancel.cancel();
                    (Outcome::TimedOut, Some(format!("stopped after its time budget of {budget} s")))
                }
            },
            () = stopped => (Outcome::Cancelled, Some("stopped".to_owned())),
        };
        *self.current.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let finished = self.clock.now();
        self.with_db(|conn| store::finish_run(conn, run, outcome, error.as_deref(), finished))?;
        self.host.changed(Event::Finished {
            job: job.key.clone(),
            run,
            outcome,
        });
        Ok(Some(outcome))
    }

    /// One pass: plan, then start the due runs one at a time. Returns how many ran (a run
    /// skipped for the budget doesn't count).
    pub async fn run_due(&self) -> Result<usize> {
        let now = self.clock.now();
        let today = budget::local_day(now, &*self.clock);
        self.with_db(|conn| budget::forget_before(conn, today - USAGE_KEPT_DAYS).map(drop))?;
        let mut ran = 0;
        for (index, planned) in self.plan()? {
            // Pause-all or quiet hours may have started during an earlier run.
            let now = self.clock.now();
            if self.with_db(|conn| self.quiet_or_paused(conn, now))? {
                break;
            }
            if self
                .run_planned(index, planned)
                .await?
                .is_some_and(|o| o != Outcome::Skipped)
            {
                ran += 1;
            }
        }
        Ok(ran)
    }

    /// The user answered "Run it now?": run it late now, or record the skip.
    pub async fn answer_question(&self, key: &JobKey, run_now: bool) -> Result<Option<Outcome>> {
        let index = self
            .jobs
            .iter()
            .position(|j| &j.key == key)
            .ok_or(JobsError::NoQuestion)?;
        let now = self.clock.now();
        if run_now && self.with_db(|conn| self.quiet_or_paused(conn, now))? {
            // The question stays; it's answered once pause-all and quiet hours are over.
            return Ok(None);
        }
        let q = self.with_db(|conn| store::take_question(conn, key))?;
        if !run_now {
            self.with_db(|conn| {
                store::record_skip(conn, key, q.scheduled_for, q.missed, false, now)
            })?;
            self.host.changed(Event::Skipped {
                job: key.clone(),
                missed: q.missed,
                not_fresh: false,
            });
            return Ok(None);
        }
        let planned = Planned {
            scheduled_for: q.scheduled_for,
            late: true,
            covers_runs: q.missed,
            answered: true,
        };
        self.run_planned(index, planned).await
    }

    /// Pause-all: stops the running job at once and starts nothing until it's turned off.
    pub fn set_paused(&self, paused: bool) -> Result<()> {
        self.with_db(|conn| store::set_paused(conn, paused))?;
        if paused {
            self.cancel_current();
        } else {
            self.wake.notify_one();
        }
        Ok(())
    }

    /// The cancel token of `key`'s run, while it runs: a host service the run calls (a model
    /// run) watches it, so it stops, and is accounted for, when the run is stopped.
    pub fn current_cancel(&self, key: &JobKey) -> Option<CancelToken> {
        self.current
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|(running, _)| running == key)
            .map(|(_, c)| c.clone())
    }

    /// Whether a job is running now.
    pub fn is_running(&self) -> bool {
        self.current
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }

    /// Cancels the running job, if any (pause-all, "Delete all", shutdown).
    pub fn cancel_current(&self) {
        if let Some((_, c)) = self
            .current
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            c.cancel();
        }
    }

    /// Turns a job on or off. Turning off the job that is running stops it at once.
    pub fn set_enabled(&self, key: &JobKey, enabled: bool) -> Result<()> {
        let now = self.clock.now();
        self.with_db(|conn| store::set_enabled(conn, key, enabled, now))?;
        if enabled {
            self.wake.notify_one();
            return Ok(());
        }
        let current = self.current.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((running, c)) = current.as_ref()
            && running == key
        {
            c.cancel();
        }
        Ok(())
    }

    /// "Delete all local data": stops the running job, then empties every job table and
    /// the held-approvals queue. Every job is then off, so nothing runs afterwards.
    pub fn delete_all(&self) -> Result<()> {
        self.cancel_current();
        self.with_db(|conn| {
            let tx = crate::store::write_tx(conn)?;
            store::delete_all(&tx)?;
            crate::held::delete_all(&tx)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Looks again now (a job was turned on, a setting changed).
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Runs until `stop` is notified: marks runs a crash interrupted, then checks every
    /// [`TICK_SECS`] or when woken. An error in one pass is returned to the host, which
    /// shows it; the loop doesn't swallow it.
    pub async fn run(&self, stop: &Notify) -> Result<()> {
        let now = self.clock.now();
        self.with_db(|conn| {
            store::recover(conn, now)?;
            crate::held::recover(conn)?;
            Ok(())
        })?;
        loop {
            self.run_due().await?;
            tokio::select! {
                () = stop.notified() => {
                    self.cancel_current();
                    return Ok(());
                }
                () = self.wake.notified() => {}
                () = tokio::time::sleep(Duration::from_secs(TICK_SECS)) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::key;

    /// A job database with a daily token budget set, as every job needs one to start.
    fn db() -> Connection {
        let conn = crate::store::tests::db();
        budget::set_daily_budget(&conn, Some(1_000_000)).unwrap();
        conn
    }
    use dn_plugin_api::{MissedRunRule, Schedule};
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    const H: i64 = 3600;
    const MON: i64 = 1_795_392_000;

    struct FakeClock(AtomicI64);
    impl Clock for FakeClock {
        fn now(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
        fn time_zone(&self) -> Option<String> {
            Some("Etc/UTC".into())
        }
    }
    impl LocalTime for FakeClock {
        fn to_local(&self, utc: i64) -> i64 {
            utc
        }
        fn to_utc(&self, local: i64) -> i64 {
            local
        }
    }

    #[derive(Default)]
    struct FakeHost {
        runs: AtomicUsize,
        mode: AtomicUsize, // 0 ok, 1 fail, 2 hang, 3 defer until `defer_until`
        defer_until: AtomicI64,
        events: Mutex<Vec<Event>>,
        contexts: Mutex<Vec<(bool, u64, i64)>>,
        times: Mutex<Vec<(i64, Option<String>)>>,
        locals: Mutex<Vec<Option<dn_plugin_api::LocalNow>>>,
    }
    impl JobHost for FakeHost {
        fn run_job<'a>(
            &'a self,
            _job: &'a JobKey,
            ctx: &'a JobContext,
        ) -> BoxFuture<'a, std::result::Result<JobOutcome, PluginError>> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            self.times
                .lock()
                .unwrap()
                .push((ctx.now, ctx.time_zone.clone()));
            self.locals.lock().unwrap().push(ctx.local);
            self.contexts
                .lock()
                .unwrap()
                .push((ctx.late, ctx.covers_runs, ctx.scheduled_for));
            let mode = self.mode.load(Ordering::SeqCst);
            let until = self.defer_until.load(Ordering::SeqCst);
            Box::pin(async move {
                match mode {
                    0 => Ok(JobOutcome::Done),
                    1 => Err(PluginError::failed("the mail server refused")),
                    3 => Ok(JobOutcome::Defer { until }),
                    _ => {
                        std::future::pending::<()>().await;
                        Ok(JobOutcome::Done)
                    }
                }
            })
        }
        fn changed(&self, event: Event) {
            self.events.lock().unwrap().push(event);
        }
    }

    fn setup(
        rule: MissedRunRule,
        enabled_at: i64,
        now: i64,
    ) -> (Arc<FakeHost>, Scheduler, Arc<FakeClock>) {
        let conn = db();
        let k = key("daily");
        store::set_enabled(&conn, &k, true, enabled_at).unwrap();
        let host = Arc::new(FakeHost::default());
        let clock = Arc::new(FakeClock(AtomicI64::new(now)));
        let decl = JobDecl::new(
            "daily",
            "Morning brief",
            Schedule::DailyAt { hour: 7, minute: 0 },
            6 * 3600,
            60,
        )
        .with_missed_run(rule);
        let sched = Scheduler::new(
            host.clone(),
            vec![ScheduledJob { key: k, decl }],
            Arc::new(Mutex::new(conn)),
            clock.clone(),
        );
        (host, sched, clock)
    }

    const FRESH: MissedRunRule = MissedRunRule::CatchUpOnce {
        fresh_for_secs: 6 * 3600,
    };

    #[tokio::test]
    async fn an_on_time_run_happens_once() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H + 10);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(s.run_due().await.unwrap(), 0, "not twice for the same time");
        clock.0.store(MON + 31 * H, Ordering::SeqCst);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(host.runs.load(Ordering::SeqCst), 2);
        assert_eq!(host.contexts.lock().unwrap()[0], (false, 1, MON + 7 * H));
    }

    #[tokio::test]
    async fn missed_runs_catch_up_once_and_say_they_are_late() {
        // Off for three days, back at 08:00: one late run covering four.
        let (host, s, _) = setup(FRESH, MON, MON + 72 * H + 8 * H);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(s.run_due().await.unwrap(), 0, "never a burst");
        assert_eq!(host.contexts.lock().unwrap()[0], (true, 4, MON + 79 * H));
        let h = store::history(&s.db.lock().unwrap(), &key("daily"), 5).unwrap();
        assert!(h[0].late);
    }

    #[tokio::test]
    async fn an_ask_rule_waits_for_the_user() {
        let (host, s, _) = setup(MissedRunRule::Ask, MON, MON + 10 * H);
        assert_eq!(s.run_due().await.unwrap(), 0);
        assert_eq!(s.run_due().await.unwrap(), 0, "asked once");
        assert_eq!(store::questions(&s.db.lock().unwrap()).unwrap().len(), 1);
        assert_eq!(
            s.answer_question(&key("daily"), true).await.unwrap(),
            Some(Outcome::Succeeded)
        );
        assert_eq!(host.runs.load(Ordering::SeqCst), 1);
        assert!(matches!(
            s.answer_question(&key("daily"), true).await,
            Err(JobsError::NoQuestion)
        ));
    }

    #[tokio::test]
    async fn skip_answers_and_stale_runs_are_recorded_not_run() {
        let (host, s, _) = setup(MissedRunRule::Ask, MON, MON + 10 * H);
        s.run_due().await.unwrap();
        assert_eq!(s.answer_question(&key("daily"), false).await.unwrap(), None);
        assert_eq!(host.runs.load(Ordering::SeqCst), 0);
        let (host, s, _) = setup(FRESH, MON, MON + 20 * H);
        assert_eq!(s.run_due().await.unwrap(), 0);
        assert_eq!(host.runs.load(Ordering::SeqCst), 0);
        let h = store::history(&s.db.lock().unwrap(), &key("daily"), 5).unwrap();
        assert_eq!(h[0].outcome, Outcome::Skipped);
        assert!(h[0].not_fresh);
    }

    #[tokio::test]
    async fn a_failure_is_recorded_and_not_retried_in_a_loop() {
        let (host, s, _) = setup(FRESH, MON, MON + 7 * H);
        host.mode.store(1, Ordering::SeqCst);
        s.run_due().await.unwrap();
        s.run_due().await.unwrap();
        assert_eq!(host.runs.load(Ordering::SeqCst), 1);
        let h = store::history(&s.db.lock().unwrap(), &key("daily"), 5).unwrap();
        assert_eq!(h[0].outcome, Outcome::Failed);
        assert_eq!(h[0].error.as_deref(), Some("the mail server refused"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_past_its_budget_is_stopped() {
        let (host, s, _) = setup(FRESH, MON, MON + 7 * H);
        host.mode.store(2, Ordering::SeqCst);
        s.run_due().await.unwrap();
        let h = store::history(&s.db.lock().unwrap(), &key("daily"), 5).unwrap();
        assert_eq!(h[0].outcome, Outcome::TimedOut);
    }

    #[tokio::test(start_paused = true)]
    async fn pause_all_cancels_the_running_job_and_starts_nothing() {
        let (host, s, _) = setup(FRESH, MON, MON + 7 * H);
        host.mode.store(2, Ordering::SeqCst);
        let s = Arc::new(s);
        let runner = {
            let s = s.clone();
            tokio::spawn(async move { s.run_due().await })
        };
        while host.runs.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        s.set_paused(true).unwrap();
        runner.await.unwrap().unwrap();
        let h = store::history(&s.db.lock().unwrap(), &key("daily"), 5).unwrap();
        assert_eq!(h[0].outcome, Outcome::Cancelled);
        // While paused, even a due run and a "Run now" answer wait.
        store::set_enabled(&s.db.lock().unwrap(), &key("daily"), true, MON).unwrap();
        assert_eq!(s.run_due().await.unwrap(), 0);
    }

    /// A run gets the scheduler's own time and the person's zone, not its scheduled time.
    #[tokio::test]
    async fn a_run_gets_the_schedulers_now_and_the_time_zone() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H + 90);
        assert_eq!(s.run_due().await.unwrap(), 1);
        clock.0.store(MON + 31 * H + 5, Ordering::SeqCst);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(
            *host.times.lock().unwrap(),
            [
                (MON + 7 * H + 90, Some("Etc/UTC".to_owned())),
                (MON + 31 * H + 5, Some("Etc/UTC".to_owned()))
            ]
        );
    }

    /// A clock in a real zone (with its daylight-saving rules), named or not.
    struct ZoneClock(AtomicI64, crate::zone::Zone, bool);
    impl Clock for ZoneClock {
        fn now(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
        fn time_zone(&self) -> Option<String> {
            self.2.then(|| self.1.name().map(str::to_owned)).flatten()
        }
    }
    impl LocalTime for ZoneClock {
        fn to_local(&self, utc: i64) -> i64 {
            self.1.to_local(utc)
        }
        fn to_utc(&self, local: i64) -> i64 {
            self.1.to_utc(local)
        }
    }

    /// The local time a run gets follows the zone's rules across the spring change, and is
    /// known even when the zone has no name.
    #[tokio::test]
    async fn a_runs_local_time_follows_daylight_saving_and_an_unnamed_zone() {
        use dn_plugin_api::Weekday;
        // 2027-03-27 23:30 UTC; Berlin moves to summer time at 2027-03-28 01:00 UTC.
        const SAT: i64 = 1_806_190_200;
        for named in [true, false] {
            let conn = db();
            let k = key("hourly");
            store::set_enabled(&conn, &k, true, SAT).unwrap();
            let host = Arc::new(FakeHost::default());
            let clock = Arc::new(ZoneClock(
                AtomicI64::new(SAT + H),
                crate::zone::Zone::named("Europe/Berlin").unwrap(),
                named,
            ));
            let decl = JobDecl::new("hourly", "Hourly", Schedule::Every { secs: 3600 }, 600, 60);
            let s = Scheduler::new(
                host.clone(),
                vec![ScheduledJob { key: k, decl }],
                Arc::new(Mutex::new(conn)),
                clock.clone(),
            );
            assert_eq!(s.run_due().await.unwrap(), 1);
            clock.0.store(SAT + 2 * H, Ordering::SeqCst);
            assert_eq!(s.run_due().await.unwrap(), 1);
            let locals = host.locals.lock().unwrap().clone();
            let shown: Vec<_> = locals
                .iter()
                .map(|l| {
                    let l = l.expect("the host gives the local time");
                    (l.day, l.weekday, l.hour, l.minute, l.utc_offset_secs)
                })
                .collect();
            assert_eq!(
                shown,
                [
                    (28, Weekday::Sunday, 1, 30, 3600),
                    (28, Weekday::Sunday, 3, 30, 7200)
                ],
                "named: {named}"
            );
            let zones: Vec<_> = host
                .times
                .lock()
                .unwrap()
                .iter()
                .map(|t| t.1.clone())
                .collect();
            let want = named.then(|| "Europe/Berlin".to_owned());
            assert_eq!(zones, [want.clone(), want], "named: {named}");
        }
        // A context the host gave no time has no local time, never a guess.
        let ctx = JobContext::new(
            "x",
            dn_core::Id::new(),
            5,
            None,
            false,
            1,
            10,
            CancelToken::new(),
        );
        assert_eq!((ctx.now, ctx.time_zone, ctx.local), (5, None, None));
    }

    #[tokio::test]
    async fn quiet_hours_hold_runs_until_they_end() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H);
        store::set_quiet_hours(&s.db.lock().unwrap(), 6 * 60, 8 * 60).unwrap();
        assert_eq!(s.run_due().await.unwrap(), 0);
        clock.0.store(MON + 8 * H + 5, Ordering::SeqCst);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert!(host.contexts.lock().unwrap()[0].0, "it ran late");
    }

    fn set_now(clock: &FakeClock, t: i64) {
        clock.0.store(t, Ordering::SeqCst);
    }

    /// A run due inside quiet hours runs when they end, even when the missed-run rule
    /// would skip it (`skip`, or a `catch_up_once` no longer fresh by then).
    #[tokio::test]
    async fn a_run_held_by_quiet_hours_runs_when_they_end_whatever_the_rule() {
        for rule in [
            MissedRunRule::Skip,
            MissedRunRule::CatchUpOnce {
                fresh_for_secs: 600,
            },
            MissedRunRule::Ask,
        ] {
            let (host, s, clock) = setup(rule, MON, MON + 7 * H);
            store::set_quiet_hours(&s.db.lock().unwrap(), 6 * 60, 9 * 60).unwrap();
            assert_eq!(s.run_due().await.unwrap(), 0, "{rule:?}: waits");
            set_now(&clock, MON + 8 * H);
            assert_eq!(s.run_due().await.unwrap(), 0, "{rule:?}: still quiet");
            assert!(
                store::history(&s.db.lock().unwrap(), &key("daily"), 5)
                    .unwrap()
                    .is_empty(),
                "{rule:?}: the wait isn't a run"
            );
            set_now(&clock, MON + 9 * H + 30);
            assert_eq!(s.run_due().await.unwrap(), 1, "{rule:?}: runs at the end");
            assert_eq!(
                host.contexts.lock().unwrap()[0],
                (true, 1, MON + 7 * H),
                "{rule:?}: late, for 07:00"
            );
            assert!(
                store::questions(&s.db.lock().unwrap()).unwrap().is_empty(),
                "{rule:?}: nothing asked"
            );
            // The next day is on time again.
            set_now(&clock, MON + 31 * H);
            assert_eq!(s.run_due().await.unwrap(), 0, "{rule:?}: quiet again");
        }
    }

    /// After pause-all the missed-run rule decides: the person stopped jobs on purpose.
    #[tokio::test]
    async fn after_pause_all_the_missed_run_rule_decides() {
        let (host, s, clock) = setup(MissedRunRule::Skip, MON, MON + 7 * H);
        s.set_paused(true).unwrap();
        assert_eq!(s.run_due().await.unwrap(), 0);
        set_now(&clock, MON + 9 * H);
        s.set_paused(false).unwrap();
        assert_eq!(s.run_due().await.unwrap(), 0);
        assert_eq!(host.runs.load(Ordering::SeqCst), 0);
        let h = store::history(&s.db.lock().unwrap(), &key("daily"), 5).unwrap();
        assert_eq!(h[0].outcome, Outcome::Skipped);
    }

    /// "Not now": the run is removed, isn't counted, and the same time runs at `until`.
    #[tokio::test]
    async fn a_deferred_run_isnt_a_run_and_its_time_runs_at_until() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H);
        host.mode.store(3, Ordering::SeqCst);
        host.defer_until.store(MON + 7 * H + 1800, Ordering::SeqCst);
        assert_eq!(s.run_due().await.unwrap(), 0, "a deferral isn't a run");
        {
            let conn = s.db.lock().unwrap();
            assert!(store::history(&conn, &key("daily"), 5).unwrap().is_empty());
            let st = store::job_state(&conn, &key("daily")).unwrap();
            assert_eq!(st.deferred, Some((MON + 7 * H, MON + 7 * H + 1800)));
            assert_eq!(st.last_success, None);
        }
        assert!(host.events.lock().unwrap().iter().any(|e| matches!(
            e,
            Event::Deferred { until, .. } if *until == MON + 7 * H + 1800
        )));
        set_now(&clock, MON + 7 * H + 1200);
        assert_eq!(s.run_due().await.unwrap(), 0, "not yet");
        host.mode.store(0, Ordering::SeqCst);
        set_now(&clock, MON + 7 * H + 1800);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(
            host.contexts.lock().unwrap().last().copied(),
            Some((true, 1, MON + 7 * H))
        );
        let conn = s.db.lock().unwrap();
        let st = store::job_state(&conn, &key("daily")).unwrap();
        assert_eq!(st.deferred, None);
        assert_eq!(st.last_success, Some(MON + 7 * H));
        let h = store::history(&conn, &key("daily"), 5).unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].outcome, Outcome::Succeeded);
    }

    /// A deferral is at least a minute and never past the next scheduled time, which runs
    /// instead; quiet hours hold a deferred retry too.
    #[tokio::test]
    async fn a_deferral_is_bounded_and_waits_for_quiet_hours() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H);
        host.mode.store(3, Ordering::SeqCst);
        host.defer_until.store(MON, Ordering::SeqCst);
        s.run_due().await.unwrap();
        let deferred = |s: &Scheduler| {
            store::job_state(&s.db.lock().unwrap(), &key("daily"))
                .unwrap()
                .deferred
        };
        assert_eq!(
            deferred(&s),
            Some((MON + 7 * H, MON + 7 * H + MIN_DEFER_SECS))
        );
        // Asked for two days later: tried again at the next 07:00, which runs instead.
        host.defer_until.store(MON + 55 * H, Ordering::SeqCst);
        set_now(&clock, MON + 7 * H + MIN_DEFER_SECS);
        assert_eq!(s.run_due().await.unwrap(), 0);
        assert_eq!(deferred(&s), Some((MON + 7 * H, MON + 31 * H)));
        host.mode.store(0, Ordering::SeqCst);
        set_now(&clock, MON + 31 * H);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(
            host.contexts.lock().unwrap().last().copied(),
            Some((false, 1, MON + 31 * H)),
            "the newer time, on time"
        );
        assert_eq!(deferred(&s), None);
        // A retry due inside quiet hours waits for them to end.
        host.mode.store(3, Ordering::SeqCst);
        host.defer_until
            .store(MON + 55 * H + 1800, Ordering::SeqCst);
        set_now(&clock, MON + 55 * H);
        s.run_due().await.unwrap();
        store::set_quiet_hours(&s.db.lock().unwrap(), 7 * 60 + 15, 8 * 60).unwrap();
        host.mode.store(0, Ordering::SeqCst);
        set_now(&clock, MON + 55 * H + 1800);
        assert_eq!(s.run_due().await.unwrap(), 0, "quiet");
        set_now(&clock, MON + 56 * H + 60);
        assert_eq!(s.run_due().await.unwrap(), 1);
    }

    /// Tokens a deferred run used count toward the day, not toward the job's expected need.
    #[test]
    fn a_deferred_runs_tokens_count_for_the_day_only() {
        let conn = db();
        let k = key("daily");
        store::set_enabled(&conn, &k, true, 1).unwrap();
        let run = store::start_run(&conn, &k, 5, false, 1, 6).unwrap();
        budget::record_usage(&conn, run, 7, 500).unwrap();
        assert!(store::defer(&conn, run, 100).unwrap());
        assert_eq!(budget::used(&conn, 7).unwrap(), 500);
        assert_eq!(budget::expected(&conn, &k).unwrap(), 0);
        assert!(!store::defer(&conn, run, 100).unwrap(), "already gone");
    }

    #[tokio::test]
    async fn delete_all_empties_jobs_and_held_calls() {
        let (_, s, _) = setup(FRESH, MON, MON + 7 * H);
        s.run_due().await.unwrap();
        crate::held::hold(
            &s.db.lock().unwrap(),
            &crate::held::HoldRequest {
                job: key("daily"),
                run: dn_core::Id::new(),
                tool: "plugin.brief.send_mail".into(),
                arguments: serde_json::json!({}),
                summary: "Send".into(),
            },
            None,
            MON,
        )
        .unwrap();
        s.delete_all().unwrap();
        let conn = s.db.lock().unwrap();
        assert!(store::history(&conn, &key("daily"), 5).unwrap().is_empty());
        assert!(crate::held::waiting(&conn, MON).unwrap().is_empty());
        assert!(!store::job_state(&conn, &key("daily")).unwrap().enabled);
    }

    #[tokio::test]
    async fn a_job_turned_off_while_another_runs_does_not_start() {
        // Two jobs due in one pass; the second is turned off while the first runs.
        let conn = db();
        let a = key("first");
        let b = key("second");
        store::set_enabled(&conn, &a, true, MON).unwrap();
        store::set_enabled(&conn, &b, true, MON).unwrap();
        let db = Arc::new(Mutex::new(conn));
        struct TurnsOffB(Arc<Mutex<Connection>>, AtomicUsize);
        impl JobHost for TurnsOffB {
            fn run_job<'a>(
                &'a self,
                _job: &'a JobKey,
                _ctx: &'a JobContext,
            ) -> BoxFuture<'a, std::result::Result<JobOutcome, PluginError>> {
                self.1.fetch_add(1, Ordering::SeqCst);
                store::set_enabled(&self.0.lock().unwrap(), &key("second"), false, MON).unwrap();
                Box::pin(async { Ok(JobOutcome::Done) })
            }
            fn changed(&self, _: Event) {}
        }
        let host = Arc::new(TurnsOffB(db.clone(), AtomicUsize::new(0)));
        let decl = |id: &str| {
            JobDecl::new(
                id,
                id,
                Schedule::DailyAt { hour: 7, minute: 0 },
                6 * 3600,
                60,
            )
        };
        let s = Scheduler::new(
            host.clone(),
            vec![
                ScheduledJob {
                    key: a,
                    decl: decl("first"),
                },
                ScheduledJob {
                    key: b.clone(),
                    decl: decl("second"),
                },
            ],
            db,
            Arc::new(FakeClock(AtomicI64::new(MON + 7 * H))),
        );
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(host.1.load(Ordering::SeqCst), 1);
        assert!(
            store::history(&s.db.lock().unwrap(), &b, 5)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn turning_off_the_running_job_stops_it() {
        let (host, s, _) = setup(FRESH, MON, MON + 7 * H);
        host.mode.store(2, Ordering::SeqCst);
        let s = Arc::new(s);
        let runner = {
            let s = s.clone();
            tokio::spawn(async move { s.run_due().await })
        };
        while host.runs.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        s.set_enabled(&key("daily"), false).unwrap();
        runner.await.unwrap().unwrap();
        let h = store::history(&s.db.lock().unwrap(), &key("daily"), 5).unwrap();
        assert_eq!(h[0].outcome, Outcome::Cancelled);
    }

    #[tokio::test(start_paused = true)]
    async fn delete_all_during_a_run_stops_it_without_an_error() {
        let (host, s, _) = setup(FRESH, MON, MON + 7 * H);
        host.mode.store(2, Ordering::SeqCst);
        let s = Arc::new(s);
        let runner = {
            let s = s.clone();
            tokio::spawn(async move { s.run_due().await })
        };
        while host.runs.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
        s.delete_all().unwrap();
        runner.await.unwrap().unwrap();
        assert!(
            store::history(&s.db.lock().unwrap(), &key("daily"), 5)
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_run_over_the_daily_budget_is_skipped_never_started() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H);
        let k = key("daily");
        {
            let conn = s.db.lock().unwrap();
            budget::set_daily_budget(&conn, Some(1_000)).unwrap();
        }
        // The first run fits and uses 800 tokens (counted by the host's model calls).
        assert_eq!(s.run_due().await.unwrap(), 1);
        {
            let conn = s.db.lock().unwrap();
            let run = store::history(&conn, &k, 1).unwrap()[0].id;
            budget::record_usage(&conn, run, budget::local_day(MON + 7 * H, &*clock), 800).unwrap();
        }
        // The user answers "Run it now?" for a missed run at 09:00: 200 tokens left, and the
        // job needs about 800.
        let runs_before = host.runs.load(Ordering::SeqCst);
        clock.0.store(MON + 9 * H, Ordering::SeqCst);
        store::ask(&s.db.lock().unwrap(), &k, MON + 7 * H, 1, MON + 9 * H).unwrap();
        assert_eq!(
            s.answer_question(&k, true).await.unwrap(),
            Some(Outcome::Skipped)
        );
        assert_eq!(
            host.runs.load(Ordering::SeqCst),
            runs_before,
            "never started"
        );
        let h = store::history(&s.db.lock().unwrap(), &k, 1).unwrap();
        assert_eq!(h[0].outcome, Outcome::Skipped);
        assert!(
            h[0].error
                .as_deref()
                .unwrap()
                .contains("200 of today's 1000"),
            "{:?}",
            h[0].error
        );
        assert!(host.events.lock().unwrap().contains(&Event::OverBudget {
            job: k.clone(),
            used: 800,
            budget: 1_000
        }));
        // The next day's run fits again.
        clock.0.store(MON + 31 * H, Ordering::SeqCst);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(host.runs.load(Ordering::SeqCst), runs_before + 1);
    }

    /// No budget, no run: whatever starts a job (its time, a catch-up, "Run now") is
    /// skipped with the reason and the host hears of it.
    fn no_budget(s: &Scheduler) {
        budget::set_daily_budget(&s.db.lock().unwrap(), None).unwrap();
    }

    fn skipped_for_no_budget(host: &FakeHost, s: &Scheduler, k: &JobKey) {
        let h = store::history(&s.db.lock().unwrap(), k, 1).unwrap();
        assert_eq!(h[0].outcome, Outcome::Skipped);
        assert!(
            h[0].error
                .as_deref()
                .unwrap()
                .contains("no daily token budget"),
            "{:?}",
            h[0].error
        );
        assert!(
            host.events
                .lock()
                .unwrap()
                .contains(&Event::NoBudget { job: k.clone() })
        );
    }

    #[tokio::test]
    async fn a_scheduled_run_without_a_budget_is_skipped_and_runs_after_one_is_set() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H + 10);
        let k = key("daily");
        no_budget(&s);
        s.run_due().await.unwrap();
        assert_eq!(host.runs.load(Ordering::SeqCst), 0, "never started");
        skipped_for_no_budget(&host, &s, &k);
        // The person sets a budget: the next day's run starts.
        budget::set_daily_budget(&s.db.lock().unwrap(), Some(1_000)).unwrap();
        clock.0.store(MON + 31 * H, Ordering::SeqCst);
        assert_eq!(s.run_due().await.unwrap(), 1);
        assert_eq!(host.runs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn removing_the_budget_stops_a_job_that_was_already_on() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H + 10);
        let k = key("daily");
        assert_eq!(s.run_due().await.unwrap(), 1);
        no_budget(&s);
        clock.0.store(MON + 31 * H, Ordering::SeqCst);
        s.run_due().await.unwrap();
        assert_eq!(host.runs.load(Ordering::SeqCst), 1, "only the first ran");
        skipped_for_no_budget(&host, &s, &k);
    }

    #[tokio::test]
    async fn a_catch_up_and_run_now_without_a_budget_are_skipped() {
        // Off for three days, back at 08:00: the catch-up is planned.
        let (host, s, _) = setup(FRESH, MON, MON + 72 * H + 8 * H);
        let k = key("daily");
        no_budget(&s);
        s.run_due().await.unwrap();
        assert_eq!(host.runs.load(Ordering::SeqCst), 0);
        skipped_for_no_budget(&host, &s, &k);
        // "Run it now?" answered yes for a missed run.
        host.events.lock().unwrap().clear();
        store::ask(&s.db.lock().unwrap(), &k, MON + 7 * H, 1, MON + 80 * H).unwrap();
        assert_eq!(
            s.answer_question(&k, true).await.unwrap(),
            Some(Outcome::Skipped)
        );
        assert_eq!(host.runs.load(Ordering::SeqCst), 0, "never started");
        skipped_for_no_budget(&host, &s, &k);
    }

    #[tokio::test]
    async fn turning_a_job_off_and_on_does_not_get_around_the_budget() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H + 10);
        let k = key("daily");
        no_budget(&s);
        s.set_enabled(&k, false).unwrap();
        s.set_enabled(&k, true).unwrap();
        clock.0.store(MON + 31 * H, Ordering::SeqCst);
        s.run_due().await.unwrap();
        assert_eq!(host.runs.load(Ordering::SeqCst), 0);
        skipped_for_no_budget(&host, &s, &k);
    }

    #[tokio::test]
    async fn a_scheduled_run_over_budget_is_settled_not_retried() {
        let (host, s, clock) = setup(FRESH, MON, MON + 7 * H);
        {
            let conn = s.db.lock().unwrap();
            budget::set_daily_budget(&conn, Some(0)).unwrap();
        }
        assert_eq!(s.run_due().await.unwrap(), 0);
        clock.0.store(MON + 7 * H + 60, Ordering::SeqCst);
        assert_eq!(s.run_due().await.unwrap(), 0);
        assert_eq!(host.runs.load(Ordering::SeqCst), 0);
        let h = store::history(&s.db.lock().unwrap(), &key("daily"), 5).unwrap();
        assert_eq!(h.len(), 1, "one skip for the 07:00 run, not one per tick");
        assert!(h[0].error.as_deref().unwrap().contains("used up (0 of 0"));
    }

    #[tokio::test]
    async fn a_job_that_is_off_never_runs() {
        let (host, s, _) = setup(FRESH, MON, MON + 7 * H);
        store::set_enabled(&s.db.lock().unwrap(), &key("daily"), false, MON).unwrap();
        assert_eq!(s.run_due().await.unwrap(), 0);
        assert_eq!(host.runs.load(Ordering::SeqCst), 0);
    }
}
