//! dn-sandbox (ADR-0021 §2-§3, #435): runs a skill's script in a fresh OS sandbox per run.
//!
//! - **Run folder:** `runs/run-…` (0700) in the app's data folder, with `in/` (copies of the
//!   inputs) and `work/out/` and `work/tmp/`. On macOS, `work/` is a size-capped disk image
//!   attached for the run, so the disk cap is hard.
//! - **Launcher:** the `dn-sandbox-launch` binary gets the run's [`spec::LaunchSpec`], applies
//!   it to itself (new session, file-size cap, no inherited descriptors; on Linux Landlock and
//!   seccomp) and `exec`s the runtime (on macOS through `sandbox-exec` and a Seatbelt
//!   profile). Anything not applied in full refuses the run.
//! - **Watchdog:** this library polls the run for wall clock, memory, disk and output, and
//!   kills it at a limit. Scripts can't start processes (fork is denied on every OS), so the
//!   run is one process.
//! - **Outputs** are read from `out/` only after the run is confirmed dead, regular files
//!   only, never through a link. Checking them by type (§3) is the caller's next step.
//!
//! There's no unsandboxed mode: where the sandbox can't be set up, [`Sandbox::new`] says why.

pub mod egress;
mod service;
pub mod spec;
#[cfg(windows)]
mod winjob;

pub use service::{NetHandoff, ServiceCommand, ServiceSpec};

/// A Windows job object holding a process and everything it starts: their committed memory
/// together can't pass the limit (the OS refuses the allocation), and all of them end when
/// this is dropped. The approved job of `winjob.rs`, for a helper that runs outside the
/// sandbox, such as the document reader.
#[cfg(windows)]
pub struct MemoryJob(winjob::Job);

#[cfg(windows)]
impl MemoryJob {
    /// Puts process `pid` in a new job limited to `limit` bytes, if it started at `started`
    /// (seconds since 1970, to within two seconds): an id now held by another program is
    /// refused.
    pub fn around(pid: u32, limit: u64, started: u64) -> std::io::Result<Self> {
        winjob::Job::around(pid, limit, started).map(Self)
    }

    /// Whether the OS has said a process in the job reached its limit.
    pub fn limit_hit(&self) -> std::io::Result<bool> {
        self.0.limit_hit()
    }
}

#[cfg(target_os = "linux")]
#[doc(hidden)]
pub mod linux;
#[cfg(target_os = "macos")]
mod macos;
/// The deny-by-default Seatbelt profile and `sandbox-exec`, for the app's own helpers
/// that run outside a skill sandbox (the speech helper, ADR-0026 §2.1).
#[cfg(target_os = "macos")]
pub use macos::{SANDBOX_EXEC, profile as macos_profile};

use serde::Serialize;
use spec::{LaunchSpec, REFUSED_EXIT, REFUSED_PREFIX};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A run's limits (ADR-0021 §2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// 60 s by default; a manifest may ask for up to [`MAX_WALL`].
    pub wall: Duration,
    /// Resident memory, in bytes.
    pub memory: u64,
    /// `out/` and `tmp/` together, in bytes.
    pub disk: u64,
    /// stdout and stderr, each, in bytes.
    pub output: usize,
}

pub const MAX_WALL: Duration = Duration::from_secs(300);

impl Default for Limits {
    fn default() -> Self {
        Self {
            wall: Duration::from_secs(60),
            memory: 1024 * 1024 * 1024,
            disk: 100 * 1024 * 1024,
            output: 1024 * 1024,
        }
    }
}

/// How each limit is enforced on this OS, for Settings › Skills. Nothing is claimed that
/// isn't enforced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct Enforced {
    pub wall_clock: How,
    pub memory: How,
    pub disk: How,
    pub processes: How,
    pub output: How,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// The run is killed when the limit is passed.
    Killed,
    /// Polled every [`POLL`]; the run is killed above the limit, after a short overshoot.
    PolledAndKilled,
    /// The kernel stops the run at the limit (a capped volume: "disk full").
    Hard,
    /// Each file is stopped at the limit by the kernel; the total is polled, and the run killed
    /// above it, after a short overshoot.
    PerFileHardTotalPolled,
    /// None: scripts can't start processes at all.
    NoneAllowed,
    /// Cut at the limit; the run is killed.
    CutAndKilled,
}

pub const POLL: Duration = Duration::from_millis(50);

/// The runtime a script runs with: its executable, every executable it re-execs (a framework
/// Python starts its app bundle's binary), and the folders it reads (its install prefix).
#[derive(Clone, Debug)]
pub struct Runtime {
    pub program: PathBuf,
    pub executables: Vec<PathBuf>,
    pub read_dirs: Vec<PathBuf>,
}

/// An input file, copied into `in/` under `name`.
#[derive(Clone, Debug)]
pub struct Input {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct RunSpec {
    pub runtime: Runtime,
    /// The skill's folder: readable, never writable.
    pub skill_dir: PathBuf,
    /// The runtime's arguments (for example `-I`, the script, then its arguments). The script
    /// finds its folders in `DN_RUN_IN`, `DN_RUN_OUT` and `DN_RUN_TMP`.
    pub args: Vec<String>,
    /// Extra environment for the runtime, on top of the minimal one. Never secrets.
    pub env: Vec<(String, String)>,
    pub inputs: Vec<Input>,
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Killed {
    WallClock,
    Memory,
    Disk,
    Output,
}

/// A regular file the run left in `out/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// Relative to `out/`, with `/` between folders.
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Something in `out/` that isn't collected (a link, a FIFO, a device, too deep).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub name: String,
    pub reason: &'static str,
}

#[derive(Clone, Debug)]
pub struct RunResult {
    /// `None` when the process ended by a signal (a kill included).
    pub exit_code: Option<i32>,
    pub killed: Option<Killed>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub peak_memory: u64,
    pub peak_disk: u64,
    pub elapsed: Duration,
    pub outputs: Vec<Output>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Scripts can't run on this computer; the reason is for the person.
    #[error("{0}")]
    Unavailable(String),
    /// This run's sandbox couldn't be applied in full, so the run didn't start.
    #[error("the sandbox couldn't be set up for this run: {0}")]
    Refused(String),
    #[error("input {name}: {reason}")]
    Input { name: String, reason: String },
    #[error("{0}")]
    Limits(String),
    /// `out/` isn't the folder the run was given (replaced, for example by a link), so no
    /// output is read.
    #[error("the run replaced its output folder, so no output was read")]
    OutputsReplaced,
    /// The run's process group couldn't be confirmed gone, so its outputs aren't read.
    #[error("the run's processes couldn't be stopped")]
    NotStopped,
    #[error("{what}: {source}")]
    Io {
        what: String,
        source: std::io::Error,
    },
}

/// A program the sandbox may run, resolved: it must be a regular file. A folder would be a
/// grant over everything in it (on Linux, Landlock's execute right on a folder is execute
/// and read beneath it), so it's refused. `kind` names it for the person.
pub(crate) fn program_file(p: &Path, kind: &str) -> Result<PathBuf, Error> {
    let real = std::fs::canonicalize(p).map_err(io(format!("{} isn't there", p.display())))?;
    let meta = std::fs::metadata(&real).map_err(io(format!("{} isn't there", p.display())))?;
    if !meta.is_file() {
        return Err(Error::Refused(format!(
            "{kind} {} isn't a program file: only a file can be run in the sandbox",
            p.display()
        )));
    }
    Ok(real)
}

fn io(what: impl Into<String>) -> impl FnOnce(std::io::Error) -> Error {
    let what = what.into();
    move |source| Error::Io { what, source }
}

/// The sandbox on this computer: where runs live and the launcher binary.
#[derive(Debug)]
pub struct Sandbox {
    launcher: PathBuf,
    runs: PathBuf,
}

impl Sandbox {
    /// Checks this OS can sandbox runs, and makes `<data_dir>/runs` (0700).
    pub fn new(launcher: PathBuf, data_dir: &Path) -> Result<Self, Error> {
        os_check(&launcher)?;
        let runs = data_dir.join("runs");
        make_private_dir_all(&runs).map_err(io("runs folder"))?;
        let runs = std::fs::canonicalize(&runs).map_err(io("runs folder"))?;
        Ok(Self { launcher, runs })
    }

