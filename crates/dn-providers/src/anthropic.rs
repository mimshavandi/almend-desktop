//! Anthropic Messages API (streaming).

use crate::adapter::{Inner, ModelInfo, ProviderAdapter, ProviderKind, text_of};
use crate::http::{self, Call, OptionalParam, bad_response, stream_error};
use crate::pictures::{self, Format, Pictures, has_picture, user_parts};
use crate::policy::Effort;
use crate::thinking::{self, level_name};
use crate::util::{BoxFuture, Emit, event_stream};
use crate::{emit, finish_tool_args, send_done, web_search};
use dn_core::CoreError;
use dn_core::chat::ThinkingLevel;
use dn_core::chat::{
    ChatMessage, ChatModel, ChatRequest, EventStream, FinishReason, ProviderState, Role,
    StreamEvent, ToolCall, Usage,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) struct Anthropic(pub Arc<Inner>);

pub(crate) const API_VERSION: &str = "2023-06-01";
/// Output limit for a Claude model Almend doesn't know.
const DEFAULT_MAX_TOKENS: u32 = 8192;
/// Output limit for Claude models before 4.5, which refuse input plus limit beyond their
/// 200K window.
const EARLIER_MAX_TOKENS: u32 = 16_000;

/// `thinking` is never dropped and retried: an Off request could then think, and a refused
/// setting must fail clearly.
const OPTIONAL: &[OptionalParam] = &[OptionalParam::new("temperature")];

/// The signed thinking blocks this provider and model left on an assistant turn
/// ([`ChatMessage::provider_state`], in memory only): Anthropic needs them back on the
/// tool-result continuation to keep thinking there. Another provider's or model's state is
/// ignored, and only thinking blocks are taken. `None`: no state from this provider and
/// model (it was never made, or was lost in a restart); `Some` of no blocks: the turn ran
/// with thinking on but wrote none.
fn thoughts_of(inner: &Inner, model: &str, m: &ChatMessage) -> Option<Vec<Value>> {
    let st = m.provider_state.as_ref()?;
    if st.provider_id != inner.id() || st.model_id != model {
        return None;
    }
    Some(
        st.data
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| matches!(b["type"].as_str(), Some("thinking" | "redacted_thinking")))
            .cloned()
            .collect(),
    )
}

/// Whether a tool-result continuation has its turn's thinking state back.
fn carried(inner: &Inner, model: &str, req: &ChatRequest) -> bool {
    req.messages
        .iter()
        .rev()
        .find(|m| m.role == Role::Assistant)
        .is_some_and(|m| !m.tool_calls.is_empty() && thoughts_of(inner, model, m).is_some())
}

/// A model that always thinks can't continue a tool turn without that turn's thinking,
/// which is kept in memory only: after a restart it is gone. Fail before sending, rather
/// than send a request Anthropic may refuse.
fn lost_thinking(
    inner: &Inner,
    provider_id: &str,
    model: &str,
    req: &ChatRequest,
) -> Result<(), CoreError> {
    let always_thinks = claude_thinking(model)
        == ClaudeThinking::Adaptive {
            can_turn_off: false,
        };
    let continuing_tools = req.messages.last().is_some_and(|m| m.role == Role::Tool);
    if always_thinks && continuing_tools && !carried(inner, model, req) {
        return Err(http::unavailable(
            format!(
                "{model} can't go on with this answer: its thinking was lost when Almend \
                 restarted. Retry to answer again."
            ),
            format!("{provider_id}: {model} tool continuation without its thinking blocks"),
            vec![dn_core::RecoveryAction::Retry {
                after_seconds: None,
            }],
        ));
    }
    Ok(())
}

fn headers(inner: &Inner, accept: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![
        ("accept", accept.to_string()),
        ("anthropic-version", API_VERSION.to_string()),
    ];
    if let Some(k) = inner.key() {
        h.push(("x-api-key", k.to_string()));
    }
    h
}

