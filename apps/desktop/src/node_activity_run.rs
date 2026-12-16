//! When the paired Node's activity is copied (#940, #999): once at start, every few minutes
//! after, and again after a growing wait when the Node couldn't be reached, so a Node that
//! was off still hears a "Delete activity" when it is back. The Activity screen reads the
//! status and can ask for a try now.

use crate::error::IpcResult;
use crate::node_activity::{Copied, copy_node_activity};
use crate::state::AppState;
use dn_sync::link;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Between two copies while the Node answers.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// The first wait after a failure; each further failure doubles it, to [`LONGEST`].
const FIRST_RETRY: Duration = Duration::from_secs(30);
const LONGEST: Duration = Duration::from_secs(30 * 60);

/// How long to wait after `failures` failures in a row (0: the Node answered).
pub(crate) fn wait_after(failures: u32) -> Duration {
    if failures == 0 {
        return EVERY;
    }
    FIRST_RETRY
        .saturating_mul(1u32 << (failures - 1).min(16))
        .min(LONGEST)
}

/// What the Activity screen shows about the paired Node's rows.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Status {
    /// A Node is paired (nothing else here means anything without one).
    pub paired: bool,
    /// When rows last came across (ms), if they ever have.
    pub last_copied_ms: Option<i64>,
    /// Why the last try failed, until one works.
    pub problem: Option<Problem>,
    /// A "Delete activity" the Node hasn't heard yet: it drops its rows when it is reached.
    pub delete_pending: bool,
    /// Failures in a row so far.
    pub failures: u32,
}

/// `code` is `node_version`, `node_refused` (the Node's words or a clock far off are in
/// `message`) or another connection problem.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