    /// How each limit is enforced here.
    pub fn enforced() -> Enforced {
        Enforced {
            wall_clock: How::Killed,
            memory: How::PolledAndKilled,
            disk: if cfg!(target_os = "macos") {
                How::Hard
            } else {
                How::PerFileHardTotalPolled
            },
            processes: How::NoneAllowed,
            output: How::CutAndKilled,
        }
    }

    pub fn runs_dir(&self) -> &Path {
        &self.runs
    }

    /// Removes what runs left behind (after a crash they hold copies of the person's files).
    /// Returns how many run folders were removed.
    pub fn sweep(&self) -> Result<usize, Error> {
        #[cfg(target_os = "macos")]
        for mp in macos::attached_under(&self.runs) {
            macos::detach(&mp).map_err(Error::Refused)?;
        }
        let mut n = 0;
        for e in std::fs::read_dir(&self.runs).map_err(io("runs folder"))? {
            let e = e.map_err(io("runs folder"))?;
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("run-") || name.starts_with("svc-") {
                std::fs::remove_dir_all(e.path()).map_err(io("remove a run folder"))?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// Runs `spec` in a fresh sandbox and returns what it did and left in `out/`.
    pub fn run(&self, spec: &RunSpec) -> Result<RunResult, Error> {
        let l = &spec.limits;
        if l.wall.is_zero() || l.wall > MAX_WALL {
            return Err(Error::Limits(format!(
                "the time limit must be between 1 s and {} s",
                MAX_WALL.as_secs()
            )));
        }
        if l.disk == 0 || l.memory == 0 || l.output == 0 {
            return Err(Error::Limits("limits must be above zero".into()));
        }
        let folder = RunFolder::create(&self.runs, l.disk)?;
        for input in &spec.inputs {
            copy_input(input, &folder.input)?;
        }
        let launch = self.launch_spec(spec, &folder)?;
        let json = serde_json::to_string(&launch).map_err(|e| Error::Refused(e.to_string()))?;
        let start = Instant::now();
        let mut child = Command::new(&self.launcher)
            .arg(json)
            .env_clear()
            .envs(launch.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(io("start the launcher"))?;
        let over = Arc::new(AtomicBool::new(false));
        let out = drain(child.stdout.take(), l.output, over.clone());
        let err = drain(child.stderr.take(), l.output, over.clone());
        let watched = watch(&mut child, &folder.work, l, &over, start);
        let stopped = stop_group(&child);
        let (stdout, stdout_truncated) = out.join().unwrap_or_default();
        let (stderr, stderr_truncated) = err.join().unwrap_or_default();
        let (status, mut killed, peak_memory, mut peak_disk) = watched?;
        if !stopped {
            return Err(Error::NotStopped);
        }
        let exit_code = status.code();
        if let Some(reason) = refusal(exit_code, &stderr) {
            return Err(Error::Refused(reason));
        }
        // Once more after the end: a run can fill the disk and exit between two polls.
        let final_disk = disk_use(&folder.work);
        peak_disk = peak_disk.max(final_disk);
        if final_disk > l.disk {
            killed = Some(Killed::Disk);
        }
        // Over the disk limit, nothing is collected.
        let (outputs, skipped) = if killed == Some(Killed::Disk) {
            (Vec::new(), Vec::new())
        } else {
            collect(&folder.output, folder.output_id, l.disk)?
        };
        drop(folder);
        Ok(RunResult {
            exit_code,
            killed,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
            peak_memory,
            peak_disk,
            elapsed: start.elapsed(),
            outputs,
            skipped,
        })
    }

    fn launch_spec(&self, spec: &RunSpec, f: &RunFolder) -> Result<LaunchSpec, Error> {
        let real =
            |p: &Path| std::fs::canonicalize(p).map_err(io(format!("{} isn't there", p.display())));
        let program = program_file(&spec.runtime.program, "The runtime")?;
        let mut exes = vec![program.clone()];
        for e in &spec.runtime.executables {
            exes.push(program_file(e, "The runtime's program")?);
        }
        let mut reads = Vec::new();
        for d in &spec.runtime.read_dirs {
            reads.push(real(d)?);
        }
        reads.push(real(&spec.skill_dir)?);
        reads.push(f.input.clone());
        let writes = vec![f.output.clone(), f.tmp.clone()];
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let mut env = vec![
            ("PATH".to_owned(), "/nonexistent".to_owned()),
            ("HOME".to_owned(), s(&f.tmp)),
            ("TMPDIR".to_owned(), s(&f.tmp)),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
            ("DN_RUN_IN".to_owned(), s(&f.input)),
            ("DN_RUN_OUT".to_owned(), s(&f.output)),
            ("DN_RUN_TMP".to_owned(), s(&f.tmp)),
        ];
        env.extend(spec.env.iter().cloned());
        #[allow(unused_mut)]
        let mut launch = LaunchSpec {
            program,
            args: spec.args.clone(),
            cwd: f.tmp.clone(),
            env,
            file_size_cap: spec.limits.disk,
            profile: None,
            reads: Vec::new(),
            writes: Vec::new(),
            execs: Vec::new(),
            devices: Vec::new(),
            net: None,
        };
        #[cfg(target_os = "macos")]
        {
            let profile = f.root.join("profile.sb");
            std::fs::write(&profile, macos::profile(&exes, &reads, &writes, None))
                .map_err(io("write the profile"))?;
            launch.profile = Some(profile);
        }
        #[cfg(target_os = "linux")]
        {
            let mut all = linux::system_reads();
            all.extend(reads);
            exes.extend(linux::loaders());
            launch.reads = all;
            launch.writes = writes;
            launch.execs = exes;
            launch.devices = linux::devices();
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let _ = (exes, reads, writes);
        Ok(launch)
    }
}

#[cfg(target_os = "macos")]
fn os_check(_launcher: &Path) -> Result<(), Error> {
    macos::check().map_err(Error::Unavailable)
}

#[cfg(target_os = "linux")]
fn os_check(launcher: &Path) -> Result<(), Error> {
    // The launcher restricts a throwaway copy of itself to find the kernel's Landlock ABI.
    let out = Command::new(launcher)
        .arg("--check")
        .env_clear()
        .output()
        .map_err(io("start the launcher"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(Error::Unavailable(
            String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        ))
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn os_check(_launcher: &Path) -> Result<(), Error> {
    Err(Error::Unavailable(
        "scripts can't run in a sandbox on this OS yet".into(),
    ))
}

/// The launcher's or `sandbox-exec`'s refusal, if that's why the run ended.
fn refusal(code: Option<i32>, stderr: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stderr);
    let first = text.lines().next().unwrap_or_default();
    if code == Some(REFUSED_EXIT)
        && let Some(r) = first.strip_prefix(REFUSED_PREFIX)
    {
        return Some(r.to_owned());
    }
    // sandbox-exec reports a profile that didn't load on its first line and exits non-zero.
    if cfg!(target_os = "macos")
        && code.is_some_and(|c| c != 0)
        && let Some(r) = first.strip_prefix("sandbox-exec: ")
    {
        return Some(r.to_owned());
    }
    None
}

/// `runs/run-…/`: `in/`, `work/out/`, `work/tmp/`; removed (and its volume detached) on drop.
struct RunFolder {
    root: PathBuf,
    input: PathBuf,
    work: PathBuf,
    output: PathBuf,
    tmp: PathBuf,
    /// `out/`'s device and inode, to check it's still the same folder when outputs are read.
    output_id: (u64, u64),
    #[cfg(target_os = "macos")]
    attached: bool,
}

impl RunFolder {
    fn create(runs: &Path, disk: u64) -> Result<Self, Error> {
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let root = loop {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let p = runs.join(format!("run-{}-{nanos:x}-{n}", std::process::id()));
            match make_private_dir(&p) {
                Ok(()) => break p,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io("make the run folder")(e)),
            }
        };
        let mut f = Self {
            input: root.join("in"),
            work: root.join("work"),
            output: root.join("work/out"),
            tmp: root.join("work/tmp"),
            output_id: (0, 0),
            root,
            #[cfg(target_os = "macos")]
            attached: false,
        };
        make_private_dir(&f.input).map_err(io("in/"))?;
        make_private_dir(&f.work).map_err(io("work/"))?;
        #[cfg(target_os = "macos")]
        {
            // Marked before the attach: a try that mounted but still reported a failure is
            // detached with the folder (drop), not left until the next start's sweep.
            f.attached = true;
            macos::attach(runs, disk, &f.root.join("volume.sparseimage"), &f.work)
                .map_err(Error::Refused)?;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = disk;
        make_private_dir(&f.output).map_err(io("out/"))?;
        make_private_dir(&f.tmp).map_err(io("tmp/"))?;
        f.output_id = file_id(&f.output).map_err(io("out/"))?;
        Ok(f)
    }
}

impl Drop for RunFolder {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if self.attached {
            // If this fails, sweep() detaches it at the next start.
            let _ = macos::detach(&self.work);
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn make_private_dir(p: &Path) -> std::io::Result<()> {
    #[allow(unused_mut)]
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(p)
}

fn make_private_dir_all(p: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(p)
}

/// A clean file name: no folders, no hidden files, no `..`.
fn clean_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0', ':'])
}

#[cfg(unix)]
fn open_nofollow(p: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(p)
}

#[cfg(not(unix))]
fn open_nofollow(p: &Path) -> std::io::Result<std::fs::File> {
    if std::fs::symlink_metadata(p)?.file_type().is_symlink() {
        return Err(std::io::Error::other("a link"));
    }
    std::fs::File::open(p)
}

/// Copies an input into `in/`: opened without following a link, a regular file with one
/// link only.
fn copy_input(input: &Input, dir: &Path) -> Result<(), Error> {
    let bad = |reason: &str| Error::Input {
        name: input.name.clone(),
        reason: reason.to_owned(),
    };
    if !clean_name(&input.name) {
        return Err(bad("not a plain file name"));
    }
    let mut src = open_nofollow(&input.path).map_err(|e| bad(&format!("can't be opened ({e})")))?;
    let meta = src.metadata().map_err(|e| bad(&e.to_string()))?;
    if !meta.is_file() {
        return Err(bad("not a regular file"));
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&meta) != 1 {
        return Err(bad("a file with more than one link"));
    }
    let mut dst = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(&input.name))
        .map_err(|e| bad(&format!("can't be copied ({e})")))?;
    std::io::copy(&mut src, &mut dst).map_err(|e| bad(&format!("can't be copied ({e})")))?;
    Ok(())
}

/// Reads a stream to its end, keeping at most `cap` bytes; past that it sets `over` and
/// keeps draining, so a full pipe never stalls the run.
fn drain<R: Read + Send + 'static>(
    stream: Option<R>,
    cap: usize,
    over: Arc<AtomicBool>,
) -> JoinHandle<(Vec<u8>, bool)> {
    std::thread::spawn(move || {
        let Some(mut r) = stream else {
            return (Vec::new(), false);
        };
        let mut kept = Vec::new();
        let mut cut = false;
        let mut buf = [0u8; 64 * 1024];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(kept.len());
                    kept.extend_from_slice(&buf[..n.min(room)]);
                    if n > room {
                        cut = true;
                        over.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
        (kept, cut)
    })
}

/// What one [`MemoryWatch::check`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemoryCheck {
    /// Within the limit; left alone.
    Within,
    /// Over the limit (this many bytes used); stopped.
    Stopped(u64),
    /// Windows: the OS said a process reached the job's memory limit (it refuses the
    /// allocation, so the program fails without saying why); the program is stopped.
    LimitReached,
    /// The process no longer exists (or its id now belongs to another program).
    Gone,
    /// The memory could not be measured, so the program was stopped (the reason).
    Unmeasurable(String),
}

/// Watches the memory of a program the caller started in its own process group (Unix) and
/// of everything it started: its descendants and what stays in its group. A program that
/// detaches into its own session is not counted, and neither is one that was reparented when
/// its parent ended: with [`MemoryWatch::single_process`] (no group is listed) that is the only
/// way a process outside the program's tree escapes, and only a sandbox that was escaped can
/// start one. On Windows the program is put in a job object
/// (limited to the same amount of committed memory), and what it starts from then on is
/// in the job too; what it started before the first check is found by its parent ids, as on
/// other systems.
pub struct MemoryWatch {
    pid: u32,
    started: Option<u64>,
    #[cfg(unix)]
    lister: GroupLister,
    /// Windows: the job the program and everything it starts are in, made at the first check.
    #[cfg(windows)]
    job: Option<winjob::Job>,
}

/// Lists the ids in a process group.
#[cfg(unix)]
type GroupLister = Box<dyn Fn(u32) -> Result<Vec<u32>, String> + Send>;

impl MemoryWatch {
    pub fn new(pid: u32) -> Self {
        Self {
            pid,
            started: None,
            #[cfg(unix)]
            lister: Box::new(group_members),
            #[cfg(windows)]
            job: None,
        }
    }

    /// A watch for a program that is the only process of its run, and is not its group's leader
    /// (a sandboxed server: its launcher makes the group itself, a moment after it starts, and
    /// the sandbox refuses new processes). There is no group to list, so none is asked for: a
    /// listing that came before the launcher's `setsid` would find nobody and stop a healthy
    /// program. What it starts itself is still found by its parent ids; a process that was
    /// reparented (its parent ended) is not, which the sandbox's ban on new processes makes
    /// reachable only by escaping it. Revisit this if a profile ever allows child processes.
    pub fn single_process(pid: u32) -> Self {
        #[cfg(unix)]
        {
            let mut watch = Self::new(pid);
            watch.lister = Box::new(|pid| Ok(vec![pid]));
            watch
        }
        #[cfg(windows)]
        {
            Self::new(pid)
        }
    }

    /// Windows: the ids in the program's job, which is made (limited to `limit` bytes of
    /// committed memory, the OS's own cap) the first time this is asked.
    #[cfg(windows)]
    fn job_members(&mut self, limit: u64) -> Result<Vec<u32>, String> {
        if self.job.is_none() {
            let started = self
                .started
                .ok_or("the program's start time is not known")?;
            self.job = Some(
                winjob::Job::around(self.pid, limit, started)
                    .map_err(|e| format!("its job could not be set up: {e}"))?,
            );
        }
        let job = self.job.as_ref().ok_or("no job")?;
        let ids = job
            .pids()
            .map_err(|e| format!("its job could not be listed: {e}"))?;
        if ids.is_empty() {
            return Err("its job listed no processes".to_owned());
        }
        Ok(ids)
    }

    /// Windows: whether the OS said a process reached the job's memory limit, which it
    /// enforces by refusing allocations, so the program fails without saying why. The job's
    /// completion port carries that message.
    fn job_hit_its_limit(&self) -> Result<bool, String> {
        #[cfg(windows)]
        {
            match &self.job {
                Some(job) => job
                    .limit_hit()
                    .map_err(|e| format!("its job's events could not be read: {e}")),
                None => Ok(false),
            }
        }
        #[cfg(not(windows))]
        {
            Ok(false)
        }
    }

    /// The program is not there: nothing left to watch, unless its job's limit was reached.
    fn gone(&self) -> MemoryCheck {
        let hit = self.job_hit_its_limit();
        self.end_job();
        match hit {
            Ok(true) => MemoryCheck::LimitReached,
            Ok(false) => MemoryCheck::Gone,
            Err(why) => MemoryCheck::Unmeasurable(why),
        }
    }

    /// Ends what the job holds, when there is one.
    fn end_job(&self) {
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
    }

    /// With another way to list a group (for the Unix tests).
    #[cfg(all(test, unix))]
    fn with_lister(pid: u32, lister: GroupLister) -> Self {
        Self {
            pid,
            started: None,
            lister,
        }
    }

    /// Measures; past `limit` bytes the whole tree is stopped. An id that now belongs to a
    /// program that started later is [`MemoryCheck::Gone`], never killed.
    pub fn check(&mut self, limit: u64) -> MemoryCheck {
        self.check_reading(limit, |bytes| bytes)
    }

    /// [`MemoryWatch::check`], with `reading` applied to what the OS says the program itself
    /// uses (the identity, except in the tests).
    fn check_reading(&mut self, limit: u64, reading: fn(u64) -> u64) -> MemoryCheck {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );
        let root = Pid::from_u32(self.pid);
        let Some(root_proc) = sys.process(root) else {
            return self.gone();
        };
        let started = root_proc.start_time();
        match self.started {
            None => self.started = Some(started),
            Some(first) if first != started => return self.gone(),
            Some(_) => {}
        }
        // Ended, and not yet collected by its parent (Linux lists it, with nothing in use).
        // But a thread-group leader that ended while its other threads still run is listed the
        // same way, and the program is not gone: it is stopped (its memory reads as 0).
        if root_proc.status() == sysinfo::ProcessStatus::Zombie {
            if has_live_threads(self.pid) {
                self.end_job();
                stop_tree(&sys, root, &[]);
                return MemoryCheck::Unmeasurable(
                    "its main thread ended while other threads still run".to_owned(),
                );
            }
            return self.gone();
        }
        let root_bytes = reading(root_proc.memory());
        #[cfg(unix)]
        let listed = (self.lister)(self.pid);
        #[cfg(windows)]
        let listed = self.job_members(limit);
        let members = match listed {
            Ok(m) => m,
            Err(why) => {
                // It may just have ended while the job was being made: that is not a failure.
                let mut again = System::new();
                again.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&[root]),
                    true,
                    ProcessRefreshKind::nothing(),
                );
                if again.process(root).is_none() {
                    return self.gone();
                }
                // Over the limit already (so the job refused it): the OS said so, or measure it
                // plainly.
                match self.job_hit_its_limit() {
                    Ok(true) => {
                        self.end_job();
                        stop_tree(&sys, root, &[]);
                        return MemoryCheck::LimitReached;
                    }
                    Ok(false) => {}
                    Err(why) => {
                        self.end_job();
                        stop_tree(&sys, root, &[]);
                        return MemoryCheck::Unmeasurable(why);
                    }
                }
                let tree = tree_of(&sys, root, &[]);
                let used: u64 = tree
                    .iter()
                    .filter_map(|p| sys.process(*p))
                    .map(sysinfo::Process::memory)
                    .sum();
                self.end_job();
                stop_tree(&sys, root, &[]);
                return if used > limit {
                    MemoryCheck::Stopped(used)
                } else {
                    MemoryCheck::Unmeasurable(why)
                };
            }
        };
        match self.job_hit_its_limit() {
            Ok(true) => {
                self.end_job();
                stop_tree(&sys, root, &members);
                return MemoryCheck::LimitReached;
            }
            Ok(false) => {}
            Err(why) => {
                self.end_job();
                stop_tree(&sys, root, &members);
                return MemoryCheck::Unmeasurable(why);
            }
        }
        if let Some(why) = unread(root_bytes) {
            self.end_job();
            stop_tree(&sys, root, &members);
            return MemoryCheck::Unmeasurable(why);
        }
        let tree = tree_of(&sys, root, &members);
        let used: u64 = tree
            .iter()
            .filter_map(|p| sys.process(*p))
            .map(sysinfo::Process::memory)
            .sum();
        if used <= limit {
            return MemoryCheck::Within;
        }
        self.end_job();
        stop_tree(&sys, root, &members);
        MemoryCheck::Stopped(used)
    }
}

/// Whether a program whose main thread has ended (a zombie) still has other threads running:
/// Linux lists its thread ids under `/proc/<pid>/task`, besides its own. Anywhere else, or when
/// the folder is gone, there are none.
fn has_live_threads(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        threads_besides(std::path::Path::new(&format!("/proc/{pid}/task")), pid)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
    }
}

/// Whether `task_dir` (a `/proc/<pid>/task` folder) lists a thread other than `pid`'s own.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn threads_besides(task_dir: &std::path::Path, pid: u32) -> bool {
    let own = pid.to_string();
    std::fs::read_dir(task_dir).is_ok_and(|mut entries| {
        entries.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy() != own.as_str()))
    })
}

