//! The daily token budget as an add-on's model calls meet it: the same checks on the desktop
//! and on a Node, over the runtime's database connection (`dn_jobs::budget` holds the
//! tables and the scheduler's check before a run starts).

use dn_plugin_api::PluginError;
use rusqlite::Connection;

fn failed(e: dn_jobs::JobsError) -> PluginError {
    PluginError::failed(format!("the local database failed: {e}"))
}

fn used_up(name: &str) -> PluginError {
    PluginError::unavailable(format!(
        "{name} can't use your models from this job: the daily token budget is used up"
    ))
}

/// Refuses a job's model call once `day`'s token budget is used up: the scheduler checks
/// the budget only when a run starts.
pub fn check(conn: &Connection, name: &str, day: i64) -> Result<(), PluginError> {
    if let Some(budget) = dn_jobs::budget::daily_budget(conn).map_err(failed)?
        && dn_jobs::budget::used(conn, day).map_err(failed)? >= budget
    {
        return Err(used_up(name));
    }
    Ok(())
}

/// Reserves `tokens` of `day`'s budget for run `run`, for a call whose cost is known up
/// front (an embed), or refuses when they don't fit. The caller holds the connection for
/// the check and the record, so concurrent calls can't all pass before any of them counts.
pub fn reserve(
    conn: &Connection,
    name: &str,
    run: dn_core::Id,
    day: i64,
    tokens: u64,
) -> Result<(), PluginError> {
    if let Some(budget) = dn_jobs::budget::daily_budget(conn).map_err(failed)?
        && dn_jobs::budget::used(conn, day)
            .map_err(failed)?
            .saturating_add(tokens)
            > budget
    {
        return Err(used_up(name));
    }
    dn_jobs::budget::record_usage(conn, run, day, tokens).map_err(failed)
}
