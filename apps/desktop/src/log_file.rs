//! The app's log, kept in a file as well as on stderr (#2107), so a failure can be read after
//! the app is closed: `logs/almend.log` in the data folder, at most [`MAX_BYTES`] a file, with
//! [`KEPT`] older files (`almend.1.log` is the newest of them); the oldest is deleted.
//!
//! The file keeps only events of [`dn_agent::DIAG_TARGET`], and of those only their own
//! fixed fields (kind, provider, model, the cleaned error detail): no span, no message text,
//! no other target. Every other line stays on stderr, where it was. So the file never holds
//! chat or file content, paths the person chose, or keys, whatever another event says
//! (ADR-0020 §8, ADR-0022 §5). As a second guard, every line is scrubbed of anything shaped
//! like a key or a token before it is written. The folder is 0700 and the files 0600 on Unix.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// The largest a log file grows before the next line starts a new one.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// How many older files are kept.
pub const KEPT: usize = 3;
const NAME: &str = "almend";

/// The log folder inside a data folder.
pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("logs")
}

pub struct RotatingFile {
    dir: PathBuf,
    max: u64,
    /// `None` once closed for "Delete all local data": later lines are dropped until the
    /// app starts again.
    file: Option<File>,
    len: u64,
}

impl RotatingFile {
    pub fn open(dir: &Path, max: u64) -> io::Result<Self> {
        create_private_dir(dir)?;
        let file = open_private(&path(dir, 0))?;
        let len = file.metadata()?.len();
        Ok(Self {
            dir: dir.to_path_buf(),
            max,
            file: Some(file),
            len,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        let _ = fs::remove_file(path(&self.dir, KEPT));
        for n in (0..KEPT).rev() {
            let from = path(&self.dir, n);
            if from.exists() {
                fs::rename(&from, path(&self.dir, n + 1))?;
            }
        }
        self.file = Some(open_private(&path(&self.dir, 0))?);
        self.len = 0;
        Ok(())
    }
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn open_private(p: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let f = o.open(p)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(f)
}

fn path(dir: &Path, n: usize) -> PathBuf {
    if n == 0 {
        dir.join(format!("{NAME}.log"))
    } else {
        dir.join(format!("{NAME}.{n}.log"))
    }
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.file.is_none() {
            return Ok(buf.len());
        }
        if self.len > 0 && self.len + buf.len() as u64 > self.max {
            self.rotate()?;
        }
        let line = scrub(&String::from_utf8_lossy(buf));
        if let Some(f) = &mut self.file {
            f.write_all(line.as_bytes())?;
        }
        self.len += line.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().map_or(Ok(()), File::flush)
    }
}

impl RotatingFile {
    /// Closes the file for good and deletes the log folder: for "Delete all local data".
    /// Closed first, so Windows can delete it.
    pub fn close_and_delete(&mut self) -> io::Result<()> {
        self.file = None;
        match fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// The app's log file while it runs, for "Delete all local data".
static OPEN: OnceLock<Arc<Mutex<RotatingFile>>> = OnceLock::new();

/// Starts the log file: the writer for `tracing_subscriber`.
pub fn start(file: RotatingFile) -> Shared {
    let shared = Arc::new(Mutex::new(file));
    let _ = OPEN.set(Arc::clone(&shared));
    Shared(shared)
}

/// Closes the log file and deletes the log folder ("Delete all local data"). With no log
/// file open, deletes the folder of `data_dir` if there is one.
pub fn delete_all(data_dir: &Path) -> io::Result<()> {
    match OPEN.get() {
        Some(f) => f
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .close_and_delete(),
        None => match fs::remove_dir_all(dir(data_dir)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// The writer `tracing_subscriber` takes: one line is written under the lock.
pub struct Shared(Arc<Mutex<RotatingFile>>);

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Shared {
    type Writer = Guard<'a>;
    fn make_writer(&'a self) -> Self::Writer {
        Guard(self.0.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

pub struct Guard<'a>(std::sync::MutexGuard<'a, RotatingFile>);

impl Write for Guard<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Starts of keys and tokens: providers Almend talks to, Hugging Face, GitHub, Slack, and
/// bearer tokens.
const SECRET_STARTS: &[&str] = &[
    "sk-",
    "AIza",
    "hf_",
    "ghp_",
    "gho_",
    "ghs_",
    "ghu_",
    "github_pat_",
    "xai-",
    "gsk_",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxs-",
    "Bearer ",
    "bearer ",
];

/// Replaces anything shaped like a key or a token with `[redacted]`: one of
/// [`SECRET_STARTS`] at the start of a word, followed by at least 8 key characters (letters,
/// digits, `-_.+/=`). Inside a word ("task-manager") nothing is replaced.
pub fn scrub(line: &str) -> String {
    let key_char =
        |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+' | b'/' | b'=');
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    let mut prev_word = false;
    'outer: while !rest.is_empty() {
        if !prev_word {
            for start in SECRET_STARTS {
                if let Some(after) = rest.strip_prefix(start) {
                    let n = after.bytes().take_while(|&b| key_char(b)).count();
                    if n >= 8 {
                        out.push_str("[redacted]");
                        rest = &after[n..];
                        prev_word = true;
                        continue 'outer;
                    }
                }
            }
        }
        let c = rest.chars().next().expect("not empty");
        prev_word = c.is_alphanumeric() || c == '_' || c == '-';
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The file layer: only [`dn_agent::DIAG_TARGET`] events, each as its time, level and own
/// fields.
pub fn layer<S>(file: Shared) -> impl tracing_subscriber::Layer<S>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    use tracing_subscriber::Layer;
    tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .event_format(DiagLine)
        .with_writer(file)
        .with_filter(tracing_subscriber::filter::filter_fn(|m| {
            m.target() == dn_agent::DIAG_TARGET
        }))
}

/// One line per event: time, level, then the event's own fields. No spans: their fields
/// aren't on the allowlist.
struct DiagLine;

impl<S, N> tracing_subscriber::fmt::FormatEvent<S, N> for DiagLine
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    N: for<'a> tracing_subscriber::fmt::FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &tracing_subscriber::fmt::FmtContext<'_, S, N>,
        mut w: tracing_subscriber::fmt::format::Writer<'_>,
        event: &tracing::Event<'_>,
    ) -> std::fmt::Result {
        use tracing_subscriber::fmt::time::FormatTime;
        tracing_subscriber::fmt::time::SystemTime.format_time(&mut w)?;
        write!(w, " {} ", event.metadata().level())?;
        ctx.field_format().format_fields(w.by_ref(), event)?;
        writeln!(w)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("almend-log-{}", dn_core::Id::new()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn keys_and_tokens_never_reach_the_file() {
        let dir = tempdir();
        let mut f = RotatingFile::open(&dir, MAX_BYTES).unwrap();
        let line = "key=sk-proj-AbC123xyz789_long gemini AIzaSyA1b2C3d4E5f6G7h8 \
             Authorization: Bearer eyJhbGci+OiJIUz/I1NiJ9== hf_AbCdEfGh1234 \
             ghp_0123456789abcdef gho_0123456789abcdef xai-AbCdEf123456 gsk_AbCdEf123456 \
             xoxb-1234-5678-abcdef\n";
        f.write_all(line.as_bytes()).unwrap();
        f.write_all(b"task-manager-x and risk-assessment-tool, sk-short, Bearer x\n")
            .unwrap();
        let text = fs::read_to_string(path(&dir, 0)).unwrap();
        for secret in [
            "AbC123xyz789",
            "AIzaSy",
            "eyJhbGci",
            "OiJIUz",
            "I1NiJ9",
            "AbCdEfGh1234",
            "0123456789abcdef",
            "AbCdEf123456",
            "1234-5678",
        ] {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
        assert_eq!(text.matches("[redacted]").count(), 9, "{text}");
        assert!(
            text.contains("task-manager-x and risk-assessment-tool, sk-short, Bearer x"),
            "{text}"
        );
    }

    /// #2107: the file keeps only the diagnostics target's own fields. Warnings and errors
    /// elsewhere, with chat text, a path or a link, and the spans around them, stay out.
    #[test]
    fn only_diagnostics_reach_the_file() {
        use tracing_subscriber::layer::SubscriberExt;
        let dir = tempdir();
        let shared = Shared(Arc::new(Mutex::new(
            RotatingFile::open(&dir, MAX_BYTES).unwrap(),
        )));
        let sub = tracing_subscriber::registry().with(layer(shared));
        tracing::subscriber::with_default(sub, || {
            let span = tracing::info_span!("chat", prompt = "SPAN-CHAT Dear Ana");
            let _in = span.enter();
            tracing::warn!("memory reply: CHAT-TEXT the contract is attached");
            tracing::error!(path = "/Users/ana/Documents/PRIVATE-PATH", "could not read");
            tracing::warn!(target: "almend_desktop_lib", url = "https://example.com/LINK-X", "opened");
            tracing::warn!(
                target: dn_agent::DIAG_TARGET,
                kind = "model_call_failed",
                provider = "openai",
                model = "gpt-6.3-astra",
                detail = "openai: stream error: server_error",
            );
        });
        let text = fs::read_to_string(path(&dir, 0)).unwrap();
        for private in [
            "CHAT-TEXT",
            "PRIVATE-PATH",
            "LINK-X",
            "SPAN-CHAT",
            "Dear Ana",
        ] {
            assert!(!text.contains(private), "{private}: {text}");
        }
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains("kind=\"model_call_failed\""), "{text}");
        assert!(
            text.contains("openai: stream error: server_error"),
            "{text}"
        );
        assert!(text.contains("gpt-6.3-astra"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_and_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let data = tempdir();
        let logs = dir(&data);
        let mut f = RotatingFile::open(&logs, 100).unwrap();
        for i in 0..3 {
            f.write_all(format!("{i:0>60}\n").as_bytes()).unwrap();
        }
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&logs), 0o700);
        assert_eq!(mode(&path(&logs, 0)), 0o600);
        assert_eq!(mode(&path(&logs, 1)), 0o600);
    }

    #[test]
    fn a_full_file_starts_a_new_one_and_only_the_newest_are_kept() {
        let dir = tempdir();
        let mut f = RotatingFile::open(&dir, 100).unwrap();
        for i in 0..10 {
            // One write per line, as `tracing_subscriber` writes a formatted line.
            f.write_all(format!("{i:0>60}\n").as_bytes()).unwrap();
        }
        let mut names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["almend.1.log", "almend.2.log", "almend.3.log", "almend.log"]
        );
        // The newest line is in the current file; the oldest lines are gone.
        let now = fs::read_to_string(path(&dir, 0)).unwrap();
        assert!(now.contains(&format!("{:0>60}", 9)));
        let all: String = (0..=KEPT)
            .map(|n| fs::read_to_string(path(&dir, n)).unwrap())
            .collect();
        assert!(!all.contains(&format!("{:0>60}", 0)));
    }

    /// "Delete all local data" leaves no log behind: the file is closed first (Windows
    /// can't delete an open file), the folder goes, and later lines don't bring it back.
    #[test]
    fn delete_all_closes_the_file_and_leaves_no_log() {
        let data = tempdir();
        let logs = dir(&data);
        let mut f = RotatingFile::open(&logs, 100).unwrap();
        for i in 0..5 {
            f.write_all(format!("{i:0>60}\n").as_bytes()).unwrap();
        }
        f.close_and_delete().unwrap();
        assert!(!logs.exists());
        f.write_all(b"after the deletion\n").unwrap();
        assert!(!logs.exists());
        // Nothing open and nothing there: not an error.
        f.close_and_delete().unwrap();
    }

    #[test]
    fn it_carries_on_in_the_file_it_finds() {
        let dir = tempdir();
        writeln!(RotatingFile::open(&dir, MAX_BYTES).unwrap(), "before").unwrap();
        writeln!(RotatingFile::open(&dir, MAX_BYTES).unwrap(), "after").unwrap();
        let text = fs::read_to_string(path(&dir, 0)).unwrap();
        assert_eq!(text, "before\nafter\n");
    }
}