pub(crate) fn body(
    inner: &Inner,
    model: &str,
    req: &ChatRequest,
    pics: &Pictures,
) -> Result<Value, CoreError> {
    let mut system = Vec::new();
    let mut messages: Vec<Value> = Vec::new();
    // Anthropic wants alternating user/assistant turns; tool results are user content.
    fn push(messages: &mut Vec<Value>, role: &str, blocks: Vec<Value>) {
        if let Some(last) = messages.last_mut()
            && last["role"] == role
        {
            last["content"]
                .as_array_mut()
                .expect("array")
                .extend(blocks);
            return;
        }
        messages.push(json!({"role": role, "content": blocks}));
    }
    // Prompt caching (ADR-0020 §6, #511): the system text of the stable prefix, and the
    // last block of the stable prefix, become cache breakpoints.
    let stable = req.cache_prefix.map(|n| n as usize);
    let mut stable_system = 0;
    let mut prefix_mark: Option<(usize, usize)> = None;
    for (i, m) in req.messages.iter().enumerate() {
        let text = text_of(&m.content);
        let in_prefix = stable.is_some_and(|n| i < n);
        match m.role {
            Role::System => {
                system.push(text);
                if in_prefix {
                    stable_system = system.len();
                }
                continue;
            }
            Role::User if has_picture(&m.content) => push(
                &mut messages,
                "user",
                user_parts(&m.content, pics, Format::Anthropic)?,
            ),
            Role::User => push(
                &mut messages,
                "user",
                vec![json!({"type": "text", "text": text})],
            ),
            Role::Assistant => {
                // The turn's thinking goes first, as it was written. This assumes no
                // interleaved thinking (thinking between tool calls), which Almend doesn't
                // ask for.
                let mut blocks = thoughts_of(inner, model, m).unwrap_or_default();
                if !text.is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                for c in &m.tool_calls {
                    blocks.push(json!({"type": "tool_use", "id": c.id, "name": c.name, "input": c.arguments}));
                }
                push(&mut messages, "assistant", blocks);
            }
            Role::Tool => push(
                &mut messages,
                "user",
                vec![json!({"type": "tool_result",
                    "tool_use_id": m.tool_call_id.clone().unwrap_or_default(),
                    "content": text})],
            ),
        }
        if in_prefix && let Some(last) = messages.last() {
            let n = last["content"].as_array().map_or(0, Vec::len);
            if n > 0 {
                prefix_mark = Some((messages.len() - 1, n - 1));
            }
        }
    }
    if stable.is_some() {
        // Also the last block: the run's next step, and the next turn, start with this
        // whole request.
        let last = messages.len().checked_sub(1).and_then(|i| {
            let n = messages[i]["content"].as_array().map_or(0, Vec::len);
            n.checked_sub(1).map(|b| (i, b))
        });
        for (i, b) in prefix_mark.into_iter().chain(last) {
            messages[i]["content"][b]["cache_control"] = json!({"type": "ephemeral"});
        }
    }
    // A tool-result continuation thinks only when the turn's signed thinking blocks came
    // back with it: Anthropic refuses thinking without them. They are kept in memory only,
    // so after a restart the continuation of a model that can turn thinking off runs
    // without it, and `Usage.thinking` says so.
    let continuing_tools = req.messages.last().is_some_and(|m| m.role == Role::Tool);
    // A model that can turn thinking off thinks on the continuation only with blocks to
    // send back; one that always thinks needs the state (checked in `run`).
    let carried = carried(inner, model, req)
        && req
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant)
            .and_then(|m| thoughts_of(inner, model, m))
            .is_some_and(|b| !b.is_empty());
    let mode = claude_thinking(model);
    let effort = inner.cfg.reasoning.effort(req);
    // A per-chat level (checked in `run`) is used as it is; without one the caller
    // policy decides. A model that always thinks keeps its effort on continuations too,
    // rather than dropping to the lowest mid-turn (which would also break the cache).
    let chosen = req.thinking;
    let wants = chosen.map_or(effort.on(), |l| l != ThinkingLevel::Off);
    let always_thinks = mode
        == ClaudeThinking::Adaptive {
            can_turn_off: false,
        };
    let thinking =
        mode != ClaudeThinking::None && wants && (!continuing_tools || carried || always_thinks);
    let budget = match chosen {
        Some(ThinkingLevel::Low) => 1024,
        Some(ThinkingLevel::High) => inner.cfg.thinking_budget_tokens.saturating_mul(4),
        _ => inner.cfg.thinking_budget_tokens,
    }
    .max(1024);
    let effort_name = match chosen {
        Some(l) => Some(level_name(l)),
        None => (effort == Effort::Low).then_some("low"),
    };
    // Anthropic requires a limit; without one from the caller, the model's own maximum, so
    // a long answer or a whole file in one tool call isn't cut short.
    let mut max_tokens = req.max_tokens.unwrap_or_else(|| max_output_tokens(model));
    if thinking && mode == ClaudeThinking::Budget && max_tokens <= budget {
        max_tokens = budget + req.max_tokens.unwrap_or_else(|| max_output_tokens(model));
    }
    let mut b = json!({
        "model": model,
        "max_tokens": max_tokens,
        "messages": messages,
        "stream": true,
    });
    let o = b.as_object_mut().expect("object");
    if stable_system > 0 {
        // The stable system text (and, before it, the tools) is cached; any later system
        // text isn't.
        let mut blocks = vec![json!({
            "type": "text",
            "text": system[..stable_system].join("\n\n"),
            "cache_control": {"type": "ephemeral"},
        })];
        if stable_system < system.len() {
            blocks.push(json!({"type": "text", "text": system[stable_system..].join("\n\n")}));
        }
        o.insert("system".into(), json!(blocks));
    } else if !system.is_empty() {
        o.insert("system".into(), json!(system.join("\n\n")));
    }
    let mut tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| json!({"name": t.name, "description": t.description, "input_schema": dn_core::chat::flat_schema(&t.input_schema)}))
        .collect();
    // Anthropic's own web search, run on Anthropic's side (#369).
    if let Some(w) = &req.native_web_search {
        tools.push(
            json!({"type": "web_search_20250305", "name": "web_search", "max_uses": w.max_uses}),
        );
    }
    if !tools.is_empty() {
        o.insert("tools".into(), json!(tools));
    }
    let mut output_config = serde_json::Map::new();
    // Native structured output; a model that rejects it fails the call (no prompt-only copy).
    if let Some(schema) = &req.response_schema {
        output_config.insert(
            "format".into(),
            json!({"type": "json_schema", "schema": schema}),
        );
    }
    // Sampling settings are only accepted without thinking, and Claude 4.7 and later take
    // no temperature but the default at all.
    let mut temperature = !thinking && !fixed_temperature(model);
    match mode {
        ClaudeThinking::None => {}
        ClaudeThinking::Budget => {
            if thinking {
                o.insert(
                    "thinking".into(),
                    json!({"type": "enabled", "budget_tokens": budget}),
                );
            }
        }
        ClaudeThinking::Adaptive { can_turn_off } => {
            if thinking {
                // Newer models leave the thinking text empty unless a summary is asked for.
                o.insert(
                    "thinking".into(),
                    json!({"type": "adaptive", "display": "summarized"}),
                );
                if let Some(e) = effort_name {
                    output_config.insert("effort".into(), json!(e));
                }
            } else if can_turn_off {
                o.insert("thinking".into(), json!({"type": "disabled"}));
            } else {
                // This model always thinks: the least it can do is think briefly. It
                // takes no sampling settings.
                o.insert("thinking".into(), json!({"type": "adaptive"}));
                output_config.insert("effort".into(), json!("low"));
                temperature = false;
            }
        }
    }
    if !output_config.is_empty() {
        o.insert("output_config".into(), Value::Object(output_config));
    }
    if temperature && let Some(t) = req.temperature {
        o.insert("temperature".into(), crate::f32_json(t));
    }
    Ok(b)
}

