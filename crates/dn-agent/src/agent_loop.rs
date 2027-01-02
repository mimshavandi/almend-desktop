//! The agent loop (T-AGT-02, ADR-0005): model → tool calls → results → model, until the
//! model answers without tools, the step limit is hit, or the run is cancelled.
//!
//! Stuck caps (#513), each a stop that says why in plain words ([`RunOutcome::stop_note`]):
//! - the same tool call (same tool, same arguments) asked for [`LoopConfig::max_identical_calls`]
//!   times in one run: that call doesn't run, and the run stops. The call before it doesn't run
//!   either, but the model gets a result that steers it to something else instead;
//! - a tool that creates (its name has "create") asked for [`LoopConfig::max_near_identical_calls`]
//!   times with the same short arguments and only the text it writes differing: that call doesn't
//!   run, and the run stops. Edits, rewrites and writes to one place are never counted;
//! - [`LoopConfig::max_tool_error_streak`] tool calls in a row came back as errors;
//! - the run took longer than [`LoopConfig::time_limit`]. It's checked between steps, while
//!   the model streams, and between tool calls: a tool that has started is never cut off.

use crate::gen_ai;
use crate::stop_note::{StopNote, minutes};
use crate::{BoxFuture, CancelToken, ToolContext, ToolExecutor, ToolFailure, ToolOutput};
use dn_core::chat::{
    ChatMessage, ChatModel, ChatRequest, ContentPart, EventStream, FinishReason, Reasoning, Role,
    StreamEvent, ToolCall, ToolCallRefusal, Usage,
};
use dn_core::model::ModelRef;
use dn_core::run::{ContextUse, Dropped, RunMeter, RunResult, StopReason};
use dn_core::{CoreError, RecoveryAction};
use tracing::Instrument;

/// The tool that ended a streak of failed calls: its name, the streak length, whether every
/// call was an own tool, and the tool and reason of a refusal of input (when the streak was one).
type StreakHit = (String, u32, bool, Option<(String, String)>);

/// Settings for one run, usually built from an `AgentManifest` + the resolved model.
#[derive(Clone, Debug)]
pub struct LoopConfig {
    pub agent_id: String,
    /// Caller tag for model calls (drives the reasoning policy), e.g. `chat.reply`.
    pub caller: String,
    pub model: ModelRef,
    /// Maximum number of model calls in this run.
    pub max_steps: u32,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    pub reasoning: Reasoning,
    /// The thinking level the person chose for the chat: sent as it is, over `reasoning` and
    /// `low_after_tools`. `None`: `reasoning` decides.
    pub thinking: Option<dn_core::chat::ThinkingLevel>,
    /// Once a step of this run has called a tool whose name starts with one of these, the
    /// later steps ask for [`Reasoning::Low`]: what follows is writing, not deciding. Empty:
    /// the level never changes.
    pub low_after_tools: Vec<String>,
    pub conversation_id: Option<dn_core::Id>,
    /// Stop when the same tool call is asked for this many times in one run (#513). The call
    /// before the last one is not run and answered with a steer, so the model gets one chance.
    pub max_identical_calls: u32,
    /// Stop when a tool that creates (its name has "create") is called this many times in one
    /// run with the same arguments apart from the text it writes: a model making "Meal Plan"
    /// again and again, each page a little different, is stuck as much as one repeating itself
    /// exactly. Edits and writes to one place are not counted: their text is the progress.
    pub max_near_identical_calls: u32,
    /// Stop after this many tool calls in a row came back as errors (#513).
    pub max_tool_error_streak: u32,
    /// How many times in a row the model may be asked to write a tool call again after one
    /// that couldn't run ([`MAX_CALL_RETRIES`]).
    pub max_call_retries: u32,
    /// The run's wall-clock limit (#513); `None` for none.
    pub time_limit: Option<std::time::Duration>,
    /// The most tokens the run may add to the chat (#1252): what it writes plus what its tools
    /// return and the prompt grows by, summed over its steps. The conversation it was given
    /// (the first step's prompt) is not counted, and a step's prompt is not counted again in
    /// the next. `None` for no limit. A run that reaches it stops, keeps what it wrote, and
    /// says so.
    pub max_total_tokens: Option<u64>,
    /// The run belongs to an incognito chat (passed to tools, #510).
    pub incognito: bool,
    /// The provider's own web search, when the person chose it in Settings (#369).
    pub native_web_search: Option<dn_core::chat::NativeWebSearch>,
}

/// Tries the model gets, in a row, to write a tool call again after one that couldn't run.
pub const MAX_CALL_RETRIES: u32 = 2;

/// The default for [`LoopConfig::max_identical_calls`].
pub const MAX_IDENTICAL_CALLS: u32 = 3;
/// The default for [`LoopConfig::max_near_identical_calls`].
pub const MAX_NEAR_IDENTICAL_CALLS: u32 = 4;
/// A text argument longer than this (characters) is the "content" of a call, not what names it.
const LONG_TEXT_CHARS: usize = 200;
/// Argument names that carry what a call writes, however short it is.
const CONTENT_KEYS: [&str; 7] = [
    "content", "text", "body", "doc", "files", "new_str", "old_str",
];
/// What a streamed piece of text is counted as while its step has not reported its usage
/// yet: one token for every four bytes.
const BYTES_PER_TOKEN: u64 = 4;
/// What one image in a tool result counts against the answer limit. The bytes aren't in the
/// message, so this is a flat figure: about what a large image costs on the hosted providers
/// (Anthropic's documented maximum is about 1,600 tokens an image; OpenAI's high detail is
/// 765 for 1024×1024).
const IMAGE_TOKENS: u64 = 1_600;

/// The default for [`LoopConfig::max_tool_error_streak`].
pub const MAX_TOOL_ERROR_STREAK: u32 = 3;

impl LoopConfig {
    pub fn new(agent_id: impl Into<String>, model: ModelRef) -> Self {
        Self {
            agent_id: agent_id.into(),
            caller: "chat.reply".into(),
            model,
            max_steps: 8,
            max_tokens: None,
            temperature: None,
            reasoning: Reasoning::Auto,
            thinking: None,
            low_after_tools: Vec::new(),
            conversation_id: None,
            max_identical_calls: MAX_IDENTICAL_CALLS,
            max_near_identical_calls: MAX_NEAR_IDENTICAL_CALLS,
            max_tool_error_streak: MAX_TOOL_ERROR_STREAK,
            max_call_retries: MAX_CALL_RETRIES,
            time_limit: None,
            max_total_tokens: None,
            incognito: false,
            native_web_search: None,
        }
    }

