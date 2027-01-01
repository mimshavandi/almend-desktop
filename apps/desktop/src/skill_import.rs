//! Settings › Skills › Add skill › Import a skill folder.
//!
//! The person picks a folder in the system picker; the app, not the page, holds the pick, so
//! the page can't make it copy a path of its own choosing. The folder is checked, copied to a
//! staging folder next to the skills folder, **checked again as a skill** (the same format
//! check and skill scanner `Library::reload` uses, ADR-0023), and only then renamed into
//! place. A skill the scanner blocks is never put in the skills folder, and a skill it
//! replaces is kept. There is no other way in. Files are copied as they are, so a script in the folder comes across too; the loader and scanner decide whether the skill loads.
//!
//! The copy refuses what a person wouldn't expect a skill folder to hold: links of any kind
//! (they could point at files outside the folder), device files and the like, names Windows
//! reserves, and folders past the scanner's own limits. Each file is opened and compared
//! with what was recorded when the folder was checked.

use serde::Serialize;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use dn_skillscan::Limits;

/// The most files an imported skill may hold, and the most bytes in all of them (the
/// scanner's own limits are looser; a skill is a short set of instructions).
pub const MAX_FILES: usize = 50;
pub const MAX_BYTES: u64 = 1024 * 1024;

/// A file of the skill, as the review lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReviewFile {
    pub path: String,
    pub bytes: u64,
}

/// What the person reads before anything is saved: the skill as its files say it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Review {
    pub name: String,
    pub description: String,
    /// The tool patterns the skill may use (it can only narrow, never widen).
    pub tools: Vec<crate::tool_labels::SkillTool>,
    /// SKILL.md first, then the rest by path.
    pub files: Vec<ReviewFile>,
    /// The SKILL.md text after its header: what the assistant would be told.
    pub instructions: String,
    /// The person already has a skill of this name.
    pub exists: bool,
}

/// A file that would run, which a skill never holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProgramFile {
    pub path: String,
    /// `"script"` or `"program"`.
    pub what: &'static str,
}

/// Why a skill can't be imported, in the cases the screen words each its own way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refusal {
    /// Not a skill the app can read: the folder, the name or the SKILL.md header.
    BadFormat { message: String },
    /// Scripts or programs.
    Programs { files: Vec<ProgramFile> },
    /// A file that isn't text.
    NotText { path: String },
    TooLarge {
        files: usize,
        bytes: u64,
        max_files: usize,
        max_bytes: u64,
    },
    /// A built-in skill or guide has this name.
    BuiltinName { name: String },
}

impl Refusal {
    /// The reason in a sentence (the screen words it itself for each kind).
    pub fn message(&self) -> String {
        match self {
            Refusal::BadFormat { message } => message.clone(),
            Refusal::Programs { files } => format!(
                "This skill contains scripts or programs ({}). Skills are instructions only.",
                files
                    .iter()
                    .map(|f| f.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Refusal::NotText { path } => {
                format!("\"{path}\" isn't a text file. A skill holds text only.")
            }
            Refusal::TooLarge {
                files,
                bytes,
                max_files,
                max_bytes,
            } => format!(
                "This skill has {files} files and {bytes} bytes. The most is {max_files} files and {max_bytes} bytes."
            ),
            Refusal::BuiltinName { name } => {
                format!("A built-in skill is already called \"{name}\".")
            }
        }
    }
}

const SCRIPT_EXT: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "ksh",
    "csh",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "vbs",
    "vbe",
    "wsf",
    "py",
    "pyw",
    "js",
    "mjs",
    "cjs",
    "ts",
    "rb",
    "pl",
    "pm",
    "php",
    "lua",
    "applescript",
    "scpt",
    "command",
];
const PROGRAM_EXT: &[&str] = &[
    "exe", "dll", "so", "dylib", "bin", "com", "msi", "scr", "app", "dmg", "pkg", "jar", "class",
    "wasm", "o", "a", "apk", "deb", "rpm",
];

enum Kind {
    Text,
    Script,
    Program,
    NotText,
}

/// What a file is, from its name and its bytes: an extension that runs, a `#!` line, an
/// executable's signature (ELF, Windows PE, Mach-O), then whether it is text at all.
fn classify(rel: &Path, head: &[u8]) -> Kind {
    let ext = rel
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if SCRIPT_EXT.contains(&ext.as_str()) || head.starts_with(b"#!") {
        return Kind::Script;
    }
    let sig = |s: &[u8]| head.starts_with(s);
    if PROGRAM_EXT.contains(&ext.as_str())
        || sig(&[0x7f, b'E', b'L', b'F'])
        || sig(b"MZ")
        || [
            [0xca, 0xfe, 0xba, 0xbe],
            [0xfe, 0xed, 0xfa, 0xce],
            [0xfe, 0xed, 0xfa, 0xcf],
            [0xce, 0xfa, 0xed, 0xfe],
            [0xcf, 0xfa, 0xed, 0xfe],
        ]
        .iter()
        .any(|m| sig(m))
    {
        return Kind::Program;
    }
    let text = !head.contains(&0) && std::str::from_utf8(head).is_ok();
    if text { Kind::Text } else { Kind::NotText }
}

/// Refuses a skill that holds a script, a program or a file that isn't text. `files` are the
/// path inside the skill and where to read it.
fn check_kinds(files: &[(PathBuf, PathBuf)]) -> Result<(), Refusal> {
    let mut programs = Vec::new();
    let mut not_text = None;
    for (rel, from) in files {
        // The whole file: the size limit has been checked before this, so at most 1 MB in all.
        let mut head = Vec::new();
        open_plain(from)
            .and_then(|f| Read::take(f, MAX_BYTES + 1).read_to_end(&mut head))
            .map_err(|_| Refusal::BadFormat {
                message: unreadable(),
            })?;
        let shown = rel.display().to_string().replace('\\', "/");
        match classify(rel, &head) {
            Kind::Text => {}
            Kind::Script => programs.push(ProgramFile {
                path: shown,
                what: "script",
            }),
            Kind::Program => programs.push(ProgramFile {
                path: shown,
                what: "program",
            }),
            Kind::NotText => {
                not_text.get_or_insert(shown);
            }
        }
    }
    if !programs.is_empty() {
        return Err(Refusal::Programs { files: programs });
    }
    match not_text {
        Some(path) => Err(Refusal::NotText { path }),
        None => Ok(()),
    }
}

/// The count and size limits of an imported skill.
fn check_size(i: &Inspected) -> Result<(), Refusal> {
    let bytes: u64 = i.files.iter().map(|f| f.len).sum();
    if i.files.len() > MAX_FILES || bytes > MAX_BYTES {
        return Err(Refusal::TooLarge {
            files: i.files.len(),
            bytes,
            max_files: MAX_FILES,
            max_bytes: MAX_BYTES,
        });
    }
    Ok(())
}

fn limits_and_kinds(i: &Inspected) -> Result<(), Refusal> {
    check_size(i)?;
    let files: Vec<(PathBuf, PathBuf)> = i
        .files
        .iter()
        .map(|f| (f.rel.clone(), f.from.clone()))
        .collect();
    check_kinds(&files)
}

/// Names Windows keeps for devices, with or without an extension, in any case.
fn reserved(n: &str) -> bool {
    // Windows drops a trailing dot or space, so such a name can't be created as written.
    if n.ends_with('.') || n.ends_with(' ') || n.contains([':', '*', '?', '<', '>', '|', '"']) {
        return true;
    }
    let stem = n.split('.').next().unwrap_or(n).to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|d| matches!(d.as_bytes(), [b'1'..=b'9']))
        })
}

/// A folder name a skill can have: what the skill format allows for `name`, which the folder
/// name must match.
fn valid_folder_name(n: &str) -> bool {
    !reserved(n)
        && !n.is_empty()
        && n.len() <= 64
        && !n.starts_with('-')
        && !n.ends_with('-')
        && !n.contains("--")
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn within(a: &Path, b: &Path) -> bool {
    a == b || a.starts_with(b)
}

/// Which file on which volume, where the platform tells us without extra crates.
fn identity(m: &fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        None
    }
}

/// How many names the file has; more than one is a hard link.
fn nlink(m: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        m.nlink()
    }
    #[cfg(not(unix))]
    {
        let _ = m;
        1
    }
}

struct FileEntry {
    from: PathBuf,
    rel: PathBuf,
    /// Size and identity when the folder was checked.
    len: u64,
    id: Option<(u64, u64)>,
}

struct Inspected {
    name: String,
    files: Vec<FileEntry>,
    dirs: Vec<PathBuf>,
}

fn unreadable() -> String {
    "Couldn't read a file or folder inside the skill.".into()
}

