// SPDX-License-Identifier: Elastic-2.0
//! When the paired Node's activity is copied (#940, #999): once at start, every few minutes
//! after, and again after a growing wait when the Node couldn't be reached, so a Node that
//! was off still hears a "Delete activity" when it is back. The Activity screen reads the
//! status and can ask for a try now.

use crate::error::IpcResult;
use crate::host::AppState;
use crate::node_activity::{Copied, copy_node_activity};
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
    /// The paired Node's name, for the screen's words.
    pub name: Option<String>,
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

/// Codes after which waiting won't help (the Node's clock, its version, a database that
/// refuses): the schedule goes straight to its longest wait. A manual Retry still tries.
fn lasting(code: &str) -> bool {
    matches!(code, "node_refused" | "node_version" | "activity")
}

/// How long the schedule waits after what `status` says.
pub(crate) fn wait_for(status: &Status) -> Duration {
    match &status.problem {
        Some(p) if lasting(&p.code) => LONGEST,
        _ => wait_after(status.failures),
    }
}

/// The background task and what it last saw.
pub struct Control {
    status: Mutex<Status>,
    wake: tokio::sync::Notify,
    task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    /// One run at a time: the schedule's and a Retry's never share the Node (a second
    /// channel would import the same page twice and read as a refusal).
    run: tokio::sync::Mutex<()>,
    /// Set when the Node is unpaired, cleared when one is paired: a run that finds it set
    /// writes nothing.
    stopped: Arc<tokio::sync::watch::Sender<bool>>,
    /// Held by the schedule's task while it exists (a test sees that it ended).
    alive: Arc<()>,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            status: Mutex::default(),
            wake: tokio::sync::Notify::new(),
            task: Mutex::default(),
            run: tokio::sync::Mutex::new(()),
            stopped: Arc::new(tokio::sync::watch::channel(false).0),
            alive: Arc::new(()),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The Node's own words and name are shown on the screen: cut to a length that fits a line or two.
const MAX_MESSAGE_CHARS: usize = 200;
const MAX_NAME_CHARS: usize = 100;

fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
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
                message: cut(&e.message, MAX_MESSAGE_CHARS),
            });
        }
    }
}

impl Control {
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// Whether the schedule's task exists.
    #[cfg(test)]
    pub(crate) fn scheduled(&self) -> bool {
        lock(&self.task).is_some()
    }
}

/// The paired Node's id and name.
fn paired_node(state: &AppState) -> Option<(String, String)> {
    link::get(&*state.db().ok()?)
        .ok()
        .flatten()
        .map(|l| (l.node.id.to_hex(), l.node.name.clone()))
}

/// Whether the Node is still paired, for a run to ask.
type Live = Arc<dyn Fn() -> bool + Send + Sync>;

/// One try now, its result in the status; it waits for a run in progress first. A Delete
/// still to be told is read after, so the status shows what the Node has heard. After the
/// Node was unpaired it does nothing and returns the empty status.
pub async fn run_once(state: &Arc<AppState>) -> Status {
    let st = state.clone();
    run_with(state, move |live| async move {
        copy_node_activity(&st, &*live).await
    })
    .await
}

/// [`run_once`] with the copy given: a run that stop_and_wait finds going is dropped at its
/// next await (a Node that stopped answering can't hold an unpair).
async fn run_with<F, Fut>(state: &Arc<AppState>, copy: F) -> Status
where
    F: FnOnce(Live) -> Fut,
    Fut: std::future::Future<Output = IpcResult<Copied>>,
{
    let control = &state.node().activity;
    let _one_at_a_time = control.run.lock().await;
    let flag = control.stopped.clone();
    let live = move || !*flag.borrow();
    if !live() {
        return Status::default();
    }
    let mut stopped = control.stopped.subscribe();
    let result = tokio::select! {
        r = copy(Arc::new(live.clone())) => r,
        _ = stopped.wait_for(|s| *s) => return Status::default(),
    };
    if matches!(&result, Err(e) if e.code == "activity_stopped") {
        return Status::default();
    }
    let node = paired_node(state);
    let pending = match (state.executor(), &node) {
        (Some(exec), Some((node, _))) => exec
            .node_activity_state(node)
            .map(|(_, to_tell)| to_tell.is_some())
            .unwrap_or(false),
        _ => false,
    };
    let mut status = lock(&control.status);
    if !live() {
        return Status::default();
    }
    record(&mut status, &result, dn_store::now_ms());
    status.delete_pending = status.paired && pending;
    status.name = node
        .map(|(_, name)| cut(&name, MAX_NAME_CHARS))
        .filter(|_| status.paired);
    status.clone()
}

