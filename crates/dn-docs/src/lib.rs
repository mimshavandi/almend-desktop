//! dn-docs: the text of a PDF or a Word (DOCX) file, for a chat to read.
//!
//! Bytes in, text out: nothing here reads a path, uses the network or keeps anything. What
//! comes back is the file's own words, so whoever puts it in front of a model renders it as
//! untrusted content.
//!
//! **Limits**, all checked here and named in the error: the file's size ([`MAX_FILE_BYTES`]),
//! a PDF's pages ([`MAX_PAGES`]), the text that comes out ([`MAX_TEXT_BYTES`]), how much a
//! file's compressed streams may grow when read ([`pdf`] checks them *before* extracting, since
//! a small file can unpack to gigabytes and the extractor needs about 100 bytes of memory for
//! each), and the time ([`MAX_SECONDS`]: between pages, and for the whole read).
//!
//! **What is not read**: images, so a scanned page gives no text and the file is refused
//! ([`DocError::NoText`]); password-protected files ([`DocError::Encrypted`]); the old binary
//! Word format ([`DocError::OldWord`]). A page the extractor can't read is left out and counted
//! in [`Extracted::notes`], never dropped silently. Images in the file are never read, and a
//! note says so.

mod docx;
mod pdf;

use std::time::Duration;

/// Largest file read.
pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
/// Most pages of a PDF.
pub const MAX_PAGES: u32 = 500;
/// Most text taken from one file (what `dn-knowledge` indexes at most).
pub const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
/// Longest the extraction may take.
pub const MAX_SECONDS: u64 = 30;
/// Fewest letters and digits a file must hold to count as having text.
const MIN_TEXT_CHARS: usize = 20;

pub(crate) const DEADLINE: Duration = Duration::from_secs(MAX_SECONDS);

/// The kinds of file this reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Docx,
}

/// The file's kind from its name, or `None` for any other file.
pub fn kind_of(name: &str) -> Option<Kind> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some(Kind::Pdf),
        "docx" => Some(Kind::Docx),
        _ => None,
    }
}

/// Whether `name` is the old binary Word format, which isn't read.
pub fn is_old_word(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, e)| e.eq_ignore_ascii_case("doc"))
}

/// What was left out or may be wrong in the text, for the person to see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// Pictures, charts and scanned images aren't read.
    ImagesNotRead,
    /// Right-to-left text (Arabic, Persian, Hebrew) from a PDF may be in the wrong order.
    RightToLeft,
    /// This many pages couldn't be read and are missing from the text.
    PagesSkipped(u32),
}

impl std::fmt::Display for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Note::ImagesNotRead => f.write_str("Images in the file are not read."),
            Note::RightToLeft => {
                f.write_str("Right-to-left text in a PDF may come out in the wrong order.")
            }
            Note::PagesSkipped(1) => f.write_str("1 page couldn't be read and is left out."),
            Note::PagesSkipped(n) => write!(f, "{n} pages couldn't be read and are left out."),
        }
    }
}

/// The text of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extracted {
    /// Plain text. A PDF's pages start with a `[page N]` line.
    pub text: String,
    /// Pages, for a PDF.
    pub pages: Option<u32>,
    pub notes: Vec<Note>,
}

/// Why a file wasn't read. The message is a sentence for the person, as the chat shows it
/// after the file's name.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DocError {
    /// Not a PDF or DOCX by its name.
    #[error("only PDF, Word (DOCX), CSV, TSV, TXT and Excel files can be attached.")]
    Unsupported,
    /// The old binary Word format (`.doc`).
    #[error("old Word files (.doc) can't be read. Save it as .docx and attach that.")]
    OldWord,
    /// Password-protected.
    #[error("it's password-protected.")]
    Encrypted,
    /// No text in it: a scan, or only pictures.
    #[error("there is no text in it. It looks scanned, and images of text can't be read yet.")]
    NoText,
    #[error("it's larger than {} MB.", MAX_FILE_BYTES / (1024 * 1024))]
    TooLarge,
    #[error("it has {0} pages; the most that can be read is {MAX_PAGES}.")]
    TooManyPages(u32),
    /// The text is longer than [`MAX_TEXT_BYTES`].
    #[error("its text is longer than {} MB.", MAX_TEXT_BYTES / (1024 * 1024))]
    TooLong,
    /// The file unpacks to far more than it should (a decompression bomb, or a huge scan).
    #[error("it holds far more data than a document should, so it isn't read.")]
    TooMuchData,
    #[error("reading it took longer than {MAX_SECONDS} seconds.")]
    TooSlow,
    /// Not a readable PDF or DOCX; the reason is plain words.
    #[error("it can't be read ({0}).")]
    Unreadable(String),
}

/// The text of a PDF or DOCX file, by its name. Blocking: a large PDF takes seconds, and at
/// most [`MAX_SECONDS`]: the reading runs on its own thread, and a file that takes longer is
/// given up on ([`DocError::TooSlow`]), the thread left to finish alone.
pub fn extract(name: &str, bytes: &[u8]) -> Result<Extracted, DocError> {
    let (name, bytes) = (name.to_owned(), bytes.to_vec());
    within(DEADLINE, move || read(&name, &bytes))
}

/// Runs `work` on its own thread (with room for deep PDF structures) and waits `limit` for it.
fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> Result<T, DocError> + Send + 'static,
) -> Result<T, DocError> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("dn-docs".into())
        .stack_size(32 * 1024 * 1024)
        .spawn(move || {
            let _ = tx.send(work());
        })
        .map_err(|e| DocError::Unreadable(format!("no thread to read it: {e}")))?;
    rx.recv_timeout(limit).map_err(|e| match e {
        std::sync::mpsc::RecvTimeoutError::Timeout => DocError::TooSlow,
        std::sync::mpsc::RecvTimeoutError::Disconnected => {
            DocError::Unreadable("it's damaged or isn't a document".into())
        }
    })?
}

fn read(name: &str, bytes: &[u8]) -> Result<Extracted, DocError> {
    if is_old_word(name) {
        return Err(DocError::OldWord);
    }
    let kind = kind_of(name).ok_or(DocError::Unsupported)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(DocError::TooLarge);
    }
    let mut out = match kind {
        Kind::Pdf => pdf::extract(bytes)?,
        Kind::Docx => docx::extract(bytes)?,
    };
    out.text = tidy(&out.text);
    let letters = out.text.chars().filter(|c| c.is_alphanumeric()).count();
    if letters < MIN_TEXT_CHARS {
        return Err(DocError::NoText);
    }
    if out.text.len() > MAX_TEXT_BYTES {
        return Err(DocError::TooLong);
    }
    if kind == Kind::Pdf && has_right_to_left(&out.text) {
        out.notes.push(Note::RightToLeft);
    }
    Ok(out)
}

/// Compatibility forms folded (ligatures, Kangxi radicals, full-width letters), control
/// characters other than line breaks and tabs removed, runs of blank lines cut to one.
fn tidy(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.nfkc().collect::<String>().lines() {
        let line: String = line
            .chars()
            .filter(|c| !c.is_control() || *c == '\t')
            .collect();
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

fn has_right_to_left(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c as u32,
            0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
    })
}

#[cfg(test)]
mod tests;
