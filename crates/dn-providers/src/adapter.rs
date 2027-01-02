//! Provider configuration and the adapter trait every BYOK provider implements.

use crate::http::unavailable;
use crate::policy::ReasoningPolicy;
use crate::util::BoxFuture;
use crate::{anthropic, gemini, openai};
use dn_core::chat::ThinkingLevel;
use dn_core::chat::{ChatModel, ChatRequest, ContentPart};
use dn_core::model::ModelRef;
use dn_core::{CoreError, RecoveryAction};
use dn_secrets::{AsyncSecrets, Secret, SecretId, SecretStore};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    OpenAi,
    /// Anthropic Messages API.
    Anthropic,
    /// Google Gemini API (Generative Language, `v1beta`).
    Gemini,
    /// Any server speaking OpenAI Chat Completions: Ollama, LM Studio, vLLM, OpenRouter, ...
    OpenAiCompatible,
    /// Moonshot's Kimi API: Chat Completions with Kimi's own thinking settings, and its
    /// reasoning sent back with the turn's tool calls (`moonshot.rs`).
    Moonshot,
}

impl ProviderKind {
    pub fn default_base_url(self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("https://api.openai.com/v1"),
            Self::Anthropic => Some("https://api.anthropic.com/v1"),
            Self::Gemini => Some("https://generativelanguage.googleapis.com/v1beta"),
            Self::Moonshot => Some("https://api.moonshot.ai/v1"),
            Self::OpenAiCompatible => None,
        }
    }

    /// Hosted providers need a key; local OpenAI-compatible servers usually don't.
    pub fn requires_key(self) -> bool {
        !matches!(self, Self::OpenAiCompatible)
    }
}

/// Everything needed to talk to one provider account or endpoint.
#[derive(Clone, Debug)]
pub struct ProviderConfig {
    /// The id used in `byok:<provider_id>:<model>` / `remote:<provider_id>:<model>` and
    /// as the keychain id (`SecretId::provider(provider_id)`).
    pub provider_id: String,
    pub kind: ProviderKind,
    /// Overrides [`ProviderKind::default_base_url`]; required for `OpenAiCompatible`.
    pub base_url: Option<String>,
    pub api_key: Option<Secret>,
    pub reasoning: ReasoningPolicy,
    /// Thinking budget for providers that take one (Anthropic, Gemini).
    pub thinking_budget_tokens: u32,
    pub connect_timeout: Duration,
    /// A streaming answer that sends nothing for this long after its first byte ends with
    /// a retryable `ModelUnavailable` (default 60 s).
    pub idle_timeout: Duration,
    /// Longer allowance before the first byte of the body: reasoning models and local
    /// servers loading a model can be silent for minutes (default 300 s).
    pub first_byte_timeout: Duration,
    /// Which local server an `OpenAiCompatible` endpoint is, for its thinking switch.
    /// `Unknown` (default) sends nothing server-specific. See [`detect_server_family`].
    pub server_family: ServerFamily,
    /// Where pictures in a request are read (#2053). `None`: a request with a picture fails.
    pub images: Option<Arc<dyn crate::pictures::ImageSource>>,
}

/// The server behind an OpenAI-compatible endpoint. Only matters for switching thinking on
/// or off, which each family spells differently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerFamily {
    /// llama.cpp `llama-server`: `chat_template_kwargs.enable_thinking`.
    LlamaCpp,
    /// vLLM (and SGLang-style servers): `chat_template_kwargs.enable_thinking`.
    Vllm,
    /// Ollama: top-level `think`.
    Ollama,
    /// LM Studio: no request-level switch; nothing extra is sent.
    LmStudio,
    /// Strata (a local inference server): reads `chat_template_kwargs.enable_thinking` and
    /// answers `GET /props` like `llama-server`.
    Strata,
    #[default]
    Unknown,
}

