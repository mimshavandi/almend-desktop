//! Dictation, stage 1 of voice (ADR-0026 §1, §2.1, §4): speech models from the speech
//! catalogue, and the `almend-whisper` helper that turns a clip into text.
//!
//! - The webview captures audio only while the person dictates and sends one clip, 16 kHz
//!   mono `f32`, as a raw IPC body. The text goes back into the composer; nothing is sent.
//! - The helper is a separate bundled program (whisper.cpp can't share llama.cpp's ggml in
//!   one binary). It is started on the first dictation and stopped after [`IDLE`]; it ends
//!   with the app because its input closes. On macOS it runs under a deny-by-default sandbox
//!   profile: no network, reads only the system libraries, itself and the two model files.
//! - Audio is never kept: the clip is cleared once the helper has it, the helper clears its
//!   copy once heard, and neither audio nor text is logged.

use crate::commands::AppStateRef;
use crate::error::{IpcError, IpcResult};
use dn_models::speech::{self, SpeechCatalog, SpeechEntry};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The helper stops after this long without a dictation.
pub const IDLE: Duration = Duration::from_secs(5 * 60);

/// The helper's file name on this OS.
pub const HELPER: &str = if cfg!(windows) {
    "almend-whisper.exe"
} else {
    "almend-whisper"
};

/// The dictation lengths the person can choose (Settings › Voice), in seconds.
pub const MAX_SECONDS_CHOICES: [u32; 4] = [30, 60, 120, 300];

/// The languages offered besides "Detect automatically" (Whisper's codes).
pub const LANGUAGES: [&str; 18] = [
    "ar", "de", "en", "es", "fa", "fr", "hi", "it", "ja", "ko", "nl", "pl", "pt", "ru", "sv", "tr",
    "uk", "zh",
];

/// Settings › Voice. Stored in the app's settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    /// The mic button in the composer. `None`: on once a speech model is ready.
    pub dictation: Option<bool>,
    /// The speech model; `None`: the recommended one for this computer.
    pub model: Option<String>,
    /// A Whisper language code, or `None` to detect the language.
    pub language: Option<String>,
    /// Close the mic when the window loses focus.
    pub close_on_blur: bool,
    /// The longest dictation, in seconds.
    pub max_seconds: u32,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            dictation: None,
            model: None,
            language: None,
            close_on_blur: true,
            max_seconds: 60,
        }
    }
}

impl VoiceSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !MAX_SECONDS_CHOICES.contains(&self.max_seconds) {
            return Err("Choose one of the offered dictation lengths.".into());
        }
        if let Some(l) = &self.language
            && !LANGUAGES.contains(&l.as_str())
        {
            return Err(format!("`{l}` isn't one of the offered languages."));
        }
        if let Some(m) = &self.model
            && SpeechCatalog::builtin().get(m).is_none()
        {
            return Err(format!("`{m}` isn't a speech model."));
        }
        Ok(())
    }
}

/// A speech model's download, for its card.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SpeechDownload {
    NotDownloaded,
    Downloading { done: u64, total: u64 },
    Verifying,
    Ready,
    Failed { message: String },
}

/// Whether a speech model suits this computer's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechFit {
    Ready,
    Caution,
    WontFit,
}

#[derive(Clone, Debug, Serialize)]
pub struct SpeechModelRow {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub memory_mb: u32,
    pub license: String,
    pub model_card: String,
    pub recommended: bool,
    pub fit: SpeechFit,
    pub download: SpeechDownload,
}