/// The background task and what it last saw.
#[derive(Default)]
pub struct Control {
    status: Mutex<Status>,
    wake: tokio::sync::Notify,
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// What a try changes in the status.
pub(crate) fn record(status: &mut Status, result: &IpcResult<Copied>, now_ms: i64) {
    match result {
        Ok(_) => {
            status.paired = true;
            status.last_copied_ms = Some(now_ms);
            status.problem = None;
            status.failures = 0;
        }
        Err(e) if e.code == "node_not_paired" => *status = Status::default(),
        Err(e) => {
            status.paired = true;
            status.failures = status.failures.saturating_add(1);
            status.problem = Some(Problem {
                code: e.code.to_string(),
                message: e.message.clone(),
            });
        }
    }
}

impl Control {
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// Stops the schedule and forgets what it saw (the Node was unpaired).
    pub(crate) fn stop(&self) {
        if let Some(t) = lock(&self.task).take() {
            t.abort();
        }
        *lock(&self.status) = Status::default();
    }
}

fn paired_node(state: &AppState) -> Option<String> {
    link::get(&*state.db().ok()?)
        .ok()
        .flatten()
        .map(|l| l.node.id.to_hex())
}

/// One try now, its result in the status. A Delete still to be told is read after, so the
/// status shows what the Node has heard.
pub async fn run_once(state: &Arc<AppState>) -> Status {
    let result = copy_node_activity(state).await;
    let pending = match (&state.executor, paired_node(state)) {
        (Some(exec), Some(node)) => exec
            .node_activity_state(&node)
            .map(|(_, to_tell)| to_tell.is_some())
            .unwrap_or(false),
        _ => false,
    };
    let mut status = lock(&state.node.activity.status);
    record(&mut status, &result, dn_store::now_ms());
    status.delete_pending = status.paired && pending;
    status.clone()
}

/// Starts the schedule if it isn't running: a try at once, then every few minutes, and after
/// a failure again after a growing wait. A Delete or Retry wakes it early. With no Node
/// paired it waits to be woken.
pub fn start(state: &Arc<AppState>) {
    let control = &state.node.activity;
    let mut task = lock(&control.task);
    if task.is_some() {
        return;
    }
    let st = state.clone();
    *task = Some(tauri::async_runtime::spawn(async move {
        loop {
            let status = run_once(&st).await;
            if !status.paired {
                st.node.activity.wake.notified().await;
                continue;
            }
            tokio::select! {
                () = tokio::time::sleep(wait_after(status.failures)) => {}
                () = st.node.activity.wake.notified() => {}
            }
        }
    }));
}

/// Something wants a try soon (a Delete, a new pairing): wakes the schedule, starting it if
/// it isn't running.
pub fn nudge(state: &Arc<AppState>) {
    let running = lock(&state.node.activity.task).is_some();
    if running {
        state.node.activity.wake.notify_one();
    } else {
        start(state);
    }
}

/// A Node was unpaired or forgotten: the schedule stops, and what was copied from it (its
/// rows and its cursor) goes. A Delete it hadn't heard can't reach it any more.
pub fn forget(state: &AppState) -> Result<(), String> {
    state.node.activity.stop();
    if let Some(exec) = &state.executor {
        exec.forget_node_activity()
            .map_err(|e| e.developer_message)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::IpcError;

    #[test]
    fn the_wait_grows_after_each_failure_to_a_limit_and_resets() {
        assert_eq!(wait_after(0), Duration::from_secs(300));
        assert_eq!(wait_after(1), Duration::from_secs(30));
        assert_eq!(wait_after(2), Duration::from_secs(60));
        assert_eq!(wait_after(3), Duration::from_secs(120));
        assert_eq!(wait_after(6), Duration::from_secs(960));
        assert_eq!(wait_after(7), LONGEST);
        assert_eq!(wait_after(u32::MAX), LONGEST);
    }

    #[test]
    fn a_failure_keeps_when_rows_last_came_and_a_success_clears_the_problem() {
        let mut s = Status::default();
        record(&mut s, &Ok(Copied::default()), 100);
        assert_eq!(
            (s.paired, s.last_copied_ms, s.failures),
            (true, Some(100), 0)
        );
        let down = Err(IpcError::new(
            "node_unreachable",
            "Couldn't reach the Node.",
        ));
        record(&mut s, &down, 200);
        record(&mut s, &down, 300);
        assert_eq!(
            s.last_copied_ms,
            Some(100),
            "the last good copy stays shown"
        );
        assert_eq!(s.failures, 2);
        assert_eq!(s.problem.as_ref().unwrap().code, "node_unreachable");
        record(&mut s, &Ok(Copied::default()), 400);
        assert_eq!(
            (s.problem.clone(), s.failures, s.last_copied_ms),
            (None, 0, Some(400))
        );
        // Unpaired: nothing is kept.
        let gone = Err(IpcError::new("node_not_paired", "no"));
        record(&mut s, &gone, 500);
        assert_eq!(s, Status::default());
    }

    /// A Node that can't be reached: the status says so with the reason, a Delete it hasn't
    /// heard stays pending, and the schedule's wait grows.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unreachable_node_leaves_a_delete_pending_and_says_why() {
        let dir = std::env::temp_dir().join(format!("dn-app-node-run-{}", dn_core::Id::new()));
        let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
        let before = run_once(&st).await;
        assert_eq!(before, Status::default(), "no Node paired: nothing to show");
        let node = dn_sync::DeviceKeys::generate().unwrap().public();
        link::save(
            &st.db().unwrap(),
            &node,
            "Home desktop",
            link::Reach {
                // Nothing listens here.
                address: Some("127.0.0.1:9"),
                relay_url: None,
            },
            5,
        )
        .unwrap();
        st.executor.as_ref().unwrap().delete_activity().unwrap();
        let after = run_once(&st).await;
        assert!(after.paired && after.delete_pending, "{after:?}");
        assert_eq!(after.failures, 1);
        assert!(after.problem.is_some_and(|p| !p.message.is_empty()));
        assert_eq!(st.node.activity.status().failures, 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
