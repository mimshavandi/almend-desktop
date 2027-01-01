//! The app's side of the helper: starts it, sends one document, reads its answer, and holds
//! it to the [`Limits`] (see the parent module).

use super::{HELPER, Reply, Request, TOKEN_HEX, read_frame, write_frame};
use crate::{DocError, Extracted, MAX_FILE_BYTES, MAX_PAGES, MAX_TEXT_BYTES};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The biggest reply: text of [`MAX_TEXT_BYTES`], escaped, with room to spare.
const MAX_REPLY: usize = 16 * 1024 * 1024;

/// A token nobody can guess: 128 bits from the system's random source. The helper's input
/// (where it travels) is never part of what a document can print. Without a random source
/// the document isn't read.
fn new_token() -> Result<String, DocError> {
    let mut bytes = [0u8; TOKEN_HEX / 2];
    aws_lc_rs::rand::fill(&mut bytes)
        .map_err(|_| DocError::Unreadable("the system's random source failed".into()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Skips `r` up to and including `token`, at most `cap` bytes before it.
fn skip_to(r: &mut impl Read, token: &[u8], cap: usize) -> io::Result<()> {
    let mut window: Vec<u8> = Vec::with_capacity(token.len());
    let mut skipped = 0usize;
    let mut byte = [0u8; 1];
    loop {
        r.read_exact(&mut byte)?;
        if window.len() == token.len() {
            window.remove(0);
            skipped += 1;
            if skipped > cap {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "no reply in the reader's output",
                ));
            }
        }
        window.push(byte[0]);
        if window == token {
            return Ok(());
        }
    }
}

/// What the app allows one helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Wall-clock time from start to answer.
    pub wall: Duration,
    /// Resident memory, in bytes.
    pub memory: u64,
    /// Most helpers at once.
    pub at_once: usize,
    /// How long a read waits for a place among them before it is refused as busy.
    pub wait: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            // The helper's own deadline, and a little for starting and answering.
            wall: Duration::from_secs(crate::MAX_SECONDS + 3),
            memory: 1024 * 1024 * 1024,
            at_once: 2,
            wait: Duration::from_secs(5),
        }
    }
}

/// How often the app looks at a running helper.
const POLL: Duration = Duration::from_millis(50);

/// How long, in all, a helper may be missing from the process list while its exit can't be
/// collected: one that is ending leaves the list a moment before its exit can be (#2071).
#[cfg(not(test))]
const UNSEEN: Duration = Duration::from_millis(500);
/// Longer in tests, so that a busy machine doesn't decide them.
#[cfg(test)]
const UNSEEN: Duration = Duration::from_secs(1);

/// The helper next to this program's executable (macOS `Contents/MacOS`, the .deb's
/// `/usr/bin`, the Windows install folder; the `target/<profile>` folder in development).
pub fn helper_path() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        format!("{HELPER}.exe")
    } else {
        HELPER.to_string()
    };
    std::env::current_exe()
        .ok()?
        .parent()
        .map(|dir| dir.join(name))
        .filter(|p| p.is_file())
}

/// How to start the helper: the command for the helper at a path. The app wraps it in the
/// macOS sandbox profile; the plain one is the program itself.
pub type Launch = Box<dyn Fn(&Path) -> Command + Send + Sync>;

/// Places for helpers to run, counted until the process is gone.
struct Places {
    live: AtomicUsize,
    most: usize,
    wait: Duration,
}

struct Place(Arc<Places>);

