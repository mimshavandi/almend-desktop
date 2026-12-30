//! Types for loading and describing models (ADR-0003).

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// What a backend can do. Agents use this to decide which features to ask for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendCaps {
    pub chat: bool,
    pub embed: bool,
    pub vision: bool,
    pub stt: bool,
    pub tts: bool,
    /// Emits [`dn_core::chat::StreamEvent::ToolCall`] for `ChatRequest::tools`.
    pub tool_calls: bool,
    /// Honours `ChatRequest::response_schema` with constrained decoding.
    pub grammar: bool,
}

/// Where the model's weights or server live.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelLocation {
    /// A local GGUF file (llama.cpp backend).
    Gguf { path: PathBuf },
    /// An OpenAI-compatible server. `base_url` ends before `/chat/completions`, e.g.
    /// `http://localhost:11434/v1`.
    Endpoint {
        base_url: String,
        model: String,
        /// Bearer token, if the server needs one. Taken from `dn-secrets` by the caller;
        /// never logged or serialised.
        #[serde(skip)]
        api_key: Option<String>,
    },
}

impl fmt::Debug for ModelLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gguf { path } => f.debug_struct("Gguf").field("path", path).finish(),
            Self::Endpoint {
                base_url,
                model,
                api_key,
            } => f
                .debug_struct("Endpoint")
                .field("base_url", base_url)
                .field("model", model)
                .field("api_key", &api_key.as_ref().map(|_| "<redacted>"))
                .finish(),
        }
    }
}

/// A model to load.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpec {
    /// Id used in `ModelRef::Local { model_id }` / `ModelRef::Remote { model_id }`.
    pub model_id: String,
    pub location: ModelLocation,
}

impl ModelSpec {
    pub fn gguf(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let model_id = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "model".into());
        Self {
            model_id,
            location: ModelLocation::Gguf { path },
        }
    }

    pub fn endpoint(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<String>,
    ) -> Self {
        let model = model.into();
        Self {
            model_id: model.clone(),
            location: ModelLocation::Endpoint {
                base_url: base_url.into(),
                model,
                api_key,
            },
        }
    }
}

/// Mixture-of-experts expert placement (the "FreeToken idea", ADR-0003): keep attention and
/// shared tensors on the GPU and the large, sparsely used expert FFN tensors in CPU RAM.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "layers", rename_all = "snake_case")]
pub enum MoeOffload {
    /// All tensors follow `gpu_layers`.
    #[default]
    None,
    /// Expert tensors of every layer stay in CPU RAM.
    All,
    /// Expert tensors of the first `n` layers stay in CPU RAM (llama.cpp `--n-cpu-moe`).
    FirstLayers(u32),
}

/// KV-cache element type. Quantised caches need flash attention, which llama.cpp turns on
/// automatically where the device supports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KvCacheQuant {
    #[default]
    F16,
    Q8_0,
    Q4_0,
}

impl KvCacheQuant {
    /// Bytes per cached element (block overhead included).
    pub fn bytes_per_element(self) -> f64 {
        match self {
            Self::F16 => 2.0,
            Self::Q8_0 => 34.0 / 32.0,
            Self::Q4_0 => 18.0 / 32.0,
        }
    }
}

/// How to load a model. Defaults are what `dn run` uses without flags.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoadOptions {
    /// Context window in tokens. `None` = min(model's training context, 8192).
    pub n_ctx: Option<u32>,
    /// Layers to offload to the GPU. `None` = all (no-op on CPU-only builds).
    pub gpu_layers: Option<u32>,
    pub moe_offload: MoeOffload,
    pub kv_cache: KvCacheQuant,
    /// CPU threads. `None` = available parallelism.
    pub threads: Option<u32>,
    /// Logical batch size for prompt processing.
    pub n_batch: u32,
    /// Memory-map the weights (lets the OS page them; default on).
    pub mmap: bool,
    /// Reuse prompt prefixes between calls (llama.cpp only). See [`PromptCache`].
    #[serde(default)]
    pub prompt_cache: PromptCache,
    /// Speculative decoding with a smaller model of the same family (llama.cpp only).
    #[serde(default)]
    pub draft: Option<DraftModel>,
    /// The chat template to use instead of the file's own: the original, when the model
    /// check found this copy's template differs from it (#421). `None`: the file's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_template: Option<String>,
    /// What the model check found of the file's own chat template (#616). When set and
    /// [`chat_template`](Self::chat_template) is `None`, the engine verifies the template it
    /// reads at load (the GGUF's, else the stored one next to it) is exactly that and refuses
    /// the load if not: the files could have changed since the check. `None`: no check at
    /// load (a caller that didn't run the model check).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_template: Option<CheckedTemplate>,
    /// LoRA adapters a request may name in [`dn_core::chat::AdapterRef`] (llama.cpp only,
    /// #589). Each is loaded with the model, and checked against it then: one that doesn't
    /// fit the model fails the load with the reason. The caller passes only adapters pinned
    /// to this model's base.
    ///
    /// Never serialised: an [`AdapterFile`] is an open file. Cloned options share the same
    /// files (an `Arc`), and every load re-hashes them, so the options can be loaded more
    /// than once. Options compare equal when their adapters have the same ids and sha256s.
    #[serde(skip)]
    pub adapters: Arc<[AdapterFile]>,
    /// The model publisher's sampling settings, used when a request sets no temperature
    /// (#1364). `None`: [`Sampling::GENERAL`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling: Option<ModelSampling>,
}