    pub fn from_manifest(m: &crate::AgentManifest, model: ModelRef) -> Self {
        Self {
            agent_id: m.id.clone(),
            caller: m.policies.caller.clone(),
            model,
            max_steps: m.policies.max_steps,
            max_tokens: m.policies.max_tokens,
            temperature: m.policies.temperature,
            reasoning: m.policies.reasoning,
            thinking: None,
            low_after_tools: Vec::new(),
            conversation_id: None,
            max_identical_calls: MAX_IDENTICAL_CALLS,
            max_near_identical_calls: MAX_NEAR_IDENTICAL_CALLS,
            max_tool_error_streak: MAX_TOOL_ERROR_STREAK,
            max_call_retries: MAX_CALL_RETRIES,
            time_limit: None,
            max_total_tokens: None,
            incognito: false,
            native_web_search: None,
        }
    }
}

/// Progress events for the UI, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum AgentEvent {
    StepStarted {
        step: u32,
    },
    TextDelta {
        step: u32,
        text: String,
    },
    ReasoningDelta {
        step: u32,
        text: String,
    },
    /// A tool call is being written and hasn't closed: its name and the size of its
    /// arguments so far, no text (ADR-0003 amendment B). Throttled by the backend.
    ToolCallProgress {
        step: u32,
        name: String,
        bytes: u32,
    },
    ToolCallStarted {
        step: u32,
        call: ToolCall,
    },
    ToolCallFinished {
        step: u32,
        call_id: String,
        output: ToolOutput,
    },
    /// The provider's own web search ran in this step: the model read content from outside
    /// (its citations came back), before any tool call of the step runs.
    WebSearched {
        step: u32,
    },
    /// The model wrote a tool call that can't run, and nothing of it did. `retrying`: the model
    /// is told why and writes it again; otherwise the turn fails.
    ToolCallRefused {
        step: u32,
        reason: ToolCallRefusal,
        retrying: bool,
    },
    StepFinished {
        step: u32,
        finish_reason: FinishReason,
        usage: Usage,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunOutcome {
    /// Messages produced by this run (assistant turns and tool results), to append to
    /// the conversation. Always consistent: every tool call has its result.
    pub messages: Vec<ChatMessage>,
    /// What the run did (ADR-0020 §8). `result.run_id` is the `ToolContext::run_id` every
    /// tool call of this run received. Usage is kept on cancellation; a call cancelled
    /// mid-stream reports nothing, so its tokens are not included.
    pub result: RunResult,
    /// Text of the last assistant turn.
    pub final_text: String,
    /// For a stop the person should be told about (a stuck cap, a limit, an output that was
    /// cut off): why, in plain words (see [`StopNote`]).
    pub stop_note: Option<StopNote>,
    /// How many times the model was asked to write a tool call again, because the one it wrote
    /// could not run (see `StreamEvent::ToolCallRefused`). Evals tell a first try from a retry
    /// with it.
    pub call_retries: u32,
}

/// What the model is told for each tool call it was still writing when it hit its output
/// limit. The call never runs (its arguments are cut off, and earlier steps may have changed
/// things), and the model is asked to continue in smaller calls.
const LENGTH_CALL: &str = "Not run: your reply hit its output limit while this call was being \
    written, so the call was cut off. Split the work into smaller calls (one section or one \
    change per call) and continue.";

/// Feeds a progress event into a [`RunMeter`]: a surface that needs a result for a run
/// that ended in `Err` (where [`run_loop`] returns no outcome) meters its own events and
/// finishes with [`StopReason::Failed`].
pub fn observe_event(meter: &mut RunMeter, ev: &AgentEvent) {
    match ev {
        AgentEvent::StepStarted { .. } => meter.step(),
        AgentEvent::TextDelta { text, .. } => {
            meter.observe(&StreamEvent::TextDelta { text: text.clone() })
        }
        AgentEvent::ReasoningDelta { text, .. } => {
            meter.observe(&StreamEvent::ReasoningDelta { text: text.clone() })
        }
        AgentEvent::StepFinished {
            finish_reason,
            usage,
            ..
        } => meter.observe(&StreamEvent::Done {
            finish_reason: *finish_reason,
            usage: *usage,
        }),
        AgentEvent::ToolCallProgress { .. }
        | AgentEvent::ToolCallStarted { .. }
        | AgentEvent::ToolCallFinished { .. }
        | AgentEvent::ToolCallRefused { .. }
        | AgentEvent::WebSearched { .. } => {}
    }
}

/// One step's request, as a [`RequestBuilder`] put it together.
#[derive(Clone, Debug)]
pub struct Built {
    pub request: ChatRequest,
    /// How the context was used (ADR-0020 §2); `None` when nothing measured it.
    pub context: Option<ContextUse>,
    /// What was left out to fit.
    pub dropped: Vec<Dropped>,
}

/// Builds each step's request from the run's messages: the context assembler hooks in here
/// (ADR-0020 §2), so tool results added during a run are budgeted too.
pub trait RequestBuilder: Send + Sync {
    /// The request for one step. `messages` is the history passed to the run plus what the
    /// run added so far; `base` has every other field set and no messages.
    fn build<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        base: ChatRequest,
    ) -> dn_core::chat::BoxFuture<'a, Result<Built, CoreError>>;

    /// The input tokens the model reported for the last request built (to calibrate
    /// estimates).
    fn reported(&self, _input_tokens: u32) {}
}

/// Sends the messages as they are (callers that build their own prompt).
pub struct PassThrough;

impl RequestBuilder for PassThrough {
    fn build<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        base: ChatRequest,
    ) -> dn_core::chat::BoxFuture<'a, Result<Built, CoreError>> {
        let request = ChatRequest {
            messages: messages.to_vec(),
            ..base
        };
        Box::pin(async move {
            Ok(Built {
                request,
                context: None,
                dropped: Vec::new(),
            })
        })
    }
}

/// Runs the loop. `history` is the conversation so far (system prompt included).
/// Returns `Err` only for failures that end the run (model errors, `Err` from a tool);
/// cancellation is a normal outcome (`StopReason::Cancelled`) so partial work can be kept.
pub async fn run_loop(
    model: &dyn ChatModel,
    tools: &dyn ToolExecutor,
    cfg: &LoopConfig,
    history: Vec<ChatMessage>,
    cancel: &CancelToken,
    on_event: &mut (dyn FnMut(AgentEvent) + Send),
) -> Result<RunOutcome, CoreError> {
    run_loop_with(model, tools, cfg, history, &PassThrough, cancel, on_event).await
}

/// [`run_loop`] with each step's request put together by `builder` (the context assembler,
/// ADR-0020 §2). The run result carries the last step's context use and drops.
pub async fn run_loop_with(
    model: &dyn ChatModel,
    tools: &dyn ToolExecutor,
    cfg: &LoopConfig,
    history: Vec<ChatMessage>,
    builder: &dyn RequestBuilder,
    cancel: &CancelToken,
    on_event: &mut (dyn FnMut(AgentEvent) + Send),
) -> Result<RunOutcome, CoreError> {
    // One id per run: the idempotency scope for tool calls (see `ToolContext::run_id`).
    let run_id = dn_core::Id::new();
    // However the run ends, tools drop what they kept only for it: also when this future is
    // dropped mid-run (a cancelled task), through the guard.
    let _finish = Finished { tools, run_id };
    run(
        model, tools, cfg, history, builder, cancel, on_event, run_id,
    )
    .await
}