#[derive(Clone, Debug, Serialize)]
pub struct VoiceStatus {
    pub settings: VoiceSettings,
    pub models: Vec<SpeechModelRow>,
    /// The model dictation uses now, if it's downloaded (with the voice detector).
    pub active_model: Option<String>,
    /// The mic button shows: the setting, or on once a model is ready.
    pub dictation_on: bool,
    /// Why dictation can't run on this copy of Almend at all, in words for the person.
    pub problem: Option<String>,
    pub languages: Vec<String>,
    pub max_seconds_choices: Vec<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Transcript {
    /// What was heard; empty when nothing was.
    pub text: String,
}

/// Memory fit, from the model's own memory figure: it should use at most a quarter of the
/// computer's memory, and can't have more than half (the chat model needs the rest).
pub fn fit(memory_mb: u32, total_ram: u64) -> SpeechFit {
    let need = u64::from(memory_mb) * 1024 * 1024;
    if need > total_ram / 2 {
        SpeechFit::WontFit
    } else if need > total_ram / 4 {
        SpeechFit::Caution
    } else {
        SpeechFit::Ready
    }
}

struct Running {
    model_id: String,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// The speech models and the helper. One per app.
pub struct Voice {
    catalog: SpeechCatalog,
    dir: PathBuf,
    helper: Option<PathBuf>,
    total_ram: u64,
    downloads: Mutex<HashMap<String, SpeechDownload>>,
    /// The helper process, for stopping it (kept apart from its pipes so Cancel can stop it
    /// while a dictation waits on them).
    child: Mutex<Option<Child>>,
    io: Mutex<Option<Running>>,
    last_used: Mutex<Instant>,
    /// Files whose full SHA-256 matched this run, held open with their identity. Before each
    /// helper start the identity is compared again, by the held handle and by the path; a
    /// change means hashing again (ADR-0026 §10).
    verified: Mutex<HashMap<PathBuf, Held>>,
    /// Held while a file is hashed: a dictation that needs a file being hashed in the
    /// background waits for that hash instead of starting a second one.
    hashing: Mutex<()>,
    /// Tests: how many times a file was hashed, and a hook run after each hash.
    #[cfg(test)]
    hashes: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    after_hash: Mutex<Option<Box<dyn Fn() + Send>>>,
}

/// A speech file that was hashed, held open for the run so its identity can be compared.
struct Held {
    /// Kept open: on Windows it denies writes and deletes while held.
    file: std::fs::File,
    id: FileId,
}

impl Held {
    /// The held file is unchanged, and the path still names that same file.
    fn unchanged(&self, path: &Path) -> bool {
        let by_handle = self.file.metadata().map(|m| FileId::of(&m));
        let by_path = std::fs::metadata(path).map(|m| FileId::of(&m));
        matches!((by_handle, by_path), (Ok(a), Ok(b)) if a == self.id && b == self.id)
    }
}

/// What identifies a file's content without reading it: length, modification and change
/// times, and the file itself (device and inode). Windows has no stable file id in std;
/// there the held handle denies writes and deletes instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileId {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    unix: (u64, u64, i64, i64),
    #[cfg(windows)]
    created: Option<std::time::SystemTime>,
}

impl FileId {
    fn of(m: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: m.len(),
            modified: m.modified().ok(),
            #[cfg(unix)]
            unix: (m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
            #[cfg(windows)]
            created: m.created().ok(),
        }
    }
}

/// Opens a speech file for hashing and holding. On Windows others may read it but not
/// write, rename or delete it while it's held.
fn open_held(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        o.share_mode(FILE_SHARE_READ);
    }
    o.open(path)
}

fn sha256_hex(f: &mut std::fs::File) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// How long after launch the background hash starts, so it doesn't compete with startup.
const PREWARM_DELAY: Duration = Duration::from_secs(10);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The helper next to this program's executable (macOS `Contents/MacOS`, the .deb's
/// `/usr/bin`, the Windows install folder; `target/<profile>` in development).
pub fn helper_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join(HELPER)))
        .filter(|p| p.is_file())
}

impl Voice {
    pub fn new(models_dir: PathBuf, helper: Option<PathBuf>) -> Self {
        Self {
            catalog: SpeechCatalog::builtin(),
            dir: models_dir,
            helper,
            total_ram: dn_models::total_ram(),
            downloads: Mutex::new(HashMap::new()),
            child: Mutex::new(None),
            io: Mutex::new(None),
            last_used: Mutex::new(Instant::now()),
            verified: Mutex::new(HashMap::new()),
            hashing: Mutex::new(()),
            #[cfg(test)]
            hashes: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            after_hash: Mutex::new(None),
        }
    }

    /// Hashes the speech model dictation would use, and the voice detector, on a background
    /// thread shortly after launch, so the first dictation doesn't wait for it (ADR-0026
    /// §10). Only when dictation is on and the model is downloaded. A failure is logged
    /// here and reported again by the dictation that needs the file.
    pub fn prewarm(self: Arc<Self>, s: &VoiceSettings) {
        self.prewarm_after(s, PREWARM_DELAY);
    }

    fn prewarm_after(
        self: Arc<Self>,
        s: &VoiceSettings,
        delay: Duration,
    ) -> Option<std::thread::JoinHandle<()>> {
        if !self.status(s).dictation_on {
            return None;
        }
        let e = self.active(s).cloned()?;
        let spawned = std::thread::Builder::new()
            .name("speech-prewarm".into())
            .spawn(move || {
                std::thread::sleep(delay);
                for f in [&self.catalog.vad, &e] {
                    if let Err(err) = self.check_file(f) {
                        tracing::warn!("speech prewarm of `{}`: {}", f.id, err.message);
                    }
                }
            });
        spawned
            .inspect_err(|err| tracing::warn!("speech prewarm didn't start: {err}"))
            .ok()
    }

