//! The daily token budget for background jobs, in `jobs_usage` and `jobs_runtime`.
//!
//! - **Usage is counted per run**, and so per job and per local day. The host calls
//!   [`record_usage`] after each model call a job makes, with the tokens the model reported.
//! - **The check comes before a run starts** ([`check`]). A run starts only if today's usage
//!   plus what the job is expected to need fits in the budget. The expected need is the most
//!   that one of its recent runs used. A run that doesn't fit is recorded as skipped with
//!   the reason ([`over_budget_message`]) and never starts, so a job never runs partway
//!   because of the budget.
//! - **Once the budget is used up, every job waits for the next local day,** including jobs
//!   that use no model. The scheduler can't tell which jobs call a model, and an add-on's
//!   jobs stopping together is easier to understand than some of them stopping.
//! - The scheduler never cuts off a run that has already started, but the host refuses its
//!   model runs and embeds once the day's budget is spent. An embed's cost is known up front,
//!   so the host reserves it under one lock before the call: concurrent embeds can't go over.
//!   A model run's cost is only known after it, so one already under way can go over, and
//!   what it used counts, so the next run waits.
//! - **No budget set means no job runs.** [`check`] answers [`Check::NoBudget`], so a
//!   scheduled run, "Run now", a catch-up and a run that was already on all wait until the
//!   person sets a budget. It is enforced here, in the scheduler's one start check, so every
//!   host (the desktop app and `dn node run`) has it, and removing the budget or turning an
//!   add-on off and on can't get around it.
//!
//! The day is the local calendar day of the scheduler's clock, so it follows the time zone
//! and daylight saving like the schedules do.

use crate::{JobKey, Result, parse_plugin};
use dn_core::Id;
use dn_plugin_api::LocalTime;
use rusqlite::{Connection, OptionalExtension, params};

pub(crate) const MIGRATION: &str = "
-- Tokens each run used, on the local day it used them.
CREATE TABLE jobs_usage (
    run_id    TEXT    NOT NULL,
    plugin_id TEXT    NOT NULL,
    job_id    TEXT    NOT NULL,
    day       INTEGER NOT NULL,
    tokens    INTEGER NOT NULL CHECK (tokens >= 0),
    PRIMARY KEY (run_id, day)
) WITHOUT ROWID;
CREATE INDEX jobs_usage_by_day ON jobs_usage (day);
CREATE INDEX jobs_usage_by_job ON jobs_usage (plugin_id, job_id);
";

const BUDGET: &str = "daily_token_budget";

/// How many of a job's latest runs set its expected need.
pub const RECENT_RUNS: u32 = 5;

/// The local calendar day `now` (Unix seconds) falls on, as days since 1970-01-01.
pub fn local_day(now: i64, zone: &dyn LocalTime) -> i64 {
    zone.to_local(now).div_euclid(86_400)
}

/// The daily budget in tokens, or `None` when none is set.
pub fn daily_budget(conn: &Connection) -> Result<Option<u64>> {
    let v: Option<i64> = conn
        .query_row(
            "SELECT value FROM jobs_runtime WHERE key = ?1",
            [BUDGET],
            |r| r.get(0),
        )
        .optional()?;
    Ok(v.and_then(|v| u64::try_from(v).ok()))
}

/// Sets the daily budget, or removes it with `None`.
pub fn set_daily_budget(conn: &Connection, tokens: Option<u64>) -> Result<()> {
    match tokens {
        Some(t) => {
            conn.execute(
                "INSERT INTO jobs_runtime (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![BUDGET, i64::try_from(t).unwrap_or(i64::MAX)],
            )?;
        }
        None => {
            conn.execute("DELETE FROM jobs_runtime WHERE key = ?1", [BUDGET])?;
        }
    }
    Ok(())
}

/// Adds `tokens` to what run `run` used on `day`. A run that isn't recorded (deleted by
/// "Delete all" or by removing its add-on while it ran) is ignored.
pub fn record_usage(conn: &Connection, run: Id, day: i64, tokens: u64) -> Result<()> {
    let tokens = i64::try_from(tokens).unwrap_or(i64::MAX);
    conn.execute(
        "INSERT INTO jobs_usage (run_id, plugin_id, job_id, day, tokens)
         SELECT id, plugin_id, job_id, ?2, ?3 FROM jobs_runs WHERE id = ?1
         ON CONFLICT (run_id, day) DO UPDATE SET tokens = MIN(tokens + excluded.tokens, 9223372036854775807)",
        params![run.to_string(), day, tokens],
    )?;
    Ok(())
}