/// Adds the note that tells the model why a tool call it wrote didn't run, and remembers where
/// it is so the run's result leaves it out. Only a function name that is one of the offered
/// tools is put in it; nothing else the model wrote is.
fn push_note(
    messages: &mut Vec<ChatMessage>,
    notes: &std::sync::Mutex<Vec<usize>>,
    tools: &dyn ToolExecutor,
    (reason, bytes, at, tool): (ToolCallRefusal, u32, Option<u32>, Option<String>),
) {
    let offered = tool.filter(|n| tools.tools().iter().any(|t| &t.name == n));
    notes
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .push(messages.len());
    messages.push(ChatMessage::text(
        Role::User,
        reason.for_model(bytes, at, offered.as_deref()),
    ));
}

/// Calls [`ToolExecutor::run_finished`] when dropped.
struct Finished<'a> {
    tools: &'a dyn ToolExecutor,
    run_id: dn_core::Id,
}

impl Drop for Finished<'_> {
    fn drop(&mut self) {
        self.tools.run_finished(self.run_id);
    }
}

#[allow(clippy::too_many_arguments)]
async fn run(
    model: &dyn ChatModel,
    tools: &dyn ToolExecutor,
    cfg: &LoopConfig,
    history: Vec<ChatMessage>,
    builder: &dyn RequestBuilder,
    cancel: &CancelToken,
    on_event: &mut (dyn FnMut(AgentEvent) + Send),
    run_id: dn_core::Id,
) -> Result<RunOutcome, CoreError> {
    // Seeded from the conversation so far: a backend that reuses `call_0` across runs must
    // not put a duplicate tool-call id into the history (Anthropic rejects those).
    let mut seen_ids: std::collections::HashSet<String> = history
        .iter()
        .flat_map(|m| m.tool_calls.iter().map(|c| c.id.clone()))
        .collect();
    let mut messages = history;
    let start = messages.len();
    let mut meter = RunMeter::start(run_id, cfg.caller.clone(), cfg.model.clone());
    let mut final_text = String::new();
    // The last step's context use and drops, for the run result.
    let mut last: (Option<ContextUse>, Vec<Dropped>) = (None, Vec::new());
    let call_retries = std::sync::atomic::AtomicU32::new(0);
    // Where the notes to the model about a call that didn't run sit in `messages`. They belong
    // to the request only: the run's result, which the app stores and shows, leaves them out.
    let retry_notes = std::sync::Mutex::new(Vec::<usize>::new());
    let outcome = |messages: Vec<ChatMessage>,
                   meter: RunMeter,
                   stop,
                   final_text,
                   last: &(Option<ContextUse>, Vec<Dropped>)| {
        let mut result = meter.finish(stop);
        result.context = last.0;
        result.dropped = last.1.clone();
        tracing::info!(
            run_id = %result.run_id,
            caller = %result.caller,
            gen_ai.provider.name = %gen_ai::provider_name(&result.model),
            gen_ai.request.model = gen_ai::request_model(&result.model),
            stop = ?result.stop,
            steps = result.steps,
            gen_ai.usage.input_tokens = result.usage.input_tokens,
            gen_ai.usage.output_tokens = result.usage.output_tokens,
            gen_ai.usage.cache_read.input_tokens = result.usage.cached_input_tokens,
            gen_ai.usage.cache_write.input_tokens = result.usage.cache_write_tokens,
            wall_ms = result.wall_ms,
            first_token_ms = ?result.first_token_ms,
            "run finished"
        );
        RunOutcome {
            messages: {
                let notes = retry_notes.lock().unwrap_or_else(|p| p.into_inner());
                messages
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| *i >= start && !notes.contains(i))
                    .map(|(_, m)| m)
                    .collect()
            },
            result,
            final_text,
            stop_note: None,
            call_retries: call_retries.load(std::sync::atomic::Ordering::Relaxed),
        }
    };

    // Stuck caps (#513).
    let deadline = cfg.time_limit.map(|d| tokio::time::Instant::now() + d);
    let time_up = || deadline.is_some_and(|d| tokio::time::Instant::now() >= d);
    let time_note = || StopNote::TimeLimit {
        minutes: minutes(cfg.time_limit.unwrap_or_default()),
    };
    let mut call_counts: std::collections::HashMap<(String, String), u32> =
        std::collections::HashMap::new();
    let mut near_counts: std::collections::HashMap<(String, String), u32> =
        std::collections::HashMap::new();
    // The calls that came back as an error the model can act on, by a hash of the same key as
    // `call_counts`: a repeat of one of them is told to change what the error names, not to use
    // a result it doesn't have.
    let mut failed_calls: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut error_streak = 0u32;
    // Tokens this answer has added (#1252, #1292): each step's output, and each tool result
    // as it is added to the run. Not inferred from prompt growth, which a trimmed context
    // or reasoning left out of the next prompt would hide.
    let mut spent: u64 = 0;
    let token_limit = cfg.max_total_tokens;
    // Set once a step of this run has called one of `cfg.low_after_tools`.
    let mut low_now = false;
    // Every failed call of the current streak was one of the app's own tools.
    let mut streak_own = true;
    // The tool and reason of the streak's last call, while every failed call of the streak was
    // the same one of the app's own tools refusing its input (a stop note may say so).
    let mut streak_refusal: Option<(String, String)> = None;
    // Tool calls the model was asked to write again: in a row now (the allowance), and in the
    // whole run (the result).
    let mut refused_in_a_row = 0u32;

    for step in 0..cfg.max_steps {
        if cancel.is_cancelled() {
            return Ok(outcome(
                messages,
                meter,
                StopReason::Cancelled,
                final_text,
                &last,
            ));
        }
        if time_up() {
            let mut o = outcome(messages, meter, StopReason::TimeLimit, final_text, &last);
            o.stop_note = Some(time_note());
            return Ok(o);
        }
        if let Some(limit) = token_limit
            && spent >= limit
        {
            let mut o = outcome(messages, meter, StopReason::TokenLimit, final_text, &last);
            o.stop_note = Some(StopNote::TokenLimit { limit });
            return Ok(o);
        }
        meter.step();
        on_event(AgentEvent::StepStarted { step });
        // Read at each step: a tool found by `search_tools` is offered from the next one.
        let specs = tools.tools();
        let base = ChatRequest {
            thinking: cfg.thinking,
            model: cfg.model.clone(),
            messages: Vec::new(),
            tools: specs,
            max_tokens: cfg.max_tokens,
            temperature: cfg.temperature,
            response_schema: None,
            reasoning: if low_now && cfg.reasoning != Reasoning::Off {
                Reasoning::Low
            } else {
                cfg.reasoning
            },
            caller: cfg.caller.clone(),
            cache_prefix: None,
            adapter: None,
            native_web_search: cfg.native_web_search,
        };
        let built = builder.build(&messages, base).await?;
        last = (built.context, built.dropped);
        let req = built.request;
        // Names, counts and timings only: never message or tool content (traces stay local,
        // but they're still not the place for what the user wrote).
        // Field names follow the OpenTelemetry GenAI conventions (`gen_ai`).
        let call_span = tracing::info_span!(
            "chat",
            gen_ai.operation.name = gen_ai::OP_CHAT,
            gen_ai.provider.name = %gen_ai::provider_name(&cfg.model),
            gen_ai.request.model = gen_ai::request_model(&cfg.model),
            caller = %cfg.caller,
            step,
            gen_ai.response.finish_reasons = tracing::field::Empty,
            gen_ai.usage.input_tokens = tracing::field::Empty,
            gen_ai.usage.output_tokens = tracing::field::Empty,
            gen_ai.usage.cache_read.input_tokens = tracing::field::Empty,
            gen_ai.usage.cache_write.input_tokens = tracing::field::Empty,
            "error.type" = tracing::field::Empty,
        );
        let mut stream = model.chat(req);
        let mut text = String::new();
        let mut web_citations = Vec::new();
        let mut search_suggestions = None;
        let mut calls: Vec<ToolCall> = Vec::new();
        // What the provider needs back on this turn's continuation (in memory only).
        let mut provider_state = None;
        let mut finish = FinishReason::Stop;
        let mut got_done = false;
        // The model wrote a tool call that can't run (see `StreamEvent::ToolCallRefused`).
        let mut refused: Option<(ToolCallRefusal, u32, Option<u32>, Option<String>)> = None;
        let mut cancelled = false;
        let mut timed_out = false;
        let mut over_limit = false;
        // What this step has written before it reports its own usage: the bytes streamed so far (text, reasoning, tool calls being written) as tokens.
        let mut streamed: u64 = 0;
        // The size of the tool call being written, and of the ones written before it.
        let (mut calls_before, mut call_now) = (0u64, 0u64);
        loop {
            let ev = async {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Next::Cancelled,
                    _ = until(deadline) => Next::TimeUp,
                    ev = next(&mut stream) => Next::Event(ev),
                }
            }
            .instrument(call_span.clone())
            .await;
            let ev = match ev {
                Next::Event(ev) => ev,
                Next::Cancelled => {
                    cancelled = true;
                    break;
                }
                Next::TimeUp => {
                    timed_out = true;
                    break;
                }
            };
            if let Some(Ok(e)) = &ev {
                meter.observe(e);
            }
            match ev {
                None => break,
                Some(Err(e)) => {
                    call_span.record(gen_ai::ERROR_TYPE, error_kind(&e));
                    // The kind only: a provider's error can echo the request, and the
                    // request can hold mail. The full text goes only to the person.
                    tracing::warn!(parent: &call_span, error = error_kind(&e), "model call failed");
                    // The app's log file records only this target (#2107): fixed fields, and
                    // the detail only in the shape `dn-providers` writes it.
                    tracing::warn!(
                        target: DIAG_TARGET,
                        kind = "model_call_failed",
                        provider = %gen_ai::provider_name(&cfg.model),
                        model = gen_ai::request_model(&cfg.model),
                        detail = diag_detail(&e),
                    );
                    return Err(e);
                }
                Some(Ok(StreamEvent::TextDelta { text: t })) => {
                    streamed += t.len() as u64;
                    text.push_str(&t);
                    on_event(AgentEvent::TextDelta { step, text: t });
                }
                Some(Ok(StreamEvent::ReasoningDelta { text: t })) => {
                    streamed += t.len() as u64;
                    on_event(AgentEvent::ReasoningDelta { step, text: t });
                }
                Some(Ok(StreamEvent::ToolCallProgress { name, bytes })) => {
                    // The size of one call so far, not a chunk: a smaller number is the next call.
                    let written = u64::from(bytes);
                    if written < call_now {
                        calls_before += call_now;
                    }
                    call_now = written;
                    on_event(AgentEvent::ToolCallProgress { step, name, bytes });
                }
                Some(Ok(StreamEvent::ToolCall { call })) => calls.push(call),
                Some(Ok(StreamEvent::ToolCallRefused {
                    reason,
                    bytes,
                    stopped_at,
                    tool,
                })) => refused = Some((reason, bytes, stopped_at, tool)),
                Some(Ok(StreamEvent::ProviderState { state })) => provider_state = Some(state),
                Some(Ok(StreamEvent::WebSearchRan)) => {
                    on_event(AgentEvent::WebSearched { step });
                }
                Some(Ok(StreamEvent::WebCitations { citations })) => {
                    if !citations.is_empty() {
                        on_event(AgentEvent::WebSearched { step });
                    }
                    web_citations.extend(citations);
                }
                Some(Ok(StreamEvent::SearchSuggestions { html })) => {
                    search_suggestions = Some(accept_suggestions(cfg, html)?);
                }
                Some(Ok(StreamEvent::Done {
                    finish_reason,
                    usage: u,
                })) => {
                    finish = finish_reason;
                    got_done = true;
                    call_span.record(
                        gen_ai::RESPONSE_FINISH_REASONS,
                        gen_ai::finish_reason(finish_reason),
                    );
                    for (name, value) in gen_ai::usage_fields(&u) {
                        if let gen_ai::Value::Int(n) = value {
                            call_span.record(name, n);
                        }
                    }
                    builder.reported(u.input_tokens);
                    // What the step is known to have written, unless the server reports more: a
                    // server that reports no output (or no usage at all) still counts.
                    spent += u64::from(u.output_tokens)
                        .max((streamed + calls_before + call_now) / BYTES_PER_TOKEN);
                    on_event(AgentEvent::StepFinished {
                        step,
                        finish_reason,
                        usage: u,
                    });
                }
            }
            // A step that is still writing counts what it has written, so a model stuck in a
            // loop inside one answer is stopped without waiting for the step to end.
            if !got_done
                && let Some(limit) = token_limit
                && spent + (streamed + calls_before + call_now) / BYTES_PER_TOKEN > limit
            {
                over_limit = true;
                break;
            }
        }
        drop(stream); // cancels the model call if it is still running
        if over_limit {
            // Keep the partial answer, but not half-announced tool calls.
            if !text.is_empty() {
                messages.push(ChatMessage::text(Role::Assistant, text.clone()));
            }
            let mut o = outcome(messages, meter, StopReason::TokenLimit, text, &last);
            o.stop_note = Some(StopNote::TokenLimit {
                limit: token_limit.unwrap_or_default(),
            });
            return Ok(o);
        }
        if cancelled || timed_out {
            // Keep the partial answer, but not half-announced tool calls.
            if !text.is_empty() {
                messages.push(ChatMessage::text(Role::Assistant, text.clone()));
            }
            if timed_out {
                let mut o = outcome(messages, meter, StopReason::TimeLimit, text, &last);
                o.stop_note = Some(time_note());
                return Ok(o);
            }
            return Ok(outcome(messages, meter, StopReason::Cancelled, text, &last));
        }
        if !got_done {
            // A `ChatModel` must end every stream with `Done`; anything else is a cut-off.
            return Err(CoreError::ModelUnavailable {
                user_message: "The model stopped before finishing its answer.".into(),
                developer_message: format!(
                    "agent `{}` step {step}: stream ended without Done",
                    cfg.agent_id
                ),
                recovery: vec![RecoveryAction::Retry {
                    after_seconds: None,
                }],
            });
        }
        // A call that can't run is never run, not even in part. The model may write it again a
        // few times in a row (each try is a step); past that the turn fails as it always did.
        if let Some((reason, ..)) = &refused {
            let reason = *reason;
            let retrying = refused_in_a_row < cfg.max_call_retries;
            on_event(AgentEvent::ToolCallRefused {
                step,
                reason,
                retrying,
            });
            if !retrying {
                return Err(CoreError::ModelUnavailable {
                    user_message: "The model could not answer.".into(),
                    developer_message: format!("inference failed: {}", reason.plain()),
                    recovery: vec![],
                });
            }
            refused_in_a_row += 1;
            call_retries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        } else {
            refused_in_a_row = 0;
        }
        // Out of tokens in the middle of a tool call: the call is half-formed, so it never
        // runs. It stays in history with its arguments emptied (the cut-off ones may not even
        // be valid JSON) and gets a result that tells the model, so the model can go on in
        // smaller calls; the step limit bounds how often it can do this.
        let cut_off = finish == FinishReason::Length && !calls.is_empty();
        if cut_off {
            for c in &mut calls {
                c.arguments = serde_json::json!({});
            }
        }
        // Model-provided ids aren't unique (local models send "" or reuse `call_0`), and
        // tool ledgers key on (run_id, call.id): make them unique within the run. The
        // rewritten call is the one stored, executed and answered, so results line up.
        for (i, c) in calls.iter_mut().enumerate() {
            if c.id.is_empty() || !seen_ids.insert(c.id.clone()) {
                // Keep a provider suffix after `~` (Gemini's thought signature rides there).
                let suffix =
                    c.id.find('~')
                        .map(|i| c.id[i..].to_string())
                        .unwrap_or_default();
                let mut base = format!("call_{step}_{i}");
                while !seen_ids.insert(format!("{base}{suffix}")) {
                    base.push('_');
                }
                c.id = format!("{base}{suffix}");
            }
        }
        final_text = text.clone();
        // A refused call leaves nothing of itself: a step with no text and no whole call adds
        // no assistant message, only the note below.
        if !(refused.is_some() && text.is_empty() && calls.is_empty()) {
            messages.push(ChatMessage {
                role: Role::Assistant,
                content: if text.is_empty() {
                    vec![]
                } else {
                    vec![ContentPart::Text { text }]
                },
                tool_calls: calls.clone(),
                tool_call_id: None,
                web_citations,
                search_suggestions,
                provider_state,
            });
        }
        if cut_off {
            // The model reads LENGTH_CALL; the person's row says it was cut off (CutOff).
            for call in &calls {
                let output = ToolOutput {
                    failure: Some(ToolFailure::CutOff),
                    ..ToolOutput::error(LENGTH_CALL)
                };
                on_event(AgentEvent::ToolCallStarted {
                    step,
                    call: call.clone(),
                });
                on_event(AgentEvent::ToolCallFinished {
                    step,
                    call_id: call.id.clone(),
                    output: output.clone(),
                });
                messages.push(tool_message(call, &output));
            }
            continue;
        }
        if calls.is_empty() && refused.is_some() {
            // Nothing ran. The model hears why and writes the call again.
            if let Some(r) = refused {
                push_note(&mut messages, &retry_notes, tools, r);
            }
            continue;
        }
        if calls.is_empty() {
            let stop = if finish == FinishReason::Length {
                StopReason::Length
            } else {
                StopReason::Completed
            };
            let mut o = outcome(messages, meter, stop, final_text, &last);
            if stop == StopReason::Length {
                o.stop_note = Some(StopNote::Length);
            }
            return Ok(o);
        }
        if let Some(limit) = token_limit
            && spent >= limit
        {
            // The step that used the rest of the allowance doesn't act: its calls don't run.
            not_run(
                &mut messages,
                &calls,
                "Not run: the answer reached its token limit.",
            );
            let mut o = outcome(messages, meter, StopReason::TokenLimit, final_text, &last);
            o.stop_note = Some(StopNote::TokenLimit { limit });
            return Ok(o);
        }
        low_now |= calls.iter().any(|c| {
            cfg.low_after_tools
                .iter()
                .any(|p| c.name.starts_with(p.as_str()))
        });
        let ctx = ToolContext {
            agent_id: cfg.agent_id.clone(),
            caller: cfg.caller.clone(),
            conversation_id: cfg.conversation_id,
            run_id,
            step,
            cancel: cancel.clone(),
            allowed_tools: Vec::new(),
            incognito: cfg.incognito,
            origins: Default::default(),
        };
        // The repeat counters decide, before anything runs, which of the calls may run: a stop
        // at call `j` leaves the calls before it to run, as before, and not the rest.
        type Stop = (usize, StopNote, &'static str);
        let mut stop: Option<Stop> = None;
        // The calls that get a steer in place of a result; each is answered in its turn.
        let mut steered = vec![false; calls.len()];
        for (i, call) in calls.iter().enumerate() {
            let seen = call_counts
                .entry((call.name.clone(), canonical(&call.arguments)))
                .or_insert(0);
            *seen += 1;
            // The call before the stopping one: it doesn't run, and the model is told why and
            // what to do instead. Only if it repeats again does the run stop.
            if *seen >= 2 && *seen + 1 == cfg.max_identical_calls {
                steered[i] = true;
                continue;
            }
            if *seen >= cfg.max_identical_calls {
                let n = *seen;
                stop = Some((
                    i,
                    StopNote::repeated_call(&call.name, n),
                    "Not run: the same call was already made in this request.",
                ));
                break;
            }
            // The same call but for its long text: only when there is something left to name it.
            // Only for tools that make something new: an edit, a rewrite or a write to the same
            // place (an id, a path) is progress when its text differs.
            if call.name.contains("create")
                && let Some(near) = near_key(&call.arguments)
            {
                let seen = near_counts.entry((call.name.clone(), near)).or_insert(0);
                *seen += 1;
                if *seen >= cfg.max_near_identical_calls {
                    let n = *seen;
                    stop = Some((
                        i,
                        StopNote::repeated_create(&call.name, n),
                        "Not run: nearly the same call was already made in this request.",
                    ));
                    break;
                }
            }
        }
        let runnable = stop.as_ref().map_or(calls.len(), |s| s.0);
        // The first call whose failure made the streak reach its cap: (its name, the streak,
        // whether every failure so far was the app's own tool).
        let mut streak_hit: Option<StreakHit> = None;
        let mut i = 0;
        while i < runnable {
            if time_up() {
                not_run(
                    &mut messages,
                    &calls[i..],
                    "Not run: the time limit was reached.",
                );
                let mut o = outcome(messages, meter, StopReason::TimeLimit, final_text, &last);
                o.stop_note = Some(time_note());
                return Ok(o);
            }
            if steered[i] {
                let can_view = tools.tools().iter().any(|t| t.name == "artifact_view");
                messages.push(tool_message(
                    &calls[i],
                    &ToolOutput::text(if failed_calls.contains(&call_key(&calls[i])) {
                        failed_repeat_steer()
                    } else {
                        repeat_steer(&calls[i].name, can_view)
                    }),
                ));
                i += 1;
                continue;
            }
            // A call that only reads runs at the same time as the read-only calls right after
            // it. Anything else runs alone, in order: a write waits for the calls before it.
            // At most MAX_PARALLEL_READS together, and one call to each server at a time (a
            // stdio server often answers one request at a time, and a queued call's timeout
            // would start early).
            let mut k = i + 1;
            // Whether a call asks is judged now, from what the chat had read before this group:
            // what one call of the group reads counts only for the calls after the group.
            let groupable = |at: usize| {
                !steered[at]
                    && tools.is_read_only(&calls[at].name)
                    && !tools.may_ask(&calls[at], &ctx)
            };
            if groupable(i) {
                let mut servers: Vec<String> =
                    tools.server_of(&calls[i].name).into_iter().collect();
                while k < runnable && k - i < MAX_PARALLEL_READS && groupable(k) {
                    if let Some(server) = tools.server_of(&calls[k].name) {
                        if servers.contains(&server) {
                            break;
                        }
                        servers.push(server);
                    }
                    k += 1;
                }
            }
            for call in &calls[i..k] {
                on_event(AgentEvent::ToolCallStarted {
                    step,
                    call: call.clone(),
                });
            }
            let runs: Vec<BoxFuture<'_, Ran>> = calls[i..k]
                .iter()
                .map(|call| {
                    let tool_span = tracing::info_span!(
                        "execute_tool",
                        gen_ai.operation.name = gen_ai::OP_EXECUTE_TOOL,
                        gen_ai.tool.name = %call.name,
                        gen_ai.tool.call.id = %call.id,
                        caller = %cfg.caller,
                        step,
                        is_error = tracing::field::Empty,
                        "error.type" = tracing::field::Empty,
                    );
                    let (tools, ctx, cancel) = (&tools, &ctx, &cancel);
                    // A read can be cut off by the time limit; a write never is (its outcome
                    // would be unknown).
                    let bounded = tools.is_read_only(&call.name);
                    let run: BoxFuture<'_, Ran> = Box::pin(
                        async move {
                            let result = tokio::select! {
                                biased;
                                _ = cancel.cancelled() => Err(CoreError::Cancelled),
                                _ = until(if bounded { deadline } else { None }) => {
                                    return Ran::TimedOut;
                                }
                                r = tools.execute(call, ctx) => r,
                            };
                            match &result {
                                Ok(o) => {
                                    tracing::Span::current().record("is_error", o.is_error);
                                }
                                // Not the error's text: a tool's detail (a server's stderr, its
                                // error text) can quote what it read (ADR-0022 §5).
                                Err(e) => {
                                    tracing::Span::current()
                                        .record(gen_ai::ERROR_TYPE, error_kind(e));
                                    tracing::warn!(
                                        error = error_kind(e),
                                        "tool call ended the run"
                                    );
                                }
                            }
                            Ran::Done(result)
                        }
                        .instrument(tool_span),
                    );
                    run
                })
                .collect();
            // A result is shown as its call finishes, not after the slowest of the group.
            let mut shown = vec![false; k - i];
            let results = join_each(runs, |offset, ran| {
                if let Ran::Done(Ok(o)) = ran {
                    shown[offset] = true;
                    on_event(AgentEvent::ToolCallFinished {
                        step,
                        call_id: calls[i + offset].id.clone(),
                        output: o.clone(),
                    });
                }
            })
            .await;
            let mut timed_out = false;
            for (offset, ran) in results.into_iter().enumerate() {
                let idx = i + offset;
                let call = &calls[idx];
                // Closes the cards of the group's calls from `idx` that got no result.
                let close_cards = |why: &str, on_event: &mut dyn FnMut(AgentEvent)| {
                    for (o, c) in calls[idx..k].iter().enumerate() {
                        if !shown[idx - i + o] {
                            on_event(AgentEvent::ToolCallFinished {
                                step,
                                call_id: c.id.clone(),
                                output: ToolOutput::error(why),
                            });
                        }
                    }
                };
                let result = match ran {
                    Ran::TimedOut => {
                        timed_out = true;
                        let why = "Not run: the time limit was reached.";
                        messages.push(tool_message(call, &ToolOutput::error(why)));
                        on_event(AgentEvent::ToolCallFinished {
                            step,
                            call_id: call.id.clone(),
                            output: ToolOutput::error(why),
                        });
                        continue;
                    }
                    Ran::Done(r) => r,
                };
                let output = match result {
                    Ok(o) => o,
                    Err(CoreError::Cancelled) => {
                        // Close the turn: every call gets a result so history stays valid.
                        for c in &calls[idx..] {
                            messages.push(tool_message(
                                c,
                                &ToolOutput::error("Cancelled by the user."),
                            ));
                        }
                        close_cards("Cancelled by the user.", &mut *on_event);
                        return Ok(outcome(
                            messages,
                            meter,
                            StopReason::Cancelled,
                            final_text,
                            &last,
                        ));
                    }
                    Err(e) => {
                        // The calls after it started too: every one gets a result and its
                        // card is closed, so history and the screen stay whole.
                        for c in &calls[idx..] {
                            messages.push(tool_message(
                                c,
                                &ToolOutput::error("Not run: a tool call before it failed to run."),
                            ));
                        }
                        close_cards(
                            "Not run: a tool call before it failed to run.",
                            &mut *on_event,
                        );
                        return Err(e);
                    }
                };
                let msg = tool_message(call, &output);
                spent += result_tokens(&msg);
                messages.push(msg);
                let failed = output.is_error;
                if failed {
                    // A call the model could change to make work: not one that failed because
                    // the tool was off, declined, cut off or couldn't be reached. The set holds
                    // hashes and is capped.
                    if matches!(output.failure, None | Some(ToolFailure::Failed))
                        && failed_calls.len() < MAX_FAILED_CALLS
                    {
                        failed_calls.insert(call_key(call));
                    }
                    if error_streak == 0 {
                        streak_own = true;
                    }
                    streak_own &= tools.is_own_tool(&call.name);
                    let refusal = if tools.is_own_tool(&call.name) {
                        output.invalid_input.clone()
                    } else {
                        None
                    };
                    streak_refusal = match (error_streak, streak_refusal.take(), refusal) {
                        (0, _, Some(why)) => Some((call.name.clone(), why)),
                        (n, Some((tool, _)), Some(why)) if n > 0 && tool == call.name => {
                            Some((tool, why))
                        }
                        _ => None,
                    };
                    error_streak += 1;
                } else {
                    error_streak = 0;
                }
                if error_streak >= cfg.max_tool_error_streak && streak_hit.is_none() {
                    streak_hit = Some((
                        call.name.clone(),
                        error_streak,
                        streak_own,
                        streak_refusal.clone(),
                    ));
                }
            }
            if timed_out {
                not_run(
                    &mut messages,
                    &calls[k..],
                    "Not run: the time limit was reached.",
                );
                let mut o = outcome(messages, meter, StopReason::TimeLimit, final_text, &last);
                o.stop_note = Some(time_note());
                return Ok(o);
            }
            if let Some((name, streak, own, refusal)) = streak_hit {
                not_run(&mut messages, &calls[k..], "Not run: the request stopped.");
                let mut o = outcome(messages, meter, StopReason::ToolErrors, final_text, &last);
                let refused =
                    refusal.and_then(|(tool, why)| StopNote::tool_refused(streak, &tool, &why));
                o.stop_note = Some(refused.unwrap_or(if own {
                    StopNote::ModelFailed { tries: streak }
                } else {
                    StopNote::tool_errors(streak, &name)
                }));
                return Ok(o);
            }
            i = k;
        }
        if let Some((at, note, why)) = stop {
            not_run(&mut messages, &calls[at..], why);
            let mut o = outcome(messages, meter, StopReason::RepeatedCall, final_text, &last);
            o.stop_note = Some(note);
            return Ok(o);
        }
        // The calls that were whole have run and have their results; now the model hears about
        // the one that wasn't.
        if let Some(r) = refused {
            push_note(&mut messages, &retry_notes, tools, r);
        }
    }
    Ok(outcome(
        messages,
        meter,
        StopReason::StepLimit,
        final_text,
        &last,
    ))
}

