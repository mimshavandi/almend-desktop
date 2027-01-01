//! OpenAI's Responses API (#699), used for OpenAI itself. OpenAI-compatible servers stay on
//! Chat Completions (`openai.rs`).
//!
//! Nothing is kept on OpenAI's side (`store: false`): every request carries the whole
//! conversation, as with Chat Completions.

use crate::adapter::ProviderKind;
use crate::adapter::{Inner, text_of};
use crate::http::{self, Call, OptionalParam, bad_response, stream_error};
use crate::pictures::{self, Format, Pictures, has_picture, user_parts};
use crate::policy::{OPENAI_LOWEST_EFFORT, is_reasoning_model};
use crate::thinking::{self, level_name};
use crate::util::Emit;
use crate::{emit, finish_tool_args, new_call_id, send_done};
use dn_core::CoreError;
use dn_core::chat::{ChatMessage, ChatRequest, FinishReason, Role, StreamEvent, ToolCall, Usage};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

// `reasoning` isn't optional: dropped, OpenAI's default effort could turn thinking back on.
// A refused effort fails clearly (`http::send`).
const OPTIONAL: &[OptionalParam] = &[OptionalParam::new("temperature")];

/// The fewest output tokens the Responses API accepts.
const MIN_OUTPUT_TOKENS: u32 = 16;

pub(crate) fn body(
    model: &str,
    inner: &Inner,
    req: &ChatRequest,
    pics: &Pictures,
) -> Result<Value, CoreError> {
    let mut input = Vec::new();
    for m in &req.messages {
        input.extend(items(m, pics)?);
    }
    let reasoning = is_reasoning_model(model);
    let mut b = json!({
        "model": model,
        "input": input,
        "stream": true,
        "store": false,
    });
    let o = b.as_object_mut().expect("object");
    if let Some(n) = req.max_tokens {
        o.insert("max_output_tokens".into(), json!(n.max(MIN_OUTPUT_TOKENS)));
    }
    // OpenAI reasoning models only accept the default temperature.
    if let Some(t) = req.temperature
        && !reasoning
    {
        o.insert("temperature".into(), crate::f32_json(t));
    }
    let mut tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| {
            json!({"type": "function", "name": t.name, "description": t.description,
                "parameters": dn_core::chat::flat_schema(&t.input_schema)})
        })
        .collect();
    // Its own search (#369): every current model can search here. `max_tool_calls` counts
    // OpenAI's own tools, and search is the only one sent.
    if let Some(s) = &req.native_web_search {
        tools.push(json!({"type": "web_search"}));
        o.insert("max_tool_calls".into(), json!(s.max_uses));
    }
    if !tools.is_empty() {
        o.insert("tools".into(), json!(tools));
    }
    if let Some(schema) = &req.response_schema {
        o.insert(
            "text".into(),
            json!({"format": {"type": "json_schema", "name": "response", "schema": schema}}),
        );
    }
    let efforts = thinking::openai_efforts(model);
    if let Some(&lowest) = efforts.first() {
        let on = inner.cfg.reasoning.thinking(req);
        let effort = if let Some(l) = req.thinking {
            // Checked against the model's list in `run`.
            level_name(l)
        } else if on && inner.cfg.reasoning.low(req) {
            "low"
        } else if on {
            "medium"
        } else {
            OPENAI_LOWEST_EFFORT
        };
        // Without a chosen level, a model that doesn't take the policy's effort gets its
        // own lowest (gpt-5-pro: high). A chosen level was checked in `run`.
        let effort = if efforts.iter().any(|&l| level_name(l) == effort) {
            effort
        } else {
            level_name(lowest)
        };
        o.insert("reasoning".into(), json!({ "effort": effort }));
    }
    Ok(b)
}