impl ServerFamily {
    /// From the `owned_by` field of `GET /v1/models` entries.
    pub fn from_owned_by(owned_by: &str) -> Self {
        match owned_by.to_ascii_lowercase().as_str() {
            "llamacpp" | "llama.cpp" | "llama-server" => Self::LlamaCpp,
            "vllm" => Self::Vllm,
            "organization_owner" => Self::LmStudio,
            "strata" => Self::Strata,
            "library" | "ollama" => Self::Ollama,
            _ => Self::Unknown,
        }
    }
}

/// Best-effort guess of an OpenAI-compatible server's family: `GET {base}/models` and its
/// `owned_by`, else Ollama's native `GET /api/version`. Any failure is `Unknown`. Bounded to
/// 3 s in total so loading a model is never held up; other provider kinds return `Unknown`
/// without a request.
pub async fn detect_server_family(cfg: &ProviderConfig) -> ServerFamily {
    if cfg.kind != ProviderKind::OpenAiCompatible {
        return ServerFamily::Unknown;
    }
    tokio::time::timeout(Duration::from_secs(3), probe_family(cfg))
        .await
        .unwrap_or(ServerFamily::Unknown)
}

async fn probe_family(cfg: &ProviderConfig) -> ServerFamily {
    let Ok(base) = cfg.base_url() else {
        return ServerFamily::Unknown;
    };
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(3))
        .redirect(crate::endpoint::same_origin_redirects())
        .build()
    else {
        return ServerFamily::Unknown;
    };
    let get = |url: String| {
        let mut rb = client.get(url);
        if let Some(k) = &cfg.api_key {
            rb = rb.bearer_auth(k.expose());
        }
        rb
    };
    if let Ok(r) = get(format!("{base}/models")).send().await
        && r.status().is_success()
        && let Ok(b) = r.bytes().await
        && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b)
        && let Some(owner) = v["data"]
            .as_array()
            .and_then(|a| a.iter().find_map(|m| m["owned_by"].as_str()))
    {
        let f = ServerFamily::from_owned_by(owner);
        if f != ServerFamily::Unknown {
            return f;
        }
    }
    let root = base.strip_suffix("/v1").unwrap_or(&base);
    if let Ok(r) = get(format!("{root}/api/version")).send().await
        && r.status().is_success()
        && let Ok(b) = r.bytes().await
        && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b)
        && v["version"].is_string()
    {
        return ServerFamily::Ollama;
    }
    // Strata asks for the key on `/v1/models` but not on `/health`, which names the service,
    // so a Strata server that needs a key is still recognised before one is entered.
    if let Ok(r) = client.get(format!("{root}/health")).send().await
        && r.status().is_success()
        && let Ok(b) = r.bytes().await
        && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b)
        && v["service"].as_str() == Some("strata")
    {
        return ServerFamily::Strata;
    }
    ServerFamily::Unknown
}

impl ProviderConfig {
    pub fn new(provider_id: impl Into<String>, kind: ProviderKind) -> Self {
        Self {
            provider_id: provider_id.into(),
            kind,
            base_url: None,
            api_key: None,
            reasoning: ReasoningPolicy::default(),
            thinking_budget_tokens: 2048,
            connect_timeout: Duration::from_secs(15),
            idle_timeout: Duration::from_secs(60),
            first_byte_timeout: Duration::from_secs(300),
            server_family: ServerFamily::Unknown,
            images: None,
        }
    }

    pub fn with_images(mut self, images: Arc<dyn crate::pictures::ImageSource>) -> Self {
        self.images = Some(images);
        self
    }

    /// Stream timeouts: before the first body byte, and between bytes after that.
    pub fn with_stream_timeouts(mut self, first_byte: Duration, idle: Duration) -> Self {
        self.first_byte_timeout = first_byte;
        self.idle_timeout = idle;
        self
    }

    pub fn with_server_family(mut self, family: ServerFamily) -> Self {
        self.server_family = family;
        self
    }