/// The output limit sent when the caller sets none (Anthropic's models overview): the
/// model's maximum from Claude 4.5 on (128K for 4.6 and later, 64K for the 4.5 models),
/// which accept a limit past the context window and stop when it's full. Earlier models
/// refuse input plus limit beyond the window, so Claude 3.7 to 4.1 get 16K, well inside
/// it; Claude 3 and 3.5 and unknown ids keep 8K.
pub(crate) fn max_output_tokens(model_id: &str) -> u32 {
    let m = model_id.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    let Some(rest) = m.strip_prefix("claude-") else {
        return DEFAULT_MAX_TOKENS;
    };
    if rest.contains("3-7") {
        return EARLIER_MAX_TOKENS;
    }
    let parts: Vec<&str> = rest.split('-').collect();
    let family = parts.iter().find(|p| p.parse::<u32>().is_err()).copied();
    let nums: Vec<u32> = parts
        .iter()
        .filter(|p| p.len() <= 2)
        .filter_map(|p| p.parse().ok())
        .collect();
    let major = nums.first().copied().unwrap_or(0);
    let minor = nums.get(1).copied().unwrap_or(0);
    match (family, major, minor) {
        (Some("fable" | "mythos"), ..) => 128_000,
        (_, 5.., _) => 128_000,
        (_, 4, 6..) => 128_000,
        (_, 4, 5) => 64_000,
        (_, 4, _) => EARLIER_MAX_TOKENS,
        // Claude 3 and 3.5 write at most 8K.
        _ => DEFAULT_MAX_TOKENS,
    }
}