/// A running program always has some memory in use: 0 bytes means the read did not work (the
/// OS did not let it be read, say), which is not the same as being within the limit. This
/// fails closed on purpose: a program that is swapped out completely while it idles, or a
/// Windows process whose working set was emptied, can read as 0 and is stopped too (its
/// memory could not be measured, and it can be started again).
fn unread(root_bytes: u64) -> Option<String> {
    (root_bytes == 0).then(|| "the OS read its memory as 0 bytes".to_owned())
}

/// The process, everything it started, and the group's other members.
fn tree_of(sys: &sysinfo::System, root: sysinfo::Pid, members: &[u32]) -> Vec<sysinfo::Pid> {
    let mut tree = vec![root];
    for m in members {
        let p = sysinfo::Pid::from_u32(*m);
        if sys.process(p).is_some() && !tree.contains(&p) {
            tree.push(p);
        }
    }
    let mut i = 0;
    while i < tree.len() {
        let parent = tree[i];
        for (p, proc) in sys.processes() {
            if proc.parent() == Some(parent) && !tree.contains(p) {
                tree.push(*p);
            }
        }
        i += 1;
    }
    tree
}

fn stop_tree(sys: &sysinfo::System, root: sysinfo::Pid, members: &[u32]) {
    for p in tree_of(sys, root, members).iter().rev() {
        if let Some(proc) = sys.process(*p) {
            proc.kill();
        }
    }
}

