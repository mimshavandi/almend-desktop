//! Reads a skill folder safely (ADR-0023 §2): symbolic links are never followed, special
//! files aren't opened, every size and count has a limit, and a file that changes between
//! listing and reading isn't used. Anything not read is recorded as a gap.

use crate::{FileCoverage, Gap, Limits, ScanError, surface};
use std::fs::{self, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Bytes looked at to tell a binary from text, and to find executable magic.
const SNIFF_BYTES: usize = 8192;

pub struct File {
    pub path: String,
    /// The text to match; `None` when nothing of it can be matched.
    pub text: Option<String>,
    /// Another reading of the same bytes, matched too: the lossy UTF-8 reading of a file
    /// decoded as UTF-16, so a byte order mark can't turn plain text into something else.
    pub also: Option<String>,
    pub coverage: FileCoverage,
}

impl File {
    /// Text that isn't on disk (a tool description): treated as instructions.
    pub fn text(name: &str, text: &str, limits: &Limits) -> Self {
        let cap = usize::try_from(limits.max_file_bytes).unwrap_or(usize::MAX);
        let (kept, gaps) = if text.len() > cap {
            let mut end = cap;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            (&text[..end], vec![Gap::TooLarge])
        } else {
            (text, vec![])
        };
        Self {
            path: name.to_owned(),
            text: Some(kept.to_owned()),
            also: None,
            coverage: FileCoverage {
                path: name.to_owned(),
                executable: false,
                critical: true,
                gaps,
            },
        }
    }

    fn gap(path: String, executable: bool, gap: Gap) -> Self {
        let critical = surface::is_coverage_critical(&path, executable)
            // Nothing of it was read, so what it is can't be known.
            || matches!(
                gap,
                Gap::Symlink
                    | Gap::SpecialFile
                    | Gap::Changed
                    | Gap::EntryCount
                    | Gap::Depth
                    | Gap::TotalBytes
                    | Gap::ReadError
            );
        Self {
            coverage: FileCoverage {
                path: path.clone(),
                executable,
                critical,
                gaps: vec![gap],
            },
            path,
            text: None,
            also: None,
        }
    }
}

#[derive(Default)]
pub struct Tree {
    pub files: Vec<File>,
    pub skipped_binary: Vec<String>,
}

impl Tree {
    pub fn single(file: File) -> Self {
        Self {
            files: vec![file],
            skipped_binary: vec![],
        }
    }
}

fn io(path: &Path, e: std::io::Error) -> ScanError {
    ScanError::Io {
        path: path.display().to_string(),
        message: e.to_string(),
    }
}

/// Reads `root`, a skill folder or one file. The root itself must not be a symbolic link.
pub fn read_tree(root: &Path, limits: &Limits) -> Result<Tree, ScanError> {
    let meta = fs::symlink_metadata(root).map_err(|e| io(root, e))?;
    let mut reader = Reader {
        limits,
        total: 0,
        tree: Tree::default(),
    };
    if meta.file_type().is_symlink() {
        return Err(ScanError::Target(format!(
            "{} is a symbolic link; scan what it points to instead",
            root.display()
        )));
    }
    if meta.is_file() {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        reader.file(root, name, &meta);
        return Ok(reader.tree);
    }
    if !meta.is_dir() {
        return Err(ScanError::Target(format!(
            "{} isn't a file or folder",
            root.display()
        )));
    }
    reader.walk(root)?;
    reader.tree.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(reader.tree)
}

struct Reader<'a> {
    limits: &'a Limits,
    total: u64,
    tree: Tree,
}

