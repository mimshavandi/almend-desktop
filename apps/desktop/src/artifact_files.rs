//! The parts of `window.almend.files` that don't need a window (ADR-0024 §4.3): the name a
//! saved file may have, the quarantine mark, the size caps and the one-dialog-at-a-time rule.
//! The dialogs and `files.open` / `files.save` themselves are at the end.

use dn_core::Id;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The most bytes `files.open` hands the artifact.
pub const MAX_OPEN_BYTES: u64 = 20 * 1024 * 1024;
/// The most bytes `files.save` writes.
pub const MAX_SAVE_BYTES: usize = 20 * 1024 * 1024;
/// How long an artifact waits after the person cancels a dialog before it may ask again.
pub const PAUSE_AFTER_CANCEL: Duration = Duration::from_secs(5);
/// How long it waits after the person picked something: the next dialog can't follow at once.
pub const PAUSE_AFTER_PICK: Duration = Duration::from_secs(2);
/// Each dialog in a run doubles the pause, up to this; a quiet minute starts the run over.
pub const PAUSE_MAX: Duration = Duration::from_secs(60);
pub const PAUSE_RESET: Duration = Duration::from_secs(60);
/// The longest file name the host accepts, in characters.
const MAX_NAME: usize = 100;

/// Why a suggested name was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    TooLong,
    /// A character outside letters, digits, space, `-`, `_`, `.`, `(` and `)`: path
    /// separators, control and invisible characters among them.
    Character(char),
    LeadingDot,
    TrailingDotOrSpace,
    /// A name Windows treats as a device (`CON`, `NUL`, `COM1` …), with or without an extension.
    Reserved,
}

/// The name a save will use, and whether the host had to change it.
#[derive(Debug, PartialEq, Eq)]
pub struct SaveName {
    pub name: String,
    /// `.txt` was added because the name ends like a program or script. The confirm shows the
    /// final name, so this is never a surprise.
    pub made_safe: bool,
}

/// Endings that make a file something a double-click may run (or open in a script host).
const PROGRAM_ENDINGS: &[&str] = &[
    "app",
    "command",
    "sh",
    "bash",
    "zsh",
    "fish",
    "csh",
    "ksh",
    "desktop",
    "exe",
    "com",
    "scr",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "lnk",
    "jar",
    "rdp",
    "img",
    "vhd",
    "vhdx",
    "msu",
    "diagcab",
    "theme",
    "themepack",
    "searchconnector-ms",
    "website",
    "iqy",
    "ade",
    "adp",
    "mde",
    "shs",
    "mobileconfig",
    "msi",
    "msp",
    "vbs",
    "vbe",
    "jse",
    "wsf",
    "wsh",
    "reg",
    "pif",
    "dll",
    "cpl",
    "hta",
    "msc",
    "gadget",
    "appref-ms",
    "pyw",
    "scpt",
    "scptd",
    "workflow",
    "action",
    "tool",
    "terminal",
    "run",
    "bin",
    "appimage",
    "url",
    "webloc",
    "inetloc",
    "pkg",
    "dmg",
    "chm",
    "iso",
    "ps1xml",
    "psc1",
    "cab",
    // Windows: opened or parsed by the shell just by showing the folder, or run by a host.
    "library-ms",
    "search-ms",
    "scf",
    "url",
    "settingcontent-ms",
    "appinstaller",
    "msix",
    "appx",
    "application",
    "jnlp",
    "inf",
    "sct",
    "wsc",
    "ws",
    "wsf",
    "vb",
    "vbs",
    "vbe",
    "js",
    "jse",
    "psd1",
    "xll",
    "msi",
    "msp",
    "hta",
    "lnk",
    "reg",
    "jar",
    // Packages and shortcuts. (Pages and scripts people save on purpose, such as .html, .svg
    // and .py, keep their names: the downloaded mark covers them. .js is above because Windows
    // Script Host runs it.)
    "mht",
    "mhtml",
    "deb",
    "rpm",
    "pkg",
    "mpkg",
    "dmg",
    "fileloc",
    "webloc",
    "terminal",
    "workflow",
];

