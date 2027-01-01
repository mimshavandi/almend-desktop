//! The app's log, kept in a file as well as on stderr (#2107), so a failure can be read after
//! the app is closed: `logs/almend.log` in the data folder, at most [`MAX_BYTES`] a file, with
//! [`KEPT`] older files (`almend.1.log` is the newest of them); the oldest is deleted.
//!
//! What is logged never holds message content or a provider's error body (ADR-0020 §8,
//! ADR-0022 §5). As a second guard, every line is scrubbed of anything shaped like a key or a
//! bearer token before it is written.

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
        fs::create_dir_all(dir)?;
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path(dir, 0))?;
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
        self.file = Some(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(path(&self.dir, 0))?,
        );
        self.len = 0;
        Ok(())
    }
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

/// Key prefixes of the providers Almend talks to, and the start of a bearer token.
const SECRET_STARTS: &[&str] = &["sk-", "AIza", "Bearer ", "bearer "];

/// Replaces anything shaped like a key or a bearer token with `[redacted]`: a known prefix
/// followed by at least 8 key characters.
pub fn scrub(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    'outer: while !rest.is_empty() {
        for start in SECRET_STARTS {
            if let Some(after) = rest.strip_prefix(start) {
                let n = after
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                    .count();
                if n >= 8 {
                    out.push_str("[redacted]");
                    rest = &after[n..];
                    continue 'outer;
                }
            }
        }
        let c = rest.chars().next().expect("not empty");
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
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
    fn keys_and_bearer_tokens_never_reach_the_file() {
        let dir = tempdir();
        let mut f = RotatingFile::open(&dir, MAX_BYTES).unwrap();
        writeln!(
            f,
            "call failed key=sk-proj-AbC123xyz789_long gemini AIzaSyA1b2C3d4E5f6G7h8 \
             Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload kimi sk-moonshot-9f8e7d6c5b"
        )
        .unwrap();
        writeln!(f, "a sketch is fine, so is sk-short and Bearer x").unwrap();
        let text = fs::read_to_string(path(&dir, 0)).unwrap();
        for secret in ["AbC123xyz789", "AIzaSy", "eyJhbGci", "9f8e7d6c5b"] {
            assert!(!text.contains(secret), "{text}");
        }
        assert_eq!(text.matches("[redacted]").count(), 4, "{text}");
        assert!(text.contains("a sketch is fine, so is sk-short and Bearer x"));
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