    fn ready(&self, e: &SpeechEntry) -> bool {
        speech::is_ready(e, &self.dir)
    }

    fn download_state(&self, e: &SpeechEntry) -> SpeechDownload {
        if let Some(d) = lock(&self.downloads).get(&e.id)
            && *d != SpeechDownload::Ready
        {
            return d.clone();
        }
        if self.ready(e) && self.ready(&self.catalog.vad) {
            SpeechDownload::Ready
        } else {
            SpeechDownload::NotDownloaded
        }
    }

    /// The model dictation uses: the chosen one, else the recommended one; `None` when it
    /// (or the voice detector) isn't downloaded.
    fn active(&self, s: &VoiceSettings) -> Option<&SpeechEntry> {
        let e = match &s.model {
            Some(id) => self.catalog.get(id)?,
            None => self.catalog.recommended_for(self.total_ram)?,
        };
        (self.ready(e) && self.ready(&self.catalog.vad)).then_some(e)
    }

    pub fn status(&self, s: &VoiceSettings) -> VoiceStatus {
        let recommended = self.catalog.recommended_for(self.total_ram).map(|e| &e.id);
        let models = self
            .catalog
            .models
            .iter()
            .map(|e| SpeechModelRow {
                id: e.id.clone(),
                name: e.name.clone(),
                size: e.size,
                memory_mb: e.memory_mb,
                license: e.license.clone(),
                model_card: format!("https://huggingface.co/{}", e.repo),
                recommended: Some(&e.id) == recommended,
                fit: fit(e.memory_mb, self.total_ram),
                download: self.download_state(e),
            })
            .collect();
        let active = self.active(s).map(|e| e.id.clone());
        VoiceStatus {
            dictation_on: s.dictation.unwrap_or(active.is_some()),
            active_model: active,
            settings: s.clone(),
            models,
            problem: self.helper.is_none().then(|| {
                "The speech helper (almend-whisper) isn't installed with this copy of Almend, so dictation isn't available.".to_owned()
            }),
            languages: LANGUAGES.iter().map(|l| (*l).to_owned()).collect(),
            max_seconds_choices: MAX_SECONDS_CHOICES.to_vec(),
        }
    }

    fn set_download(&self, id: &str, d: SpeechDownload) {
        lock(&self.downloads).insert(id.to_owned(), d);
    }

    /// Downloads model `id` and, if it isn't there yet, the voice detector. Only from the
    /// person's click (the card's "Download model").
    pub async fn download(self: Arc<Self>, id: &str) -> Result<(), String> {
        let Some(e) = self.catalog.get(id).cloned() else {
            return Err(format!("`{id}` isn't a speech model."));
        };
        if fit(e.memory_mb, self.total_ram) == SpeechFit::WontFit {
            return Err(format!(
                "{} needs more memory than this computer has.",
                e.name
            ));
        }
        if matches!(
            lock(&self.downloads).get(id),
            Some(SpeechDownload::Downloading { .. } | SpeechDownload::Verifying)
        ) {
            return Ok(());
        }
        self.set_download(
            id,
            SpeechDownload::Downloading {
                done: 0,
                total: e.size,
            },
        );
        let result = self.pull_both(&e).await;
        match &result {
            Ok(()) => self.set_download(id, SpeechDownload::Ready),
            Err(message) => self.set_download(
                id,
                SpeechDownload::Failed {
                    message: message.clone(),
                },
            ),
        }
        result
    }

    async fn pull_both(self: &Arc<Self>, e: &SpeechEntry) -> Result<(), String> {
        let client =
            dn_models::download::client().map_err(|e| crate::local::download_error_message(&e))?;
        let vad = self.catalog.vad.clone();
        let total = e.size + if self.ready(&vad) { 0 } else { vad.size };
        let mut before = 0;
        for part in [&vad, e] {
            if self.ready(part) {
                continue;
            }
            let this = Arc::clone(self);
            let (id, offset) = (e.id.clone(), before);
            let mut progress = move |done: u64, part_total: u64| {
                let state = if done >= part_total && offset + done >= total {
                    SpeechDownload::Verifying
                } else {
                    SpeechDownload::Downloading {
                        done: offset + done,
                        total,
                    }
                };
                this.set_download(&id, state);
            };
            speech::pull(&client, part, &self.dir, &mut progress)
                .await
                .map_err(|err| {
                    tracing::warn!("speech download of `{}` failed: {err}", part.id);
                    crate::local::download_error_message(&err)
                })?;
            before += part.size;
        }
        Ok(())
    }