/// Stops `pid` and what it started without measuring anything (the watch itself failed).
pub fn stop_process_tree(pid: u32) {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    stop_tree(&sys, sysinfo::Pid::from_u32(pid), &[]);
}

/// The most a `ps` run may take.
#[cfg(unix)]
const PS_TIMEOUT: Duration = Duration::from_secs(5);

/// The ids in process group `pgid`. The program is started as its group's leader, so its
/// group id is its own id. `ps` is run by its absolute path (never through `PATH`) and
/// within [`PS_TIMEOUT`]; a group with no members at all (the leader itself is one) can't be
/// right, so it counts as not measurable.
#[cfg(unix)]
fn group_members(pgid: u32) -> Result<Vec<u32>, String> {
    let ps = ["/bin/ps", "/usr/bin/ps"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .ok_or("`ps` was not found in /bin or /usr/bin")?;
    let mut child = Command::new(ps)
        .args(["-A", "-o", "pid=", "-o", "pgid="])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("`ps` could not run: {e}"))?;
    let mut stdout = child.stdout.take().ok_or("`ps` gave no output")?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > PS_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("`ps` took too long".to_owned());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(format!("`ps` could not be waited for: {e}")),
        }
    };
    if !status.success() {
        return Err("`ps` failed".to_owned());
    }
    let text = reader.join().map_err(|_| "`ps` output was lost")?;
    let members: Vec<u32> = text
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let (pid, group): (u32, u32) = (f.next()?.parse().ok()?, f.next()?.parse().ok()?);
            (group == pgid).then_some(pid)
        })
        .collect();
    if members.is_empty() {
        return Err("`ps` listed no members of the program's group".to_owned());
    }
    Ok(members)
}