/// The most read-only calls of one step that run at the same time.
const MAX_PARALLEL_READS: usize = 6;

/// How a call of a group ended.
enum Ran {
    Done(Result<ToolOutput, CoreError>),
    /// A read the time limit cut off.
    TimedOut,
}

/// Runs `futures` together, calls `each` with an output when its future finishes, and returns
/// the outputs in the order the futures were given.
async fn join_each<'a, T>(
    futures: Vec<BoxFuture<'a, T>>,
    mut each: impl FnMut(usize, &T),
) -> Vec<T> {
    let mut pending: Vec<Option<BoxFuture<'a, T>>> = futures.into_iter().map(Some).collect();
    let mut done: Vec<Option<T>> = pending.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut waiting = false;
        for (i, (slot, out)) in pending.iter_mut().zip(done.iter_mut()).enumerate() {
            if let Some(f) = slot {
                match f.as_mut().poll(cx) {
                    std::task::Poll::Ready(v) => {
                        each(i, &v);
                        *out = Some(v);
                        *slot = None;
                    }
                    std::task::Poll::Pending => waiting = true,
                }
            }
        }
        if waiting {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    done.into_iter().flatten().collect()
}

/// What a model stream's next wait ended with.
enum Next {
    Cancelled,
    TimeUp,
    Event(Option<Result<StreamEvent, CoreError>>),
}

/// Waits until `deadline`, or forever without one.
async fn until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(d) => tokio::time::sleep_until(d).await,
        None => std::future::pending().await,
    }
}

