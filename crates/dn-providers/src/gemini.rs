//! Google Gemini API (`streamGenerateContent?alt=sse`).

use crate::adapter::{Inner, ModelInfo, ProviderAdapter, ProviderKind, text_of};
use crate::http::{self, Call, OptionalParam, bad_response, stream_error};
use crate::policy::{Effort, is_reasoning_model};
use crate::thinking::{self, gemini_major, level_name};
use crate::util::{BoxFuture, Emit, event_stream};
use crate::{emit, new_call_id, send_done};
use dn_core::CoreError;
use dn_core::chat::ThinkingLevel;
use dn_core::chat::{
    ChatMessage, ChatModel, ChatRequest, EventStream, FinishReason, ProviderState, Role,
    StreamEvent, ToolCall, Usage,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) struct Gemini(pub Arc<Inner>);

const OPTIONAL: &[OptionalParam] = &[
    OptionalParam {
        aliases: &["thinking", "thinking_budget"],
        ..OptionalParam::new("generationConfig.thinkingConfig")
    },
    OptionalParam::new("generationConfig.temperature"),
];

fn headers(inner: &Inner, accept: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![("accept", accept.to_string())];
    if let Some(k) = inner.key() {
        h.push(("x-goog-api-key", k.to_string()));
    }
    h
}

/// The thought signatures this provider and model left on an assistant turn, one per tool
/// call in order (null where a call had none), from [`ChatMessage::provider_state`] (in
/// memory only). Gemini thinking models need them back with the function calls. `None`:
/// no state from this provider and model (never made, or lost in a restart).
fn signatures_of(inner: &Inner, model: &str, m: &ChatMessage) -> Option<Vec<Value>> {
    let st = m.provider_state.as_ref()?;
    if st.provider_id != inner.id() || st.model_id != model {
        return None;
    }
    Some(st.data.as_array().cloned().unwrap_or_default())
}

/// Gemini 3 needs the turn's signatures back on a tool-result continuation, and they are
/// kept in memory only: after a restart they are gone. Fail before sending, rather than
/// send a request Gemini refuses.
fn lost_signatures(
    inner: &Inner,
    provider_id: &str,
    model: &str,
    req: &ChatRequest,
) -> Result<(), CoreError> {
    let m = model.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    let gemini3 = thinking::gemini_major(m.strip_prefix("gemini-").unwrap_or(m)) >= 3;
    let continuing_tools = req.messages.last().is_some_and(|m| m.role == Role::Tool);
    let carried = req
        .messages
        .iter()
        .rev()
        .find(|m| m.role == Role::Assistant)
        .is_some_and(|m| !m.tool_calls.is_empty() && signatures_of(inner, model, m).is_some());
    if gemini3 && continuing_tools && !carried {
        return Err(http::unavailable(
            format!(
                "{model} can't go on with this answer: its thinking was lost when Almend \
                 restarted. Retry to answer again."
            ),
            format!("{provider_id}: {model} tool continuation without its thought signatures"),
            vec![dn_core::RecoveryAction::Retry {
                after_seconds: None,
            }],
        ));
    }
    Ok(())
}

