//! Provider-neutral chat request and streaming events (ADR-0003). Local backends and
//! BYOK providers both speak these types, so agents never know which one answered.

use crate::model::ModelRef;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text {
        text: String,
    },
    /// Image bytes referenced by attachment id (bytes live in the store, not in the message).
    Image {
        attachment_id: String,
        mime_type: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    pub arguments: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChatMessage {
    pub role: Role,
    pub content: Vec<ContentPart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// Set when `role == Tool`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// The web pages the model's own search cited for this answer (#369), on an assistant
    /// message. Untrusted: see [`WebCitation`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub web_citations: Vec<WebCitation>,
    /// Google's Search Suggestions for an answer Gemini grounded with Google Search
    /// (`searchEntryPoint.renderedContent`, HTML and CSS), kept unchanged because Google's
    /// terms require showing them with the answer (ADR-0020 §7, #707). Third-party markup:
    /// shown only in the sandboxed frame, never in the app's own page, and never sent to a
    /// model. At most [`MAX_SEARCH_SUGGESTIONS`] bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_suggestions: Option<String>,
    /// What the provider that wrote this assistant turn needs back on the same turn's
    /// continuation (Anthropic's signed thinking blocks). In memory only: never stored,
    /// exported or serialized, and read only by the provider and model that made it.
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub provider_state: Option<ProviderState>,
}

/// See [`ChatMessage::provider_state`].
#[derive(Clone, Default, PartialEq)]
pub struct ProviderState {
    pub provider_id: String,
    pub model_id: String,
    pub data: serde_json::Value,
}

/// Redacted: the provider, the model and the size of the data, never the data itself.
impl std::fmt::Debug for ProviderState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderState")
            .field("provider_id", &self.provider_id)
            .field("model_id", &self.model_id)
            .field("data_bytes", &self.data.to_string().len())
            .finish()
    }
}

/// The largest [`ChatMessage::search_suggestions`] kept (64 KiB); a larger one is refused.
pub const MAX_SEARCH_SUGGESTIONS: usize = 64 * 1024;

impl ChatMessage {
    pub fn text(role: Role, text: impl Into<String>) -> Self {
        Self {
            role,
            content: vec![ContentPart::Text { text: text.into() }],
            tool_calls: vec![],
            tool_call_id: None,
            web_citations: vec![],
            search_suggestions: None,
            provider_state: None,
        }
    }
}

/// A web page a model's own search cited (ADR-0020 §6–7, #369): Anthropic's web search,
/// OpenAI's search models, Gemini's grounding.
///
/// **Untrusted.** `title` and `cited_text` come from web pages, and the provider already
/// put the search results into the model's context without passing the earlier codebase's untrusted-text
/// format. When either is shown, or given to a model again, it goes through
/// [`crate::untrusted::block`]; `url` is shown as text and opened only through the app's
/// link confirmation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct WebCitation {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The passage the answer relied on, when the provider gives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cited_text: Option<String>,
}

/// Lets the model run the provider's own web search during this call (ADR-0020 §6–7,
/// #369). Only set when the person chose "Use <provider>'s search" in Settings; a model or
/// provider that can't search refuses the request with a clear error rather than answering
/// without searching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct NativeWebSearch {
    /// The most searches the model may run in this call.
    pub max_uses: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    pub input_schema: serde_json::Value,
}

/// A tool's input schema as a hosted provider takes it, and as its size is counted. Anthropic
/// and OpenAI's strict mode refuse a top-level `oneOf` or `anyOf`, so when the top level also
/// lists its `properties` the alternatives are dropped; nothing else changes. The tools that
/// use them (the artifact tools) list every property and their always-required ones at the top
/// level and check the rest when the call arrives. The local grammar is built from the full
/// schema, not from this.
pub fn flat_schema(schema: &serde_json::Value) -> serde_json::Value {
    let mut out = schema.clone();
    if let Some(o) = out.as_object_mut()
        && o.contains_key("properties")
    {
        o.remove("oneOf");
        o.remove("anyOf");
    }
    out
}

/// Whether the model should think before answering (port of the earlier codebase's caller-tagged policy).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Reasoning {
    /// Decide from `caller` (prose-for-the-user callers keep thinking on).
    #[default]
    Auto,
    On,
    /// Think, but briefly: the work is mostly writing a long artifact, and reasoning shares
    /// the output limit with it. A backend with effort levels asks for its lowest.
    Low,
    Off,
}