    pub fn with_base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = Some(url.into());
        self
    }

    pub fn with_key(mut self, key: Secret) -> Self {
        self.api_key = Some(key);
        self
    }

    /// Loads the key from the keychain (`provider/<provider_id>`). A missing key for a
    /// hosted provider is `ModelUnavailable` with `AddProviderKey`.
    ///
    /// Blocking: from async code use [`with_key_from_async`](Self::with_key_from_async)
    /// (the Linux keychain backend panics inside a Tokio runtime).
    pub fn with_key_from(self, store: &dyn SecretStore) -> Result<Self, CoreError> {
        let key = store.get(&SecretId::provider(&self.provider_id));
        self.apply_key(key)
    }

    /// [`with_key_from`](Self::with_key_from) for async callers (runs on the blocking pool).
    pub async fn with_key_from_async(self, store: &AsyncSecrets) -> Result<Self, CoreError> {
        let key = store.get(SecretId::provider(&self.provider_id)).await;
        self.apply_key(key)
    }

    fn apply_key(
        mut self,
        key: Result<Option<Secret>, dn_secrets::SecretError>,
    ) -> Result<Self, CoreError> {
        let key = key.map_err(|e| {
            unavailable(
                "Couldn't read the API key from the system keychain.",
                format!("{}: {e}", self.provider_id),
                vec![RecoveryAction::AddProviderKey],
            )
        })?;
        if key.is_none() && self.kind.requires_key() {
            return Err(missing_key(&self.provider_id));
        }
        self.api_key = key;
        Ok(self)
    }

    /// The API base URL without a trailing `/`. For `OpenAiCompatible` it must pass
    /// [`crate::check_server_url`] (https, or http only for local hosts).
    pub(crate) fn base_url(&self) -> Result<String, CoreError> {
        if self.kind == ProviderKind::OpenAiCompatible
            && let Some(raw) = self.base_url.as_deref()
        {
            return crate::endpoint::check_server_url(raw)
                .map(|u| u.as_str().trim_end_matches('/').to_string())
                .map_err(|e| {
                    unavailable(
                        e.0.clone(),
                        format!("{}: server URL refused: {e}", self.provider_id),
                        vec![],
                    )
                });
        }
        self.base_url
            .as_deref()
            .or(self.kind.default_base_url())
            .map(|u| u.trim_end_matches('/').to_string())
            .ok_or_else(|| {
                unavailable(
                    format!("Set the server URL for {}.", self.provider_id),
                    format!(
                        "{}: OpenAI-compatible provider without base_url",
                        self.provider_id
                    ),
                    vec![],
                )
            })
    }
}

pub(crate) fn missing_key(provider_id: &str) -> CoreError {
    unavailable(
        format!("Add an API key for {provider_id} to use its models."),
        format!("{provider_id}: no API key configured"),
        vec![RecoveryAction::AddProviderKey],
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    /// Provider-reported methods, e.g. Gemini `generateContent` / `embedContent`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<String>,
    /// Whether the server says the model makes tool calls; `None` when it doesn't say.
    /// Only OpenAI-compatible servers fill it (Ollama, LM Studio, llama.cpp server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<bool>,
    /// Whether the server says the model is an embedding model (`None`: it doesn't say).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding: Option<bool>,
    /// Whether the server says the model reads pictures; `None` when it doesn't say. Only
    /// Ollama fills it, from `/api/show`'s `capabilities` (#2079).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    /// Ollama only: whether it runs the model on another host (its cloud), from
    /// `/api/show`'s `remote_host` / `remote_model`. `None` when that couldn't be read
    /// (ADR-0022 §4a: such a model counts as cloud).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_remotely: Option<bool>,
    /// The thinking levels Almend sends for this model, lowest first (`thinking_levels`).
    /// Empty: no thinking control.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thinking_levels: Vec<ThinkingLevel>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCaps {
    pub chat: bool,
    pub tools: bool,
    pub vision: bool,
    pub reasoning: bool,
    pub embedding: bool,
    pub context_window: Option<u32>,
    /// The thinking levels Almend sends for this model, lowest first. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thinking_levels: Vec<ThinkingLevel>,
}

/// A BYOK provider: streams chat (via [`ChatModel`]) and can check itself.
pub trait ProviderAdapter: ChatModel {
    fn provider_id(&self) -> &str;
    fn kind(&self) -> ProviderKind;
    /// Checks the key/endpoint with a cheap authenticated call.
    fn validate(&self) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move { self.list_models().await.map(|_| ()) })
    }
    fn list_models(&self) -> BoxFuture<'_, Result<Vec<ModelInfo>, CoreError>>;
    /// What a model can do. Uses provider metadata where it exists, otherwise the model id.
    fn probe_capabilities<'a>(
        &'a self,
        model_id: &'a str,
    ) -> BoxFuture<'a, Result<ModelCaps, CoreError>> {
        Box::pin(async move {
            let models = self.list_models().await?;
            let info = models.iter().find(|m| m.id == model_id);
            if info.is_none() && self.kind() != ProviderKind::OpenAiCompatible {
                return Err(unavailable(
                    format!("{} doesn't offer `{model_id}`.", self.provider_id()),
                    format!(
                        "{}: model `{model_id}` not in list_models",
                        self.provider_id()
                    ),
                    vec![],
                ));
            }
            Ok(guess_caps(self.kind(), model_id, info))
        })
    }
}