/// Whether the host may save a file under `suggested`, and under what final name.
///
/// An allow-list, not a block-list: only letters, digits, space and `-_.()` pass, at most 100
/// characters, no leading dot, no trailing dot or space, no Windows device name.
pub fn save_name(suggested: &str) -> Result<SaveName, NameError> {
    if suggested.is_empty() {
        return Err(NameError::Empty);
    }
    if suggested.chars().count() > MAX_NAME {
        return Err(NameError::TooLong);
    }
    if let Some(c) = suggested
        .chars()
        .find(|c| !(c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')')))
    {
        return Err(NameError::Character(c));
    }
    if suggested.starts_with('.') {
        return Err(NameError::LeadingDot);
    }
    if suggested.ends_with('.') || suggested.ends_with(' ') {
        return Err(NameError::TrailingDotOrSpace);
    }
    // The device check looks at the part before the first dot, ignoring trailing spaces.
    let stem = suggested
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |p: &str| {
        stem.strip_prefix(p).is_some_and(|n| {
            n.chars().count() == 1
                && n.chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        })
    };
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
    {
        return Err(NameError::Reserved);
    }
    let ending = suggested
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if PROGRAM_ENDINGS.contains(&ending.as_str()) {
        return Ok(SaveName {
            name: format!("{suggested}.txt"),
            made_safe: true,
        });
    }
    Ok(SaveName {
        name: suggested.to_string(),
        made_safe: false,
    })
}

/// Marks a file the host just saved as downloaded, so Gatekeeper (macOS) or SmartScreen
/// (Windows) check it before it runs. Linux has no such mark. `path` must be absolute (it
/// comes from the person's save dialog).
pub fn mark_downloaded(path: &Path) -> std::io::Result<()> {
    if !path.is_absolute() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the saved file's path isn't absolute",
        ));
    }
    mark(path)
}

#[cfg(target_os = "macos")]
fn mark(path: &Path) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    // Flags 0081: downloaded, user hasn't approved it. Called by absolute path with the file
    // as its own argument, never through a shell.
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let value = format!("0081;{seconds:x};Almend;");
    let out = Command::new("/usr/bin/xattr")
        .arg("-w")
        .arg("com.apple.quarantine")
        .arg(value)
        .arg(path)
        .stdin(Stdio::null())
        .output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "xattr failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    }
}

#[cfg(windows)]
fn mark(path: &Path) -> std::io::Result<()> {
    // The Zone.Identifier stream, ZoneId 3 (Internet).
    let mut stream = path.as_os_str().to_os_string();
    stream.push(":Zone.Identifier");
    std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n")
}

#[cfg(not(any(target_os = "macos", windows)))]
fn mark(_path: &Path) -> std::io::Result<()> {
    // Linux has no download mark the desktop checks; the executable-name refusal and the
    // person's own dialog are the controls there (ADR-0024 §4.3).
    Ok(())
}

/// A size as a person reads it: "812 bytes", "1.2 MB".
pub fn size_text(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} bytes")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{:.1} MB", b / (KB * KB))
    }
}

/// Zero-width and direction-changing characters (Unicode category Cf, the ones that matter).
fn is_format_char(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}')
}

/// The native confirm before the save dialog. `title` must already be sanitised (one short
/// plain line), as the title in the model's system line is.
pub fn save_confirm_text(name: &SaveName, bytes: u64, title: &str) -> String {
    // The title is quoted, and its invisible and direction-changing characters are gone, so it
    // can't read as the host's own words or reorder what follows it.
    let title: String = title
        .chars()
        .filter(|c| !c.is_control() && !is_format_char(*c))
        .collect();
    let mut text = format!(
        "Save \u{201c}{}\u{201d} ({}) from \u{201c}{}\u{201d}?",
        name.name,
        size_text(bytes),
        title
    );
    if name.made_safe {
        text.push_str("\n\nThe name ends like a program, so \u{201c}.txt\u{201d} was added.");
    }
    text
}