/// Tokens all jobs used on `day`.
pub fn used(conn: &Connection, day: i64) -> Result<u64> {
    let v: i64 = conn.query_row(
        "SELECT COALESCE(SUM(tokens), 0) FROM jobs_usage WHERE day = ?1",
        [day],
        |r| r.get(0),
    )?;
    Ok(u64::try_from(v).unwrap_or(0))
}

/// Tokens each job used on `day`, most first.
pub fn usage_by_job(conn: &Connection, day: i64) -> Result<Vec<(JobKey, u64)>> {
    let mut stmt = conn.prepare(
        "SELECT plugin_id, job_id, SUM(tokens) AS t FROM jobs_usage WHERE day = ?1
         GROUP BY plugin_id, job_id ORDER BY t DESC, plugin_id, job_id",
    )?;
    let rows = stmt.query_map([day], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (p, j, t) = row?;
        out.push((
            JobKey::new(parse_plugin(&p)?, j),
            u64::try_from(t).unwrap_or(0),
        ));
    }
    Ok(out)
}

/// The most one of the job's latest [`RECENT_RUNS`] runs used (0 with no history).
pub fn expected(conn: &Connection, key: &JobKey) -> Result<u64> {
    let v: i64 = conn.query_row(
        "SELECT COALESCE(MAX(t), 0) FROM (
             SELECT SUM(u.tokens) AS t FROM jobs_runs r JOIN jobs_usage u ON u.run_id = r.id
             WHERE r.plugin_id = ?1 AND r.job_id = ?2
             GROUP BY r.id ORDER BY MAX(r.started_at) DESC LIMIT ?3)",
        params![key.plugin.as_str(), key.job, RECENT_RUNS],
        |r| r.get(0),
    )?;
    Ok(u64::try_from(v).unwrap_or(0))
}

/// Whether a run of `key` may start on `day`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// The run fits.
    Fits,
    /// No budget is set, so no job starts ([`no_budget_message`]).
    NoBudget,
    /// The run doesn't fit: `used` of `budget` tokens are gone today, and the job is expected
    /// to need `expected`.
    Over {
        used: u64,
        budget: u64,
        expected: u64,
    },
}

/// The check before a run starts.
pub fn check(conn: &Connection, key: &JobKey, day: i64) -> Result<Check> {
    let Some(budget) = daily_budget(conn)? else {
        return Ok(Check::NoBudget);
    };
    let used = used(conn, day)?;
    let expected = expected(conn, key)?;
    if used >= budget || used.saturating_add(expected) > budget {
        return Ok(Check::Over {
            used,
            budget,
            expected,
        });
    }
    Ok(Check::Fits)
}

/// The reason a run skipped for want of a budget shows, in the user's words.
pub fn no_budget_message() -> String {
    "Not started: no daily token budget is set. Set one in Settings › Add-ons, and jobs run again at their next time."
        .to_owned()
}

/// The reason a skipped run shows, in the user's words.
pub fn over_budget_message(used: u64, budget: u64, expected: u64) -> String {
    if used >= budget {
        format!(
            "The daily token budget is used up ({used} of {budget} tokens). It runs again tomorrow, or raise the budget."
        )
    } else {
        format!(
            "Not started: it usually needs about {expected} tokens, and {} of today's {budget} are left. It runs again tomorrow, or raise the budget.",
            budget - used
        )
    }
}

/// Deletes one add-on's usage.
pub(crate) fn delete_plugin(conn: &Connection, plugin: &dn_plugin_api::PluginId) -> Result<()> {
    conn.execute(
        "DELETE FROM jobs_usage WHERE plugin_id = ?1",
        [plugin.as_str()],
    )?;
    Ok(())
}