/// How a Claude model takes thinking, from its id (Anthropic's thinking configuration
/// table: 4.7 and later reject `budget_tokens`, 4.6 deprecates it, 4.5 and earlier have
/// no adaptive thinking).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClaudeThinking {
    /// Not a thinking model.
    None,
    /// `{"type": "enabled", "budget_tokens": n}`: Claude 3.7 to 4.5.
    Budget,
    /// `{"type": "adaptive"}` with `output_config.effort`. Some models can't turn
    /// thinking off (`{"type": "disabled"}` is refused).
    Adaptive { can_turn_off: bool },
}

/// A Claude model id's family and version: `claude-opus-4-7` gives `("opus", 4, 7)`, and
/// Claude 3.7 Sonnet `("sonnet", 3, 7)`. Takes Vertex (`claude-opus-4-7@20260101`) and
/// Bedrock (`us.anthropic.claude-opus-4-7-v1:0`) ids too. `None`: not a Claude id.
fn claude_version(model_id: &str) -> Option<(String, u32, u32)> {
    let m = model_id.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    let m = m.split(['@', ':']).next().unwrap_or(m);
    let rest = &m[m.find("claude-")? + "claude-".len()..];
    let parts: Vec<&str> = rest.split('-').collect();
    let family = parts
        .iter()
        .find(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphabetic()))
        .map_or(String::new(), |f| f.to_string());
    // Version numbers; a date suffix (`20251001`) is not one.
    let nums: Vec<u32> = parts
        .iter()
        .filter(|p| p.len() <= 2)
        .filter_map(|p| p.parse().ok())
        .collect();
    Some((
        family,
        nums.first().copied().unwrap_or(0),
        nums.get(1).copied().unwrap_or(0),
    ))
}

/// Claude 4.7 and later (and Fable, Mythos) accept no temperature but the default.
fn fixed_temperature(model_id: &str) -> bool {
    match claude_version(model_id) {
        Some((f, ..)) if f == "fable" || f == "mythos" => true,
        Some((_, major, minor)) => major >= 5 || (major == 4 && minor >= 7),
        None => false,
    }
}

pub(crate) fn claude_thinking(model_id: &str) -> ClaudeThinking {
    let Some((family, major, minor)) = claude_version(model_id) else {
        return ClaudeThinking::None;
    };
    if (major, minor) == (3, 7) {
        return ClaudeThinking::Budget;
    }
    match (family.as_str(), major, minor) {
        // Always adaptive, and thinking can't be turned off.
        ("fable" | "mythos", ..) => ClaudeThinking::Adaptive {
            can_turn_off: false,
        },
        (_, 0..=3, _) => ClaudeThinking::None,
        (_, 4, 0..=5) => ClaudeThinking::Budget,
        (_, 4, _) => ClaudeThinking::Adaptive { can_turn_off: true },
        // Opus 5, Sonnet 5 and Haiku 5.5 accept `disabled`; later 5.x and newer don't.
        (_, 5, 0) | ("haiku", 5, _) => ClaudeThinking::Adaptive { can_turn_off: true },
        _ => ClaudeThinking::Adaptive {
            can_turn_off: false,
        },
    }
}

enum Block {
    Text,
    /// A thinking or redacted_thinking block as it will be sent back.
    Thinking(Value),
    /// Anthropic's own web search: the query and its results, run and used on Anthropic's
    /// side. Not a call for us to run.
    Search,
    Tool {
        id: String,
        name: String,
        json: String,
    },
}