pub(crate) fn body(inner: &Inner, model: &str, req: &ChatRequest) -> Value {
    let mut system = Vec::new();
    let mut contents: Vec<Value> = Vec::new();
    let mut names: HashMap<&str, &str> = HashMap::new();
    let mut push = |role: &str, parts: Vec<Value>| {
        if let Some(last) = contents.last_mut()
            && last["role"] == role
        {
            last["parts"].as_array_mut().expect("array").extend(parts);
            return;
        }
        contents.push(json!({"role": role, "parts": parts}));
    };
    for m in &req.messages {
        let text = text_of(&m.content);
        match m.role {
            Role::System => system.push(text),
            Role::User => push("user", vec![json!({"text": text})]),
            Role::Assistant => {
                let mut parts = Vec::new();
                if !text.is_empty() {
                    parts.push(json!({"text": text}));
                }
                let sigs = signatures_of(inner, model, m).unwrap_or_default();
                for (i, c) in m.tool_calls.iter().enumerate() {
                    names.insert(c.id.as_str(), c.name.as_str());
                    let mut p = json!({"functionCall": {"name": c.name, "args": c.arguments}});
                    if let Some(sig) = sigs.get(i).and_then(Value::as_str) {
                        p["thoughtSignature"] = json!(sig);
                    }
                    parts.push(p);
                }
                push("model", parts);
            }
            Role::Tool => {
                let call_id = m.tool_call_id.as_deref().unwrap_or_default();
                let name = names.get(call_id).copied().unwrap_or(call_id);
                push(
                    "user",
                    vec![
                        json!({"functionResponse": {"name": name, "response": {"content": text}}}),
                    ],
                );
            }
        }
    }
    let mut gc = serde_json::Map::new();
    if let Some(n) = req.max_tokens {
        gc.insert("maxOutputTokens".into(), json!(n));
    }
    if let Some(t) = req.temperature {
        gc.insert("temperature".into(), crate::f32_json(t));
    }
    if let Some(schema) = &req.response_schema {
        gc.insert("responseMimeType".into(), json!("application/json"));
        gc.insert("responseJsonSchema".into(), schema.clone());
    }
    if is_reasoning_model(model) {
        gc.insert(
            "thinkingConfig".into(),
            thinking_config(model, inner.cfg.reasoning.effort(req), req.thinking),
        );
    }
    let mut b = json!({"contents": contents});
    let o = b.as_object_mut().expect("object");
    if !system.is_empty() {
        o.insert(
            "systemInstruction".into(),
            json!({"parts": [{"text": system.join("\n\n")}]}),
        );
    }
    let mut tools = Vec::new();
    if !req.tools.is_empty() {
        let decls: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({"name": t.name, "description": t.description, "parametersJsonSchema": dn_core::chat::flat_schema(&t.input_schema)}))
            .collect();
        tools.push(json!({"functionDeclarations": decls}));
    }
    // Its own search (#369): grounding with Google Search, which takes no limit on
    // searches, so `max_uses` isn't sent. A model that can't ground rejects it: shown.
    if req.native_web_search.is_some() {
        tools.push(json!({"google_search": {}}));
    }
    if !tools.is_empty() {
        o.insert("tools".into(), json!(tools));
    }
    if !gc.is_empty() {
        o.insert("generationConfig".into(), Value::Object(gc));
    }
    b
}

/// The pages a grounded answer cited, each with the first passage that cites it.
fn citations(g: &Value) -> crate::web_search::Citations {
    let mut out = crate::web_search::Citations::default();
    let supports = g["groundingSupports"].as_array();
    for (i, chunk) in g["groundingChunks"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let web = &chunk["web"];
        let Some(uri) = web["uri"].as_str() else {
            continue;
        };
        let passage = supports.into_iter().flatten().find(|s| {
            s["groundingChunkIndices"]
                .as_array()
                .is_some_and(|ix| ix.iter().any(|x| x.as_u64() == Some(i as u64)))
        });
        let cited = passage.and_then(|s| crate::web_search::field(&s["segment"], "text"));
        out.add(uri, crate::web_search::field(web, "title"), cited);
    }
    out
}