/// How hard a model thinks, as the person picks it per chat (ADR-0003: one request type
/// for every backend). Each backend lists the levels it really sends for a model; a level
/// outside that list is refused, never changed quietly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Max,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChatRequest {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub model: ModelRef,
    pub messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// JSON Schema the output must satisfy (constrained decoding where supported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(type = "unknown"))]
    pub response_schema: Option<serde_json::Value>,
    #[serde(default)]
    pub reasoning: Reasoning,
    /// Dotted id of the code path making the call, e.g. `chat.reply`, `artifact.update`.
    pub caller: String,
    /// `messages[..n]` stay byte for byte the same from one turn to the next (the context
    /// assembler's stable prefix, ADR-0020 §2.3): a provider may cache through them (§6).
    /// `None`: nothing is known to be stable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_prefix: Option<u32>,
    /// The LoRA adapter to answer with, and its strength (#589). It must be one the loaded
    /// model was loaded with, and so trained on that model's pinned base: `dn-inference`
    /// refuses any other, and every backend that can't apply adapters refuses the request.
    /// `None`: the model as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<AdapterRef>,
    /// The provider's own web search, when the person chose it (#369). `None`: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_web_search: Option<NativeWebSearch>,
    /// The thinking level the person chose for this chat. `Some` is used as it is, over
    /// `reasoning` and any caller policy. `None`: `reasoning` decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingLevel>,
}

/// An adapter on a [`ChatRequest`] (#589).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AdapterRef {
    /// The adapter's id in the adapter catalogue.
    pub id: String,
    /// Its strength, 0 to [`AdapterRef::MAX_SCALE`] (1.0 is as trained).
    pub scale: f32,
}

impl AdapterRef {
    pub const MAX_SCALE: f32 = 1.5;

    /// Whether the strength is a number in 0 to [`AdapterRef::MAX_SCALE`].
    pub fn scale_ok(&self) -> bool {
        (0.0..=Self::MAX_SCALE).contains(&self.scale)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    Stop,
    Length,
    ToolCalls,
    Cancelled,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Usage {
    /// The whole prompt, cached tokens included.
    pub input_tokens: u32,
    pub output_tokens: u32,
    /// Of `input_tokens`, those served from a cache (llama.cpp prefix or slot reuse, a
    /// provider's prompt cache). ADR-0020 §6, §8.
    #[serde(default)]
    pub cached_input_tokens: u32,
    /// Of `input_tokens`, those written to a provider's prompt cache.
    #[serde(default)]
    pub cache_write_tokens: u32,
    /// Tokens a draft model proposed (speculative decoding); 0 without one.
    #[serde(default)]
    pub draft_tokens: u32,
    /// Of `draft_tokens`, those the model accepted.
    #[serde(default)]
    pub draft_accepted_tokens: u32,
    /// Of `output_tokens`, those the model spent reasoning (a local model's thinking or
    /// analysis channel). 0 when there was none, or when the backend doesn't report it.
    #[serde(default)]
    pub reasoning_tokens: u32,
    /// Milliseconds a local model spent reading the prompt it did not already have cached.
    /// 0 when the backend doesn't report it (providers). ADR-0003 Amendment C.
    #[serde(default)]
    pub prompt_ms: u32,
    /// Milliseconds a local model spent writing the answer, reasoning included; 0 as above.
    #[serde(default)]
    pub gen_ms: u32,
    /// The thinking level the call was actually sent with (ADR-0020 §6), so each answer can
    /// say it. `None`: the model has no levels, or the backend doesn't report one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<ThinkingLevel>,
}

impl Usage {
    /// Adds another call's usage (a run sums its model calls).
    pub fn add(&mut self, o: &Usage) {
        self.input_tokens += o.input_tokens;
        self.output_tokens += o.output_tokens;
        self.cached_input_tokens += o.cached_input_tokens;
        self.cache_write_tokens += o.cache_write_tokens;
        self.draft_tokens += o.draft_tokens;
        self.draft_accepted_tokens += o.draft_accepted_tokens;
        self.reasoning_tokens += o.reasoning_tokens;
        self.prompt_ms = self.prompt_ms.saturating_add(o.prompt_ms);
        self.gen_ms = self.gen_ms.saturating_add(o.gen_ms);
        // A run's level is the highest any of its calls was sent with (a continuation
        // that couldn't think doesn't lower it).
        self.thinking = self.thinking.max(o.thinking);
    }
}

/// One item of a streamed response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    TextDelta {
        text: String,
    },
    ReasoningDelta {
        text: String,
    },
    ToolCall {
        call: ToolCall,
    },
    /// The model is writing a tool call that hasn't closed yet: `bytes` of its arguments so
    /// far. Names and sizes only, never argument text (ADR-0003 amendment B). A backend that
    /// reads a call whole doesn't send it; it is for showing that a long call is under way.
    ToolCallProgress {
        name: String,
        bytes: u32,
    },
    /// The model wrote a tool call that can't run, and nothing of it did (ADR-0003 Amendment D).
    /// The step still ends with `Done`; the agent loop tells the model why and lets it write
    /// the call again a few times before the turn fails.
    ToolCallRefused {
        reason: ToolCallRefusal,
        /// How many bytes the call was, as written.
        bytes: u32,
        /// For an unreadable call: the byte where its JSON stopped making sense, if known.
        /// Numbers only, so the model can be told where without the call being sent back.
        stopped_at: Option<u32>,
        /// The function the call named, when it could be read and is a plain name (letters,
        /// digits, `_ . -`, up to 64). Unchecked: the agent loop only uses it if it is a tool
        /// that was offered.
        tool: Option<String>,
    },
    /// Pages the provider's own search cited (#369); an adapter sends them when it has them
    /// (with the text, or at the end). Collected onto the assistant message.
    WebCitations {
        citations: Vec<WebCitation>,
    },
    /// The provider's own search ran for this answer, whether or not it cited anything (an
    /// adapter sends it as soon as it sees the search happen). The chat has then read
    /// content from outside (ADR-0033 §3.5).
    WebSearchRan,
    /// Google's Search Suggestions for a grounded Gemini answer (#707): see
    /// [`ChatMessage::search_suggestions`].
    SearchSuggestions {
        html: String,
    },
    /// The [`ChatMessage::provider_state`] of this assistant turn. Its content is never
    /// serialized.
    ProviderState {
        #[serde(skip)]
        #[cfg_attr(feature = "ts", ts(skip))]
        state: ProviderState,
    },
    Done {
        finish_reason: FinishReason,
        usage: Usage,
    },
}