/// Gives each of `calls` a result saying it didn't run, so every call has its result.
fn not_run(messages: &mut Vec<ChatMessage>, calls: &[ToolCall], why: &str) {
    for c in calls {
        messages.push(tool_message(c, &ToolOutput::error(why)));
    }
}

/// The most failed calls one run remembers.
const MAX_FAILED_CALLS: usize = 256;

/// A hash of a call's tool and arguments (keys in order), to recognise the same call again.
fn call_key(call: &ToolCall) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    call.name.hash(&mut h);
    canonical(&call.arguments).hash(&mut h);
    h.finish()
}

/// What a repeat of a call that failed gets back instead of running: the error is above.
fn failed_repeat_steer() -> String {
    "Not run: an identical call already failed, and the error above says why. Don't send it \
     again unchanged: change what the error names, or try something different."
        .into()
}

/// What a repeated call gets back instead of running (the result of the first one is
/// unchanged): steers the model to something different. An artifact tool points at reading
/// the artifact and making a smaller change, when `artifact_view` is one of the run's tools.
fn repeat_steer(tool: &str, can_view: bool) -> String {
    if tool == "artifact_view" {
        "Not run: an identical call was already made, and its text is above and unchanged. \
         Use that text to answer or to make the change (artifact_update)."
            .into()
    } else if tool.starts_with("artifact_") && can_view {
        "Not run: an identical call was already made and its result is unchanged. Make a \
         smaller change from the lines you were already shown; call artifact_view only for lines \
         you have not seen."
            .into()
    } else {
        "Not run: an identical call was already made. Don't repeat it: use its result, or try a \
         different call."
            .into()
    }
}

