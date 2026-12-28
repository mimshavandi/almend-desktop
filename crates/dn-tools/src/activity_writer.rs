//! The thread that writes activity rows (#897), off the call path.
//!
//! A finished call hands its row to a bounded queue and goes on; one thread, with a database
//! connection of its own, writes them in order. That connection never waits inside SQLite
//! (`busy_timeout` 0): a busy database is retried here, with short pauses, until the row's
//! budget (counted from when it was queued) is spent. So the ledger's connection, and the
//! calls that use it, are never held up by an activity row, and a burst of rows can't take
//! longer than one budget to be written or counted.
//!
//! Deleting activity never waits for this queue. A delete first bumps the epoch (or lists
//! the chat as forgotten), and a row is written only inside its own write transaction, after
//! checking that its call started in the current epoch and its chat isn't forgotten. A row
//! that lost that race is dropped; one written first is removed by the delete that follows.

use crate::error::{ToolError, ToolErrorKind};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// How long an activity row keeps trying while SQLite says busy, from when it was queued.
/// The app's own transactions can hold the lock back to back for a second or more.
pub(crate) const BUDGET: Duration = Duration::from_secs(5);
/// The longest pause between tries.
const PAUSE_MAX: Duration = Duration::from_millis(50);
/// Rows waiting; one more is counted unrecorded instead of waiting for room.
const QUEUE: usize = 256;

/// A row's write: runs on the writer's connection, which it may use only while `keep` still
/// says the row is wanted (checked inside the write transaction). `Ok(false)`: not written.
pub(crate) type Write = Box<
    dyn FnMut(&rusqlite::Connection, &dyn Fn() -> bool) -> Result<bool, crate::ledger::LedgerError>
        + Send,
>;

struct Job {
    id: String,
    conversation: Option<String>,
    epoch: u64,
    deadline: Instant,
    work: Work,
}

enum Work {
    Row(Write),
    /// Runs once on the writer's connection (tests install a busy handler this way).
    #[cfg(any(test, feature = "test-seams"))]
    Setup(Box<dyn FnOnce(&mut rusqlite::Connection) + Send>),
}

/// What the executor and the writer thread share.
pub(crate) struct Shared {
    epoch: AtomicU64,
    forgotten: Mutex<HashSet<String>>,
    /// Rows queued so far (the next row's sequence number), under the lock that queues them.
    queued: Mutex<u64>,
    /// Rows finished (written, dropped or counted), and when that changes.
    done: Mutex<u64>,
    done_changed: Condvar,
    budget_ms: AtomicU64,
    unrecorded: Arc<AtomicU64>,
    diagnostics: Arc<Mutex<std::collections::VecDeque<crate::executor::ToolDiagnostic>>>,
    sender: std::sync::OnceLock<SyncSender<Job>>,
}