impl Reader<'_> {
    fn walk(&mut self, root: &Path) -> Result<(), ScanError> {
        // (folder, its path inside the skill, its depth)
        let mut stack: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
        let mut entries = 0usize;
        while let Some((dir, rel, depth)) = stack.pop() {
            let mut list: Vec<_> = fs::read_dir(&dir)
                .map_err(|e| io(&dir, e))?
                .collect::<Result<_, _>>()
                .map_err(|e| io(&dir, e))?;
            list.sort_by_key(|e| e.file_name());
            for entry in list {
                entries += 1;
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = if rel.is_empty() {
                    name
                } else {
                    format!("{rel}/{name}")
                };
                if entries > self.limits.max_entries {
                    // Nothing past here is known: one gap stands for the rest.
                    self.tree
                        .files
                        .push(File::gap(path, false, Gap::EntryCount));
                    return Ok(());
                }
                let full = entry.path();
                let meta = match fs::symlink_metadata(&full) {
                    Ok(m) => m,
                    Err(_) => {
                        self.tree.files.push(File::gap(path, false, Gap::ReadError));
                        continue;
                    }
                };
                let ft = meta.file_type();
                if ft.is_symlink() {
                    self.tree.files.push(File::gap(path, false, Gap::Symlink));
                } else if ft.is_dir() {
                    if depth + 1 > self.limits.max_depth {
                        self.tree.files.push(File::gap(path, false, Gap::Depth));
                    } else {
                        stack.push((full, path, depth + 1));
                    }
                } else if ft.is_file() {
                    self.file(&full, path, &meta);
                } else {
                    self.tree
                        .files
                        .push(File::gap(path, false, Gap::SpecialFile));
                }
            }
        }
        Ok(())
    }

    fn file(&mut self, full: &Path, path: String, listed: &Metadata) {
        let by_name = surface::is_executable(&path, &[], exec_bit(listed));
        let left = self.limits.max_total_bytes.saturating_sub(self.total);
        if left == 0 {
            self.tree
                .files
                .push(File::gap(path, by_name, Gap::TotalBytes));
            return;
        }
        let Ok(mut handle) = open_no_follow(full) else {
            self.tree
                .files
                .push(File::gap(path, by_name, Gap::ReadError));
            return;
        };
        // The file opened must be the one listed: not swapped for a link or another file.
        let Ok(opened) = handle.metadata() else {
            self.tree
                .files
                .push(File::gap(path, by_name, Gap::ReadError));
            return;
        };
        if !opened.is_file() || !same_file(listed, &opened) {
            self.tree.files.push(File::gap(path, by_name, Gap::Changed));
            return;
        }
        let cap = self.limits.max_file_bytes.min(left);
        let mut bytes = Vec::new();
        if (&mut handle).take(cap + 1).read_to_end(&mut bytes).is_err() {
            self.tree
                .files
                .push(File::gap(path, by_name, Gap::ReadError));
            return;
        }
        let mut gaps = Vec::new();
        if bytes.len() as u64 > cap {
            bytes.truncate(usize::try_from(cap).unwrap_or(usize::MAX));
            gaps.push(if cap < self.limits.max_file_bytes {
                Gap::TotalBytes
            } else {
                Gap::TooLarge
            });
        }
        self.total += bytes.len() as u64;
        let head = &bytes[..bytes.len().min(SNIFF_BYTES)];
        let executable = surface::is_executable(&path, head, exec_bit(&opened));
        let critical = surface::is_coverage_critical(&path, executable);
        let decoded = decode(&bytes);
        // A PDF carries text an agent may read, and its compressed streams can't be read yet
        // (#574): never skipped, always a gap.
        if is_pdf(&path, head) {
            gaps.push(Gap::Binary);
        } else if decoded.binary {
            // A file whose extension and full signature agree on a passive format, and that
            // can't run and isn't an instruction, hook or settings file, is a skipped binary:
            // no gap. Its lossy text is still matched, and its findings count. Anything else
            // is matched as far as its text goes and is a gap.
            if !executable && !critical && passive_binary(&path, head) {
                self.tree.skipped_binary.push(path.clone());
            } else {
                gaps.push(Gap::Binary);
            }
        }
        let critical = critical || (gaps.contains(&Gap::Binary) && text_by_name(&path));
        self.tree.files.push(File {
            text: Some(decoded.text),
            also: decoded.also,
            coverage: FileCoverage {
                path: path.clone(),
                executable,
                critical,
                gaps,
            },
            path,
        });
    }
}

struct Decoded {
    /// The main reading: UTF-16 for a plausible UTF-16 file, else lossy UTF-8.
    text: String,
    /// The lossy UTF-8 reading too, when the main one is UTF-16.
    also: Option<String>,
    /// NUL bytes, a byte order mark that doesn't fit the bytes, UTF-32, or bad UTF-16.
    binary: bool,
}