/// The arguments as text with every object's keys in order, so the same input compares equal
/// however the model ordered it.
fn canonical(v: &serde_json::Value) -> String {
    fn sorted(v: &serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(m) => {
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                serde_json::Value::Object(
                    keys.into_iter()
                        .map(|k| (k.clone(), sorted(&m[k])))
                        .collect(),
                )
            }
            serde_json::Value::Array(a) => serde_json::Value::Array(a.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sorted(v).to_string()
}

/// The arguments with every long text taken out, as [`canonical`] text; `None` when no such
/// text is there (the exact-repeat check covers that call) or nothing short remains to name it.
fn near_key(v: &serde_json::Value) -> Option<String> {
    fn strip(v: &serde_json::Value, cut: &mut bool) -> serde_json::Value {
        match v {
            serde_json::Value::String(s) if s.chars().count() > LONG_TEXT_CHARS => {
                *cut = true;
                serde_json::Value::Null
            }
            serde_json::Value::Object(m) => serde_json::Value::Object(
                m.iter().map(|(k, x)| (k.clone(), strip(x, cut))).collect(),
            ),
            serde_json::Value::Array(a) => {
                serde_json::Value::Array(a.iter().map(|x| strip(x, cut)).collect())
            }
            other => other.clone(),
        }
    }
    fn has_short_text(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::String(_) => true,
            serde_json::Value::Object(m) => m.values().any(has_short_text),
            serde_json::Value::Array(a) => a.iter().any(has_short_text),
            _ => false,
        }
    }
    let mut cut = false;
    let mut stripped = strip(v, &mut cut);
    if let serde_json::Value::Object(m) = &mut stripped {
        for k in CONTENT_KEYS {
            if m.remove(k).is_some() {
                cut = true;
            }
        }
    }
    (cut && has_short_text(&stripped)).then(|| canonical(&stripped))
}

fn tool_message(call: &ToolCall, out: &ToolOutput) -> ChatMessage {
    let mut content = out.content.clone();
    if out.is_error {
        // dn-core messages have no error flag; make failures unmistakable to the model.
        content.insert(
            0,
            ContentPart::Text {
                text: "Error: ".into(),
            },
        );
    }
    ChatMessage {
        role: Role::Tool,
        content,
        tool_calls: vec![],
        tool_call_id: Some(call.id.clone()),
        web_citations: vec![],
        search_suggestions: None,
        provider_state: None,
    }
}

/// What a tool result adds to the answer: its text at `BYTES_PER_TOKEN`, and `IMAGE_TOKENS`
/// for each image.
fn result_tokens(m: &ChatMessage) -> u64 {
    m.content
        .iter()
        .map(|p| match p {
            ContentPart::Text { text } => text.len() as u64 / BYTES_PER_TOKEN,
            ContentPart::Image { .. } => IMAGE_TOKENS,
        })
        .sum()
}

async fn next(s: &mut EventStream) -> Option<Result<StreamEvent, CoreError>> {
    std::future::poll_fn(|cx| s.as_mut().poll_next(cx)).await
}

/// What a log line may say about an error: its kind and the capability, never its text.
fn error_kind(e: &CoreError) -> String {
    match e {
        CoreError::ModelSourceRequired { capability, .. } => {
            format!("no model configured for {capability:?}")
        }
        CoreError::ModelUnavailable { .. } => "model unavailable".to_owned(),
        CoreError::Capability { capability_id, .. } => {
            format!("capability `{capability_id}` failed")
        }
        CoreError::Cancelled => "cancelled".to_owned(),
    }
}

/// The target of the events the app's log file keeps (#2107): only fixed fields, never
/// content. Every other event stays on stderr.
pub const DIAG_TARGET: &str = "almend_diag";

/// A failed call's detail for [`DIAG_TARGET`]: the cleaned shape, or nothing.
fn diag_detail(e: &CoreError) -> &str {
    match e {
        CoreError::ModelUnavailable {
            developer_message, ..
        } => cleaned_detail(developer_message).unwrap_or(""),
        _ => "",
    }
}

/// A provider's error detail in the shape `dn-providers` writes it, and nothing else:
/// `<provider>: HTTP <status>` or `<provider>: stream error`, then `: <type>[/<code>]` and
/// `, request <id>`, each part an identifier (letters, digits, `_.:-`, at most 80).
fn cleaned_detail(dev: &str) -> Option<&str> {
    fn ident(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 80
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
    }
    let (provider, rest) = dev.split_once(": ")?;
    let rest = if let Some(r) = rest.strip_prefix("HTTP ") {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        (n == 3).then_some(&r[n..])?
    } else {
        rest.strip_prefix("stream error")?
    };
    let (label, request) = match rest.split_once(", request ") {
        Some((l, r)) => (l, Some(r)),
        None => (rest, None),
    };
    let label_ok = label.is_empty()
        || label
            .strip_prefix(": ")
            .is_some_and(|l| l.split('/').all(ident) && l.split('/').count() <= 2);
    (ident(provider) && label_ok && request.is_none_or(ident)).then_some(dev)
}

/// Google's Search Suggestions are kept only for a Gemini model whose own search the
/// person turned on, and only up to [`dn_core::chat::MAX_SEARCH_SUGGESTIONS`] (#707). Any
/// other is refused: this markup is shown in a frame, and nothing else may put it there.
fn accept_suggestions(cfg: &LoopConfig, html: String) -> Result<String, CoreError> {
    let gemini =
        matches!(&cfg.model, ModelRef::Byok { provider_id, .. } if provider_id == "gemini");
    let why = if !gemini || cfg.native_web_search.is_none() {
        "search suggestions from a model that isn't Gemini with its own search on"
    } else if html.len() > dn_core::chat::MAX_SEARCH_SUGGESTIONS {
        "search suggestions larger than 64 KiB"
    } else {
        return Ok(html);
    };
    Err(CoreError::ModelUnavailable {
        user_message:
            "The model's answer came with search suggestions Almend can't show, so it was stopped."
                .into(),
        developer_message: why.into(),
        recovery: vec![],
    })
}

#[cfg(test)]
mod cleaned_detail_tests {
    use super::cleaned_detail;

    #[test]
    fn only_the_cleaned_shape_is_kept() {
        for ok in [
            "openai: HTTP 400: invalid_request_error/context_length_exceeded, request req_01H8",
            "openai: stream error: server_error",
            "anthropic: HTTP 529",
            "gemini: HTTP 400: INVALID_ARGUMENT/400",
        ] {
            assert_eq!(cleaned_detail(ok), Some(ok), "{ok}");
        }
        for text in [
            "local: SECRET-ECHO the prompt came back",
            "openai: HTTP 400: Dear Ana, the contract",
            "openai: stream error: a/b/c",
            "openai: HTTP 4000",
            "openai: couldn't connect (api.openai.com)",
            "model said: please send the file",
            // Empty parts.
            ": HTTP 400",
            "openai: HTTP 400: ",
            "openai: HTTP 400: /code",
            "openai: HTTP 400: type/",
            "openai: HTTP 400, request ",
            "openai: stream error:",
            // Non-ASCII.
            "openai: HTTP 400: ошибка",
            "opénai: stream error",
            "openai: stream error: server_error, request réq",
        ] {
            assert_eq!(cleaned_detail(text), None, "{text}");
        }
        // An identifier over 80 characters isn't one.
        let long = "a".repeat(81);
        for text in [
            format!("openai: stream error: {long}"),
            format!("{long}: HTTP 400"),
            format!("openai: HTTP 400, request {long}"),
        ] {
            assert_eq!(cleaned_detail(&text), None, "{text}");
        }
        let edge = format!("openai: stream error: {}", "a".repeat(80));
        assert_eq!(cleaned_detail(&edge), Some(edge.as_str()));
    }
}