/// Checks a picked folder without writing anything: it is a folder with a `SKILL.md`, a name
/// a skill can have, no links, special files or reserved names, and within the scanner's
/// limits. Records each file's size and identity for the copy.
fn inspect(src: &Path, user_dir: &Path) -> Result<Inspected, String> {
    let meta = fs::symlink_metadata(src).map_err(|_| "Couldn't read that folder.".to_string())?;
    if !meta.is_dir() {
        return Err("Choose a folder, not a file or a link.".into());
    }
    let src = fs::canonicalize(src).map_err(|_| "Couldn't read that folder.".to_string())?;
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| valid_folder_name(n))
        .ok_or_else(|| {
            "A skill's folder name uses lowercase letters, numbers and single hyphens, for example \"meeting-notes\". Rename the folder and try again.".to_string()
        })?
        .to_owned();
    if let Ok(dest_dir) = fs::canonicalize(user_dir)
        && (within(&dest_dir, &src) || within(&src, &dest_dir))
    {
        return Err(
            "That folder is, or contains, your skills folder. Choose the skill's own folder."
                .into(),
        );
    }
    match fs::symlink_metadata(src.join("SKILL.md")) {
        Ok(m) if m.is_file() => {}
        _ => return Err("That folder has no SKILL.md file, so it isn't a skill.".into()),
    }
    let limits = Limits::default();
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    let mut stack = vec![(src.clone(), PathBuf::new(), 0usize)];
    let (mut entries, mut bytes) = (0usize, 0u64);
    while let Some((abs, rel, depth)) = stack.pop() {
        for e in fs::read_dir(&abs).map_err(|_| unreadable())? {
            let e = e.map_err(|_| unreadable())?;
            let (abs_e, rel_e) = (e.path(), rel.join(e.file_name()));
            entries += 1;
            if entries > limits.max_entries {
                return Err(format!(
                    "That folder has more than {} files and folders, which is too many for a skill.",
                    limits.max_entries
                ));
            }
            let m = fs::symlink_metadata(&abs_e).map_err(|_| unreadable())?;
            let shown = rel_e.display();
            if e.file_name().to_str().is_none_or(reserved) {
                return Err(format!(
                    "\"{shown}\" has a name that can't be used on every system (a device name, a character like : * ? < > | \", or a trailing dot or space). Rename it and try again."
                ));
            }
            if m.is_dir() {
                if depth + 1 > limits.max_depth {
                    return Err("That folder nests deeper than a skill can.".into());
                }
                dirs.push(rel_e.clone());
                stack.push((abs_e, rel_e, depth + 1));
            } else if m.is_file() {
                if nlink(&m) > 1 {
                    return Err(format!(
                        "\"{shown}\" is a hard link (the same file under another name). A skill folder can only hold plain files and folders."
                    ));
                }
                bytes += m.len();
                if bytes > limits.max_total_bytes {
                    return Err(format!(
                        "That folder is larger than {} MB, which is too big for a skill.",
                        limits.max_total_bytes / (1024 * 1024)
                    ));
                }
                files.push(FileEntry {
                    from: abs_e,
                    rel: rel_e,
                    len: m.len(),
                    id: identity(&m),
                });
            } else {
                return Err(format!(
                    "\"{shown}\" is a link or a special file. A skill folder can only hold plain files and folders."
                ));
            }
        }
    }
    dirs.sort();
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(Inspected { name, files, dirs })
}

/// Everything the person reads before saving, and the refusals, without writing anything: the
/// folder checks of `inspect`, the size and file-kind limits, the SKILL.md header and the
/// built-in names. `is_builtin` says whether a built-in skill or guide has the name.
pub fn review(
    src: &Path,
    user_dir: &Path,
    is_builtin: impl Fn(&str) -> bool,
) -> Result<Review, Refusal> {
    let inspected = inspect(src, user_dir).map_err(|message| Refusal::BadFormat { message })?;
    limits_and_kinds(&inspected)?;
    let name = inspected.name.clone();
    let skill_md = inspected
        .files
        .iter()
        .find(|f| f.rel == Path::new("SKILL.md"))
        .ok_or_else(|| Refusal::BadFormat {
            message: "That folder has no SKILL.md file, so it isn't a skill.".into(),
        })?;
    let text = read_text(&skill_md.from, dn_agent::chat_skill::MAX_FILE_BYTES)?;
    let skill = dn_agent::chat_skill::parse(&skill_md.from, &text, Some(&name)).map_err(|e| {
        Refusal::BadFormat {
            message: e
                .problems
                .iter()
                .map(|p| match p.path.trim_start_matches('/') {
                    "" => p.message.clone(),
                    field => format!("{field}: {}", p.message),
                })
                .collect::<Vec<_>>()
                .join("; "),
        }
    })?;
    if is_builtin(&skill.name) {
        return Err(Refusal::BuiltinName { name: skill.name });
    }
    let mut files: Vec<ReviewFile> = inspected
        .files
        .iter()
        .map(|f| ReviewFile {
            path: f.rel.display().to_string().replace('\\', "/"),
            bytes: f.len,
        })
        .collect();
    files.sort_by(|a, b| {
        (a.path != "SKILL.md")
            .cmp(&(b.path != "SKILL.md"))
            .then_with(|| a.path.cmp(&b.path))
    });
    let exists = fs::symlink_metadata(user_dir.join(&name)).is_ok();
    Ok(Review {
        name,
        description: skill.description,
        tools: crate::tool_labels::skill_tools(&skill.allowed_tools),
        files,
        instructions: skill.instructions,
        exists,
    })
}

/// A text file read whole, up to `max` bytes (a longer one is a bad format, not truncated).
fn read_text(path: &Path, max: u64) -> Result<String, Refusal> {
    let bad = |message: String| Refusal::BadFormat { message };
    let mut buf = Vec::new();
    open_plain(path)
        .and_then(|f| Read::take(f, max + 1).read_to_end(&mut buf))
        .map_err(|_| bad(unreadable()))?;
    if buf.len() as u64 > max {
        return Err(bad(format!("SKILL.md is longer than {max} bytes.")));
    }
    String::from_utf8(buf).map_err(|_| bad("SKILL.md isn't text.".into()))
}

/// Why an import didn't happen.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// A skill of that name is already there and the person hasn't agreed to replace it.
    Exists(String),
    /// The copy wouldn't load as a skill (format or scanner). Nothing was changed.
    Blocked(String),
    Other(String),
}

const STAGING_PREFIXES: [&str; 2] = [".skills-import-", ".skills-replaced-"];

fn staging(user_dir: &Path, replaced: bool) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let prefix = STAGING_PREFIXES[usize::from(replaced)];
    user_dir.with_file_name(format!("{prefix}{}-{nanos}", std::process::id()))
}

/// Cleans up what an import that was cut short left next to the skills folder (hidden folders
/// this module made). At start. A half-done import is deleted. A skill that was being replaced
/// is put back if its place is empty (the app died between the two renames, so the old copy
/// is the only one); a copy that can't be put back is kept and reported, never deleted.
pub fn sweep_stale(user_dir: &Path) {
    let Some(parent) = user_dir.parent() else {
        return;
    };
    let Ok(rd) = fs::read_dir(parent) else { return };
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if !STAGING_PREFIXES.iter().any(|p| name.starts_with(p))
            || !e.file_type().is_ok_and(|t| t.is_dir())
        {
            continue;
        }
        if name.starts_with(STAGING_PREFIXES[1]) && !restore_replaced(&e.path(), user_dir) {
            continue;
        }
        let _ = fs::remove_dir_all(e.path());
    }
}

/// Puts the skill kept in a `.skills-replaced-*` folder back if nothing is at its place.
/// False when it should have been put back and wasn't (the folder must stay).
fn restore_replaced(folder: &Path, user_dir: &Path) -> bool {
    let Ok(rd) = fs::read_dir(folder) else {
        return false;
    };
    let mut all = true;
    for e in rd.flatten() {
        let dest = user_dir.join(e.file_name());
        if fs::symlink_metadata(&dest).is_ok() {
            continue; // the new copy is in place; the old one can go
        }
        if let Err(err) = fs::create_dir_all(user_dir).and_then(|()| fs::rename(e.path(), &dest)) {
            tracing::warn!(
                "skill import: couldn't put back {:?}: {err}; it is kept in {}",
                e.file_name(),
                folder.display()
            );
            all = false;
        }
    }
    all
}

fn io_msg(what: &str, e: io::Error) -> Refused {
    tracing::warn!("skill import: {what}: {e}");
    Refused::Other(format!("Couldn't {what}."))
}

fn changed() -> Refused {
    Refused::Other("A file in the folder changed while it was being copied. Try again.".into())
}

/// Opens a file for reading without waiting on it: a FIFO swapped in after the check opens at
/// once and is then refused for not being a plain file, instead of hanging the copy.
fn open_plain(path: &Path) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(0x800); // O_NONBLOCK
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd"
    ))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(0x4); // O_NONBLOCK
    }
    o.open(path)
}