/// Why a tool call the model wrote was not run (ADR-0003 Amendment D).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ToolCallRefusal {
    /// The call was written whole but isn't valid: its JSON ended early or didn't parse.
    Unreadable,
    /// The answer ended in the middle of the call.
    CutOff,
}

impl ToolCallRefusal {
    /// What the person is told when the turn fails because of it.
    pub fn plain(self) -> &'static str {
        match self {
            Self::Unreadable => {
                "The model wrote a tool call that could not be read, so nothing ran."
            }
            Self::CutOff => "The answer ended in the middle of a tool call, so nothing ran.",
        }
    }

    /// What the model is told, so it can write the call again: the reason and where it went
    /// wrong, in numbers. The call itself is not sent back.
    pub fn for_model(self, bytes: u32, stopped_at: Option<u32>, tool: Option<&str>) -> String {
        let of = tool.map(|t| format!(" to `{t}`")).unwrap_or_default();
        match (self, stopped_at) {
            (Self::Unreadable, Some(at)) if at >= bytes => format!(
                "Not run: your last tool call{of} ({bytes} bytes) could not be read: its JSON \
                 ended early, with a bracket, brace or string still open, so none of it ran. Write \
                 the call again, complete and valid."
            ),
            (Self::Unreadable, Some(at)) => format!(
                "Not run: your last tool call{of} ({bytes} bytes) could not be read: its JSON \
                 stopped making sense at byte {at}, so none of it ran. Write the call again, complete \
                 and valid."
            ),
            (Self::Unreadable, None) => format!(
                "Not run: your last tool call{of} ({bytes} bytes) could not be read as JSON, so \
                 none of it ran. Write the call again, complete and valid."
            ),
            (Self::CutOff, _) => format!(
                "Not run: your last answer ended in the middle of a tool call{of}, after {bytes} \
                 bytes of it, so none of it ran. Write the call again, complete and valid."
            ),
        }
    }
}

/// Stream of events for one chat call.
pub type EventStream = std::pin::Pin<
    Box<dyn futures_core::Stream<Item = Result<StreamEvent, crate::CoreError>> + Send>,
>;

/// Where a model's context size comes from (ADR-0020 §2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LimitSource {
    /// The context a local model was loaded with.
    Loaded,
    /// The provider or server reported it for this model.
    Provider,
    /// the earlier codebase's table of published sizes.
    Published,
    /// The person set it for this model.
    User,
}