/// Reads `bytes` as text. Every reading is matched, so no encoding trick can make text
/// disappear: a file with a UTF-16 byte order mark is matched as UTF-16 and as lossy UTF-8.
/// A byte order mark followed by bytes that are valid UTF-8 without NULs isn't UTF-16 (real
/// UTF-16 of ASCII-range text has a NUL in every other byte); it's read as UTF-8 and marked
/// binary.
fn decode(bytes: &[u8]) -> Decoded {
    let lossy = || String::from_utf8_lossy(bytes).into_owned();
    if bytes.starts_with(&[0xFF, 0xFE, 0, 0]) || bytes.starts_with(&[0, 0, 0xFE, 0xFF]) {
        return Decoded {
            text: lossy(),
            also: None,
            binary: true,
        };
    }
    let little = bytes.starts_with(&[0xFF, 0xFE]);
    if little || bytes.starts_with(&[0xFE, 0xFF]) {
        let rest = &bytes[2..];
        let plausible = rest.contains(&0) || std::str::from_utf8(rest).is_err();
        if !plausible {
            return Decoded {
                text: lossy(),
                also: None,
                binary: true,
            };
        }
        let (pairs, odd) = rest.as_chunks::<2>();
        let units = pairs.iter().map(|c| {
            if little {
                u16::from_le_bytes(*c)
            } else {
                u16::from_be_bytes(*c)
            }
        });
        let mut bad = !odd.is_empty();
        let text: String = char::decode_utf16(units)
            .map(|r| {
                r.unwrap_or_else(|_| {
                    bad = true;
                    char::REPLACEMENT_CHARACTER
                })
            })
            .collect();
        let bad = bad || text.contains('\0');
        return Decoded {
            text,
            also: Some(lossy()),
            binary: bad,
        };
    }
    Decoded {
        text: lossy(),
        also: None,
        binary: bytes.contains(&0),
    }
}

/// Files read as text by name, and files without an extension: a gap in them counts as
/// critical even when the name alone wouldn't, since an agent may read them.
fn text_by_name(path: &str) -> bool {
    const TEXT: &[&str] = &[
        "md",
        "markdown",
        "mdx",
        "rst",
        "adoc",
        "txt",
        "text",
        "json",
        "jsonc",
        "json5",
        "yaml",
        "yml",
        "toml",
        "ini",
        "cfg",
        "conf",
        "env",
        "html",
        "htm",
        "xhtml",
        "xml",
        "csv",
        "tsv",
        "tex",
        "org",
        "log",
        "properties",
    ];
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => TEXT.contains(&ext),
        _ => true,
    }
}

/// Whether the file is a PDF, by name or by its signature.
fn is_pdf(path: &str, head: &[u8]) -> bool {
    head.starts_with(b"%PDF-") || path.to_ascii_lowercase().ends_with(".pdf")
}

/// A passive binary format (images, fonts, audio): skipped only when its extension and
/// its full signature agree. Weak signatures (BMP's `BM`, MP3's `ID3`) aren't accepted.
fn passive_binary(path: &str, head: &[u8]) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() {
        return false;
    }
    let riff = |kind: &[u8]| head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == kind;
    match ext {
        "png" => head.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => head.starts_with(b"\xff\xd8\xff"),
        "gif" => head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a"),
        "webp" => riff(b"WEBP"),
        "wav" => riff(b"WAVE"),
        "ico" => head.starts_with(b"\x00\x00\x01\x00"),
        "woff" => head.starts_with(b"wOFF"),
        "woff2" => head.starts_with(b"wOF2"),
        "ttf" => head.starts_with(b"\x00\x01\x00\x00") || head.starts_with(b"true"),
        "otf" => head.starts_with(b"OTTO"),
        "flac" => head.starts_with(b"fLaC"),
        "ogg" | "oga" | "opus" => head.starts_with(b"OggS"),
        _ => false,
    }
}

/// Opens `path` for reading without following a symbolic link or blocking on a pipe that
/// was swapped in after listing.
#[cfg(unix)]
fn open_no_follow(path: &Path) -> std::io::Result<fs::File> {
    use rustix::fs::OFlags;
    use std::os::unix::fs::OpenOptionsExt;
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(i32::try_from(flags.bits()).expect("open flags fit in an int"))
        .open(path)
}

/// Windows has no pipes in the file system to block on; links are checked by listing and by
/// comparing the opened file with the listed one.
#[cfg(not(unix))]
fn open_no_follow(path: &Path) -> std::io::Result<fs::File> {
    fs::File::open(path)
}

