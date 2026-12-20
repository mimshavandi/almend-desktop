//! Stop everything (#1252): one command that ends what Almend is doing now.
//!
//! In this order:
//!
//! 1. every running answer, in every chat, stops and keeps what it wrote (a tool call it was
//!    running is cancelled with it);
//! 2. every add-on job stops and **Pause all background jobs** is turned on, here and on the
//!    paired Node when it answers (a Node that doesn't is named in the result);
//! 3. model calls that belong to no chat (an artifact's) are cancelled.
//!
//! It deletes nothing and changes no setting but that switch: downloads, tool servers and
//! sync go on. Jobs stay paused until the person turns the switch off or chooses **Resume
//! jobs** in the result, which uses the commands the Add-ons screen uses.
//!
//! With nothing running it does nothing, and says so.

use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// How long an answer gets to store what it wrote before it is reported as not stopped.
const ANSWER_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(5)
};

/// How long the paired Node gets to answer once reached, and how long the whole attempt (the
/// connection included) may take: the person is waiting for the result.
const NODE_ANSWER_SECS: u64 = 10;
const NODE_TOTAL: Duration = Duration::from_secs(15);

/// What is running now, for the toolbar button and its tooltip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Running {
    /// Answers streaming, in every chat.
    pub answers: u32,
    /// Background jobs running (at most one runs at a time).
    pub jobs: u32,
    /// Model calls that belong to no chat.
    pub model_calls: u32,
}

impl Running {
    pub fn none(&self) -> bool {
        self.answers == 0 && self.jobs == 0 && self.model_calls == 0
    }
}

pub fn running(state: &AppState) -> Running {
    Running {
        answers: state.answers_running() as u32,
        jobs: u32::from(state.addons.jobs.is_running()),
        model_calls: state.side_calls_running() as u32,
    }
}

/// What happened on the paired Node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum NodeStop {
    /// This computer has no Node.
    NotPaired,
    /// The Node paused its jobs and said so.
    Paused,
    /// The Node didn't confirm; its jobs may still be running.
    NoAnswer { message: String },
}

/// The result, for the toast.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Summary {
    /// Nothing was running, so nothing was done.
    pub idle: bool,
    /// Answers that were running and were stopped.
    pub answers: u32,
    /// Of those, answers that had not ended in time: they may still store their text.
    pub answers_left: u32,
    /// A job was running and was stopped.
    pub job_stopped: bool,
    /// Model calls of no chat that were cancelled.
    pub model_calls: u32,
    /// This computer's background jobs are paused.
    pub jobs_paused: bool,
    /// They were already paused (by the person) before this ran, so **Resume jobs** leaves
    /// them alone.
    pub jobs_were_paused: bool,
    /// Why they could not be paused, when `jobs_paused` is false.
    pub jobs_error: Option<String>,
    pub node: NodeStop,
}

pub async fn run(state: &Arc<AppState>) -> IpcResult<Summary> {
    // A second one (a menu item pressed twice) is refused while the first runs.
    if state.stopping.swap(true, Ordering::SeqCst) {
        return Err(IpcError::new("busy", "Already stopping."));
    }
    let _done = ClearOnDrop(Arc::clone(state));
    stop(state).await
}

struct ClearOnDrop(Arc<AppState>);
impl Drop for ClearOnDrop {
    fn drop(&mut self) {
        self.0.stopping.store(false, Ordering::SeqCst);
    }
}

