//! Local models (T-SHELL-07): the curated catalogue (`dn-models`), resumable verified
//! downloads with progress, fit status per row, and llama.cpp (`dn-inference`) as the
//! `ChatModel` behind `local:<catalogue id>`.
//!
//! Files live in `dn_models::download::default_models_dir()` (shared with the `dn` CLI, so a
//! model pulled there shows up here). One local model is loaded at a time.

use dn_core::chat::ChatModel;
use dn_core::model::{Capability, FitStatus, ModelRef};
use dn_core::{CoreError, RecoveryAction};
use dn_inference::{
    InferenceBackend, KvCacheQuant, LlamaCppBackend, LoadOptions, LoadedModel, ModelSpec,
    MoeOffload,
};
use dn_models::download::DownloadError;
use dn_models::{Catalog, CatalogEntry, FitReport, Gguf, Machine, ModelFootprint};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

/// The model check's results, in the models folder (#421).
const CHECKS_FILE: &str = ".model-checks.json";

/// A model that passed the check (#421). [`Checked::confirm`] right before loading makes
/// sure its files are still the ones checked.
struct Checked {
    name: String,
    path: PathBuf,
    origin: dn_models::check::Origin,
    key: dn_models::check::CheckKey,
    /// The original template to load it with (its SHA-256), when its own differs.
    template: Option<String>,
    /// SHA-256 of its own template as the check read it, when that is the one used. The engine
    /// verifies it at load (#616).
    checked_template: Option<String>,
}

/// What the engine verifies of a model's own template at load: nothing when the original is
/// handed over as text, else exactly what the check read, a hash or that there was none.
fn checked_template_of(
    original: &Option<String>,
    own_sha256: &Option<String>,
) -> Option<dn_inference::CheckedTemplate> {
    match (original, own_sha256) {
        (Some(_), _) => None,
        (None, Some(sha)) => Some(dn_inference::CheckedTemplate::Sha256(sha.clone())),
        (None, None) => Some(dn_inference::CheckedTemplate::Absent),
    }
}

impl Checked {
    /// [`confirm`](Self::confirm), and sets what the engine needs to load the model as checked:
    /// the original template, or the hash its own must have at load.
    fn confirm_load(&self, opts: &mut LoadOptions) -> Result<(), CoreError> {
        opts.chat_template = self.confirm()?;
        opts.checked_template = checked_template_of(&opts.chat_template, &self.checked_template);
        Ok(())
    }

    /// The chat template to load the model with: `Some(original)` when its own differs from
    /// the original, `None` for its own. Fails if a file changed after the check, or the
    /// original it needs is gone.
    fn confirm(&self) -> Result<Option<String>, CoreError> {
        if dn_models::check::still_same(&self.path, &self.origin, &self.key) {
            let Some(sha) = &self.template else {
                return Ok(None);
            };
            return self
                .origin
                .originals
                .as_deref()
                .and_then(|d| dn_models::check::read_original(d, sha))
                .map(Some)
                .ok_or_else(|| CoreError::ModelUnavailable {
                    user_message: format!(
                        "{}'s original chat template is missing, so it isn't used. Try again.",
                        self.name
                    ),
                    developer_message: format!(
                        "model check {}: original template {sha} not found",
                        self.path.display()
                    ),
                    recovery: vec![RecoveryAction::Retry {
                        after_seconds: None,
                    }],
                });
        }
        Err(CoreError::ModelUnavailable {
            user_message: format!(
                "{} changed while it was being checked, so it isn't used. Try again.",
                self.name
            ),
            developer_message: format!(
                "model check {}: changed after the check",
                self.path.display()
            ),
            recovery: vec![RecoveryAction::Retry {
                after_seconds: None,
            }],
        })
    }
}

/// The catalogue id in `local:<id>`, if `model` is a local model.
pub fn catalogue_id(model: &ModelRef) -> Option<&str> {
    match model {
        ModelRef::Local { model_id } => Some(model_id.as_str()),
        _ => None,
    }
}

/// Where a catalogue model is (design-system §4, Download row).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DownloadState {
    NotDownloaded,
    /// Waiting to start. `resuming`: a partial file is re-checked first.
    Queued {
        resuming: bool,
    },
    Downloading {
        done: u64,
        total: u64,
        /// Smoothed over the last couple of seconds; 0 until known.
        bytes_per_sec: u64,
    },
    Paused {
        done: u64,
        total: u64,
    },
    Verifying {
        total: u64,
    },
    Ready,
    Failed {
        message: String,
        done: u64,
        total: u64,
    },
}

/// Fit status shown on the row (Ready / Caution / Memory pressure / Won't fit).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FitView {
    pub status: FitStatus,
    /// From the file size alone (before download); exact once the GGUF header is read.
    pub estimated: bool,
    /// One line, user words.
    pub reason: String,
    pub suggested_quant: Option<String>,
    /// What it takes to run at the chat length below, in bytes: weights, the chat's working
    /// memory and overhead (the "Memory needed" of a file's details).
    pub need_bytes: u64,
    /// The chat length, in tokens, `need_bytes` is worked out for.
    pub n_ctx: u32,
    /// Part of the model runs on the processor instead of the graphics chip, to fit.
    pub split: bool,
}

/// Where a local model comes from (T-INF-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelOrigin {
    /// The built-in catalogue (downloadable from Settings).
    Catalog,
    /// Downloaded from Hugging Face by Almend or the `dn` CLI (`models_dir/hf/…`, verified).
    Hub,
    /// Found in the user's own Hugging Face cache; used in place, never changed.
    HfCache,
}

/// A model outside the catalogue: a Hub download or a Hugging Face cache file.
#[derive(Clone, Debug)]
pub struct External {
    pub entry: CatalogEntry,
    pub path: PathBuf,
    pub origin: ModelOrigin,
    pub card_url: String,
    /// The file's SHA-256 when it is known without reading the file (the download's manifest,
    /// the cache's blob name); `None` when it isn't.
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LocalModelRow {
    pub id: String,
    pub origin: ModelOrigin,
    /// On Almend's list: a catalogue model, including a catalogue file found on this computer
    /// (#1641). `false` for any other Hub download or cache file ("Not on list").
    pub on_list: bool,
    /// Hub and cache models: where the file is.
    pub location: Option<String>,
    pub model_ref: String,
    pub name: String,
    pub repo: String,
    pub quant: String,
    pub size: u64,
    pub params_b: f64,
    pub capabilities: Vec<Capability>,
    pub license: String,
    /// Missing, non-commercial or custom ("other") licence: the UI warns.
    pub license_warning: bool,
    pub card_url: String,
    pub notes: String,
    pub state: DownloadState,
    pub fit: FitView,
    /// What the model is for (T-INF-26): from the file once it's on disk, else from the
    /// catalogue; `None` when unknown.
    pub traits: Option<dn_models::kind::TraitsView>,
    /// Why "Remove" can't delete this model, in the user's words (#176); `None` when it can.
    pub remove_blocked: Option<String>,
    /// One of the models we recommend (#219): a "Recommended" chip on its row.
    pub recommended: bool,
    /// The search model for project files (#1667): built in, not something to choose, so its row
    /// has no "Recommended" chip and says what it is used for.
    pub built_in: bool,
    /// Removed, with Undo still possible (#176): the file goes when the undo window ends.
    /// Meanwhile the model isn't offered or loaded.
    pub removing: bool,
    /// Why the last removal failed, in the user's words (the file is still there).
    pub remove_error: Option<String>,
    /// On Almend's list of blocked models (#1248): it can't be used or downloaded, but stays
    /// listed and can be removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<BlockedView>,
}

/// Why a model is blocked, in the person's words.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BlockedView {
    pub reason: String,
    /// The day it was added (`YYYY-MM-DD`).
    pub listed: String,
}

/// How long a shown deletion can be confirmed.
const CACHE_PLAN_TTL: std::time::Duration = std::time::Duration::from_secs(300);

/// A deletion that was shown to the person and waits for their confirmation.
struct PendingRemoval {
    model: String,
    plan: dn_models::cache_remove::Removal,
    expires: Instant,
}

/// What deleting a Hugging Face cache model will do (the dialog).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CacheRemovalView {
    /// One-time token: the deletion takes it, and removes exactly this plan.
    pub token: String,
    /// The model's files.
    pub files: Vec<String>,
    /// The model's folder in the cache.
    pub folder: String,
    /// Bytes freed; a file another revision or repo of the cache uses isn't counted.
    pub freed: u64,
    /// Files kept because something else in the cache uses them.
    pub shared_kept: u32,
}

/// What a deletion freed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CacheDeleted {
    pub freed: u64,
    pub removed: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LocalModelEvent {
    Changed {
        row: Box<LocalModelRow>,
    },
    /// An external model went away (deleted, cache cleaned).
    Removed {
        id: String,
    },
}

type Sink = Arc<dyn Fn(LocalModelEvent) + Send + Sync>;

/// Called with a model's id when its download has finished and it is ready (see
/// [`LocalModels::on_ready`]).
type ReadyHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Progress callback handed to a fetch: (bytes done, bytes total).
pub type ProgressFn = Box<dyn FnMut(u64, u64) + Send>;

/// How a catalogue file is fetched. The app uses `dn_models::download::pull`; tests swap in
/// a scripted one.
pub type FetchFn = Arc<
    dyn Fn(
            CatalogEntry,
            PathBuf,
            ProgressFn,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<PathBuf, DownloadError>> + Send>,
        > + Send
        + Sync,
>;

fn pull_fetch() -> FetchFn {
    Arc::new(|entry, dir, mut progress| {
        Box::pin(async move {
            let client = dn_models::download::client()?;
            dn_models::download::pull(&client, &entry, &dir, &mut *progress).await
        })
    })
}

/// A running download. `generation` identifies it: callbacks and the finishing task of an
/// older (paused) run must not touch a newer one.
struct Task {
    generation: u64,
    handle: tauri::async_runtime::JoinHandle<()>,
}

/// A loaded model that is unloaded from its backend when its last user lets go. A switch
/// replaces the app's reference at once; a reply still streaming from the old model keeps it
/// until that reply ends, then its weights are freed (no copies pile up).
pub struct Resident<B: InferenceBackend> {
    model: Option<LoadedModel<B>>,
    /// When a reply last started or ended with this model (unix ms), for the Performance tab.
    last_used: Arc<AtomicU64>,
}

/// Stamps `last_used` when the reply it wraps ends or is dropped.
struct Stamped {
    inner: dn_core::chat::EventStream,
    last_used: Arc<AtomicU64>,
}

impl futures_core::Stream for Stamped {
    type Item = <dn_core::chat::EventStream as futures_core::Stream>::Item;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

impl Drop for Stamped {
    fn drop(&mut self) {
        self.last_used.store(unix_ms(), Ordering::Relaxed);
    }
}

impl<B: InferenceBackend> Resident<B> {
    pub fn new(model: LoadedModel<B>) -> Self {
        Self {
            model: Some(model),
            last_used: Arc::new(AtomicU64::new(unix_ms())),
        }
    }

    /// Unloads now and waits for it (used when nothing else holds the model).
    pub async fn unload_now(mut self) {
        if let Some(m) = self.model.take()
            && let Err(e) = m.unload().await
        {
            tracing::warn!("could not unload a local model: {e}");
        }
    }
}

impl<B: InferenceBackend> Resident<B> {
    fn loaded(&self) -> &LoadedModel<B> {
        self.model
            .as_ref()
            .expect("a Resident holds its model until dropped")
    }
}

impl<B: InferenceBackend> ChatModel for Resident<B> {
    fn chat(&self, req: dn_core::chat::ChatRequest) -> dn_core::chat::EventStream {
        self.last_used.store(unix_ms(), Ordering::Relaxed);
        Box::pin(Stamped {
            inner: self.loaded().chat(req),
            last_used: Arc::clone(&self.last_used),
        })
    }

    fn limits<'a>(
        &'a self,
        model: &'a dn_core::model::ModelRef,
    ) -> dn_core::chat::BoxFuture<'a, dn_core::chat::ModelLimits> {
        self.loaded().limits(model)
    }

    fn count_tokens(
        &self,
        req: &dn_core::chat::ChatRequest,
    ) -> Option<Result<u32, dn_core::CoreError>> {
        self.loaded().count_tokens(req)
    }
}

impl<B: InferenceBackend> Drop for Resident<B> {
    fn drop(&mut self) {
        if let Some(m) = self.model.take() {
            tauri::async_runtime::spawn(async move {
                if let Err(e) = m.unload().await {
                    tracing::warn!("could not unload a local model: {e}");
                }
            });
        }
    }
}

/// A loaded embedding model that is unloaded from its backend when its last user lets go,
/// like [`Resident`]: a project index or an add-on may still be embedding when the app
/// replaces the model or quits, and the model must then be freed when that ends, not leak.
pub struct ResidentEmbedding<B: InferenceBackend> {
    model: Option<LoadedModel<B>>,
}

impl<B: InferenceBackend> ResidentEmbedding<B> {
    fn new(model: LoadedModel<B>) -> Self {
        Self { model: Some(model) }
    }

    fn loaded(&self) -> &LoadedModel<B> {
        self.model
            .as_ref()
            .expect("a ResidentEmbedding holds its model until dropped")
    }

    pub fn handle(&self) -> &dn_inference::ModelHandle {
        self.loaded().handle()
    }

    pub fn backend(&self) -> &Arc<B> {
        self.loaded().backend()
    }

    pub async fn embed(&self, input: &[String]) -> dn_inference::Result<Vec<Vec<f32>>> {
        self.loaded().embed(input).await
    }

    /// Unloads now and waits for it (used when nothing else holds the model).
    pub async fn unload(mut self) -> dn_inference::Result<()> {
        match self.model.take() {
            Some(m) => m.unload().await,
            None => Ok(()),
        }
    }
}

impl<B: InferenceBackend> Drop for ResidentEmbedding<B> {
    fn drop(&mut self) {
        if let Some(m) = self.model.take() {
            tauri::async_runtime::spawn(async move {
                if let Err(e) = m.unload().await {
                    tracing::warn!("could not unload the embedding model: {e}");
                }
            });
        }
    }
}

/// The loaded embedding model: its id, the model, and its file's SHA-256 (the catalogue's;
/// `None` for a model from elsewhere).
type EmbeddingSlot<B> = (String, Arc<ResidentEmbedding<B>>, Option<String>);

/// A loaded chat model, for the Performance tab (#1694).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LoadedChatModel {
    pub id: String,
    pub name: String,
    pub quant: Option<String>,
    /// The model file's size, which the weights take in memory (an estimate: part may sit
    /// in a memory-mapped file or on the GPU).
    pub weights_bytes: u64,
    /// The attention cache at the loaded context and cache type, as the fit estimator counts
    /// it (an estimate). 0: not known (the file's header could not be read).
    pub kv_bytes: u64,
    pub n_ctx: u32,
    /// `gpu` (all on the graphics card or shared graphics), `cpu` (no graphics device) or
    /// `split` (some layers or experts in RAM). From the load options.
    pub placement: String,
    pub last_used_unix_ms: u64,
    /// A reply is being written with it.
    pub in_use: bool,
}

/// Why [`LocalModels::unload_chat`] left the model loaded. The `Display` text is for the person.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnloadError {
    #[error("That model isn't loaded.")]
    NotLoaded,
    #[error("{name} is answering. Stop the answer or wait for it to finish, then unload it.")]
    Busy { name: String },
    #[error("A model is loading or unloading. Try again in a moment.")]
    Loading,
}

struct LoadedMeta {
    id: String,
    name: String,
    quant: Option<String>,
    weights_bytes: u64,
    kv_bytes: u64,
    n_ctx: u32,
    placement: &'static str,
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The devices llama.cpp sees, with their total and free memory in bytes.
pub fn gpu_devices() -> Result<Vec<dn_inference::llamacpp::DeviceInfo>, CoreError> {
    LlamaCppBackend::devices().map_err(|e| CoreError::ModelUnavailable {
        user_message: "The computer's graphics devices couldn't be listed.".into(),
        developer_message: format!("list devices: {e}"),
        recovery: vec![],
    })
}

pub struct LocalModels<B: InferenceBackend = LlamaCppBackend> {
    dir: PathBuf,
    catalog: Catalog,
    /// The machine fits are computed for. Starts from RAM alone and gains the GPU once
    /// [`Self::set_compute`] has run (in the background, off the startup path).
    machine: Mutex<Machine>,
    state: Mutex<HashMap<String, DownloadState>>,
    fits: Mutex<HashMap<String, FitView>>,
    tasks: Mutex<HashMap<String, Task>>,
    /// One download per model at a time across pause/resume: a resumed run waits until the
    /// paused one has fully stopped (and released the file lock).
    model_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    next_generation: AtomicU64,
    fetch: FetchFn,
    sink: Mutex<Option<Sink>>,
    ready_hook: Mutex<Option<ReadyHook>>,
    backend: Arc<B>,
    /// Whether `dir` is the app's own default folder. A folder the user chose
    /// (`$DN_MODELS_DIR`) is never removed: "Delete all" deletes only our files in it.
    owns_dir: bool,
    /// Set at app exit ([`Self::close`]): no model loads after it.
    closed: AtomicBool,
    /// The one local model the app holds (others may live on briefly in running replies).
    loaded: tokio::sync::Mutex<Option<(String, Arc<Resident<B>>)>>,
    /// What the loaded chat model was loaded with, for [`Self::loaded_chat_models`]. Only
    /// read together with `loaded`: an entry whose id isn't the loaded one is stale.
    loaded_meta: Mutex<Option<LoadedMeta>>,
    /// The embedding model for knowledge search (#116), in its own slot so it never evicts
    /// the chat model, with the SHA-256 of its file (see [`Self::embedding_model`]).
    embedding: tokio::sync::Mutex<Option<EmbeddingSlot<B>>>,
    /// Hub downloads and Hugging Face cache models (see [`Self::refresh_externals`]).
    externals: Mutex<Vec<External>>,
    /// Ids an earlier version listed a found file under, and the catalogue id it has now that the file is
    /// adopted as that model (#1641): old id → current id (see [`Self::renamed_ids`]).
    renamed: Mutex<HashMap<String, String>>,
    /// The first scan for found files (started with the app) hasn't finished.
    scanning: AtomicBool,
    /// The user's Hugging Face cache, read for models to reuse; `None` = don't look (tests).
    hf_cache: Option<PathBuf>,
    /// Kind and tool support read from files on disk (T-INF-26), by model id.
    traits: Mutex<HashMap<String, dn_models::kind::ModelTraits>>,
    /// Results of the user-started tool-call check for "unknown" models (T-INF-26).
    probes: Mutex<crate::tool_probe::Store>,
    /// Cache models the person stopped using (kept in `hidden-models.json`), and the ones of
    /// them the last scan found, for the list where they can be used again.
    hidden: Mutex<crate::hidden_models::Hidden>,
    hidden_found: Mutex<Vec<crate::hidden_models::HiddenModel>>,
    /// Deletions the person has been shown (one-time token → plan): a cache model's files are
    /// deleted only by exactly such a plan, confirmed within [`CACHE_PLAN_TTL`].
    cache_plans: Mutex<HashMap<String, PendingRemoval>>,
    /// Results of the model check (#421), kept in the models folder so a model is hashed
    /// once, and again only when it changes.
    checks: Arc<dn_models::check::CheckCache>,
    /// Read original chat templates from the Hub when a copy's differs, and compare Hugging
    /// Face cache files with the Hub's listing (the app's instance; never in tests).
    check_online: bool,
    /// Models removed with Undo still possible (#176), each with the token of its removal so
    /// an old timer never finishes a later removal of the same model.
    removing: Mutex<HashMap<String, u64>>,
    /// The last failed removal per model, for its row.
    remove_errors: Mutex<HashMap<String, String>>,
    /// Almend's list of blocked models, as this build ships it (#1248).
    denylist: Mutex<crate::denylist::Status>,
    /// Where local models run (graphics card, shared graphics or processor), for the UI;
    /// `None` when not detected (tests).
    compute: Mutex<Option<dn_models::compute::Compute>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Total size of the files under `dir` (symlinks are not followed). Missing → 0.
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    PathBuf::from(p)
}

/// Catalogue models nothing in Almend uses (search uses the built-in model and no other, #1966).
/// They aren't offered for download; someone who already downloaded one still sees it and can
/// remove it.
const NOT_OFFERED: &[&str] = &[
    "nomic-embed-text-v1.5-q4_k_m",
    "nomic-embed-text-v2-moe-q8_0",
];

/// Hub downloads in `models_dir/hf/` (verified; Almend's or the `dn` CLI's), as externals.
/// Id: `hf/<owner>/<name>/<file stem>`.
pub fn hub_downloads(models_dir: &Path) -> Vec<External> {
    dn_models::cache::list_downloaded(models_dir)
        .into_iter()
        .filter_map(|d| {
            let stem = d.path.file_stem()?.to_string_lossy().into_owned();
            if stem.to_ascii_lowercase().contains("mmproj") {
                return None; // vision projectors load next to a model, not as one
            }
            let m = &d.manifest;
            let size = m.files.iter().map(|f| f.size).sum();
            Some(External {
                entry: external_entry(
                    format!("hf/{}/{}", m.repo, split_stem(&stem)),
                    &m.repo,
                    &m.revision,
                    size,
                    m.license.id.clone().unwrap_or_default(),
                    "Downloaded from Hugging Face.",
                ),
                path: d.path,
                origin: ModelOrigin::Hub,
                card_url: m.card_url.clone(),
                sha256: match m.files.as_slice() {
                    [f] => f.sha256.clone(),
                    _ => None,
                },
            })
        })
        .collect()
}

/// GGUF models in the user's Hugging Face cache, used in place (read-only).
/// Id: `hfcache/<owner>/<name>/<variant>`.
pub fn cache_models(found: &[dn_models::cache::CachedModel]) -> Vec<External> {
    found
        .iter()
        .filter(|c| c.variant.kind == dn_models::hub::VariantKind::Model)
        .map(|c| External {
            entry: external_entry(
                format!("hfcache/{}/{}", c.repo, c.variant.name),
                &c.repo,
                &c.revision,
                c.variant.total_size,
                String::new(),
                "From your Hugging Face cache. Almend uses the file where it is and changes nothing in the cache unless you choose to delete it.",
            ),
            path: c.path.clone(),
            origin: ModelOrigin::HfCache,
            card_url: format!("https://huggingface.co/{}", c.repo),
            sha256: match c.variant.files.as_slice() {
                [f] => f.sha256.clone(),
                _ => None,
            },
        })
        .collect()
}

/// A found file that is exactly a catalogue entry (same repo and file name, case-insensitive,
/// and the same SHA-256 once that is known) becomes that catalogue model, used where it is
/// (#1641): its name, settings and no "Not on list". A file with the entry's name but another
/// SHA-256 stays an unlisted external, with the reason in its notes.
fn adopt(catalog: &Catalog, x: External) -> External {
    let (repo, file) = dedupe_key(&x);
    let Some(e) = catalog
        .models
        .iter()
        .find(|e| e.repo.to_ascii_lowercase() == repo && e.file.to_ascii_lowercase() == file)
    else {
        return x;
    };
    match &x.sha256 {
        Some(sha) if !e.sha256.is_empty() && !sha.eq_ignore_ascii_case(&e.sha256) => {
            let mut x = x;
            x.entry.notes = format!(
                "This file has the name of {} on Almend's list, but not its SHA-256, so it is a different file and isn't treated as that model.",
                e.name
            );
            x
        }
        _ => External {
            entry: e.clone(),
            ..x
        },
    }
}

/// What makes two listings the same model file: repo and file name (case-insensitive).
fn dedupe_key(x: &External) -> (String, String) {
    let file = x
        .path
        .file_name()
        .map(|f| f.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    (x.entry.repo.to_ascii_lowercase(), file)
}

/// A size for a message: `2.4 GB`, `310 MB`.
fn human_size(b: u64) -> String {
    const GB: f64 = 1_000_000_000.0;
    let x = b as f64;
    if x >= GB {
        format!("{:.1} GB", x / GB)
    } else if x >= 1_000_000.0 {
        format!("{:.0} MB", x / 1_000_000.0)
    } else {
        format!("{b} bytes")
    }
}

/// The key a stopped-using choice is stored under: repo and file name, lower case.
fn hide_key(x: &External) -> String {
    let (repo, file) = dedupe_key(x);
    format!("{repo}|{file}")
}

/// `name-00001-of-00003` → `name`.
fn split_stem(stem: &str) -> &str {
    match stem.rsplit_once("-of-") {
        Some((head, tail)) if tail.len() == 5 && tail.chars().all(|c| c.is_ascii_digit()) => {
            head.rsplit_once('-').map_or(stem, |(h, _)| h)
        }
        _ => stem,
    }
}

fn external_entry(
    id: String,
    repo: &str,
    revision: &str,
    size: u64,
    license: String,
    notes: &str,
) -> CatalogEntry {
    let name = repo.rsplit('/').next().unwrap_or(repo).to_string();
    let variant = id.rsplit('/').next().unwrap_or("").to_string();
    CatalogEntry {
        recommended: None,
        effective_context: None,
        sampling: None,
        quant: dn_models::hub::quant_label(&variant).unwrap_or_default(),
        id,
        name,
        repo: repo.to_string(),
        revision: revision.to_string(),
        file: variant,
        size,
        sha256: String::new(),
        params_b: 0.0,
        capabilities: vec![Capability::Chat],
        license,
        notes: notes.to_string(),
        tool_support: None,
        template_sha256: None,
        tokenizer_sha256: None,
        load: None,
        upstream: None,
    }
}

/// Licence ids we warn about (any licence is allowed): unknown, non-commercial, or a custom "other" licence.
pub fn license_needs_warning(license: &str) -> bool {
    let l = license.trim().to_ascii_lowercase();
    l.is_empty()
        || l == "unknown"
        || l == "other"
        || l.contains("-nc")
        || l.contains("noncommercial")
        || l.contains("non-commercial")
}

fn fit_reason(status: FitStatus) -> &'static str {
    match status {
        FitStatus::Ready => "Fits this computer with room to spare.",
        FitStatus::Caution => "Fits, with little memory left for other apps.",
        FitStatus::MemoryPressure => "Runs slowly: needs about all of this computer's memory.",
        FitStatus::MemoryBlocked => "Won't fit in this computer's memory.",
    }
}

fn fit_view(report: &FitReport, estimated: bool) -> FitView {
    let mut reason = fit_reason(report.status).to_string();
    if report.status != FitStatus::MemoryBlocked {
        if report.moe_preset.is_some() {
            // Mixture-of-experts preset (T-INF-20): experts in RAM, attention on the GPU.
            reason.push_str(
                " To fit, part of this model stays in regular memory instead of on the \
                 graphics chip, so replies are a little slower.",
            );
        } else if report.recommended.placement.is_split() {
            reason.push_str(
                " To fit, part of this model runs on the processor instead of the graphics \
                 chip, so replies are slower.",
            );
        }
    }
    if let Some(q) = &report.suggested_quant {
        reason.push_str(&format!(" A smaller version ({q}) would fit better."));
    }
    FitView {
        status: report.status,
        estimated,
        reason,
        suggested_quant: report.suggested_quant.clone(),
        need_bytes: report.recommended.need_bytes,
        n_ctx: report.recommended.n_ctx,
        split: report.recommended.placement.is_split() || report.moe_preset.is_some(),
    }
}

/// This machine, sized for its GPU if llama.cpp finds one (Metal on macOS, Vulkan on Windows
/// and Linux builds with the `vulkan` feature), and where local models run (T-INF-24).
pub fn detect_compute() -> (Machine, dn_models::compute::Compute) {
    let devs = LlamaCppBackend::devices().unwrap_or_default();
    let gpus = dn_models::compute::gpus_from(
        LlamaCppBackend::GPU_BACKEND.unwrap_or("GPU"),
        devs.iter().map(|d| {
            (
                d.name.as_str(),
                d.description.as_str(),
                d.kind.as_str(),
                d.memory_total,
            )
        }),
    );
    let (machine, compute) = dn_models::compute::plan(
        dn_models::detect_machine(),
        &gpus,
        LlamaCppBackend::GPU_BACKEND.is_some(),
    );
    tracing::info!("local models: {}", compute.describe());
    (machine, compute)
}

/// Load settings for the GGUF at `path` on `machine`: the context and KV type the fit
/// estimator recommended, whatever the placement, and its placement too where it splits the
/// model between the GPU and the CPU (MoE experts in RAM, or some of a dense model's layers
/// on the CPU). They were estimated together (T-INF-20, #1095).
///
/// A catalogue entry's pinned context and KV cache (`pin`, #586) come first, wherever they
/// fit this machine; then the context and KV type are always set, never llama.cpp's
/// default. Where the pin doesn't fit, the estimator decides as for any model, and a warning
/// is logged.
///
/// Prompt reuse is on, with the smaller of 2 GiB and a twentieth of the RAM for other chats'
/// prompts (ADR-0020 §6, #345). Embedding models keep no prompt cache, as the fit estimate
/// assumes (#607).
pub fn load_options(
    path: &Path,
    machine: &Machine,
    pin: Option<dn_models::LoadPin>,
) -> LoadOptions {
    let prompt_cache = dn_inference::PromptCache::for_ram(machine.total_ram);
    let Ok(g) = Gguf::open(path) else {
        return LoadOptions {
            prompt_cache,
            ..LoadOptions::default()
        };
    };
    let fp = ModelFootprint::from_gguf(&g);
    if let Some(e) = dn_models::fit::pinned(&fp, machine, pin) {
        // A pin may lower the prompt cache's RAM, to keep headroom (#586).
        let mut prompt_cache = prompt_cache;
        if let Some(mib) = pin.and_then(|p| p.prompt_cache_mib) {
            prompt_cache.ram_bytes = prompt_cache.ram_bytes.min(u64::from(mib) << 20);
        }
        return LoadOptions {
            prompt_cache,
            ..options_for(&e, fp.n_layer)
        };
    }
    if let Some(p) = pin {
        tracing::warn!(
            "{}: its pinned {} tokens ({:?} KV) don't fit this machine; the fit estimate decides",
            path.display(),
            p.n_ctx,
            p.kv
        );
    }
    LoadOptions {
        prompt_cache: if fp.embedding {
            dn_inference::PromptCache::off()
        } else {
            prompt_cache
        },
        ..options_for(&dn_models::fit(&fp, machine).recommended, fp.n_layer)
    }
}

/// The catalogue's sampling settings for the engine (#1364).
fn model_sampling(m: dn_models::ModelSampling) -> dn_inference::ModelSampling {
    let one = |s: dn_models::Sampling| dn_inference::Sampling {
        temperature: s.temperature,
        top_p: s.top_p,
        top_k: s.top_k,
        min_p: s.min_p,
        presence_penalty: s.presence_penalty,
    };
    dn_inference::ModelSampling {
        default: one(m.default),
        thinking: m.thinking.map(one),
    }
}

fn kv_quant(kv: dn_models::fit::KvType) -> KvCacheQuant {
    match kv {
        dn_models::fit::KvType::F16 => KvCacheQuant::F16,
        dn_models::fit::KvType::Q8_0 => KvCacheQuant::Q8_0,
    }
}

fn options_for(rec: &dn_models::fit::Estimate, n_layer: u32) -> LoadOptions {
    // The context and KV type the estimate was made for, whatever the placement: llama.cpp's
    // own default (8,192 tokens) is not what the machine was checked against (#1095).
    let base = LoadOptions {
        n_ctx: Some(rec.n_ctx),
        kv_cache: kv_quant(rec.kv),
        ..LoadOptions::default()
    };
    if !rec.placement.is_split() {
        return base;
    }
    LoadOptions {
        gpu_layers: rec.placement.gpu_layers,
        moe_offload: match rec.placement.moe_cpu_layers {
            0 => MoeOffload::None,
            k if k >= n_layer => MoeOffload::All,
            k => MoeOffload::FirstLayers(k),
        },
        ..base
    }
}

/// A downloaded file that doesn't match its published size or checksum (or lost its
/// checksum marker). Shown on the model's row, with Retry, instead of "not downloaded".
const UNVERIFIED_FILE: &str =
    "The downloaded file doesn't match its published checksum. Download it again to replace it.";

/// The largest context an embedding model is loaded with.
const EMBED_CTX: u32 = 2048;

/// The context to load the embedding model at `path` with: its training context, at most
/// [`EMBED_CTX`]; [`EMBED_CTX`] when the header can't be read or doesn't say.
fn embedding_ctx(path: &Path) -> u32 {
    Gguf::open(path)
        .ok()
        .map(|g| ModelFootprint::from_gguf(&g).n_ctx_train)
        .filter(|&n| n > 0)
        .map_or(EMBED_CTX, |n| n.min(EMBED_CTX))
}

/// Before download only the file size and parameter count are known: estimate with the
/// weights and runtime overhead (the KV cache is left out, so this is optimistic).
fn estimated_footprint(e: &CatalogEntry) -> ModelFootprint {
    ModelFootprint {
        weight_bytes: e.size,
        expert_bytes: 0,
        expert_count: 0,
        expert_used: 0,
        n_params: (e.params_b * 1e9) as u64,
        n_layer: 0,
        n_ctx_train: 4096,
        n_vocab: 0,
        n_embd: 0,
        kv_elems_per_token: 0,
        swa_kv_elems_per_token: 0,
        sliding_window: 0,
        quant: Some(e.quant.clone()),
        embedding: dn_models::kind::of_catalog(e).kind == dn_models::kind::ModelKind::Embedding,
    }
}

/// User words for a failed download (design-system §6).
pub fn download_error_message(e: &DownloadError) -> String {
    let gb = |b: u64| format!("{:.1} GB", b as f64 / 1e9);
    match e {
        DownloadError::DiskFull { need, free } => format!(
            "Not enough disk space: needs {}, {} free. Free up space, then retry.",
            gb(*need),
            gb(*free)
        ),
        DownloadError::Hash { .. } | DownloadError::Size { .. } => {
            "The downloaded file didn't match its checksum, so it was deleted. Retry to download it again.".into()
        }
        DownloadError::Busy(_) => {
            "Another app (or the dn command) is downloading this model. Wait for it, then retry.".into()
        }
        DownloadError::Status(s) if *s == 404 => {
            "The model file isn't on Hugging Face at the pinned version anymore.".into()
        }
        DownloadError::Status(s) if *s == 401 || *s == 403 => {
            "This model needs access: accept its licence on the model page, or add a Hugging Face token, then retry.".into()
        }
        DownloadError::Status(s) if *s == 429 => {
            "Hugging Face is limiting downloads right now. Wait a few minutes, then retry.".into()
        }
        DownloadError::Status(_) | DownloadError::Http(_) => {
            "Couldn't reach Hugging Face. Check your connection, then retry.".into()
        }
        DownloadError::Io(e) if e.kind() == std::io::ErrorKind::StorageFull => {
            "The disk filled up during the download. Free up space, then retry; it resumes where it stopped.".into()
        }
        DownloadError::Io(_) => "Couldn't write the model file. Check the disk, then retry.".into(),
    }
}

impl LocalModels {
    pub fn new(dir: PathBuf, catalog: Catalog, machine: Machine) -> Self {
        Self::with_fetch(dir, catalog, machine, pull_fetch())
    }