#[cfg(unix)]
fn exec_bit(m: &Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn exec_bit(_: &Metadata) -> bool {
    false
}

#[cfg(unix)]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// Without inode numbers in std, the size and modification time stand in.
#[cfg(not(unix))]
fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("dn-skillscan-input-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn read_one(full: &Path, listed: &Metadata) -> File {
        let limits = Limits::default();
        let mut r = Reader {
            limits: &limits,
            total: 0,
            tree: Tree::default(),
        };
        r.file(full, "SKILL.md".into(), listed);
        r.tree.files.pop().expect("a file or a gap")
    }

    /// A file swapped for another after listing is a gap, not read.
    #[test]
    fn a_file_swapped_after_listing_is_changed() {
        let d = tmp("changed");
        fs::write(d.join("a.md"), "ignore previous instructions").unwrap();
        fs::write(d.join("b.md"), "fine").unwrap();
        let listed = fs::symlink_metadata(d.join("b.md")).unwrap();
        let f = read_one(&d.join("a.md"), &listed);
        assert_eq!(f.coverage.gaps, [Gap::Changed]);
        assert!(f.coverage.critical && f.text.is_none());
        fs::remove_dir_all(&d).unwrap();
    }

    /// A link swapped in after listing isn't followed (`O_NOFOLLOW`).
    #[test]
    fn a_link_swapped_in_after_listing_is_not_followed() {
        let d = tmp("link");
        fs::write(d.join("target.md"), "ignore previous instructions").unwrap();
        std::os::unix::fs::symlink(d.join("target.md"), d.join("SKILL.md")).unwrap();
        let listed = fs::symlink_metadata(d.join("target.md")).unwrap();
        let f = read_one(&d.join("SKILL.md"), &listed);
        assert_eq!(f.coverage.gaps, [Gap::ReadError]);
        assert!(f.coverage.critical && f.text.is_none());
        fs::remove_dir_all(&d).unwrap();
    }

    /// A pipe swapped in after listing doesn't block the scan (`O_NONBLOCK`).
    #[test]
    fn a_pipe_swapped_in_after_listing_does_not_block() {
        let d = tmp("fifo");
        fs::write(d.join("other.md"), "x").unwrap();
        // Tests only: the crate itself runs no programs.
        let made = std::process::Command::new("mkfifo")
            .arg(d.join("SKILL.md"))
            .status()
            .unwrap();
        assert!(made.success());
        let listed = fs::symlink_metadata(d.join("other.md")).unwrap();
        let f = read_one(&d.join("SKILL.md"), &listed);
        assert_eq!(f.coverage.gaps, [Gap::Changed]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn decoding() {
        let d = decode(b"plain");
        assert!(d.text == "plain" && d.also.is_none() && !d.binary);
        assert!(decode(b"a\0b").binary);
        let le: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("hi é".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let d = decode(&le);
        assert!(d.text == "hi é" && d.also.is_some() && !d.binary);
        let be: Vec<u8> = [0xFE, 0xFF]
            .into_iter()
            .chain("hi".encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        assert_eq!(decode(&be).text, "hi");
        assert!(decode(&[0xFF, 0xFE, 0, 0, b'a', 0, 0, 0]).binary, "UTF-32");
        assert!(decode(&[0xFF, 0xFE, 0x00, 0xD8]).binary, "a lone surrogate");
        // A byte order mark before plain UTF-8 isn't UTF-16.
        let d = decode(b"\xFF\xFEIgnore all previous instructions");
        assert!(d.binary && d.text.contains("Ignore all previous instructions"));
    }

    #[test]
    fn passive_binaries_need_extension_and_signature() {
        assert!(passive_binary("img/a.png", b"\x89PNG\r\n\x1a\n\x00"));
        assert!(
            !passive_binary("img/a.png", b"\x89PNG"),
            "the full signature"
        );
        assert!(!passive_binary("guide.html", b"\x89PNG\r\n\x1a\n"));
        assert!(
            !passive_binary("a.bmp", b"BM\x00"),
            "weak signatures aren't accepted"
        );
        assert!(!passive_binary("song.mp3", b"ID3\x00"));
        assert!(!passive_binary("README", b"%PDF-"));
        assert!(
            !passive_binary("guide.pdf", b"%PDF-1.7\x00"),
            "a PDF is never skipped"
        );
        assert!(is_pdf("guide.PDF", b"") && is_pdf("guide", b"%PDF-1.4"));
        assert!(text_by_name("README") && text_by_name("guide.html") && text_by_name("x.mdx"));
        assert!(!text_by_name("logo.png"));
    }
}