impl Places {
    fn take(self: &Arc<Self>) -> Option<Place> {
        let give_up = Instant::now() + self.wait;
        let mut n = self.live.load(Ordering::Acquire);
        loop {
            if n >= self.most {
                if Instant::now() >= give_up {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
                n = self.live.load(Ordering::Acquire);
                continue;
            }
            match self
                .live
                .compare_exchange(n, n + 1, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return Some(Place(Arc::clone(self))),
                Err(now) => n = now,
            }
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.live.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A started helper that is killed and reaped when this goes out of scope, however the read
/// ended.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs the helper for each document the app reads.
pub struct Client {
    path: Option<PathBuf>,
    launch: Launch,
    limits: Limits,
    places: Arc<Places>,
}

impl Client {
    /// A client for the helper at `path` (`None` when the app has none: every read then says so).
    pub fn new(path: Option<PathBuf>) -> Self {
        let limits = Limits::default();
        Self {
            path,
            launch: Box::new(|p| Command::new(p)),
            limits,
            places: Arc::new(Places {
                live: AtomicUsize::new(0),
                most: limits.at_once,
                wait: limits.wait,
            }),
        }
    }

    /// Starts the helper with `launch` (the macOS sandbox wraps it).
    #[must_use]
    pub fn launched_with(mut self, launch: Launch) -> Self {
        self.launch = launch;
        self
    }

    /// Other limits (tests).
    #[must_use]
    pub fn limited_to(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self.places = Arc::new(Places {
            live: AtomicUsize::new(0),
            most: limits.at_once,
            wait: limits.wait,
        });
        self
    }

    /// The text of a PDF or DOCX file, by its name. Blocking: a large PDF takes seconds and at
    /// most [`MAX_SECONDS`](crate::MAX_SECONDS). At most [`Limits::at_once`] helpers run: a
    /// further read waits a few seconds for one to end, then is refused with
    /// [`DocError::Busy`].
    pub fn extract(&self, name: &str, bytes: &[u8]) -> Result<Extracted, DocError> {
        if crate::is_old_word(name) {
            return Err(DocError::OldWord);
        }
        crate::kind_of(name).ok_or(DocError::Unsupported)?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(DocError::TooLarge);
        }
        let path = self.path.as_deref().ok_or(DocError::NoReader)?;
        let _place = self.places.take().ok_or(DocError::Busy)?;
        let mut cmd = (self.launch)(path);
        cmd.env_clear();
        // Windows programs start without it only by luck.
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let start = Instant::now();
        let mut child = Running(cmd.spawn().map_err(|_| DocError::NoReader)?);
        // On Windows the OS holds the helper and what it starts to the memory limit too, and
        // ends them all when the read is over (dropped before `child`).
        #[cfg(windows)]
        let job = self.job_for(&child.0)?;
        let mut stdin = child.0.stdin.take().ok_or(DocError::NoReader)?;
        let mut stdout = child.0.stdout.take().ok_or(DocError::NoReader)?;
        let token = new_token()?;
        let request = serde_json::to_vec(&Request {
            name: name.to_owned(),
            len: u32::try_from(bytes.len()).map_err(|_| DocError::TooLarge)?,
            token: token.clone(),
        })
        .map_err(|_| DocError::NoReader)?;
        let (tx, rx) = std::sync::mpsc::channel();
        // The pipes are fed and drained on threads of their own that the read never waits
        // for: a process the helper started could keep them open after the helper is gone,
        // and the time limit must still end the read. Such a thread ends when the pipe does.
        // The helper may stop before reading everything (a kill, a crash): the writer's
        // failure is then not the answer, the missing reply is.
        let input = bytes.to_vec();
        std::thread::spawn(move || {
            let _ = write_frame(&mut stdin, &request).and_then(|()| stdin.write_all(&input));
        });
        std::thread::spawn(move || {
            let reply = skip_to(&mut stdout, token.as_bytes(), MAX_REPLY)
                .and_then(|()| read_frame(&mut stdout, MAX_REPLY));
            let _ = tx.send(reply);
        });
        let answer = {
            use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
            let pid = Pid::from_u32(child.0.id());
            let mut sys = System::new();
            self.wait_for(&mut child.0, &rx, start, || {
                sys.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&[pid]),
                    true,
                    ProcessRefreshKind::nothing().with_memory(),
                );
                sys.process(pid).map(sysinfo::Process::memory)
            })
        };
        // A helper the OS refused memory ends without a reply: that was the limit.
        #[cfg(windows)]
        let answer = match answer {
            Err(DocError::Unreadable(_)) if job.limit_hit().unwrap_or(false) => {
                Err(DocError::TooMuchData)
            }
            other => other,
        };
        // Whatever the helper is still doing ends now.
        let _ = child.0.kill();
        answer
    }

    /// A job object for the helper with the memory limit. A helper that can't be put in one
    /// is not read with: the limit is the point.
    #[cfg(windows)]
    fn job_for(&self, child: &Child) -> Result<dn_sandbox::MemoryJob, DocError> {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let unlimited = || DocError::Unreadable("its memory couldn't be limited".into());
        let pid = Pid::from_u32(child.id());
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing(),
        );
        let started = sys
            .process(pid)
            .map(|p| p.start_time())
            .ok_or_else(unlimited)?;
        dn_sandbox::MemoryJob::around(child.id(), self.limits.memory, started)
            .map_err(|_| unlimited())
    }