    /// Kills the helper first, without waiting for its pipes: a dictation waiting on them
    /// holds `io` until the helper answers, and the kill is what ends that wait (its read
    /// then fails and it clears `io` itself).
    fn stop(&self) {
        if let Some(mut c) = lock(&self.child).take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        match self.io.try_lock() {
            Ok(mut io) => *io = None,
            Err(std::sync::TryLockError::Poisoned(p)) => *p.into_inner() = None,
            Err(std::sync::TryLockError::WouldBlock) => {}
        }
    }

    /// Stops the helper mid-dictation ("Cancel").
    pub fn cancel(&self) {
        self.stop();
    }

    /// The command that starts the helper for `model`.
    fn command(&self, helper: &Path, model: &Path, vad: &Path) -> Command {
        #[cfg(target_os = "macos")]
        let mut cmd = {
            // Real paths: the profile matches the files the kernel opens.
            let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            let (h, m, v) = (real(helper), real(model), real(vad));
            let profile = dn_sandbox::macos_profile(
                std::slice::from_ref(&h),
                &[m.clone(), v.clone()],
                &[],
                None,
            );
            let mut c = Command::new(dn_sandbox::SANDBOX_EXEC);
            c.arg("-p")
                .arg(profile)
                .arg(&h)
                .arg("--model")
                .arg(&m)
                .arg("--vad")
                .arg(&v);
            c
        };
        #[cfg(not(target_os = "macos"))]
        let mut cmd = {
            let mut c = Command::new(helper);
            c.arg("--model").arg(model).arg("--vad").arg(vad);
            c
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // whisper.cpp's own log lines (timings, model details) are dropped.
            .stderr(Stdio::null());
        cmd
    }

    /// The helper loads only files whose full SHA-256 matches the catalogue. A file hashed
    /// earlier this run is checked again by its identity, and hashed again if it changed.
    fn check_file(&self, e: &SpeechEntry) -> IpcResult<()> {
        let path = e.path(&self.dir);
        let unreadable = |err: std::io::Error| {
            tracing::warn!("speech model `{}` unreadable: {err}", e.id);
            IpcError::new("no_speech_model", "Download a speech model to dictate")
        };
        let _hashing = lock(&self.hashing);
        if let Some(held) = lock(&self.verified).get(&path)
            && held.unchanged(&path)
        {
            return Ok(());
        }
        lock(&self.verified).remove(&path);
        // A file written to while it's hashed is hashed again, a few times at most.
        let mut attempts = 0;
        let (held, sum) = loop {
            let mut file = open_held(&path).map_err(unreadable)?;
            let before = FileId::of(&file.metadata().map_err(unreadable)?);
            let sum = sha256_hex(&mut file).map_err(unreadable)?;
            #[cfg(test)]
            {
                self.hashes
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if let Some(hook) = lock(&self.after_hash).as_ref() {
                    hook();
                }
            }
            let held = Held { file, id: before };
            attempts += 1;
            if held.unchanged(&path) || attempts == 3 {
                break (held, sum);
            }
        };
        if !sum.eq_ignore_ascii_case(&e.sha256) {
            let mut marker = path.into_os_string();
            marker.push(".sha256");
            let _ = std::fs::remove_file(marker);
            return Err(IpcError::new(
                "voice_failed",
                format!(
                    "Couldn't turn speech into text. {} didn't match its checksum, so it won't be used. Download it again in Settings › Voice.",
                    e.name
                ),
            ));
        }
        if !held.unchanged(&path) {
            // Still changing after three tries.
            return Err(IpcError::new(
                "voice_failed",
                format!(
                    "Couldn't turn speech into text. {} changed while it was checked. Try again.",
                    e.name
                ),
            ));
        }
        lock(&self.verified).insert(path, held);
        Ok(())
    }

    fn start(&self, e: &SpeechEntry) -> IpcResult<()> {
        let helper = self.helper.as_deref().ok_or_else(|| {
            IpcError::new(
                "voice_unavailable",
                "The speech helper (almend-whisper) isn't installed with this copy of Almend.",
            )
        })?;
        self.check_file(&self.catalog.vad)?;
        self.check_file(e)?;
        let mut child = self
            .command(
                helper,
                &e.path(&self.dir),
                &self.catalog.vad.path(&self.dir),
            )
            .spawn()
            .map_err(|err| {
                tracing::warn!("speech helper didn't start: {err}");
                IpcError::new(
                    "voice_failed",
                    "Couldn't turn speech into text. The speech helper didn't start.",
                )
            })?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Err(IpcError::new(
                "voice_failed",
                "Couldn't turn speech into text. The speech helper didn't start.",
            ));
        };
        *lock(&self.child) = Some(child);
        *lock(&self.io) = Some(Running {
            model_id: e.id.clone(),
            stdin,
            stdout: BufReader::new(stdout),
        });
        Ok(())
    }

