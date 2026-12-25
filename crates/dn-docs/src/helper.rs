//! The helper process that reads documents, and the client that runs it (#1190).
//!
//! Parsing a PDF is the part of the app most exposed to hostile input: a small file can make
//! the parser use gigabytes or run for minutes, and a text scan of the file can never be sure
//! it sees what the parser sees. So the parser runs in its own process, `almend-docs`, one
//! process per file:
//!
//! - **Framing**: the app writes a JSON header frame ([`Request`]: the file's name and length)
//!   and then the file's bytes on the helper's input; the helper answers with one JSON frame
//!   ([`Reply`]) and ends. Every frame is a 4-byte little-endian length and that many bytes,
//!   with the length capped before anything is allocated, on both sides. The reply frame
//!   comes right after a random token that the request carried: the app ignores whatever the
//!   helper's output holds before it, so text a dependency prints while it reads a hostile
//!   file can never pass for the reply (on Unix the helper also points fd 1 at `/dev/null`).
//! - **Limits**: the app polls the helper and kills it at a wall-clock limit and at a
//!   resident-memory limit ([`Limits`]); on Linux the helper also caps its own address space,
//!   and on Windows it runs in a job object that the OS holds to the memory limit.
//! - **No files, no network**: the helper opens nothing (the bytes arrive on its input) and has
//!   no network code; on macOS the app starts it under a deny-by-default sandbox profile.
//!   On Linux and Windows nothing yet stops a bug in a parser from using the person's files
//!   or network from inside the helper (#1200); the limits above are all that confine it there.
//! - **No fallback**: a missing or broken helper is an error ([`DocError::NoReader`]), never
//!   a read in the app's own process.

use crate::{DocError, Extracted, MAX_FILE_BYTES, MAX_PAGES, MAX_TEXT_BYTES, read};
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// The helper's program name.
pub const HELPER: &str = "almend-docs";

/// The biggest request header.
const MAX_HEADER: usize = 4 * 1024;
/// The biggest reply: text of [`MAX_TEXT_BYTES`], escaped, with room to spare.
const MAX_REPLY: usize = 16 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    name: String,
    len: u32,
    /// [`TOKEN_HEX`] lowercase hex digits, written just before the reply.
    token: String,
}

/// The token's length in hex digits (128 bits).
const TOKEN_HEX: usize = 32;

/// A token nobody can guess: the hasher's keys come from the system's random source, and the
/// helper's input (where it travels) is never part of what a document can print.
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        h.finish()
    };
    format!("{:016x}{:016x}", half(), half())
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

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Reply {
    Read { text: Extracted },
    Failed { error: DocError },
}

fn write_frame(w: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too long"))?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(bytes)
}

fn read_frame(r: &mut impl Read, cap: usize) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > cap {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a frame of {len} bytes is over the {cap}-byte limit"),
        ));
    }
    read_exactly(r, len)
}

/// `len` bytes, allocated as they arrive: a sender that promises more than it sends costs
/// what it sent, not what it promised.
fn read_exactly(r: &mut impl Read, len: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    r.take(len as u64).read_to_end(&mut out)?;
    if out.len() == len {
        Ok(out)
    } else {
        Err(io::ErrorKind::UnexpectedEof.into())
    }
}

/// What the helper does: reads one request from `input`, reads the document, writes one reply
/// to `output`. A panic in the reading is a damaged file, not a crash.
pub fn serve(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    let header = read_frame(input, MAX_HEADER)?;
    let request: Request = serde_json::from_slice(&header)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if request.token.len() != TOKEN_HEX
        || !request
            .token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad token"));
    }
    let reply = if request.len as usize > MAX_FILE_BYTES {
        Reply::Failed {
            error: DocError::TooLarge,
        }
    } else {
        let bytes = read_exactly(input, request.len as usize)?;
        let name = request.name;
        // A thread with room for deep PDF structures; the app kills the process if it runs on.
        let worker = std::thread::Builder::new()
            .name("dn-docs".into())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || read(&name, &bytes, Instant::now() + crate::DEADLINE))?;
        match worker.join() {
            Ok(Ok(text)) => Reply::Read { text },
            Ok(Err(error)) => Reply::Failed { error },
            Err(_) => Reply::Failed {
                error: DocError::Unreadable("it's damaged or isn't a document".into()),
            },
        }
    };
    let json = serde_json::to_vec(&reply).map_err(io::Error::other)?;
    output.write_all(request.token.as_bytes())?;
    write_frame(output, &json)?;
    output.flush()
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
        let token = new_token();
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
        let answer = self.wait_for(&mut child.0, &rx, start);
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

    /// Polls the helper until it answers or passes a limit (then kills it).
    fn wait_for(
        &self,
        child: &mut Child,
        reply: &std::sync::mpsc::Receiver<io::Result<Vec<u8>>>,
        start: Instant,
    ) -> Result<Extracted, DocError> {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let pid = Pid::from_u32(child.id());
        let mut sys = System::new();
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
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_memory(),
            );
            let Some(process) = sys.process(pid) else {
                // An answer that arrived while this looked wins.
                if let Ok(frame) = reply.try_recv() {
                    return parse(frame);
                }
                // Memory that can't be watched can't be limited: not 0 bytes.
                let _ = child.kill();
                let _ = child.wait();
                return Err(DocError::Unreadable(
                    "it couldn't be watched while it was read".into(),
                ));
            };
            let memory = process.memory();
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