/// Sampling settings for one model. A filter left `None` isn't applied.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sampling {
    pub temperature: f32,
    pub top_p: Option<f32>,
    pub top_k: Option<u32>,
    pub min_p: Option<f32>,
    /// Taken off the score of every token already written in this answer (the last
    /// [`PENALTY_WINDOW`] tokens), once per token however often it appeared. `None`: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f32>,
}

/// How many of the last written tokens a presence penalty looks at.
pub const PENALTY_WINDOW: i32 = 256;

/// The presence penalties the engine accepts (the range the OpenAI API documents).
pub const PRESENCE_PENALTY_RANGE: std::ops::RangeInclusive<f32> = -2.0..=2.0;

impl Sampling {
    /// For a model whose publisher gives no settings, and for a request that sets its own
    /// temperature (with that temperature).
    pub const GENERAL: Self = Self {
        temperature: 0.7,
        top_p: Some(0.95),
        top_k: Some(40),
        min_p: Some(0.05),
        presence_penalty: None,
    };
}

/// A model's sampling: one set, and another while it thinks when its publisher gives one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelSampling {
    pub default: Sampling,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Sampling>,
}

/// What the model check found of a model's own chat template ([`LoadOptions::checked_template`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckedTemplate {
    /// The model had no chat template when it was checked: one that shows up at load (a
    /// sidecar file written after the check, a swapped GGUF) wasn't checked, and is refused.
    Absent,
    /// The SHA-256 (lower-case hex) of the template the check read.
    Sha256(String),
}

/// A GGUF LoRA adapter, held open, with the id requests name it by and the sha256 its
/// bytes must have. Each load re-hashes the held file right before llama.cpp reads it, and
/// llama.cpp reads that same open file (`/proc/self/fd/N` on Linux, `/dev/fd/N` on other
/// Unix), not whatever is at the path by then. On Windows llama.cpp opens the path: the
/// file must have been opened sharing only reads, so it can't be written, renamed over or
/// deleted while held.
#[derive(Debug)]
pub struct AdapterFile {
    id: String,
    /// Locked from the hash until llama.cpp has read the file, so two loads never share its
    /// offset (on macOS, opening `/dev/fd/N` duplicates the descriptor, offset included).
    file: Mutex<std::fs::File>,
    sha256: String,
    /// Where it was opened: what llama.cpp opens on Windows, and named in errors.
    path: PathBuf,
}

impl AdapterFile {
    /// An adapter llama.cpp may load: `file`, open for reading from `path`, whose bytes must
    /// hash to `sha256` (lowercase hex).
    ///
    /// This is **not a trust boundary by itself**: all it guarantees is that the bytes
    /// llama.cpp loads hash to the given sha256. Pass only an adapter that passed
    /// `dn_models::adapter_store::attachable` for this model (the parts of its
    /// `Checked::into_parts`), through the app's one function that builds
    /// [`LoadOptions::adapters`].
    pub fn new(id: String, file: std::fs::File, sha256: String, path: PathBuf) -> Self {
        Self {
            id,
            file: Mutex::new(file),
            sha256,
            path,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Locks the held file and checks its bytes, from the start, hash to the expected
    /// sha256; leaves it at offset 0. Keep the guard until llama.cpp has read the file.
    pub(crate) fn verified(&self) -> crate::Result<MutexGuard<'_, std::fs::File>> {
        use std::io::{Seek, SeekFrom};
        let fail = |why: String| {
            crate::InferenceError::Load(format!(
                "adapter {} ({}): {why}",
                self.id,
                self.path.display()
            ))
        };
        let mut file = self
            .file
            .lock()
            .map_err(|_| fail("its lock is poisoned".into()))?;
        let got = sha256_hex(&mut file).map_err(|e| fail(format!("can't read it: {e}")))?;
        if got != self.sha256 {
            return Err(fail(format!(
                "its bytes hash to {got}, not the {} it was checked with",
                self.sha256
            )));
        }
        file.seek(SeekFrom::Start(0))
            .map_err(|e| fail(format!("can't read it: {e}")))?;
        Ok(file)
    }
}

/// The same id and the same expected bytes.
impl PartialEq for AdapterFile {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.sha256 == other.sha256
    }
}

/// The sha256 (lowercase hex) of `file`, read from its start.
fn sha256_hex(file: &mut std::fs::File) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(0))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// A draft model for speculative decoding (ADR-0020 §6). It must share the target's
/// vocabulary; a pair that doesn't fails to load with the reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftModel {
    pub path: std::path::PathBuf,
    /// The most tokens drafted per step (the backend adjusts the length as it goes).
    pub max_tokens: u32,
}