    /// Polls the helper until it answers or passes a limit (then kills it). `memory` is the
    /// helper's resident memory, or `None` when it isn't in the process list.
    fn wait_for(
        &self,
        child: &mut Child,
        reply: &std::sync::mpsc::Receiver<io::Result<Vec<u8>>>,
        start: Instant,
        mut memory: impl FnMut() -> Option<u64>,
    ) -> Result<Extracted, DocError> {
        // Time missing from the list so far, and since when it has been missing now. Never
        // reset: a helper that keeps leaving the list is unwatched for at most `UNSEEN` in all.
        let mut unseen = Duration::ZERO;
        let mut unseen_since: Option<Instant> = None;
        loop {
            match reply.recv_timeout(POLL) {
                Ok(frame) => return parse(frame),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(stopped());
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            if child.try_wait().ok().flatten().is_some() {
                // It has ended: its answer, or the end of its output, is next, unless something
                // it started holds the output open. The time limit still applies.
                if start.elapsed() > self.limits.wall {
                    return Err(DocError::TooSlow);
                }
                continue;
            }
            let Some(memory) = memory() else {
                // An answer that arrived while this looked wins.
                if let Ok(frame) = reply.try_recv() {
                    return parse(frame);
                }
                // A helper that has just ended is gone from the list too, and its answer (or
                // the end of its output) is still on its way to the reader thread: next turn.
                if child.try_wait().ok().flatten().is_some() {
                    continue;
                }
                if start.elapsed() > self.limits.wall {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(DocError::TooSlow);
                }
                // One that is ending can leave the list before its exit can be collected: that
                // is looked at again, for a little while.
                let since = *unseen_since.get_or_insert_with(Instant::now);
                if unseen + since.elapsed() < UNSEEN {
                    continue;
                }
                // Memory that can't be watched can't be limited: not 0 bytes.
                let _ = child.kill();
                let _ = child.wait();
                return Err(DocError::Unreadable(
                    "it couldn't be watched while it was read".into(),
                ));
            };
            if let Some(since) = unseen_since.take() {
                unseen += since.elapsed();
            }
            let over = if start.elapsed() > self.limits.wall {
                Some(DocError::TooSlow)
            } else if memory > self.limits.memory {
                Some(DocError::TooMuchData)
            } else {
                None
            };
            if let Some(why) = over {
                // The kill closes the helper's output, which ends the reader.
                let _ = child.kill();
                let _ = child.wait();
                return Err(why);
            }
        }
    }
}

fn stopped() -> DocError {
    DocError::Unreadable("reading it stopped without an answer".into())
}

/// A refusal from the helper, which has just read a hostile file: what it can't say for itself
/// (the app's own states) is not believed, and a message that isn't plain words is replaced.
fn trusted(error: DocError) -> DocError {
    match error {
        DocError::Busy | DocError::NoReader => {
            DocError::Unreadable("the reader's answer wasn't understood".into())
        }
        DocError::Unreadable(m) if !plain(&m) => {
            DocError::Unreadable("it's damaged or isn't a document".into())
        }
        other => other,
    }
}

/// A short sentence of letters, digits, spaces and a little punctuation.
pub(crate) fn plain(message: &str) -> bool {
    message.chars().count() <= 120
        && message
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " '-,.()/".contains(c))
}