/// Why a dialog can't open now.
#[derive(Debug, PartialEq, Eq)]
pub enum DialogRefused {
    /// A dialog of this artifact is already open.
    InFlight,
    /// The person answered one a moment ago.
    Paused,
}

/// One dialog at a time per artifact, and a pause after every dialog (longer after a cancel, and
/// doubling in a run of them), so an artifact can't stack dialogs or nag.
#[derive(Default)]
pub struct Dialogs(Arc<Mutex<HashMap<Id, Slot>>>);

#[derive(Default)]
struct Slot {
    open: bool,
    paused_until: Option<Instant>,
    /// Dialogs answered in the current run.
    run: u32,
}

impl Slot {
    fn answered(&mut self, now: Instant, base: Duration) {
        // Quiet means a minute with no dialog after the previous pause ran out (measured from its
        // end, not its start, or a 60 s pause would end every run).
        if self
            .paused_until
            .is_none_or(|t| now.saturating_duration_since(t) > PAUSE_RESET)
        {
            self.run = 0;
        }
        self.run = self.run.saturating_add(1);
        let pause = base
            .saturating_mul(1u32 << (self.run - 1).min(16))
            .min(PAUSE_MAX);
        self.paused_until = Some(now + pause);
    }
}

impl Dialogs {
    /// Takes the artifact's one dialog, until the guard is dropped.
    pub fn begin(&self, artifact: Id, now: Instant) -> Result<DialogGuard, DialogRefused> {
        let mut map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        let slot = map.entry(artifact).or_default();
        if slot.open {
            return Err(DialogRefused::InFlight);
        }
        if slot.paused_until.is_some_and(|until| now < until) {
            return Err(DialogRefused::Paused);
        }
        slot.open = true;
        Ok(DialogGuard {
            map: Arc::clone(&self.0),
            artifact,
        })
    }
}

/// The artifact's open dialog. Dropping it frees the slot; [`Self::cancelled`] and
/// [`Self::picked`] also start the pause.
pub struct DialogGuard {
    map: Arc<Mutex<HashMap<Id, Slot>>>,
    artifact: Id,
}

impl DialogGuard {
    /// The person cancelled: the artifact may not ask again for [`PAUSE_AFTER_CANCEL`] (more in a run).
    pub fn cancelled(self, now: Instant) {
        self.ended(now, PAUSE_AFTER_CANCEL);
    }

    /// The person picked a file or place: a shorter pause, [`PAUSE_AFTER_PICK`] (more in a run).
    pub fn picked(&self, now: Instant) {
        self.ended(now, PAUSE_AFTER_PICK);
    }

    fn ended(&self, now: Instant, base: Duration) {
        let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        map.entry(self.artifact).or_default().answered(now, base);
    }
}

impl Drop for DialogGuard {
    fn drop(&mut self) {
        let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(slot) = map.get_mut(&self.artifact) {
            slot.open = false;
        }
    }
}

// ---- the dialogs (window.almend.files)

use crate::artifact_bridge::BridgeError;
use crate::state::AppState;
use base64::Engine as _;
use serde_json::{Value, json};
use tauri::Manager;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

fn err(code: &'static str, message: impl Into<String>) -> BridgeError {
    BridgeError::new(code, message)
}

fn refused(r: DialogRefused) -> BridgeError {
    match r {
        DialogRefused::InFlight => err("busy", "A file dialog for this artifact is already open"),
        DialogRefused::Paused => err(
            "cancelled",
            "A file dialog just closed: try again in a few seconds",
        ),
    }
}

/// The call is still wanted: the render is live, the person's yes stands, nothing was removed.
async fn recheck(alive: &crate::artifact_model::Alive) -> Result<(), BridgeError> {
    let alive = std::sync::Arc::clone(alive);
    let ok = tauri::async_runtime::spawn_blocking(move || alive())
        .await
        .unwrap_or(false);
    if ok {
        Ok(())
    } else {
        Err(err(
            "ended",
            "This artifact was closed, or its permission was turned off",
        ))
    }
}