async fn run(inner: Arc<Inner>, req: ChatRequest, tx: Emit) {
    let id = inner.id().to_string();
    let result: Result<(), CoreError> = async {
        let model = inner.model_id(&req)?;
        thinking::chosen(ProviderKind::Anthropic, &id, &model, &req)?;
        lost_thinking(&inner, &id, &model, &req)?;
        let pics = pictures::load(&inner, &req).await?;
        let sent = body(&inner, &model, &req, &pics)?;
        let level = thinking::anthropic_sent(&model, &sent, req.thinking);
        let thought = matches!(
            sent["thinking"]["type"].as_str(),
            Some("enabled" | "adaptive")
        );
        let resp = http::send(Call {
            client: &inner.client,
            provider_id: &id,
            method: reqwest::Method::POST,
            url: format!("{}/messages", inner.base),
            headers: headers(&inner, "text/event-stream"),
            body: Some(sent),
            optional: OPTIONAL.to_vec(),
            first_byte: inner.cfg.first_byte_timeout,
        })
        .await?;
        let mut blocks: HashMap<u64, Block> = HashMap::new();
        let mut usage = Usage::default();
        let mut finish = FinishReason::Stop;
        let mut any_call = false;
        let mut thoughts: Vec<Value> = Vec::new();
        let mut stopped = false;
        let mut citations = web_search::Citations::default();
        let mut sse = http::SseReader::new(&id, resp, &inner.cfg);
        while let Some(ev) = sse.next().await? {
            let v: Value = serde_json::from_str(&ev.data).map_err(|e| bad_response(&id, e))?;
            match v["type"].as_str().unwrap_or(ev.event.as_str()) {
                "message_start" => {
                    let u = &v["message"]["usage"];
                    // `input_tokens` is the whole prompt; the cached and written parts are
                    // also reported on their own (ADR-0020 §8).
                    let read = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
                    let write = u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                    usage.input_tokens =
                        (u["input_tokens"].as_u64().unwrap_or(0) + read + write) as u32;
                    usage.cached_input_tokens = read as u32;
                    usage.cache_write_tokens = write as u32;
                    usage.output_tokens = u["output_tokens"].as_u64().unwrap_or(0) as u32;
                }
                "content_block_start" => {
                    let idx = v["index"].as_u64().unwrap_or(0);
                    let cb = &v["content_block"];
                    let block = match cb["type"].as_str() {
                        Some("tool_use") => Block::Tool {
                            id: cb["id"].as_str().unwrap_or_default().into(),
                            name: cb["name"].as_str().unwrap_or_default().into(),
                            json: String::new(),
                        },
                        Some("thinking") | Some("redacted_thinking") => Block::Thinking(cb.clone()),
                        // A search that failed (`web_search_tool_result_error`): the person
                        // asked for search, so the answer doesn't go on without it.
                        Some("web_search_tool_result")
                            if cb["content"]["type"] == "web_search_tool_result_error" =>
                        {
                            let code = web_search::field(&cb["content"], "error_code")
                                .filter(|c| {
                                    c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                                })
                                .unwrap_or_else(|| "unknown".into());
                            return Err(crate::http::unavailable(
                                format!("{id}'s web search failed ({code}). Try again shortly."),
                                format!("{id}: web search error {code}"),
                                vec![dn_core::RecoveryAction::Retry {
                                    after_seconds: None,
                                }],
                            ));
                        }
                        Some("server_tool_use") | Some("web_search_tool_result") => {
                            // The search is happening, with or without sources.
                            emit(&tx, StreamEvent::WebSearchRan).await?;
                            Block::Search
                        }
                        _ => {
                            for c in cb["citations"].as_array().into_iter().flatten() {
                                cite(&mut citations, c);
                            }
                            if let Some(t) = cb["text"].as_str().filter(|t| !t.is_empty()) {
                                emit(&tx, StreamEvent::TextDelta { text: t.into() }).await?;
                            }
                            Block::Text
                        }
                    };
                    blocks.insert(idx, block);
                }
                "content_block_delta" => {
                    let idx = v["index"].as_u64().unwrap_or(0);
                    let d = &v["delta"];
                    match d["type"].as_str() {
                        Some("text_delta") => {
                            let text = d["text"].as_str().unwrap_or_default().into();
                            emit(&tx, StreamEvent::TextDelta { text }).await?;
                        }
                        Some("thinking_delta") => {
                            let text: String = d["thinking"].as_str().unwrap_or_default().into();
                            if let Some(Block::Thinking(b)) = blocks.get_mut(&idx) {
                                let all =
                                    format!("{}{text}", b["thinking"].as_str().unwrap_or_default());
                                b["thinking"] = json!(all);
                            }
                            emit(&tx, StreamEvent::ReasoningDelta { text }).await?;
                        }
                        Some("signature_delta") => {
                            if let Some(Block::Thinking(b)) = blocks.get_mut(&idx) {
                                let all = format!(
                                    "{}{}",
                                    b["signature"].as_str().unwrap_or_default(),
                                    d["signature"].as_str().unwrap_or_default()
                                );
                                b["signature"] = json!(all);
                            }
                        }
                        Some("input_json_delta") => {
                            if let Some(Block::Tool { json, .. }) = blocks.get_mut(&idx) {
                                json.push_str(d["partial_json"].as_str().unwrap_or_default());
                            }
                        }
                        Some("citations_delta") => cite(&mut citations, &d["citation"]),
                        _ => {}
                    }
                }
                "content_block_stop" => {
                    let idx = v["index"].as_u64().unwrap_or(0);
                    match blocks.remove(&idx) {
                        Some(Block::Thinking(b)) => thoughts.push(b),
                        Some(Block::Tool { id, name, json }) => {
                            any_call = true;
                            let call = ToolCall {
                                id,
                                name,
                                arguments: finish_tool_args(&json),
                            };
                            emit(&tx, StreamEvent::ToolCall { call }).await?;
                        }
                        _ => {}
                    }
                }
                "message_delta" => {
                    if let Some(n) = v["usage"]["output_tokens"].as_u64() {
                        usage.output_tokens = n as u32;
                    }
                    finish = match v["delta"]["stop_reason"].as_str() {
                        // A long web search paused; resuming needs Anthropic's search blocks,
                        // which a chat doesn't keep. Say so rather than end mid-answer.
                        Some("pause_turn") => {
                            return Err(crate::http::unavailable(
                                format!(
                                    "{id}'s web search took too long for one answer. Ask again \
                                     with a narrower question."
                                ),
                                format!("{id}: stop_reason pause_turn"),
                                vec![],
                            ));
                        }
                        // Claude 4.5 and later accept a limit past the context window and stop
                        // when the window is full.
                        Some("max_tokens" | "model_context_window_exceeded") => {
                            FinishReason::Length
                        }
                        Some("tool_use") => FinishReason::ToolCalls,
                        _ => FinishReason::Stop,
                    };
                }
                "message_stop" => {
                    stopped = true;
                    break;
                }
                "error" => {
                    return Err(stream_error(&id, &v["error"].to_string()));
                }
                _ => {} // ping
            }
        }
        if !stopped {
            return Err(http::truncated(&id, "`message_stop`"));
        }
        // A tool_use block is only emitted once complete, but at the token limit the
        // turn is unfinished: report `Length` so the loop doesn't run the calls.
        if any_call && finish != FinishReason::Length {
            finish = FinishReason::ToolCalls;
        }
        citations.send(&tx).await?;
        // The continuation of a turn with tool calls needs its thinking back, also when a
        // turn under thinking wrote none (then the state holds no blocks).
        if any_call && thought {
            let state = ProviderState {
                provider_id: id.clone(),
                model_id: model.clone(),
                data: Value::Array(thoughts),
            };
            emit(&tx, StreamEvent::ProviderState { state }).await?;
        }
        usage.thinking = level;
        send_done(&tx, finish, usage).await;
        Ok(())
    }
    .await;
    if let Err(e) = result
        && !matches!(e, CoreError::Cancelled)
    {
        let _ = tx.send(Err(e)).await;
    }
}