impl Shared {
    pub(crate) fn new(
        unrecorded: Arc<AtomicU64>,
        diagnostics: Arc<Mutex<std::collections::VecDeque<crate::executor::ToolDiagnostic>>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            epoch: AtomicU64::new(0),
            forgotten: Mutex::default(),
            queued: Mutex::new(0),
            done: Mutex::new(0),
            done_changed: Condvar::new(),
            budget_ms: AtomicU64::new(BUDGET.as_millis() as u64),
            unrecorded,
            diagnostics,
            sender: std::sync::OnceLock::new(),
        })
    }

    /// The epoch a call that starts now belongs to.
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    /// Every row of a call that started before this is dropped (Delete activity, forget all).
    /// Call it before deleting.
    pub(crate) fn invalidate_all(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    /// No row naming this chat is written from now on. Call it before deleting the chat's rows.
    pub(crate) fn forget_conversation(&self, conversation: &str) {
        self.forgotten
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(conversation.to_owned());
    }

    /// Whether this chat was deleted: nothing about it is recorded any more.
    pub(crate) fn is_forgotten(&self, conversation: &str) -> bool {
        self.forgotten
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(conversation)
    }

    fn stale(&self, conversation: &Option<String>, epoch: u64) -> bool {
        self.epoch() != epoch
            || conversation.as_ref().is_some_and(|c| {
                self.forgotten
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .contains(c)
            })
    }

    /// How long a row is retried (tests make it short).
    #[cfg(any(test, feature = "test-seams"))]
    pub(crate) fn set_budget(&self, budget: Duration) {
        self.budget_ms
            .store(budget.as_millis() as u64, Ordering::SeqCst);
    }

    fn count_unrecorded(&self, id: &str, why: &str) {
        self.unrecorded.fetch_add(1, Ordering::SeqCst);
        crate::executor::push_diagnostic(
            &self.diagnostics,
            &ToolError::new(
                id,
                ToolErrorKind::Ledger,
                format!("couldn't add the call to the activity list: {why}"),
            ),
        );
    }

    /// Queues a row without waiting. A full queue, or no writer, counts it unrecorded.
    pub(crate) fn queue(&self, id: &str, conversation: Option<String>, epoch: u64, write: Write) {
        self.queue_work(id, conversation, epoch, Work::Row(write));
    }

    /// Has `f` run on the writer's connection, in line with the rows.
    #[cfg(any(test, feature = "test-seams"))]
    pub(crate) fn setup(&self, f: impl FnOnce(&mut rusqlite::Connection) + Send + 'static) {
        self.queue_work("setup", None, self.epoch(), Work::Setup(Box::new(f)));
    }

    fn queue_work(&self, id: &str, conversation: Option<String>, epoch: u64, work: Work) {
        let Some(sender) = self.sender.get() else {
            self.count_unrecorded(id, "no activity connection");
            return;
        };
        let job = Job {
            id: id.to_owned(),
            conversation,
            epoch,
            deadline: Instant::now() + Duration::from_millis(self.budget_ms.load(Ordering::SeqCst)),
            work,
        };
        let mut queued = self.queued.lock().unwrap_or_else(|p| p.into_inner());
        match sender.try_send(job) {
            Ok(()) => *queued += 1,
            Err(TrySendError::Full(_)) => {
                drop(queued);
                self.count_unrecorded(id, "too many rows waiting");
            }
            Err(TrySendError::Disconnected(_)) => {
                drop(queued);
                self.count_unrecorded(id, "the activity writer stopped");
            }
        }
    }

    /// Waits until every row queued so far is written, dropped or counted, for at most
    /// `budget`. Whether they all are.
    pub(crate) fn flush(&self, budget: Duration) -> bool {
        let target = *self.queued.lock().unwrap_or_else(|p| p.into_inner());
        let deadline = Instant::now() + budget;
        let mut done = self.done.lock().unwrap_or_else(|p| p.into_inner());
        while *done < target {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            done = self
                .done_changed
                .wait_timeout(done, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        true
    }

    fn finished(&self) {
        *self.done.lock().unwrap_or_else(|p| p.into_inner()) += 1;
        self.done_changed.notify_all();
    }

    /// Starts the writer on `conn`, which never waits inside SQLite. Once.
    pub(crate) fn start(self: &Arc<Self>, mut conn: rusqlite::Connection) -> Result<(), ToolError> {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(QUEUE);
        self.sender.set(tx).map_err(|_| {
            ToolError::new(
                "activity",
                ToolErrorKind::Ledger,
                "the activity connection is already set",
            )
        })?;
        let shared = self.clone();
        std::thread::Builder::new()
            .name("activity-writer".into())
            .spawn(move || {
                for job in rx {
                    let id = job.id.clone();
                    // A row that panics is counted and the rest go on: the thread must
                    // outlive it, or every row still queued would vanish uncounted.
                    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        shared.run(&mut conn, job);
                    }));
                    if ran.is_err() {
                        shared.count_unrecorded(&id, "the write panicked");
                    }
                    shared.finished();
                }
            })
            .map(drop)
            .map_err(|e| {
                ToolError::new(
                    "activity",
                    ToolErrorKind::Ledger,
                    format!("couldn't start the activity writer: {e}"),
                )
            })
    }

    fn run(&self, conn: &mut rusqlite::Connection, mut job: Job) {
        // With the test-only variant compiled out this match has one arm.
        #[allow(clippy::infallible_destructuring_match)]
        let write = match job.work {
            Work::Row(ref mut w) => w,
            #[cfg(any(test, feature = "test-seams"))]
            Work::Setup(f) => {
                f(conn);
                return;
            }
        };
        let mut pause = Duration::from_millis(25);
        loop {
            let (conversation, epoch) = (&job.conversation, job.epoch);
            let keep = || !self.stale(conversation, epoch);
            if !keep() {
                return;
            }
            match write(conn, &keep) {
                Ok(_) => return,
                Err(e) if crate::executor::ledger_is_busy(&e) && Instant::now() < job.deadline => {
                    std::thread::sleep(pause);
                    pause = (pause * 2).min(PAUSE_MAX);
                }
                Err(e) => {
                    self.count_unrecorded(&job.id, &e.to_string());
                    return;
                }
            }
        }
    }
}
