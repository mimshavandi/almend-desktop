//! "Try this model" (#1249): the twenty-prompt check of `dn-modelcheck`, run on this device on
//! one local model when the person chooses it. The result is one JSON value in `app_settings`,
//! keyed by the model file's identity (`LocalModels::check_target`) and shown only for that
//! file. Nothing is sent anywhere; a stopped or failed run saves nothing.

use crate::local::LocalModels;
use crate::state::AppState;
use dn_agent::CancelToken;
use dn_core::model::ModelRef;
use dn_modelcheck::{Counts, TEST_SET};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};

const KEY_PREFIX: &str = "model_check:";

/// What is stored for one model file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    test_set: String,
    finished_at_ms: i64,
    counts: Counts,
}

/// What the UI gets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CheckResult {
    pub finished_at_ms: i64,
    /// The result was made with another version of the prompts: shown as out of date.
    pub out_of_date: bool,
    pub counts: Counts,
}

/// Progress of a run, in order; the last event is the run's end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckEvent {
    /// `done` of `total` prompts have finished.
    Progress { done: usize, total: usize },
    /// The run finished and the result was saved.
    Finished { result: CheckResult },
    /// The person stopped it: nothing was saved.
    Stopped,
    /// It could not finish: nothing was saved. `message` is in plain words.
    Failed { message: String },
}

fn running() -> &'static Mutex<Option<(String, CancelToken)>> {
    static R: OnceLock<Mutex<Option<(String, CancelToken)>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(None))
}

/// Frees the one running-check slot when dropped.
struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        *running().lock().unwrap_or_else(|p| p.into_inner()) = None;
    }
}

fn key(identity: &str) -> String {
    format!("{KEY_PREFIX}{identity}")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn load(conn: &Connection, identity: &str) -> rusqlite::Result<Option<Stored>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [key(identity)],
            |r| r.get(0),
        )
        .optional()?;
    // A value that no longer parses is treated as no result, not as an error to show.
    Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
}

fn view(s: Stored) -> CheckResult {
    CheckResult {
        finished_at_ms: s.finished_at_ms,
        out_of_date: s.test_set != TEST_SET,
        counts: s.counts,
    }
}

fn save(conn: &Connection, identity: &str, s: &Stored) -> Result<(), String> {
    let value = serde_json::to_string(s).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key(identity), value, now_ms()],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// The saved result for `id`'s current file, if there is one.
pub async fn result(
    state: &AppState,
    local: &LocalModels,
    id: &str,
) -> Result<Option<CheckResult>, String> {
    let identity = local
        .check_target(id)
        .await
        .map_err(|e| crate::agent::model_error(e).message)?;
    let db = state.db().map_err(|e| e.to_string())?;
    Ok(load(&db, &identity).map_err(|e| e.to_string())?.map(view))
}

/// Deletes the saved result for `id`'s current file.
pub async fn delete(state: &AppState, local: &LocalModels, id: &str) -> Result<(), String> {
    let identity = local
        .check_target(id)
        .await
        .map_err(|e| crate::agent::model_error(e).message)?;
    let db = state.db().map_err(|e| e.to_string())?;
    db.execute("DELETE FROM app_settings WHERE key = ?1", [key(&identity)])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Stops the run in progress, if any. It saves nothing.
pub fn stop() {
    if let Some((_, cancel)) = running().lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        cancel.cancel();
    }
}

/// Runs the check on `id`. Only when the person asked; one run at a time. Returns the last
/// event, after sending every event to `emit`.
pub async fn start(
    state: &AppState,
    local: &LocalModels,
    id: &str,
    emit: impl Fn(CheckEvent) + Send + Sync,
) -> CheckEvent {
    let end = run(state, local, id, &emit).await;
    emit(end.clone());
    end
}

async fn run(
    state: &AppState,
    local: &LocalModels,
    id: &str,
    emit: &(impl Fn(CheckEvent) + Send + Sync),
) -> CheckEvent {
    let failed = |message: String| CheckEvent::Failed { message };
    let cancel = CancelToken::new();
    // Taken first and held until this future ends, however it ends (also when the window
    // closes and the command is dropped), so Stop works from the start and a later check is
    // never refused by a run that is gone.
    let _slot = {
        let mut slot = running().lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_some() {
            return failed("A check is already running.".into());
        }
        *slot = Some((id.to_string(), cancel.clone()));
        Slot
    };
    let identity = match local.check_target(id).await {
        Ok(i) => i,
        Err(e) => return failed(crate::agent::model_error(e).message),
    };
    let outcome = async {
        // Loading a model can take a while; Stop ends the wait.
        let model = tokio::select! {
            m = local.chat_model(id) => {
                m.map_err(|e| failed(crate::agent::model_error(e).message))?
            }
            () = cancel.cancelled() => return Err(CheckEvent::Stopped),
        };
        let model_ref = ModelRef::Local {
            model_id: id.to_string(),
        };
        let mut progress = |done, total| emit(CheckEvent::Progress { done, total });
        dn_modelcheck::run(&*model, model_ref, &cancel, &mut progress)
            .await
            .map_err(|_| CheckEvent::Stopped)
    }
    .await;
    let runs = match outcome {
        Ok(r) => r,
        Err(end) => return end,
    };
    let stored = Stored {
        test_set: TEST_SET.into(),
        finished_at_ms: now_ms(),
        counts: Counts::from_outcomes(&runs),
    };
    // Stop pressed while the last prompt finished: nothing is saved.
    if cancel.is_cancelled() {
        return CheckEvent::Stopped;
    }
    // The file must still be the one the check started on.
    match local.check_target(id).await {
        Ok(now) if now == identity => {}
        _ => return failed("The model file changed during the check. Nothing was saved.".into()),
    }
    let saved = state
        .db()
        .map_err(|e| e.to_string())
        .and_then(|db| save(&db, &identity, &stored));
    match saved {
        Ok(()) => CheckEvent::Finished {
            result: view(stored),
        },
        Err(e) => failed(format!("The result couldn't be saved: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);",
        )
        .unwrap();
        c
    }

    fn stored(test_set: &str) -> Stored {
        Stored {
            test_set: test_set.into(),
            finished_at_ms: 5,
            counts: Counts::from_outcomes(&[]),
        }
    }

    #[test]
    fn the_running_slot_is_freed_when_the_run_is_dropped() {
        *running().lock().unwrap() = Some(("m".into(), CancelToken::new()));
        drop(Slot);
        assert!(running().lock().unwrap().is_none());
    }

    #[test]
    fn a_result_is_found_only_under_the_identity_of_its_file() {
        let c = conn();
        save(&c, "sha256:aa", &stored(TEST_SET)).unwrap();
        assert!(load(&c, "sha256:aa").unwrap().is_some());
        assert!(load(&c, "sha256:bb").unwrap().is_none());
    }

    #[test]
    fn a_result_of_another_test_set_is_out_of_date_and_garbage_is_no_result() {
        let c = conn();
        save(&c, "x", &stored("0")).unwrap();
        assert!(view(load(&c, "x").unwrap().unwrap()).out_of_date);
        save(&c, "y", &stored(TEST_SET)).unwrap();
        assert!(!view(load(&c, "y").unwrap().unwrap()).out_of_date);
        c.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES ('model_check:z', 'nope', 0)",
            [],
        )
        .unwrap();
        assert!(load(&c, "z").unwrap().is_none());
    }
}