impl DraftModel {
    pub const DEFAULT_MAX_TOKENS: u32 = 8;

    pub fn new(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            path: path.into(),
            max_tokens: Self::DEFAULT_MAX_TOKENS,
        }
    }
}

/// Prompt reuse between calls on a loaded model (ADR-0020 §6). On by default: on an M3 Ultra
/// it cut the wait for a chat's next reply from 18.4 s to 0.4 s (Qwen3-8B) and from 75.6 s
/// to 1.3 s (Qwen3-32B) at 16k tokens, with the same answers (#345).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptCache {
    /// Keep the last call's tokens in the context and reuse the shared prefix.
    pub enabled: bool,
    /// RAM for sequences other than the live one (other chats), in bytes. When it's full,
    /// the least recently used goes first.
    pub ram_bytes: u64,
}

impl PromptCache {
    /// The most RAM other chats get by default: 2 GiB.
    pub const MAX_DEFAULT_RAM_BYTES: u64 = 2 << 30;

    /// The default on a machine with `total_ram` bytes: on, with the smaller of 2 GiB and a
    /// twentieth of the RAM for other chats (about 800 MB on a 16 GB laptop). The model
    /// estimate counts this RAM, so a twentieth leaves room for the default model's context
    /// (#607).
    pub fn for_ram(total_ram: u64) -> Self {
        Self {
            enabled: true,
            ram_bytes: Self::MAX_DEFAULT_RAM_BYTES.min(total_ram / 20),
        }
    }

    /// No reuse: every call reads its whole prompt.
    pub fn off() -> Self {
        Self {
            enabled: false,
            ram_bytes: 0,
        }
    }
}

/// On, keeping only the live sequence (no RAM for other chats). Callers that know the
/// machine use [`PromptCache::for_ram`].
impl Default for PromptCache {
    fn default() -> Self {
        Self {
            enabled: true,
            ram_bytes: 0,
        }
    }
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            n_ctx: None,
            gpu_layers: None,
            moe_offload: MoeOffload::None,
            kv_cache: KvCacheQuant::F16,
            threads: None,
            n_batch: 512,
            mmap: true,
            prompt_cache: PromptCache::default(),
            draft: None,
            chat_template: None,
            checked_template: None,
            adapters: Arc::new([]),
            sampling: None,
        }
    }
}

/// Opaque handle to a loaded model. Cheap to clone; only valid on the backend that issued it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelHandle {
    pub(crate) id: u64,
    pub model_id: String,
}

impl ModelHandle {
    pub fn new(id: u64, model_id: impl Into<String>) -> Self {
        Self {
            id,
            model_id: model_id.into(),
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_api_key() {
        let s = ModelSpec::endpoint("http://x/v1", "m", Some("sk-secret".into()));
        let d = format!("{s:?}");
        assert!(!d.contains("sk-secret"));
        assert!(d.contains("<redacted>"));
        assert!(!serde_json::to_string(&s).unwrap().contains("sk-secret"));
    }

    /// sha256("abc").
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn an_adapter_is_loaded_only_if_the_held_bytes_hash_to_its_sha256() {
        use std::io::{Read, Write};
        let path = std::env::temp_dir().join(format!("dn-adapter-{}.gguf", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        let a = AdapterFile::new(
            "sql".into(),
            std::fs::File::open(&path).unwrap(),
            ABC.into(),
            path.clone(),
        );
        let mut read = String::new();
        a.verified().unwrap().read_to_string(&mut read).unwrap();
        assert_eq!(read, "abc", "verified leaves the file at its start");
        // The same file, written in place: the load fails, naming the adapter.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|mut w| w.write_all(b"abd"))
            .unwrap();
        match a.verified() {
            Err(crate::InferenceError::Load(e)) => {
                assert!(e.contains("adapter sql") && e.contains(ABC), "{e}")
            }
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn gguf_spec_uses_file_stem() {
        assert_eq!(
            ModelSpec::gguf("/m/qwen2.5-0.5b-q4_k_m.gguf").model_id,
            "qwen2.5-0.5b-q4_k_m"
        );
    }
}

#[cfg(test)]
mod prompt_cache_tests {
    use super::PromptCache;

    #[test]
    fn other_chats_get_a_twentieth_of_the_ram_at_most_2_gib() {
        let gib = 1u64 << 30;
        assert_eq!(PromptCache::for_ram(8 * gib).ram_bytes, 8 * gib / 20);
        assert_eq!(PromptCache::for_ram(16 * gib).ram_bytes, 16 * gib / 20);
        assert_eq!(PromptCache::for_ram(32 * gib).ram_bytes, 32 * gib / 20);
        assert_eq!(PromptCache::for_ram(64 * gib).ram_bytes, 2 * gib);
        assert!(PromptCache::for_ram(8 * gib).enabled);
        assert!(!PromptCache::off().enabled);
    }
}