/// Starts the schedule if it isn't running (a stop stays: only [`resume`] lifts it): a try
/// at once, then every few minutes, and after a failure again after a growing wait. A
/// Delete or Retry wakes it early. With no Node paired it waits to be woken.
/// Returns whether it started one.
pub fn start(state: &Arc<AppState>) -> bool {
    let control = &state.node().activity;
    let mut task = lock(&control.task);
    // Under the lock: a stop that takes the task after this can't be followed by a task it
    // didn't see.
    if *control.stopped.borrow() || task.is_some() {
        return false;
    }
    let st = state.clone();
    let alive = control.alive.clone();
    *task = Some(tauri::async_runtime::spawn(async move {
        let _alive = alive;
        loop {
            let status = run_once(&st).await;
            if !status.paired {
                st.node().activity.wake.notified().await;
                continue;
            }
            tokio::select! {
                () = tokio::time::sleep(wait_for(&status)) => {}
                () = st.node().activity.wake.notified() => {}
            }
        }
    }));
    true
}

/// Something wants a try soon (a Delete): wakes the schedule, starting it if it isn't
/// running. While the Node is being unpaired it does nothing.
pub fn nudge(state: &Arc<AppState>) {
    let control = &state.node().activity;
    let running = lock(&control.task).is_some();
    if running {
        control.wake.notify_one();
    } else {
        start(state);
    }
}

/// A Node was paired (or unpairing failed and the pairing stays): copying may run again. Only
/// this lifts a stop.
pub fn resume(state: &Arc<AppState>) {
    state.node().activity.stopped.send_replace(false);
    // A task that was already waiting for a Node (or left from a race) tries now; a new one
    // tries at once anyway.
    if !start(state) {
        state.node().activity.wake.notify_one();
    }
}

/// Passes `result` on; when it is an error the pairing is still there, so copying resumes.
pub fn resume_on_error<T, E>(state: &Arc<AppState>, result: Result<T, E>) -> Result<T, E> {
    if result.is_err() {
        resume(state);
    }
    result
}

/// The Node is being unpaired or forgotten: the schedule ends, a run in progress finishes
/// (or is cut between two awaits), and no run after this writes anything until a Node is
/// paired again. Call it before [`forget`].
pub async fn stop_and_wait(state: &AppState) {
    let control = &state.node().activity;
    control.stopped.send_replace(true);
    let task = lock(&control.task).take();
    if let Some(t) = task {
        t.abort();
        let _ = t.await;
    }
    // A run that was already going (the schedule's or a Retry's) ends here.
    let _gone = control.run.lock().await;
    *lock(&control.status) = Status::default();
}