    /// Turns one clip into text. Blocking: call it off the async runtime.
    pub fn transcribe(&self, s: &VoiceSettings, pcm: &[f32]) -> IpcResult<Transcript> {
        let e = self.active(s).cloned().ok_or_else(|| {
            IpcError::new("no_speech_model", "Download a speech model to dictate")
        })?;
        let running = lock(&self.io).as_ref().map(|r| r.model_id.clone());
        if running.as_deref() != Some(&e.id) {
            self.stop();
            self.start(&e)?;
        }
        *lock(&self.last_used) = Instant::now();
        let mut io = lock(&self.io);
        let Some(r) = io.as_mut() else {
            return Err(IpcError::new("cancelled", "Dictation cancelled"));
        };
        let sent = dn_whisper::write_request(&mut r.stdin, s.language.as_deref(), pcm)
            .and_then(|()| r.stdin.flush().map_err(Into::into));
        let reply = sent.and_then(|()| dn_whisper::read_reply(&mut r.stdout));
        *lock(&self.last_used) = Instant::now();
        match reply {
            Ok(dn_whisper::Reply::Text { text }) => self.answered(&mut io, text),
            Ok(dn_whisper::Reply::Error { message }) => {
                drop(io);
                self.stop();
                tracing::warn!("speech helper: {message}");
                Err(IpcError::new(
                    "voice_failed",
                    format!("Couldn't turn speech into text. {}", capitalise(&message)),
                ))
            }
            Err(err) => {
                drop(io);
                // Cancel stops the helper, so its pipe closes here: that isn't a failure.
                let cancelled = lock(&self.child).is_none();
                self.stop();
                if cancelled {
                    return Err(IpcError::new("cancelled", "Dictation cancelled"));
                }
                tracing::warn!("speech helper: {err}");
                Err(IpcError::new(
                    "voice_failed",
                    "Couldn't turn speech into text. The speech helper stopped.",
                ))
            }
        }
    }

    /// The helper answered. If Cancel came between its answer and now, the helper is gone
    /// but its pipes are still here: drop them, so the next dictation starts a new helper
    /// instead of failing once as cancelled.
    fn answered(&self, io: &mut Option<Running>, text: String) -> IpcResult<Transcript> {
        if lock(&self.child).is_none() {
            *io = None;
            return Err(IpcError::new("cancelled", "Dictation cancelled"));
        }
        Ok(Transcript { text })
    }

    /// Stops the helper if no dictation has used it for [`IDLE`].
    pub fn stop_if_idle(&self) {
        // A dictation in progress holds `io`; it isn't idle then.
        let busy = matches!(self.io.try_lock(), Err(std::sync::TryLockError::WouldBlock));
        if !busy && lock(&self.last_used).elapsed() >= IDLE && lock(&self.child).is_some() {
            self.stop();
        }
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect::<String>() + ".",
        None => String::new(),
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.stop();
    }
}

type VoiceRef<'a> = tauri::State<'a, Arc<Voice>>;

fn settings_of(state: &AppStateRef<'_>) -> IpcResult<VoiceSettings> {
    Ok(state.settings()?.voice)
}

#[tauri::command]
pub async fn voice_status(state: AppStateRef<'_>, voice: VoiceRef<'_>) -> IpcResult<VoiceStatus> {
    let s = settings_of(&state)?;
    Ok(voice.status(&s))
}

#[tauri::command]
pub async fn voice_set_settings(
    state: AppStateRef<'_>,
    voice: VoiceRef<'_>,
    settings: VoiceSettings,
) -> IpcResult<VoiceStatus> {
    settings.validate().map_err(IpcError::invalid)?;
    let mut all = state.settings()?;
    all.voice = settings.clone();
    state.save_settings(&all)?;
    Ok(voice.status(&settings))
}

#[tauri::command]
pub async fn voice_download(voice: VoiceRef<'_>, id: String) -> IpcResult<()> {
    let v = Arc::clone(voice.inner());
    // Runs on; the card follows it through `voice_status`.
    tauri::async_runtime::spawn(async move {
        let _ = v.download(&id).await;
    });
    Ok(())
}

#[tauri::command]
pub async fn voice_cancel(voice: VoiceRef<'_>) -> IpcResult<()> {
    voice.cancel();
    Ok(())
}

