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
const NODE_LOOK_SECS: u64 = 3;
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
    /// The Node paused its jobs and said so. `resumable`: they were running before, so
    /// **Resume jobs** may start them again; a pause the person set (or one the Node
    /// couldn't say) is left as it is.
    Paused { resumable: bool },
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
    /// A job was running and has ended.
    pub job_stopped: bool,
    /// A job was running and had not ended when the wait was over: it may still finish.
    pub job_left: bool,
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
        self.0.refusing.store(false, Ordering::SeqCst);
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
            job_left: false,
            model_calls: 0,
            jobs_paused: false,
            jobs_were_paused: false,
            jobs_error: None,
            node: NodeStop::NotPaired,
        });
    }
    // From here until the Node is asked: no new answer starts (so none is missed between the
    // look and the stop), and a model call that starts is stopped with the others.
    state.refusing.store(true, Ordering::SeqCst);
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
    // The job ends with its cancel, a little later: it is reported as stopped once it has.
    let mut job_left = job_running && paused.is_ok();
    let until = std::time::Instant::now() + ANSWER_WAIT;
    while job_left && std::time::Instant::now() < until {
        if !state.addons.jobs.is_running() {
            job_left = false;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // 3. Model calls of no chat.
    let model_calls = state.stop_side_calls();
    // What runs here is stopped: answers may start again, though jobs stay paused.
    state.refusing.store(false, Ordering::SeqCst);
    // The Node last: it may take its whole wait, and everything here is already stopped.
    let node = match tokio::time::timeout(NODE_TOTAL, async {
        let was = crate::addons::commands::node_jobs_paused(state, NODE_LOOK_SECS).await;
        crate::addons::commands::set_node_paused(state, true, NODE_ANSWER_SECS)
            .await
            .map(|paused| (paused, was))
    })
    .await
    {
        Ok(Ok((true, was))) => NodeStop::Paused {
            resumable: was == Some(false),
        },
        Ok(Ok((false, _))) => NodeStop::NoAnswer {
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
        job_stopped: job_running && paused.is_ok() && !job_left,
        job_left,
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
    async fn a_chat_whose_answer_ends_in_the_stop_cant_start_the_next_until_it_is_over() {
        let st = test_state();
        let c = st.create_conversation().unwrap();
        let (token, cancel) = st.reserve(c.id).unwrap().into_parts();
        let refused = Arc::new(std::sync::Mutex::new(None));
        {
            let (st, refused) = (Arc::clone(&st), Arc::clone(&refused));
            tokio::spawn(async move {
                cancel.cancelled().await;
                // The first answer ends, and the person sends the next one at once.
                st.release(c.id, token);
                *refused.lock().unwrap() = Some(st.reserve(c.id).err().map(|e| e.code));
            });
        }
        let s = run(&st).await.unwrap();
        assert_eq!((s.answers, s.answers_left), (1, 0));
        assert_eq!(
            refused.lock().unwrap().take().unwrap(),
            Some("stopping"),
            "the next answer waits for the stop to end"
        );
        // Once it is over the chat is free again.
        assert_eq!(running(&st).answers, 0);
        assert!(st.reserve(c.id).is_ok());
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
    async fn no_answer_starts_while_it_stops_and_none_is_missed() {
        let st = test_state();
        let c = st.create_conversation().unwrap();
        st.refusing.store(true, Ordering::SeqCst);
        assert_eq!(st.reserve(c.id).err().unwrap().code, "stopping");
        let late = st.track_side_call(&dn_agent::CancelToken::new());
        drop(late);
        st.refusing.store(false, Ordering::SeqCst);
        assert!(st.reserve(c.id).is_ok());
    }

    /// Starts up to eight answers from another thread, after `delay`, and ends each one when
    /// it is stopped, as an answer does. Stops at the first refusal. Returns what started and
    /// whether a refusal was seen.
    fn start_answers(
        st: &Arc<AppState>,
        chats: Vec<dn_core::Id>,
        go: Arc<std::sync::Barrier>,
        delay: std::time::Duration,
    ) -> std::thread::JoinHandle<(Vec<dn_agent::CancelToken>, bool)> {
        let (st, rt) = (Arc::clone(st), tokio::runtime::Handle::current());
        std::thread::spawn(move || {
            go.wait();
            std::thread::sleep(delay);
            let mut started = Vec::new();
            for c in chats {
                match st.reserve(c) {
                    Ok(r) => {
                        let (token, cancel) = r.into_parts();
                        let (st, waits) = (Arc::clone(&st), cancel.clone());
                        rt.spawn(async move {
                            waits.cancelled().await;
                            st.release(c, token);
                        });
                        started.push(cancel);
                    }
                    Err(e) => {
                        assert_eq!(e.code, "stopping");
                        return (started, true);
                    }
                }
            }
            (started, false)
        })
    }

    /// The gate itself, with no timing to lean on: while `refusing` is set an answer that tries
    /// to start is refused, and one that started before it was set is in the list the stop
    /// takes, so it is cancelled. The gate stays up until every starter is done, so a thread
    /// that is slow to run (a busy CI machine) is refused, not left running. Delays of a few
    /// hundred microseconds put the start before, during and after the stop.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_gate_stops_or_refuses_every_answer_that_starts_as_it_stops() {
        for i in 0..80u64 {
            let st = test_state();
            let chats: Vec<_> = (0..8)
                .map(|_| st.create_conversation().unwrap().id)
                .collect();
            let go = Arc::new(std::sync::Barrier::new(2));
            let starter = start_answers(
                &st,
                chats.clone(),
                Arc::clone(&go),
                std::time::Duration::from_micros(i * 19 % 300),
            );
            go.wait();
            st.refusing.store(true, Ordering::SeqCst);
            st.stop_answers(Duration::from_secs(1)).await;
            let (started, refused) = starter.join().unwrap();
            // Every answer that got in was stopped; the rest were refused.
            assert!(
                started.iter().all(|c| c.is_cancelled()),
                "an answer that started was missed (iteration {i})"
            );
            assert!(started.len() == chats.len() || refused);
            st.refusing.store(false, Ordering::SeqCst);
        }
    }

    /// The same through the whole command, which lifts the gate when it is done. A chat that
    /// starts after that is a new answer, not a missed one, so the check covers only what
    /// started before the first refusal: those were all in the list the stop took. (A starter
    /// that never sees a refusal started before the stop looked or after it ended; the gate
    /// test above covers the first, and the second is allowed.)
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_answer_that_starts_as_it_stops_is_stopped_or_refused() {
        for i in 0..25u64 {
            let st = test_state();
            let first = st.create_conversation().unwrap();
            let (token, cancel) = st.reserve(first.id).unwrap().into_parts();
            {
                // Ends when it is stopped, as an answer does.
                let st = Arc::clone(&st);
                tokio::spawn(async move {
                    cancel.cancelled().await;
                    st.release(first.id, token);
                });
            }
            let chats: Vec<_> = (0..8)
                .map(|_| st.create_conversation().unwrap().id)
                .collect();
            let go = Arc::new(std::sync::Barrier::new(2));
            let starter = start_answers(
                &st,
                chats,
                Arc::clone(&go),
                std::time::Duration::from_micros(i * 400),
            );
            go.wait();
            run(&st).await.unwrap();
            let (started, refused) = starter.join().unwrap();
            if refused {
                for cancel in started {
                    assert!(cancel.is_cancelled(), "an answer that started was missed");
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_stop_while_one_runs_is_refused() {
        let st = test_state();
        st.stopping.store(true, Ordering::SeqCst);
        let e = run(&st).await.unwrap_err();
        assert_eq!(e.code, "busy");
    }
}
