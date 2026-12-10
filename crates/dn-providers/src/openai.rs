//! OpenAI Chat Completions, used for OpenAI itself and every OpenAI-compatible server.

use crate::adapter::{Inner, ModelInfo, ProviderAdapter, ProviderKind, ServerFamily, text_of};
use crate::http::{self, Call, OptionalParam, bad_response, stream_error};
use crate::policy::is_reasoning_model;
use crate::util::{BoxFuture, Emit, event_stream};
use crate::{emit, finish_tool_args, new_call_id, send_done};
use dn_core::CoreError;
use dn_core::chat::{
    ChatMessage, ChatModel, ChatRequest, EventStream, FinishReason, Role, StreamEvent, ToolCall,
    Usage,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) struct OpenAi(pub Arc<Inner>);

const OPTIONAL: &[OptionalParam] = &[
    OptionalParam::new("temperature"),
    OptionalParam::new("reasoning_effort"),
    OptionalParam {
        rename_to: Some("max_completion_tokens"),
        ..OptionalParam::new("max_tokens")
    },
    OptionalParam::new("max_completion_tokens"),
    OptionalParam::new("stream_options"),
    // Thinking switches for local servers; a model/server that can't think rejects them.
    OptionalParam {
        aliases: &["thinking", "enable_thinking"],
        ..OptionalParam::new("chat_template_kwargs")
    },
    OptionalParam {
        aliases: &["thinking"],
        ..OptionalParam::new("think")
    },
];

impl OpenAi {
    fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = vec![("accept", "text/event-stream".to_string())];
        if let Some(k) = self.0.key() {
            h.push(("authorization", format!("Bearer {k}")));
        }
        h
    }
}

pub(crate) fn body(inner: &Inner, model: &str, req: &ChatRequest) -> Value {
    let official = inner.cfg.kind == ProviderKind::OpenAi;
    let reasoning = is_reasoning_model(model);
    let mut b = json!({
        "model": model,
        "messages": req.messages.iter().map(message).collect::<Vec<_>>(),
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    let o = b.as_object_mut().expect("object");
    if let Some(n) = req.max_tokens {
        let key = if official {
            "max_completion_tokens"
        } else {
            "max_tokens"
        };
        o.insert(key.into(), json!(n));
    }
    // OpenAI reasoning models only accept the default temperature.
    if let Some(t) = req.temperature
        && !(official && reasoning)
    {
        o.insert("temperature".into(), crate::f32_json(t));
    }
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({"type": "function", "function": {
                    "name": t.name, "description": t.description, "parameters": t.input_schema}})
            })
            .collect();
        o.insert("tools".into(), json!(tools));
    }
    // Its own search (#369): Chat Completions takes no limit on searches, so `max_uses`
    // isn't sent. A model that can't search rejects the field: that error is shown.
    if official && req.native_web_search.is_some() {
        o.insert("web_search_options".into(), json!({}));
    }
    if let Some(schema) = &req.response_schema {
        o.insert(
            "response_format".into(),
            json!({"type": "json_schema", "json_schema": {"name": "response", "schema": schema}}),
        );
    }
    // Local servers: each family has its own switch, driven by the same policy. These go
    // with every request (on or off), so the server's default never decides.
    let family = if official {
        ServerFamily::Unknown
    } else {
        inner.cfg.server_family
    };
    match family {
        ServerFamily::LlamaCpp | ServerFamily::Vllm => {
            let on = inner.cfg.reasoning.thinking(req);
            o.insert(
                "chat_template_kwargs".into(),
                json!({"enable_thinking": on}),
            );
            return b;
        }
        ServerFamily::Ollama => {
            o.insert("think".into(), json!(inner.cfg.reasoning.thinking(req)));
            return b;
        }
        ServerFamily::LmStudio => {}
        // A custom server we don't recognise (#696) gets the same switch as a llama.cpp
        // one, so the server's name never decides whether thinking is off. A server that
        // can't take it rejects the field and the OPTIONAL list handles that.
        ServerFamily::Unknown if !official => {
            let on = inner.cfg.reasoning.thinking(req);
            o.insert(
                "chat_template_kwargs".into(),
                json!({"enable_thinking": on}),
            );
        }
        ServerFamily::Unknown => {}
    }
    if reasoning {
        let on = inner.cfg.reasoning.thinking(req);
        let effort = match (on, official) {
            (true, _) => "medium",
            (false, true) if model.starts_with("gpt-5") => "minimal",
            (false, true) => "low",
            (false, false) => "none",
        };
        o.insert("reasoning_effort".into(), json!(effort));
    }
    b
}