/// Whether a provider's model reads pictures: the same rule as [`ModelCaps::vision`] from
/// [`ProviderAdapter::probe_capabilities`], for callers without a model list (#2053).
/// `reported` is what an OpenAI-compatible server said when its models were listed
/// ([`ModelInfo::vision`]).
pub fn reads_pictures(kind: ProviderKind, model_id: &str, reported: Option<bool>) -> bool {
    guess_caps(kind, model_id, None).chat && vision(kind, &model_id.to_ascii_lowercase(), reported)
}

/// Whether a chat model reads pictures. `m` is its id in lower case; `reported` is what an
/// OpenAI-compatible server says (other providers don't).
fn vision(kind: ProviderKind, m: &str, reported: Option<bool>) -> bool {
    match kind {
        ProviderKind::Anthropic | ProviderKind::Gemini => true,
        ProviderKind::OpenAi => match crate::policy::openai_listed(m) {
            Some(row) => row.3,
            None => {
                crate::policy::warn_unlisted(m);
                m.starts_with("gpt-4o")
                    || m.starts_with("gpt-4.1")
                    || m.starts_with("gpt-5")
                    || (m.starts_with('o')
                        && !["o1-mini", "o1-preview", "o3-mini"]
                            .iter()
                            .any(|t| m.starts_with(t)))
            }
        },
        ProviderKind::OpenAiCompatible => match reported {
            // The server says (Ollama's `/api/show`).
            Some(v) => v,
            // It doesn't: the name is all there is to go by.
            None => ["vision", "llava", "-vl", "gemma3"]
                .iter()
                .any(|k| m.contains(k)),
        },
        // Pictures aren't sent to Kimi yet (`pictures::load` refuses them).
        ProviderKind::Moonshot => false,
    }
}

pub(crate) fn guess_caps(
    kind: ProviderKind,
    model_id: &str,
    info: Option<&ModelInfo>,
) -> ModelCaps {
    let m = model_id.to_ascii_lowercase();
    let embedding = match info.and_then(|i| i.embedding) {
        Some(e) => e,
        None => {
            m.contains("embed")
                || info.is_some_and(|i| i.methods.iter().any(|x| x == "embedContent"))
        }
    };
    let chat = !embedding
        && ![
            "tts",
            "whisper",
            "dall-e",
            "moderation",
            "imagen",
            "transcribe",
        ]
        .iter()
        .any(|k| m.contains(k));
    let vision = chat && vision(kind, &m, info.and_then(|i| i.vision));
    // Hosted providers support tool calls on every chat model. An OpenAI-compatible server
    // supports them only when it says so: a model it says nothing about isn't assumed to.
    let tools = match kind {
        ProviderKind::OpenAiCompatible => chat && info.and_then(|i| i.tool_calls) == Some(true),
        _ => chat,
    };
    ModelCaps {
        chat,
        tools,
        vision,
        reasoning: chat && crate::policy::reasons(kind, model_id),
        embedding,
        context_window: info.and_then(|i| i.context_window),
        thinking_levels: if chat {
            crate::thinking::thinking_levels(kind, model_id)
        } else {
            vec![]
        },
    }
}