/// How much a model reads at once (ADR-0020 §2). `None`: nobody knows, and the runtime
/// fails the turn with a way to set it; it never guesses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelLimits {
    /// The whole context in tokens: input and output together.
    pub context_tokens: Option<u32>,
    pub source: Option<LimitSource>,
}

impl ModelLimits {
    /// A known size and where it came from.
    pub fn known(context_tokens: u32, source: LimitSource) -> Self {
        Self {
            context_tokens: Some(context_tokens),
            source: Some(source),
        }
    }
}

/// A boxed future, for the trait's async methods.
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Anything that can answer a [`ChatRequest`]: a local backend (`dn-inference`) or a
/// remote/BYOK provider (`dn-providers`). The agent loop (`dn-agent`) only sees this trait.
/// Dropping the stream cancels the call.
pub trait ChatModel: Send + Sync {
    fn chat(&self, req: ChatRequest) -> EventStream;

    /// How much `model` reads at once (ADR-0020 §2). A remote adapter serves several
    /// models, so it's asked per model. The default: unknown.
    fn limits<'a>(&'a self, _model: &'a ModelRef) -> BoxFuture<'a, ModelLimits> {
        Box::pin(async { ModelLimits::default() })
    }

    /// The exact number of input tokens `req` takes with this model's own tokenizer and
    /// template, when the backend can count it (a local model). `None`: it can't, and the
    /// runtime estimates and says so (ADR-0020 §2.1).
    fn count_tokens(&self, _req: &ChatRequest) -> Option<Result<u32, crate::CoreError>> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn provider_state_never_leaves_memory() {
        let state = super::ProviderState {
            provider_id: "anthropic".into(),
            model_id: "m".into(),
            data: serde_json::json!([{"type": "thinking", "thinking": "secret plan"}]),
        };
        let ev = super::StreamEvent::ProviderState {
            state: state.clone(),
        };
        assert_eq!(
            serde_json::to_string(&ev).unwrap(),
            r#"{"type":"provider_state"}"#
        );
        let mut m = super::ChatMessage::text(super::Role::Assistant, "hi");
        m.provider_state = Some(state);
        assert!(!serde_json::to_string(&m).unwrap().contains("secret"));
        let debug = format!("{m:?}");
        assert!(
            !debug.contains("secret") && debug.contains("data_bytes"),
            "{debug}"
        );
    }