/// A message as Responses input items: an assistant turn's tool calls and a tool's result
/// are items of their own.
fn items(m: &ChatMessage, pics: &Pictures) -> Result<Vec<Value>, CoreError> {
    let text = text_of(&m.content);
    Ok(match m.role {
        Role::System => vec![json!({"role": "system", "content": text})],
        Role::User if has_picture(&m.content) => vec![json!({"role": "user",
            "content": user_parts(&m.content, pics, Format::Responses)?})],
        Role::User => vec![json!({"role": "user", "content": text})],
        Role::Assistant => {
            let mut v = Vec::new();
            if !text.is_empty() {
                v.push(json!({"role": "assistant", "content": text}));
            }
            v.extend(m.tool_calls.iter().map(|c| {
                json!({"type": "function_call", "call_id": c.id, "name": c.name,
                    "arguments": c.arguments.to_string()})
            }));
            v
        }
        Role::Tool => vec![json!({"type": "function_call_output",
            "call_id": m.tool_call_id.clone().unwrap_or_default(),
            "output": text})],
    })
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    args: String,
}

/// A page an answer cites: the message it's in, its address and title, and the passage's
/// character range in that message.
struct Cite {
    item: String,
    url: String,
    title: Option<String>,
    start: usize,
    end: usize,
}