async fn stop(state: &Arc<AppState>) -> IpcResult<Summary> {
    let before = running(state);
    if before.none() {
        return Ok(Summary {
            idle: true,
            answers: 0,
            answers_left: 0,
            job_stopped: false,
            model_calls: 0,
            jobs_paused: false,
            jobs_were_paused: false,
            jobs_error: None,
            node: NodeStop::NotPaired,
        });
    }
    // 1. Answers.
    let (answers, answers_left) = state.stop_answers(ANSWER_WAIT).await;
    // 2. Jobs here, which pausing stops. Their model calls end with them.
    let job_running = state.addons.jobs.is_running();
    let jobs_were_paused = state.addons.jobs.paused(state).unwrap_or(false);
    let paused = {
        let st = Arc::clone(state);
        tauri::async_runtime::spawn_blocking(move || st.addons.jobs.set_paused(&st, true))
            .await
            .map_err(|e| IpcError::new("stop", e.to_string()))?
    };
    // 3. Model calls of no chat.
    let model_calls = state.stop_side_calls();
    // The Node last: it may take its whole wait, and everything here is already stopped.
    let node = match tokio::time::timeout(
        NODE_TOTAL,
        crate::addons::commands::set_node_paused(state, true, NODE_ANSWER_SECS),
    )
    .await
    {
        Ok(Ok(true)) => NodeStop::Paused,
        Ok(Ok(false)) => NodeStop::NoAnswer {
            message: "The Node didn't pause its jobs.".into(),
        },
        Ok(Err(e)) if e.code == "node_not_paired" => NodeStop::NotPaired,
        Ok(Err(e)) => NodeStop::NoAnswer { message: e.message },
        Err(_) => NodeStop::NoAnswer {
            message: "The Node didn't answer in time.".into(),
        },
    };
    Ok(Summary {
        idle: false,
        answers: answers as u32,
        answers_left: answers_left as u32,
        job_stopped: job_running && paused.is_ok(),
        model_calls: model_calls as u32,
        jobs_paused: paused.is_ok(),
        jobs_were_paused,
        jobs_error: paused.err(),
        node,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> Arc<AppState> {
        let mut s = AppState::in_memory().unwrap();
        // The jobs' own database, which a running app opens next to the main one.
        let jobs =
            dn_store::open_in_memory(&[dn_store::MigrationSet::new("jobs", dn_jobs::migrations())])
                .unwrap();
        s.jobs_db = Some(Arc::new(std::sync::Mutex::new(jobs)));
        Arc::new(s)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn with_nothing_running_it_does_nothing_and_says_so() {
        let st = test_state();
        let s = run(&st).await.unwrap();
        assert!(s.idle);
        assert_eq!((s.answers, s.model_calls), (0, 0));
        // Nothing was paused: the switch is the person's.
        assert!(!st.addons.jobs.paused(&st).unwrap());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn it_stops_every_answer_in_every_chat_and_pauses_the_jobs() {
        let st = test_state();
        let a = st.create_conversation().unwrap();
        let b = st.create_conversation().unwrap();
        let (ra, rb) = (st.reserve(a.id).unwrap(), st.reserve(b.id).unwrap());
        let ((ta, ca), (tb, cb)) = (ra.into_parts(), rb.into_parts());
        assert_eq!(running(&st).answers, 2);
        // Each answer ends the way a real one does: it sees its token cancelled, then
        // releases its slot.
        for (c, token, cancel) in [(a.id, ta, ca), (b.id, tb, cb)] {
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                cancel.cancelled().await;
                st.release(c, token);
            });
        }
        let s = run(&st).await.unwrap();
        assert!(!s.idle);
        assert_eq!((s.answers, s.answers_left), (2, 0));
        assert!(s.jobs_paused, "{:?}", s.jobs_error);
        assert!(st.addons.jobs.paused(&st).unwrap(), "jobs stay paused");
        assert_eq!(running(&st).answers, 0);
        // No Node here.
        assert_eq!(s.node, NodeStop::NotPaired);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_that_does_not_end_in_time_is_named_and_its_chat_is_freed() {
        let st = test_state();
        let c = st.create_conversation().unwrap();
        let (_, cancel) = st.reserve(c.id).unwrap().into_parts();
        let s = run(&st).await.unwrap();
        assert_eq!((s.answers, s.answers_left), (1, 1));
        assert!(cancel.is_cancelled(), "it was told to stop");
        // The chat can be written to again, as after Stop.
        assert!(st.reserve(c.id).is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_started_in_the_same_chat_meanwhile_is_left_alone() {
        let st = test_state();
        let c = st.create_conversation().unwrap();
        let (token, cancel) = st.reserve(c.id).unwrap().into_parts();
        let newer = Arc::new(std::sync::Mutex::new(None));
        {
            let (st, newer) = (Arc::clone(&st), Arc::clone(&newer));
            tokio::spawn(async move {
                cancel.cancelled().await;
                // The first answer ends, and the person sends the next one at once.
                st.release(c.id, token);
                *newer.lock().unwrap() = Some(st.reserve(c.id).unwrap().into_parts());
            });
        }
        let s = run(&st).await.unwrap();
        assert_eq!((s.answers, s.answers_left), (1, 0));
        let (_, newer_cancel) = newer
            .lock()
            .unwrap()
            .take()
            .expect("the next answer started");
        assert!(
            !newer_cancel.is_cancelled(),
            "the new answer was not stopped"
        );
        assert_eq!(running(&st).answers, 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_model_call_of_no_chat_is_cancelled_and_counted() {
        let st = test_state();
        let cancel = dn_agent::CancelToken::new();
        let guard = st.track_side_call(&cancel);
        assert_eq!(running(&st).model_calls, 1);
        let s = run(&st).await.unwrap();
        assert_eq!(s.model_calls, 1);
        assert!(cancel.is_cancelled());
        drop(guard);
        assert_eq!(running(&st).model_calls, 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_stop_while_one_runs_is_refused() {
        let st = test_state();
        st.stopping.store(true, Ordering::SeqCst);
        let e = run(&st).await.unwrap_err();
        assert_eq!(e.code, "busy");
    }
}