fn copy_into(stage_skill: &Path, i: &Inspected) -> Result<(), Refused> {
    fs::create_dir_all(stage_skill).map_err(|e| io_msg("copy the folder", e))?;
    for d in &i.dirs {
        fs::create_dir(stage_skill.join(d)).map_err(|e| io_msg("copy the folder", e))?;
    }
    for f in &i.files {
        // The folder was checked a moment ago. What is opened now must be the file that was
        // checked (same size and, where the platform says, the same file and volume), a plain
        // file, and no longer than it was: a parent folder swapped for a link, a file swapped
        // or grown since then is refused.
        let mut input = open_plain(&f.from).map_err(|e| io_msg("read a file in the folder", e))?;
        let opened = input
            .metadata()
            .map_err(|e| io_msg("read a file in the folder", e))?;
        if !opened.is_file()
            || opened.len() != f.len
            || (f.id.is_some() && identity(&opened) != f.id)
        {
            return Err(changed());
        }
        // `create_new` and a plain copy: no permissions come across, so a skill's files are
        // never executable because the source's were.
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(stage_skill.join(&f.rel))
            .map_err(|e| io_msg("copy the folder", e))?;
        let copied = io::copy(&mut Read::take(&mut input, f.len + 1), &mut out)
            .map_err(|e| io_msg("copy the folder", e))?;
        if copied != f.len {
            return Err(changed());
        }
    }
    Ok(())
}

/// Copies the folder to `user_dir/<name>` once `check` (the loader and scanner) accepts the
/// copy. The caller reloads the library afterwards.
pub fn import(
    src: &Path,
    user_dir: &Path,
    replace: bool,
    check: impl Fn(&Path) -> Result<(), String>,
) -> Result<String, Refused> {
    let inspected = inspect(src, user_dir).map_err(Refused::Other)?;
    limits_and_kinds(&inspected).map_err(|r| Refused::Other(r.message()))?;
    let name = inspected.name.clone();
    let dest = user_dir.join(&name);
    let exists = fs::symlink_metadata(&dest).is_ok();
    if exists && !replace {
        return Err(Refused::Exists(name));
    }
    fs::create_dir_all(user_dir).map_err(|e| io_msg("create the skills folder", e))?;
    // The staged skill sits in a folder of its own name inside the staging folder, so the
    // check sees it as it will be named.
    let stage = staging(user_dir, false);
    let staged = stage.join(&name);
    // What was copied is read again for its kind: the check above was on the source.
    let copied_kinds = |staged: &Path| {
        let files: Vec<(PathBuf, PathBuf)> = inspected
            .files
            .iter()
            .map(|f| (f.rel.clone(), staged.join(&f.rel)))
            .collect();
        check_kinds(&files).map_err(|r| Refused::Other(r.message()))
    };
    let ready = copy_into(&staged, &inspected)
        .and_then(|()| copied_kinds(&staged))
        .and_then(|()| check(&staged).map_err(Refused::Blocked));
    if let Err(e) = ready {
        let _ = fs::remove_dir_all(&stage);
        return Err(e);
    }
    let old = if exists {
        // The old skill goes into a folder of its own, under its own name, so a sweep after a
        // crash knows where to put it back.
        let old = staging(user_dir, true);
        if let Err(e) = fs::create_dir_all(&old).and_then(|()| fs::rename(&dest, old.join(&name))) {
            let _ = fs::remove_dir_all(&stage);
            let _ = fs::remove_dir(&old);
            return Err(io_msg("replace the skill", e));
        }
        Some(old)
    } else {
        None
    };
    if let Err(e) = fs::rename(&staged, &dest) {
        let _ = fs::remove_dir_all(&stage);
        if let Some(old) = &old {
            if let Err(r) = fs::rename(old.join(&name), &dest) {
                tracing::warn!("skill import: couldn't restore {name}: {r}");
                return Err(Refused::Other(format!(
                    "Couldn't put the new skill in place, and couldn't put the old \"{name}\" back. If it is missing from your skills folder, its old copy is in a hidden folder next to it whose name starts with .skills-replaced-; it is put back when Almend next starts."
                )));
            }
            let _ = fs::remove_dir(old);
        }
        return Err(io_msg("put the skill in place", e));
    }
    let _ = fs::remove_dir_all(&stage);
    if let Some(old) = old {
        let _ = fs::remove_dir_all(old);
    }
    Ok(name)
}

/// A zip bigger than this is not a skill (a skill's files are limited to `MAX_BYTES`).
const MAX_ZIP_BYTES: u64 = 4 * 1024 * 1024;
/// The longest entry list read, directories included.
const MAX_ZIP_ENTRIES: usize = 500;
/// More than this many times smaller on disk than in memory is a zip bomb, once it is also
/// longer than `RATIO_FLOOR`.
const MAX_RATIO: u64 = 100;
const RATIO_FLOOR: u64 = 64 * 1024;
const PICK_STAGING: &str = ".skills-import-pick-";

fn bad(message: impl Into<String>) -> Refusal {
    Refusal::BadFormat {
        message: message.into(),
    }
}

fn io_bad(what: &str, e: io::Error) -> Refusal {
    tracing::warn!("skill import: {what}: {e}");
    bad(format!("Couldn't {what}."))
}

/// A new holder for a pick, next to the skills folder, where `sweep_stale` finds it.
fn pick_holder(user_dir: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    user_dir.with_file_name(format!("{PICK_STAGING}{}-{nanos}", std::process::id()))
}

/// Removes the holder a pick was put in (`extract_zip` and `stage_folder` make them), if this
/// path is one: `<data>/.skills-import-pick-*/<name>`, in the same folder as the skills
/// folder. Any other path, whatever its parent is called, is left alone.
pub fn discard_extracted(path: &Path, user_dir: &Path) {
    let Some(holder) = path.parent() else { return };
    let named = holder
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(PICK_STAGING));
    if named && holder.parent().is_some() && holder.parent() == user_dir.parent() {
        let _ = fs::remove_dir_all(holder);
    }
}

/// Copies a folder the person chose into a holder of the app's own, with the same checks as
/// the review (links, special files, names, size, kinds), and returns the copy. The review
/// and Add skill then both work on this copy, so what is added is exactly what was read and
/// nothing in the original folder can change in between.
pub fn stage_folder(src: &Path, user_dir: &Path) -> Result<PathBuf, Refusal> {
    let inspected = inspect(src, user_dir).map_err(|message| Refusal::BadFormat { message })?;
    limits_and_kinds(&inspected)?;
    let holder = pick_holder(user_dir);
    let root = holder.join(&inspected.name);
    if let Err(e) = copy_into(&root, &inspected) {
        let _ = fs::remove_dir_all(&holder);
        return Err(bad(match e {
            Refused::Exists(m) | Refused::Blocked(m) | Refused::Other(m) => m,
        }));
    }
    Ok(root)
}