pub(crate) async fn run(inner: Arc<Inner>, req: ChatRequest, tx: Emit) {
    let id = inner.id().to_string();
    let result = async {
        let model = inner.model_id(&req)?;
        thinking::chosen(ProviderKind::OpenAi, &id, &model, &req)?;
        let pics = pictures::load(&inner, &req).await?;
        let sent = body(&model, &inner, &req, &pics)?;
        let level = thinking::responses_sent(&sent);
        let mut headers = vec![("accept", "text/event-stream".to_string())];
        if let Some(k) = inner.key() {
            headers.push(("authorization", format!("Bearer {k}")));
        }
        let resp = http::send(Call {
            client: &inner.client,
            provider_id: &id,
            method: reqwest::Method::POST,
            url: format!("{}/responses", inner.base),
            headers,
            body: Some(sent),
            optional: OPTIONAL.to_vec(),
            first_byte: inner.cfg.first_byte_timeout,
        })
        .await?;
        let mut calls: BTreeMap<u64, PartialCall> = BTreeMap::new();
        let mut finish = None;
        let mut usage = Usage::default();
        // Each message's text so far, in chars, for the passages its citations point at.
        let mut texts: HashMap<String, Vec<char>> = HashMap::new();
        let mut cites: Vec<Cite> = Vec::new();
        let mut sse = http::SseReader::new(&id, resp, &inner.cfg);
        while let Some(ev) = sse.next().await? {
            let v: Value = serde_json::from_str(&ev.data).map_err(|e| bad_response(&id, e))?;
            let at = v["output_index"].as_u64().unwrap_or(0);
            match v["type"].as_str().unwrap_or_default() {
                "response.output_text.delta" | "response.refusal.delta" => {
                    if let Some(t) = v["delta"].as_str().filter(|t| !t.is_empty()) {
                        let item = v["item_id"].as_str().unwrap_or_default();
                        texts.entry(item.into()).or_default().extend(t.chars());
                        emit(&tx, StreamEvent::TextDelta { text: t.into() }).await?;
                    }
                }
                "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                    if let Some(t) = v["delta"].as_str().filter(|t| !t.is_empty()) {
                        emit(&tx, StreamEvent::ReasoningDelta { text: t.into() }).await?;
                    }
                }
                "response.output_text.annotation.added" => {
                    let a = &v["annotation"];
                    // `Citations::add` checks each page, drops repeats and caps the count.
                    if a["type"] == "url_citation"
                        && let Some(url) = a["url"].as_str()
                    {
                        let n = |k: &str| a[k].as_u64().unwrap_or(0) as usize;
                        cites.push(Cite {
                            item: v["item_id"].as_str().unwrap_or_default().into(),
                            url: url.into(),
                            title: crate::web_search::field(a, "title"),
                            start: n("start_index"),
                            end: n("end_index"),
                        });
                    }
                }
                "response.output_item.added" if v["item"]["type"] == "function_call" => {
                    let item = &v["item"];
                    let p = calls.entry(at).or_default();
                    p.id = item["call_id"].as_str().unwrap_or_default().into();
                    p.name = item["name"].as_str().unwrap_or_default().into();
                    p.args = item["arguments"].as_str().unwrap_or_default().into();
                }
                "response.function_call_arguments.delta" => {
                    if let Some(d) = v["delta"].as_str() {
                        calls.entry(at).or_default().args.push_str(d);
                    }
                }
                "response.function_call_arguments.done" => {
                    if let Some(a) = v["arguments"].as_str() {
                        calls.entry(at).or_default().args = a.into();
                    }
                }
                // A search that failed ends the call with a clear error, never an answer
                // given without it.
                "response.output_item.done"
                    if v["item"]["type"] == "web_search_call"
                        && v["item"]["status"] == "failed" =>
                {
                    return Err(http::unavailable(
                        format!("{id}'s web search failed. Try again shortly."),
                        format!("{id}: web_search_call failed"),
                        vec![dn_core::RecoveryAction::Retry {
                            after_seconds: None,
                        }],
                    ));
                }
                "response.output_item.done" if v["item"]["type"] == "web_search_call" => {
                    emit(&tx, StreamEvent::WebSearchRan).await?;
                }
                "response.completed" => {
                    usage = usage_of(&v["response"]["usage"]);
                    finish = Some(FinishReason::Stop);
                }
                "response.incomplete" => {
                    usage = usage_of(&v["response"]["usage"]);
                    let reason = &v["response"]["incomplete_details"]["reason"];
                    finish = Some(if reason == "max_output_tokens" {
                        FinishReason::Length
                    } else {
                        FinishReason::Error
                    });
                }
                "response.failed" => {
                    return Err(stream_error(&id, &v["response"]["error"].to_string()));
                }
                "error" => return Err(stream_error(&id, &v.to_string())),
                _ => {}
            }
            if finish.is_some() {
                break;
            }
        }
        let Some(finish) = finish else {
            return Err(http::truncated(&id, "`response.completed`"));
        };
        usage.thinking = level;
        // Hitting the token limit can cut tool-call arguments off mid-JSON: keep `Length`
        // and drop the calls instead of running half-formed ones.
        if finish != FinishReason::Stop {
            send_done(&tx, finish, usage).await;
            return Ok(());
        }
        let mut citations = crate::web_search::Citations::default();
        for c in cites {
            let passage = texts
                .get(&c.item)
                .and_then(|t| t.get(c.start..c.end))
                .map(|p| p.iter().collect::<String>());
            let cited = passage.and_then(|p| crate::web_search::field(&json!({ "t": p }), "t"));
            citations.add(&c.url, c.title, cited);
        }
        let any_call = !calls.is_empty();
        for p in calls.into_values() {
            let call = ToolCall {
                id: if p.id.is_empty() {
                    new_call_id("call")
                } else {
                    p.id
                },
                name: p.name,
                arguments: finish_tool_args(&p.args),
            };
            emit(&tx, StreamEvent::ToolCall { call }).await?;
        }
        citations.send(&tx).await?;
        let finish = if any_call {
            FinishReason::ToolCalls
        } else {
            FinishReason::Stop
        };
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

fn usage_of(u: &Value) -> Usage {
    let n = |v: &Value| v.as_u64().unwrap_or(0) as u32;
    Usage {
        input_tokens: n(&u["input_tokens"]),
        output_tokens: n(&u["output_tokens"]),
        // Part of `input_tokens`: OpenAI caches automatically.
        cached_input_tokens: n(&u["input_tokens_details"]["cached_tokens"]),
        ..Default::default()
    }
}