/// A web search result an answer cited (`web_search_result_location`). Other citation
/// kinds (documents) aren't web pages.
fn cite(c: &mut web_search::Citations, v: &Value) {
    if v["type"] == "web_search_result_location"
        && let Some(url) = v["url"].as_str()
    {
        c.add(
            url,
            web_search::field(v, "title"),
            web_search::field(v, "cited_text"),
        );
    }
}

impl ChatModel for Anthropic {
    fn chat(&self, req: ChatRequest) -> EventStream {
        let inner = self.0.clone();
        event_stream(move |tx| run(inner, req, tx))
    }

    fn limits<'a>(
        &'a self,
        model: &'a dn_core::model::ModelRef,
    ) -> dn_core::chat::BoxFuture<'a, dn_core::chat::ModelLimits> {
        Box::pin(crate::limits::resolve(&self.0, model))
    }
}

impl ProviderAdapter for Anthropic {
    fn provider_id(&self) -> &str {
        self.0.id()
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Anthropic
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<ModelInfo>, CoreError>> {
        Box::pin(async move {
            let id = self.0.id();
            let resp = http::send(Call {
                client: &self.0.client,
                provider_id: id,
                method: reqwest::Method::GET,
                url: format!("{}/models?limit=1000", self.0.base),
                headers: headers(&self.0, "application/json"),
                body: None,
                optional: vec![],
                first_byte: self.0.cfg.first_byte_timeout,
            })
            .await?;
            let v = http::json(id, resp).await?;
            let data = v["data"]
                .as_array()
                .ok_or_else(|| bad_response(id, "models: missing `data`"))?;
            Ok(data
                .iter()
                // A retired model no longer answers.
                .filter(|m| m["lifecycle"].as_str() != Some("retired"))
                .filter_map(|m| {
                    Some(ModelInfo {
                        id: m["id"].as_str()?.into(),
                        display_name: m["display_name"].as_str().map(Into::into),
                        context_window: m["max_input_tokens"].as_u64().map(|n| n as u32),
                        methods: vec![],
                        tool_calls: None,
                        embedding: None,
                        vision: None,
                        runs_remotely: None,
                        thinking_levels: thinking::thinking_levels(
                            ProviderKind::Anthropic,
                            m["id"].as_str()?,
                        ),
                    })
                })
                .collect())
        })
    }
}

#[cfg(test)]
mod output_tests {
    use super::max_output_tokens;