/// What was copied from the Node (its rows and its cursor) goes. A Delete it hadn't heard
/// can't reach it any more. After [`stop_and_wait`].
pub fn forget(state: &AppState) -> Result<(), String> {
    if let Some(exec) = state.executor() {
        exec.forget_node_activity()
            .map_err(|e| e.developer_message)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::IpcError;

    /// What the app's Delete does: the rows go, then the schedule is told.
    fn delete_activity(st: &Arc<AppState>) {
        st.executor().unwrap().delete_activity().unwrap();
        nudge(st);
    }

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

    fn open(tag: &str) -> (Arc<AppState>, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("dn-app-node-run-{tag}-{}", dn_core::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let st = crate::test_host::open_for_tests(&dir.join("db.sqlite3"));
        (st, dir)
    }

    /// Pairs a Node nothing listens for.
    fn pair_unreachable(st: &AppState) {
        let node = dn_sync::DeviceKeys::generate().unwrap().public();
        link::save(
            &st.db().unwrap(),
            &node,
            "Home desktop",
            link::Reach {
                address: Some("127.0.0.1:9"),
                relay_url: None,
            },
            5,
        )
        .unwrap();
    }

    /// Waits (up to 10 s, only as a ceiling: well under the 30 s retry wait) until `f` holds.
    async fn until(f: impl Fn() -> bool) -> bool {
        for _ in 0..200 {
            if f() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// A Node that can't be reached: the status says so with the reason, a Delete it hasn't
    /// heard stays pending, and the schedule's wait grows.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unreachable_node_leaves_a_delete_pending_and_says_why() {
        let (st, dir) = open("down");
        assert_eq!(run_once(&st).await, Status::default(), "no Node paired");
        pair_unreachable(&st);
        st.executor().unwrap().delete_activity().unwrap();
        let after = run_once(&st).await;
        assert!(after.paired && after.delete_pending, "{after:?}");
        assert_eq!(after.failures, 1);
        assert_eq!(after.name.as_deref(), Some("Home desktop"));
        assert!(after.problem.is_some_and(|p| !p.message.is_empty()));
        assert_eq!(st.node().activity.status().failures, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A Delete not yet told is still pending after the app restarts.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pending_delete_survives_a_restart() {
        let (st, dir) = open("restart");
        pair_unreachable(&st);
        st.executor().unwrap().delete_activity().unwrap();
        let keys = st.secret_store().clone();
        drop(st);
        let again = crate::test_host::reopen_for_tests(&dir.join("db.sqlite3"), keys);
        let status = run_once(&again).await;
        assert!(status.delete_pending, "{status:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The schedule tries at once (not after its first wait), and a Delete wakes it before
    /// its retry wait is over.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_schedule_tries_at_once_and_a_delete_wakes_it() {
        let (st, dir) = open("sched");
        pair_unreachable(&st);
        start(&st);
        assert!(
            until(|| st.node().activity.status().failures == 1).await,
            "no first try"
        );
        // Now it sleeps for its 30 s retry wait; a Delete runs it again.
        delete_activity(&st);
        assert!(
            until(|| st.node().activity.status().failures == 2).await,
            "a Delete didn't wake the schedule"
        );
        stop_and_wait(&st).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A try waits for the one in progress; they never run side by side.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_retry_waits_for_the_run_in_progress() {
        let (st, dir) = open("single");
        pair_unreachable(&st);
        let busy = st.node().activity.run.lock().await;
        let st2 = st.clone();
        let retry = tokio::spawn(async move { run_once(&st2).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!retry.is_finished(), "ran beside another run");
        assert_eq!(st.node().activity.status().failures, 0);
        drop(busy);
        assert_eq!(retry.await.unwrap().failures, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Unpairing waits for a run in progress, ends the schedule, and after it nothing runs
    /// or writes until a Node is paired again.
    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_waits_for_a_run_and_nothing_runs_after() {
        let (st, dir) = open("stop");
        pair_unreachable(&st);
        start(&st);
        assert!(until(|| st.node().activity.status().failures == 1).await);
        let busy = st.node().activity.run.lock().await;
        let st2 = st.clone();
        let stopping = tokio::spawn(async move { stop_and_wait(&st2).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!stopping.is_finished(), "didn't wait for the run");
        drop(busy);
        stopping.await.unwrap();
        assert!(
            lock(&st.node().activity.task).is_none(),
            "the schedule still exists"
        );
        // The schedule's task, which holds a clone of the state, is gone.
        assert_eq!(
            Arc::strong_count(&st.node().activity.alive),
            1,
            "the schedule's task is still alive"
        );
        assert_eq!(st.node().activity.status(), Status::default());
        // A late Retry changes nothing.
        assert_eq!(run_once(&st).await, Status::default());
        assert_eq!(st.node().activity.status(), Status::default());
        // A Delete after the stop starts nothing (the Node is still being forgotten).
        delete_activity(&st);
        assert!(
            lock(&st.node().activity.task).is_none(),
            "a Delete started a schedule"
        );
        assert_eq!(st.node().activity.status(), Status::default());
        // Only pairing again starts it afresh.
        resume(&st);
        assert!(
            until(|| st.node().activity.status().failures == 1).await,
            "not restarted"
        );
        stop_and_wait(&st).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_refusal_that_waiting_cannot_fix_goes_straight_to_the_longest_wait() {
        let mut s = Status::default();
        let refused = Err(IpcError::new("node_refused", "clock"));
        record(&mut s, &refused, 1);
        assert_eq!(wait_for(&s), LONGEST);
        let mut s = Status::default();
        record(&mut s, &Err(IpcError::new("node_unreachable", "down")), 1);
        assert_eq!(wait_for(&s), Duration::from_secs(30));
    }

    /// A Node that accepted and never answers can't hold up an unpair: the run in progress is
    /// dropped when the stop comes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_node_that_never_answers_does_not_hold_the_stop() {
        let (st, dir) = open("hang");
        let runner = {
            let st = st.clone();
            tokio::spawn(async move {
                run_with(&st, |_live| std::future::pending::<IpcResult<Copied>>()).await
            })
        };
        // The run holds the lock.
        assert!(until(|| st.node().activity.run.try_lock().is_err()).await);
        tokio::time::timeout(Duration::from_secs(10), stop_and_wait(&st))
            .await
            .expect("the stop hung on a Node that never answers");
        assert_eq!(runner.await.unwrap(), Status::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// When unpairing fails after the stop, the pairing is still there and copying resumes;
    /// when it works, nothing restarts.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_unpair_resumes_copying() {
        let (st, dir) = open("failed");
        pair_unreachable(&st);
        stop_and_wait(&st).await;
        assert!(resume_on_error(&st, Ok::<(), ()>(())).is_ok());
        assert!(
            lock(&st.node().activity.task).is_none(),
            "restarted after success"
        );
        assert!(resume_on_error(&st, Err::<(), _>("nope")).is_err());
        assert!(
            until(|| st.node().activity.status().failures == 1).await,
            "not resumed"
        );
        stop_and_wait(&st).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A schedule waiting for a Node (nothing paired when it started) tries as soon as pairing
    /// resumes it, not at the next Delete or restart.
    #[tokio::test(flavor = "multi_thread")]
    async fn resuming_wakes_a_schedule_that_was_waiting_for_a_node() {
        let (st, dir) = open("waiting");
        start(&st);
        // Nothing paired: its first try finds no Node and it waits to be woken.
        assert!(until(|| st.node().activity.scheduled()).await);
        tokio::time::sleep(Duration::from_millis(300)).await;
        pair_unreachable(&st);
        resume(&st);
        assert!(
            until(|| st.node().activity.status().failures == 1).await,
            "pairing didn't wake the waiting schedule"
        );
        stop_and_wait(&st).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A Node's words and name are cut before they reach the screen.
    #[test]
    fn a_nodes_long_words_are_cut_before_they_are_shown() {
        let mut status = Status::default();
        let long = IpcError::new("node_refused", "x".repeat(10_000));
        record(&mut status, &Err(long), 5);
        assert_eq!(
            status.problem.unwrap().message.chars().count(),
            MAX_MESSAGE_CHARS
        );
        assert_eq!(
            cut(&"é".repeat(500), MAX_NAME_CHARS).chars().count(),
            MAX_NAME_CHARS
        );
    }
}