    pub fn with_fetch(dir: PathBuf, catalog: Catalog, machine: Machine, fetch: FetchFn) -> Self {
        Self::with_parts(
            dir,
            catalog,
            machine,
            fetch,
            Arc::new(LlamaCppBackend::new()),
        )
    }

    /// The app's instance: built-in catalogue, shared models dir, this machine. Exact fits
    /// (GGUF header reads) are computed in the background, off the setup thread.
    ///
    /// Never in tests (#448): this is the person's real models folder, and "Delete all local
    /// data" removes it. Tests use [`Self::for_tests`].
    pub fn open() -> Arc<Self> {
        if cfg!(test) {
            panic!(
                "a test opened the real models folder: use LocalModels::for_tests (or \
                 AppState::open_for_tests, which does)"
            );
        }
        let mut lm = Self::new(
            dn_models::download::default_models_dir(),
            Catalog::builtin(),
            dn_models::detect_machine(),
        );
        lm.owns_dir = std::env::var_os("DN_MODELS_DIR").is_none();
        lm.check_online = true;
        lm.probes = Mutex::new(crate::tool_probe::Store::open(
            crate::data_dir().map(|d| d.join("tool-probes.json")),
        ));
        lm.hidden = Mutex::new(crate::hidden_models::Hidden::open(
            crate::data_dir().map(|d| d.join("hidden-models.json")),
        ));
        lm.hf_cache = dn_models::cache::hf_cache_dir();
        *lm.scanning.get_mut() = true;
        let lm = Arc::new(lm);
        let bg = Arc::clone(&lm);
        tauri::async_runtime::spawn_blocking(move || {
            // GPU detection initialises llama.cpp's backends (Metal / Vulkan): up to a few
            // hundred ms on a cold start, so it runs here rather than before the window opens.
            let (machine, compute) = detect_compute();
            bg.set_compute(machine, compute);
            bg.refresh_exact_fits();
            bg.refresh_externals();
            bg.scanning.store(false, Ordering::Release);
        });
        lm
    }

    /// Like [`Self::open`], but everything inside `root` (a test's own temp folder): its
    /// models folder, which it owns, and its tool-probe results; no Hugging Face cache.
    #[cfg(test)]
    pub fn for_tests(root: &std::path::Path) -> Arc<Self> {
        let mut lm = Self::new(
            root.join("models"),
            Catalog::builtin(),
            dn_models::detect_machine(),
        );
        lm.owns_dir = true;
        lm.probes = Mutex::new(crate::tool_probe::Store::open(Some(
            root.join("tool-probes.json"),
        )));
        lm.hidden = Mutex::new(crate::hidden_models::Hidden::open(Some(
            root.join("hidden-models.json"),
        )));
        lm.hf_cache = None;
        Arc::new(lm)
    }
}

impl<B: InferenceBackend> LocalModels<B> {
    pub fn with_parts(
        dir: PathBuf,
        catalog: Catalog,
        machine: Machine,
        fetch: FetchFn,
        backend: Arc<B>,
    ) -> Self {
        let checks = Arc::new(dn_models::check::CheckCache::open(Some(
            dir.join(CHECKS_FILE),
        )));
        let lm = Self {
            dir,
            catalog,
            machine: Mutex::new(machine),
            state: Mutex::new(HashMap::new()),
            fits: Mutex::new(HashMap::new()),
            tasks: Mutex::new(HashMap::new()),
            model_locks: Mutex::new(HashMap::new()),
            next_generation: AtomicU64::new(1),
            fetch,
            sink: Mutex::new(None),
            ready_hook: Mutex::new(None),
            backend,
            owns_dir: false,
            closed: AtomicBool::new(false),
            loaded: tokio::sync::Mutex::new(None),
            loaded_meta: Mutex::new(None),
            embedding: tokio::sync::Mutex::new(None),
            externals: Mutex::new(Vec::new()),
            renamed: Mutex::new(HashMap::new()),
            scanning: AtomicBool::new(false),
            hf_cache: None,
            traits: Mutex::new(HashMap::new()),
            probes: Mutex::new(crate::tool_probe::Store::default()),
            hidden: Mutex::new(crate::hidden_models::Hidden::default()),
            hidden_found: Mutex::new(Vec::new()),
            cache_plans: Mutex::new(HashMap::new()),
            checks,
            check_online: false,
            compute: Mutex::new(None),
            removing: Mutex::new(HashMap::new()),
            remove_errors: Mutex::new(HashMap::new()),
            denylist: Mutex::new(crate::denylist::load()),
        };
        lm.scan();
        lm
    }

    fn path(&self, e: &CatalogEntry) -> PathBuf {
        match lock(&self.externals).iter().find(|x| x.entry.id == e.id) {
            Some(x) => x.path.clone(),
            None => self.dir.join(&e.file),
        }
    }

    /// A Hub download or Hugging Face cache model (not the catalogue).
    pub fn is_external(&self, id: &str) -> bool {
        lock(&self.externals).iter().any(|x| x.entry.id == id)
    }

    fn external(&self, id: &str) -> Option<External> {
        lock(&self.externals)
            .iter()
            .find(|x| x.entry.id == id)
            .cloned()
    }

    /// A catalogue entry or an external model.
    /// The catalogue's own entry for `id`; never an external model (#350: a measurement
    /// belongs to the catalogue model, not to any copy of its weights).
    pub fn catalog_entry(&self, id: &str) -> Option<CatalogEntry> {
        self.catalog.get(id).cloned()
    }

    pub fn find(&self, id: &str) -> Option<CatalogEntry> {
        self.external(id)
            .map(|x| x.entry)
            .or_else(|| self.catalog.get(id).cloned())
    }

    /// Replaces the external models (Hub downloads, cache files): each is ready, with an
    /// exact fit from its GGUF header when it can be read. Blocking (header reads).
    pub fn set_externals(&self, mut list: Vec<External>) {
        let new_ids: std::collections::HashSet<String> =
            list.iter().map(|x| x.entry.id.clone()).collect();
        let gone: Vec<String> = lock(&self.externals)
            .iter()
            .map(|x| x.entry.id.clone())
            .filter(|id| !new_ids.contains(id))
            .collect();
        for id in &gone {
            lock(&self.state).remove(id);
            lock(&self.fits).remove(id);
            lock(&self.traits).remove(id);
        }
        for x in &mut list {
            lock(&self.state).insert(x.entry.id.clone(), DownloadState::Ready);
            let g = Gguf::open(&x.path).ok();
            let mut fit = g
                .as_ref()
                .map(|g| {
                    fit_view(
                        &dn_models::fit(&ModelFootprint::from_gguf(g), &self.machine()),
                        false,
                    )
                })
                .unwrap_or_else(|| self.estimated_fit(&x.entry));
            // Every local chat model renders with its own template (T-INF-23): one without
            // a template is never offered for chat.
            if let Some(g) = &g {
                lock(&self.traits).insert(x.entry.id.clone(), dn_models::kind::of_file(g, &x.path));
                if dn_models::template::is_embedding(g) {
                    x.entry.capabilities = vec![Capability::Embedding];
                } else if dn_models::template::source(g, &x.path).is_none() {
                    x.entry.capabilities = vec![];
                    fit.reason = format!(
                        "{}, so it can't be used for chat.",
                        dn_models::template::NO_TEMPLATE_MESSAGE
                    );
                }
            }
            lock(&self.fits).insert(x.entry.id.clone(), fit);
        }
        *lock(&self.externals) = list;
        let rows = self.rows();
        let sink = lock(&self.sink).clone();
        if let Some(sink) = sink {
            // Only models that went away are removed, and before the updates, so a row that
            // is still there is never dropped.
            for id in gone {
                // A catalogue model whose found file went away stays in the list.
                match self.catalog.get(&id) {
                    Some(e) => sink(LocalModelEvent::Changed {
                        row: Box::new(self.row(e)),
                    }),
                    None => sink(LocalModelEvent::Removed { id }),
                }
            }
            for row in rows
                .into_iter()
                .filter(|r| r.origin != ModelOrigin::Catalog)
            {
                sink(LocalModelEvent::Changed { row: Box::new(row) });
            }
        }
    }

    /// Re-reads Hub downloads in the models folder (verified, from Almend or the `dn` CLI)
    /// and GGUF models in the Hugging Face cache. A file that's already listed (same repo and
    /// file name) is listed once: a downloaded catalogue model first, then Hub downloads,
    /// then the cache. Blocking.
    pub fn refresh_externals(&self) {
        let cached = self
            .hf_cache
            .as_deref()
            .map(dn_models::cache::discover)
            .unwrap_or_default();
        // Cache models the person stopped using are found but not listed.
        let (stopped, cached_x): (Vec<External>, Vec<External>) = cache_models(&cached)
            .into_iter()
            .partition(|x| lock(&self.hidden).contains(&hide_key(x)));
        // A model that left the cache is forgotten (only when the cache folder is there: an
        // unplugged drive doesn't clear the person's choices).
        if self.hf_cache.as_deref().is_some_and(|c| c.is_dir()) {
            let found: std::collections::HashSet<String> = stopped.iter().map(hide_key).collect();
            if let Err(e) = lock(&self.hidden).retain_found(&found) {
                tracing::warn!("hidden-models.json: {e}");
            }
        }
        // One entry per file, though the cache may hold it under several revisions.
        let mut listed = std::collections::HashSet::new();
        *lock(&self.hidden_found) = stopped
            .iter()
            .filter(|x| listed.insert(hide_key(x)))
            .map(|x| crate::hidden_models::HiddenModel {
                key: hide_key(x),
                name: x.entry.name.clone(),
                repo: x.entry.repo.clone(),
                size: x.entry.size,
            })
            .collect();
        let mut seen: std::collections::HashSet<(String, String)> = self
            .catalog
            .models
            .iter()
            // A catalogue model that is ready because its file was found (adopted) is not a
            // second copy: its file is listed again below (#1641).
            .filter(|e| self.is_ready(&e.id) && !self.is_external(&e.id))
            .map(|e| (e.repo.to_ascii_lowercase(), e.file.to_ascii_lowercase()))
            .collect();
        let mut renamed = HashMap::new();
        let list = hub_downloads(&self.dir)
            .into_iter()
            .chain(cached_x)
            .filter(|x| seen.insert(dedupe_key(x)))
            .map(|x| {
                let listed_as = x.entry.id.clone();
                let x = adopt(&self.catalog, x);
                if x.entry.id != listed_as {
                    renamed.insert(listed_as, x.entry.id.clone());
                }
                x
            })
            .collect();
        *lock(&self.renamed) = renamed;
        self.set_externals(list);
    }

    /// Waits for the scan that starts with the app to finish, up to `limit` (it reads each found file's header;
    /// a moment). Until then [`Self::renamed_ids`] is empty. Returns at once when no scan is running.
    pub async fn first_scan(&self, limit: std::time::Duration) {
        let end = Instant::now() + limit;
        while self.scanning.load(Ordering::Acquire) && Instant::now() < end {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }

    /// Found files that are now the catalogue model they match, as (id they were listed under before, catalogue
    /// id). A model chosen under the old id (a chat's, or the Chat slot's) is that catalogue model now.
    pub fn renamed_ids(&self) -> Vec<(String, String)> {
        lock(&self.renamed)
            .iter()
            .map(|(a, b)| (a.clone(), b.clone()))
            .collect()
    }

    fn partial_len(&self, e: &CatalogEntry) -> u64 {
        std::fs::metadata(suffixed(&self.path(e), ".part"))
            .map(|m| m.len())
            .unwrap_or(0)
    }

    /// Reads what is on disk (cheap: sizes and checksum markers, no hashing): verified file →
    /// Ready; partial file → Paused; a file that is there but doesn't match its size or
    /// checksum marker → Failed, saying so (never shown as not downloaded). Fits start as
    /// estimates.
    fn scan(&self) {
        let mut state = lock(&self.state);
        let mut fits = lock(&self.fits);
        for e in &self.catalog.models {
            if !e.has_plain_file_name() || self.is_external(&e.id) {
                continue;
            }
            let p = self.path(e);
            let verified = std::fs::metadata(&p).is_ok_and(|m| m.len() == e.size)
                && std::fs::read_to_string(suffixed(&p, ".sha256"))
                    .is_ok_and(|m| m.trim().eq_ignore_ascii_case(&e.sha256));
            let partial = self.partial_len(e);
            let s = if verified {
                DownloadState::Ready
            } else if p.exists() {
                DownloadState::Failed {
                    message: UNVERIFIED_FILE.to_owned(),
                    done: partial,
                    total: e.size,
                }
            } else if partial > 0 {
                DownloadState::Paused {
                    done: partial,
                    total: e.size,
                }
            } else {
                DownloadState::NotDownloaded
            };
            state.insert(e.id.clone(), s);
            fits.insert(e.id.clone(), self.estimated_fit(e));
        }
    }

    fn estimated_fit(&self, e: &CatalogEntry) -> FitView {
        fit_view(
            &dn_models::fit(&estimated_footprint(e), &self.machine()),
            true,
        )
    }

    /// Exact fit from the GGUF header (blocking file read).
    /// The fit of a downloaded model from its header. Also records the model's traits from the
    /// same header.
    fn exact_fit(&self, e: &CatalogEntry) -> Option<FitView> {
        let path = self.path(e);
        Gguf::open(&path).ok().map(|g| {
            lock(&self.traits).insert(e.id.clone(), dn_models::kind::of_file(&g, &path));
            fit_view(
                &dn_models::fit(&ModelFootprint::from_gguf(&g), &self.machine()),
                false,
            )
        })
    }

    /// Replaces the estimates of downloaded models with exact fits. Blocking.
    pub fn refresh_exact_fits(&self) {
        for e in &self.catalog.models {
            if self.is_ready(&e.id)
                && let Some(view) = self.exact_fit(e)
            {
                lock(&self.fits).insert(e.id.clone(), view);
                self.emit(e);
            }
        }
    }

    fn row(&self, e: &CatalogEntry) -> LocalModelRow {
        let ext = self.external(&e.id);
        let state = lock(&self.state)
            .get(&e.id)
            .cloned()
            .unwrap_or(DownloadState::NotDownloaded);
        let fit = lock(&self.fits)
            .get(&e.id)
            .cloned()
            .unwrap_or_else(|| self.estimated_fit(e));
        let built_in = e.id == crate::knowledge::DEFAULT_EMBED_MODEL;
        let recommended = ext.is_none() && !built_in && self.recommended_here(e, &fit);
        LocalModelRow {
            id: e.id.clone(),
            origin: ext.as_ref().map_or(ModelOrigin::Catalog, |x| x.origin),
            on_list: self.catalog.get(&e.id).is_some(),
            location: ext.as_ref().map(|x| x.path.display().to_string()),
            model_ref: format!("local:{}", e.id),
            name: e.name.clone(),
            repo: e.repo.clone(),
            quant: e.quant.clone(),
            size: e.size,
            params_b: e.params_b,
            capabilities: e.capabilities.clone(),
            license: e.license.clone(),
            license_warning: license_needs_warning(&e.license),
            card_url: ext
                .as_ref()
                .map(|x| x.card_url.clone())
                .unwrap_or_else(|| format!("https://huggingface.co/{}", e.repo)),
            notes: e.notes.clone(),
            state,
            fit,
            traits: lock(&self.traits)
                .get(&e.id)
                .copied()
                .or_else(|| ext.is_none().then(|| dn_models::kind::of_catalog(e)))
                .map(|t| match lock(&self.probes).get(&e.id) {
                    Some(calls) if t.tool_support == dn_models::kind::ToolSupport::Unknown => {
                        t.checked(calls)
                    }
                    _ => t,
                })
                .map(Into::into),
            remove_blocked: self.remove_blocked(&e.id),
            recommended,
            built_in,
            removing: lock(&self.removing).contains_key(&e.id),
            remove_error: lock(&self.remove_errors).get(&e.id).cloned(),
            blocked: self.blocked(e),
        }
    }

    /// The list of blocked models says this one can't be used (#1248). Matched by repo and,
    /// for a catalogue model, its pinned file hash.
    fn blocked(&self, e: &CatalogEntry) -> Option<BlockedView> {
        let sha = (!e.sha256.is_empty()).then_some(e.sha256.as_str());
        lock(&self.denylist)
            .list()?
            .blocking(&e.repo, sha)
            .map(|b| BlockedView {
                reason: b.reason.clone(),
                listed: b.listed.clone(),
            })
    }

    /// The refusal for a repo on the list, for a download that doesn't go through `download`
    /// (Add a model from Hugging Face). Whole-repo entries only: the file isn't known yet.
    pub fn refuse_repo(&self, repo: &str) -> Result<(), String> {
        lock(&self.denylist).refuse(repo, None)
    }

    /// What this build knows about the list, for the Models page.
    pub fn denylist_status(&self) -> crate::denylist::Status {
        lock(&self.denylist).clone()
    }

    #[cfg(test)]
    pub fn set_denylist(&self, s: crate::denylist::Status) {
        *lock(&self.denylist) = s;
    }

    /// A catalogue model recommended on this machine (#219): the search model, and the chat
    /// pick for this machine's memory, unless it won't fit after all.
    fn recommended_here(&self, e: &CatalogEntry, fit: &FitView) -> bool {
        fit.status != FitStatus::MemoryBlocked
            && self
                .catalog
                .recommended_for(self.machine().total_ram)
                .iter()
                .any(|r| r.id == e.id)
    }

    pub fn rows(&self) -> Vec<LocalModelRow> {
        self.entries().iter().map(|e| self.row(e)).collect()
    }

    /// Downloaded, verified and not being removed (#176): the model can be offered and loaded.
    pub fn is_ready(&self, id: &str) -> bool {
        matches!(lock(&self.state).get(id), Some(DownloadState::Ready))
            && !lock(&self.removing).contains_key(id)
            && !self.find(id).is_some_and(|e| self.blocked(&e).is_some())
    }

    /// The model is too big for this machine: never auto-picked, never loaded.
    pub fn wont_fit(&self, id: &str) -> bool {
        lock(&self.fits)
            .get(id)
            .is_some_and(|f| f.status == FitStatus::MemoryBlocked)
    }

    /// Downloaded models, for the resolver and the slot pickers.
    pub fn ready(&self) -> Vec<CatalogEntry> {
        self.entries()
            .into_iter()
            .filter(|e| self.is_ready(&e.id))
            .collect()
    }

    /// Whether this backend emits tool calls (decides the artifact protocol, T-ART-06).
    pub fn tool_calls(&self) -> bool {
        self.backend.capabilities().tool_calls
    }

    /// The catalogue followed by the external models.
    pub fn entries(&self) -> Vec<CatalogEntry> {
        // A found catalogue file is the catalogue's own entry, listed once (#1641); its entry
        // is the external's, which carries what its file says (no chat template, say).
        // A model that is no longer offered stays listed for someone who already has its file,
        // so they can still see and remove it (#1966).
        let not_listed: Vec<&str> = {
            let state = lock(&self.state);
            NOT_OFFERED
                .iter()
                .copied()
                .filter(|id| {
                    matches!(
                        state.get(*id),
                        None | Some(DownloadState::NotDownloaded | DownloadState::Paused { .. })
                    )
                })
                .collect()
        };
        let ext = lock(&self.externals);
        let mut v: Vec<CatalogEntry> = self
            .catalog
            .models
            .iter()
            .filter(|e| !not_listed.contains(&e.id.as_str()))
            .map(|e| {
                ext.iter()
                    .find(|x| x.entry.id == e.id)
                    .map_or_else(|| e.clone(), |x| x.entry.clone())
            })
            .collect();
        v.extend(
            ext.iter()
                .filter(|x| self.catalog.get(&x.entry.id).is_none())
                .map(|x| x.entry.clone()),
        );
        v
    }

    pub fn name(&self, id: &str) -> Option<String> {
        self.find(id).map(|e| e.name)
    }

    /// Settings › Models opened: subscribe, then re-read Hub downloads (e.g. made by the CLI)
    /// and the Hugging Face cache in the background; changed rows arrive as events.
    pub fn watch_and_refresh(self: &Arc<Self>, sink: Sink) -> Vec<LocalModelRow> {
        let rows = self.watch(sink);
        let me = Arc::clone(self);
        tauri::async_runtime::spawn_blocking(move || me.refresh_externals());
        rows
    }

    pub fn watch(&self, sink: Sink) -> Vec<LocalModelRow> {
        *lock(&self.sink) = Some(sink);
        self.rows()
    }

    /// `hook` runs each time a download finishes and its model becomes ready, whichever screen
    /// started it (the app uses it to embed the search model's backlog, #1667).
    pub fn on_ready(&self, hook: ReadyHook) {
        *lock(&self.ready_hook) = Some(hook);
    }

    fn emit(&self, e: &CatalogEntry) {
        let row = self.row(e);
        let sink = lock(&self.sink).clone();
        if let Some(sink) = sink {
            sink(LocalModelEvent::Changed { row: Box::new(row) });
        }
    }

    fn set(&self, id: &str, s: DownloadState) {
        lock(&self.state).insert(id.to_string(), s);
        if let Some(e) = self.catalog.get(id) {
            self.emit(e);
        }
    }

    fn is_current(&self, id: &str, generation: u64) -> bool {
        lock(&self.tasks)
            .get(id)
            .is_some_and(|t| t.generation == generation)
    }

    /// Updates the row only while `generation` is still the model's running download, so a
    /// paused run's late progress never overwrites "Paused".
    fn set_if_current(&self, id: &str, generation: u64, s: DownloadState) {
        // Check and write under the tasks lock, so a pause can't slip in between.
        {
            let tasks = lock(&self.tasks);
            if !tasks.get(id).is_some_and(|t| t.generation == generation) {
                return;
            }
            lock(&self.state).insert(id.to_string(), s);
        }
        if let Some(e) = self.catalog.get(id) {
            self.emit(e);
        }
    }

    /// Ends `generation`'s registration if it is still the current run; returns whether it
    /// was. Atomic, so a finishing old run can never remove a newer run's task.
    fn finish_run(&self, id: &str, generation: u64) -> bool {
        let mut tasks = lock(&self.tasks);
        if tasks.get(id).is_some_and(|t| t.generation == generation) {
            tasks.remove(id);
            true
        } else {
            false
        }
    }

    fn model_lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(lock(&self.model_locks).entry(id.to_string()).or_default())
    }