/// The clip, as the raw body: 16 kHz mono `f32`, little-endian.
#[tauri::command]
pub async fn voice_transcribe(
    request: tauri::ipc::Request<'_>,
    state: AppStateRef<'_>,
    voice: VoiceRef<'_>,
) -> IpcResult<Transcript> {
    let s = settings_of(&state)?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(IpcError::invalid("The clip must be sent as audio samples."));
    };
    let mut pcm = samples(bytes, s.max_seconds)?;
    let v = Arc::clone(voice.inner());
    let result = tauri::async_runtime::spawn_blocking(move || {
        let r = v.transcribe(&s, &pcm);
        // Audio isn't kept (ADR-0026 §4.2).
        pcm.fill(0.0);
        r
    })
    .await
    .map_err(|_| IpcError::new("internal", "Something went wrong. Try again."))?;
    let v = Arc::clone(voice.inner());
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(IDLE).await;
        v.stop_if_idle();
    });
    result
}

/// The samples in a raw body, refused if it isn't whole samples or is longer than the
/// dictation limit (with a second's grace for the last buffer).
fn samples(bytes: &[u8], max_seconds: u32) -> IpcResult<Vec<f32>> {
    let cap = (max_seconds as usize + 1) * dn_whisper::SAMPLE_RATE as usize;
    if !bytes.len().is_multiple_of(4) {
        return Err(IpcError::invalid("The clip isn't whole audio samples."));
    }
    if bytes.len() / 4 > cap.min(dn_whisper::MAX_SAMPLES) {
        return Err(IpcError::invalid(
            "The clip is longer than the dictation limit.",
        ));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn settings_are_checked() {
        assert!(VoiceSettings::default().validate().is_ok());
        let bad = |f: fn(&mut VoiceSettings)| {
            let mut s = VoiceSettings::default();
            f(&mut s);
            s.validate().is_err()
        };
        assert!(bad(|s| s.max_seconds = 45));
        assert!(bad(|s| s.language = Some("xx".into())));
        assert!(bad(|s| s.model = Some("../x".into())));
        let ok = VoiceSettings {
            language: Some("de".into()),
            model: Some("whisper-small-q5_1".into()),
            max_seconds: 300,
            ..Default::default()
        };
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn fit_follows_memory() {
        assert_eq!(fit(400, 8 * GIB), SpeechFit::Ready);
        assert_eq!(fit(1600, 8 * GIB), SpeechFit::Ready);
        assert_eq!(fit(1600, 4 * GIB), SpeechFit::Caution);
        assert_eq!(fit(1600, 2 * GIB), SpeechFit::WontFit);
    }

    #[test]
    fn a_clip_is_whole_samples_within_the_limit() {
        let one = 0.5f32.to_le_bytes();
        assert_eq!(samples(&one, 30).unwrap(), [0.5]);
        assert!(samples(&one[..3], 30).is_err());
        let long = vec![0u8; 32 * 16_000 * 4];
        assert!(samples(&long, 30).is_err());
        assert!(samples(&long, 60).is_ok());
    }

    #[test]
    fn nothing_downloaded_means_no_model_and_no_dictation() {
        let dir = std::env::temp_dir().join(format!("dn-voice-{}", std::process::id()));
        let v = Voice::new(dir, None);
        let s = v.status(&VoiceSettings::default());
        assert!(s.active_model.is_none());
        assert!(!s.dictation_on);
        assert!(s.problem.is_some(), "no helper is said in words");
        assert!(
            s.models
                .iter()
                .all(|m| m.download == SpeechDownload::NotDownloaded)
        );
        assert_eq!(s.models.iter().filter(|m| m.recommended).count(), 1);
        let e = v.transcribe(&VoiceSettings::default(), &[0.0]).unwrap_err();
        assert_eq!(e.code, "no_speech_model");
    }

    /// A model file that doesn't match the catalogue's SHA-256 never reaches the helper.
    #[test]
    fn a_model_that_fails_its_checksum_is_never_loaded() {
        let dir = std::env::temp_dir().join(format!("dn-voice-sum-{}", std::process::id()));
        let cat = SpeechCatalog::builtin();
        for e in [&cat.models[0], &cat.vad] {
            let p = e.path(&dir);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"tampered").unwrap();
        }
        // A helper path that would fail loudly if it were ever started.
        let v = Voice::new(
            dir.clone(),
            Some(PathBuf::from("/nonexistent/almend-whisper")),
        );
        let e = v.start(&cat.models[0]).unwrap_err();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(e.code, "voice_failed");
        assert!(e.message.contains("checksum"), "{}", e.message);
        assert!(lock(&v.child).is_none());
    }

    /// Cancel right after the helper answered: the stale pipes go, and the answer is dropped.
    #[cfg(unix)]
    #[test]
    fn a_cancel_after_the_answer_resets_the_pipes() {
        let dir = std::env::temp_dir().join(format!("dn-voice-late-{}", std::process::id()));
        let v = Voice::new(dir, None);
        let mut child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        *lock(&v.child) = Some(child);
        let mut io = Some(Running {
            model_id: "x".into(),
            stdin,
            stdout: BufReader::new(stdout),
        });
        // While the helper runs, its answer is kept.
        assert_eq!(v.answered(&mut io, "hi".into()).unwrap().text, "hi");
        assert!(io.is_some());
        v.cancel();
        let e = v.answered(&mut io, "hi".into()).unwrap_err();
        assert_eq!(e.code, "cancelled");
        assert!(io.is_none(), "the next dictation starts a new helper");
    }

    /// Cancel doesn't wait for the helper's answer: with a dictation blocked reading a
    /// helper that never answers, it returns at once and the dictation ends as cancelled.
    #[cfg(unix)]
    #[test]
    fn cancel_ends_a_dictation_waiting_on_the_helper() {
        let dir = std::env::temp_dir().join(format!("dn-voice-cancel-{}", std::process::id()));
        let v = Arc::new(Voice::new(dir, None));
        let mut child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        *lock(&v.child) = Some(child);
        *lock(&v.io) = Some(Running {
            model_id: "x".into(),
            stdin,
            stdout: BufReader::new(stdout),
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let waiting = Arc::clone(&v);
        let reader = std::thread::spawn(move || {
            let mut io = lock(&waiting.io);
            tx.send(()).unwrap();
            let r = dn_whisper::read_reply(&mut io.as_mut().unwrap().stdout);
            drop(io);
            r.is_err()
        });
        rx.recv().unwrap();
        // The reader now holds `io` and is blocked on the helper.
        let t = Instant::now();
        v.cancel();
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "cancel waited {:?}",
            t.elapsed()
        );
        assert!(lock(&v.child).is_none());
        // The reader's wait ended too (the pipe closed with the helper), with an error.
        assert!(reader.join().unwrap());
    }

    /// The real helper with a stand-in model: it starts (under the sandbox profile on macOS),
    /// answers through the framing, and says why the model can't load. Needs the helper
    /// built in the workspace's `target/debug` (`cargo build -p almend-whisper`). Without
    /// it the test is skipped, and fails instead when `DN_REQUIRE_SPEECH_HELPER` is set.
    /// (Not found from the test binary's own path: newer Cargo puts test binaries under
    /// `target/debug/build/…/out/`, where an earlier lookup never found the helper.)
    #[test]
    fn the_helper_runs_and_reports_a_bad_model() {
        let target = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target")));
        let helper = target.join("debug").join(HELPER);
        if !helper.is_file() {
            assert!(
                std::env::var_os("DN_REQUIRE_SPEECH_HELPER").is_none(),
                "no speech helper at {}: run `cargo build -p almend-whisper`",
                helper.display()
            );
            eprintln!("skipped: no speech helper at {}", helper.display());
            return;
        }
        let dir = std::env::temp_dir().join(format!("dn-voice-helper-{}", std::process::id()));
        // Not a model, but with a matching checksum: the helper must say it can't load
        // it, not crash or hang.
        let fake: String = {
            use sha2::{Digest, Sha256};
            Sha256::digest(b"not a model")
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        let mut cat = SpeechCatalog::builtin();
        for e in std::iter::once(&mut cat.vad).chain(cat.models.iter_mut()) {
            e.sha256 = fake.clone();
            e.size = 11;
        }
        for e in [&cat.models[0], &cat.vad] {
            let p = e.path(&dir);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"not a model").unwrap();
        }
        let m = cat.models[0].clone();
        let mut v = Voice::new(dir.clone(), Some(helper));
        v.catalog = cat;
        let r = v.start(&m).map(|()| {
            let mut io = lock(&v.io);
            let r = io.as_mut().unwrap();
            dn_whisper::write_request(&mut r.stdin, None, &[0.0; 160]).unwrap();
            dn_whisper::read_reply(&mut r.stdout)
        });
        v.stop();
        let _ = std::fs::remove_dir_all(&dir);
        match r.unwrap() {
            Ok(dn_whisper::Reply::Error { message }) => {
                assert!(message.contains("couldn't be loaded"), "{message}")
            }
            other => panic!("expected the model error, got {other:?}"),
        }
    }

    const BODY: &[u8] = b"model bytes";

    /// A voice with the first model and the voice detector downloaded (fake bytes with
    /// matching checksums), in a folder of its own.
    fn fixture(name: &str) -> (Arc<Voice>, PathBuf, SpeechEntry) {
        let dir = std::env::temp_dir().join(format!("dn-voice-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sum: String = {
            use sha2::{Digest, Sha256};
            Sha256::digest(BODY)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        let mut cat = SpeechCatalog::builtin();
        for e in std::iter::once(&mut cat.vad).chain(cat.models.iter_mut()) {
            e.sha256 = sum.clone();
            e.size = BODY.len() as u64;
        }
        for e in [&cat.models[0], &cat.vad] {
            let p = e.path(&dir);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, BODY).unwrap();
            let mut m = p.into_os_string();
            m.push(".sha256");
            std::fs::write(m, &sum).unwrap();
        }
        let m = cat.models[0].clone();
        let mut v = Voice::new(dir.clone(), None);
        v.catalog = cat;
        (Arc::new(v), dir, m)
    }

    fn hashes(v: &Voice) -> usize {
        v.hashes.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn settings_for(m: &SpeechEntry, on: bool) -> VoiceSettings {
        VoiceSettings {
            model: Some(m.id.clone()),
            dictation: Some(on),
            ..VoiceSettings::default()
        }
    }

    #[test]
    fn prewarm_hashes_each_file_once_and_only_when_dictation_is_on() {
        let (v, dir, m) = fixture("prewarm");
        assert!(
            Arc::clone(&v)
                .prewarm_after(&settings_for(&m, false), Duration::ZERO)
                .is_none()
        );
        assert_eq!(hashes(&v), 0);

        Arc::clone(&v)
            .prewarm_after(&settings_for(&m, true), Duration::ZERO)
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(hashes(&v), 2, "the model and the voice detector");
        // The first dictation, and the next, use this run's hashes.
        assert!(v.check_file(&m).is_ok());
        assert!(v.check_file(&v.catalog.vad).is_ok());
        assert_eq!(hashes(&v), 2);

        let p = m.path(&dir);
        let tmp = dir.join("swap");
        std::fs::write(&tmp, b"evil bytes!").unwrap();
        // On Windows the held handle refuses the swap itself.
        #[cfg(windows)]
        {
            let e = std::fs::rename(&tmp, &p).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied, "{e}");
            assert!(v.check_file(&m).is_ok());
            assert_eq!(hashes(&v), 2);
        }
        // Swapped for other bytes of the same length: hashed again, and refused.
        #[cfg(unix)]
        {
            std::fs::rename(&tmp, &p).unwrap();
            let e = v.check_file(&m).unwrap_err();
            assert!(
                e.message.contains("didn't match its checksum"),
                "{}",
                e.message
            );
            assert_eq!(hashes(&v), 3);
            // Put back: hashed again, and accepted.
            std::fs::write(&tmp, BODY).unwrap();
            std::fs::rename(&tmp, &p).unwrap();
            assert!(v.check_file(&m).is_ok());
            assert_eq!(hashes(&v), 4);
        }
        drop(v);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dictation_during_the_prewarm_waits_for_its_hash() {
        let (v, dir, m) = fixture("wait");
        // Each hash takes a while, so the dictation arrives while the prewarm is hashing.
        *lock(&v.after_hash) = Some(Box::new(|| std::thread::sleep(Duration::from_millis(200))));
        let prewarm = Arc::clone(&v)
            .prewarm_after(&settings_for(&m, true), Duration::ZERO)
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(v.check_file(&m).is_ok());
        prewarm.join().unwrap();
        assert_eq!(
            hashes(&v),
            2,
            "the dictation waited instead of hashing again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // On Windows the held handle denies the write itself.
    #[cfg(unix)]
    #[test]
    fn rewriting_the_held_file_in_place_means_hashing_again() {
        let (v, dir, m) = fixture("inplace");
        assert!(v.check_file(&m).is_ok());
        assert_eq!(hashes(&v), 1);
        let p = m.path(&dir);
        let inode = {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(&p).unwrap().ino()
        };
        std::thread::sleep(Duration::from_millis(20));
        // Same file, same bytes, written in place: its times change.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .and_then(|mut f| std::io::Write::write_all(&mut f, BODY))
            .unwrap();
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(std::fs::metadata(&p).unwrap().ino(), inode);
        }
        assert!(v.check_file(&m).is_ok());
        assert_eq!(hashes(&v), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_keeps_changing_is_refused_after_three_hashes() {
        let (v, dir, m) = fixture("changing");
        let p = m.path(&dir);
        // Something writes to it during every hash.
        *lock(&v.after_hash) = Some(Box::new(move || {
            std::thread::sleep(Duration::from_millis(5));
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .open(&p)
                .and_then(|mut f| std::io::Write::write_all(&mut f, BODY));
        }));
        let e = v.check_file(&m).unwrap_err();
        assert!(
            e.message.contains("changed while it was checked"),
            "{}",
            e.message
        );
        assert_eq!(hashes(&v), 3);
        assert!(lock(&v.verified).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