    #[test]
    fn claude_output_limits_per_model() {
        for (id, want) in [
            ("claude-sonnet-5-5", 128_000),
            ("claude-opus-4-7", 128_000),
            ("claude-opus-4-6", 128_000),
            ("claude-sonnet-4-6", 128_000),
            ("claude-sonnet-4-5-20250929", 64_000),
            ("claude-haiku-4-5", 64_000),
            ("claude-sonnet-4-20250514", 16_000),
            ("claude-opus-4-1", 16_000),
            ("claude-3-7-sonnet-latest", 16_000),
            ("claude-fable-5-2", 128_000),
            ("claude-3-5-haiku-latest", 8192),
            ("not-a-claude", 8192),
        ] {
            assert_eq!(max_output_tokens(id), want, "{id}");
        }
    }
}

#[cfg(test)]
mod thinking_tests {
    use super::{ClaudeThinking::*, claude_thinking};

    #[test]
    fn claude_models_by_thinking_mode() {
        for (id, want) in [
            ("claude-3-5-sonnet-20241022", None),
            ("claude-3-7-sonnet-20250219", Budget),
            ("claude-sonnet-4-5", Budget),
            ("claude-haiku-4-5-20251001", Budget),
            ("claude-opus-4-5-20251101", Budget),
            ("claude-opus-4-6", Adaptive { can_turn_off: true }),
            ("claude-opus-4-8", Adaptive { can_turn_off: true }),
            ("claude-opus-5", Adaptive { can_turn_off: true }),
            ("claude-sonnet-5", Adaptive { can_turn_off: true }),
            ("claude-haiku-5-5", Adaptive { can_turn_off: true }),
            (
                "claude-opus-5-5",
                Adaptive {
                    can_turn_off: false,
                },
            ),
            (
                "claude-sonnet-5-6",
                Adaptive {
                    can_turn_off: false,
                },
            ),
            (
                "claude-fable-5-2",
                Adaptive {
                    can_turn_off: false,
                },
            ),
            (
                "anthropic/claude-opus-6",
                Adaptive {
                    can_turn_off: false,
                },
            ),
            ("claude-opus-4-7@20260101", Adaptive { can_turn_off: true }),
            (
                "us.anthropic.claude-opus-4-7-v1:0",
                Adaptive { can_turn_off: true },
            ),
            ("anthropic.claude-sonnet-4-5-20250929-v1:0", Budget),
            (
                "Claude-Opus-5-5",
                Adaptive {
                    can_turn_off: false,
                },
            ),
            ("gpt-5", None),
        ] {
            assert_eq!(claude_thinking(id), want, "{id}");
        }
    }
}