async fn run(inner: Arc<Inner>, req: ChatRequest, tx: Emit) {
    let id = inner.id().to_string();
    let result: Result<(), CoreError> = async {
        let model = inner.model_id(&req)?;
        thinking::chosen(ProviderKind::Gemini, &id, &model, &req)?;
        lost_signatures(&inner, &id, &model, &req)?;
        let sent = body(&inner, &model, &req);
        let level = thinking::gemini_sent(&model, &sent);
        let resp = http::send(Call {
            client: &inner.client,
            provider_id: &id,
            method: reqwest::Method::POST,
            url: format!(
                "{}/models/{model}:streamGenerateContent?alt=sse",
                inner.base
            ),
            headers: headers(&inner, "text/event-stream"),
            body: Some(sent),
            // A model with levels takes thinkingConfig, so a refusal of it is an error, never a
            // silent retry without it (the level sent is the one `Usage.thinking` reports).
            optional: if thinking::thinking_levels(ProviderKind::Gemini, &model).is_empty() {
                OPTIONAL.to_vec()
            } else {
                OPTIONAL
                    .iter()
                    .filter(|p| p.path != "generationConfig.thinkingConfig")
                    .cloned()
                    .collect()
            },
            first_byte: inner.cfg.first_byte_timeout,
        })
        .await?;
        let mut usage = Usage::default();
        let mut finish = FinishReason::Stop;
        let mut n_calls = 0u32;
        // One per call, in order (null where a call has none).
        let mut signatures: Vec<Value> = Vec::new();
        let mut finished = false;
        // Gemini sends the answer's grounding with its later chunks; the last one is whole.
        let mut grounding = Value::Null;
        let mut sse = http::SseReader::new(&id, resp, &inner.cfg);
        while let Some(ev) = sse.next().await? {
            let v: Value = serde_json::from_str(&ev.data).map_err(|e| bad_response(&id, e))?;
            if let Some(err) = v.get("error") {
                return Err(stream_error(&id, &err.to_string()));
            }
            if let Some(reason) = v["promptFeedback"]["blockReason"].as_str() {
                // The reason is Gemini's enum (SAFETY, OTHER…), as an error type.
                let detail = serde_json::json!({ "type": format!("prompt_blocked:{reason}") });
                return Err(stream_error(&id, &detail.to_string()));
            }
            if let Some(u) = v.get("usageMetadata") {
                usage.input_tokens = u["promptTokenCount"].as_u64().unwrap_or(0) as u32;
                usage.output_tokens = (u["candidatesTokenCount"].as_u64().unwrap_or(0)
                    + u["thoughtsTokenCount"].as_u64().unwrap_or(0))
                    as u32;
            }
            let Some(cand) = v["candidates"].get(0) else {
                continue;
            };
            if let Some(g) = cand.get("groundingMetadata") {
                grounding = g.clone();
            }
            for part in cand["content"]["parts"].as_array().into_iter().flatten() {
                if let Some(fc) = part.get("functionCall") {
                    let call_id = fc["id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .unwrap_or_else(|| new_call_id("gm"));
                    signatures.push(part["thoughtSignature"].clone());
                    n_calls += 1;
                    let call = ToolCall {
                        id: call_id,
                        name: fc["name"].as_str().unwrap_or_default().into(),
                        arguments: fc.get("args").cloned().unwrap_or_else(|| json!({})),
                    };
                    emit(&tx, StreamEvent::ToolCall { call }).await?;
                } else if let Some(t) = part["text"].as_str().filter(|t| !t.is_empty()) {
                    let ev = if part["thought"].as_bool() == Some(true) {
                        StreamEvent::ReasoningDelta { text: t.into() }
                    } else {
                        StreamEvent::TextDelta { text: t.into() }
                    };
                    emit(&tx, ev).await?;
                }
            }
            if let Some(f) = cand["finishReason"].as_str() {
                finished = true;
                finish = match f {
                    "MAX_TOKENS" => FinishReason::Length,
                    "STOP" | "FINISH_REASON_UNSPECIFIED" => FinishReason::Stop,
                    "SAFETY"
                    | "RECITATION"
                    | "BLOCKLIST"
                    | "PROHIBITED_CONTENT"
                    | "SPII"
                    | "MALFORMED_FUNCTION_CALL" => FinishReason::Error,
                    _ => FinishReason::Stop,
                };
            }
        }
        if !finished {
            return Err(http::truncated(&id, "a finishReason"));
        }
        if n_calls > 0 && finish == FinishReason::Stop {
            finish = FinishReason::ToolCalls;
        }
        // A grounded answer used Google Search, with or without sources it cites.
        if grounding.as_object().is_some_and(|o| !o.is_empty()) {
            emit(&tx, StreamEvent::WebSearchRan).await?;
        }
        citations(&grounding).send(&tx).await?;
        // Google's Search Suggestions, unchanged: its terms require showing them with the
        // grounded answer (#707). The app checks the size and where they came from.
        if let Some(html) = grounding["searchEntryPoint"]["renderedContent"]
            .as_str()
            .filter(|h| !h.is_empty())
        {
            emit(&tx, StreamEvent::SearchSuggestions { html: html.into() }).await?;
        }
        // The turn's continuation needs its signatures back (in memory only).
        if n_calls > 0 {
            let state = ProviderState {
                provider_id: id.clone(),
                model_id: model.clone(),
                data: Value::Array(signatures),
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

impl ChatModel for Gemini {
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

impl ProviderAdapter for Gemini {
    fn provider_id(&self) -> &str {
        self.0.id()
    }

    fn kind(&self) -> ProviderKind {
        ProviderKind::Gemini
    }

    fn list_models(&self) -> BoxFuture<'_, Result<Vec<ModelInfo>, CoreError>> {
        Box::pin(async move {
            let id = self.0.id();
            let resp = http::send(Call {
                client: &self.0.client,
                provider_id: id,
                method: reqwest::Method::GET,
                url: format!("{}/models?pageSize=1000", self.0.base),
                headers: headers(&self.0, "application/json"),
                body: None,
                optional: vec![],
                first_byte: self.0.cfg.first_byte_timeout,
            })
            .await?;
            let v = http::json(id, resp).await?;
            let data = v["models"]
                .as_array()
                .ok_or_else(|| bad_response(id, "models: missing `models`"))?;
            Ok(data
                .iter()
                .filter_map(|m| {
                    let name = m["name"].as_str()?;
                    Some(ModelInfo {
                        id: name.strip_prefix("models/").unwrap_or(name).into(),
                        display_name: m["displayName"].as_str().map(Into::into),
                        context_window: m["inputTokenLimit"].as_u64().map(|n| n as u32),
                        methods: m["supportedGenerationMethods"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|x| x.as_str().map(Into::into))
                            .collect(),
                        tool_calls: None,
                        embedding: None,
                        runs_remotely: None,
                        thinking_levels: thinking::thinking_levels(ProviderKind::Gemini, name),
                    })
                })
                .collect())
        })
    }
}

/// `generationConfig.thinkingConfig` for a Gemini thinking model. Gemini 3 and later take
/// `thinkingLevel` and can't stop thinking (`low` is in every model's list); 2.5 takes
/// `thinkingBudget`, where 2.5 Pro can't go below 128 tokens.
/// A per-chat level (`chosen`, already checked against the model's list) is used as it is.
fn thinking_config(model: &str, effort: Effort, chosen: Option<ThinkingLevel>) -> Value {
    let m = model.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    let rest = m.strip_prefix("gemini-").unwrap_or(m);
    let major = gemini_major(rest);
    if let Some(l) = chosen {
        return if major >= 3 {
            json!({"includeThoughts": true, "thinkingLevel": level_name(l)})
        } else {
            match l {
                ThinkingLevel::Off => json!({"thinkingBudget": 0}),
                ThinkingLevel::Low => json!({"includeThoughts": true, "thinkingBudget": 1024}),
                ThinkingLevel::High if rest.starts_with("2.5-pro") => {
                    json!({"includeThoughts": true, "thinkingBudget": 32768})
                }
                ThinkingLevel::High => json!({"includeThoughts": true, "thinkingBudget": 24576}),
                _ => json!({"includeThoughts": true, "thinkingBudget": -1}),
            }
        };
    }
    if major >= 3 {
        return match effort {
            Effort::Medium => json!({"includeThoughts": true}),
            Effort::Low => json!({"includeThoughts": true, "thinkingLevel": "low"}),
            // Flash models (but 3.8) go down to `minimal`; `low` is in every list.
            Effort::Off if rest.contains("flash") && !rest.starts_with("3.8") => {
                json!({"thinkingLevel": "minimal"})
            }
            Effort::Off => json!({"thinkingLevel": "low"}),
        };
    }
    match effort {
        Effort::Off if rest.starts_with("2.5-pro") => json!({"thinkingBudget": 128}),
        Effort::Off => json!({"thinkingBudget": 0}),
        Effort::Low | Effort::Medium => json!({"includeThoughts": true, "thinkingBudget": -1}),
    }
}

#[cfg(test)]
mod thinking_tests {
    use super::{Effort, thinking_config};
    use serde_json::json;

    #[test]
    fn each_gemini_generation_gets_a_config_it_accepts() {
        assert_eq!(
            thinking_config("gemini-3-flash-preview", Effort::Off, None),
            json!({"thinkingLevel": "minimal"})
        );
        assert_eq!(
            thinking_config("gemini-3.8-flash", Effort::Off, None),
            json!({"thinkingLevel": "low"})
        );
        assert_eq!(
            thinking_config("gemini-2.5-flash", Effort::Off, None),
            json!({"thinkingBudget": 0})
        );
        assert_eq!(
            thinking_config("gemini-2.5-pro", Effort::Off, None),
            json!({"thinkingBudget": 128})
        );
        assert_eq!(
            thinking_config("models/gemini-2.5-pro", Effort::Medium, None),
            json!({"includeThoughts": true, "thinkingBudget": -1})
        );
        assert_eq!(
            thinking_config("gemini-3-pro-preview", Effort::Off, None),
            json!({"thinkingLevel": "low"})
        );
        assert_eq!(
            thinking_config("gemini-3.1-flash-lite", Effort::Low, None),
            json!({"includeThoughts": true, "thinkingLevel": "low"})
        );
        assert_eq!(
            thinking_config("gemini-3-flash-preview", Effort::Medium, None),
            json!({"includeThoughts": true})
        );
    }
}