/// A helper's answer, checked: it comes from a process that has just read a hostile file.
fn parse(frame: io::Result<Vec<u8>>) -> Result<Extracted, DocError> {
    let bytes = frame.map_err(|_| stopped())?;
    let reply: Reply = serde_json::from_slice(&bytes)
        .map_err(|_| DocError::Unreadable("the reader's answer wasn't understood".into()))?;
    match reply {
        Reply::Failed { error } => Err(trusted(error)),
        Reply::Read { text } => {
            let sane = text.text.len() <= MAX_TEXT_BYTES
                && text.pages.is_none_or(|p| p <= MAX_PAGES)
                && text.notes.len() <= 8;
            if sane {
                Ok(text)
            } else {
                Err(DocError::Unreadable(
                    "the reader's answer wasn't understood".into(),
                ))
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn running() -> Child {
        Command::new("sleep").arg("5").spawn().unwrap()
    }

    /// A helper that has left the process list, but whose exit can't be collected yet, is
    /// given a moment: its answer, on its way, is the result (#2071).
    #[test]
    fn a_helper_missing_from_the_list_for_a_moment_is_still_read() {
        let mut child = running();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            std::thread::sleep(POLL * 2);
            let _ = tx.send(Ok(br#"{"kind":"failed","error":"TooMuchData"}"#.to_vec()));
        });
        let got = Client::new(None).wait_for(&mut child, &rx, Instant::now(), || None);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(got, Err(DocError::TooMuchData));
    }

    /// One still missing after that can't be watched: it is stopped and said so, in bounded
    /// time.
    #[test]
    fn a_helper_missing_from_the_list_for_longer_is_stopped() {
        let mut child = running();
        let (_tx, rx) = std::sync::mpsc::channel();
        let start = Instant::now();
        let got = Client::new(None).wait_for(&mut child, &rx, start, || None);
        assert_eq!(
            got,
            Err(DocError::Unreadable(
                "it couldn't be watched while it was read".into()
            ))
        );
        assert!(start.elapsed() >= UNSEEN, "{:?}", start.elapsed());
        assert!(start.elapsed() < UNSEEN * 10, "{:?}", start.elapsed());
        assert!(child.try_wait().unwrap().is_some(), "still running");
    }

    /// One that keeps leaving the list and coming back is unwatched for at most `UNSEEN` in
    /// all: it is stopped once that is spent, long before the time limit.
    #[test]
    fn a_helper_that_keeps_leaving_the_list_is_stopped_once_the_time_is_spent() {
        let mut child = running();
        let (_tx, rx) = std::sync::mpsc::channel();
        let start = Instant::now();
        let mut seen = false;
        let got = Client::new(None).wait_for(&mut child, &rx, start, || {
            seen = !seen;
            seen.then_some(1)
        });
        assert_eq!(
            got,
            Err(DocError::Unreadable(
                "it couldn't be watched while it was read".into()
            ))
        );
        assert!(start.elapsed() >= UNSEEN, "{:?}", start.elapsed());
        assert!(
            start.elapsed() < Limits::default().wall,
            "{:?}",
            start.elapsed()
        );
        assert!(child.try_wait().unwrap().is_some(), "still running");
    }

    /// The time limit holds while a helper is missing from the list too.
    #[test]
    fn the_time_limit_holds_while_a_helper_is_missing_from_the_list() {
        let mut child = running();
        let (_tx, rx) = std::sync::mpsc::channel();
        let client = Client::new(None).limited_to(Limits {
            wall: POLL,
            ..Limits::default()
        });
        let got = client.wait_for(&mut child, &rx, Instant::now(), || None);
        assert_eq!(got, Err(DocError::TooSlow));
        assert!(child.try_wait().unwrap().is_some(), "still running");
    }
}