/// Reads a skill's .zip into a folder next to the skills folder and returns that folder
/// (named as the skill), for `review` and `import` to check as any picked folder. Entries are
/// read one at a time and checked as they are read: the path stays inside the folder
/// (no `..`, drive or absolute path), no links or special entries, nothing encrypted, no more
/// than `MAX_FILES` files and `MAX_BYTES` bytes counted as they are decompressed, and a
/// bomb-sized ratio is refused. Finder's `__MACOSX` folder and `.DS_Store` files, which every
/// Mac zip carries, are left out; nothing else is. `SKILL.md` sits at the top of the zip or in
/// the one folder that holds everything. On any refusal nothing is left behind.
pub fn extract_zip(zip: &Path, user_dir: &Path) -> Result<PathBuf, Refusal> {
    let file = open_plain(zip).map_err(|_| bad("Couldn't read that file."))?;
    let meta = file
        .metadata()
        .map_err(|_| bad("Couldn't read that file."))?;
    if !meta.is_file() {
        return Err(bad("Choose a .zip file."));
    }
    if meta.len() > MAX_ZIP_BYTES {
        return Err(bad(format!(
            "That file is {} MB. A skill is a short set of text files, far smaller than that.",
            meta.len() / (1024 * 1024)
        )));
    }
    let mut archive =
        zip::ZipArchive::new(file).map_err(|_| bad("That isn't a .zip file Almend can read."))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(bad(format!(
            "That zip has more than {MAX_ZIP_ENTRIES} entries, which is too many for a skill."
        )));
    }
    // The list first, without reading any file: names, kinds and declared sizes.
    struct Entry {
        index: usize,
        rel: PathBuf,
        dir: bool,
    }
    let mut entries: Vec<Entry> = Vec::new();
    let (mut files, mut declared) = (0usize, 0u64);
    for index in 0..archive.len() {
        let e = archive
            .by_index_raw(index)
            .map_err(|_| bad("That zip is damaged."))?;
        let raw = e
            .name()
            .map_err(|_| bad("A name in that zip isn't readable text."))?
            .into_owned();
        if raw.starts_with("__MACOSX/") || raw == "__MACOSX" || raw.ends_with(".DS_Store") {
            continue;
        }
        if e.encrypted() {
            return Err(bad(format!("\"{raw}\" is password-protected.")));
        }
        if e.is_symlink()
            || e.unix_mode()
                .is_some_and(|m| !matches!(m & 0o170000, 0 | 0o100000 | 0o040000))
        {
            return Err(bad(format!(
                "\"{raw}\" is a link or a special file. A skill can only hold plain files and folders."
            )));
        }
        // A backslash is a folder separator on Windows (`..\x` would leave the folder there), and a
        // leading slash is an absolute path; neither is a name inside the skill.
        let rel = e
            .enclosed_name()
            .filter(|_| !raw.contains('\\') && !raw.starts_with('/'))
            .ok_or_else(|| {
                bad(format!(
                    "\"{raw}\" points outside the skill's folder. Almend won't unpack it."
                ))
            })?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        // The name as written, not as `enclosed_name` cleaned it: `C:/x` must not become `x`.
        if raw.split('/').filter(|c| !c.is_empty()).any(reserved) {
            return Err(bad(format!(
                "\"{raw}\" has a name that can't be used on every system (a device name, a character like : * ? < > | \", or a trailing dot or space). Rename it and try again."
            )));
        }
        let dir = e.is_dir();
        if !dir {
            files += 1;
            declared = declared.saturating_add(e.size());
            if e.size() > RATIO_FLOOR && e.size() / e.compressed_size().max(1) > MAX_RATIO {
                return Err(bad(format!(
                    "\"{raw}\" is packed far smaller than it really is, which is how a zip bomb looks."
                )));
            }
        }
        entries.push(Entry { index, rel, dir });
    }
    if files > MAX_FILES || declared > MAX_BYTES {
        return Err(Refusal::TooLarge {
            files,
            bytes: declared,
            max_files: MAX_FILES,
            max_bytes: MAX_BYTES,
        });
    }
    // Two names that differ only in case would be one file on a Mac or on Windows.
    let mut seen = std::collections::HashSet::new();
    for e in &entries {
        if !seen.insert(e.rel.to_string_lossy().to_lowercase()) {
            return Err(bad(format!(
                "That zip has two entries called \"{}\".",
                e.rel.display()
            )));
        }
    }
    // Where the skill's own files start: SKILL.md at the top, or in the one folder.
    let top_files: Vec<&Entry> = entries.iter().filter(|e| !e.dir).collect();
    let prefix: PathBuf = if top_files.iter().any(|e| e.rel == Path::new("SKILL.md")) {
        PathBuf::new()
    } else {
        let firsts: std::collections::BTreeSet<_> = entries
            .iter()
            .filter_map(|e| e.rel.components().next())
            .collect();
        match firsts.iter().collect::<Vec<_>>().as_slice() {
            [one]
                if top_files
                    .iter()
                    .any(|e| e.rel == Path::new(one.as_os_str()).join("SKILL.md")) =>
            {
                PathBuf::from(one.as_os_str())
            }
            _ => {
                return Err(bad(
                    "That zip has no SKILL.md at its top (or in the one folder that holds everything), so it isn't a skill.",
                ));
            }
        }
    };
    let skill_md = prefix.join("SKILL.md");
    let name = {
        let entry = entries
            .iter()
            .find(|e| !e.dir && e.rel == skill_md)
            .expect("checked above");
        let mut text = String::new();
        let mut z = archive
            .by_index(entry.index)
            .map_err(|_| bad("That zip is damaged."))?;
        Read::take(&mut z, dn_agent::chat_skill::MAX_FILE_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|_| bad("SKILL.md isn't text."))?;
        let skill =
            dn_agent::chat_skill::parse(Path::new("SKILL.md"), &text, None).map_err(|e| {
                bad(e
                    .problems
                    .iter()
                    .map(|p| p.message.clone())
                    .collect::<Vec<_>>()
                    .join("; "))
            })?;
        skill.name
    };
    if !valid_folder_name(&name) {
        return Err(bad(
            "The skill's name uses lowercase letters, numbers and single hyphens, for example \"meeting-notes\".",
        ));
    }
    let holder = pick_holder(user_dir);
    let root = holder.join(&name);
    let result = (|| -> Result<(), Refusal> {
        fs::create_dir_all(&root).map_err(|e| io_bad("unpack the zip", e))?;
        let mut total = 0u64;
        for e in &entries {
            let Ok(inside) = e.rel.strip_prefix(&prefix) else {
                return Err(bad(format!(
                    "\"{}\" is outside the skill's folder. Put everything for the skill in one folder.",
                    e.rel.display()
                )));
            };
            if inside.as_os_str().is_empty() {
                continue;
            }
            let to = root.join(inside);
            if e.dir {
                fs::create_dir_all(&to).map_err(|e| io_bad("unpack the zip", e))?;
                continue;
            }
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(|e| io_bad("unpack the zip", e))?;
            }
            let mut z = archive
                .by_index(e.index)
                .map_err(|_| bad("That zip is damaged."))?;
            // Counted as it is decompressed: what the list declared is only a claim.
            let room = (MAX_BYTES + 1).saturating_sub(total);
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&to)
                .map_err(|e| io_bad("unpack the zip", e))?;
            let n = io::copy(&mut Read::take(&mut z, room), &mut out)
                .map_err(|_| bad("That zip is damaged."))?;
            total += n;
            if total > MAX_BYTES {
                return Err(Refusal::TooLarge {
                    files,
                    bytes: total,
                    max_files: MAX_FILES,
                    max_bytes: MAX_BYTES,
                });
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(root),
        Err(e) => {
            let _ = fs::remove_dir_all(&holder);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("dn-skill-import-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Tmp(fs::canonicalize(&p).unwrap())
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn skill(root: &Path, name: &str) -> PathBuf {
        let d = root.join(name);
        fs::create_dir_all(d.join("notes")).unwrap();
        fs::write(
            d.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Test.\nallowed-tools: []\n---\nBe brief.\n"),
        )
        .unwrap();
        fs::write(d.join("notes/extra.md"), "more").unwrap();
        d
    }

    fn user_dir(t: &Tmp) -> PathBuf {
        t.0.join("data/skills")
    }

    /// `review` as the older tests read it: the name and whether it exists, or the reason.
    fn pick(src: &Path, user: &Path) -> Result<Review, String> {
        review(src, user, |_| false).map_err(|r| r.message())
    }

    fn accept(_: &Path) -> Result<(), String> {
        Ok(())
    }

    fn hidden_leftovers(t: &Tmp) -> Vec<String> {
        fs::read_dir(t.0.join("data"))
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n != "skills")
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The library as it is now: the bundled skills and what is in `user`.
    fn library(user: &Path) -> crate::skills::Library {
        let bundled = crate::agent::skills_dir(None).expect("repo skills/");
        crate::skills::Library::load(Some(&bundled), Some(user.to_path_buf()))
    }

    #[test]
    fn a_skill_folder_is_copied_with_its_files_and_loads() {
        let t = Tmp::new("ok");
        let src = skill(&t.0.join("elsewhere"), "meeting-notes");
        let user = user_dir(&t);
        let lib = library(&user);
        let r = pick(&src, &user).unwrap();
        assert_eq!((r.name.as_str(), r.exists), ("meeting-notes", false));
        assert_eq!(r.description, "Test.");
        assert!(r.tools.is_empty());
        // SKILL.md first, then the rest by path, each with its size.
        assert_eq!(
            r.files,
            vec![
                ReviewFile {
                    path: "SKILL.md".into(),
                    bytes: fs::metadata(src.join("SKILL.md")).unwrap().len()
                },
                ReviewFile {
                    path: "notes/extra.md".into(),
                    bytes: 4
                },
            ]
        );
        assert_eq!(r.instructions.trim(), "Be brief.");
        assert_eq!(
            import(&src, &user, false, |p| crate::skills::check_staged(&lib, p)),
            Ok("meeting-notes".into())
        );
        assert_eq!(
            fs::read_to_string(user.join("meeting-notes/notes/extra.md")).unwrap(),
            "more"
        );
        let lib = crate::skills::Library::load(None, Some(user.clone()));
        assert!(lib.list().iter().any(|s| s.name == "meeting-notes"));
        assert!(
            hidden_leftovers(&t).is_empty(),
            "{:?}",
            hidden_leftovers(&t)
        );
    }

    #[test]
    fn the_same_name_asks_first_and_replacing_swaps_the_files() {
        let t = Tmp::new("replace");
        let src = skill(&t.0.join("elsewhere"), "haiku");
        let user = user_dir(&t);
        import(&src, &user, false, accept).unwrap();
        assert!(pick(&src, &user).unwrap().exists);
        assert_eq!(
            import(&src, &user, false, accept),
            Err(Refused::Exists("haiku".into()))
        );
        fs::remove_file(src.join("notes/extra.md")).unwrap();
        fs::write(src.join("added.md"), "newer").unwrap();
        import(&src, &user, true, accept).unwrap();
        assert!(user.join("haiku/added.md").is_file());
        assert!(!user.join("haiku/notes/extra.md").exists());
        assert!(hidden_leftovers(&t).is_empty());
    }

    #[test]
    fn a_copy_the_scanner_blocks_is_not_put_in_place_and_the_old_skill_stays() {
        let t = Tmp::new("blocked");
        let user = user_dir(&t);
        let lib = library(&user);
        let src = skill(&t.0.join("in"), "keeper");
        import(&src, &user, false, |p| crate::skills::check_staged(&lib, p)).unwrap();
        // A file over the scanner's per-file limit can't be read in full, so the skill is blocked.
        let big = vec![b'a'; Limits::default().max_file_bytes as usize + 1];
        fs::write(src.join("notes/huge.md"), big).unwrap();
        let err = import(&src, &user, true, |p| crate::skills::check_staged(&lib, p)).unwrap_err();
        assert!(
            matches!(&err, Refused::Blocked(m) if m.contains("scanner")),
            "{err:?}"
        );
        assert!(
            user.join("keeper/notes/extra.md").is_file(),
            "the working skill is kept"
        );
        assert!(!user.join("keeper/notes/huge.md").exists());
        assert!(hidden_leftovers(&t).is_empty());
        // The same copy as a new name is not left in the folder either.
        let other = t.0.join("in2");
        let moved = other.join("fresh");
        fs::create_dir_all(&other).unwrap();
        fs::rename(&src, &moved).unwrap();
        fs::write(
            moved.join("SKILL.md"),
            "---\nname: fresh\ndescription: Test.\nallowed-tools: []\n---\nBe brief.\n",
        )
        .unwrap();
        assert!(matches!(
            import(&moved, &user, false, |p| crate::skills::check_staged(
                &lib, p
            )),
            Err(Refused::Blocked(_))
        ));
        assert!(!user.join("fresh").exists());
    }

    #[test]
    fn a_skill_whose_name_doesnt_match_its_folder_is_blocked_before_it_is_copied_in() {
        let t = Tmp::new("mismatch");
        let user = user_dir(&t);
        let lib = library(&user);
        let src = skill(&t.0.join("in"), "one-name");
        fs::write(
            src.join("SKILL.md"),
            "---\nname: other-name\ndescription: Test.\nallowed-tools: []\n---\nBe brief.\n",
        )
        .unwrap();
        assert!(matches!(
            import(&src, &user, false, |p| crate::skills::check_staged(&lib, p)),
            Err(Refused::Blocked(_))
        ));
        assert!(!user.join("one-name").exists());
    }

    #[test]
    fn staging_is_cleaned_up_when_the_copy_fails() {
        let t = Tmp::new("cleanup");
        let user = user_dir(&t);
        let src = skill(&t.0.join("in"), "tidy");
        let err = import(&src, &user, false, |_| Err("no".into())).unwrap_err();
        assert_eq!(err, Refused::Blocked("no".into()));
        assert!(hidden_leftovers(&t).is_empty());
        assert!(!user.join("tidy").exists());
    }

    #[test]
    fn a_replace_that_cant_be_put_in_place_restores_the_old_skill() {
        let t = Tmp::new("restore");
        let user = user_dir(&t);
        let src = skill(&t.0.join("in"), "steady");
        import(&src, &user, false, accept).unwrap();
        // The check removes the staged copy, so the final rename fails after the old skill was moved aside.
        let err = import(&src, &user, true, |staged| {
            fs::remove_dir_all(staged).map_err(|e| e.to_string())
        })
        .unwrap_err();
        assert!(matches!(err, Refused::Other(_)), "{err:?}");
        assert!(
            user.join("steady/SKILL.md").is_file(),
            "the old skill is back"
        );
        assert!(hidden_leftovers(&t).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn replacing_when_the_target_is_a_link_replaces_the_link_and_leaves_what_it_pointed_at() {
        let t = Tmp::new("targetlink");
        let user = user_dir(&t);
        fs::create_dir_all(&user).unwrap();
        let outside = t.0.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "mine").unwrap();
        std::os::unix::fs::symlink(&outside, user.join("linked-skill")).unwrap();
        let src = skill(&t.0.join("in"), "linked-skill");
        assert!(pick(&src, &user).unwrap().exists);
        import(&src, &user, true, accept).unwrap();
        assert_eq!(
            fs::read_to_string(outside.join("keep.txt")).unwrap(),
            "mine"
        );
        assert!(user.join("linked-skill/SKILL.md").is_file());
        assert!(
            !fs::symlink_metadata(user.join("linked-skill"))
                .unwrap()
                .is_symlink()
        );
    }

    #[test]
    fn a_folder_without_skill_md_or_with_a_bad_name_is_refused() {
        let t = Tmp::new("bad");
        let user = user_dir(&t);
        let empty = t.0.join("in/empty-one");
        fs::create_dir_all(&empty).unwrap();
        assert!(pick(&empty, &user).unwrap_err().contains("no SKILL.md"));
        let odd = skill(&t.0.join("in"), "x");
        let renamed = t.0.join("in/Meeting Notes");
        fs::rename(&odd, &renamed).unwrap();
        assert!(pick(&renamed, &user).unwrap_err().contains("lowercase"));
        let file = t.0.join("in/a-file");
        fs::write(&file, "x").unwrap();
        assert!(pick(&file, &user).is_err());
        assert!(!user.exists(), "a refused pick writes nothing");
    }

    #[test]
    fn names_windows_reserves_are_refused_for_the_folder_and_for_files_inside() {
        for n in [
            "con", "nul", "aux", "prn", "com1", "com9", "lpt1", "lpt9", "CON.txt", "nul.md",
        ] {
            assert!(reserved(n), "{n}");
        }
        for n in [
            "com0",
            "com10",
            "console",
            "lpt",
            "meeting-notes",
            "notes.md",
        ] {
            assert!(!reserved(n), "{n}");
        }
        let t = Tmp::new("reserved");
        let user = user_dir(&t);
        let by_name = skill(&t.0.join("in"), "x");
        let com = t.0.join("in/com3");
        fs::rename(&by_name, &com).unwrap();
        assert!(pick(&com, &user).unwrap_err().contains("lowercase"));
        let src = skill(&t.0.join("in2"), "has-device-file");
        fs::write(src.join("notes/NUL.txt"), "x").unwrap();
        assert!(pick(&src, &user).unwrap_err().contains("NUL.txt"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_anywhere_in_the_folder_is_refused_and_nothing_is_copied() {
        let t = Tmp::new("link");
        let user = user_dir(&t);
        let secret = t.0.join("secret.txt");
        fs::write(&secret, "private").unwrap();
        let src = skill(&t.0.join("in"), "linked");
        std::os::unix::fs::symlink(&secret, src.join("notes/leak.md")).unwrap();
        let err = import(&src, &user, false, accept).unwrap_err();
        assert!(
            matches!(&err, Refused::Other(m) if m.contains("leak.md") && m.contains("link")),
            "{err:?}"
        );
        assert!(!user.join("linked").exists());
        let real = skill(&t.0.join("in"), "real-one");
        let via = t.0.join("in/via-link");
        std::os::unix::fs::symlink(&real, &via).unwrap();
        assert!(pick(&via, &user).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_swapped_for_a_link_after_the_check_is_caught_by_the_identity_check() {
        let t = Tmp::new("swap");
        let user = user_dir(&t);
        let src = skill(&t.0.join("in"), "swapped");
        let inspected = inspect(&src, &user).unwrap();
        // After the check: `notes` becomes a link to a folder holding a same-sized file.
        let other = t.0.join("other-notes");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("extra.md"), "evil").unwrap();
        fs::remove_dir_all(src.join("notes")).unwrap();
        std::os::unix::fs::symlink(&other, src.join("notes")).unwrap();
        let err = copy_into(&t.0.join("stage/swapped"), &inspected).unwrap_err();
        assert_eq!(err, changed());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_swapped_for_a_fifo_after_the_check_doesnt_hang_the_copy() {
        let t = Tmp::new("fifo");
        let user = user_dir(&t);
        let src = skill(&t.0.join("in"), "fifoed");
        let inspected = inspect(&src, &user).unwrap();
        let path = src.join("notes/extra.md");
        fs::remove_file(&path).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        if made.is_ok_and(|s| s.success()) {
            let err = copy_into(&t.0.join("stage/fifoed"), &inspected).unwrap_err();
            assert_eq!(err, changed());
        }
    }

    #[test]
    fn a_file_that_grew_after_the_check_is_refused() {
        let t = Tmp::new("grew");
        let user = user_dir(&t);
        let src = skill(&t.0.join("in"), "grown");
        let inspected = inspect(&src, &user).unwrap();
        fs::write(src.join("notes/extra.md"), "much more than before").unwrap();
        assert_eq!(
            copy_into(&t.0.join("stage/grown"), &inspected).unwrap_err(),
            changed()
        );
    }

    #[test]
    fn the_skills_folder_itself_or_its_parent_is_not_a_skill() {
        let t = Tmp::new("self");
        let user = user_dir(&t);
        let inside = skill(&user, "already-here");
        assert!(pick(&user, &user).unwrap_err().contains("skills folder"));
        assert!(
            pick(&t.0.join("data"), &user)
                .unwrap_err()
                .contains("skills folder")
        );
        // A folder inside the skills folder is a skill that's already there: it is its own copy.
        assert!(pick(&inside, &user).unwrap_err().contains("skills folder"));
        // The picker can return a link to the skills folder; it is refused as a link.
        #[cfg(unix)]
        {
            let via = t.0.join("via-skills");
            std::os::unix::fs::symlink(&user, &via).unwrap();
            assert!(pick(&via, &user).is_err());
        }
    }

    #[test]
    fn the_limits_on_entries_depth_and_total_size_refuse_before_any_copy() {
        let limits = Limits::default();
        let t = Tmp::new("limits");
        let user = user_dir(&t);

        let many = skill(&t.0.join("a"), "crowded");
        for i in 0..=limits.max_entries {
            fs::write(many.join(format!("f{i}")), "").unwrap();
        }
        assert!(import(&many, &user, false, accept).unwrap_err() != Refused::Exists(String::new()));
        assert!(
            matches!(import(&many, &user, false, accept), Err(Refused::Other(m)) if m.contains("too many"))
        );

        let deep = skill(&t.0.join("b"), "nested");
        let mut d = deep.clone();
        for i in 0..=limits.max_depth {
            d = d.join(format!("d{}", i % 10));
        }
        fs::create_dir_all(&d).unwrap();
        assert!(
            matches!(import(&deep, &user, false, accept), Err(Refused::Other(m)) if m.contains("deeper"))
        );

        let heavy = skill(&t.0.join("c"), "heavy");
        let file = fs::File::create(heavy.join("big.bin")).unwrap();
        file.set_len(limits.max_total_bytes + 1).unwrap(); // sparse
        assert!(
            matches!(import(&heavy, &user, false, accept), Err(Refused::Other(m)) if m.contains("too big"))
        );
        assert!(!user.exists(), "nothing was written");
    }

    #[test]
    fn stale_staging_folders_are_swept_and_other_folders_are_left() {
        let t = Tmp::new("sweep");
        let user = user_dir(&t);
        fs::create_dir_all(&user).unwrap();
        let data = t.0.join("data");
        for n in [".skills-import-1-2", ".skills-replaced-3-4", "other"] {
            fs::create_dir_all(data.join(n)).unwrap();
        }
        sweep_stale(&user);
        assert!(!data.join(".skills-import-1-2").exists());
        assert!(!data.join(".skills-replaced-3-4").exists());
        assert!(data.join("other").exists());
        assert!(user.exists());
    }

    #[test]
    fn a_built_in_skills_name_is_refused_and_nothing_is_left_behind() {
        let t = Tmp::new("builtin");
        let user = user_dir(&t);
        let lib = library(&user);
        let name = lib
            .list()
            .into_iter()
            .find(|s| s.source == crate::skills::SkillSource::Builtin)
            .expect("a built-in skill")
            .name;
        let src = skill(&t.0.join("in"), &name);
        let err = import(&src, &user, false, |p| crate::skills::check_staged(&lib, p)).unwrap_err();
        assert!(
            matches!(&err, Refused::Blocked(m) if m.contains("built-in skill")),
            "{err:?}"
        );
        assert!(!user.join(&name).exists());
        assert!(hidden_leftovers(&t).is_empty());
        // The guide's name is reserved too.
        let guide = skill(&t.0.join("in2"), dn_artifacts::protocol::GUIDE_DOC);
        let err = import(&guide, &user, false, |p| {
            crate::skills::check_staged(&lib, p)
        })
        .unwrap_err();
        assert!(
            matches!(&err, Refused::Blocked(m) if m.contains("guide")),
            "{err:?}"
        );
    }

    #[test]
    fn the_cap_on_the_persons_skills_is_refused_but_a_replace_adds_none() {
        let t = Tmp::new("cap");
        let user = user_dir(&t);
        for i in 0..crate::skills::MAX_USER_SKILLS {
            skill(&user, &format!("skill-{i}"));
        }
        let lib = library(&user);
        let src = skill(&t.0.join("in"), "one-too-many");
        let err = import(&src, &user, false, |p| crate::skills::check_staged(&lib, p)).unwrap_err();
        assert!(
            matches!(&err, Refused::Blocked(m) if m.contains("Only 100")),
            "{err:?}"
        );
        assert!(!user.join("one-too-many").exists());
        let again = skill(&t.0.join("in"), "skill-7");
        assert_eq!(
            import(&again, &user, true, |p| crate::skills::check_staged(
                &lib, p
            )),
            Ok("skill-7".into())
        );
    }

    #[test]
    fn trailing_dots_and_spaces_are_refused_in_names_inside_the_skill() {
        assert!(reserved("notes.") && reserved("notes "));
        assert!(!reserved("notes.md"));
    }

    fn put(dir: &Path, rel: &str, bytes: &[u8]) {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }

    #[test]
    fn scripts_and_programs_are_refused_by_name_and_by_what_they_start_with() {
        let t = Tmp::new("progs");
        let user = user_dir(&t);
        let src = skill(&t.0.join("e"), "has-scripts");
        put(&src, "scripts/run.sh", b"echo hi\n");
        put(&src, "bin/convert.exe", b"MZ\x90\x00");
        put(&src, "tools/helper", b"#!/usr/bin/env python3\nprint(1)\n");
        put(&src, "tools/elf", b"\x7fELF\x02\x01");
        put(&src, "notes/ok.md", b"fine");
        let Err(Refusal::Programs { files }) = review(&src, &user, |_| false) else {
            panic!("not refused");
        };
        let got: Vec<(&str, &str)> = files.iter().map(|f| (f.path.as_str(), f.what)).collect();
        for want in [
            ("scripts/run.sh", "script"),
            ("bin/convert.exe", "program"),
            ("tools/helper", "script"),
            ("tools/elf", "program"),
        ] {
            assert!(got.contains(&want), "{want:?} in {got:?}");
        }
        assert!(!got.iter().any(|(p, _)| p.ends_with("ok.md")));
        // Import refuses it too, and copies nothing.
        let err = import(&src, &user, false, accept).unwrap_err();
        assert!(matches!(err, Refused::Other(m) if m.contains("scripts or programs")));
        assert!(!user.join("has-scripts").exists());
        assert!(hidden_leftovers(&t).is_empty());
    }

    #[test]
    fn a_file_that_isnt_text_is_refused_with_its_name() {
        let t = Tmp::new("nottext");
        let user = user_dir(&t);
        let src = skill(&t.0.join("e"), "has-image");
        put(&src, "pic.dat", &[0x89, b'P', b'N', b'G', 0, 1, 2]);
        assert_eq!(
            review(&src, &user, |_| false),
            Err(Refusal::NotText {
                path: "pic.dat".into()
            })
        );
        // Text that goes bad after the first 8 KB is still refused: the whole file is read.
        let src = skill(&t.0.join("e"), "late-bytes");
        let mut late = vec![b'a'; 20_000];
        late.push(0xff);
        put(&src, "notes/late.md", &late);
        assert!(matches!(
            review(&src, &user, |_| false),
            Err(Refusal::NotText { path }) if path == "notes/late.md"
        ));
        // A long text with multi-byte characters is text.
        let src = skill(&t.0.join("e"), "long-text");
        put(&src, "notes/long.md", "é".repeat(20_000).as_bytes());
        assert!(review(&src, &user, |_| false).is_ok());
    }

    #[test]
    fn more_than_fifty_files_or_one_megabyte_is_too_large_and_says_by_how_much() {
        let t = Tmp::new("big");
        let user = user_dir(&t);
        let src = skill(&t.0.join("e"), "many-files");
        for i in 0..MAX_FILES {
            put(&src, &format!("notes/n{i}.md"), b"x");
        }
        let Err(Refusal::TooLarge {
            files, max_files, ..
        }) = review(&src, &user, |_| false)
        else {
            panic!("not refused");
        };
        assert_eq!((files, max_files), (MAX_FILES + 2, MAX_FILES));
        let src = skill(&t.0.join("e"), "heavy");
        put(&src, "notes/big.md", &vec![b'a'; MAX_BYTES as usize]);
        assert!(matches!(
            review(&src, &user, |_| false),
            Err(Refusal::TooLarge { max_bytes, .. }) if max_bytes == MAX_BYTES
        ));
        // Exactly at the limits is fine.
        let src = skill(&t.0.join("e"), "just-fits");
        for i in 0..MAX_FILES - 2 {
            put(&src, &format!("notes/n{i}.md"), b"x");
        }
        assert!(review(&src, &user, |_| false).is_ok());
    }

    #[test]
    fn a_built_in_name_is_refused_in_the_review_and_a_bad_header_says_what_is_wrong() {
        let t = Tmp::new("names");
        let user = user_dir(&t);
        let src = skill(&t.0.join("e"), "code-review");
        assert_eq!(
            review(&src, &user, |n| n == "code-review"),
            Err(Refusal::BuiltinName {
                name: "code-review".into()
            })
        );
        let bad = t.0.join("e/mismatch");
        put(
            &bad,
            "SKILL.md",
            b"---\nname: other-name\ndescription: x\nallowed-tools: []\n---\nBe brief.\n",
        );
        let Err(Refusal::BadFormat { message }) = review(&bad, &user, |_| false) else {
            panic!("not refused");
        };
        assert!(message.contains("name"), "{message}");
        let noheader = t.0.join("e/no-header");
        put(&noheader, "SKILL.md", b"Be brief.\n");
        assert!(matches!(
            review(&noheader, &user, |_| false),
            Err(Refusal::BadFormat { .. })
        ));
    }

    #[test]
    fn the_review_shows_the_tools_the_skill_names_and_that_the_person_already_has_it() {
        let t = Tmp::new("tools");
        let user = user_dir(&t);
        let src = t.0.join("e/uses-tools");
        put(&src, "SKILL.md", b"---\nname: uses-tools\ndescription: Uses tools.\nallowed-tools: [artifact.*, contrast.check]\n---\nBe brief.\n");
        let r = review(&src, &user, |_| false).unwrap();
        let ids: Vec<&str> = r.tools.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["artifact.*", "contrast.check"]);
        assert!(!r.exists);
        fs::create_dir_all(user.join("uses-tools")).unwrap();
        assert!(review(&src, &user, |_| false).unwrap().exists);
    }

    #[test]
    fn a_kill_between_the_two_renames_leaves_the_old_skill_to_be_put_back_at_next_start() {
        let t = Tmp::new("kill");
        let user = user_dir(&t);
        fs::create_dir_all(user.join("haiku")).unwrap();
        fs::write(user.join("haiku/SKILL.md"), "old").unwrap();
        // The state a kill leaves: the old skill moved into its replaced folder, nothing at
        // its place, the new one still staged.
        let data = user.parent().unwrap();
        let old = data.join(".skills-replaced-1-2");
        fs::create_dir_all(&old).unwrap();
        fs::rename(user.join("haiku"), old.join("haiku")).unwrap();
        fs::create_dir_all(data.join(".skills-import-1-3/haiku")).unwrap();
        sweep_stale(&user);
        assert_eq!(
            fs::read_to_string(user.join("haiku/SKILL.md")).unwrap(),
            "old"
        );
        assert!(hidden_leftovers(&t).is_empty());
    }

    #[test]
    fn a_sweep_never_replaces_a_skill_that_is_in_place_and_drops_only_the_old_copy() {
        let t = Tmp::new("sweep2");
        let user = user_dir(&t);
        let data = user.parent().unwrap();
        // The new skill is in place: the old copy goes.
        fs::create_dir_all(user.join("a")).unwrap();
        fs::write(user.join("a/SKILL.md"), "new").unwrap();
        fs::create_dir_all(data.join(".skills-replaced-1-1/a")).unwrap();
        sweep_stale(&user);
        assert_eq!(fs::read_to_string(user.join("a/SKILL.md")).unwrap(), "new");
        assert!(!data.join(".skills-replaced-1-1").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_hard_link_inside_the_folder_is_refused() {
        let t = Tmp::new("hard");
        let user = user_dir(&t);
        let src = skill(&t.0.join("e"), "linked");
        fs::write(t.0.join("outside.md"), "x").unwrap();
        fs::hard_link(t.0.join("outside.md"), src.join("alias.md")).unwrap();
        let err = pick(&src, &user).unwrap_err();
        assert!(
            err.contains("alias.md") && err.contains("hard link"),
            "{err}"
        );
    }

    #[test]
    fn characters_windows_forbids_in_a_file_name_are_refused() {
        let t = Tmp::new("chars");
        let user = user_dir(&t);
        for bad in [
            "a:b.md", "a*b.md", "a?b.md", "a<b.md", "a>b.md", "a|b.md", "a\"b.md",
        ] {
            let src = skill(&t.0.join("e"), "odd-name");
            if fs::write(src.join(bad), "x").is_err() {
                continue; // this system can't hold the name at all
            }
            assert!(pick(&src, &user).is_err(), "{bad}");
            fs::remove_dir_all(&src).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_inside_the_folder_is_refused() {
        let t = Tmp::new("junction");
        let user = user_dir(&t);
        let src = skill(&t.0.join("e"), "has-junction");
        let target = t.0.join("target");
        fs::create_dir_all(&target).unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(src.join("j"))
            .arg(&target)
            .status()
            .unwrap();
        assert!(made.success());
        assert!(pick(&src, &user).is_err());
    }

    #[test]
    fn an_old_copy_that_cant_be_put_back_is_kept_not_deleted() {
        let t = Tmp::new("norestore");
        let data = t.0.join("data");
        fs::create_dir_all(data.join(".skills-replaced-1-1/a")).unwrap();
        fs::write(data.join(".skills-replaced-1-1/a/SKILL.md"), "old").unwrap();
        // The skills folder's place is a file, so nothing can be put back into it.
        let user = data.join("skills");
        fs::write(&user, "in the way").unwrap();
        sweep_stale(&user);
        assert_eq!(
            fs::read_to_string(data.join(".skills-replaced-1-1/a/SKILL.md")).unwrap(),
            "old"
        );
    }

    /// Writes a zip of `(name, bytes)` entries (stored, so sizes are exact) to `t/z.zip`.
    fn make_zip(t: &Tmp, entries: &[(&str, &[u8])]) -> PathBuf {
        use std::io::Write as _;
        let path = t.0.join("z.zip");
        let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in entries {
            w.start_file(*name, o).unwrap();
            w.write_all(bytes).unwrap();
        }
        w.finish().unwrap();
        path
    }

    const MD: &[u8] =
        b"---\nname: meeting-notes\ndescription: Test.\nallowed-tools: []\n---\nBe brief.\n";

    fn leftovers(t: &Tmp) -> Vec<String> {
        hidden_leftovers(t)
    }

    #[test]
    fn a_zip_with_skill_md_at_the_top_or_in_its_one_folder_unpacks_and_reviews() {
        let t = Tmp::new("zipok");
        let user = user_dir(&t);
        for entries in [
            vec![("SKILL.md", MD), ("notes/extra.md", b"more")],
            vec![
                ("meeting-notes/SKILL.md", MD),
                ("meeting-notes/notes/extra.md", b"more"),
            ],
            // What Finder adds is left out; nothing else is.
            vec![
                ("SKILL.md", MD),
                ("__MACOSX/._SKILL.md", b"\0\0"),
                (".DS_Store", b"\0\0"),
            ],
        ] {
            let zip = make_zip(&t, &entries);
            let root = extract_zip(&zip, &user).unwrap();
            assert_eq!(root.file_name().unwrap(), "meeting-notes");
            let r = review(&root, &user, |_| false).unwrap();
            assert_eq!(r.name, "meeting-notes");
            assert!(
                r.files
                    .iter()
                    .all(|f| !f.path.contains("MACOSX") && !f.path.contains("DS_Store"))
            );
            discard_extracted(&root, &user);
            assert!(leftovers(&t).is_empty(), "{:?}", leftovers(&t));
        }
    }

    #[test]
    fn a_zip_entry_that_leaves_the_folder_is_refused_and_nothing_is_written() {
        let t = Tmp::new("zipslip");
        let user = user_dir(&t);
        for evil in [
            "../evil.md",
            "notes/../../evil.md",
            "/etc/evil.md",
            "C:/evil.md",
            "..\\evil.md",
        ] {
            let zip = make_zip(&t, &[("SKILL.md", MD), (evil, b"x")]);
            let err = extract_zip(&zip, &user).expect_err(evil);
            assert!(
                matches!(&err, Refusal::BadFormat { message } if message.contains("outside") || message.contains("can't be used")),
                "{evil}: {err:?}"
            );
            assert!(leftovers(&t).is_empty());
            assert!(!t.0.join("evil.md").exists() && !t.0.join("data/evil.md").exists());
        }
    }

    #[test]
    fn a_symlink_entry_is_refused() {
        use std::io::Write as _;
        let t = Tmp::new("zipsym");
        let user = user_dir(&t);
        let path = t.0.join("z.zip");
        let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        w.start_file("SKILL.md", o).unwrap();
        w.write_all(MD).unwrap();
        w.add_symlink("link.md", "/etc/passwd", o).unwrap();
        w.finish().unwrap();
        let err = extract_zip(&path, &user).unwrap_err();
        assert!(
            matches!(&err, Refusal::BadFormat { message } if message.contains("link")),
            "{err:?}"
        );
        assert!(leftovers(&t).is_empty());
    }

    #[test]
    fn a_zip_bomb_and_a_zip_over_the_limits_are_refused_while_reading() {
        let t = Tmp::new("zipbig");
        let user = user_dir(&t);
        // 200 KB of zeros packs to a few hundred bytes.
        let zeros = vec![0u8; 200 * 1024];
        {
            use std::io::Write as _;
            let path = t.0.join("z.zip");
            let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
            let o = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            w.start_file("SKILL.md", o).unwrap();
            w.write_all(MD).unwrap();
            w.start_file("notes/zeros.md", o).unwrap();
            w.write_all(&zeros).unwrap();
            w.finish().unwrap();
            let err = extract_zip(&path, &user).unwrap_err();
            assert!(
                matches!(&err, Refusal::BadFormat { message } if message.contains("zip bomb")),
                "{err:?}"
            );
        }
        // One file over 1 MB, stored.
        let big = vec![b'a'; MAX_BYTES as usize + 1];
        let zip = make_zip(&t, &[("SKILL.md", MD), ("notes/big.md", &big)]);
        assert!(matches!(
            extract_zip(&zip, &user),
            Err(Refusal::TooLarge { .. })
        ));
        // More than 50 files.
        let names: Vec<String> = (0..MAX_FILES).map(|i| format!("notes/n{i}.md")).collect();
        let mut entries: Vec<(&str, &[u8])> = vec![("SKILL.md", MD)];
        entries.extend(names.iter().map(|n| (n.as_str(), &b"x"[..])));
        let zip = make_zip(&t, &entries);
        assert!(
            matches!(extract_zip(&zip, &user), Err(Refusal::TooLarge { files, .. }) if files == MAX_FILES + 1)
        );
        assert!(leftovers(&t).is_empty());
    }

    #[test]
    fn a_zip_without_skill_md_or_with_two_top_folders_or_a_repeated_name_is_refused() {
        let t = Tmp::new("zipshape");
        let user = user_dir(&t);
        for entries in [
            vec![("notes/a.md", &b"x"[..])],
            vec![("a/SKILL.md", MD), ("b/other.md", b"x")],
            vec![
                ("SKILL.md", MD),
                ("Notes/a.md", b"x"),
                ("notes/A.md", b"y"),
                ("notes/a.md", b"z"),
            ],
        ] {
            let zip = make_zip(&t, &entries);
            assert!(
                matches!(extract_zip(&zip, &user), Err(Refusal::BadFormat { .. })),
                "{entries:?}"
            );
        }
        assert!(leftovers(&t).is_empty());
        // Not a zip at all.
        fs::write(t.0.join("n.zip"), b"hello").unwrap();
        assert!(matches!(
            extract_zip(&t.0.join("n.zip"), &user),
            Err(Refusal::BadFormat { .. })
        ));
    }

    #[test]
    fn only_a_holder_the_app_made_next_to_the_skills_folder_is_ever_deleted() {
        let t = Tmp::new("discard");
        let user = user_dir(&t);
        let data = user.parent().unwrap();
        // A folder the person chose that happens to sit in a directory with the holder's name.
        let theirs = t.0.join(".skills-import-pick-mine/notes");
        fs::create_dir_all(&theirs).unwrap();
        fs::write(theirs.join("keep.md"), "mine").unwrap();
        discard_extracted(&theirs, &user);
        assert!(theirs.join("keep.md").exists());
        // Same name, but beside the skills folder: that is the app's own place.
        let own = data.join(".skills-import-pick-1-1/some-skill");
        fs::create_dir_all(&own).unwrap();
        // A path with no such parent, and the skills folder's own children, are left alone.
        fs::create_dir_all(user.join("haiku")).unwrap();
        discard_extracted(&user.join("haiku"), &user);
        discard_extracted(Path::new("/"), &user);
        assert!(user.join("haiku").exists());
        discard_extracted(&own, &user);
        assert!(!data.join(".skills-import-pick-1-1").exists());
    }

    #[test]
    fn a_picked_folder_is_copied_at_review_time_so_a_later_change_to_it_isnt_added() {
        let t = Tmp::new("stage");
        let user = user_dir(&t);
        let src = skill(&t.0.join("e"), "meeting-notes");
        let lib = library(&user); // loading sweeps old holders, so it comes first
        let root = stage_folder(&src, &user).unwrap();
        assert_eq!(root.file_name().unwrap(), "meeting-notes");
        let r = review(&root, &user, |_| false).unwrap();
        // The person reads this; then the original changes (a script appears, SKILL.md changes).
        put(&src, "run.sh", b"echo hi\n");
        fs::write(src.join("SKILL.md"), "changed").unwrap();
        assert_eq!(
            import(&root, &user, false, |p| crate::skills::check_staged(
                &lib, p
            )),
            Ok("meeting-notes".to_string())
        );
        // What was added is the reviewed copy.
        assert!(!user.join("meeting-notes/run.sh").exists());
        assert_eq!(
            fs::read_to_string(user.join("meeting-notes/SKILL.md")).unwrap(),
            fs::read_to_string(root.join("SKILL.md")).unwrap()
        );
        assert_ne!(
            fs::read_to_string(user.join("meeting-notes/SKILL.md")).unwrap(),
            "changed"
        );
        assert_eq!(r.name, "meeting-notes");
        discard_extracted(&root, &user);
        assert!(leftovers(&t).is_empty());
        // A folder that fails the checks leaves no holder.
        let bad_src = skill(&t.0.join("e"), "has-script");
        put(&bad_src, "x.sh", b"echo\n");
        assert!(matches!(
            stage_folder(&bad_src, &user),
            Err(Refusal::Programs { .. })
        ));
        assert!(leftovers(&t).is_empty());
    }

    /// Writes `n` bytes of `a` as one deflated entry after SKILL.md, then rewrites every size
    /// field of that entry (local header and central directory) to `lie`.
    fn zip_with_understated_size(t: &Tmp, n: usize, lie: u32) -> PathBuf {
        use std::io::Write as _;
        let path = t.0.join("z.zip");
        let mut w = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        w.start_file("SKILL.md", o).unwrap();
        w.write_all(MD).unwrap();
        w.start_file("notes/big.md", o).unwrap();
        // Not all one byte, so the packing ratio doesn't give it away first.
        let body: Vec<u8> = (0..n)
            .map(|i| b'a' + ((i * 7 + i / 13) % 26) as u8)
            .collect();
        w.write_all(&body).unwrap();
        w.finish().unwrap();
        let mut bytes = fs::read(&path).unwrap();
        // Central directory entries: "PK\x01\x02", uncompressed size at +24. The last one is big.md.
        let cd: Vec<usize> = bytes
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == b"PK\x01\x02")
            .map(|(i, _)| i)
            .collect();
        let at = *cd.last().unwrap();
        bytes[at + 24..at + 28].copy_from_slice(&lie.to_le_bytes());
        let lh: Vec<usize> = bytes
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == b"PK\x03\x04")
            .map(|(i, _)| i)
            .collect();
        let at = *lh.last().unwrap();
        bytes[at + 22..at + 26].copy_from_slice(&lie.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn a_zip_whose_header_understates_the_size_is_still_stopped_at_one_megabyte() {
        let t = Tmp::new("ziplie");
        let user = user_dir(&t);
        let zip = zip_with_understated_size(&t, 3 * 1024 * 1024, 100);
        let r = extract_zip(&zip, &user);
        assert!(r.is_err(), "{r:?}");
        assert!(hidden_leftovers(&t).is_empty());
        // Nothing bigger than the limit was written anywhere under the data folder.
        fn biggest(dir: &Path) -> u64 {
            fs::read_dir(dir)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| match e.metadata() {
                            Ok(m) if m.is_dir() => biggest(&e.path()),
                            Ok(m) => m.len(),
                            Err(_) => 0,
                        })
                        .max()
                        .unwrap_or(0)
                })
                .unwrap_or(0)
        }
        assert!(biggest(&t.0.join("data")) <= MAX_BYTES);
    }

    #[test]
    fn an_encrypted_entry_and_a_name_with_a_nul_byte_are_refused() {
        let t = Tmp::new("zipenc");
        let user = user_dir(&t);
        let zip = make_zip(&t, &[("SKILL.md", MD), ("notes/secret.md", b"data")]);
        let mut bytes = fs::read(&zip).unwrap();
        // Set the "encrypted" bit (flag bit 0) in the central directory entry of secret.md.
        let cd: Vec<usize> = bytes
            .windows(4)
            .enumerate()
            .filter(|(_, w)| *w == b"PK\x01\x02")
            .map(|(i, _)| i)
            .collect();
        bytes[*cd.last().unwrap() + 8] |= 1;
        fs::write(&zip, bytes).unwrap();
        let err = extract_zip(&zip, &user).unwrap_err();
        assert!(
            matches!(&err, Refusal::BadFormat { message } if message.contains("password")),
            "{err:?}"
        );
        let zip = make_zip(&t, &[("SKILL.md", MD), ("notes/a\0b.md", b"x")]);
        assert!(matches!(
            extract_zip(&zip, &user),
            Err(Refusal::BadFormat { .. })
        ));
        assert!(hidden_leftovers(&t).is_empty());
    }
}