    #[test]
    fn usage_without_a_thinking_level_still_reads_and_writes_the_same() {
        let old = r#"{"input_tokens":5,"output_tokens":7,"cached_input_tokens":0,"cache_write_tokens":0,"draft_tokens":0,"draft_accepted_tokens":0,"reasoning_tokens":0}"#;
        let u: super::Usage = serde_json::from_str(old).unwrap();
        assert_eq!(u.thinking, None);
        assert_eq!((u.prompt_ms, u.gen_ms), (0, 0));
        assert_eq!(
            serde_json::to_string(&u).unwrap(),
            old.replace(
                r#""reasoning_tokens":0}"#,
                r#""reasoning_tokens":0,"prompt_ms":0,"gen_ms":0}"#
            )
        );
        let with = super::Usage {
            thinking: Some(super::ThinkingLevel::High),
            ..u
        };
        let json = serde_json::to_string(&with).unwrap();
        assert!(json.ends_with(r#""thinking":"high"}"#), "{json}");
        assert_eq!(serde_json::from_str::<super::Usage>(&json).unwrap(), with);
    }

    #[test]
    fn a_run_sums_the_time_its_calls_spent_reading_and_writing() {
        let call = |p, g| super::Usage {
            prompt_ms: p,
            gen_ms: g,
            ..Default::default()
        };
        let mut run = call(100, 2000);
        run.add(&call(40, 500));
        assert_eq!((run.prompt_ms, run.gen_ms), (140, 2500));
        run.add(&call(u32::MAX, u32::MAX));
        assert_eq!((run.prompt_ms, run.gen_ms), (u32::MAX, u32::MAX));
    }

    #[test]
    fn a_run_keeps_the_highest_thinking_level_of_its_calls() {
        use super::{ThinkingLevel::*, Usage};
        let mut run = Usage::default();
        for l in [Some(High), Some(Off), None] {
            run.add(&Usage {
                thinking: l,
                ..Usage::default()
            });
        }
        assert_eq!(run.thinking, Some(High));
    }

    #[test]
    fn thinking_level_is_optional_and_lowercase() {
        let r: super::ChatRequest = serde_json::from_value(serde_json::json!({
            "model": "local:m", "messages": [], "caller": "chat.reply"
        }))
        .unwrap();
        assert_eq!(r.thinking, None);
        assert!(serde_json::to_value(&r).unwrap().get("thinking").is_none());
        let l: super::ThinkingLevel = serde_json::from_value(serde_json::json!("max")).unwrap();
        assert_eq!(l, super::ThinkingLevel::Max);
        // An unknown level is refused, never read as some other level.
        assert!(
            serde_json::from_value::<super::ThinkingLevel>(serde_json::json!("xhigh")).is_err()
        );
        assert!(
            serde_json::from_value::<super::ChatRequest>(serde_json::json!({
                "model": "local:m", "messages": [], "caller": "chat.reply", "thinking": "turbo"
            }))
            .is_err()
        );
    }

    #[test]
    fn flat_schema_drops_the_alternatives_and_keeps_the_rest() {
        let s = serde_json::json!({"type":"object","properties":{"a":{"type":"string"}},
            "required":["a"],"oneOf":[{"required":["a"]}]});
        let f = super::flat_schema(&s);
        assert!(f.get("oneOf").is_none());
        assert_eq!(f["required"], serde_json::json!(["a"]));
        assert_eq!(f["properties"], s["properties"]);
        let plain = serde_json::json!({"type":"object","properties":{"a":{"type":"string"}}});
        assert_eq!(super::flat_schema(&plain), plain);
    }

    use super::*;

    #[test]
    fn a_request_without_an_adapter_reads_and_writes_as_before() {
        let old = r#"{"model":"local:m","messages":[],"reasoning":"auto","caller":"t"}"#;
        let req: ChatRequest = serde_json::from_str(old).unwrap();
        assert_eq!(req.adapter, None);
        assert!(!serde_json::to_string(&req).unwrap().contains("adapter"));
    }

    #[test]
    fn an_adapter_strength_is_a_number_in_range() {
        let a = |scale| AdapterRef {
            id: "a".into(),
            scale,
        };
        for ok in [0.0, 1.0, AdapterRef::MAX_SCALE] {
            assert!(a(ok).scale_ok(), "{ok}");
        }
        for bad in [-0.1, 1.51, f32::NAN, f32::INFINITY] {
            assert!(!a(bad).scale_ok(), "{bad}");
        }
    }

    /// Messages and requests stored or sent before #369 have no citations and no native
    /// search: they read as none and off, and those fields aren't written when empty.
    #[test]
    fn web_search_fields_default_to_none_and_stay_out_of_old_shapes() {
        let m: ChatMessage =
            serde_json::from_value(serde_json::json!({"role": "assistant", "content": []}))
                .unwrap();
        assert!(m.web_citations.is_empty());
        let v = serde_json::to_value(ChatMessage::text(Role::User, "hi")).unwrap();
        assert!(v.get("web_citations").is_none());

        let r: ChatRequest = serde_json::from_value(serde_json::json!({
            "model": "local:x", "messages": [], "caller": "chat.reply"
        }))
        .unwrap();
        assert_eq!(r.native_web_search, None);
        assert!(
            serde_json::to_value(&r)
                .unwrap()
                .get("native_web_search")
                .is_none()
        );

        let e = StreamEvent::WebCitations {
            citations: vec![WebCitation {
                url: "https://example.org/".into(),
                title: Some("Example".into()),
                cited_text: None,
            }],
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "web_citations");
        assert_eq!(serde_json::from_value::<StreamEvent>(v).unwrap(), e);
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::ToolCallRefusal::*;

    #[test]
    fn the_note_to_the_model_says_where_in_numbers_and_never_quotes_the_call() {
        let early = Unreadable.for_model(900, Some(900), None);
        assert!(
            early.contains("900 bytes") && early.contains("ended early"),
            "{early}"
        );
        let mid = Unreadable.for_model(900, Some(412), Some("artifact_create"));
        assert!(
            mid.contains("byte 412") && mid.contains("to `artifact_create`"),
            "{mid}"
        );
        let unknown = Unreadable.for_model(900, None, None);
        assert!(
            unknown.contains("900 bytes") && !unknown.contains("byte 0"),
            "{unknown}"
        );
        let cut = CutOff.for_model(55, Some(55), Some("artifact_create"));
        assert!(
            cut.contains("55 bytes") && cut.contains("middle of a tool call"),
            "{cut}"
        );
    }
}