type Watched = (std::process::ExitStatus, Option<Killed>, u64, u64);

/// Polls the run until it ends or passes a limit, then kills it.
fn watch(
    child: &mut Child,
    work: &Path,
    l: &Limits,
    over: &AtomicBool,
    start: Instant,
) -> Result<Watched, Error> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let pid = Pid::from_u32(child.id());
    let mut sys = System::new();
    let (mut peak_mem, mut peak_disk) = (0u64, 0u64);
    loop {
        if let Some(status) = child.try_wait().map_err(io("wait for the run"))? {
            return Ok((status, None, peak_mem, peak_disk));
        }
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );
        let mem = sys.process(pid).map(|p| p.memory()).unwrap_or(0);
        let disk = disk_use(work);
        peak_mem = peak_mem.max(mem);
        peak_disk = peak_disk.max(disk);
        let killed = if start.elapsed() > l.wall {
            Some(Killed::WallClock)
        } else if mem > l.memory {
            Some(Killed::Memory)
        } else if disk > l.disk {
            Some(Killed::Disk)
        } else if over.load(Ordering::Relaxed) {
            Some(Killed::Output)
        } else {
            None
        };
        if killed.is_some() {
            kill(child);
            let status = child.wait().map_err(io("wait for the run"))?;
            return Ok((status, killed, peak_mem, peak_disk));
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(unix)]
fn kill(child: &mut Child) {
    let pid = rustix::process::Pid::from_child(child);
    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    let _ = child.kill();
}

#[cfg(not(unix))]
fn kill(child: &mut Child) {
    let _ = child.kill();
}

/// Kills whatever is left in the run's process group and confirms it's gone.
#[cfg(unix)]
fn stop_group(child: &Child) -> bool {
    use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
    let pid = Pid::from_child(child);
    for _ in 0..40 {
        match test_kill_process_group(pid) {
            Err(rustix::io::Errno::SRCH) => return true,
            _ => {
                let _ = kill_process_group(pid, Signal::KILL);
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    }
    false
}

#[cfg(not(unix))]
fn stop_group(_child: &Child) -> bool {
    true
}

/// Bytes under `dir`, not following links. A file counts with the larger of its length and
/// its allocated blocks, so a sparse file counts at its full length (that's what reading it
/// would cost).
fn disk_use(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => disk_use(&e.path()),
            _ => e.metadata().map(|m| file_bytes(&m)).unwrap_or(0),
        })
        .fold(0u64, u64::saturating_add)
}

#[cfg(unix)]
fn file_bytes(m: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.len().max(m.blocks().saturating_mul(512))
}

#[cfg(not(unix))]
fn file_bytes(m: &std::fs::Metadata) -> u64 {
    m.len()
}

/// At most this many entries in `out/` are looked at.
#[cfg(unix)]
const MAX_ENTRIES: usize = 1000;

/// What collecting may still read.
#[cfg(unix)]
struct Budget {
    bytes: u64,
    entries: usize,
}

#[cfg(unix)]
const MAX_DEPTH: usize = 8;