/// Writes `bytes` to a new file next to `path` (mode 0644: never executable, whatever `path`
/// held before), marks it as downloaded, and renames it over `path`. A symlink at `path` is
/// replaced, not followed. A place that can't take the mark gets nothing.
pub(crate) fn write_marked(path: &Path, bytes: &[u8]) -> Result<(), BridgeError> {
    use std::io::Write;
    let dir = path
        .parent()
        .ok_or_else(|| err("failed", "Couldn't save the file"))?;
    let temp = dir.join(format!(".almend-{}.tmp", Id::new()));
    let fail = |e: std::io::Error| {
        tracing::warn!("artifact file save failed: {e}");
        let _ = std::fs::remove_file(&temp);
        err("failed", "Couldn't save the file there")
    };
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    let mut file = options.open(&temp).map_err(fail)?;
    file.write_all(bytes).map_err(fail)?;
    drop(file);
    if let Err(e) = mark_downloaded(&temp) {
        tracing::warn!("couldn't mark the saved file as downloaded: {e}");
        let _ = std::fs::remove_file(&temp);
        return Err(err(
            "failed",
            "Couldn't save the file there: that place can't mark it as downloaded. Pick another place.",
        ));
    }
    std::fs::rename(&temp, path).map_err(fail)
}

/// `files.open`: the host's open dialog. The artifact gets the picked file's name and bytes,
/// and never a path. Checked by the caller: the render, the grant, the chat.
pub async fn open(
    app: &tauri::AppHandle,
    state: &AppState,
    dialogs: &Dialogs,
    artifact: Id,
    alive: &crate::artifact_model::Alive,
) -> Result<Value, BridgeError> {
    let guard = dialogs.begin(artifact, Instant::now()).map_err(refused)?;
    // The host names who is asking, so the picker can't pass for the app's own request.
    let title = {
        let db = state
            .db()
            .map_err(|_| err("failed", "Couldn't read this artifact"))?;
        crate::artifact_model::clean_title(
            &dn_artifacts::ArtifactStore::new(&db)
                .get(artifact)
                .map_err(|_| err("failed", "Couldn't read this artifact"))?
                .title,
        )
    };
    let title: String = title.chars().filter(|c| !is_format_char(*c)).collect();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app
        .dialog()
        .file()
        .set_title(format!("Open a file for \u{201c}{title}\u{201d}"));
    if let Some(w) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&w);
    }
    dialog.pick_file(move |p| {
        let _ = tx.send(p);
    });
    let Some(picked) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        guard.cancelled(Instant::now());
        return Err(err("cancelled", "The person didn't pick a file"));
    };
    guard.picked(Instant::now());
    // The person's yes may have been taken back while the dialog was open.
    recheck(alive).await?;
    tauri::async_runtime::spawn_blocking(move || read_picked(&picked))
        .await
        .map_err(|_| err("failed", "Something went wrong. Try again."))?
}