/// Builds the adapter for `cfg.kind`.
pub fn build(cfg: ProviderConfig) -> Result<Arc<dyn ProviderAdapter>, CoreError> {
    if cfg.kind.requires_key() && cfg.api_key.is_none() {
        return Err(missing_key(&cfg.provider_id));
    }
    let client = reqwest::Client::builder()
        .connect_timeout(cfg.connect_timeout)
        .redirect(crate::endpoint::same_origin_redirects())
        .build()
        .map_err(|e| unavailable("Couldn't start the HTTP client.", e.to_string(), vec![]))?;
    let base = cfg.base_url()?;
    let inner = Arc::new(Inner {
        cfg,
        client,
        base,
        limits: Default::default(),
    });
    Ok(match inner.cfg.kind {
        ProviderKind::OpenAi | ProviderKind::OpenAiCompatible | ProviderKind::Moonshot => {
            Arc::new(openai::OpenAi(inner))
        }
        ProviderKind::Anthropic => Arc::new(anthropic::Anthropic(inner)),
        ProviderKind::Gemini => Arc::new(gemini::Gemini(inner)),
    })
}

/// Shared state of every adapter.
#[derive(Debug)]
pub(crate) struct Inner {
    pub cfg: ProviderConfig,
    pub client: reqwest::Client,
    pub base: String,
    /// Context sizes found per model (`crate::limits`); only known ones are kept.
    pub limits: std::sync::Mutex<std::collections::HashMap<String, dn_core::chat::ModelLimits>>,
}

impl Inner {
    pub fn id(&self) -> &str {
        &self.cfg.provider_id
    }

    pub fn key(&self) -> Option<&str> {
        self.cfg.api_key.as_ref().map(Secret::expose)
    }

    pub fn cached_limit(&self, model_id: &str) -> Option<dn_core::chat::ModelLimits> {
        self.limits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(model_id)
            .copied()
    }

    pub fn cache_limit(&self, model_id: &str, l: dn_core::chat::ModelLimits) {
        self.limits
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(model_id.to_owned(), l);
    }

    /// The model id this request targets. A ref for another provider is an error, never a
    /// silent re-route. So is a LoRA adapter (#589): providers can't apply one, and answering
    /// without it would be a silent fallback.
    pub fn model_id(&self, req: &ChatRequest) -> Result<String, CoreError> {
        if let Some(a) = &req.adapter {
            return Err(unavailable(
                "Adapters work only with local models. Detach it to use this model.",
                format!("{}: request names adapter `{}`", self.cfg.provider_id, a.id),
                vec![],
            ));
        }
        match &req.model {
            ModelRef::Byok {
                provider_id,
                model_id,
            }
            | ModelRef::Remote {
                endpoint_id: provider_id,
                model_id,
            } if provider_id == &self.cfg.provider_id => Ok(model_id.clone()),
            other => Err(unavailable(
                "This model isn't served by the selected provider.",
                format!("{}: got request for `{other}`", self.cfg.provider_id),
                vec![],
            )),
        }
    }
}

/// The text parts of a message. Pictures are checked by [`crate::pictures::load`] (only a
/// person's message may carry them) and sent by [`crate::pictures::user_parts`].
pub(crate) fn text_of(parts: &[ContentPart]) -> String {
    let mut out = String::new();
    for p in parts {
        if let ContentPart::Text { text } = p {
            out.push_str(text);
        }
    }
    out
}