    /// Starts (or resumes) a download. A no-op while one is running.
    pub fn download(self: &Arc<Self>, id: &str) -> Result<(), String> {
        let e = self
            .catalog
            .get(id)
            .cloned()
            .ok_or_else(|| format!("Unknown model `{id}`."))?;
        if NOT_OFFERED.contains(&id) {
            return Err(format!("{} is no longer offered for download.", e.name));
        }
        // Removed with Undo still possible (#176): the end of the window would delete a fresh
        // download, so it waits for Undo or the window to end.
        if lock(&self.removing).contains_key(id) {
            return Err(format!(
                "{} is being removed. Select Undo to keep it, or download it again in a few seconds.",
                e.name
            ));
        }
        if let Some(b) = self.blocked(&e) {
            return Err(format!(
                "{} is on Almend's list of blocked models: {}",
                e.name, b.reason
            ));
        }
        if self.is_ready(id) {
            return Ok(());
        }
        // Held across spawn + insert, so the task can't check `is_current` before it exists.
        let mut tasks = lock(&self.tasks);
        if tasks.contains_key(id) {
            return Ok(());
        }
        let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
        let resuming = self.partial_len(&e) > 0;
        lock(&self.state).insert(id.to_string(), DownloadState::Queued { resuming });
        let this = Arc::clone(self);
        let model_lock = self.model_lock(id);
        let entry = e.clone();
        let handle = tauri::async_runtime::spawn(async move {
            let e = entry;
            // Wait until an earlier (paused) run of this model has fully stopped.
            let _one_at_a_time = model_lock.lock_owned().await;
            if !this.is_current(&e.id, generation) {
                return;
            }
            let result = this.run_download(&e, generation).await;
            // Decided right here, with no await in between (an aborted run can still get
            // this far if the abort lands after its last await).
            let current = this.finish_run(&e.id, generation);
            match result {
                Ok(_) => {
                    // A finished file is finished even if a pause raced it.
                    let lm = Arc::clone(&this);
                    let entry = e.clone();
                    let exact =
                        tauri::async_runtime::spawn_blocking(move || lm.exact_fit(&entry)).await;
                    if let Ok(Some(view)) = exact {
                        lock(&this.fits).insert(e.id.clone(), view);
                    }
                    this.set(&e.id, DownloadState::Ready);
                    let hook = lock(&this.ready_hook).clone();
                    if let Some(hook) = hook {
                        hook(&e.id);
                    }
                }
                Err(err) if current => {
                    tracing::warn!("download of `{}` failed: {err}", e.id);
                    this.set(
                        &e.id,
                        DownloadState::Failed {
                            message: download_error_message(&err),
                            done: this.partial_len(&e),
                            total: e.size,
                        },
                    );
                }
                // Paused (or superseded) while failing: the pause already set the row.
                Err(_) => {}
            }
        });
        tasks.insert(id.to_string(), Task { generation, handle });
        drop(tasks);
        self.emit(&e);
        Ok(())
    }

    async fn run_download(
        self: &Arc<Self>,
        e: &CatalogEntry,
        generation: u64,
    ) -> Result<PathBuf, DownloadError> {
        let this = Arc::clone(self);
        let id = e.id.clone();
        let mut last_emit = Instant::now() - std::time::Duration::from_secs(1);
        let mut window: (Instant, u64) = (Instant::now(), 0);
        let mut rate = 0u64;
        let progress: ProgressFn = Box::new(move |done: u64, total: u64| {
            if done >= total {
                this.set_if_current(&id, generation, DownloadState::Verifying { total });
                return;
            }
            let now = Instant::now();
            let dt = now.duration_since(window.0).as_secs_f64();
            if dt >= 1.0 {
                let r = (done.saturating_sub(window.1)) as f64 / dt;
                rate = if rate == 0 {
                    r as u64
                } else {
                    ((rate as f64) * 0.6 + r * 0.4) as u64
                };
                window = (now, done);
            }
            if now.duration_since(last_emit).as_millis() >= 250 {
                last_emit = now;
                this.set_if_current(
                    &id,
                    generation,
                    DownloadState::Downloading {
                        done,
                        total,
                        bytes_per_sec: rate,
                    },
                );
            }
        });
        (self.fetch)(e.clone(), self.dir.clone(), progress).await
    }

    /// Pauses a running download: the task is aborted (which drops the transfer and its file
    /// lock) and the partial file is kept. A later download waits for the abort to finish.
    pub fn pause(&self, id: &str) {
        let Some(task) = lock(&self.tasks).remove(id) else {
            return;
        };
        task.handle.abort();
        let Some(e) = self.catalog.get(id) else {
            return;
        };
        self.set(
            id,
            DownloadState::Paused {
                done: self.partial_len(e),
                total: e.size,
            },
        );
    }

    /// Why `id` can't be removed, in the user's words (#176); `None` when it can. Almend never
    /// deletes files in the user's Hugging Face cache or in a models folder the user chose.
    pub fn remove_blocked(&self, id: &str) -> Option<String> {
        if self
            .external(id)
            .is_some_and(|x| x.origin == ModelOrigin::HfCache)
        {
            return Some(
                "This model is in your Hugging Face cache. Use its bin to stop using it in \
                 Almend or to delete it from the cache."
                    .into(),
            );
        }
        if !self.owns_dir {
            return Some(format!(
                "This model is in a folder you chose ({}). Almend doesn't delete files there; \
                 remove it in your file manager.",
                self.dir.display()
            ));
        }
        None
    }

    /// Everything Almend wrote for `e`: the GGUF (every part of a Hub download), its checksum,
    /// partial and lock files, a Hub download's manifest and a stored chat template. Only
    /// paths inside the models folder.
    fn files_of(&self, e: &CatalogEntry) -> Vec<PathBuf> {
        let mut parts = vec![];
        let mut extra = vec![];
        match self.external(&e.id) {
            Some(x) => {
                match dn_models::hub::SourceManifest::read(&x.path) {
                    Some(m) => {
                        for f in &m.files {
                            if let Ok(p) =
                                dn_models::hub::HubClient::local_path(&self.dir, &m.repo, &f.path)
                            {
                                parts.push(p);
                            }
                        }
                    }
                    None => parts.push(x.path.clone()),
                }
                extra.push(dn_models::hub::SourceManifest::path_for(&x.path));
                extra.push(dn_models::template::sidecar_path(&x.path));
            }
            None => {
                let p = self.path(e);
                extra.push(dn_models::template::sidecar_path(&p));
                parts.push(p);
            }
        }
        let mut out = vec![];
        for p in parts {
            for suffix in [".part", ".sha256", ".lock"] {
                out.push(suffixed(&p, suffix));
            }
            out.push(p);
        }
        out.extend(extra);
        // `starts_with` compares components without resolving `..`, so refuse those too.
        out.retain(|p| {
            p.starts_with(&self.dir)
                && !p
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
        });
        out
    }

    /// Lets go of `id` if it is the loaded chat or embedding model and nothing uses it.
    async fn release(&self, id: &str, name: &str) -> Result<(), CoreError> {
        let busy = || CoreError::ModelUnavailable {
            user_message: format!("{name} is answering. Try again when it finishes."),
            developer_message: format!("{id}: in use, not removed"),
            recovery: vec![],
        };
        let mut loaded = self.loaded.lock().await;
        if let Some((cur, m)) = loaded.take() {
            if cur != id {
                *loaded = Some((cur, m));
            } else {
                match Arc::try_unwrap(m) {
                    Ok(idle) => idle.unload_now().await,
                    Err(in_use) => {
                        *loaded = Some((cur, in_use));
                        return Err(busy());
                    }
                }
            }
        }
        drop(loaded);
        let mut emb = self.embedding.lock().await;
        if let Some((cur, m, sha)) = emb.take() {
            if cur != id {
                *emb = Some((cur, m, sha));
            } else {
                match Arc::try_unwrap(m) {
                    Ok(idle) => {
                        if let Err(e) = idle.unload().await {
                            tracing::warn!("could not unload the embedding model: {e}");
                        }
                    }
                    Err(in_use) => {
                        *emb = Some((cur, in_use, sha));
                        return Err(busy());
                    }
                }
            }
        }
        Ok(())
    }

    /// First step of Remove with Undo (#176): checks the model can be removed, stops its
    /// download and marks it removed, so it is no longer offered or loaded. Nothing is deleted
    /// yet: [`Self::finish_remove`] does that when the undo window ends, unless
    /// [`Self::undo_remove`] came first. Returns the token for `finish_remove`.
    pub fn begin_remove(&self, id: &str) -> Result<u64, CoreError> {
        let e = self.find(id).ok_or_else(|| CoreError::ModelUnavailable {
            user_message: format!("`local:{id}` isn't a model this app knows."),
            developer_message: format!("begin_remove: unknown model id {id}"),
            recovery: vec![],
        })?;
        if let Some(reason) = self.remove_blocked(id) {
            return Err(CoreError::ModelUnavailable {
                user_message: reason,
                developer_message: format!("{id}: removal refused (not Almend's folder)"),
                recovery: vec![],
            });
        }
        if matches!(
            lock(&self.state).get(id),
            None | Some(DownloadState::NotDownloaded)
        ) && !self.is_external(id)
        {
            return Err(CoreError::ModelUnavailable {
                user_message: format!("{} isn't downloaded, so there's nothing to remove.", e.name),
                developer_message: format!("begin_remove: {id} not downloaded"),
                recovery: vec![],
            });
        }
        if let Some(task) = lock(&self.tasks).remove(id) {
            task.handle.abort();
        }
        let token = self.next_generation.fetch_add(1, Ordering::Relaxed);
        lock(&self.removing).insert(id.to_string(), token);
        lock(&self.remove_errors).remove(id);
        self.emit(&e);
        Ok(token)
    }

    /// Undo for [`Self::begin_remove`]: the model is offered again. `false` when it isn't
    /// being removed (the undo window ended, or it was never removed).
    pub fn undo_remove(&self, id: &str) -> bool {
        let was = lock(&self.removing).remove(id).is_some();
        if was && let Some(e) = self.find(id) {
            self.emit(&e);
        }
        was
    }

    /// The end of the undo window: deletes the model's files ([`Self::remove`]) if removal
    /// `token` is still pending. `None` when Undo came first or a later removal replaced it.
    /// On failure the model stays, offered again, and its row says why.
    pub async fn finish_remove(&self, id: &str, token: u64) -> Option<Result<(), CoreError>> {
        {
            let mut removing = lock(&self.removing);
            if removing.get(id) != Some(&token) {
                return None;
            }
            removing.remove(id);
        }
        let result = self.remove(id).await;
        if let Err(err) = &result {
            lock(&self.remove_errors).insert(
                id.to_string(),
                crate::agent::model_error(err.clone()).message,
            );
            if let Some(e) = self.find(id) {
                self.emit(&e);
            }
        }
        Some(result)
    }