/// The picked file's name and bytes: a regular file of at most [`MAX_OPEN_BYTES`].
fn read_picked(path: &Path) -> Result<Value, BridgeError> {
    use std::io::Read;
    let unreadable = || err("failed", "Couldn't read that file");
    // Look at the path first: Windows refuses to open a directory as a file, which would read as
    // "failed" rather than "That isn't a file".
    if std::fs::metadata(path).map_err(|_| unreadable())?.is_dir() {
        return Err(err("invalid", "That isn't a file"));
    }
    let file = std::fs::File::open(path).map_err(|_| unreadable())?;
    let meta = file.metadata().map_err(|_| unreadable())?;
    if !meta.is_file() {
        return Err(err("invalid", "That isn't a file"));
    }
    if meta.len() > MAX_OPEN_BYTES {
        return Err(err(
            "too_large",
            format!("That file is over {}", size_text(MAX_OPEN_BYTES)),
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_OPEN_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable())?;
    if bytes.len() as u64 > MAX_OPEN_BYTES {
        return Err(err(
            "too_large",
            format!("That file is over {}", size_text(MAX_OPEN_BYTES)),
        ));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(json!({
        "name": name,
        "bytes": base64::engine::general_purpose::STANDARD.encode(&bytes),
    }))
}

/// What `files.save` was asked to write, checked: a name the host accepts and the bytes.
pub struct SaveRequest {
    pub name: SaveName,
    pub bytes: Vec<u8>,
}

/// The request's `name` and Base64 `bytes`, within the caps.
pub fn parse_save(params: &Value) -> Result<SaveRequest, BridgeError> {
    let text = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_str)
            .ok_or_else(|| err("invalid", format!("`{k}` must be a string")))
    };
    let name = save_name(text("name")?).map_err(|e| {
        err(
            "invalid_name",
            match e {
                NameError::Empty => "The file needs a name".to_owned(),
                NameError::TooLong => format!("The file name is over {MAX_NAME} characters"),
                NameError::Character(_) => {
                    "The file name may use letters, digits, spaces and - _ . ( ) only".to_owned()
                }
                NameError::LeadingDot | NameError::TrailingDotOrSpace => {
                    "The file name can't start or end with a dot or a space".to_owned()
                }
                NameError::Reserved => "That file name isn't allowed".to_owned(),
            },
        )
    })?;
    let encoded = text("bytes")?;
    if encoded.len() > MAX_SAVE_BYTES / 3 * 4 + 4 {
        return Err(err(
            "too_large",
            format!("The file is over {}", size_text(MAX_SAVE_BYTES as u64)),
        ));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| err("invalid", "`bytes` must be Base64"))?;
    if bytes.len() > MAX_SAVE_BYTES {
        return Err(err(
            "too_large",
            format!("The file is over {}", size_text(MAX_SAVE_BYTES as u64)),
        ));
    }
    Ok(SaveRequest { name, bytes })
}

/// `files.save`: the host shows the name and size, then the OS dialog, then writes and marks the
/// file as downloaded. A version carrying a service's data saves only with that service's
/// consent (ADR-0022). The answer is `{saved}`: false when the person cancels.
pub async fn save(
    app: &tauri::AppHandle,
    state: &AppState,
    dialogs: &Dialogs,
    artifact: Id,
    version: u32,
    params: &Value,
    alive: &crate::artifact_model::Alive,
) -> Result<Value, BridgeError> {
    let guard = dialogs.begin(artifact, Instant::now()).map_err(refused)?;
    let request = parse_save(params)?;
    let title = {
        let (settings, db) = (
            state
                .settings()
                .map_err(|_| err("failed", "Couldn't read settings"))?,
            state
                .db()
                .map_err(|_| err("failed", "Couldn't read this artifact"))?,
        );
        let origins = crate::artifact_model::origins_of(&db, artifact, version)
            .map_err(|_| err("failed", "Couldn't read this artifact"))?;
        if let Some(o) =
            crate::origins::missing_consent(&settings, &origins, dn_core::origin::Locality::Cloud)
        {
            let name = crate::origins::service_name(&settings, &o);
            return Err(err(
                "consent_needed",
                format!(
                    "This artifact has content from {name}. Allow {name}'s content to leave \
                     this computer in Settings › Tools › {name} to save it."
                ),
            ));
        }
        crate::artifact_model::clean_title(
            &dn_artifacts::ArtifactStore::new(&db)
                .get(artifact)
                .map_err(|_| err("failed", "Couldn't read this artifact"))?
                .title,
        )
    };
    let main = app.get_webview_window("main");
    // The host's own words first: the name and size, so the dialog after it is no surprise.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut confirm = app
        .dialog()
        .message(save_confirm_text(
            &request.name,
            request.bytes.len() as u64,
            &title,
        ))
        .title("Save file?");
    if let Some(w) = &main {
        confirm = confirm.parent(w);
    }
    confirm
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Choose where…".into(),
            "Don't save".into(),
        ))
        .show(move |ok| {
            let _ = tx.send(ok);
        });
    if !rx.await.unwrap_or(false) {
        guard.cancelled(Instant::now());
        return Ok(json!({ "saved": false }));
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_file_name(&request.name.name);
    if let Some(w) = &main {
        dialog = dialog.set_parent(w);
    }
    dialog.save_file(move |p| {
        let _ = tx.send(p);
    });
    let Some(path) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        guard.cancelled(Instant::now());
        return Ok(json!({ "saved": false }));
    };
    guard.picked(Instant::now());
    // The grant, the consent and the render may have changed while the dialogs were open.
    recheck(alive).await?;
    tauri::async_runtime::spawn_blocking(move || {
        write_marked(&path, &request.bytes)?;
        Ok(json!({ "saved": true }))
    })
    .await
    .map_err(|_| err("failed", "Something went wrong. Try again."))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(name: &str) -> SaveName {
        save_name(name).unwrap_or_else(|e| panic!("{name:?}: {e:?}"))
    }

    #[test]
    fn plain_names_pass_unchanged() {
        for n in [
            "report.pdf",
            "Quarterly plan (v2).md",
            "data_2026-12.csv",
            "Übersicht.txt",
            "notes",
        ] {
            assert_eq!(
                ok(n),
                SaveName {
                    name: n.into(),
                    made_safe: false
                }
            );
        }
    }

    #[test]
    fn programs_and_scripts_get_txt_added_and_say_so() {
        for n in [
            "setup.exe",
            "RUN.BAT",
            "x.sh",
            "Install.COMMAND",
            "a.b.ps1",
            "tool.jar",
            "t.desktop",
            "s.JS",
        ] {
            let s = ok(n);
            assert_eq!(s.name, format!("{n}.txt"));
            assert!(s.made_safe);
        }
        // Only the last ending counts, and a .txt on the end is already safe.
        assert!(!ok("setup.exe.txt").made_safe);
    }

    #[test]
    fn names_that_could_escape_or_hide_are_refused() {
        assert_eq!(save_name(""), Err(NameError::Empty));
        assert_eq!(save_name("../x.txt"), Err(NameError::Character('/')));
        assert_eq!(save_name("a\\b.txt"), Err(NameError::Character('\\')));
        assert_eq!(save_name("a/b"), Err(NameError::Character('/')));
        assert_eq!(save_name(".bashrc"), Err(NameError::LeadingDot));
        assert_eq!(save_name("..x"), Err(NameError::LeadingDot));
        assert_eq!(save_name("x."), Err(NameError::TrailingDotOrSpace));
        assert_eq!(save_name("x "), Err(NameError::TrailingDotOrSpace));
        assert_eq!(save_name("a\nb"), Err(NameError::Character('\n')));
        assert_eq!(save_name("a:b"), Err(NameError::Character(':')));
        assert_eq!(
            save_name("a\u{202e}txt.exe"),
            Err(NameError::Character('\u{202e}'))
        );
        assert_eq!(
            save_name("a\u{200b}b"),
            Err(NameError::Character('\u{200b}'))
        );
        assert_eq!(
            save_name("\u{ff0f}x"),
            Err(NameError::Character('\u{ff0f}'))
        );
        assert_eq!(save_name(&"a".repeat(101)), Err(NameError::TooLong));
        assert!(save_name(&"a".repeat(100)).is_ok());
    }

    #[test]
    fn windows_device_names_are_refused_with_or_without_an_extension() {
        for n in [
            "CON",
            "con.txt",
            "NUL.tar.gz",
            "Aux",
            "PRN.md",
            "COM1",
            "lpt9.txt",
            "com0",
            "CON .txt",
        ] {
            assert_eq!(save_name(n), Err(NameError::Reserved), "{n}");
        }
        // Similar names that aren't devices.
        for n in [
            "CONSOLE.txt",
            "COM10.txt",
            "com.txt",
            "LPT.txt",
            "nullable.md",
        ] {
            assert!(save_name(n).is_ok(), "{n}");
        }
    }

    #[test]
    fn the_confirm_names_the_file_its_size_and_the_artifact() {
        let plain = ok("plan.md");
        assert_eq!(
            save_confirm_text(&plain, 1_258_291, "Q4 plan"),
            "Save \u{201c}plan.md\u{201d} (1.2 MB) from \u{201c}Q4 plan\u{201d}?"
        );
        assert!(
            save_confirm_text(&ok("a.sh"), 812, "x")
                .starts_with("Save \u{201c}a.sh.txt\u{201d} (812 bytes) from \u{201c}x\u{201d}?")
        );
        assert!(save_confirm_text(&ok("a.sh"), 812, "x").contains("was added"));
        assert_eq!(size_text(2048), "2.0 KB");
    }

    #[test]
    fn one_dialog_at_a_time_and_a_pause_after_every_dialog() {
        let dialogs = Dialogs::default();
        let (a, b) = (Id::new(), Id::new());
        let t0 = Instant::now();
        let first = dialogs.begin(a, t0).unwrap();
        assert_eq!(dialogs.begin(a, t0).err(), Some(DialogRefused::InFlight));
        // Another artifact isn't held up.
        drop(dialogs.begin(b, t0).unwrap());
        // Picked: a short pause, then free.
        first.picked(t0);
        drop(first);
        assert_eq!(dialogs.begin(a, t0).err(), Some(DialogRefused::Paused));
        let t1 = t0 + PAUSE_AFTER_PICK;
        let second = dialogs.begin(a, t1).unwrap();
        // Cancelled second in the run: 5 s doubled.
        second.cancelled(t1);
        let doubled = PAUSE_AFTER_CANCEL * 2;
        assert_eq!(
            dialogs
                .begin(a, t1 + doubled - Duration::from_millis(1))
                .err(),
            Some(DialogRefused::Paused)
        );
        let t2 = t1 + doubled;
        assert!(dialogs.begin(a, t2).is_ok());
    }

    #[test]
    fn the_pause_is_capped_and_a_quiet_minute_starts_the_run_over() {
        let mut slot = Slot::default();
        let mut now = Instant::now();
        for _ in 0..40 {
            slot.answered(now, PAUSE_AFTER_CANCEL);
            assert!(slot.paused_until.unwrap() <= now + PAUSE_MAX);
            now = slot.paused_until.unwrap();
        }
        // Each dialog ends a little after the last pause ran out: dialogs 7 to 10 stay at 60 s.
        let mut slot = Slot::default();
        let mut now = Instant::now();
        let mut pauses = Vec::new();
        for _ in 0..12 {
            slot.answered(now, PAUSE_AFTER_CANCEL);
            pauses.push(slot.paused_until.unwrap() - now);
            now = slot.paused_until.unwrap() + Duration::from_millis(5);
        }
        assert_eq!(&pauses[..5], &[5, 10, 20, 40, 60].map(Duration::from_secs));
        assert!(pauses[4..].iter().all(|p| *p == PAUSE_MAX), "{pauses:?}");
        now = slot.paused_until.unwrap() + PAUSE_RESET + Duration::from_secs(1);
        slot.answered(now, PAUSE_AFTER_PICK);
        assert_eq!(slot.paused_until.unwrap(), now + PAUSE_AFTER_PICK);
    }

    #[test]
    fn a_relative_path_is_refused_before_anything_runs() {
        assert!(mark_downloaded(Path::new("x.txt")).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_saved_file_gets_the_quarantine_mark_on_macos() {
        let dir = std::env::temp_dir().join(format!("almend-quarantine-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        // A name that would break a shell, to show it is passed as one argument.
        let file = dir.join("a b; touch pwned.txt");
        std::fs::write(&file, b"x").unwrap();
        mark_downloaded(&file).unwrap();
        let out = std::process::Command::new("/usr/bin/xattr")
            .arg("-p")
            .arg("com.apple.quarantine")
            .arg(&file)
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).starts_with("0081;"));
        assert!(!dir.join("pwned.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_saved_file_gets_the_zone_identifier_on_windows() {
        let dir = std::env::temp_dir().join(format!("almend-zone-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plan.md");
        std::fs::write(&file, b"x").unwrap();
        mark_downloaded(&file).unwrap();
        let mut stream = file.as_os_str().to_os_string();
        stream.push(":Zone.Identifier");
        let text = std::fs::read_to_string(stream).unwrap();
        assert!(text.starts_with("[ZoneTransfer]\r\nZoneId=3"), "{text:?}");
        // The file's own bytes are untouched.
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_save_request_is_checked_before_any_dialog() {
        let ok = parse_save(&json!({"name": "report.csv", "bytes": "aGk="})).unwrap();
        assert_eq!(
            (ok.name.name.as_str(), ok.bytes.as_slice()),
            ("report.csv", &b"hi"[..])
        );
        let bad = |p: Value| parse_save(&p).err().map(|e| e.code);
        assert_eq!(
            bad(json!({"name": "../x", "bytes": ""})),
            Some("invalid_name")
        );
        assert_eq!(
            bad(json!({"name": "x.csv", "bytes": "not base64!"})),
            Some("invalid")
        );
        assert_eq!(bad(json!({"name": "x.csv"})), Some("invalid"));
        let big = base64::engine::general_purpose::STANDARD.encode(vec![0u8; MAX_SAVE_BYTES + 1]);
        assert_eq!(
            bad(json!({"name": "x.csv", "bytes": big})),
            Some("too_large")
        );
    }

    #[test]
    fn a_picked_file_is_read_whole_or_refused() {
        let dir = std::env::temp_dir().join(format!("dn-files-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.txt");
        std::fs::write(&f, b"hi").unwrap();
        let v = read_picked(&f).unwrap();
        assert_eq!(
            (v["name"].as_str(), v["bytes"].as_str()),
            (Some("a.txt"), Some("aGk="))
        );
        assert_eq!(read_picked(&dir).err().map(|e| e.code), Some("invalid"));
        assert_eq!(
            read_picked(&dir.join("none")).err().map(|e| e.code),
            Some("failed")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn windows_shell_endings_and_superscript_devices_are_handled() {
        for n in ["share.library-ms", "a.SCF", "x.msix", "x.url"] {
            assert!(save_name(n).unwrap().made_safe, "{n}");
        }
        assert!(!save_name("page.html").unwrap().made_safe);
        assert_eq!(save_name("COM\u{b9}.txt"), Err(NameError::Reserved));
        assert_eq!(save_name("lpt\u{b2}"), Err(NameError::Reserved));
    }

    #[test]
    fn the_title_in_the_confirm_loses_direction_controls_and_is_quoted() {
        let n = save_name("a.csv").unwrap();
        let t = save_confirm_text(&n, 1, "Q4\u{202e}x\u{200b}y");
        assert!(t.ends_with("from \u{201c}Q4xy\u{201d}?"), "{t}");
    }

    #[cfg(unix)]
    #[test]
    fn a_save_never_keeps_an_old_exec_bit_or_follows_a_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("dn-save-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("run.txt");
        std::fs::write(&target, b"old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        write_marked(&target, b"new").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o111,
            0
        );
        // A link at the chosen place is replaced; what it pointed to is untouched.
        let secret = dir.join("secret");
        std::fs::write(&secret, b"keep").unwrap();
        let link = dir.join("link.txt");
        symlink(&secret, &link).unwrap();
        write_marked(&link, b"new").unwrap();
        assert_eq!(std::fs::read(&secret).unwrap(), b"keep");
        assert_eq!(std::fs::read(&link).unwrap(), b"new");
        // No temp file is left behind.
        assert!(std::fs::read_dir(&dir).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".almend-")
        }));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn more_shell_endings_get_txt() {
        for n in [
            "a.rdp",
            "a.VHDX",
            "a.diagcab",
            "a.searchConnector-ms",
            "a.mobileconfig",
            "a.js",
        ] {
            assert!(save_name(n).unwrap().made_safe, "{n}");
        }
        assert!(!save_name("a.svg").unwrap().made_safe);
    }
}