/// When today's usage reached `budget`, as the time (Unix seconds) the run that took it over
/// finished (or started, if it hasn't finished). `None` while usage is under the budget.
/// `day_start` is the start of local day `day` (Unix seconds): a run that began yesterday and
/// used tokens after midnight isn't shown at yesterday's time.
pub fn reached_at(conn: &Connection, day: i64, day_start: i64, budget: u64) -> Result<Option<i64>> {
    let mut st = conn.prepare(
        "SELECT u.tokens, MAX(COALESCE(r.finished_at, r.started_at), ?2)
         FROM jobs_usage u JOIN jobs_runs r ON r.id = u.run_id
         WHERE u.day = ?1 ORDER BY COALESCE(r.finished_at, r.started_at), u.run_id",
    )?;
    let mut total: u64 = 0;
    for row in st.query_map(params![day, day_start], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (tokens, at) = row?;
        total = total.saturating_add(u64::try_from(tokens).unwrap_or(0));
        if total >= budget {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// Deletes the usage of runs older than `before_day`, which the budget no longer needs
/// beyond the expected need of recent runs. Returns how many rows went.
pub fn forget_before(conn: &Connection, before_day: i64) -> Result<usize> {
    Ok(conn.execute("DELETE FROM jobs_usage WHERE day < ?1", [before_day])?)
}

/// One job's tokens and runs on one local day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayUsage {
    pub job_id: String,
    /// The local calendar day ([`local_day`]).
    pub day: i64,
    /// Tokens its runs used on that day.
    pub tokens: u64,
    /// Runs that started that day. A skip (missed, or over the budget) isn't a run.
    pub runs: u64,
}

/// What `plugin`'s jobs used per job and local day, from `from_day` to `to_day` inclusive,
/// by job then day. Only that add-on's rows are read; a day with neither tokens nor runs
/// is left out.
pub fn usage_for_plugin(
    conn: &Connection,
    plugin: &dn_plugin_api::PluginId,
    from_day: i64,
    to_day: i64,
    zone: &dyn LocalTime,
) -> Result<Vec<DayUsage>> {
    use std::collections::BTreeMap;
    let mut by: BTreeMap<(String, i64), (u64, u64)> = BTreeMap::new();
    let mut st = conn.prepare(
        "SELECT job_id, day, SUM(tokens) FROM jobs_usage
         WHERE plugin_id = ?1 AND day BETWEEN ?2 AND ?3 GROUP BY job_id, day",
    )?;
    for row in st.query_map(params![plugin.as_str(), from_day, to_day], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })? {
        let (job, day, t) = row?;
        by.entry((job, day)).or_default().0 = u64::try_from(t).unwrap_or(0);
    }
    // Runs by their local start day: read a day either side (no zone is more than 14 hours
    // off UTC), then bucket with the zone, which knows daylight saving.
    let mut st = conn.prepare(
        "SELECT job_id, started_at FROM jobs_runs
         WHERE plugin_id = ?1 AND outcome != 'skipped' AND started_at BETWEEN ?2 AND ?3",
    )?;
    let lo = from_day.saturating_sub(1).saturating_mul(86_400);
    let hi = to_day.saturating_add(2).saturating_mul(86_400);
    for row in st.query_map(params![plugin.as_str(), lo, hi], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (job, started) = row?;
        let day = local_day(started, zone);
        if (from_day..=to_day).contains(&day) {
            by.entry((job, day)).or_default().1 += 1;
        }
    }
    Ok(by
        .into_iter()
        .map(|((job_id, day), (tokens, runs))| DayUsage {
            job_id,
            day,
            tokens,
            runs,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{self, tests::db, tests::key};
    use dn_plugin_api::FixedOffset;

    #[test]
    fn the_day_is_local() {
        // 2026-11-23 23:30 UTC is already the 24th at UTC+1.
        let t = 1_795_392_000 + 23 * 3600 + 1800;
        assert_eq!(local_day(t, &FixedOffset(0)), 20_780);
        assert_eq!(local_day(t, &FixedOffset(3600)), 20_781);
    }

    #[test]
    fn no_budget_means_nothing_starts() {
        let conn = db();
        let k = key("daily");
        store::set_enabled(&conn, &k, true, 1).unwrap();
        let run = store::start_run(&conn, &k, 5, false, 1, 6).unwrap();
        record_usage(&conn, run, 7, 1_000_000).unwrap();
        assert_eq!(check(&conn, &k, 7).unwrap(), Check::NoBudget);
        set_daily_budget(&conn, Some(10)).unwrap();
        assert_eq!(daily_budget(&conn).unwrap(), Some(10));
        set_daily_budget(&conn, None).unwrap();
        assert_eq!(daily_budget(&conn).unwrap(), None);
    }

    #[test]
    fn usage_counts_per_job_and_day() {
        let conn = db();
        let (a, b) = (key("brief"), key("triage"));
        for k in [&a, &b] {
            store::set_enabled(&conn, k, true, 1).unwrap();
        }
        let ra = store::start_run(&conn, &a, 5, false, 1, 6).unwrap();
        record_usage(&conn, ra, 7, 300).unwrap();
        record_usage(&conn, ra, 7, 200).unwrap();
        // The same run went on past midnight.
        record_usage(&conn, ra, 8, 50).unwrap();
        let rb = store::start_run(&conn, &b, 5, false, 1, 6).unwrap();
        record_usage(&conn, rb, 7, 100).unwrap();
        assert_eq!(used(&conn, 7).unwrap(), 600);
        assert_eq!(used(&conn, 8).unwrap(), 50);
        assert_eq!(
            usage_by_job(&conn, 7).unwrap(),
            [(a.clone(), 500), (b.clone(), 100)]
        );
        assert_eq!(expected(&conn, &a).unwrap(), 550);
        // A run that "Delete all" removed isn't counted.
        record_usage(&conn, Id::new(), 7, 999).unwrap();
        assert_eq!(used(&conn, 7).unwrap(), 600);
        assert_eq!(forget_before(&conn, 8).unwrap(), 2);
        assert_eq!(used(&conn, 7).unwrap(), 0);
    }

    #[test]
    fn the_budget_is_reached_when_the_run_that_took_it_over_ended() {
        let conn = db();
        let (a, b) = (key("brief"), key("triage"));
        for k in [&a, &b] {
            store::set_enabled(&conn, k, true, 1).unwrap();
        }
        let ra = store::start_run(&conn, &a, 5, false, 1, 100).unwrap();
        record_usage(&conn, ra, 7, 300).unwrap();
        let rb = store::start_run(&conn, &b, 5, false, 1, 200).unwrap();
        record_usage(&conn, rb, 7, 300).unwrap();
        assert_eq!(reached_at(&conn, 7, 0, 700).unwrap(), None);
        // The second run took the day to 600, and 500 was already passed there.
        assert_eq!(reached_at(&conn, 7, 0, 500).unwrap(), Some(200));
        assert_eq!(reached_at(&conn, 7, 0, 300).unwrap(), Some(100));
        // A run that began before the day started shows the day's start, not yesterday's time.
        assert_eq!(reached_at(&conn, 7, 150, 300).unwrap(), Some(150));
        // Another day's usage doesn't count.
        assert_eq!(reached_at(&conn, 8, 0, 1).unwrap(), None);
    }

    #[test]
    fn an_addon_sees_only_its_own_usage_by_local_day() {
        let conn = db();
        let mine = key("brief");
        let other = JobKey::new(dn_plugin_api::PluginId::new("other").unwrap(), "brief");
        for k in [&mine, &other] {
            store::set_enabled(&conn, k, true, 1).unwrap();
        }
        // 2026-11-23 23:30 UTC: day 20780 at UTC, day 20781 at UTC+1.
        let t = 1_795_392_000 + 23 * 3600 + 1800;
        let r = store::start_run(&conn, &mine, t, false, 1, t).unwrap();
        record_usage(&conn, r, 20_781, 400).unwrap();
        let o = store::start_run(&conn, &other, t, false, 1, t).unwrap();
        record_usage(&conn, o, 20_781, 999).unwrap();
        // A skip isn't a run.
        store::record_skip(&conn, &mine, t + 60, 1, true, t + 60).unwrap();
        let zone = FixedOffset(3600);
        let u = usage_for_plugin(&conn, &mine.plugin, 20_770, 20_790, &zone).unwrap();
        assert_eq!(
            u,
            [DayUsage {
                job_id: "brief".into(),
                day: 20_781,
                tokens: 400,
                runs: 1
            }]
        );
        // At UTC the run started the day before its tokens were counted.
        let u = usage_for_plugin(&conn, &mine.plugin, 20_770, 20_790, &FixedOffset(0)).unwrap();
        assert_eq!(
            u.iter()
                .map(|d| (d.day, d.tokens, d.runs))
                .collect::<Vec<_>>(),
            [(20_780, 0, 1), (20_781, 400, 0)]
        );
        assert!(
            usage_for_plugin(&conn, &mine.plugin, 20_782, 20_790, &zone)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_run_that_would_not_fit_does_not_start() {
        let conn = db();
        let k = key("brief");
        store::set_enabled(&conn, &k, true, 1).unwrap();
        set_daily_budget(&conn, Some(1_000)).unwrap();
        assert_eq!(check(&conn, &k, 7).unwrap(), Check::Fits);
        let run = store::start_run(&conn, &k, 5, false, 1, 6).unwrap();
        record_usage(&conn, run, 7, 600).unwrap();
        // 400 left, the job needs about 600.
        assert_eq!(
            check(&conn, &k, 7).unwrap(),
            Check::Over {
                used: 600,
                budget: 1_000,
                expected: 600
            }
        );
        // Tomorrow it fits again.
        assert_eq!(check(&conn, &k, 8).unwrap(), Check::Fits);
        assert!(over_budget_message(600, 1_000, 600).contains("400 of today's 1000"));
        assert!(over_budget_message(1_200, 1_000, 0).contains("used up (1200 of 1000"));
    }
}