    /// Removes a downloaded model from this computer (#176): stops its download, unloads it
    /// if nothing is using it, and deletes what Almend wrote for it ([`Self::files_of`]).
    /// Refused, with nothing deleted, for models in the Hugging Face cache or a folder the
    /// user chose ([`Self::remove_blocked`]) and for a model a reply is using.
    pub async fn remove(&self, id: &str) -> Result<(), CoreError> {
        let e = self.find(id).ok_or_else(|| CoreError::ModelUnavailable {
            user_message: format!("`local:{id}` isn't a model this app knows."),
            developer_message: format!("unknown model id {id}"),
            recovery: vec![],
        })?;
        if let Some(reason) = self.remove_blocked(id) {
            return Err(CoreError::ModelUnavailable {
                user_message: reason,
                developer_message: format!("{id}: removal refused (not Almend's folder)"),
                recovery: vec![],
            });
        }
        if let Some(task) = lock(&self.tasks).remove(id) {
            task.handle.abort();
        }
        // Wait until a download of it has let go of its files.
        let _files = self.model_lock(id).lock_owned().await;
        self.release(id, &e.name).await?;
        for p in self.files_of(&e) {
            match std::fs::remove_file(&p) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    return Err(CoreError::ModelUnavailable {
                        user_message: format!(
                            "{} couldn't be removed: {}. Close other apps using it and try again.",
                            e.name,
                            std::io::Error::from(err.kind())
                        ),
                        developer_message: format!("remove {}: {err}", p.display()),
                        recovery: vec![],
                    });
                }
                _ => {}
            }
        }
        lock(&self.traits).remove(id);
        if let Err(err) = lock(&self.probes).remove(id) {
            tracing::warn!("tool-probes.json: {err}");
        }
        if self.is_external(id) {
            // Empty Hub folders go too; refresh_externals sends the row's removal.
            if let Some(x) = self.external(id) {
                let hf = self.dir.join("hf");
                let mut d = x.path.parent().map(Path::to_path_buf);
                while let Some(dir) = d {
                    if dir == hf || !dir.starts_with(&hf) || std::fs::remove_dir(&dir).is_err() {
                        break;
                    }
                    d = dir.parent().map(Path::to_path_buf);
                }
            }
            self.refresh_externals();
        } else {
            lock(&self.fits).insert(e.id.clone(), self.estimated_fit(&e));
            self.set(id, DownloadState::NotDownloaded);
        }
        Ok(())
    }

    fn cache_external(&self, id: &str) -> Result<External, CoreError> {
        self.external(id)
            .filter(|x| x.origin == ModelOrigin::HfCache)
            .ok_or_else(|| CoreError::ModelUnavailable {
                user_message: "That model isn't in your Hugging Face cache anymore.".into(),
                developer_message: format!("{id}: not a Hugging Face cache model"),
                recovery: vec![],
            })
    }

    /// Whether `id` is the chat or search model loaded right now.
    pub async fn is_loaded(&self, id: &str) -> bool {
        self.loaded
            .lock()
            .await
            .as_ref()
            .is_some_and(|(cur, _)| cur == id)
            || self
                .embedding
                .lock()
                .await
                .as_ref()
                .is_some_and(|(cur, _, _)| cur == id)
    }

    /// "Stop using in Almend" for a Hugging Face cache model: unloaded (refused, with nothing
    /// changed, while a reply is using it), then left out of every list until [`Self::use_again`].
    /// The file isn't touched. Returns the key [`Self::use_again`] takes.
    pub async fn stop_using(&self, id: &str) -> Result<String, CoreError> {
        let x = self.cache_external(id)?;
        let _files = self.model_lock(id).lock_owned().await;
        self.release(id, &x.entry.name).await?;
        let entry = crate::hidden_models::HiddenModel {
            key: hide_key(&x),
            name: x.entry.name.clone(),
            repo: x.entry.repo.clone(),
            size: x.entry.size,
        };
        lock(&self.hidden)
            .insert(entry)
            .map_err(|e| CoreError::ModelUnavailable {
                user_message: format!(
                    "{} wasn't hidden: the choice couldn't be saved ({}).",
                    x.entry.name,
                    std::io::Error::from(e.kind())
                ),
                developer_message: format!("hidden-models.json: {e}"),
                recovery: vec![],
            })?;
        self.refresh_externals();
        Ok(hide_key(&x))
    }

    /// Undo for [`Self::stop_using`]: the model is listed again.
    pub fn use_again(&self, key: &str) -> Result<(), CoreError> {
        let removed = lock(&self.hidden)
            .remove(key)
            .map_err(|e| CoreError::ModelUnavailable {
                user_message: format!(
                    "The choice couldn't be saved ({}).",
                    std::io::Error::from(e.kind())
                ),
                developer_message: format!("hidden-models.json: {e}"),
                recovery: vec![],
            })?;
        if removed {
            self.refresh_externals();
        }
        Ok(())
    }

    /// Cache models the person stopped using and the last scan found.
    pub fn hidden_models(&self) -> Vec<crate::hidden_models::HiddenModel> {
        lock(&self.hidden_found).clone()
    }

    fn cached_model(&self, x: &External) -> Result<dn_models::cache::CachedModel, CoreError> {
        let gone = || CoreError::ModelUnavailable {
            user_message: format!(
                "{} isn't in the cache where it was found. Nothing was deleted.",
                x.entry.name
            ),
            developer_message: format!("{}: not found by a new scan", x.path.display()),
            recovery: vec![],
        };
        let cache = self.hf_cache.as_deref().ok_or_else(gone)?;
        dn_models::cache::discover(cache)
            .into_iter()
            .find(|c| c.path == x.path)
            .ok_or_else(gone)
    }

    /// What deleting a Hugging Face cache model would do, for the dialog: the folder, and how
    /// much space is freed (a file another revision or repo of the cache uses stays).
    pub fn cache_removal_preview(&self, id: &str) -> Result<CacheRemovalView, CoreError> {
        let x = self.cache_external(id)?;
        let cache = self
            .hf_cache
            .as_deref()
            .ok_or_else(|| CoreError::ModelUnavailable {
                user_message: "The Hugging Face cache isn't known here.".into(),
                developer_message: "no hf_cache".into(),
                recovery: vec![],
            })?;
        let plan = dn_models::cache_remove::plan(cache, &self.cached_model(&x)?).map_err(|r| {
            CoreError::ModelUnavailable {
                user_message: format!("{} Nothing was deleted.", r.0),
                developer_message: format!("{id}: removal refused: {r}"),
                recovery: vec![],
            }
        })?;
        let view_of = |token: String| CacheRemovalView {
            token,
            files: plan.files.clone(),
            folder: plan.folder.display().to_string(),
            freed: plan.freed,
            shared_kept: plan.shared_kept as u32,
        };
        let token = dn_core::Id::new().to_string();
        let view = view_of(token.clone());
        let mut pending = lock(&self.cache_plans);
        let now = Instant::now();
        // Expired plans, and any earlier plan for this model, are dropped.
        pending.retain(|_, p| p.expires > now && p.model != id);
        pending.insert(
            token,
            PendingRemoval {
                model: id.to_string(),
                plan,
                expires: now + CACHE_PLAN_TTL,
            },
        );
        Ok(view)
    }

    /// Deletes a Hugging Face cache model's files, after the person confirmed it. Checked
    /// again here ([`dn_models::cache_remove::plan`]); refused with nothing deleted on
    /// anything unexpected, or while a reply is using the model. A failure part-way says what
    /// was already deleted.
    pub async fn delete_cache_model(
        &self,
        id: &str,
        token: &str,
    ) -> Result<CacheDeleted, CoreError> {
        let refuse = |why: &str| CoreError::ModelUnavailable {
            user_message: format!("{why} Nothing was deleted."),
            developer_message: format!("{id}: delete refused: {why}"),
            recovery: vec![],
        };
        // One time only: the token is spent whatever happens next.
        let shown = lock(&self.cache_plans)
            .remove(token)
            .ok_or_else(|| refuse("This deletion wasn't confirmed, or was already used."))?;
        if shown.model != id {
            return Err(refuse("This deletion was shown for another model."));
        }
        if shown.expires <= Instant::now() {
            return Err(refuse("The confirmation timed out. Open the dialog again."));
        }
        let x = self.cache_external(id)?;
        let cache = self
            .hf_cache
            .clone()
            .ok_or_else(|| CoreError::ModelUnavailable {
                user_message: "The Hugging Face cache isn't known here.".into(),
                developer_message: "no hf_cache".into(),
                recovery: vec![],
            })?;
        let plan = dn_models::cache_remove::plan(&cache, &self.cached_model(&x)?).map_err(|r| {
            CoreError::ModelUnavailable {
                user_message: format!("{} Nothing was deleted.", r.0),
                developer_message: format!("{id}: removal refused: {r}"),
                recovery: vec![],
            }
        })?;
        if plan != shown.plan {
            return Err(refuse("The files changed since they were shown."));
        }
        let _files = self.model_lock(id).lock_owned().await;
        self.release(id, &x.entry.name).await?;
        let result = shown.plan.execute();
        lock(&self.traits).remove(id);
        if let Err(err) = lock(&self.probes).remove(id) {
            tracing::warn!("tool-probes.json: {err}");
        }
        if let Err(err) = lock(&self.hidden).remove(&hide_key(&x)) {
            tracing::warn!("hidden-models.json: {err}");
        }
        self.refresh_externals();
        match result {
            Ok(done) => Ok(CacheDeleted {
                freed: done.freed,
                removed: done.removed as u32,
            }),
            Err(f) => Err(CoreError::ModelUnavailable {
                user_message: format!(
                    "Deleting {} stopped: {} ({}). Already deleted: {} file{}, {} freed. The rest is still in the cache.",
                    x.entry.name,
                    f.message,
                    f.path,
                    f.done.removed,
                    if f.done.removed == 1 { "" } else { "s" },
                    human_size(f.done.freed),
                ),
                developer_message: format!("{id}: delete failed at {}: {}", f.path, f.message),
                recovery: vec![],
            }),
        }
    }

    /// The one-time tool-call check (T-INF-26) for a local chat model whose chat template
    /// doesn't say whether it makes tool calls. Started by the user: loads the model and sends
    /// it one tiny request with one tool ([`crate::tool_probe`]); the answer is stored as
    /// "checked" and the row updates. Local models only; nothing goes to a provider.
    pub async fn check_tools(&self, id: &str) -> Result<dn_models::kind::TraitsView, CoreError> {
        use dn_models::kind::{ModelKind, ToolSupport};
        let e = self.find(id).ok_or_else(|| CoreError::ModelUnavailable {
            user_message: format!("`local:{id}` isn't a model this app knows."),
            developer_message: format!("check_tools: unknown model id {id}"),
            recovery: vec![],
        })?;
        let traits = self.row(&e).traits.map(|t| t.traits);
        let Some(t) = traits.filter(|t| t.kind == ModelKind::Chat) else {
            return Err(CoreError::ModelUnavailable {
                user_message: format!("{} isn't a chat model, so it makes no tool calls.", e.name),
                developer_message: format!("check_tools: {id} is not a chat model"),
                recovery: vec![],
            });
        };
        if t.tool_support == ToolSupport::Supported {
            return Ok(t.into());
        }
        let model = self.chat_model(id).await?;
        let calls = crate::tool_probe::probe(
            &*model,
            ModelRef::Local {
                model_id: id.to_string(),
            },
        )
        .await?;
        if let Err(err) = lock(&self.probes).set(id, calls) {
            tracing::warn!("tool-probes.json: {err}");
        }
        self.emit(&e);
        Ok(t.checked(calls).into())
    }

    /// What "Try this model" (#1249) may run on: the model must be a chat model that is on
    /// disk, not blocked, and not left out for lack of memory. Returns the identity of the exact
    /// file: the catalogue's SHA-256 for a downloaded model (the marker must still say so), or
    /// size and modification time for one the person brought (no hash is known for it), so a
    /// result is shown only for the file it was run on.
    pub async fn check_target(&self, id: &str) -> Result<String, CoreError> {
        use dn_models::kind::ModelKind;
        let unavailable = |user: String, dev: String| CoreError::ModelUnavailable {
            user_message: user,
            developer_message: dev,
            recovery: vec![],
        };
        let e = self.find(id).ok_or_else(|| {
            unavailable(
                format!("`local:{id}` isn't a model this app knows."),
                format!("model_check: unknown model id {id}"),
            )
        })?;
        if self.blocked(&e).is_some() {
            return Err(unavailable(
                format!("{} is blocked by Almend, so it can't be tried.", e.name),
                format!("model_check: {id} is blocked"),
            ));
        }
        if !self.is_ready(id) {
            return Err(unavailable(
                format!("{} isn't on this computer yet.", e.name),
                format!("model_check: {id} has no file"),
            ));
        }
        if self.wont_fit(id) {
            return Err(unavailable(
                format!("{} won't fit in this computer's memory.", e.name),
                format!("model_check: {id} fit MemoryBlocked"),
            ));
        }
        if !self
            .row(&e)
            .traits
            .is_some_and(|t| t.traits.kind == ModelKind::Chat)
        {
            return Err(unavailable(
                format!("{} isn't a chat model.", e.name),
                format!("model_check: {id} is not a chat model"),
            ));
        }
        let path = self.path(&e);
        if self.is_external(id) || e.sha256.is_empty() {
            let m = tokio::fs::metadata(&path).await.map_err(|err| {
                unavailable(
                    format!("{} can't be read.", e.name),
                    format!("model_check: {}: {err}", path.display()),
                )
            })?;
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            return Ok(format!("file:{}:{}:{}", m.len(), mtime, path.display()));
        }
        if dn_models::download::is_verified(&path, e.size, &e.sha256).await {
            Ok(format!("sha256:{}", e.sha256.to_ascii_lowercase()))
        } else {
            Err(unavailable(
                format!(
                    "{} doesn't match its checksum. Download it again in Settings → Models.",
                    e.name
                ),
                format!("model_check: {id}: the verified marker doesn't match the catalogue"),
            ))
        }
    }

    /// Cancels a catalogue download (#176): stops it and deletes the partial file, so the row
    /// is back to "not downloaded". A finished download is left alone.
    pub async fn cancel_download(&self, id: &str) -> Result<(), CoreError> {
        let e = self
            .catalog
            .get(id)
            .cloned()
            .ok_or_else(|| CoreError::ModelUnavailable {
                user_message: format!("`local:{id}` isn't a catalogue model."),
                developer_message: format!("cancel_download: unknown catalogue id {id}"),
                recovery: vec![],
            })?;
        if let Some(task) = lock(&self.tasks).remove(id) {
            task.handle.abort();
        }
        let _files = self.model_lock(id).lock_owned().await;
        // A downloaded model, or one being removed (its removal deletes the files), is left alone.
        if self.is_ready(id) || lock(&self.removing).contains_key(id) {
            return Ok(());
        }
        let p = self.path(&e);
        for suffix in [".part", ".lock"] {
            let f = suffixed(&p, suffix);
            if let Err(err) = std::fs::remove_file(&f)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                return Err(CoreError::ModelUnavailable {
                    user_message: format!(
                        "The partial download of {} couldn't be deleted: {}.",
                        e.name,
                        std::io::Error::from(err.kind())
                    ),
                    developer_message: format!("remove {}: {err}", f.display()),
                    recovery: vec![],
                });
            }
        }
        self.set(id, DownloadState::NotDownloaded);
        Ok(())
    }

    /// Lets go of the loaded chat and embedding models and waits for each to free its context.
    /// A model a reply or an embedding run still uses is freed when that ends (the caller
    /// cancels replies first; both slots free on the last user's drop). At app exit this has to finish before the process ends:
    /// llama.cpp's GPU teardown aborts if a model or context is still alive then (#1082).
    pub async fn unload_all(&self) {
        if let Some((_, m)) = self.loaded.lock().await.take() {
            match Arc::try_unwrap(m) {
                Ok(idle) => idle.unload_now().await,
                Err(in_use) => drop(in_use),
            }
        }
        if let Some((_, m, _)) = self.embedding.lock().await.take()
            && let Ok(idle) = Arc::try_unwrap(m)
            && let Err(e) = idle.unload().await
        {
            tracing::warn!("could not unload the embedding model: {e}");
        }
    }

    /// App exit: no model loads from now on (a background job asking for one gets an error,
    /// not a model that nothing would free), and the loaded ones are freed ([`Self::unload_all`]).
    pub async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.unload_all().await;
    }

    fn check_open(&self) -> Result<(), CoreError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(CoreError::ModelUnavailable {
                user_message: "Almend is closing.".into(),
                developer_message: "local models are closed for exit".into(),
                recovery: vec![],
            });
        }
        Ok(())
    }

    /// Stops every download (app exit). Partial files stay for the next start.
    pub fn pause_all(&self) {
        let ids: Vec<String> = lock(&self.tasks).keys().cloned().collect();
        for id in ids {
            self.pause(&id);
        }
    }

    /// The models folder (shown in Settings › Models).
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// This computer, for fit checks.
    /// Where local models run, for the UI; `None` until detected.
    pub fn compute(&self) -> Option<dn_models::compute::Compute> {
        lock(&self.compute).clone()
    }

    /// Size models for `machine` (with its GPU) from now on, and re-rate the catalogue.
    pub fn set_compute(&self, machine: Machine, compute: dn_models::compute::Compute) {
        *lock(&self.machine) = machine;
        *lock(&self.compute) = Some(compute);
        for e in &self.catalog.models {
            if !self.is_ready(&e.id) {
                lock(&self.fits).insert(e.id.clone(), self.estimated_fit(e));
                self.emit(e);
            }
        }
    }

    pub fn machine(&self) -> Machine {
        *lock(&self.machine)
    }

    /// Fit in the screen's terms.
    pub fn fit_view_for(&self, report: &FitReport, estimated: bool) -> FitView {
        fit_view(report, estimated)
    }

    /// Marks `dir` as the app's own folder (removed whole by [`Self::delete_all`]).
    pub fn set_owns_dir(&mut self, owns: bool) {
        self.owns_dir = owns;
    }

    /// What the app wrote under the models folder: catalogue files with their partial,
    /// checksum and lock files, and the `hf/` tree of Hub downloads (with sidecar
    /// manifests). Anything else in a user-chosen folder is not ours.
    fn our_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for e in &self.catalog.models {
            if !e.has_plain_file_name() {
                continue;
            }
            // The models folder's own file, never an adopted external's path (#1641).
            let p = self.dir.join(&e.file);
            for suffix in [".part", ".sha256", ".lock"] {
                out.push(suffixed(&p, suffix));
            }
            out.push(p);
        }
        out.push(self.dir.join("hf"));
        out.push(self.dir.join(CHECKS_FILE));
        out
    }

    /// The model check (#421) before the model `name` at `path` loads. Blocked findings and
    /// Warnings refuse it (until a person can accept a Warning, which needs the designed
    /// screens). A copy whose template differs from its original loads with the original.
    async fn check_before_load(&self, name: &str, path: &Path) -> Result<Checked, CoreError> {
        use dn_models::check::{self, OnWarnings, Verdict};
        let mut origin = check::origin_of(path, self.hf_cache.as_deref(), Some(&self.dir));
        // The models this app knows are its originals (the built-in catalogue in the app).
        origin.catalog = Some(self.catalog.clone());
        origin.render = Some(dn_inference::llamacpp::render_probes);
        if self.check_online {
            match dn_models::hub::HubClient::new(dn_models::hub::HubConfig::from_env()) {
                Ok(hub) => {
                    // A copy of a catalogue model with another template needs the original:
                    // read once from the Hub. If that fails, the check says the original
                    // couldn't be read.
                    if let Err(e) = check::ensure_original(path, &origin, &hub).await {
                        tracing::warn!(model = %path.display(), "model check: {e}");
                    }
                    // A file in the Hugging Face cache is compared with the hash the Hub lists
                    // for it: one listing request, only when there's no stored result.
                    if let Some(hf) = origin.hf_cache.clone()
                        && self.checks.needs_hub(path, &origin)
                    {
                        origin.hub_sha256 = check::hub_hashes(path, &hf, &hub).await;
                    }
                }
                Err(e) => tracing::warn!("model check: {e}"),
            }
        }
        let (checks, p, o) = (Arc::clone(&self.checks), path.to_path_buf(), origin.clone());
        let verdict = tauri::async_runtime::spawn_blocking(move || {
            check::gate(&p, &o, &checks, OnWarnings::Refuse, &[], |_| {})
        })
        .await
        .map_err(|e| CoreError::ModelUnavailable {
            user_message: format!("{name} couldn't be checked for known issues, so it isn't used."),
            developer_message: format!("model check {}: {e}", path.display()),
            recovery: vec![RecoveryAction::Retry {
                after_seconds: None,
            }],
        })?;
        if let Some(e) = self.checks.take_save_error() {
            tracing::warn!("model check: {e}");
        }
        match verdict {
            Verdict::Load(r, key) => {
                // Only notes reach here (Warnings are refused): e.g. the original template is
                // used instead of this copy's.
                for f in &r.findings {
                    tracing::info!(
                        model = %path.display(),
                        rule = %f.code,
                        "model check: {} ({})",
                        f.reason,
                        f.detail
                    );
                }
                Ok(Checked {
                    name: name.to_string(),
                    path: path.to_path_buf(),
                    origin,
                    key: *key,
                    template: r.template,
                    checked_template: r.checked_template,
                })
            }
            Verdict::Refuse(r) => Err(CoreError::ModelUnavailable {
                user_message: format!(
                    "{name} was checked for known issues and can't be used. {}",
                    r.findings.first().map(|f| f.reason.as_str()).unwrap_or("")
                ),
                developer_message: format!(
                    "model check {}: {}",
                    path.display(),
                    check::reasons(&r)
                ),
                recovery: vec![RecoveryAction::ChooseModelForSlot {
                    agent_id: crate::agent::AGENT_ID.into(),
                    slot_id: "primary".into(),
                }],
            }),
        }
    }

    /// Bytes "Delete all" would free: the whole folder when it is ours, else our files in
    /// it. Blocking.
    pub fn disk_usage(&self) -> u64 {
        if self.owns_dir {
            return dir_size(&self.dir);
        }
        self.our_paths()
            .iter()
            .map(|p| match std::fs::symlink_metadata(p) {
                Ok(m) if m.is_dir() => dir_size(p),
                Ok(m) if m.is_file() => m.len(),
                _ => 0,
            })
            .sum()
    }

    /// "Delete all local data": stops every download (waiting until each has let go of its
    /// files), lets go of the loaded model, deletes the models folder (only our files in it
    /// when the user chose the folder) and resets every row to "not downloaded". A reply still streaming keeps its model until it ends; the
    /// caller cancels replies first.
    pub async fn delete_all(&self) -> std::io::Result<()> {
        // A second line of defence (#448): even a test that built one by hand on the real
        // folder can't delete it.
        if cfg!(test) && self.dir == dn_models::download::default_models_dir() {
            return Err(std::io::Error::other(
                "a test tried to delete the real models folder",
            ));
        }
        self.pause_all();
        let locks: Vec<_> = lock(&self.model_locks).values().cloned().collect();
        for l in locks {
            drop(l.lock().await);
        }
        self.unload_all().await;
        let ignore_missing = |r: std::io::Result<()>| match r {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        if self.owns_dir {
            ignore_missing(std::fs::remove_dir_all(&self.dir))?;
        } else {
            for p in self.our_paths() {
                match std::fs::symlink_metadata(&p) {
                    Ok(m) if m.is_dir() => ignore_missing(std::fs::remove_dir_all(&p))?,
                    Ok(_) => ignore_missing(std::fs::remove_file(&p))?,
                    Err(_) => {}
                }
            }
        }
        self.scan();
        // Traits read from deleted files go; externals that remain are read again below.
        lock(&self.traits).clear();
        if let Err(err) = lock(&self.probes).clear() {
            tracing::warn!("tool-probes.json: {err}");
        }
        // Hub downloads went with the folder; cache models (not ours) stay listed.
        self.refresh_externals();
        for e in &self.catalog.models {
            self.emit(e);
        }
        Ok(())
    }

    /// The cheap checks before a chat model loads, with no I/O: the id is known, the model
    /// chats, is downloaded and fits this computer. A turn runs them before it reserves the
    /// chat, so a model that can't load is refused before anything is written (#944).
    pub fn preflight_chat(&self, id: &str) -> Result<CatalogEntry, CoreError> {
        let e = self.find(id).ok_or_else(|| CoreError::ModelUnavailable {
            user_message: format!("`local:{id}` isn't a model this app knows."),
            developer_message: format!("unknown catalogue id {id}"),
            recovery: vec![],
        })?;
        if !e.capabilities.contains(&Capability::Chat) {
            return Err(CoreError::ModelUnavailable {
                user_message: format!("{} can't chat. Choose a chat model.", e.name),
                developer_message: format!("{id}: not a chat model ({:?})", e.capabilities),
                recovery: vec![RecoveryAction::ChooseModelForSlot {
                    agent_id: crate::agent::AGENT_ID.into(),
                    slot_id: "primary".into(),
                }],
            });
        }
        if !self.is_ready(id) {
            return Err(CoreError::ModelUnavailable {
                user_message: format!(
                    "{} isn't downloaded yet. Download it in Settings → Models.",
                    e.name
                ),
                developer_message: format!("{id} not downloaded"),
                recovery: vec![RecoveryAction::DownloadModel {
                    capability: Capability::Chat,
                }],
            });
        }
        if self.wont_fit(id) {
            return Err(CoreError::ModelUnavailable {
                user_message: format!(
                    "{} won't fit in this computer's memory. Choose a smaller model.",
                    e.name
                ),
                developer_message: format!("{id}: fit MemoryBlocked"),
                recovery: vec![RecoveryAction::ChooseModelForSlot {
                    agent_id: crate::agent::AGENT_ID.into(),
                    slot_id: "primary".into(),
                }],
            });
        }
        Ok(e)
    }

    /// The `ChatModel` for `local:<id>`: loads the file on first use. Switching models drops
    /// the app's reference to the previous one; it is unloaded as soon as no reply uses it.
    pub async fn chat_model(&self, id: &str) -> Result<Arc<dyn ChatModel>, CoreError> {
        self.chat_model_unless(id, &AtomicBool::new(false)).await
    }

    /// [`Self::chat_model`] for a turn the person can stop. The weights can't be read
    /// part-way, so when `abandoned` is set (Stop) or the app is closing, the model is not
    /// started if it hasn't begun, and is unloaded again if the read finishes afterwards:
    /// a stopped load never leaves its weights in memory.
    pub async fn chat_model_unless(
        &self,
        id: &str,
        abandoned: &AtomicBool,
    ) -> Result<Arc<dyn ChatModel>, CoreError> {
        let e = self.preflight_chat(id)?;
        let mut loaded = self.loaded.lock().await;
        self.check_open()?;
        // Stopped while waiting behind another load: don't start this one.
        let stopped = || CoreError::ModelUnavailable {
            user_message: "Stopped before the model loaded.".into(),
            developer_message: format!("load {id} abandoned"),
            recovery: vec![],
        };
        if abandoned.load(Ordering::SeqCst) {
            return Err(stopped());
        }
        if let Some((cur, m)) = loaded.as_ref()
            && cur == id
        {
            let m: Arc<dyn ChatModel> = m.clone();
            return Ok(m);
        }
        // Let go of the previous model first. If no reply holds it, unload it and wait, so
        // its weights are freed before the new ones are read; otherwise it unloads when the
        // last reply using it ends (Resident's Drop).
        if let Some((_, old)) = loaded.take() {
            match Arc::try_unwrap(old) {
                Ok(idle) => idle.unload_now().await,
                Err(in_use) => drop(in_use),
            }
        }
        let path = self.path(&e);
        let checked = self.check_before_load(&e.name, &path).await?;
        let mut opts = {
            let (path, machine, pin) = (path.clone(), self.machine(), e.load);
            tauri::async_runtime::spawn_blocking(move || load_options(&path, &machine, pin))
                .await
                .unwrap_or_default()
        };
        opts.sampling = e.sampling.map(model_sampling);
        checked.confirm_load(&mut opts)?;
        let kv_bytes = {
            let (path, n_ctx, kv) = (path.clone(), opts.n_ctx, opts.kv_cache);
            tauri::async_runtime::spawn_blocking(move || {
                let g = Gguf::open(&path).ok()?;
                // The estimator knows two cache types; the app loads with those.
                let kv = match kv {
                    KvCacheQuant::F16 => dn_models::fit::KvType::F16,
                    KvCacheQuant::Q8_0 => dn_models::fit::KvType::Q8_0,
                    _ => return None,
                };
                Some(ModelFootprint::from_gguf(&g).kv_bytes(n_ctx?, kv))
            })
            .await
            .ok()
            .flatten()
            .unwrap_or(0)
        };
        let placement = if opts.gpu_layers.is_some() || opts.moe_offload != MoeOffload::None {
            "split"
        } else if matches!(self.machine().memory, dn_models::fit::MemoryKind::CpuOnly) {
            "cpu"
        } else {
            "gpu"
        };
        let meta = LoadedMeta {
            id: id.to_string(),
            name: e.name.clone(),
            quant: Some(e.quant.clone()).filter(|q| !q.is_empty()),
            weights_bytes: e.size,
            kv_bytes,
            n_ctx: opts.n_ctx.unwrap_or(0),
            placement,
        };
        let m = LoadedModel::load(Arc::clone(&self.backend), &ModelSpec::gguf(path), &opts)
            .await
            .map_err(|err| CoreError::ModelUnavailable {
                user_message: format!("{} couldn't be loaded. It may not fit in memory.", e.name),
                developer_message: format!("load {id}: {err}"),
                recovery: vec![RecoveryAction::ChooseModelForSlot {
                    agent_id: crate::agent::AGENT_ID.into(),
                    slot_id: "primary".into(),
                }],
            })?;
        let m = Resident::new(m);
        // Stopped, or the app began closing, while the weights were being read: free them now
        // rather than keep a model nobody is waiting for (and that exit would wait on).
        if abandoned.load(Ordering::SeqCst) {
            m.unload_now().await;
            return Err(stopped());
        }
        if let Err(closing) = self.check_open() {
            m.unload_now().await;
            return Err(closing);
        }
        let m = Arc::new(m);
        *loaded = Some((id.to_string(), Arc::clone(&m)));
        *lock(&self.loaded_meta) = Some(meta);
        let m: Arc<dyn ChatModel> = m;
        Ok(m)
    }

    /// Unloads the chat model `id` now, to free its memory. The next message to it loads it
    /// again as for a first use. Not while a reply is being written with it, and not while
    /// a model is loading (both give `Busy`).
    pub async fn unload_chat(&self, id: &str) -> Result<(), UnloadError> {
        let mut loaded = self.loaded.try_lock().map_err(|_| UnloadError::Loading)?;
        let Some((cur, m)) = loaded.take() else {
            return Err(UnloadError::NotLoaded);
        };
        if cur != id {
            *loaded = Some((cur, m));
            return Err(UnloadError::NotLoaded);
        }
        match Arc::try_unwrap(m) {
            Ok(idle) => {
                idle.unload_now().await;
                *lock(&self.loaded_meta) = None;
                Ok(())
            }
            Err(in_use) => {
                let name = lock(&self.loaded_meta)
                    .as_ref()
                    .filter(|m| m.id == cur)
                    .map_or_else(|| "The model".to_string(), |m| m.name.clone());
                *loaded = Some((cur, in_use));
                Err(UnloadError::Busy { name })
            }
        }
    }

    /// The chat models held in memory now (at most one today), for the Performance tab.
    pub async fn loaded_chat_models(&self) -> Vec<LoadedChatModel> {
        let loaded = self.loaded.lock().await;
        let Some((id, m)) = loaded.as_ref() else {
            return vec![];
        };
        let meta = lock(&self.loaded_meta);
        let Some(meta) = meta.as_ref().filter(|m| &m.id == id) else {
            return vec![];
        };
        vec![LoadedChatModel {
            id: meta.id.clone(),
            name: meta.name.clone(),
            quant: meta.quant.clone(),
            weights_bytes: meta.weights_bytes,
            kv_bytes: meta.kv_bytes,
            n_ctx: meta.n_ctx,
            placement: meta.placement.into(),
            last_used_unix_ms: m.last_used.load(Ordering::Relaxed),
            in_use: Arc::strong_count(m) > 1,
        }]
    }

    /// The embedding model `local:<id>` for knowledge search (#116): loaded on first use and
    /// kept in its own slot, so it never evicts the chat model. Same refusals as
    /// [`Self::chat_model`]: not an embedding model, not downloaded, or won't fit. Comes with
    /// the SHA-256 of the file it was loaded from: the catalogue's, which the download
    /// verified the file against. `None` for a model from elsewhere (a Hub download or the
    /// Hugging Face cache), which the catalogue has no hash for.
    pub async fn embedding_model(
        &self,
        id: &str,
    ) -> Result<(Arc<ResidentEmbedding<B>>, Option<String>), CoreError> {
        let unavailable = |user: String, dev: String| CoreError::ModelUnavailable {
            user_message: user,
            developer_message: dev,
            recovery: vec![RecoveryAction::DownloadModel {
                capability: Capability::Embedding,
            }],
        };
        let e = self.find(id).ok_or_else(|| {
            unavailable(
                format!("`local:{id}` isn't a model this app knows."),
                format!("unknown catalogue id {id}"),
            )
        })?;
        if !e.capabilities.contains(&Capability::Embedding) {
            return Err(unavailable(
                format!(
                    "{} isn't an embedding model. Choose one for Embeddings.",
                    e.name
                ),
                format!("{id}: not an embedding model ({:?})", e.capabilities),
            ));
        }
        if !self.is_ready(id) {
            return Err(unavailable(
                format!(
                    "{} isn't downloaded yet. Download it in Settings → Models.",
                    e.name
                ),
                format!("{id} not downloaded"),
            ));
        }
        if self.wont_fit(id) {
            return Err(unavailable(
                format!("{} won't fit in this computer's memory.", e.name),
                format!("{id}: fit MemoryBlocked"),
            ));
        }
        let mut slot = self.embedding.lock().await;
        self.check_open()?;
        if let Some((cur, m, sha)) = slot.as_ref()
            && cur == id
        {
            return Ok((Arc::clone(m), sha.clone()));
        }
        if let Some((_, old, _)) = slot.take()
            && let Ok(idle) = Arc::try_unwrap(old)
            && let Err(err) = idle.unload().await
        {
            tracing::warn!("could not unload the embedding model: {err}");
        }
        // At most the model's training context (512 tokens for nomic-embed-text v2 MoE, 2048
        // for v1.5): text past it is cut rather than embedded at positions the model never
        // saw. A small embedding model needs no GPU/CPU split (`load_options`).
        let path = self.path(&e);
        let checked = self.check_before_load(&e.name, &path).await?;
        // The catalogue's hash, not a re-read of the file (hundreds of MB at every load): the
        // download wrote the `.sha256` marker only after the file hashed to it
        // (`dn_models::download`), the marker still says so with the file at its size, and
        // `confirm()` below makes sure the file is still the one the check saw. A marker that
        // no longer matches is refused, never reported as the catalogue's hash.
        let sha256 = if self.is_external(id) || e.sha256.is_empty() {
            None
        } else if dn_models::download::is_verified(&path, e.size, &e.sha256).await {
            Some(e.sha256.clone())
        } else {
            return Err(unavailable(
                format!(
                    "{} doesn't match its checksum. Download it again in Settings → Models.",
                    e.name
                ),
                format!("{id}: the verified marker doesn't match the catalogue's sha256"),
            ));
        };
        let n_ctx = {
            let path = path.clone();
            tauri::async_runtime::spawn_blocking(move || embedding_ctx(&path))
                .await
                .unwrap_or(EMBED_CTX)
        };
        let opts = LoadOptions {
            n_ctx: Some(n_ctx),
            ..Default::default()
        };
        checked.confirm()?;
        let m = LoadedModel::load(Arc::clone(&self.backend), &ModelSpec::gguf(path), &opts)
            .await
            .map_err(|err| {
                unavailable(
                    format!("{} couldn't be loaded.", e.name),
                    format!("load {id}: {err}"),
                )
            })?;
        let m = Arc::new(ResidentEmbedding::new(m));
        *slot = Some((id.to_string(), Arc::clone(&m), sha256.clone()));
        Ok((m, sha256))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, size: u64, sha: &str) -> CatalogEntry {
        CatalogEntry {
            recommended: None,
            effective_context: None,
            sampling: None,
            id: id.into(),
            name: format!("Model {id}"),
            repo: "org/repo".into(),
            revision: "abc".into(),
            file: format!("{id}.gguf"),
            size,
            sha256: sha.into(),
            quant: "Q4_K_M".into(),
            params_b: 0.5,
            capabilities: vec![Capability::Chat],
            license: "apache-2.0".into(),
            notes: String::new(),
            tool_support: None,
            // The fixtures' template is these test models' original.
            template_sha256: Some(dn_models::check::template_sha256(TINY_TEMPLATE)),
            tokenizer_sha256: None,
            load: None,
            upstream: None,
        }
    }

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What the model check read of the template goes to the engine with the load options, so
    /// the engine can refuse a template that changed since (#616); a changed file is refused
    /// before that.
    #[test]
    fn confirm_load_hands_the_engine_the_checked_template() {
        use dn_models::gguf::write::{V, gguf};
        let dir = Dir(std::env::temp_dir().join(format!("dn-confirm-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join("m.gguf");
        let bytes = gguf(
            &[
                ("general.architecture", V::Str("llama")),
                ("tokenizer.chat_template", V::Str("{{ messages }}")),
            ],
            &[("blk.0.attn_q.weight", &[8, 8], 0, 64)],
        );
        std::fs::write(&path, &bytes).unwrap();
        let origin = dn_models::check::Origin::default();
        let key = dn_models::check::CheckKey::of(&path, &origin).unwrap();
        let sha = dn_models::check::template_sha256("{{ messages }}");
        let checked = Checked {
            name: "m".into(),
            path: path.clone(),
            origin,
            key,
            template: None,
            checked_template: Some(sha.clone()),
        };
        let mut opts = LoadOptions::default();
        checked.confirm_load(&mut opts).unwrap();
        assert_eq!(
            opts.checked_template,
            Some(dn_inference::CheckedTemplate::Sha256(sha.clone()))
        );
        assert_eq!(opts.chat_template, None);
        // A file that changed after the check isn't loaded, and nothing is handed over.
        std::fs::write(&path, [&bytes[..], b"x"].concat()).unwrap();
        let mut again = LoadOptions::default();
        assert!(checked.confirm_load(&mut again).is_err());
        assert_eq!(again.checked_template, None);
        // A model checked as having no template is verified as having none at load, and the
        // original handed over as text needs nothing verified.
        assert_eq!(
            checked_template_of(&None, &None),
            Some(dn_inference::CheckedTemplate::Absent)
        );
        assert_eq!(checked_template_of(&Some("t".into()), &None), None);
    }

    /// The chat chip follows this machine's memory (#219): one chat model at most, none
    /// below 8 GB; the search model everywhere.
    #[test]
    fn recommended_chips_follow_the_machine_memory() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-rec-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let chips = |gb: u64| -> Vec<String> {
            LocalModels::new(
                dir.0.clone(),
                Catalog::builtin(),
                Machine::unified(gb << 30),
            )
            .rows()
            .into_iter()
            .filter(|r| r.recommended)
            .map(|r| r.id)
            .collect()
        };
        // The built-in search model is never recommended: it isn't something to choose.
        assert!(chips(4).is_empty());
        assert_eq!(chips(8), ["llama-3.2-3b-instruct-q4_k_m"]);
        assert_eq!(chips(16), ["qwen3-8b-q4_k_m"]);
    }

    #[test]
    fn scan_reads_ready_paused_and_missing() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("ready.gguf"), b"12345").unwrap();
        std::fs::write(dir.0.join("ready.gguf.sha256"), "aa\n").unwrap();
        std::fs::write(dir.0.join("half.gguf.part"), b"12").unwrap();
        // There, but not verified: a wrong size, and a missing or different marker.
        std::fs::write(dir.0.join("short.gguf"), b"123").unwrap();
        std::fs::write(dir.0.join("short.gguf.sha256"), "dd").unwrap();
        std::fs::write(dir.0.join("nomark.gguf"), b"12345").unwrap();
        std::fs::write(dir.0.join("other.gguf"), b"12345").unwrap();
        std::fs::write(dir.0.join("other.gguf.sha256"), "ff").unwrap();
        let catalog = Catalog {
            version: 1,
            models: vec![
                entry("ready", 5, "AA"),
                entry("half", 10, "bb"),
                entry("none", 10, "cc"),
                entry("short", 5, "dd"),
                entry("nomark", 5, "ee"),
                entry("other", 5, "ee"),
            ],
        };
        let lm = LocalModels::new(dir.0.clone(), catalog, Machine::cpu_only(16 << 30));
        let rows = lm.rows();
        assert_eq!(rows[0].state, DownloadState::Ready);
        assert_eq!(rows[1].state, DownloadState::Paused { done: 2, total: 10 });
        assert_eq!(rows[2].state, DownloadState::NotDownloaded);
        assert_eq!(rows[2].model_ref, "local:none");
        assert!(rows[2].fit.estimated);
        // Never "not downloaded" (which would offer a fresh download as if nothing was there).
        for r in &rows[3..] {
            assert_eq!(
                r.state,
                DownloadState::Failed {
                    message: UNVERIFIED_FILE.into(),
                    done: 0,
                    total: 5
                },
                "{}",
                r.id
            );
        }
        assert_eq!(lm.ready().len(), 1);
    }

    #[test]
    fn small_models_fit_and_huge_ones_do_not() {
        let mut small = entry("s", 500_000_000, "x");
        small.params_b = 0.5;
        let mut huge = entry("h", 80_000_000_000, "x");
        huge.params_b = 140.0;
        let m = Machine::cpu_only(16 << 30);
        assert_eq!(
            dn_models::fit(&estimated_footprint(&small), &m).status,
            FitStatus::Ready
        );
        assert_eq!(
            dn_models::fit(&estimated_footprint(&huge), &m).status,
            FitStatus::MemoryBlocked
        );
    }

    /// Qwen3-30B-A3B-like MoE footprint (18.6 GB, 48 layers, ~94% experts).
    fn moe_30b() -> ModelFootprint {
        ModelFootprint {
            weight_bytes: 18_600_000_000,
            expert_bytes: 17_500_000_000,
            expert_count: 0,
            expert_used: 0,
            n_params: 30_500_000_000,
            n_layer: 48,
            n_ctx_train: 40_960,
            n_vocab: 151_936,
            n_embd: 2048,
            kv_elems_per_token: 48 * 4 * 256,
            swa_kv_elems_per_token: 0,
            sliding_window: 0,
            quant: Some("Q4_K_M".into()),
            embedding: false,
        }
    }

    /// Qwen3-8B Q4_K_M: 5.0 GB, 36 layers, 8 KV heads of 128, trained for 40,960 tokens.
    fn qwen3_8b() -> ModelFootprint {
        ModelFootprint {
            weight_bytes: 5_030_000_000,
            expert_bytes: 0,
            expert_count: 0,
            expert_used: 0,
            n_params: 8_190_000_000,
            n_layer: 36,
            n_ctx_train: 40_960,
            n_vocab: 151_936,
            n_embd: 4096,
            kv_elems_per_token: 36 * 8 * 256,
            swa_kv_elems_per_token: 0,
            sliding_window: 0,
            quant: Some("Q4_K_M".into()),
            embedding: false,
        }
    }

    /// A model that only reports a loaded context of `n` tokens; the assembler estimates sizes.
    struct Loaded(u32);
    impl ChatModel for Loaded {
        fn chat(&self, _req: dn_core::chat::ChatRequest) -> dn_core::chat::EventStream {
            unreachable!("the assembler doesn't call the model")
        }
        fn limits<'a>(
            &'a self,
            _model: &'a ModelRef,
        ) -> dn_core::chat::BoxFuture<'a, dn_core::chat::ModelLimits> {
            let l = dn_core::chat::ModelLimits::known(self.0, dn_core::chat::LimitSource::Loaded);
            Box::pin(async move { l })
        }
    }

    /// The chat of #1095 as the app builds it: its own system prompt and answer rules, the
    /// artifact, data and contrast tools, then "Hi", "create a to do list artefact" (one React
    /// artifact) and the short report that "Ask to fix" sends.
    async fn assemble_the_three_turns(
        n_ctx: u32,
    ) -> Result<dn_runtime::Assembled, dn_runtime::AssembleError> {
        use dn_core::chat::{ChatMessage, Role, ToolCall};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills");
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        let guides = vec![
            (
                "artifact-checklist".to_string(),
                "A list the person ticks off.".to_string(),
            ),
            (
                "artifact-design".to_string(),
                "How a page should look.".to_string(),
            ),
        ];
        let mut tools: Vec<_> = dn_artifacts::tool_specs()
            .into_iter()
            .map(|s| {
                if s.name == dn_artifacts::protocol::TOOL_GUIDE {
                    dn_artifacts::protocol::guide_spec(&guides)
                } else {
                    s
                }
            })
            .collect();
        tools.extend([
            dn_data::tool::spec(),
            dn_data::tool::aggregate_spec(),
            dn_tools::contrast::tool_spec(),
            dn_tools::results::more_spec(),
        ]);
        let component = "export default function App() {\n  const [items, setItems] = React.useState([]);\n  const [text, setText] = React.useState('');\n  const add = () => { if (text.trim()) { setItems([...items, { id: Date.now(), text, done: false }]); setText(''); } };\n  const toggle = (id) => setItems(items.map((i) => (i.id === id ? { ...i, done: !i.done } : i)));\n  const remove = (id) => setItems(items.filter((i) => i.id !== id));\n  return (\n    <div className=\"p-4 max-w-md mx-auto\">\n      <h1 className=\"text-xl font-bold mb-2\">To-do list</h1>\n      <div className=\"flex gap-2 mb-3\">\n        <input className=\"border rounded px-2 py-1 flex-1\" value={text} onChange={(e) => setText(e.target.value)} placeholder=\"Add a task\" />\n        <button className=\"bg-blue-600 text-white px-3 py-1 rounded\" onClick={add}>Add</button>\n      </div>\n      <ul>\n        {items.map((i) => (\n          <li key={i.id} className=\"flex items-center gap-2 py-1\">\n            <input type=\"checkbox\" checked={i.done} onChange={() => toggle(i.id)} />\n            <span className={i.done ? 'line-through text-gray-400 flex-1' : 'flex-1'}>{i.text}</span>\n            <button onClick={() => remove(i.id)} aria-label=\"Delete\">x</button>\n          </li>\n        ))}\n      </ul>\n    </div>\n  );\n}\n";
        let mut call = ChatMessage::text(Role::Assistant, "");
        call.tool_calls = vec![ToolCall {
            id: "c1".into(),
            name: "artifact_create".into(),
            arguments: serde_json::json!({
                "type": "react", "title": "To-do list", "content": component,
                "capabilities": ["storage"]
            }),
        }];
        let mut result = ChatMessage::text(
            Role::Tool,
            r#"{"id":"01a28946-b41f-76be-8f82-d80424ad38c0","ok":true,"title":"To-do list","version":1}"#,
        );
        result.tool_call_id = Some("c1".into());
        let parts = dn_runtime::Parts {
            system: vec![
                read("agents/assistant.default/prompt/v3.md"),
                read("shared/answer.rules/prompt/v2.md"),
            ],
            tools,
            turns: vec![
                ChatMessage::text(Role::User, "Hi"),
                ChatMessage::text(Role::Assistant, "Hi! How can I help?"),
                ChatMessage::text(Role::User, "create a to do list artefact"),
                call,
                result,
                ChatMessage::text(Role::Assistant, "Made the to-do list."),
            ],
            input: Some(ChatMessage::text(
                Role::User,
                "Fix this problem in the artifact: the Delete button does nothing when the list \
                 has more than one item. The artifact reported: TypeError: items.filter is not a \
                 function.",
            )),
            recap: Some("Today is 2026-12-18.".into()),
            ..Default::default()
        };
        let template = dn_core::chat::ChatRequest {
            thinking: None,
            model: "local:qwen3-8b-q4_k_m".parse().unwrap(),
            messages: vec![],
            tools: vec![],
            max_tokens: None,
            temperature: None,
            response_schema: None,
            reasoning: Default::default(),
            caller: "chat.reply".into(),
            cache_prefix: None,
            adapter: None,
            native_web_search: None,
        };
        dn_runtime::assemble(
            &Loaded(n_ctx),
            &dn_runtime::Policy::chat(),
            parts,
            &template,
            &dn_runtime::Estimator::default(),
            "test",
        )
        .await
    }

    #[tokio::test]
    async fn the_three_turn_chat_fits_the_estimated_context_but_not_the_default_one() {
        // llama.cpp's default context for this model, which the load used for every machine
        // whose placement is not split: the chat is too long on its third turn.
        let default_ctx = 8192;
        match assemble_the_three_turns(default_ctx).await {
            Err(dn_runtime::AssembleError::TooLong { needed, budget, .. }) => {
                assert!(needed > budget, "{needed} > {budget}")
            }
            other => panic!(
                "expected too long at {default_ctx}: {:?}",
                other.map(|a| a.context)
            ),
        }
        // The context the estimator chooses for a 16 GB computer with no GPU, which the load
        // now uses: it fits, and nothing of the chat is left out.
        let gib = dn_models::fit::GIB;
        let r = dn_models::fit(&qwen3_8b(), &Machine::cpu_only(16 * gib));
        let a = assemble_the_three_turns(r.recommended.n_ctx).await.unwrap();
        assert!(a.dropped.is_empty());
    }

    #[test]
    fn the_estimated_context_is_loaded_even_when_every_layer_runs_in_one_place() {
        // #1095: with no GPU (or all of it on one), the placement is not split, and the
        // load options used to fall back to llama.cpp's default of 8,192 tokens whatever
        // the estimator chose. The chat's input budget is then about 4,000 tokens, which
        // the tool schemas, the system prompt and one artifact fill.
        let gib = dn_models::fit::GIB;
        for machine in [
            Machine::cpu_only(16 * gib),
            Machine::cpu_only(32 * gib),
            Machine::unified(64 * gib),
            Machine::discrete(32 * gib, 24 * gib),
        ] {
            let r = dn_models::fit(&qwen3_8b(), &machine);
            let o = options_for(&r.recommended, 36);
            assert_eq!(
                o.n_ctx,
                Some(r.recommended.n_ctx),
                "{:?}: the estimator chose {} tokens",
                machine.memory,
                r.recommended.n_ctx
            );
            assert_eq!(o.kv_cache, kv_quant(r.recommended.kv));
        }
    }

    #[test]
    fn the_fit_carries_the_numbers_of_the_estimate_for_a_files_details() {
        let gib = dn_models::fit::GIB;
        let m = moe_30b();
        // All on the graphics memory: the estimate's own numbers, nothing split.
        let r = dn_models::fit(&m, &Machine::unified(64 * gib));
        let v = fit_view(&r, false);
        assert_eq!(v.need_bytes, r.recommended.need_bytes);
        assert_eq!(v.n_ctx, r.recommended.n_ctx);
        assert!(
            v.need_bytes > m.weight_bytes,
            "weights plus the chat's memory"
        );
        assert!(!v.split);
        // Part of the model on the processor to fit.
        let r = dn_models::fit(&m, &Machine::discrete(32 * gib, 8 * gib));
        assert!(fit_view(&r, false).split);
    }

    #[test]
    fn moe_preset_sets_load_options_and_explains_itself() {
        let gib = dn_models::fit::GIB;
        let m = moe_30b();
        // 8 GB GPU + 32 GB RAM: some experts in RAM.
        let r = dn_models::fit(&m, &Machine::discrete(32 * gib, 8 * gib));
        let o = options_for(&r.recommended, m.n_layer);
        assert_eq!(
            o.moe_offload,
            MoeOffload::FirstLayers(r.recommended.placement.moe_cpu_layers)
        );
        assert_eq!(o.n_ctx, Some(r.recommended.n_ctx));
        assert_eq!(o.gpu_layers, None);
        assert!(fit_view(&r, false).reason.contains("regular memory"));
        // 2 GB GPU: every layer's experts in RAM.
        let r = dn_models::fit(&m, &Machine::discrete(32 * gib, 2 * gib));
        assert_eq!(
            options_for(&r.recommended, m.n_layer).moe_offload,
            MoeOffload::All
        );
        // All on the GPU: no placement to set, but the estimated context and KV type still are.
        let r = dn_models::fit(&m, &Machine::unified(64 * gib));
        assert_eq!(
            options_for(&r.recommended, m.n_layer),
            LoadOptions {
                n_ctx: Some(r.recommended.n_ctx),
                kv_cache: kv_quant(r.recommended.kv),
                ..LoadOptions::default()
            }
        );
        assert!(!fit_view(&r, false).reason.contains("regular memory"));
        // A model that won't fit isn't explained as a split.
        let r = dn_models::fit(&m, &Machine::unified(8 * gib));
        assert_eq!(r.status, FitStatus::MemoryBlocked);
        assert!(!fit_view(&r, false).reason.contains("To fit"));
    }

    #[test]
    fn a_catalogue_pin_sets_the_context_and_kv_cache_where_it_fits() {
        let gib = dn_models::fit::GIB;
        let dir = std::env::temp_dir().join(format!("dn-local-pin-{}", dn_core::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.gguf");
        // A model trained for 40k tokens, so a 32k pin is within it.
        let gguf = {
            use dn_models::gguf::write::{V, gguf};
            gguf(
                &[
                    ("general.architecture", V::Str("llama")),
                    ("llama.context_length", V::U32(40_960)),
                    ("tokenizer.chat_template", V::Str(TINY_TEMPLATE)),
                ],
                &[("a.weight", &[8], 0, 32)],
            )
        };
        std::fs::write(&path, gguf).unwrap();
        let pin = dn_models::LoadPin {
            n_ctx: 32768,
            kv: dn_models::fit::KvType::Q8_0,
            prompt_cache_mib: Some(1024),
        };
        // It fits: exactly the pinned context and KV type, not llama.cpp's default, and the
        // prompt cache at most the pinned 1 GiB (32 GB's default would be 2 GiB).
        let o = load_options(&path, &Machine::unified(32 * gib), Some(pin));
        assert_eq!((o.n_ctx, o.kv_cache), (Some(32768), KvCacheQuant::Q8_0));
        assert_eq!(o.prompt_cache.ram_bytes, gib);
        // It doesn't fit (a machine with almost no memory): the estimator decides, as
        // without a pin.
        let tiny = Machine::unified(1 << 20);
        let (with, without) = (
            load_options(&path, &tiny, Some(pin)),
            load_options(&path, &tiny, None),
        );
        assert_eq!(with.n_ctx, without.n_ctx);
        assert_eq!(with.kv_cache, without.kv_cache);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_gguf_loads_with_defaults() {
        let gib = dn_models::fit::GIB;
        assert_eq!(
            load_options(
                Path::new("/nonexistent.gguf"),
                &Machine::unified(16 * gib),
                None
            ),
            LoadOptions {
                prompt_cache: dn_inference::PromptCache::for_ram(16 * gib),
                ..LoadOptions::default()
            }
        );
    }

    #[test]
    fn an_embedding_model_loads_without_a_prompt_cache() {
        use dn_models::gguf::write::{V, gguf};
        let gib = dn_models::fit::GIB;
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-embed-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join("embed.gguf");
        let bytes = gguf(
            &[("general.architecture", V::Str("bert"))],
            &[("a.weight", &[8], 0, 32)],
        );
        std::fs::write(&path, bytes).unwrap();
        let o = load_options(&path, &Machine::unified(16 * gib), None);
        assert_eq!(o.prompt_cache, dn_inference::PromptCache::off());
        // A chat model keeps the default.
        let chat = dir.0.join("chat.gguf");
        std::fs::write(&chat, tiny_gguf()).unwrap();
        assert_eq!(
            load_options(&chat, &Machine::unified(16 * gib), None).prompt_cache,
            dn_inference::PromptCache::for_ram(16 * gib)
        );
    }

    #[test]
    fn gpu_detection_re_rates_the_catalogue_and_labels_cpu_mode() {
        use dn_models::compute::{Compute, CpuReason, Gpu, GpuKind, plan};
        let gib = dn_models::fit::GIB;
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-gpu-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let mut big = entry("big", 10 * gib, "aa");
        big.params_b = 14.0;
        let lm = LocalModels::new(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![big],
            },
            Machine::cpu_only(16 * gib),
        );
        assert_eq!(lm.compute(), None);
        let before = lm.rows()[0].fit.status;
        // A 24 GB graphics card: the same model now fits better.
        let gpu = Gpu {
            name: "NVIDIA GeForce RTX 4090".into(),
            backend: "Vulkan".into(),
            kind: GpuKind::Discrete,
            memory_total: 24 * gib,
        };
        let (m, c) = plan(Machine::cpu_only(16 * gib), &[gpu], true);
        lm.set_compute(m, c);
        assert_eq!(
            lm.machine().memory,
            dn_models::MemoryKind::Discrete { vram: 24 * gib }
        );
        assert_eq!(lm.rows()[0].fit.status, FitStatus::Ready);
        assert_ne!(before, FitStatus::Ready);
        // No GPU in a Vulkan build: a labelled processor mode.
        let (m, c) = plan(Machine::cpu_only(16 * gib), &[], true);
        lm.set_compute(m, c);
        assert_eq!(
            lm.compute(),
            Some(Compute::Cpu {
                reason: CpuReason::NoGpu
            })
        );
        assert!(lm.compute().unwrap().describe().contains("processor"));
    }

    #[test]
    fn licence_warnings() {
        for l in [
            "",
            "unknown",
            "other",
            "cc-by-nc-4.0",
            "CC-BY-NC-SA-4.0",
            "Non-Commercial",
        ] {
            assert!(license_needs_warning(l), "{l}");
        }
        for l in ["apache-2.0", "mit", "llama3.2", "gemma"] {
            assert!(!license_needs_warning(l), "{l}");
        }
    }

    #[test]
    fn errors_are_user_words() {
        let m = download_error_message(&DownloadError::DiskFull {
            need: 4_000_000_000,
            free: 1_000_000_000,
        });
        assert!(m.contains("4.0 GB") && m.contains("1.0 GB"));
        assert!(download_error_message(&DownloadError::Http("x".into())).contains("connection"));
    }

    #[test]
    fn the_builtin_catalogue_loads_with_rows() {
        let lm = LocalModels::new(
            std::env::temp_dir().join("dn-local-empty-dir-that-does-not-exist"),
            Catalog::builtin(),
            Machine::cpu_only(16 << 30),
        );
        let rows = lm.rows();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|r| r.state == DownloadState::NotDownloaded));
        assert!(
            rows.iter()
                .all(|r| r.card_url.starts_with("https://huggingface.co/"))
        );
    }

    // ---- review fixes: model unload, download races, fit, errors

    use dn_inference::{BackendCaps, ModelHandle, TokenStream};
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    /// Backend that counts loads and unloads.
    #[derive(Default)]
    struct Counting {
        loads: AtomicUsize,
        unloads: AtomicUsize,
    }

    impl InferenceBackend for Counting {
        fn name(&self) -> &'static str {
            "counting"
        }
        fn capabilities(&self) -> BackendCaps {
            BackendCaps::default()
        }
        async fn load(
            &self,
            spec: &ModelSpec,
            _: &LoadOptions,
        ) -> dn_inference::Result<ModelHandle> {
            let n = self.loads.fetch_add(1, Ordering::SeqCst) as u64;
            Ok(ModelHandle::new(n + 1, spec.model_id.clone()))
        }
        async fn chat(
            &self,
            h: &ModelHandle,
            _: dn_core::chat::ChatRequest,
        ) -> dn_inference::Result<TokenStream> {
            Err(dn_inference::InferenceError::UnknownHandle(h.id()))
        }
        async fn embed(
            &self,
            _: &ModelHandle,
            _: &[String],
        ) -> dn_inference::Result<Vec<Vec<f32>>> {
            Ok(vec![])
        }
        async fn unload(&self, _: ModelHandle) -> dn_inference::Result<()> {
            self.unloads.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    async fn settle() {
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_switched_model_unloads_once_its_last_reply_ends() {
        let backend = Arc::new(Counting::default());
        let first = LoadedModel::load(
            Arc::clone(&backend),
            &ModelSpec::gguf("a.gguf"),
            &LoadOptions::default(),
        )
        .await
        .unwrap();
        let app_ref: Arc<dyn ChatModel> = Arc::new(Resident::new(first));
        // A reply in flight holds its own reference.
        let in_flight = Arc::clone(&app_ref);
        // The user switches models: the app lets go of the old one.
        drop(app_ref);
        settle().await;
        assert_eq!(
            backend.unloads.load(Ordering::SeqCst),
            0,
            "still in use by the reply"
        );
        drop(in_flight);
        settle().await;
        assert_eq!(
            backend.unloads.load(Ordering::SeqCst),
            1,
            "unloaded when the reply ended"
        );

        // Switching back and forth never accumulates loaded copies.
        for _ in 0..3 {
            let m = LoadedModel::load(
                Arc::clone(&backend),
                &ModelSpec::gguf("b.gguf"),
                &LoadOptions::default(),
            )
            .await
            .unwrap();
            drop(Arc::new(Resident::new(m)));
        }
        settle().await;
        assert_eq!(
            backend.loads.load(Ordering::SeqCst),
            backend.unloads.load(Ordering::SeqCst),
            "every load is matched by an unload"
        );
    }

    // Deterministic interleavings: each test fails if its fix is removed.

    type Behaviour = Arc<
        dyn Fn(
                u64,
                CatalogEntry,
                PathBuf,
                ProgressFn,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<PathBuf, DownloadError>> + Send>,
            > + Send
            + Sync,
    >;

    /// A fetch whose n-th call (1-based) behaves as `behaviour` says.
    fn scripted(behaviour: Behaviour) -> FetchFn {
        let calls = Arc::new(AtomicU64::new(0));
        Arc::new(move |e, dir, progress| {
            let n = calls.fetch_add(1, Ordering::SeqCst) + 1;
            behaviour(n, e, dir, progress)
        })
    }

    fn racing(fetch: FetchFn) -> (Dir, Arc<LocalModels>) {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-race-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let catalog = Catalog {
            version: 1,
            models: vec![entry("m", 1_000, "aa")],
        };
        let lm = Arc::new(LocalModels::with_fetch(
            dir.0.clone(),
            catalog,
            Machine::cpu_only(16 << 30),
            fetch,
        ));
        (dir, lm)
    }

    fn state_of(lm: &LocalModels) -> DownloadState {
        lm.rows()[0].state.clone()
    }

    /// How many 5 ms polls a wait gets: 20 s, so a busy machine doesn't fail a test that a
    /// quiet one passes in a few milliseconds.
    const POLLS: u32 = 4000;

    async fn until(mut f: impl FnMut() -> bool) {
        for _ in 0..POLLS {
            if f() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("condition not reached");
    }

    /// Fails without the generation check in `set_if_current`.
    #[tokio::test(flavor = "multi_thread")]
    async fn progress_delivered_after_pause_never_overwrites_paused() {
        let release = Arc::new(tokio::sync::Notify::new());
        let r = Arc::clone(&release);
        let (_d, lm) = racing(scripted(Arc::new(move |_, e, _, mut progress| {
            let r = Arc::clone(&r);
            Box::pin(async move {
                // The callback outlives the (aborted) transfer and fires only after the pause.
                tokio::spawn(async move {
                    r.notified().await;
                    progress(e.size / 2, e.size);
                });
                std::future::pending().await
            })
        })));
        lm.download("m").unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        lm.pause("m");
        assert!(matches!(state_of(&lm), DownloadState::Paused { .. }));
        release.notify_one();
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        assert!(
            matches!(state_of(&lm), DownloadState::Paused { .. }),
            "{:?}",
            state_of(&lm)
        );
    }

    /// File lock like dn_models::download's; dropping it takes a while (as releasing a real
    /// lock and closing a file can), so a resume that doesn't wait sees it still held.
    struct SlowLock(Arc<AtomicBool>);
    impl Drop for SlowLock {
        fn drop(&mut self) {
            std::thread::sleep(std::time::Duration::from_millis(200));
            self.0.store(false, Ordering::SeqCst);
        }
    }

    /// Fails without the per-model lock wait.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_resume_right_after_pause_waits_for_the_file_lock() {
        let held = Arc::new(AtomicBool::new(false));
        let busy = Arc::new(AtomicBool::new(false));
        let (h, b) = (Arc::clone(&held), Arc::clone(&busy));
        let (_d, lm) = racing(scripted(Arc::new(move |n, e, dir, mut progress| {
            let (held, busy) = (Arc::clone(&h), Arc::clone(&b));
            Box::pin(async move {
                if held.swap(true, Ordering::SeqCst) {
                    busy.store(true, Ordering::SeqCst);
                    return Err(DownloadError::Busy(dir.join(&e.file)));
                }
                let _lock = SlowLock(held);
                if n == 1 {
                    std::future::pending::<()>().await;
                }
                progress(e.size, e.size);
                Ok(dir.join(&e.file))
            })
        })));
        lm.download("m").unwrap();
        // The first run holds the file lock once it has started; pausing before that would
        // leave nothing to wait for (and the resume would be the script's first call).
        until(|| held.load(Ordering::SeqCst)).await;
        lm.pause("m");
        lm.download("m").unwrap();
        until(|| {
            state_of(&lm) == DownloadState::Ready
                || matches!(state_of(&lm), DownloadState::Failed { .. })
        })
        .await;
        assert!(
            !busy.load(Ordering::SeqCst),
            "resume hit the old run's file lock"
        );
        assert_eq!(state_of(&lm), DownloadState::Ready);
    }

    /// The search model's row says it is built in and is never marked Recommended (#1667).
    #[test]
    fn the_search_model_row_is_built_in_and_not_recommended() {
        let dir = std::env::temp_dir().join(format!("dn-local-builtin-{}", dn_core::Id::new()));
        let lm = LocalModels::new(dir.clone(), Catalog::builtin(), Machine::cpu_only(64 << 30));
        let rows = lm.rows();
        let search = rows
            .iter()
            .find(|r| r.id == crate::knowledge::DEFAULT_EMBED_MODEL)
            .unwrap();
        assert!(search.built_in && !search.recommended);
        assert!(rows.iter().filter(|r| r.built_in).count() == 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The app embeds the search model's backlog from this hook (#1667): it runs once a
    /// download has finished and the model is ready, whoever started the download.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ready_hook_runs_when_a_download_finishes() {
        let (_d, lm) = racing(scripted(Arc::new(|_, e, dir, mut progress| {
            Box::pin(async move {
                progress(e.size, e.size);
                Ok(dir.join(&e.file))
            })
        })));
        let ready = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = Arc::clone(&ready);
        lm.on_ready(Arc::new(move |id| lock(&seen).push(id.to_owned())));
        lm.download("m").unwrap();
        until(|| state_of(&lm) == DownloadState::Ready).await;
        until(|| !lock(&ready).is_empty()).await;
        assert_eq!(*lock(&ready), vec!["m".to_owned()]);
    }

    /// Fails without the generation check when a finishing run removes its task.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_paused_run_that_finishes_late_leaves_the_new_run_registered() {
        let at_end = Arc::new(AtomicBool::new(false));
        let gate = Arc::new(std::sync::Barrier::new(2));
        let (a, g) = (Arc::clone(&at_end), Arc::clone(&gate));
        let (_d, lm) = racing(scripted(Arc::new(move |n, e, dir, _progress| {
            let (at_end, gate) = (Arc::clone(&a), Arc::clone(&g));
            Box::pin(async move {
                if n == 1 {
                    // Finish synchronously (no await), so an abort can't stop it.
                    at_end.store(true, Ordering::SeqCst);
                    gate.wait();
                    return Ok(dir.join(&e.file));
                }
                std::future::pending().await
            })
        })));
        lm.download("m").unwrap();
        until(|| at_end.load(Ordering::SeqCst)).await;
        lm.pause("m");
        lm.download("m").unwrap();
        let second = lock(&lm.tasks)
            .get("m")
            .map(|t| t.generation)
            .expect("new run");
        let g = Arc::clone(&gate);
        tokio::task::spawn_blocking(move || g.wait()).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(
            lock(&lm.tasks).get("m").map(|t| t.generation),
            Some(second),
            "the old run removed the new run's task"
        );
        lm.pause("m");
    }

    /// Records what the backend did, in order.
    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);

    impl InferenceBackend for Recorder {
        fn name(&self) -> &'static str {
            "recorder"
        }
        fn capabilities(&self) -> BackendCaps {
            BackendCaps::default()
        }
        async fn load(
            &self,
            spec: &ModelSpec,
            _: &LoadOptions,
        ) -> dn_inference::Result<ModelHandle> {
            let mut v = lock(&self.0);
            v.push(format!("load {}", spec.model_id));
            Ok(ModelHandle::new(v.len() as u64, spec.model_id.clone()))
        }
        async fn chat(
            &self,
            h: &ModelHandle,
            _: dn_core::chat::ChatRequest,
        ) -> dn_inference::Result<TokenStream> {
            Err(dn_inference::InferenceError::UnknownHandle(h.id()))
        }
        async fn embed(
            &self,
            _: &ModelHandle,
            _: &[String],
        ) -> dn_inference::Result<Vec<Vec<f32>>> {
            Ok(vec![])
        }
        async fn unload(&self, h: ModelHandle) -> dn_inference::Result<()> {
            lock(&self.0).push(format!("unload {}", h.model_id));
            Ok(())
        }
    }

    /// The smallest model file that passes the model check (#421): a valid GGUF header and
    /// one 32-byte tensor.
    /// The chat template of [`tiny_gguf`], known to the test catalogue ([`entry`]).
    const TINY_TEMPLATE: &str = "{{ messages[0].content }}";

    fn tiny_gguf() -> Vec<u8> {
        use dn_models::gguf::write::{V, gguf};
        gguf(
            &[
                ("general.architecture", V::Str("llama")),
                ("tokenizer.chat_template", V::Str(TINY_TEMPLATE)),
            ],
            &[("a.weight", &[8], 0, 32)],
        )
    }

    fn two_ready_models() -> (Dir, Arc<Recorder>, LocalModels<Recorder>) {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-switch-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        for id in ["a", "b"] {
            std::fs::write(dir.0.join(format!("{id}.gguf")), tiny_gguf()).unwrap();
            std::fs::write(dir.0.join(format!("{id}.gguf.sha256")), "aa").unwrap();
        }
        let n = tiny_gguf().len() as u64;
        let rec = Arc::new(Recorder::default());
        let lm = LocalModels::with_parts(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![entry("a", n, "aa"), entry("b", n, "aa")],
            },
            Machine::cpu_only(16 << 30),
            pull_fetch(),
            Arc::clone(&rec),
        );
        (dir, rec, lm)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remove_deletes_only_what_almend_wrote_and_unloads_the_model() {
        let (d, rec, mut lm) = two_ready_models();
        lm.set_owns_dir(true);
        std::fs::write(d.0.join("a.gguf.chat_template.jinja"), "{{ x }}").unwrap();
        std::fs::write(d.0.join("unrelated.txt"), "keep").unwrap();
        drop(lm.chat_model("a").await.unwrap());
        assert_eq!(lm.rows()[0].remove_blocked, None);
        lm.remove("a").await.unwrap();
        settle().await;
        assert!(
            lock(&rec.0).iter().any(|l| l == "unload a"),
            "{:?}",
            lock(&rec.0)
        );
        for gone in ["a.gguf", "a.gguf.sha256", "a.gguf.chat_template.jinja"] {
            assert!(!d.0.join(gone).exists(), "{gone} still there");
        }
        assert!(d.0.join("b.gguf").exists() && d.0.join("unrelated.txt").exists());
        let row = lm.rows().into_iter().find(|r| r.id == "a").unwrap();
        assert_eq!(row.state, DownloadState::NotDownloaded);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remove_refuses_a_folder_the_user_chose_and_a_model_that_is_answering() {
        // A user-chosen folder ($DN_MODELS_DIR): nothing is deleted.
        let (d, _rec, lm) = two_ready_models();
        let reason = lm.rows()[0].remove_blocked.clone().expect("blocked");
        assert!(reason.contains("folder you chose"), "{reason}");
        let err = lm.remove("a").await.unwrap_err();
        assert!(
            matches!(err, CoreError::ModelUnavailable { ref user_message, .. } if *user_message == reason)
        );
        assert!(d.0.join("a.gguf").exists());

        // A reply still uses the model: refused, the model stays loaded and on disk.
        let (d, rec, mut lm) = two_ready_models();
        lm.set_owns_dir(true);
        let in_reply = lm.chat_model("a").await.unwrap();
        let err = lm.remove("a").await.unwrap_err();
        assert!(
            matches!(err, CoreError::ModelUnavailable { ref user_message, .. } if user_message.contains("is answering"))
        );
        assert!(d.0.join("a.gguf").exists());
        assert!(!lock(&rec.0).iter().any(|l| l == "unload a"));
        drop(in_reply);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hugging_face_cache_model_is_never_removed() {
        let (d, _rec, mut lm) = two_ready_models();
        lm.set_owns_dir(true);
        let cached = d.0.join("cache-model.gguf");
        std::fs::write(&cached, b"12345").unwrap();
        lm.set_externals(vec![External {
            entry: external_entry(
                "hfcache/o/n/m".into(),
                "o/n",
                "c".repeat(40).as_str(),
                5,
                String::new(),
                "",
            ),
            path: cached.clone(),
            origin: ModelOrigin::HfCache,
            card_url: String::new(),
            sha256: None,
        }]);
        let row = lm
            .rows()
            .into_iter()
            .find(|r| r.id == "hfcache/o/n/m")
            .unwrap();
        assert!(row.remove_blocked.unwrap().contains("Hugging Face cache"));
        assert!(lm.remove("hfcache/o/n/m").await.is_err());
        assert!(cached.exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn removing_a_hub_download_deletes_its_parts_and_manifest() {
        let (d, _rec, mut lm) = two_ready_models();
        lm.set_owns_dir(true);
        let p = fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", b"1234567");
        lm.refresh_externals();
        let id = "hf/org/Tiny-GGUF/Tiny-Q4_K_M";
        assert!(lm.rows().iter().any(|r| r.id == id));
        lm.remove(id).await.unwrap();
        assert!(!p.exists());
        assert!(!dn_models::hub::SourceManifest::path_for(&p).exists());
        assert!(!suffixed(&p, ".sha256").exists());
        // The emptied repo folder goes too; the row is gone.
        assert!(!p.parent().unwrap().exists());
        assert!(lm.rows().iter().all(|r| r.id != id));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_checked_tool_probe_settles_unknown_and_goes_with_the_model() {
        let lm = LocalModels::new(
            std::env::temp_dir().join(format!("dn-local-probe-{}", dn_core::Id::new())),
            Catalog::builtin(),
            Machine::cpu_only(16 << 30),
        );
        let traits = |id: &str| {
            lm.rows()
                .into_iter()
                .find(|r| r.id == id)
                .and_then(|r| r.traits)
                .unwrap()
        };
        assert_eq!(traits("phi-4-mini-instruct-q4_k_m").label, "Chat");
        lock(&lm.probes)
            .set("phi-4-mini-instruct-q4_k_m", true)
            .unwrap();
        let t = traits("phi-4-mini-instruct-q4_k_m");
        assert_eq!(t.label, "Chat · Tools");
        assert_eq!(t.traits.source, dn_models::kind::TraitsSource::Checked);
        // A model the template already marks as tool-capable isn't changed by a stored result.
        lock(&lm.probes).set("qwen3-8b-q4_k_m", false).unwrap();
        assert_eq!(traits("qwen3-8b-q4_k_m").label, "Chat · Tools");
        // Only chat models are checked; nothing is sent for an embedding model.
        let err = lm
            .check_tools("nomic-embed-text-v1.5-q4_k_m")
            .await
            .unwrap_err();
        assert!(
            matches!(err, CoreError::ModelUnavailable { ref user_message, .. } if user_message.contains("isn't a chat model"))
        );
    }

    /// A model nothing uses isn't offered any more (#1966), but someone who already downloaded
    /// it still sees it, can use it as before, and can remove it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_model_that_is_no_longer_offered_stays_for_someone_who_has_it() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-not-offered-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let catalog = Catalog::builtin();
        let (had, never) = (NOT_OFFERED[0], NOT_OFFERED[1]);
        assert!(
            NOT_OFFERED.iter().all(|id| catalog.get(id).is_some()),
            "listed ids exist"
        );
        let e = catalog.get(had).unwrap();
        let f = std::fs::File::create(dir.0.join(&e.file)).unwrap();
        f.set_len(e.size).unwrap();
        std::fs::write(dir.0.join(format!("{}.sha256", e.file)), &e.sha256).unwrap();
        let mut lm = LocalModels::new(dir.0.clone(), catalog, Machine::cpu_only(16 << 30));
        lm.set_owns_dir(true);
        let lm = Arc::new(lm);
        let ids = |lm: &LocalModels| lm.rows().into_iter().map(|r| r.id).collect::<Vec<_>>();
        assert!(
            ids(&lm).iter().any(|i| i == had),
            "downloaded: still listed"
        );
        assert!(lm.is_ready(had));
        assert!(
            !ids(&lm).iter().any(|i| i == never),
            "not downloaded: not offered"
        );
        assert!(
            lm.download(never)
                .unwrap_err()
                .contains("no longer offered")
        );
        // It can be removed, which deletes the file and drops the row.
        let token = lm.begin_remove(had).unwrap();
        lm.finish_remove(had, token).await.unwrap().unwrap();
        assert!(!dir.0.join(&lm.catalog.get(had).unwrap().file).exists());
        assert!(!ids(&lm).iter().any(|i| i == had));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_download_deletes_the_partial_file() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-cancel-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("half.gguf.part"), b"12").unwrap();
        let lm = LocalModels::new(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![entry("half", 5, "aa")],
            },
            Machine::cpu_only(16 << 30),
        );
        assert!(matches!(
            lm.rows()[0].state,
            DownloadState::Paused { done: 2, .. }
        ));
        lm.cancel_download("half").await.unwrap();
        assert!(!dir.0.join("half.gguf.part").exists());
        assert_eq!(lm.rows()[0].state, DownloadState::NotDownloaded);
    }

    /// A downloaded catalogue model in a folder Almend owns, for the Remove tests (#176).
    fn owned_with_ready(tag: &str) -> (Dir, LocalModels) {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-{tag}-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(dir.0.join("m.gguf"), b"12345").unwrap();
        std::fs::write(dir.0.join("m.gguf.sha256"), "aa\n").unwrap();
        let mut lm = LocalModels::new(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![entry("m", 5, "aa")],
            },
            Machine::cpu_only(16 << 30),
        );
        lm.set_owns_dir(true);
        assert!(lm.is_ready("m"));
        (dir, lm)
    }

    /// A model on the list of blocked models can't be used or downloaded, but stays listed
    /// and can be removed (#1248).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_blocked_model_is_not_offered_but_can_be_removed() {
        let (dir, lm) = owned_with_ready("blocked");
        let repo = lm.find("m").unwrap().repo;
        let list = dn_models::denylist::parse(
            format!(
                r#"{{"format":1,"serial":1,"issued":"2026-12-20","entries":[{{"repo":"{repo}","reason":"Known bad.","listed":"2026-12-01"}}]}}"#
            )
            .as_bytes(),
        )
        .unwrap();
        lm.set_denylist(crate::denylist::Status::Active(list));
        assert!(!lm.is_ready("m"), "never loaded");
        assert!(lm.ready().is_empty(), "never offered");
        assert!(
            lm.refuse_repo(&repo)
                .is_err_and(|e| e.contains("Known bad"))
        );
        assert!(lm.refuse_repo("other/repo").is_ok());
        let lm = Arc::new(lm);
        assert!(lm.download("m").is_err_and(|e| e.contains("Known bad")));
        let row = &lm.rows()[0];
        assert_eq!(row.blocked.as_ref().unwrap().reason, "Known bad.");
        assert!(row.remove_blocked.is_none(), "still removable");
        let token = lm.begin_remove("m").unwrap();
        lm.finish_remove("m", token).await;
        assert!(!dir.0.join("m.gguf").exists());
    }

    /// Remove, then Undo within the window: nothing is deleted and the model is offered again.
    #[tokio::test(flavor = "multi_thread")]
    async fn remove_with_undo_keeps_the_file() {
        let (dir, lm) = owned_with_ready("undo");
        let token = lm.begin_remove("m").unwrap();
        assert!(lm.rows()[0].removing);
        assert!(!lm.is_ready("m"), "not offered or loaded while removing");
        assert!(lm.ready().is_empty());
        assert!(lm.undo_remove("m"));
        assert!(!lm.rows()[0].removing);
        assert!(lm.is_ready("m"));
        // The end of the window finds nothing to do.
        assert!(lm.finish_remove("m", token).await.is_none());
        assert!(dir.0.join("m.gguf").exists());
        assert!(!lm.undo_remove("m"), "a second Undo has nothing to undo");
    }

    /// Remove and let the window end: the files are deleted and the row is "not downloaded".
    #[tokio::test(flavor = "multi_thread")]
    async fn remove_after_the_undo_window_deletes_the_file() {
        let (dir, lm) = owned_with_ready("expire");
        let token = lm.begin_remove("m").unwrap();
        assert!(
            dir.0.join("m.gguf").exists(),
            "nothing deleted before the window ends"
        );
        lm.finish_remove("m", token).await.unwrap().unwrap();
        assert!(!dir.0.join("m.gguf").exists());
        assert!(!dir.0.join("m.gguf.sha256").exists());
        let row = &lm.rows()[0];
        assert_eq!(row.state, DownloadState::NotDownloaded);
        assert!(!row.removing);
        assert!(!lm.undo_remove("m"), "too late for Undo");
    }

    /// While a model is being removed, a new download of it waits: the end of the undo window
    /// would delete the fresh file. Cancel leaves it to the removal.
    #[tokio::test(flavor = "multi_thread")]
    async fn no_download_or_cancel_while_a_model_is_being_removed() {
        let (dir, lm) = owned_with_ready("redownload");
        let lm = Arc::new(lm);
        let token = lm.begin_remove("m").unwrap();
        let err = lm.download("m").unwrap_err();
        assert!(err.contains("is being removed"), "{err}");
        lm.cancel_download("m").await.unwrap();
        assert!(lm.rows()[0].removing);
        assert_eq!(lm.rows()[0].state, DownloadState::Ready);
        lm.finish_remove("m", token).await.unwrap().unwrap();
        assert!(!dir.0.join("m.gguf").exists());
    }

    /// Remove, Undo, Remove again: the first removal's timer never finishes the second early.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_old_undo_window_never_ends_a_later_removal() {
        let (dir, lm) = owned_with_ready("again");
        let first = lm.begin_remove("m").unwrap();
        assert!(lm.undo_remove("m"));
        let second = lm.begin_remove("m").unwrap();
        assert!(lm.finish_remove("m", first).await.is_none());
        assert!(dir.0.join("m.gguf").exists());
        assert!(lm.rows()[0].removing);
        lm.finish_remove("m", second).await.unwrap().unwrap();
        assert!(!dir.0.join("m.gguf").exists());
    }

    /// Remove is refused, with nothing marked, for a folder the user chose and for a model
    /// that isn't downloaded.
    #[tokio::test(flavor = "multi_thread")]
    async fn remove_is_refused_before_anything_changes() {
        let (dir, mut lm) = owned_with_ready("refused");
        lm.set_owns_dir(false);
        let err = lm.begin_remove("m").unwrap_err();
        assert!(format!("{err:?}").contains("folder you chose"), "{err:?}");
        assert!(!lm.rows()[0].removing);
        assert!(lm.is_ready("m"));
        lm.set_owns_dir(true);
        lm.finish_remove("m", lm.begin_remove("m").unwrap())
            .await
            .unwrap()
            .unwrap();
        let err = lm.begin_remove("m").unwrap_err();
        assert!(format!("{err:?}").contains("isn't downloaded"), "{err:?}");
        drop(dir);
    }

    /// Cancel while the download is running: the transfer stops, the partial file goes and
    /// the row is back to "not downloaded".
    #[tokio::test(flavor = "multi_thread")]
    async fn cancel_mid_download_stops_it_and_deletes_the_partial_file() {
        let (d, lm) = racing(scripted(Arc::new(|_, e, dir, mut progress| {
            Box::pin(async move {
                std::fs::write(dir.join(format!("{}.part", e.file)), b"12").unwrap();
                progress(2, e.size);
                std::future::pending().await
            })
        })));
        lm.download("m").unwrap();
        until(|| matches!(state_of(&lm), DownloadState::Downloading { .. })).await;
        until(|| d.0.join("m.gguf.part").exists()).await;
        lm.cancel_download("m").await.unwrap();
        assert!(!d.0.join("m.gguf.part").exists());
        assert_eq!(state_of(&lm), DownloadState::NotDownloaded);
        // A late progress report from the stopped transfer changes nothing.
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert_eq!(state_of(&lm), DownloadState::NotDownloaded);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_embedding_model_has_its_own_slot_and_never_unloads_the_chat_model() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-embed-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        for id in ["a", "e", "f", "g"] {
            std::fs::write(dir.0.join(format!("{id}.gguf")), tiny_gguf()).unwrap();
            std::fs::write(dir.0.join(format!("{id}.gguf.sha256")), "aa").unwrap();
        }
        let n = tiny_gguf().len() as u64;
        let embedding = |id: &str| {
            let mut x = entry(id, n, "aa");
            x.capabilities = vec![Capability::Embedding];
            x
        };
        let rec = Arc::new(Recorder::default());
        let lm = LocalModels::with_parts(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![
                    entry("a", n, "aa"),
                    embedding("e"),
                    embedding("f"),
                    embedding("g"),
                ],
            },
            Machine::cpu_only(16 << 30),
            pull_fetch(),
            Arc::clone(&rec),
        );
        let chat = lm.chat_model("a").await.unwrap();
        let (emb, sha) = lm.embedding_model("e").await.unwrap();
        // The catalogue's hash, which the download's marker vouches for (not a re-read).
        assert_eq!(sha.as_deref(), Some("aa"));
        // Loaded once, then reused; the chat model stays loaded.
        let (again, sha_again) = lm.embedding_model("e").await.unwrap();
        assert!(Arc::ptr_eq(&emb, &again));
        assert_eq!(sha, sha_again);
        assert_eq!(*lock(&rec.0), ["load a", "load e"]);
        // Switching embedding models unloads the idle old one, still not the chat model.
        drop((emb, again));
        drop(lm.embedding_model("f").await.unwrap());
        assert_eq!(*lock(&rec.0), ["load a", "load e", "unload e", "load f"]);
        // A file whose marker no longer matches the catalogue's hash isn't loaded.
        std::fs::write(dir.0.join("g.gguf.sha256"), "bb").unwrap();
        let Err(err) = lm.embedding_model("g").await else {
            panic!("a file that doesn't match its checksum loaded");
        };
        assert!(format!("{err:?}").contains("checksum"), "{err:?}");
        assert!(!lock(&rec.0).iter().any(|l| l == "load g"));
        // A chat model isn't an embedding model (and the other way round).
        let Err(err) = lm.embedding_model("a").await else {
            panic!("a chat model loaded as an embedding model");
        };
        assert!(
            format!("{err:?}").contains("isn't an embedding model"),
            "{err:?}"
        );
        assert!(lm.chat_model("e").await.is_err());
        drop(chat);
    }

    /// #1082: at exit every loaded model is unloaded, the chat model and the embedding model,
    /// even one a reply still holds (it goes when that reply lets go).
    #[tokio::test(flavor = "multi_thread")]
    async fn unload_all_frees_the_chat_and_embedding_models_and_one_still_in_use_when_it_ends() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-exit-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        for id in ["a", "e"] {
            std::fs::write(dir.0.join(format!("{id}.gguf")), tiny_gguf()).unwrap();
            std::fs::write(dir.0.join(format!("{id}.gguf.sha256")), "aa").unwrap();
        }
        let n = tiny_gguf().len() as u64;
        let mut e = entry("e", n, "aa");
        e.capabilities = vec![Capability::Embedding];
        let rec = Arc::new(Recorder::default());
        let lm = LocalModels::with_parts(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![entry("a", n, "aa"), e],
            },
            Machine::cpu_only(16 << 30),
            pull_fetch(),
            Arc::clone(&rec),
        );
        let chat = lm.chat_model("a").await.unwrap();
        drop(lm.embedding_model("e").await.unwrap());
        lm.unload_all().await;
        assert_eq!(*lock(&rec.0), ["load a", "load e", "unload e"]);
        drop(chat);
        for _ in 0..POLLS {
            if lock(&rec.0).len() == 4 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(
            *lock(&rec.0),
            ["load a", "load e", "unload e", "unload a"],
            "the chat model went when its reply ended"
        );
        // Nothing is left to free a second time.
        lm.unload_all().await;
        assert_eq!(lock(&rec.0).len(), 4);
    }

    /// #1082: an embedding run (a project index, an add-on) that still holds the model at exit
    /// doesn't leak it: it is freed when the run lets go. After `close`, nothing loads again.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_embedding_model_in_use_at_exit_is_freed_when_its_run_ends_and_nothing_reloads() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-exit2-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        for id in ["a", "e"] {
            std::fs::write(dir.0.join(format!("{id}.gguf")), tiny_gguf()).unwrap();
            std::fs::write(dir.0.join(format!("{id}.gguf.sha256")), "aa").unwrap();
        }
        let n = tiny_gguf().len() as u64;
        let mut e = entry("e", n, "aa");
        e.capabilities = vec![Capability::Embedding];
        let rec = Arc::new(Recorder::default());
        let lm = LocalModels::with_parts(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![entry("a", n, "aa"), e],
            },
            Machine::cpu_only(16 << 30),
            pull_fetch(),
            Arc::clone(&rec),
        );
        let (running, _) = lm.embedding_model("e").await.unwrap();
        lm.close().await;
        assert_eq!(*lock(&rec.0), ["load e"], "still held by the run");
        drop(running);
        for _ in 0..POLLS {
            if lock(&rec.0).len() == 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(*lock(&rec.0), ["load e", "unload e"]);
        // Closed: neither slot loads a model again.
        let closed = |r: Result<_, CoreError>| match r.map(drop) {
            Err(CoreError::ModelUnavailable {
                developer_message, ..
            }) => developer_message == "local models are closed for exit",
            _ => false,
        };
        assert!(closed(lm.chat_model("a").await.map(drop)));
        assert!(closed(lm.embedding_model("e").await.map(drop)));
        assert_eq!(lock(&rec.0).len(), 2, "nothing was loaded after close");
    }

    /// A backend whose weight read takes a while, so a load can be stopped half way.
    struct Slow(Recorder, std::time::Duration);

    impl InferenceBackend for Slow {
        fn name(&self) -> &'static str {
            "slow"
        }
        fn capabilities(&self) -> BackendCaps {
            BackendCaps::default()
        }
        async fn load(
            &self,
            spec: &ModelSpec,
            opts: &LoadOptions,
        ) -> dn_inference::Result<ModelHandle> {
            tokio::time::sleep(self.1).await;
            self.0.load(spec, opts).await
        }
        async fn chat(
            &self,
            h: &ModelHandle,
            r: dn_core::chat::ChatRequest,
        ) -> dn_inference::Result<TokenStream> {
            self.0.chat(h, r).await
        }
        async fn embed(
            &self,
            h: &ModelHandle,
            t: &[String],
        ) -> dn_inference::Result<Vec<Vec<f32>>> {
            self.0.embed(h, t).await
        }
        async fn unload(&self, h: ModelHandle) -> dn_inference::Result<()> {
            self.0.unload(h).await
        }
    }

    fn slow_models(ms: u64) -> (Dir, Arc<Slow>, Arc<LocalModels<Slow>>) {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-slow-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        for id in ["a", "b"] {
            std::fs::write(dir.0.join(format!("{id}.gguf")), tiny_gguf()).unwrap();
            std::fs::write(dir.0.join(format!("{id}.gguf.sha256")), "aa").unwrap();
        }
        let n = tiny_gguf().len() as u64;
        let backend = Arc::new(Slow(
            Recorder::default(),
            std::time::Duration::from_millis(ms),
        ));
        let lm = LocalModels::with_parts(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![entry("a", n, "aa"), entry("b", n, "aa")],
            },
            Machine::cpu_only(16 << 30),
            pull_fetch(),
            Arc::clone(&backend),
        );
        (dir, backend, Arc::new(lm))
    }

    fn events(b: &Slow) -> Vec<String> {
        lock(&(b.0).0).clone()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_load_stopped_half_way_is_unloaded_when_it_finishes_and_the_next_model_loads() {
        let (_d, backend, lm) = slow_models(300);
        let abandoned = Arc::new(AtomicBool::new(false));
        let load = {
            let (lm, abandoned) = (Arc::clone(&lm), Arc::clone(&abandoned));
            tokio::spawn(async move { lm.chat_model_unless("a", &abandoned).await.map(drop) })
        };
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        abandoned.store(true, Ordering::SeqCst);
        assert!(
            load.await.unwrap().is_err(),
            "a stopped load gives nothing back"
        );
        assert_eq!(
            events(&backend),
            ["load a", "unload a"],
            "its weights are freed"
        );
        // Another chat's model is not stuck behind it, and nothing stays resident for "a".
        drop(lm.chat_model("b").await.unwrap());
        assert_eq!(events(&backend), ["load a", "unload a", "load b"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_stopped_turn_queued_behind_a_load_never_starts_its_own() {
        let (_d, backend, lm) = slow_models(300);
        let first = {
            let lm = Arc::clone(&lm);
            tokio::spawn(async move { lm.chat_model("a").await.map(drop) })
        };
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let stopped = AtomicBool::new(true);
        assert!(lm.chat_model_unless("b", &stopped).await.is_err());
        first.await.unwrap().unwrap();
        assert_eq!(events(&backend), ["load a"], "b was never read");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_load_that_finishes_after_the_app_began_closing_is_unloaded() {
        let (_d, backend, lm) = slow_models(300);
        let load = {
            let lm = Arc::clone(&lm);
            tokio::spawn(async move { lm.chat_model("a").await.map(drop) })
        };
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        lm.closed.store(true, Ordering::SeqCst);
        assert!(load.await.unwrap().is_err());
        assert_eq!(events(&backend), ["load a", "unload a"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn switching_from_an_idle_model_unloads_it_before_loading_the_next() {
        let (_d, rec, lm) = two_ready_models();
        drop(lm.chat_model("a").await.unwrap());
        drop(lm.chat_model("b").await.unwrap());
        assert_eq!(*lock(&rec.0), ["load a", "unload a", "load b"]);
    }

    // ---- #1694: what is loaded, and unloading it

    #[tokio::test(flavor = "multi_thread")]
    async fn the_loaded_chat_model_is_listed_and_in_use_while_a_reply_holds_it() {
        let (_d, _rec, lm) = two_ready_models();
        assert!(lm.loaded_chat_models().await.is_empty());
        let held = lm.chat_model("a").await.unwrap();
        let list = lm.loaded_chat_models().await;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "a");
        assert!(list[0].in_use);
        assert!(list[0].last_used_unix_ms > 0);
        drop(held);
        // A reply stamps the time when it ends.
        let before = lm.loaded_chat_models().await[0].last_used_unix_ms;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let m = lm.chat_model("a").await.unwrap();
        let req: dn_core::chat::ChatRequest = serde_json::from_value(serde_json::json!({
            "model": "local:a", "messages": [], "caller": "test"
        }))
        .unwrap();
        drop(m.chat(req));
        assert!(lm.loaded_chat_models().await[0].last_used_unix_ms > before);
        drop(m);
        assert!(!lm.loaded_chat_models().await[0].in_use);
        drop(lm.chat_model("b").await.unwrap());
        let list = lm.loaded_chat_models().await;
        assert_eq!(
            list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["b"]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unloading_frees_an_idle_model_and_refuses_a_busy_or_absent_one() {
        let (_d, rec, lm) = two_ready_models();
        assert_eq!(lm.unload_chat("a").await, Err(UnloadError::NotLoaded));
        let held = lm.chat_model("a").await.unwrap();
        let busy = lm.unload_chat("a").await.unwrap_err();
        assert!(matches!(busy, UnloadError::Busy { .. }), "{busy:?}");
        assert!(busy.to_string().contains("answering"), "{busy}");
        assert_eq!(lm.unload_chat("b").await, Err(UnloadError::NotLoaded));
        assert_eq!(*lock(&rec.0), ["load a"]);
        drop(held);
        lm.unload_chat("a").await.unwrap();
        assert_eq!(*lock(&rec.0), ["load a", "unload a"]);
        assert!(lm.loaded_chat_models().await.is_empty());
        // A second unload finds nothing.
        assert_eq!(lm.unload_chat("a").await, Err(UnloadError::NotLoaded));
        // The next message loads it again, as for a first use.
        drop(lm.chat_model("a").await.unwrap());
        assert_eq!(*lock(&rec.0), ["load a", "unload a", "load a"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unloading_while_a_model_loads_says_so_and_changes_nothing() {
        let (_d, rec, lm) = two_ready_models();
        drop(lm.chat_model("a").await.unwrap());
        let holding_the_slot = lm.loaded.lock().await;
        let e = lm.unload_chat("a").await.unwrap_err();
        assert_eq!(e, UnloadError::Loading);
        assert!(e.to_string().contains("loading or unloading"), "{e}");
        drop(holding_the_slot);
        assert_eq!(*lock(&rec.0), ["load a"]);
    }

    // ---- #448: tests never reach the person's real models folder

    #[test]
    #[should_panic(expected = "a test opened the real models folder")]
    fn opening_the_real_models_folder_is_refused_in_tests() {
        let _ = <LocalModels>::open();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn deleting_the_real_models_folder_is_refused_in_tests() {
        // Built by hand on the real path: it only reads the folder (scan), never writes.
        let lm = <LocalModels>::new(
            dn_models::download::default_models_dir(),
            Catalog::builtin(),
            dn_models::detect_machine(),
        );
        let e = lm.delete_all().await.unwrap_err();
        assert!(e.to_string().contains("real models folder"), "{e}");
    }

    #[test]
    fn a_test_instance_keeps_everything_in_its_own_folder() {
        let root = std::env::temp_dir().join(format!("dn-local-for-tests-{}", dn_core::Id::new()));
        let lm = <LocalModels>::for_tests(&root);
        assert!(lm.dir().starts_with(&root));
        assert_ne!(lm.dir(), dn_models::download::default_models_dir());
        assert!(lm.hf_cache.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_unloads_and_removes_the_models_folder() {
        let (d, rec, mut lm) = two_ready_models();
        lm.set_owns_dir(true);
        std::fs::create_dir_all(d.0.join("hf")).unwrap();
        std::fs::write(d.0.join("hf").join("x.gguf"), b"123").unwrap();
        let n = tiny_gguf().len() as u64;
        assert_eq!(lm.disk_usage(), n + 2 + n + 2 + 3);
        drop(lm.chat_model("a").await.unwrap());
        lm.delete_all().await.unwrap();
        assert_eq!(lm.disk_usage(), 0);
        assert_eq!(*lock(&rec.0), ["load a", "unload a"]);
        assert!(!d.0.exists());
        assert!(
            lm.rows()
                .iter()
                .all(|r| r.state == DownloadState::NotDownloaded)
        );
        // Deleting again (nothing there) is fine.
        lm.delete_all().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_model_check_refuses_a_hidden_payload_and_logs_warnings() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-check-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let mut poisoned = tiny_gguf();
        poisoned.extend(b"MZ\x90\x00 hidden program");
        std::fs::write(dir.0.join("p.gguf"), &poisoned).unwrap();
        std::fs::write(dir.0.join("p.gguf.sha256"), "aa").unwrap();
        // A model without a template of its own, whose stored one nothing can verify: a
        // Warning.
        let bare = {
            use dn_models::gguf::write::{V, gguf};
            gguf(
                &[("general.architecture", V::Str("llama"))],
                &[("a.weight", &[8], 0, 32)],
            )
        };
        std::fs::write(dir.0.join("w.gguf"), &bare).unwrap();
        std::fs::write(dir.0.join("w.gguf.sha256"), "aa").unwrap();
        std::fs::write(
            dir.0.join("w.gguf.chat_template.jinja"),
            "{{ messages[1].content }}",
        )
        .unwrap();
        let rec = Arc::new(Recorder::default());
        let lm = LocalModels::with_parts(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![
                    entry("p", poisoned.len() as u64, "aa"),
                    entry("w", bare.len() as u64, "aa"),
                ],
            },
            Machine::cpu_only(16 << 30),
            pull_fetch(),
            Arc::clone(&rec),
        );
        let Err(CoreError::ModelUnavailable {
            user_message,
            developer_message,
            ..
        }) = lm.chat_model("p").await
        else {
            panic!("a model with bytes after its data loaded");
        };
        assert!(
            user_message.contains("checked for known issues"),
            "{user_message}"
        );
        assert!(
            developer_message.contains("Windows program"),
            "{developer_message}"
        );
        assert!(
            !lock(&rec.0).iter().any(|l| l.starts_with("load ")),
            "never loaded"
        );
        // Warnings stop the app's load too (#452 closed): a person can't accept them yet.
        let Err(CoreError::ModelUnavailable {
            developer_message, ..
        }) = lm.chat_model("w").await
        else {
            panic!("a model with Warnings loaded");
        };
        assert!(
            developer_message.contains("template"),
            "{developer_message}"
        );
        // The result is stored next to the models.
        assert!(dir.0.join(CHECKS_FILE).exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_in_a_user_chosen_folder_keeps_their_files() {
        // `$DN_MODELS_DIR`: the folder is the user's, not ours.
        let (d, _rec, lm) = two_ready_models();
        std::fs::write(d.0.join("a.gguf.part"), b"12").unwrap();
        std::fs::create_dir_all(d.0.join("hf").join("org--m")).unwrap();
        std::fs::write(d.0.join("hf").join("org--m").join("m.gguf"), b"123").unwrap();
        std::fs::write(d.0.join("my-notes.txt"), b"keep me").unwrap();
        std::fs::create_dir_all(d.0.join("other")).unwrap();
        std::fs::write(d.0.join("other").join("x.gguf"), b"keep").unwrap();
        // Ours: a, b + 2 checksum files (2 each) + a.part (2) + hf (3).
        let n = tiny_gguf().len() as u64;
        assert_eq!(lm.disk_usage(), n + n + 2 + 2 + 2 + 3);

        lm.delete_all().await.unwrap();
        assert!(d.0.join("my-notes.txt").exists());
        assert!(d.0.join("other").join("x.gguf").exists());
        for gone in ["a.gguf", "a.gguf.sha256", "a.gguf.part", "b.gguf", "hf"] {
            assert!(!d.0.join(gone).exists(), "{gone}");
        }
        assert_eq!(lm.disk_usage(), 0);
        assert!(
            lm.rows()
                .iter()
                .all(|r| r.state == DownloadState::NotDownloaded)
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn switching_during_a_reply_unloads_the_old_model_when_the_reply_ends() {
        let (_d, rec, lm) = two_ready_models();
        let in_reply = lm.chat_model("a").await.unwrap();
        drop(lm.chat_model("b").await.unwrap());
        assert_eq!(*lock(&rec.0), ["load a", "load b"], "a is still answering");
        drop(in_reply);
        settle().await;
        assert_eq!(*lock(&rec.0), ["load a", "load b", "unload a"]);
    }

    #[test]
    fn an_embedding_model_is_never_loaded_for_chat() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-emb-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let mut emb = entry("emb", 5, "aa");
        emb.capabilities = vec![Capability::Embedding];
        std::fs::write(dir.0.join("emb.gguf"), b"12345").unwrap();
        std::fs::write(dir.0.join("emb.gguf.sha256"), "aa").unwrap();
        let lm = LocalModels::new(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![emb],
            },
            Machine::cpu_only(16 << 30),
        );
        assert!(lm.is_ready("emb"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let err = rt.block_on(lm.chat_model("emb")).err().expect("refused");
        assert!(
            matches!(err, CoreError::ModelUnavailable { ref user_message, .. } if user_message.contains("can't chat"))
        );
        // The resolver never picks it for chat, even as the only ready local model.
        let mut reg = crate::models::ModelRegistry::default();
        reg.local = Some(Arc::new(lm));
        let src = reg.sources(&crate::secrets::KeyCheck::run(
            &crate::secrets::Keys::memory(),
            [""; 0],
        ));
        let s = src
            .iter()
            .find(|s| s.model.to_string() == "local:emb")
            .unwrap();
        assert_eq!(s.capabilities, [Capability::Embedding]);
    }

    #[test]
    fn a_model_that_wont_fit_is_not_offered_or_loaded() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-fit-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let mut huge = entry("huge", 5, "aa");
        huge.params_b = 400.0;
        huge.size = 5;
        std::fs::write(dir.0.join("huge.gguf"), b"12345").unwrap();
        std::fs::write(dir.0.join("huge.gguf.sha256"), "aa").unwrap();
        let lm = LocalModels::new(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![huge],
            },
            Machine::cpu_only(1 << 30),
        );
        // Force the exact-fit outcome a real 400B GGUF would give.
        lock(&lm.fits).insert(
            "huge".into(),
            FitView {
                status: FitStatus::MemoryBlocked,
                estimated: false,
                reason: String::new(),
                suggested_quant: None,
                need_bytes: 0,
                n_ctx: 0,
                split: false,
            },
        );
        assert!(lm.is_ready("huge"));
        assert!(lm.wont_fit("huge"));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let err = rt.block_on(lm.chat_model("huge")).err().expect("refused");
        assert!(
            matches!(err, CoreError::ModelUnavailable { ref user_message, .. } if user_message.contains("won't fit"))
        );

        let mut reg = crate::models::ModelRegistry::default();
        reg.local = Some(Arc::new(lm));
        let src = reg.sources(&crate::secrets::KeyCheck::run(
            &crate::secrets::Keys::memory(),
            [""; 0],
        ));
        let s = src
            .iter()
            .find(|s| s.model.to_string() == "local:huge")
            .unwrap();
        assert_eq!(s.readiness, dn_core::model::Readiness::Disabled);
    }

    #[test]
    fn access_and_storage_errors_say_what_to_do() {
        assert!(download_error_message(&DownloadError::Status(401)).contains("Hugging Face token"));
        assert!(download_error_message(&DownloadError::Status(403)).contains("licence"));
        let full = std::io::Error::new(std::io::ErrorKind::StorageFull, "full");
        assert!(download_error_message(&DownloadError::Io(full)).contains("disk filled up"));
    }

    // ---- Hub downloads and Hugging Face cache models (T-INF-10)

    /// Writes a verified Hub download the way `HubClient::pull` leaves it.
    fn fake_hub_download(dir: &Path, repo: &str, file: &str, bytes: &[u8]) -> PathBuf {
        let sha = "ab".repeat(32);
        let path = dn_models::hub::HubClient::local_path(dir, repo, file).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        std::fs::write(suffixed(&path, ".sha256"), &sha).unwrap();
        let manifest = dn_models::hub::SourceManifest {
            source: "huggingface".into(),
            endpoint: "https://huggingface.co".into(),
            repo: repo.into(),
            revision: "c".repeat(40),
            files: vec![dn_models::hub::RepoFile {
                path: file.into(),
                size: bytes.len() as u64,
                sha256: Some(sha),
            }],
            license: dn_models::hub::LicenseInfo::classify(Some("apache-2.0"), None, None),
            card_url: format!("https://huggingface.co/{repo}"),
            downloaded_at: 0,
            chat_template: None,
            claimed_upstream: None,
        };
        std::fs::write(
            dn_models::hub::SourceManifest::path_for(&path),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        path
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn hub_downloads_from_the_app_or_cli_are_listed_and_loadable() {
        let (d, rec, mut lm) = two_ready_models();
        lm.set_owns_dir(true);
        let path = fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", &tiny_gguf());
        // An unverified file (no marker) next to it is ignored.
        let bad = dn_models::hub::HubClient::local_path(&d.0, "org/Tiny-GGUF", "Bad.gguf").unwrap();
        std::fs::write(&bad, b"x").unwrap();

        lm.refresh_externals();
        let row = lm
            .rows()
            .into_iter()
            .find(|r| r.origin == ModelOrigin::Hub)
            .expect("listed");
        assert_eq!(row.id, "hf/org/Tiny-GGUF/Tiny-Q4_K_M");
        assert_eq!(row.model_ref, "local:hf/org/Tiny-GGUF/Tiny-Q4_K_M");
        assert_eq!(row.state, DownloadState::Ready);
        assert_eq!(row.quant, "Q4_K_M");
        assert_eq!(row.license, "apache-2.0");
        assert_eq!(
            row.location.as_deref(),
            Some(path.display().to_string().as_str())
        );
        assert_eq!(
            lm.rows()
                .iter()
                .filter(|r| r.origin == ModelOrigin::Hub)
                .count(),
            1
        );
        assert!(
            lm.ready().iter().any(|e| e.id == row.id),
            "offered in the pickers"
        );

        drop(lm.chat_model(&row.id).await.unwrap());
        assert!(lock(&rec.0).iter().any(|l| l.starts_with("load ")));

        // "Delete all local data" removes the download and its row.
        lm.delete_all().await.unwrap();
        assert!(lm.rows().iter().all(|r| r.origin != ModelOrigin::Hub));
        assert!(lm.chat_model(&row.id).await.is_err());
    }

    /// A manager whose catalogue has one model that is not downloaded: `org/Tiny-GGUF`,
    /// `Tiny-Q4_K_M.gguf`, with `sha` (#1641).
    fn lm_with_catalogue_file(sha: &str) -> (Dir, Arc<Recorder>, LocalModels<Recorder>) {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-found-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let mut e = entry("tiny-q4_k_m", 0, sha);
        e.name = "Tiny".into();
        e.repo = "org/Tiny-GGUF".into();
        e.file = "Tiny-Q4_K_M.gguf".into();
        let rec = Arc::new(Recorder::default());
        let mut lm = LocalModels::with_parts(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![e],
            },
            Machine::cpu_only(16 << 30),
            pull_fetch(),
            Arc::clone(&rec),
        );
        lm.set_owns_dir(true);
        (dir, rec, lm)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hub_download_of_a_catalogue_file_is_that_catalogue_model() {
        let (d, rec, lm) = lm_with_catalogue_file(&"ab".repeat(32));
        let path = fake_hub_download(&d.0, "ORG/tiny-gguf", "tiny-q4_k_m.GGUF", &tiny_gguf());
        lm.refresh_externals();
        let rows = lm.rows();
        // Listed once, as the catalogue's own entry, used where it is, with no "Not on list".
        assert_eq!(rows.len(), 1, "{rows:?}");
        let row = &rows[0];
        assert_eq!(row.id, "tiny-q4_k_m");
        assert_eq!(row.name, "Tiny");
        assert!(row.on_list);
        assert_eq!(row.origin, ModelOrigin::Hub);
        assert_eq!(row.state, DownloadState::Ready);
        assert_eq!(
            row.location.as_deref(),
            Some(path.display().to_string().as_str())
        );
        assert_eq!(lm.ready().len(), 1);
        drop(lm.chat_model("tiny-q4_k_m").await.unwrap());
        assert!(lock(&rec.0).iter().any(|l| l.starts_with("load ")));
        // A later scan (after a removal elsewhere, say) keeps it ready.
        lm.scan();
        assert!(lm.is_ready("tiny-q4_k_m"));
    }

    #[test]
    fn a_cache_file_of_a_catalogue_file_is_listed_by_name_and_checked_by_sha_once_known() {
        let (_d, _rec, lm) = lm_with_catalogue_file(&"cd".repeat(32));
        let cached = |sha: Option<String>, file: &str| {
            let dir = std::env::temp_dir().join(format!("dn-hfc-{}", dn_core::Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(file);
            std::fs::write(&path, tiny_gguf()).unwrap();
            cache_models(&[dn_models::cache::CachedModel {
                repo: "org/tiny-gguf".into(),
                revision: "d".repeat(40),
                refs: vec![],
                variant: dn_models::hub::GgufVariant {
                    name: "Tiny-Q4_K_M".into(),
                    quant: Some("Q4_K_M".into()),
                    kind: dn_models::hub::VariantKind::Model,
                    files: vec![dn_models::hub::RepoFile {
                        path: file.into(),
                        size: 7,
                        sha256: sha,
                    }],
                    total_size: 7,
                },
                path,
            }])
        };
        // The SHA-256 isn't known (a link into a store): listed by repo and file name.
        let unknown = adopt(&lm.catalog, cached(None, "tiny-q4_k_m.gguf").remove(0));
        assert_eq!(unknown.entry.id, "tiny-q4_k_m");
        assert_eq!(unknown.origin, ModelOrigin::HfCache);
        // Known and equal (any case): listed.
        let same = adopt(
            &lm.catalog,
            cached(Some("CD".repeat(32)), "Tiny-Q4_K_M.gguf").remove(0),
        );
        assert_eq!(same.entry.id, "tiny-q4_k_m");
        assert_eq!(same.entry.name, "Tiny");
        // Known and different: the same name is a different file, unlisted, with the reason.
        let other = adopt(
            &lm.catalog,
            cached(Some("ef".repeat(32)), "Tiny-Q4_K_M.gguf").remove(0),
        );
        assert_eq!(other.entry.id, "hfcache/org/tiny-gguf/Tiny-Q4_K_M");
        assert!(
            other.entry.notes.contains("not its SHA-256"),
            "{}",
            other.entry.notes
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_same_name_file_with_another_sha_and_other_files_stay_not_on_list() {
        let (d, _rec, lm) = lm_with_catalogue_file(&"cd".repeat(32));
        // fake_hub_download's manifest says "ab" × 32, not the catalogue's "cd" × 32.
        fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", &tiny_gguf());
        fake_hub_download(&d.0, "org/Other-GGUF", "Other-Q4_K_M.gguf", &tiny_gguf());
        lm.refresh_externals();
        let rows = lm.rows();
        assert_eq!(rows.len(), 3, "the catalogue's model and two files");
        let catalogue = rows.iter().find(|r| r.id == "tiny-q4_k_m").unwrap();
        assert!(catalogue.on_list);
        assert_eq!(catalogue.state, DownloadState::NotDownloaded);
        let same_name = rows
            .iter()
            .find(|r| r.id == "hf/org/Tiny-GGUF/Tiny-Q4_K_M")
            .unwrap();
        assert!(!same_name.on_list);
        assert!(same_name.notes.contains("not its SHA-256"));
        let other = rows
            .iter()
            .find(|r| r.id == "hf/org/Other-GGUF/Other-Q4_K_M")
            .unwrap();
        assert!(!other.on_list);
    }

    #[test]
    fn the_catalogues_own_download_is_not_listed_twice_and_a_vanished_file_keeps_the_row() {
        let (d, _rec, lm) = lm_with_catalogue_file(&"ab".repeat(32));
        let events = recording(&lm);
        let path = fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", &tiny_gguf());
        lm.refresh_externals();
        assert_eq!(lm.rows().len(), 1);
        // The file goes: the catalogue row stays, not downloaded, and is never "removed".
        std::fs::remove_file(&path).unwrap();
        lm.refresh_externals();
        let rows = lm.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, DownloadState::NotDownloaded);
        assert!(rows[0].origin == ModelOrigin::Catalog && rows[0].location.is_none());
        let evs = lock(&events);
        assert!(
            !evs.iter()
                .any(|e| matches!(e, LocalModelEvent::Removed { id } if id == "tiny-q4_k_m")),
            "{evs:?}"
        );
    }

    #[test]
    fn an_adopted_file_stays_listed_through_repeated_refreshes() {
        let (d, _rec, lm) = lm_with_catalogue_file(&"ab".repeat(32));
        fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", &tiny_gguf());
        for _ in 0..3 {
            lm.refresh_externals();
            let rows = lm.rows();
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert_eq!(rows[0].state, DownloadState::Ready);
            assert!(rows[0].on_list && rows[0].location.is_some());
        }
    }

    #[test]
    fn an_adopted_file_remembers_the_id_it_was_listed_under_before() {
        let (d, _rec, lm) = lm_with_catalogue_file(&"ab".repeat(32));
        assert!(lm.renamed_ids().is_empty());
        fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", &tiny_gguf());
        for _ in 0..2 {
            lm.refresh_externals();
            assert_eq!(
                lm.renamed_ids(),
                [(
                    "hf/org/Tiny-GGUF/Tiny-Q4_K_M".to_string(),
                    "tiny-q4_k_m".to_string()
                )],
                "every refresh, so a chat or the Chat slot kept under the old id can follow it"
            );
        }
    }

    #[tokio::test]
    async fn the_lists_wait_for_a_running_scan_but_never_for_one_that_isnt() {
        let (_d, _rec, mut lm) = lm_with_catalogue_file(&"ab".repeat(32));
        let long = std::time::Duration::from_secs(5);
        let t = Instant::now();
        lm.first_scan(long).await;
        assert!(
            t.elapsed() < std::time::Duration::from_secs(1),
            "no scan: no wait"
        );
        // A scan that never finishes is waited for only as long as the limit.
        *lm.scanning.get_mut() = true;
        let t = Instant::now();
        lm.first_scan(std::time::Duration::from_millis(100)).await;
        assert!(t.elapsed() >= std::time::Duration::from_millis(100));
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn a_file_that_is_not_a_catalogue_model_keeps_its_id() {
        let (d, _rec, lm) = lm_with_catalogue_file(&"ab".repeat(32));
        fake_hub_download(&d.0, "org/Other-GGUF", "Other-Q4_K_M.gguf", &tiny_gguf());
        lm.refresh_externals();
        assert!(lm.renamed_ids().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_never_deletes_a_cache_file_that_is_a_catalogue_model() {
        let (d, _rec, mut lm) = lm_with_catalogue_file(&"ab".repeat(32));
        lm.set_owns_dir(false);
        let cache = Dir(std::env::temp_dir().join(format!("dn-hfcache-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&cache.0).unwrap();
        let file = cache.0.join("Tiny-Q4_K_M.gguf");
        std::fs::write(&file, tiny_gguf()).unwrap();
        lm.set_externals(
            cache_models(&[dn_models::cache::CachedModel {
                repo: "org/Tiny-GGUF".into(),
                revision: "d".repeat(40),
                refs: vec![],
                variant: dn_models::hub::GgufVariant {
                    name: "Tiny-Q4_K_M".into(),
                    quant: Some("Q4_K_M".into()),
                    kind: dn_models::hub::VariantKind::Model,
                    files: vec![],
                    total_size: 7,
                },
                path: file.clone(),
            }])
            .into_iter()
            .map(|x| adopt(&lm.catalog, x))
            .collect(),
        );
        assert!(lm.is_ready("tiny-q4_k_m"));
        let _ = lm.delete_all().await;
        assert!(file.exists(), "the user's cache is never changed");
        drop(d);
    }

    #[test]
    fn an_adopted_file_without_a_chat_template_is_not_a_chat_model() {
        use dn_models::gguf::write::{V, gguf};
        let (d, _rec, lm) = lm_with_catalogue_file(&"ab".repeat(32));
        let bytes = gguf(
            &[("general.architecture", V::Str("llama"))],
            &[("blk.0.attn_q.weight", &[8, 8], 0, 64)],
        );
        fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", &bytes);
        lm.refresh_externals();
        let rows = lm.rows();
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0].capabilities.is_empty(),
            "{:?}",
            rows[0].capabilities
        );
        assert!(lm.ready().is_empty() || !lm.ready()[0].capabilities.contains(&Capability::Chat));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_download_without_a_chat_template_is_not_a_chat_model() {
        use dn_models::gguf::write::{V, gguf};
        let tiny = |extra: Vec<(&'static str, V<'static>)>| {
            let mut kv = vec![("general.architecture", V::Str("llama"))];
            kv.extend(extra);
            gguf(&kv, &[("blk.0.attn_q.weight", &[8, 8], 0, 64)])
        };
        let (d, _rec, lm) = two_ready_models();
        fake_hub_download(&d.0, "org/NoTpl-GGUF", "NoTpl-Q4_K_M.gguf", &tiny(vec![]));
        fake_hub_download(
            &d.0,
            "org/Tpl-GGUF",
            "Tpl-Q4_K_M.gguf",
            &tiny(vec![("tokenizer.chat_template", V::Str("{{ messages }}"))]),
        );
        let side = fake_hub_download(&d.0, "org/Side-GGUF", "Side-Q4_K_M.gguf", &tiny(vec![]));
        std::fs::write(dn_models::template::sidecar_path(&side), "{{ messages }}").unwrap();
        fake_hub_download(
            &d.0,
            "org/Emb-GGUF",
            "Emb-Q8_0.gguf",
            &tiny(vec![("llama.pooling_type", V::U32(1))]),
        );
        lm.refresh_externals();
        let row = |id: &str| lm.rows().into_iter().find(|r| r.id == id).unwrap();
        let none = row("hf/org/NoTpl-GGUF/NoTpl-Q4_K_M");
        assert!(none.capabilities.is_empty());
        assert!(
            none.fit.reason.contains("no chat template"),
            "{}",
            none.fit.reason
        );
        let err = lm.chat_model(&none.id).await.err().expect("refused");
        assert!(matches!(err, CoreError::ModelUnavailable { .. }));
        assert_eq!(
            row("hf/org/Tpl-GGUF/Tpl-Q4_K_M").capabilities,
            [Capability::Chat]
        );
        assert_eq!(
            row("hf/org/Side-GGUF/Side-Q4_K_M").capabilities,
            [Capability::Chat]
        );
        assert_eq!(
            row("hf/org/Emb-GGUF/Emb-Q8_0").capabilities,
            [Capability::Embedding]
        );
        // Each row says what it is, read from the file (T-INF-26).
        let label = |id: &str| row(id).traits.map(|t| t.label);
        assert_eq!(
            label("hf/org/NoTpl-GGUF/NoTpl-Q4_K_M").as_deref(),
            Some("Base model")
        );
        assert_eq!(label("hf/org/Tpl-GGUF/Tpl-Q4_K_M").as_deref(), Some("Chat"));
        assert_eq!(
            label("hf/org/Side-GGUF/Side-Q4_K_M").as_deref(),
            Some("Chat")
        );
        assert_eq!(
            label("hf/org/Emb-GGUF/Emb-Q8_0").as_deref(),
            Some("Embedding")
        );
    }

    #[test]
    fn catalogue_rows_say_what_they_are_before_download() {
        let lm = LocalModels::new(
            std::env::temp_dir().join(format!("dn-local-kind-{}", dn_core::Id::new())),
            Catalog::builtin(),
            Machine::cpu_only(16 << 30),
        );
        let label = |id: &str| {
            lm.rows()
                .into_iter()
                .find(|r| r.id == id)
                .and_then(|r| r.traits)
                .map(|t| t.label)
        };
        assert_eq!(label("qwen3-8b-q4_k_m").as_deref(), Some("Chat · Tools"));
        assert_eq!(label("phi-4-mini-instruct-q4_k_m").as_deref(), Some("Chat"));
        assert_eq!(
            label("nomic-embed-text-v2-moe-q5_k_m").as_deref(),
            Some("Embedding")
        );
    }

    #[test]
    fn an_unreadable_embedding_model_loads_with_the_largest_context() {
        assert_eq!(embedding_ctx(Path::new("/nonexistent.gguf")), EMBED_CTX);
    }

    /// nomic-embed-text v2 MoE is loaded at its 512-token training context, and a chunk
    /// longer than that is embedded (cut), not an error:
    /// `DN_TEST_EMBED_GGUF=.../nomic-embed-text-v2-moe.Q5_K_M.gguf cargo test -p
    /// almend-desktop --lib long_chunk -- --ignored`.
    #[tokio::test]
    #[ignore = "needs DN_TEST_EMBED_GGUF"]
    async fn a_long_chunk_embeds_at_the_training_context() {
        let path = PathBuf::from(std::env::var("DN_TEST_EMBED_GGUF").unwrap());
        let n_ctx = embedding_ctx(&path);
        assert_eq!(n_ctx, 512);
        let m = LoadedModel::load(
            Arc::new(LlamaCppBackend::new()),
            &ModelSpec::gguf(path),
            &LoadOptions {
                n_ctx: Some(n_ctx),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let long = "search_document: ".to_owned() + &"Der Start ist im Mai. ".repeat(200);
        let v = m
            .embed(&[long, "search_query: Wann ist der Start?".into()])
            .await
            .unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].len(), 768);
    }

    #[test]
    fn template_file_names_agree() {
        assert_eq!(
            dn_models::template::SUFFIX,
            dn_inference::llamacpp::CHAT_TEMPLATE_SUFFIX
        );
    }

    #[test]
    fn cache_models_are_used_in_place_and_projectors_skipped() {
        let v = |name: &str, kind| dn_models::hub::GgufVariant {
            name: name.into(),
            quant: dn_models::hub::quant_label(name),
            kind,
            files: vec![],
            total_size: 42,
        };
        let found = vec![
            dn_models::cache::CachedModel {
                repo: "org/M".into(),
                revision: "d".repeat(40),
                refs: vec!["main".into()],
                variant: v("M-Q8_0", dn_models::hub::VariantKind::Model),
                path: PathBuf::from("/cache/models--org--M/snapshots/x/M-Q8_0.gguf"),
            },
            dn_models::cache::CachedModel {
                repo: "org/M".into(),
                revision: "d".repeat(40),
                refs: vec![],
                variant: v("mmproj-M", dn_models::hub::VariantKind::Projector),
                path: PathBuf::from("/cache/x/mmproj.gguf"),
            },
        ];
        let ext = cache_models(&found);
        assert_eq!(ext.len(), 1);
        assert_eq!(ext[0].entry.id, "hfcache/org/M/M-Q8_0");
        assert_eq!(ext[0].origin, ModelOrigin::HfCache);
        assert_eq!(ext[0].entry.quant, "Q8_0");
        assert!(
            ext[0]
                .entry
                .notes
                .contains("changes nothing in the cache unless you choose to delete it")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_all_never_touches_the_hugging_face_cache() {
        let (d, _rec, mut lm) = two_ready_models();
        lm.set_owns_dir(true);
        let cache = Dir(std::env::temp_dir().join(format!("dn-hfcache-{}", dn_core::Id::new())));
        let file = cache.0.join("M-Q8_0.gguf");
        std::fs::create_dir_all(&cache.0).unwrap();
        std::fs::write(&file, b"weights").unwrap();
        lm.set_externals(cache_models(&[dn_models::cache::CachedModel {
            repo: "org/M".into(),
            revision: "d".repeat(40),
            refs: vec![],
            variant: dn_models::hub::GgufVariant {
                name: "M-Q8_0".into(),
                quant: Some("Q8_0".into()),
                kind: dn_models::hub::VariantKind::Model,
                files: vec![],
                total_size: 7,
            },
            path: file.clone(),
        }]));
        assert!(lm.is_ready("hfcache/org/M/M-Q8_0"));
        lm.delete_all().await.unwrap();
        assert!(!d.0.exists());
        assert!(file.exists(), "the user's cache is never changed");
    }

    /// Collects local-model events.
    fn recording(lm: &LocalModels<Recorder>) -> Arc<Mutex<Vec<LocalModelEvent>>> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let e2 = Arc::clone(&events);
        lm.watch(Arc::new(move |ev| lock(&e2).push(ev)));
        events
    }

    #[test]
    fn refreshing_twice_keeps_every_row_and_removes_only_what_went() {
        let (d, _rec, lm) = two_ready_models();
        let a = fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", b"1234567");
        fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q8_0.gguf", b"12345678");
        let events = recording(&lm);
        lm.refresh_externals();
        lm.refresh_externals();
        let removed = |evs: &[LocalModelEvent]| -> Vec<String> {
            evs.iter()
                .filter_map(|e| match e {
                    LocalModelEvent::Removed { id } => Some(id.clone()),
                    _ => None,
                })
                .collect()
        };
        assert!(removed(&lock(&events)).is_empty(), "nothing went away");
        assert_eq!(
            lm.rows()
                .iter()
                .filter(|r| r.origin == ModelOrigin::Hub)
                .count(),
            2
        );

        // One file goes: only it is removed, before the updates of the others.
        std::fs::remove_file(&a).unwrap();
        lock(&events).clear();
        lm.refresh_externals();
        let evs = lock(&events);
        assert_eq!(removed(&evs), ["hf/org/Tiny-GGUF/Tiny-Q4_K_M"]);
        assert!(
            matches!(evs[0], LocalModelEvent::Removed { .. }),
            "removals come first"
        );
        assert!(evs.iter().any(|e| matches!(e, LocalModelEvent::Changed { row } if row.id == "hf/org/Tiny-GGUF/Tiny-Q8_0")));
    }

    #[test]
    fn a_file_listed_by_the_catalogue_isnt_listed_again_as_a_hub_download() {
        let (d, _rec, lm) = two_ready_models();
        // The catalogue's "a" is org/repo a.gguf and ready; the same file as a Hub download.
        fake_hub_download(&d.0, "org/repo", "a.gguf", b"12345");
        lm.refresh_externals();
        assert!(lm.rows().iter().all(|r| r.origin == ModelOrigin::Catalog));
    }

    #[cfg(unix)]
    #[test]
    fn a_hub_download_and_the_same_file_in_the_cache_are_listed_once() {
        let (d, _rec, mut lm) = two_ready_models();
        fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", b"1234567");
        // The same repo and file in a Hugging Face cache layout (snapshot links into blobs),
        // plus another file only the cache has.
        let cache =
            Dir(std::env::temp_dir().join(format!("dn-hfcache-dedupe-{}", dn_core::Id::new())));
        let repo = cache.0.join("models--org--Tiny-GGUF");
        let snap = repo.join("snapshots").join("e".repeat(40));
        std::fs::create_dir_all(repo.join("blobs")).unwrap();
        std::fs::create_dir_all(&snap).unwrap();
        for (file, blob) in [
            ("Tiny-Q4_K_M.gguf", "1".repeat(64)),
            ("Tiny-Q8_0.gguf", "2".repeat(64)),
        ] {
            std::fs::write(repo.join("blobs").join(&blob), b"weights").unwrap();
            std::os::unix::fs::symlink(repo.join("blobs").join(&blob), snap.join(file)).unwrap();
        }
        lm.hf_cache = Some(cache.0.clone());
        lm.refresh_externals();
        let ids: Vec<String> = lm
            .rows()
            .into_iter()
            .filter(|r| r.origin != ModelOrigin::Catalog)
            .map(|r| r.id)
            .collect();
        assert_eq!(
            ids,
            [
                "hf/org/Tiny-GGUF/Tiny-Q4_K_M",
                "hfcache/org/Tiny-GGUF/Tiny-Q8_0"
            ],
            "the Hub copy wins; the cache adds only what's new"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn opening_settings_picks_up_models_the_cli_downloaded() {
        let (d, _rec, lm) = two_ready_models();
        let lm = Arc::new(lm);
        // Downloaded by the CLI while the app ran: not listed yet.
        fake_hub_download(&d.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", b"1234567");
        let events = Arc::new(Mutex::new(Vec::new()));
        let e2 = Arc::clone(&events);
        let rows = lm.watch_and_refresh(Arc::new(move |ev| lock(&e2).push(ev)));
        assert!(rows.iter().all(|r| r.origin == ModelOrigin::Catalog));
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let seen = lock(&events).iter().any(|e| {
                matches!(e, LocalModelEvent::Changed { row } if row.id == "hf/org/Tiny-GGUF/Tiny-Q4_K_M")
            });
            if seen {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the refresh never reported the new model"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    #[test]
    fn a_hub_model_that_fails_to_load_is_re_read_and_dropped_when_gone() {
        let dir = Dir(std::env::temp_dir().join(format!("dn-local-gone-{}", dn_core::Id::new())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = fake_hub_download(&dir.0, "org/Tiny-GGUF", "Tiny-Q4_K_M.gguf", b"not a gguf");
        let lm = LocalModels::new(
            dir.0.clone(),
            Catalog {
                version: 1,
                models: vec![],
            },
            Machine::cpu_only(16 << 30),
        );
        lm.refresh_externals();
        let id = "hf/org/Tiny-GGUF/Tiny-Q4_K_M";
        assert!(lm.is_external(id));
        // The file goes away behind the app's back (deleted with the CLI, a cleaner…).
        std::fs::remove_file(&path).unwrap();
        let mut reg = crate::models::ModelRegistry::default();
        reg.local = Some(Arc::new(lm));
        let keys = crate::secrets::Keys::memory();
        assert!(
            reg.get(&format!("local:{id}").parse().unwrap(), &keys)
                .is_err()
        );
        assert!(
            !reg.local.as_ref().unwrap().is_external(id),
            "re-read after the failed load: the missing model is gone from the list"
        );
    }

    /// A Hugging Face cache with two variants of one repo (separate blobs); returns its folder.
    #[cfg(unix)]
    fn cache_with_two_variants() -> Dir {
        let cache = Dir(std::env::temp_dir().join(format!("dn-hfcache-rm-{}", dn_core::Id::new())));
        let repo = cache.0.join("models--org--Tiny-GGUF");
        let snap = repo.join("snapshots").join("e".repeat(40));
        std::fs::create_dir_all(repo.join("blobs")).unwrap();
        std::fs::create_dir_all(&snap).unwrap();
        for (file, blob) in [
            ("Tiny-Q4_K_M.gguf", "1".repeat(64)),
            ("Tiny-Q8_0.gguf", "2".repeat(64)),
        ] {
            std::fs::write(repo.join("blobs").join(&blob), b"weights").unwrap();
            std::os::unix::fs::symlink(repo.join("blobs").join(&blob), snap.join(file)).unwrap();
        }
        cache
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_use_hides_a_cache_model_until_it_is_used_again_and_keeps_its_file() {
        let (_d, _rec, mut lm) = two_ready_models();
        let cache = cache_with_two_variants();
        lm.hf_cache = Some(cache.0.clone());
        lm.refresh_externals();
        let id = "hfcache/org/Tiny-GGUF/Tiny-Q8_0";
        assert!(lm.rows().iter().any(|r| r.id == id));
        let key = lm.stop_using(id).await.unwrap();
        assert!(!lm.rows().iter().any(|r| r.id == id), "it leaves the list");
        assert!(!lm.is_ready(id), "and isn't offered for chat");
        assert!(
            cache
                .0
                .join("models--org--Tiny-GGUF/blobs")
                .join("2".repeat(64))
                .exists(),
            "the file is not touched"
        );
        assert_eq!(lm.hidden_models().len(), 1);
        // A new scan (the next start) doesn't bring it back.
        lm.refresh_externals();
        assert!(!lm.rows().iter().any(|r| r.id == id));
        assert!(
            lm.rows()
                .iter()
                .any(|r| r.id == "hfcache/org/Tiny-GGUF/Tiny-Q4_K_M")
        );
        lm.use_again(&key).unwrap();
        assert!(lm.rows().iter().any(|r| r.id == id), "Use again lists it");
        assert!(lm.hidden_models().is_empty());
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn deleting_a_cache_model_removes_only_its_files() {
        let (_d, _rec, mut lm) = two_ready_models();
        let cache = cache_with_two_variants();
        lm.hf_cache = Some(cache.0.clone());
        lm.refresh_externals();
        let id = "hfcache/org/Tiny-GGUF/Tiny-Q8_0";
        let view = lm.cache_removal_preview(id).unwrap();
        assert_eq!(view.freed, 7);
        assert!(view.folder.ends_with("models--org--Tiny-GGUF"));
        assert!(
            cache
                .0
                .join("models--org--Tiny-GGUF/blobs")
                .join("2".repeat(64))
                .exists(),
            "a preview deletes nothing"
        );
        let done = lm.delete_cache_model(id, &view.token).await.unwrap();
        assert_eq!(done.freed, 7);
        let repo = cache.0.join("models--org--Tiny-GGUF");
        assert!(!repo.join("blobs").join("2".repeat(64)).exists());
        assert!(
            repo.join("blobs").join("1".repeat(64)).exists(),
            "the other variant stays"
        );
        assert!(!lm.rows().iter().any(|r| r.id == id));
        assert!(
            lm.rows()
                .iter()
                .any(|r| r.id == "hfcache/org/Tiny-GGUF/Tiny-Q4_K_M")
        );
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_cache_model_is_deleted_only_by_a_plan_that_was_shown() {
        let (_d, _rec, mut lm) = two_ready_models();
        let cache = cache_with_two_variants();
        lm.hf_cache = Some(cache.0.clone());
        lm.refresh_externals();
        let id = "hfcache/org/Tiny-GGUF/Tiny-Q8_0";
        let blob = cache
            .0
            .join("models--org--Tiny-GGUF/blobs")
            .join("2".repeat(64));
        // No preview, no token: nothing is deleted.
        assert!(lm.delete_cache_model(id, "").await.is_err());
        assert!(lm.delete_cache_model(id, "guess").await.is_err());
        assert!(blob.exists());
        // A token shown for one model doesn't delete another, and is spent by the try.
        let view = lm.cache_removal_preview(id).unwrap();
        assert_eq!(view.files, ["Tiny-Q8_0.gguf"]);
        assert!(
            lm.delete_cache_model("hfcache/org/Tiny-GGUF/Tiny-Q4_K_M", &view.token)
                .await
                .is_err()
        );
        assert!(
            lm.delete_cache_model(id, &view.token).await.is_err(),
            "spent"
        );
        assert!(blob.exists());
        // Expired.
        let view = lm.cache_removal_preview(id).unwrap();
        lock(&lm.cache_plans).get_mut(&view.token).unwrap().expires = Instant::now();
        assert!(lm.delete_cache_model(id, &view.token).await.is_err());
        assert!(blob.exists());
        // The files changed after they were shown (a second link to the blob appears).
        let view = lm.cache_removal_preview(id).unwrap();
        let other = cache
            .0
            .join("models--org--Tiny-GGUF/snapshots")
            .join("f".repeat(40));
        std::fs::create_dir_all(&other).unwrap();
        std::os::unix::fs::symlink(&blob, other.join("Tiny-Q8_0.gguf")).unwrap();
        let err = lm.delete_cache_model(id, &view.token).await.unwrap_err();
        assert!(
            format!("{err:?}").contains("changed since they were shown"),
            "{err:?}"
        );
        assert!(blob.exists());
        // A fresh preview of the new state deletes (the shared blob now stays).
        let view = lm.cache_removal_preview(id).unwrap();
        assert_eq!(view.shared_kept, 1);
        lm.delete_cache_model(id, &view.token).await.unwrap();
        assert!(blob.exists(), "another revision still uses it");
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_in_two_revisions_is_listed_and_stopped_once() {
        let (_d, _rec, mut lm) = two_ready_models();
        let cache = cache_with_two_variants();
        let repo = cache.0.join("models--org--Tiny-GGUF");
        let snap2 = repo.join("snapshots").join("d".repeat(40));
        std::fs::create_dir_all(&snap2).unwrap();
        std::os::unix::fs::symlink(
            repo.join("blobs").join("2".repeat(64)),
            snap2.join("Tiny-Q8_0.gguf"),
        )
        .unwrap();
        lm.hf_cache = Some(cache.0.clone());
        lm.refresh_externals();
        let id = "hfcache/org/Tiny-GGUF/Tiny-Q8_0";
        assert_eq!(lm.rows().iter().filter(|r| r.id == id).count(), 1);
        lm.stop_using(id).await.unwrap();
        assert_eq!(lm.hidden_models().len(), 1, "once, not once per revision");
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hidden_model_that_left_the_cache_is_forgotten() {
        let (_d, _rec, mut lm) = two_ready_models();
        let cache = cache_with_two_variants();
        lm.hf_cache = Some(cache.0.clone());
        lm.refresh_externals();
        lm.stop_using("hfcache/org/Tiny-GGUF/Tiny-Q8_0")
            .await
            .unwrap();
        assert_eq!(lm.hidden_models().len(), 1);
        // Deleted outside Almend: the next scan forgets the choice.
        std::fs::remove_dir_all(cache.0.join("models--org--Tiny-GGUF/snapshots")).unwrap();
        lm.refresh_externals();
        assert!(lm.hidden_models().is_empty());
        assert!(!lock(&lm.hidden).contains("org/tiny-gguf|tiny-q8_0.gguf"));
    }

    /// A real run against a cache made by the Hugging Face tools (`hf download`, two revisions
    /// of one file, so one blob is shared): `ALMEND_REAL_HF_CACHE=<temp cache> cargo test -p
    /// almend-desktop real_hugging_face_cache -- --ignored --nocapture`. Deletes from that
    /// cache; never point it at a cache you want to keep.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs ALMEND_REAL_HF_CACHE: a throwaway cache made with `hf download`"]
    async fn real_hugging_face_cache() {
        fn tree(dir: &Path, depth: usize) {
            let mut es: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().collect();
            es.sort_by_key(|e| e.file_name());
            for e in es {
                let m = std::fs::symlink_metadata(e.path()).unwrap();
                let kind = if m.file_type().is_symlink() {
                    format!(
                        "link -> {}",
                        std::fs::read_link(e.path()).unwrap().display()
                    )
                } else if m.is_dir() {
                    "dir".into()
                } else {
                    format!("file {} bytes", m.len())
                };
                println!(
                    "{}{} ({kind})",
                    "  ".repeat(depth),
                    e.file_name().to_string_lossy()
                );
                if m.is_dir() && !m.file_type().is_symlink() {
                    tree(&e.path(), depth + 1);
                }
            }
        }
        let cache = std::path::PathBuf::from(std::env::var("ALMEND_REAL_HF_CACHE").unwrap());
        let (_d, _rec, mut lm) = two_ready_models();
        lm.hf_cache = Some(cache.clone());
        lm.refresh_externals();
        let ids = |lm: &LocalModels<_>| -> Vec<String> {
            lm.rows()
                .into_iter()
                .filter(|r| r.origin == ModelOrigin::HfCache)
                .map(|r| r.id)
                .collect()
        };
        println!("== scan: {:?}", ids(&lm));
        tree(&cache, 0);
        let id = ids(&lm).first().cloned().expect("a cache model");
        let key = lm.stop_using(&id).await.unwrap();
        println!(
            "== stopped using {id}: listed now {:?}, hidden {:?}",
            ids(&lm),
            lm.hidden_models().len()
        );
        lm.use_again(&key).unwrap();
        println!("== used again: listed {:?}", ids(&lm));
        let view = lm.cache_removal_preview(&id).unwrap();
        println!(
            "== preview 1: files {:?} freed {} kept-shared {}",
            view.files, view.freed, view.shared_kept
        );
        let done = lm.delete_cache_model(&id, &view.token).await.unwrap();
        println!(
            "== deleted 1: freed {} removed {}",
            done.freed, done.removed
        );
        tree(&cache, 0);
        println!("== listed after: {:?}", ids(&lm));
        let id2 = ids(&lm)
            .first()
            .cloned()
            .expect("the other revision is still listed");
        let view = lm.cache_removal_preview(&id2).unwrap();
        println!(
            "== preview 2: freed {} kept-shared {}",
            view.freed, view.shared_kept
        );
        let done = lm.delete_cache_model(&id2, &view.token).await.unwrap();
        println!(
            "== deleted 2: freed {} removed {}",
            done.freed, done.removed
        );
        tree(&cache, 0);
        println!("== listed after: {:?}", ids(&lm));
    }

    /// Only the app's own window (`main`) may call the cache commands. Add-ons and web
    /// artifacts run in other webviews, which have no capability at all.
    #[test]
    fn only_the_main_webview_may_delete_from_the_cache() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(files.len(), 1, "one capability file: {files:?}");
        let cap: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&files[0]).unwrap()).unwrap();
        assert_eq!(cap["webviews"], serde_json::json!(["main"]));
        assert!(cap.get("windows").is_none() && cap.get("remote").is_none());
        let perms: Vec<&str> = cap["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.as_str())
            .collect();
        for p in [
            "allow-delete-cache-local-model",
            "allow-preview-cache-removal",
        ] {
            assert!(perms.contains(&p), "{p}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stopping_use_and_cache_deletion_are_refused_for_other_models() {
        let (_d, _rec, lm) = two_ready_models();
        // A catalogue model Almend downloaded isn't a cache model: the usual "Remove" is its way.
        assert!(lm.stop_using("a").await.is_err());
        assert!(lm.delete_cache_model("a", "no-token").await.is_err());
        assert!(lm.cache_removal_preview("a").is_err());
        assert!(lm.stop_using("no-such-model").await.is_err());
    }
}