fn message(m: &ChatMessage) -> Value {
    match m.role {
        Role::System => json!({"role": "system", "content": text_of(&m.content)}),
        Role::User => json!({"role": "user", "content": text_of(&m.content)}),
        Role::Assistant => {
            let text = text_of(&m.content);
            let mut v = json!({"role": "assistant",
                "content": if text.is_empty() { Value::Null } else { json!(text) }});
            if !m.tool_calls.is_empty() {
                v["tool_calls"] = m
                    .tool_calls
                    .iter()
                    .map(|c| {
                        json!({"id": c.id, "type": "function",
                            "function": {"name": c.name, "arguments": c.arguments.to_string()}})
                    })
                    .collect();
            }
            v
        }
        Role::Tool => json!({"role": "tool",
            "tool_call_id": m.tool_call_id.clone().unwrap_or_default(),
            "content": text_of(&m.content)}),
    }
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    args: String,
}

/// Parses an OpenAI-style SSE body into stream events.
pub(crate) async fn run(inner: Arc<Inner>, req: ChatRequest, tx: Emit) {
    let id = inner.id().to_string();
    let result = async {
        // Only OpenAI itself searches (#369); a compatible server refuses, never answers
        // without searching.
        if req.native_web_search.is_some() && inner.cfg.kind != ProviderKind::OpenAi {
            return Err(crate::web_search::unsupported(&id));
        }
        let model = inner.model_id(&req)?;
        let resp = http::send(Call {
            client: &inner.client,
            provider_id: &id,
            method: reqwest::Method::POST,
            url: format!("{}/chat/completions", inner.base),
            headers: OpenAi(inner.clone()).headers(),
            body: Some(body(&inner, &model, &req)),
            optional: OPTIONAL.to_vec(),
            first_byte: inner.cfg.first_byte_timeout,
        })
        .await?;
        let mut calls: BTreeMap<u64, PartialCall> = BTreeMap::new();
        let mut finish = None;
        // `[DONE]` or a `finish_reason` ends a complete stream; EOF before either is a cut-off.
        let mut terminal = false;
        let mut usage = Usage::default();
        // The answer's text so far, in chars, for the passages its citations point at.
        let mut text: Vec<char> = Vec::new();
        let mut cites: Vec<(String, Option<String>, usize, usize)> = Vec::new();
        let mut sse = http::SseReader::new(&id, resp, &inner.cfg);
        while let Some(ev) = sse.next().await? {
            if ev.data.trim() == "[DONE]" {
                terminal = true;
                break;
            }
            let v: Value = serde_json::from_str(&ev.data).map_err(|e| bad_response(&id, e))?;
            if let Some(err) = v.get("error") {
                return Err(stream_error(&id, &err.to_string()));
            }
            if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
                usage.input_tokens = u["prompt_tokens"].as_u64().unwrap_or(0) as u32;
                usage.output_tokens = u["completion_tokens"].as_u64().unwrap_or(0) as u32;
                // Part of `prompt_tokens` (OpenAI caches automatically; servers that don't
                // report it leave 0).
                usage.cached_input_tokens = u["prompt_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .unwrap_or(0) as u32;
            }
            let Some(choice) = v["choices"].get(0) else {
                continue;
            };
            let delta = &choice["delta"];
            for key in ["reasoning_content", "reasoning"] {
                if let Some(t) = delta[key].as_str().filter(|t| !t.is_empty()) {
                    emit(&tx, StreamEvent::ReasoningDelta { text: t.into() }).await?;
                }
            }
            for a in delta["annotations"].as_array().into_iter().flatten() {
                let c = &a["url_citation"];
                // Kept to the pages a message can show; a repeat of one page isn't counted.
                if a["type"] == "url_citation"
                    && let Some(url) = c["url"].as_str()
                    && cites.len() < crate::web_search::MAX_CITATIONS
                    && !cites.iter().any(|(u, ..)| u == url)
                {
                    let at = |k: &str| c[k].as_u64().unwrap_or(0) as usize;
                    let title = crate::web_search::field(c, "title");
                    cites.push((url.to_owned(), title, at("start_index"), at("end_index")));
                }
            }
            if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
                text.extend(t.chars());
                emit(&tx, StreamEvent::TextDelta { text: t.into() }).await?;
            }
            for tc in delta["tool_calls"].as_array().into_iter().flatten() {
                let idx = tc["index"].as_u64().unwrap_or(0);
                let p = calls.entry(idx).or_default();
                if let Some(s) = tc["id"].as_str() {
                    p.id = s.into();
                }
                if let Some(s) = tc["function"]["name"].as_str() {
                    p.name.push_str(s);
                }
                if let Some(s) = tc["function"]["arguments"].as_str() {
                    p.args.push_str(s);
                }
            }
            if let Some(f) = choice["finish_reason"].as_str() {
                terminal = true;
                finish = Some(match f {
                    "length" => FinishReason::Length,
                    "tool_calls" | "function_call" => FinishReason::ToolCalls,
                    _ => FinishReason::Stop,
                });
            }
        }
        if !terminal {
            return Err(http::truncated(&id, "`[DONE]` or a finish_reason"));
        }
        // Hitting the token limit can cut tool-call arguments off mid-JSON: keep `Length`
        // and drop the calls instead of running half-formed ones.
        if finish == Some(FinishReason::Length) {
            send_done(&tx, FinishReason::Length, usage).await;
            return Ok(());
        }
        let mut citations = crate::web_search::Citations::default();
        for (url, title, start, end) in cites {
            let passage = text.get(start..end).map(|p| p.iter().collect::<String>());
            let cited = passage.and_then(|p| crate::web_search::field(&json!({ "t": p }), "t"));
            citations.add(&url, title, cited);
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
        let finish = match (any_call, finish) {
            (true, _) => FinishReason::ToolCalls,
            (false, Some(f)) => f,
            (false, None) => FinishReason::Stop,
        };
        citations.send(&tx).await?;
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

impl ChatModel for OpenAi {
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

impl ProviderAdapter for OpenAi {
    fn provider_id(&self) -> &str {
        self.0.id()
    }

    fn kind(&self) -> ProviderKind {
        self.0.cfg.kind
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<ModelInfo>, CoreError>> {
        Box::pin(async move {
            let id = self.0.id();
            let mut headers = self.headers();
            headers[0].1 = "application/json".into();
            let resp = http::send(Call {
                client: &self.0.client,
                provider_id: id,
                method: reqwest::Method::GET,
                url: format!("{}/models", self.0.base),
                headers,
                body: None,
                optional: vec![],
                first_byte: self.0.cfg.first_byte_timeout,
            })
            .await?;
            let v = http::json(id, resp).await?;
            let data = v["data"]
                .as_array()
                .ok_or_else(|| bad_response(id, "models: missing `data`"))?;
            let mut models: Vec<ModelInfo> = data
                .iter()
                .filter_map(|m| m["id"].as_str())
                .map(|m| ModelInfo {
                    id: m.into(),
                    display_name: None,
                    context_window: None,
                    methods: vec![],
                    tool_calls: None,
                    embedding: None,
                })
                .collect();
            if self.0.cfg.kind == ProviderKind::OpenAiCompatible {
                let owned_by = data.iter().find_map(|m| m["owned_by"].as_str());
                crate::servers::annotate(&self.0, &mut models, owned_by).await;
            }
            Ok(models)
        })
    }
}