#[cfg(unix)]
fn file_id(p: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(p)?;
    Ok((m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn file_id(_p: &Path) -> std::io::Result<(u64, u64)> {
    Ok((0, 0))
}

/// Regular files in `out/`, read through descriptors: `out/` is opened without following a
/// link and must be the folder the run was given; every entry is opened relative to its
/// folder, without following a link.
#[cfg(unix)]
fn collect(
    out: &Path,
    made: (u64, u64),
    max_bytes: u64,
) -> Result<(Vec<Output>, Vec<Skipped>), Error> {
    use rustix::fs::{Mode, OFlags, fstat, open};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = open(out, flags, Mode::empty()).map_err(|_| Error::OutputsReplaced)?;
    let st = fstat(&dir).map_err(|e| io("read out/")(e.into()))?;
    if (st.st_dev as u64, st.st_ino as u64) != made {
        return Err(Error::OutputsReplaced);
    }
    let mut outputs = Vec::new();
    let mut skipped = Vec::new();
    let mut budget = Budget {
        bytes: max_bytes,
        entries: MAX_ENTRIES,
    };
    walk(&dir, "", 0, &mut budget, &mut outputs, &mut skipped)?;
    outputs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((outputs, skipped))
}

#[cfg(unix)]
fn walk(
    dir: &std::os::fd::OwnedFd,
    prefix: &str,
    depth: usize,
    budget: &mut Budget,
    outputs: &mut Vec<Output>,
    skipped: &mut Vec<Skipped>,
) -> Result<(), Error> {
    use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, fstat, openat, statat};
    let err = |e: rustix::io::Errno| io("read out/")(e.into());
    for entry in Dir::read_from(dir).map_err(err)? {
        let entry = entry.map_err(err)?;
        let raw = entry.file_name();
        let bytes = raw.to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        let name = format!("{prefix}{}", String::from_utf8_lossy(bytes));
        if budget.entries == 0 {
            skipped.push(Skipped {
                name,
                reason: "too many files",
            });
            return Ok(());
        }
        budget.entries -= 1;
        let st = statat(dir, raw, AtFlags::SYMLINK_NOFOLLOW).map_err(err)?;
        match FileType::from_raw_mode(st.st_mode as _) {
            FileType::Directory if depth + 1 >= MAX_DEPTH => skipped.push(Skipped {
                name,
                reason: "folders too deep",
            }),
            FileType::Directory => {
                let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
                let sub = openat(dir, raw, flags, Mode::empty()).map_err(err)?;
                walk(
                    &sub,
                    &format!("{name}/"),
                    depth + 1,
                    budget,
                    outputs,
                    skipped,
                )?;
            }
            FileType::RegularFile => {
                let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
                let fd = openat(dir, raw, flags, Mode::empty()).map_err(err)?;
                let st = fstat(&fd).map_err(err)?;
                if FileType::from_raw_mode(st.st_mode as _) != FileType::RegularFile {
                    skipped.push(Skipped {
                        name,
                        reason: "not a regular file",
                    });
                    continue;
                }
                let size = st.st_size as u64;
                if size > budget.bytes {
                    skipped.push(Skipped {
                        name,
                        reason: "over the size limit",
                    });
                    continue;
                }
                let mut bytes = Vec::new();
                std::fs::File::from(fd)
                    .take(budget.bytes)
                    .read_to_end(&mut bytes)
                    .map_err(io("read an output"))?;
                budget.bytes -= bytes.len() as u64;
                outputs.push(Output { name, bytes });
            }
            FileType::Symlink => skipped.push(Skipped {
                name,
                reason: "a link",
            }),
            _ => skipped.push(Skipped {
                name,
                reason: "not a regular file",
            }),
        }
    }
    Ok(())
}

/// No sandbox runs on other OSes yet (`Sandbox::new` refuses), so nothing is collected.
#[cfg(not(unix))]
fn collect(
    _out: &Path,
    _made: (u64, u64),
    _max_bytes: u64,
) -> Result<(Vec<Output>, Vec<Skipped>), Error> {
    Ok((Vec::new(), Vec::new()))
}

#[cfg(test)]
mod program_file_tests {
    use super::*;

    #[test]
    fn only_a_regular_file_can_be_a_program() {
        let dir = std::env::temp_dir().join(format!("dn-sandbox-pf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("server");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(
            program_file(&file, "The runtime").unwrap(),
            std::fs::canonicalize(&file).unwrap()
        );
        // A folder, such as a home folder named as an executable: refused, never granted.
        let e = program_file(&dir, "The runtime's program").unwrap_err();
        assert!(matches!(e, Error::Refused(_)), "{e:?}");
        assert!(e.to_string().contains("isn't a program file"), "{e}");
        // Through a symlink to a folder: resolved first, then refused.
        #[cfg(unix)]
        {
            let link = dir.join("link");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(&dir, &link).unwrap();
            assert!(program_file(&link, "The runtime").is_err());
        }
        assert!(program_file(&dir.join("missing"), "The runtime").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_names_are_plain() {
        for ok in ["data.csv", "Report 2026.xlsx", "ü.txt"] {
            assert!(clean_name(ok), "{ok}");
        }
        for bad in ["", ".hidden", "..", "a/b", "a\\b", "c:x", "a\0b"] {
            assert!(!clean_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_refusal_is_read_only_from_the_launcher_or_sandbox_exec() {
        let r = format!("{REFUSED_PREFIX}Landlock wasn't enforced\nmore");
        assert_eq!(
            refusal(Some(REFUSED_EXIT), r.as_bytes()).as_deref(),
            Some("Landlock wasn't enforced")
        );
        assert_eq!(refusal(Some(1), r.as_bytes()), None, "other exit codes");
        assert_eq!(refusal(Some(REFUSED_EXIT), b"Traceback"), None);
        let sb = refusal(Some(65), b"sandbox-exec: invalid profile\n");
        assert_eq!(sb.is_some(), cfg!(target_os = "macos"));
    }

    #[cfg(unix)]
    #[test]
    fn collecting_stops_at_the_byte_and_entry_budget() {
        let dir = std::env::temp_dir().join(format!("dn-sandbox-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a", "b", "c"] {
            std::fs::write(dir.join(n), [b'x'; 10]).unwrap();
        }
        let id = file_id(&dir).unwrap();
        let (outputs, skipped) = collect(&dir, id, 25).unwrap();
        assert_eq!(outputs.len(), 2);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].reason, "over the size limit");
        for i in 0..MAX_ENTRIES {
            std::fs::write(dir.join(format!("f{i}")), b"").unwrap();
        }
        let (outputs, skipped) = collect(&dir, id, 1 << 20).unwrap();
        assert_eq!(outputs.len(), MAX_ENTRIES);
        assert_eq!(
            skipped
                .iter()
                .filter(|s| s.reason == "too many files")
                .count(),
            1
        );
        assert!(matches!(
            collect(&dir, (0, 0), 1),
            Err(Error::OutputsReplaced)
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn limits_are_checked_before_anything_starts() {
        let dir = std::env::temp_dir().join(format!("dn-sandbox-limits-{}", std::process::id()));
        let sb = Sandbox {
            launcher: PathBuf::from("/nonexistent"),
            runs: dir.clone(),
        };
        let mut spec = RunSpec {
            runtime: Runtime {
                program: PathBuf::from("/bin/true"),
                executables: vec![],
                read_dirs: vec![],
            },
            skill_dir: dir.clone(),
            args: vec![],
            env: vec![],
            inputs: vec![],
            limits: Limits {
                wall: Duration::from_secs(301),
                ..Limits::default()
            },
        };
        assert!(matches!(sb.run(&spec), Err(Error::Limits(_))));
        spec.limits = Limits {
            disk: 0,
            ..Limits::default()
        };
        assert!(matches!(sb.run(&spec), Err(Error::Limits(_))));
        assert!(!dir.exists(), "nothing was made");
    }
}

#[cfg(all(test, unix))]
mod memory_watch_tests {
    use super::{MemoryCheck, MemoryWatch};
    use std::os::unix::process::CommandExt;

    fn alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .output()
            .is_ok_and(|o| o.status.success())
    }

    #[test]
    fn a_program_over_the_limit_is_stopped_within_it_is_left_and_a_gone_one_is_reported() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let mut watch = MemoryWatch::new(child.id());
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(watch.check(u64::MAX), MemoryCheck::Within);
        assert!(child.try_wait().unwrap().is_none());
        assert!(matches!(watch.check(1), MemoryCheck::Stopped(_)));
        child.wait().unwrap();
        assert_eq!(watch.check(1), MemoryCheck::Gone);
    }

    /// A program that starts a background program, and one that leaves it running by itself
    /// (a double fork), are counted and stopped with it; another program is left alone.
    #[test]
    fn the_programs_it_started_are_counted_and_stopped_and_an_unrelated_one_is_not() {
        let mut other = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        // The shell leaves a background `sleep` and a double-forked one; each prints its id.
        let mut shell = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & echo $! ; (sleep 30 & echo $!) ; sleep 30"])
            .process_group(0)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = String::new();
        {
            use std::io::{BufRead, BufReader};
            let mut r = BufReader::new(shell.stdout.take().unwrap());
            for _ in 0..2 {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                out.push_str(&l);
            }
        }
        let kids: Vec<u32> = out
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        assert_eq!(kids.len(), 2, "{out}");
        let mut watch = MemoryWatch::new(shell.id());
        assert!(matches!(watch.check(1), MemoryCheck::Stopped(_)));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let _ = shell.wait();
        for k in kids {
            // Reaped by init; either gone, or no longer running our program.
            assert!(
                !alive(k)
                    || std::process::Command::new("ps")
                        .args(["-o", "stat=", "-p", &k.to_string()])
                        .output()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().starts_with('Z'))
                        .unwrap_or(false),
                "{k} still runs"
            );
        }
        // The unrelated program, which has no relation to the shell (nor the user's gid), lives.
        assert!(other.try_wait().unwrap().is_none());
        other.kill().unwrap();
    }

    #[test]
    fn a_program_that_makes_its_group_a_moment_after_it_starts_is_measured_not_stopped() {
        // What a sandboxed server's launcher does: it starts in the caller's group and calls
        // `setsid` first thing. The real `ps` listing, asked for its group before that, finds
        // nobody (`MemoryWatch::new` would call that unmeasurable and stop it). The child
        // makes its group only when told to, so the window is there however slow the machine.
        use std::io::Write;
        let mut child = std::process::Command::new("perl")
            .args(["-e", "use POSIX; <STDIN>; POSIX::setsid(); sleep 30"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        assert!(
            super::group_members(child.id()).is_err(),
            "the window is there"
        );
        let mut watch = MemoryWatch::single_process(child.id());
        assert_eq!(watch.check(u64::MAX), MemoryCheck::Within);
        // Told to go on, it makes its group and is measured the same.
        let mut told = child.stdin.take().unwrap();
        told.write_all(b"\n").unwrap();
        drop(told);
        assert_eq!(watch.check(u64::MAX), MemoryCheck::Within);
        // Still watched: past the limit it is stopped.
        assert!(matches!(watch.check(1), MemoryCheck::Stopped(_)));
        child.wait().unwrap();
    }

    #[test]
    fn a_program_read_as_zero_bytes_is_unmeasurable_and_a_read_one_is_not() {
        assert_eq!(
            super::unread(0),
            Some("the OS read its memory as 0 bytes".to_owned())
        );
        assert_eq!(super::unread(1), None);
    }

    #[test]
    fn a_program_that_ended_and_was_not_collected_is_gone_not_unmeasurable() {
        // `true` ends at once; its exit is not collected until `wait`, so it stays a zombie
        // (listed on Linux, with nothing in use) until then. Wait for that state, not a time.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let state = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &child.id().to_string()])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_default();
            if state.starts_with('Z') {
                break;
            }
            assert!(
                std::time::Instant::now() < until,
                "never became a zombie: {state:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut watch = MemoryWatch::single_process(child.id());
        assert_eq!(watch.check(u64::MAX), MemoryCheck::Gone);
        child.wait().unwrap();
    }

    #[test]
    fn a_main_thread_that_ended_with_threads_running_is_not_gone() {
        // What Linux lists for a program whose first thread ended while others run: the
        // program's own id and the others' ids under its task folder.
        let dir = std::env::temp_dir().join(format!(
            "almend-task-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("100")).unwrap();
        assert!(!super::threads_besides(&dir, 100), "only its own thread");
        std::fs::create_dir_all(dir.join("101")).unwrap();
        assert!(super::threads_besides(&dir, 100), "another thread runs");
        assert!(!super::threads_besides(&dir.join("gone"), 100), "no folder");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_live_program_the_os_reads_as_zero_bytes_is_stopped_by_check() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let mut watch = MemoryWatch::single_process(child.id());
        assert_eq!(watch.check_reading(u64::MAX, |b| b), MemoryCheck::Within);
        let seen = watch.check_reading(u64::MAX, |_| 0);
        assert_eq!(
            seen,
            MemoryCheck::Unmeasurable("the OS read its memory as 0 bytes".to_owned())
        );
        // Stopped, not left running unwatched.
        child.wait().unwrap();
    }

    #[test]
    fn a_group_that_cant_be_listed_stops_the_program_and_says_so() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let mut watch =
            MemoryWatch::with_lister(child.id(), Box::new(|_| Err("`ps` failed".to_owned())));
        let seen = watch.check(u64::MAX);
        assert_eq!(seen, MemoryCheck::Unmeasurable("`ps` failed".to_owned()));
        // Stopped, not left running unwatched.
        child.wait().unwrap();
    }

    #[test]
    fn the_real_lister_finds_the_leader_and_a_pid_reused_by_a_later_program_is_not_touched() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        assert!(
            super::group_members(child.id())
                .unwrap()
                .contains(&child.id())
        );
        // A group that doesn't exist has no members: not measurable.
        assert!(super::group_members(u32::MAX - 1).is_err());
        // The id now belongs to a program that started at another time: left alone.
        let mut watch = MemoryWatch::new(child.id());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(watch.check(u64::MAX), MemoryCheck::Within);
        watch.started = watch.started.map(|t| t + 100);
        assert_eq!(watch.check(1), MemoryCheck::Gone);
        assert!(child.try_wait().unwrap().is_none(), "it was not killed");
        child.kill().unwrap();
    }

    /// A child that starts its own session while its parent is alive is still below that
    /// parent, so it is counted and stopped.
    #[test]
    fn a_child_in_its_own_session_below_a_live_parent_is_counted_and_stopped() {
        use std::io::BufRead;
        let mut parent = std::process::Command::new("perl")
            .args([
                "-e",
                "use POSIX; $|=1; $p=fork; if(!$p){POSIX::setsid(); exec 'sleep','30'} print \"$p\\n\"; wait;",
            ])
            .process_group(0)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(parent.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let kid: u32 = line.trim().parse().unwrap();
        let mut watch = MemoryWatch::new(parent.id());
        assert!(matches!(watch.check(1), MemoryCheck::Stopped(_)));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let _ = parent.wait();
        let state = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &kid.to_string()])
            .output()
            .unwrap();
        let state = String::from_utf8_lossy(&state.stdout);
        assert!(
            state.trim().is_empty() || state.trim().starts_with('Z'),
            "{state}"
        );
    }
}

#[cfg(all(test, windows))]
mod windows_memory_watch_tests {
    use super::{MemoryCheck, MemoryWatch};

    /// A `powershell` that waits three seconds, starts a second one that lasts, and waits too:
    /// a program whose later child must join the job. Not `cmd` with `ping` or `timeout`: they
    /// ended at once with exit code 1 on the CI runner. Its stderr is kept, to say why it
    /// ended if it does.
    fn program_with_a_child() -> std::process::Child {
        std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "Start-Sleep 3; Start-Process powershell -ArgumentList '-NoProfile','-Command','Start-Sleep 30' -Wait",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Waits until the program is up and has stayed up for a moment, so a test that fails says
    /// whether the program ended by itself (its exit status) or the watch ended it.
    fn wait_up(child: &mut std::process::Child) {
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if let Some(status) = child.try_wait().unwrap() {
                let mut said = String::new();
                if let Some(mut err) = child.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut err, &mut said);
                }
                panic!("the test program ended by itself: {status}; it said: {said:?}");
            }
        }
    }

    fn started_secs(pid: u32) -> u64 {
        let mut sys = sysinfo::System::new();
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            sysinfo::ProcessRefreshKind::nothing(),
        );
        sys.process(sysinfo::Pid::from_u32(pid))
            .unwrap()
            .start_time()
    }

    /// The id of a process whose parent is `parent`, waited for up to a minute. Fails with
    /// what it saw if the program ended or none came, so a runner too slow to start one is
    /// told apart from a child that did not join the job.
    fn wait_for_child_of(parent: u32) -> u32 {
        let mut sys = sysinfo::System::new();
        for _ in 0..600 {
            sys.refresh_processes_specifics(
                sysinfo::ProcessesToUpdate::All,
                true,
                sysinfo::ProcessRefreshKind::nothing(),
            );
            if let Some(p) = sys
                .processes()
                .values()
                .find(|p| p.parent().map(sysinfo::Pid::as_u32) == Some(parent))
            {
                return p.pid().as_u32();
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        panic!("the test program started no child of its own within a minute");
    }

    fn stop(child: &mut std::process::Child) {
        let _ = std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &child.id().to_string()])
            .output();
        let _ = child.wait();
    }

    #[test]
    fn a_child_started_after_the_job_is_made_joins_it_and_the_program_is_left_within_the_limit() {
        let mut child = program_with_a_child();
        wait_up(&mut child);
        let mut watch = MemoryWatch::new(child.id());
        let limit = 1u64 << 40;
        assert_eq!(watch.check(limit), MemoryCheck::Within);
        let mut ids = watch.job_members(limit).unwrap();
        assert!(ids.contains(&child.id()), "{ids:?}");
        // Waits for the later child itself, not a fixed time: a loaded runner can take longer
        // than any fixed wait to start a second PowerShell. Only when it exists does the job
        // have to hold it, so a failure here is the watch's and not the runner's.
        let later = wait_for_child_of(child.id());
        for _ in 0..30 {
            ids = watch.job_members(limit).unwrap();
            if ids.contains(&later) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(
            ids.contains(&later),
            "the later child {later} exists but did not join the job: {ids:?}"
        );
        assert!(child.try_wait().unwrap().is_none(), "left running");
        stop(&mut child);
    }

    #[test]
    fn past_the_limit_the_job_is_stopped_and_it_says_how_much_was_used() {
        let mut child = program_with_a_child();
        wait_up(&mut child);
        let mut watch = MemoryWatch::new(child.id());
        // Over a 1-byte limit already when the job is made (the job may refuse it, which is
        // measured plainly), or measured in the job: both are the stop with its amount.
        let seen = watch.check(1);
        assert!(
            matches!(seen, MemoryCheck::LimitReached)
                || matches!(seen, MemoryCheck::Stopped(used) if used > 1),
            "{seen:?}; the program afterwards: {:?}",
            child.try_wait()
        );
        child.wait().unwrap();
    }

    #[test]
    fn the_os_saying_a_process_hit_the_limit_is_what_the_watch_goes_by() {
        let mut child = program_with_a_child();
        wait_up(&mut child);
        // A program already holding more than the job allows (1 MB; a smaller limit is refused): the OS reports it on the job's
        // port, whether or not the program is still there to be measured.
        let job =
            super::winjob::Job::around(child.id(), 1 << 20, started_secs(child.id())).unwrap();
        let mut said = false;
        for _ in 0..50 {
            if job.limit_hit().unwrap() {
                said = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let ended = child.try_wait().unwrap().is_some();
        stop(&mut child);
        assert!(said, "no memory-limit message; the program ended: {ended}");
    }

    #[test]
    fn ending_the_job_ends_a_member_and_a_reused_id_is_refused() {
        let mut child = program_with_a_child();
        let job =
            super::winjob::Job::around(child.id(), 1 << 40, started_secs(child.id())).unwrap();
        assert!(job.pids().unwrap().contains(&child.id()));
        assert!(job.peak().unwrap() < 1 << 40);
        job.terminate();
        child.wait().unwrap();
        let mut other = program_with_a_child();
        let wrong = started_secs(other.id()) + 1000;
        assert!(super::winjob::Job::around(other.id(), 1 << 40, wrong).is_err());
        stop(&mut other);
    }

    #[test]
    fn an_id_that_isnt_a_running_program_is_gone() {
        let mut watch = MemoryWatch::new(u32::MAX - 1);
        assert_eq!(watch.check(1), MemoryCheck::Gone);
    }
}
