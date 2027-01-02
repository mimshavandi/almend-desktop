//! End-to-end adapter tests against the fixture server (no network, no keys).

mod common;

use common::{Reply, serve};
use dn_core::chat::{
    ChatMessage, ChatRequest, FinishReason, Reasoning, Role, StreamEvent, ToolCall, ToolSpec, Usage,
};
use dn_core::{CoreError, RecoveryAction};
use dn_providers::{ProviderConfig, ProviderKind, build, next_event};
use dn_secrets::{MemoryStore, Secret, SecretId};
use serde_json::json;
use std::sync::Arc;

const FAKE_KEY: &str = "test-key-not-real";

fn cfg(id: &str, kind: ProviderKind, base: &str) -> ProviderConfig {
    ProviderConfig::new(id, kind)
        .with_base_url(base)
        .with_key(Secret::new(FAKE_KEY))
}

fn request(model: &str, caller: &str) -> ChatRequest {
    ChatRequest {
        thinking: None,
        model: model.parse().unwrap(),
        messages: vec![
            ChatMessage::text(Role::System, "Be brief."),
            ChatMessage::text(Role::User, "Say hello."),
        ],
        tools: vec![],
        max_tokens: Some(256),
        temperature: Some(0.2),
        response_schema: None,
        reasoning: Reasoning::Auto,
        caller: caller.into(),
        cache_prefix: None,
        adapter: None,
        native_web_search: None,
    }
}

const COMPAT_MODEL: &str = "remote:ollama:qwen3:8b";

/// An OpenAI-compatible server (Chat Completions) at `base`.
fn chat_completions(base: &str) -> ProviderConfig {
    ProviderConfig::new("ollama", ProviderKind::OpenAiCompatible).with_base_url(base)
}

fn weather_tool() -> ToolSpec {
    ToolSpec {
        name: "get_weather".into(),
        description: "Current weather for a city".into(),
        input_schema: json!({"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}),
    }
}

/// A conversation that already ran one tool, so the adapters must map tool calls and
/// tool results back into the provider's format.
fn with_tool_history(mut req: ChatRequest, call_id: &str) -> ChatRequest {
    req.tools = vec![weather_tool()];
    req.messages.push(ChatMessage {
        role: Role::Assistant,
        content: vec![],
        tool_calls: vec![ToolCall {
            id: call_id.into(),
            name: "get_weather".into(),
            arguments: json!({"city": "Paris"}),
        }],
        tool_call_id: None,
        web_citations: vec![],
        search_suggestions: None,
        provider_state: None,
    });
    req.messages.push(ChatMessage {
        role: Role::Tool,
        content: vec![dn_core::chat::ContentPart::Text {
            text: "18°C, cloudy".into(),
        }],
        tool_calls: vec![],
        tool_call_id: Some(call_id.into()),
        web_citations: vec![],
        search_suggestions: None,
        provider_state: None,
    });
    req
}

async fn collect(
    model: &dyn dn_core::chat::ChatModel,
    req: ChatRequest,
) -> Result<Vec<StreamEvent>, CoreError> {
    let mut s = model.chat(req);
    let mut out = Vec::new();
    while let Some(ev) = next_event(&mut s).await {
        out.push(ev?);
    }
    Ok(out)
}

fn text(evs: &[StreamEvent]) -> String {
    evs.iter()
        .filter_map(|e| match e {
            StreamEvent::TextDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn reasoning(evs: &[StreamEvent]) -> String {
    evs.iter()
        .filter_map(|e| match e {
            StreamEvent::ReasoningDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn calls(evs: &[StreamEvent]) -> Vec<ToolCall> {
    evs.iter()
        .filter_map(|e| match e {
            StreamEvent::ToolCall { call } => Some(call.clone()),
            _ => None,
        })
        .collect()
}

fn done(evs: &[StreamEvent]) -> (FinishReason, Usage) {
    match evs.last() {
        Some(StreamEvent::Done {
            finish_reason,
            usage,
        }) => (*finish_reason, *usage),
        other => panic!("last event not Done: {other:?}"),
    }
}

fn text_deltas(evs: &[StreamEvent]) -> usize {
    evs.iter()
        .filter(|e| matches!(e, StreamEvent::TextDelta { .. }))
        .count()
}

// ---------- Adapters ----------

/// A LoRA adapter can't be applied by a provider: the request is refused before anything is
/// sent, never answered without it (#589).
#[tokio::test]
async fn every_provider_refuses_an_adapter() {
    for (kind, model) in [
        (ProviderKind::OpenAi, "byok:p:gpt-4o-mini"),
        (ProviderKind::Anthropic, "byok:p:claude"),
        (ProviderKind::Gemini, "byok:p:gemini"),
    ] {
        let srv = serve(vec![]).await;
        let p = build(cfg("p", kind, &srv.base)).unwrap();
        let mut req = request(model, "chat.reply");
        req.adapter = Some(dn_core::chat::AdapterRef {
            id: "cve".into(),
            scale: 1.0,
        });
        let err = collect(&*p, req).await.unwrap_err();
        assert!(err.to_string().contains("adapter"), "{kind:?}: {err}");
        assert!(srv.requests().is_empty(), "{kind:?}: nothing is sent");
    }
}

// ---------- OpenAI ----------

#[tokio::test]
async fn openai_streams_text() {
    let srv = serve(vec![Reply::sse("openai/text.sse")]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let evs = collect(&*p, request("byok:openai:gpt-4o-mini", "chat.reply"))
        .await
        .unwrap();
    assert_eq!(text(&evs), "Hello from OpenAI.");
    assert_eq!(text_deltas(&evs), 3);
    assert_eq!(
        done(&evs),
        (
            FinishReason::Stop,
            Usage {
                input_tokens: 12,
                output_tokens: 4,
                ..Default::default()
            }
        )
    );
    let r = &srv.requests()[0];
    // OpenAI itself goes through its Responses API (#699), and nothing is kept there.
    assert_eq!((r.method.as_str(), r.path.as_str()), ("POST", "/responses"));
    assert_eq!(
        r.header("authorization"),
        Some(&*format!("Bearer {FAKE_KEY}"))
    );
    assert_eq!(r.body["model"], "gpt-4o-mini");
    assert_eq!(r.body["stream"], true);
    assert_eq!(r.body["store"], false);
    assert_eq!(r.body["max_output_tokens"], 256);
    assert_eq!(r.body["temperature"], 0.2);
    assert_eq!(
        r.body["input"],
        json!([
            {"role": "system", "content": "Be brief."},
            {"role": "user", "content": "Say hello."}
        ])
    );
    // Not a reasoning model: no reasoning effort.
    assert!(r.body.get("reasoning").is_none());
}

/// Compatible servers stay on Chat Completions.
#[tokio::test]
async fn compatible_streams_text_through_chat_completions() {
    let srv = serve(vec![Reply::sse("openai_compat/text.sse")]).await;
    let p = build(chat_completions(&srv.base)).unwrap();
    let evs = collect(&*p, request(COMPAT_MODEL, "chat.reply"))
        .await
        .unwrap();
    assert_eq!(text(&evs), "Hello from OpenAI.");
    assert_eq!(done(&evs).0, FinishReason::Stop);
    let r = &srv.requests()[0];
    assert_eq!(r.path, "/v1/chat/completions");
    assert_eq!(r.body["max_tokens"], 256);
    assert_eq!(
        r.body["messages"][0],
        json!({"role": "system", "content": "Be brief."})
    );
}

#[tokio::test]
async fn openai_and_compatible_report_cached_prompt_tokens() {
    let srv = serve(vec![
        Reply::sse("openai/cached.sse"),
        Reply::sse("openai_compat/cached.sse"),
    ])
    .await;
    let oa = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let cp = build(chat_completions(&srv.base)).unwrap();
    for (p, model) in [(&oa, "byok:openai:gpt-4o-mini"), (&cp, COMPAT_MODEL)] {
        let evs = collect(&**p, request(model, "chat.reply")).await.unwrap();
        assert_eq!(
            done(&evs).1,
            Usage {
                input_tokens: 2048,
                output_tokens: 4,
                cached_input_tokens: 1920,
                ..Default::default()
            },
            "{model}"
        );
    }
}

#[tokio::test]
async fn openai_tool_call_round_trip() {
    let srv = serve(vec![Reply::sse("openai/tool_call.sse")]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let req = with_tool_history(
        request("byok:openai:gpt-4o-mini", "chat.reply"),
        "call_prev",
    );
    let evs = collect(&*p, req).await.unwrap();
    assert_eq!(
        calls(&evs),
        vec![ToolCall {
            id: "call_REDACTED01".into(),
            name: "get_weather".into(),
            arguments: json!({"city": "Berlin"})
        }]
    );
    assert_eq!(done(&evs).0, FinishReason::ToolCalls);
    let b = &srv.requests()[0].body;
    assert_eq!(b["tools"][0]["type"], "function");
    assert_eq!(b["tools"][0]["name"], "get_weather");
    // An assistant turn with no text is only its call; the result is an item of its own.
    assert_eq!(
        b["input"][2],
        json!({"type": "function_call", "call_id": "call_prev", "name": "get_weather",
            "arguments": r#"{"city":"Paris"}"#})
    );
    assert_eq!(
        b["input"][3],
        json!({"type": "function_call_output", "call_id": "call_prev", "output": "18°C, cloudy"})
    );
    assert_eq!(b["input"].as_array().unwrap().len(), 4);
}

/// A tool whose schema lists alternatives at the top level (the artifact tools do, for the
/// local grammar): no hosted provider or compatible server is sent them, and the rest of the
/// schema is as it was.
fn tool_with_forms() -> ToolSpec {
    let mut t = weather_tool();
    t.input_schema["oneOf"] = json!([{"required": ["city"]}, {"required": ["zip"]}]);
    t.input_schema["anyOf"] = json!([{"required": ["city"]}]);
    t
}

#[tokio::test]
async fn no_provider_is_sent_the_alternatives_of_a_tool_schema() {
    let flat = weather_tool().input_schema;
    for (kind, name, model, file, at) in [
        (
            ProviderKind::OpenAi,
            "openai",
            "byok:openai:gpt-4o-mini",
            "openai/tool_call.sse",
            "/tools/0/parameters",
        ),
        (
            ProviderKind::Anthropic,
            "anthropic",
            "byok:anthropic:claude-sonnet-4-5",
            "anthropic/tool_call.sse",
            "/tools/0/input_schema",
        ),
        (
            ProviderKind::OpenAiCompatible,
            "ollama",
            COMPAT_MODEL,
            "openai_compat/tool_call.sse",
            "/tools/0/function/parameters",
        ),
    ] {
        let srv = serve(vec![Reply::sse(file)]).await;
        let p = if name == "ollama" {
            build(chat_completions(&srv.base)).unwrap()
        } else {
            build(cfg(name, kind, &srv.base)).unwrap()
        };
        let mut req = request(model, "chat.reply");
        req.tools = vec![tool_with_forms()];
        collect(&*p, req).await.unwrap();
        let sent = &srv.requests()[0].body;
        assert_eq!(sent.pointer(at), Some(&flat), "{name}: {sent}");
    }
}

#[tokio::test]
async fn compatible_tool_call_round_trip() {
    let srv = serve(vec![Reply::sse("openai_compat/tool_call.sse")]).await;
    let p = build(chat_completions(&srv.base)).unwrap();
    let req = with_tool_history(request(COMPAT_MODEL, "chat.reply"), "call_prev");
    let evs = collect(&*p, req).await.unwrap();
    assert_eq!(calls(&evs)[0].arguments, json!({"city": "Berlin"}));
    assert_eq!(done(&evs).0, FinishReason::ToolCalls);
    let b = &srv.requests()[0].body;
    assert_eq!(b["tools"][0]["function"]["name"], "get_weather");
    assert_eq!(b["messages"][2]["tool_calls"][0]["id"], "call_prev");
    assert_eq!(
        b["messages"][3],
        json!({"role": "tool", "tool_call_id": "call_prev", "content": "18°C, cloudy"})
    );
}

#[tokio::test]
async fn openai_reasoning_model_policy() {
    let srv = serve(vec![
        Reply::sse("openai/text.sse"),
        Reply::sse("openai/text.sse"),
        Reply::sse("openai/text.sse"),
    ])
    .await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    // Prose caller → thinking on; temperature dropped for reasoning models.
    collect(&*p, request("byok:openai:gpt-5-mini", "chat.reply"))
        .await
        .unwrap();
    // Non-prose caller → off.
    collect(&*p, request("byok:openai:gpt-5-mini", "chat.title"))
        .await
        .unwrap();
    // Structured output → off even for a prose caller.
    let mut r = request("byok:openai:gpt-5-mini", "chat.reply");
    r.response_schema = Some(json!({"type": "object"}));
    collect(&*p, r).await.unwrap();
    let reqs = srv.requests();
    assert_eq!(reqs[0].body["reasoning"], json!({"effort": "medium"}));
    assert!(reqs[0].body.get("temperature").is_none());
    assert_eq!(reqs[1].body["reasoning"], json!({"effort": "low"}));
    assert_eq!(reqs[2].body["reasoning"], json!({"effort": "low"}));
    assert_eq!(
        reqs[2].body["text"]["format"],
        json!({"type": "json_schema", "name": "response", "schema": {"type": "object"}})
    );
}

#[tokio::test]
async fn the_lowest_reasoning_level_sends_low_effort() {
    let srv = serve(vec![
        Reply::sse("openai/text.sse"),
        Reply::sse("openai/text.sse"),
        Reply::sse("openai_compat/reasoning_text.sse"),
    ])
    .await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    // A caller that writes artifacts, and an explicit `Low` on a prose caller.
    collect(&*p, request("byok:openai:gpt-5-mini", "artifact.update"))
        .await
        .unwrap();
    let mut r = request("byok:openai:gpt-5-mini", "chat.reply");
    r.reasoning = Reasoning::Low;
    collect(&*p, r).await.unwrap();
    // Chat Completions servers get `reasoning_effort`.
    let q = build(chat_completions(&format!("{}/v1", srv.base))).unwrap();
    let mut r = request(COMPAT_MODEL, "chat.reply");
    r.reasoning = Reasoning::Low;
    collect(&*q, r).await.unwrap();
    let reqs = srv.requests();
    assert_eq!(reqs[0].body["reasoning"], json!({"effort": "low"}));
    assert_eq!(reqs[1].body["reasoning"], json!({"effort": "low"}));
    assert_eq!(reqs[2].body["reasoning_effort"], "low");
}

#[tokio::test]
async fn openai_bad_key_is_model_unavailable_with_add_key_and_no_key_echo() {
    let srv = serve(vec![Reply::json(401, "openai/unauthorized.json")]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let err = collect(&*p, request("byok:openai:gpt-4o-mini", "chat.reply"))
        .await
        .unwrap_err();
    match err {
        CoreError::ModelUnavailable {
            recovery,
            developer_message,
            ..
        } => {
            assert_eq!(recovery, vec![RecoveryAction::AddProviderKey]);
            assert!(!developer_message.contains(FAKE_KEY));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn openai_list_models_and_validate() {
    let srv = serve(vec![
        Reply::json(200, "openai/models.json"),
        Reply::json(200, "openai/models.json"),
        Reply::json(401, "openai/unauthorized.json"),
    ])
    .await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let models = p.list_models().await.unwrap();
    assert_eq!(models.len(), 3);
    let caps = p.probe_capabilities("gpt-5-mini").await.unwrap();
    assert!(caps.chat && caps.tools && caps.reasoning);
    assert!(matches!(
        p.validate().await,
        Err(CoreError::ModelUnavailable { .. })
    ));
    assert_eq!(srv.requests()[0].path, "/models");
}

#[tokio::test]
async fn stream_is_incremental_and_drop_cancels() {
    let gate = Arc::new(tokio::sync::Notify::new());
    let mut reply = Reply::sse("openai_compat/text.sse");
    reply.gate = Some(gate.clone());
    let srv = serve(vec![reply]).await;
    let p = build(chat_completions(&srv.base)).unwrap();
    let mut s = p.chat(request(COMPAT_MODEL, "chat.reply"));
    // The server holds the rest of the body until `gate` fires, so getting an event now
    // proves we parse while the response is still open.
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), next_event(&mut s))
        .await
        .expect("first event before body end");
    assert_eq!(
        first,
        Some(Ok(StreamEvent::TextDelta {
            text: "Hello".into()
        }))
    );
    drop(s); // cancels the HTTP call
    gate.notify_one();
}

// ---------- OpenAI-compatible ----------

#[tokio::test]
async fn compatible_without_key_streams_reasoning_and_drops_unsupported_param_once() {
    let srv = serve(vec![
        Reply::json(400, "openai_compat/unsupported_param.json"),
        Reply::sse("openai_compat/reasoning_text.sse"),
    ])
    .await;
    let p = build(
        ProviderConfig::new("ollama", ProviderKind::OpenAiCompatible)
            .with_base_url(format!("{}/v1", srv.base)),
    )
    .unwrap();
    let evs = collect(&*p, request("remote:ollama:qwen3:8b", "chat.reply"))
        .await
        .unwrap();
    assert_eq!(text(&evs), "Hi there!");
    assert_eq!(reasoning(&evs), "The user greets me.");
    assert_eq!(done(&evs).1.output_tokens, 11);
    let reqs = srv.requests();
    assert_eq!(reqs.len(), 2, "retried exactly once");
    assert_eq!(reqs[0].path, "/v1/chat/completions");
    assert!(reqs[0].header("authorization").is_none());
    assert_eq!(reqs[0].body["reasoning_effort"], "medium");
    assert!(reqs[1].body.get("reasoning_effort").is_none());
    assert_eq!(reqs[1].body["max_tokens"], 256);
    assert_eq!(reqs[1].body["temperature"], 0.2);
}

#[tokio::test]
async fn second_unsupported_param_is_not_retried_again() {
    let srv = serve(vec![
        Reply::json(400, "openai_compat/unsupported_param.json"),
        Reply::json(400, "openai_compat/unsupported_param.json"),
    ])
    .await;
    let p = build(
        ProviderConfig::new("ollama", ProviderKind::OpenAiCompatible).with_base_url(&srv.base),
    )
    .unwrap();
    let err = collect(&*p, request("remote:ollama:qwen3:8b", "chat.reply"))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::ModelUnavailable { .. }));
    assert_eq!(srv.requests().len(), 2);
}

#[tokio::test]
async fn request_for_another_provider_is_rejected_not_rerouted() {
    let srv = serve(vec![]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let err = collect(
        &*p,
        request("byok:anthropic:claude-sonnet-4-5", "chat.reply"),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, CoreError::ModelUnavailable { .. }));
    assert!(srv.requests().is_empty());
}

// ---------- Anthropic ----------

#[tokio::test]
async fn anthropic_streams_text_and_thinking() {
    let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let evs = collect(
        &*p,
        request("byok:anthropic:claude-sonnet-4-5", "chat.reply"),
    )
    .await
    .unwrap();
    assert_eq!(text(&evs), "Hello from Claude.");
    assert_eq!(reasoning(&evs), "A short greeting is enough.");
    assert_eq!(
        done(&evs),
        (
            FinishReason::Stop,
            Usage {
                input_tokens: 21,
                output_tokens: 18,
                thinking: Some(dn_core::chat::ThinkingLevel::Medium),
                ..Default::default()
            }
        )
    );
    let r = &srv.requests()[0];
    assert_eq!(r.path, "/messages");
    assert_eq!(r.header("x-api-key"), Some(FAKE_KEY));
    assert_eq!(r.header("anthropic-version"), Some("2023-06-01"));
    assert_eq!(r.body["system"], "Be brief.");
    assert_eq!(r.body["messages"][0]["role"], "user");
    assert_eq!(r.body["thinking"]["type"], "enabled");
    assert!(
        r.body["max_tokens"].as_u64().unwrap()
            > r.body["thinking"]["budget_tokens"].as_u64().unwrap()
    );
    // Thinking requires default temperature.
    assert!(r.body.get("temperature").is_none());
}

/// Without a limit from the caller, a Claude model may write up to its own maximum: a
/// whole artifact in one tool call isn't cut at 8K.
#[tokio::test]
async fn anthropic_uses_the_models_output_limit_when_none_is_set() {
    let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-sonnet-5-5", "chat.reply");
    req.max_tokens = None;
    collect(&*p, req).await.unwrap();
    assert_eq!(srv.requests()[0].body["max_tokens"], 128_000);
}

/// Claude 4.7 and later reject `budget_tokens`: they get adaptive thinking, with a summary
/// so the thinking text isn't empty, and `effort` for the lowest level.
#[tokio::test]
async fn anthropic_newer_models_get_adaptive_thinking() {
    let cases = [
        // (model, reasoning, thinking, effort, temperature sent)
        (
            "claude-opus-4-7",
            Reasoning::On,
            json!({"type": "adaptive", "display": "summarized"}),
            None,
            false,
        ),
        (
            "claude-opus-4-7",
            Reasoning::Low,
            json!({"type": "adaptive", "display": "summarized"}),
            Some("low"),
            false,
        ),
        (
            "claude-opus-4-7",
            Reasoning::Off,
            json!({"type": "disabled"}),
            None,
            false,
        ),
        (
            "claude-sonnet-4-6",
            Reasoning::On,
            json!({"type": "adaptive", "display": "summarized"}),
            None,
            false,
        ),
        (
            "claude-haiku-5-5",
            Reasoning::Off,
            json!({"type": "disabled"}),
            None,
            false,
        ),
        // Always thinks: the lowest effort, and no sampling settings.
        (
            "claude-opus-5-5",
            Reasoning::Off,
            json!({"type": "adaptive"}),
            Some("low"),
            false,
        ),
        (
            "claude-fable-5-2",
            Reasoning::Off,
            json!({"type": "adaptive"}),
            Some("low"),
            false,
        ),
    ];
    for (model, reasoning, thinking, effort, temperature) in cases {
        let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
        let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
        let mut req = request(&format!("byok:anthropic:{model}"), "chat.reply");
        req.reasoning = reasoning;
        collect(&*p, req).await.unwrap();
        let b = &srv.requests()[0].body;
        assert_eq!(b["thinking"], thinking, "{model} {reasoning:?}");
        assert_eq!(
            b["output_config"]["effort"].as_str(),
            effort,
            "{model} {reasoning:?}"
        );
        assert_eq!(
            b.get("temperature").is_some(),
            temperature,
            "{model} {reasoning:?}"
        );
        assert_eq!(b["max_tokens"], 256, "{model}");
    }
}

/// Claude 4.6 takes a temperature when it doesn't think; 4.7 and later take none.
#[tokio::test]
async fn anthropic_temperature_only_where_the_model_takes_it() {
    for (model, sent) in [
        ("claude-sonnet-4-6", true),
        ("claude-opus-4-7", false),
        ("us.anthropic.claude-sonnet-5-v1:0", false),
    ] {
        let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
        let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
        let mut req = request(&format!("byok:anthropic:{model}"), "chat.title");
        req.reasoning = Reasoning::Off;
        collect(&*p, req).await.unwrap();
        let b = &srv.requests()[0].body;
        assert_eq!(b.get("temperature").is_some(), sent, "{model}");
        assert_eq!(b["thinking"], json!({"type": "disabled"}), "{model}");
    }
}

/// On a tool-result continuation, a model that can turn thinking off runs without it (its
/// earlier thinking can't be sent back yet); one that always thinks keeps the request's
/// effort instead of dropping to the lowest mid-turn.
#[tokio::test]
async fn anthropic_continuation_keeps_the_effort_of_a_model_that_always_thinks() {
    for (model, thinking, effort) in [("claude-opus-4-7", json!({"type": "disabled"}), None)] {
        let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
        let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
        let mut req = request(&format!("byok:anthropic:{model}"), "chat.reply");
        req.reasoning = Reasoning::On;
        let req = with_tool_history(req, "call_1");
        collect(&*p, req).await.unwrap();
        let b = &srv.requests()[0].body;
        assert_eq!(b["thinking"], thinking, "{model}");
        assert_eq!(b["output_config"]["effort"].as_str(), effort, "{model}");
    }
}

/// A model that always thinks can't continue a tool turn whose thinking was lost (a
/// restart): it fails before sending, with Retry; with its thinking it goes on thinking.
#[tokio::test]
async fn anthropic_always_thinking_model_without_its_thinking_fails_clearly() {
    let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-opus-5-5", "chat.reply");
    req.reasoning = Reasoning::On;
    let mut req = with_tool_history(req, "call_1");
    let err = collect(&*p, req.clone()).await.unwrap_err();
    let CoreError::ModelUnavailable {
        user_message,
        recovery,
        ..
    } = err
    else {
        panic!("{err:?}");
    };
    assert!(user_message.contains("restarted"), "{user_message}");
    assert!(
        recovery
            .iter()
            .any(|r| matches!(r, RecoveryAction::Retry { .. }))
    );
    assert!(srv.requests().is_empty(), "nothing sent");
    let turn = req.messages.len() - 2;
    req.messages[turn].provider_state = Some(dn_core::chat::ProviderState {
        provider_id: "anthropic".into(),
        model_id: "claude-opus-5-5".into(),
        data: json!([{"type": "thinking", "thinking": "t", "signature": "s"}]),
    });
    collect(&*p, req).await.unwrap();
    let b = &srv.requests()[0].body;
    assert_eq!(b["thinking"]["type"], "adaptive");
    assert_eq!(b["messages"][1]["content"][0]["type"], "thinking");
}

/// A refused thinking setting on an adaptive model fails clearly: never dropped and sent
/// again, where an Off request could then think.
#[tokio::test]
async fn anthropic_refused_adaptive_thinking_is_not_retried_without_it() {
    let srv = serve(vec![Reply::inline(
        400,
        "application/json",
        r#"{"type":"error","error":{"type":"invalid_request_error","message":"thinking.type: disabled is not supported for this model"}}"#,
    )])
    .await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-opus-4-7", "chat.title");
    req.reasoning = Reasoning::Off;
    assert!(collect(&*p, req).await.is_err());
    assert_eq!(srv.requests().len(), 1, "not retried");
}

/// The same on a model that takes a thinking budget: a 400 naming it is a real error.
#[tokio::test]
async fn anthropic_refused_thinking_budget_is_not_retried_without_it() {
    let srv = serve(vec![Reply::inline(
        400,
        "application/json",
        r#"{"type":"error","error":{"type":"invalid_request_error","message":"thinking.budget_tokens: must be less than max_tokens"}}"#,
    )])
    .await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    assert!(
        collect(
            &*p,
            request("byok:anthropic:claude-sonnet-4-5", "chat.reply")
        )
        .await
        .is_err()
    );
    assert_eq!(srv.requests().len(), 1, "not retried");
}

#[tokio::test]
async fn gemini_refused_thinking_level_is_not_retried_without_it() {
    let srv = serve(vec![Reply::inline(
        400,
        "application/json",
        r#"{"error":{"code":400,"message":"Invalid JSON payload: Unknown name \"thinkingConfig\"","status":"INVALID_ARGUMENT"}}"#,
    )])
    .await;
    let p = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    let mut req = request("byok:gemini:gemini-2.5-flash", "chat.reply");
    req.thinking = Some(dn_core::chat::ThinkingLevel::High);
    assert!(collect(&*p, req).await.is_err());
    assert_eq!(srv.requests().len(), 1, "not retried");
}

/// A chosen level holds on the tool-result continuation: the turn's signed thinking comes
/// back with it, first in the assistant turn, and the ids sent are the provider's own.
#[tokio::test]
async fn anthropic_chosen_thinking_holds_on_a_tool_continuation() {
    let srv = serve(vec![
        Reply::sse("anthropic/thinking_tool_call.sse"),
        Reply::sse("anthropic/text.sse"),
        Reply::sse("anthropic/text.sse"),
    ])
    .await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-opus-4-7", "chat.reply");
    req.tools = vec![weather_tool()];
    req.thinking = Some(dn_core::chat::ThinkingLevel::High);
    let evs = collect(&*p, req.clone()).await.unwrap();
    let c = calls(&evs);
    assert_eq!(c.len(), 1);
    // The thinking comes back as in-memory state on the assistant turn, not in the ids.
    assert_eq!(c[0].id, "toolu_REDACTED01");
    let state = evs
        .iter()
        .find_map(|e| match e {
            StreamEvent::ProviderState { state } => Some(state.clone()),
            _ => None,
        })
        .expect("provider state");
    let mut req2 = with_tool_history(req.clone(), &c[0].id);
    let turn = req2.messages.len() - 2;
    req2.messages[turn].provider_state = Some(state.clone());
    let evs2 = collect(&*p, req2.clone()).await.unwrap();
    assert_eq!(
        done(&evs2).1.thinking,
        Some(dn_core::chat::ThinkingLevel::High)
    );
    let b = &srv.requests()[1].body;
    assert_eq!(b["thinking"]["type"], "adaptive");
    assert_eq!(b["output_config"]["effort"], "high");
    let t = &b["messages"][1];
    assert_eq!(t["role"], "assistant");
    assert_eq!(t["content"][0]["type"], "thinking");
    assert_eq!(t["content"][0]["thinking"], "Need the weather.");
    assert_eq!(t["content"][0]["signature"], "c2lnLVJFREFDVEVE");
    assert_eq!(t["content"][1]["type"], "tool_use");
    assert_eq!(t["content"][1]["id"], "toolu_REDACTED01");
    assert_eq!(
        b["messages"][2]["content"][0]["tool_use_id"],
        "toolu_REDACTED01"
    );
    // It never serializes, so it can't reach storage or an export.
    let json = serde_json::to_string(&req2.messages[turn]).unwrap();
    assert!(!json.contains("Need the weather"), "{json}");
    // Another model's state isn't read: without it the continuation can't think, and says so.
    let mut other = state;
    other.model_id = "claude-opus-4-6".into();
    let mut req3 = with_tool_history(req, &c[0].id);
    req3.messages[turn].provider_state = Some(other);
    let evs3 = collect(&*p, req3).await.unwrap();
    assert_eq!(
        done(&evs3).1.thinking,
        Some(dn_core::chat::ThinkingLevel::Off)
    );
    let b3 = &srv.requests()[2].body;
    assert_eq!(b3["thinking"]["type"], "disabled");
    assert_eq!(b3["messages"][1]["content"][0]["type"], "tool_use");
}

fn provider_state_of(evs: &[StreamEvent]) -> Option<dn_core::chat::ProviderState> {
    evs.iter().find_map(|e| match e {
        StreamEvent::ProviderState { state } => Some(state.clone()),
        _ => None,
    })
}

/// A model that always thinks may make a tool turn without a thinking block: its state
/// (with no blocks) still comes back, so the live continuation goes on and doesn't fail
/// as if Almend had restarted.
#[tokio::test]
async fn an_always_thinking_tool_turn_without_thinking_goes_on() {
    let srv = serve(vec![
        Reply::sse("anthropic/tool_call.sse"),
        Reply::sse("anthropic/text.sse"),
    ])
    .await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-opus-5-5", "chat.reply");
    req.tools = vec![weather_tool()];
    let evs = collect(&*p, req.clone()).await.unwrap();
    let state = provider_state_of(&evs).expect("state, with no blocks");
    assert_eq!(state.data, json!([]));
    let c = calls(&evs);
    let mut req2 = with_tool_history(req, &c[0].id);
    let turn = req2.messages.len() - 2;
    req2.messages[turn].provider_state = Some(state);
    collect(&*p, req2).await.unwrap();
    let b = &srv.requests()[1].body;
    assert_eq!(b["thinking"]["type"], "adaptive");
    assert_eq!(b["messages"][1]["content"][0]["type"], "tool_use");
}

/// Redacted thinking goes back as it came, and a block without a signature is sent as it
/// is (the provider decides).
#[tokio::test]
async fn redacted_thinking_round_trips() {
    let srv = serve(vec![
        Reply::sse("anthropic/redacted_tool_call.sse"),
        Reply::sse("anthropic/text.sse"),
        Reply::sse("anthropic/text.sse"),
    ])
    .await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-opus-4-7", "chat.reply");
    req.tools = vec![weather_tool()];
    req.thinking = Some(dn_core::chat::ThinkingLevel::High);
    let evs = collect(&*p, req.clone()).await.unwrap();
    let mut state = provider_state_of(&evs).expect("state");
    assert_eq!(
        state.data,
        json!([{"type": "redacted_thinking", "data": "RU5DUllQVEVE"}])
    );
    let c = calls(&evs);
    let mut req2 = with_tool_history(req, &c[0].id);
    let turn = req2.messages.len() - 2;
    req2.messages[turn].provider_state = Some(state.clone());
    collect(&*p, req2.clone()).await.unwrap();
    let b = &srv.requests()[1].body;
    assert_eq!(b["thinking"]["type"], "adaptive");
    assert_eq!(
        b["messages"][1]["content"][0],
        json!({"type": "redacted_thinking", "data": "RU5DUllQVEVE"})
    );
    // A thinking block without a signature.
    state.data = json!([{"type": "thinking", "thinking": "t"}]);
    req2.messages[turn].provider_state = Some(state);
    collect(&*p, req2).await.unwrap();
    assert_eq!(
        srv.requests()[2].body["messages"][1]["content"][0],
        json!({"type": "thinking", "thinking": "t"})
    );
}

/// Structured output keeps its format next to the effort of a model that always thinks.
#[tokio::test]
async fn anthropic_structured_output_on_an_always_thinking_model() {
    let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-opus-5-5", "chat.title");
    req.response_schema = Some(json!({"type": "object"}));
    collect(&*p, req).await.unwrap();
    let b = &srv.requests()[0].body;
    assert_eq!(b["output_config"]["format"]["type"], "json_schema");
    assert_eq!(b["output_config"]["effort"], "low");
}

/// Prompt caching: cached and written tokens are part of `input_tokens` and reported on
/// their own (ADR-0020 §8).
#[tokio::test]
async fn anthropic_reports_cache_reads_and_writes() {
    let srv = serve(vec![Reply::sse("anthropic/cached.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let evs = collect(
        &*p,
        request("byok:anthropic:claude-sonnet-4-5", "chat.reply"),
    )
    .await
    .unwrap();
    assert_eq!(
        done(&evs).1,
        Usage {
            input_tokens: 21 + 3400 + 1200,
            output_tokens: 18,
            cached_input_tokens: 3400,
            cache_write_tokens: 1200,
            thinking: Some(dn_core::chat::ThinkingLevel::Medium),
            ..Default::default()
        }
    );
}

/// The assembler's stable prefix becomes cache breakpoints (#511): the stable system text
/// (and the tools before it), the last block of the prefix, and the last message. Later
/// system text isn't cached; nothing is marked without a prefix.
#[tokio::test]
async fn anthropic_marks_the_stable_prefix_for_caching() {
    let srv = serve(vec![
        Reply::sse("anthropic/text.sse"),
        Reply::sse("anthropic/text.sse"),
    ])
    .await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = with_tool_history(
        request("byok:anthropic:claude-sonnet-4-5", "chat.reply"),
        "toolu_1",
    );
    // System, user, assistant (tool call), tool result | a later system note, the input.
    req.messages
        .push(ChatMessage::text(Role::System, "Today is 2027-03-10."));
    req.messages
        .push(ChatMessage::text(Role::User, "Thanks. And tomorrow?"));
    req.cache_prefix = Some(4);
    collect(&*p, req.clone()).await.unwrap();
    let b = &srv.requests()[0].body;
    assert_eq!(b["system"][0]["text"], "Be brief.");
    assert_eq!(b["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(b["system"][1]["text"], "Today is 2027-03-10.");
    assert!(
        b["system"][1].get("cache_control").is_none(),
        "the volatile part isn't cached"
    );
    let marks: Vec<(usize, usize)> = b["messages"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .flat_map(|(i, m)| {
            m["content"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .filter(|(_, c)| c.get("cache_control").is_some())
                .map(move |(j, _)| (i, j))
        })
        .collect();
    // Messages: user, assistant (tool_use), user (tool_result + the new input, merged).
    // The prefix ends at the tool result; the request ends at the new input.
    assert_eq!(marks, vec![(2, 0), (2, 1)], "{b}");
    assert_eq!(b["messages"][2]["content"][0]["type"], "tool_result");
    assert!(
        marks.len() < 4,
        "at most four breakpoints, with the system one"
    );

    // Without a prefix, nothing is marked and the system stays one string.
    req.cache_prefix = None;
    collect(&*p, req).await.unwrap();
    let b = &srv.requests()[1].body;
    assert_eq!(b["system"], "Be brief.\n\nToday is 2027-03-10.");
    assert!(!b.to_string().contains("cache_control"));
}

#[tokio::test]
async fn anthropic_tool_call_round_trip() {
    let srv = serve(vec![Reply::sse("anthropic/tool_call.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let req = with_tool_history(
        request("byok:anthropic:claude-sonnet-4-5", "chat.reply"),
        "toolu_prev",
    );
    let evs = collect(&*p, req).await.unwrap();
    assert_eq!(text(&evs), "Let me check.");
    assert_eq!(
        calls(&evs),
        vec![ToolCall {
            id: "toolu_REDACTED01".into(),
            name: "get_weather".into(),
            arguments: json!({"city": "Berlin"})
        }]
    );
    assert_eq!(
        done(&evs),
        (
            FinishReason::ToolCalls,
            Usage {
                input_tokens: 402,
                output_tokens: 54,
                thinking: Some(dn_core::chat::ThinkingLevel::Off),
                ..Default::default()
            }
        )
    );
    let b = &srv.requests()[0].body;
    assert_eq!(b["tools"][0]["input_schema"]["required"][0], "city");
    assert_eq!(
        b["messages"][1],
        json!({"role": "assistant", "content": [
            {"type": "tool_use", "id": "toolu_prev", "name": "get_weather", "input": {"city": "Paris"}}]})
    );
    assert_eq!(
        b["messages"][2],
        json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "toolu_prev", "content": "18°C, cloudy"}]})
    );
    // Tool continuation runs without thinking (no signatures to send back).
    assert!(b.get("thinking").is_none());
}

#[tokio::test]
async fn anthropic_stream_error_is_retryable_model_unavailable() {
    let srv = serve(vec![Reply::sse("anthropic/overloaded.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let err = collect(
        &*p,
        request("byok:anthropic:claude-3-5-haiku-latest", "chat.title"),
    )
    .await
    .unwrap_err();
    match err {
        CoreError::ModelUnavailable { recovery, .. } => {
            assert!(matches!(recovery[0], RecoveryAction::Retry { .. }))
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn anthropic_list_models() {
    let srv = serve(vec![Reply::json(200, "anthropic/models.json")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let m = p.list_models().await.unwrap();
    assert_eq!(m[0].display_name.as_deref(), Some("Claude Sonnet 4.5"));
    assert_eq!(m[0].context_window, Some(1_000_000));
    // The retired model isn't listed.
    assert!(m.iter().all(|m| m.id != "claude-2.1"));
    assert_eq!(srv.requests()[0].path, "/models?limit=1000");
}

// ---------- Gemini ----------

#[tokio::test]
async fn gemini_streams_text_and_thoughts() {
    let srv = serve(vec![Reply::sse("gemini/text.sse")]).await;
    let p = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    let evs = collect(&*p, request("byok:gemini:gemini-2.5-flash", "chat.reply"))
        .await
        .unwrap();
    assert_eq!(text(&evs), "Hello from Gemini.");
    assert_eq!(reasoning(&evs), "Planning a short reply.");
    assert_eq!(
        done(&evs),
        (
            FinishReason::Stop,
            Usage {
                input_tokens: 8,
                output_tokens: 24,
                thinking: Some(dn_core::chat::ThinkingLevel::Medium),
                ..Default::default()
            }
        )
    );
    let r = &srv.requests()[0];
    assert_eq!(
        r.path,
        "/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
    );
    assert_eq!(r.header("x-goog-api-key"), Some(FAKE_KEY));
    assert!(!r.path.contains(FAKE_KEY), "key must not be in the URL");
    assert_eq!(r.body["systemInstruction"]["parts"][0]["text"], "Be brief.");
    assert_eq!(
        r.body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        -1
    );
    assert_eq!(r.body["generationConfig"]["maxOutputTokens"], 256);
}

#[tokio::test]
async fn gemini_tool_call_keeps_thought_signature_through_the_id() {
    let srv = serve(vec![
        Reply::sse("gemini/tool_call.sse"),
        Reply::sse("gemini/text.sse"),
    ])
    .await;
    let p = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    let mut req = request("byok:gemini:gemini-2.5-flash", "chat.title");
    req.tools = vec![weather_tool()];
    let evs = collect(&*p, req.clone()).await.unwrap();
    let c = calls(&evs);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].name, "get_weather");
    assert_eq!(c[0].arguments, json!({"city": "Berlin"}));
    assert_eq!(done(&evs).0, FinishReason::ToolCalls);
    // Feed the call and its result back.
    let req2 = with_tool_history(req, &c[0].id);
    collect(&*p, req2).await.unwrap();
    let reqs = srv.requests();
    assert_eq!(
        reqs[0].body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        0
    );
    assert_eq!(
        reqs[0].body["tools"][0]["functionDeclarations"][0]["parametersJsonSchema"]["type"],
        "object"
    );
    let contents = &reqs[1].body["contents"];
    assert_eq!(contents[1]["role"], "model");
    assert_eq!(
        contents[1]["parts"][0]["functionCall"]["name"],
        "get_weather"
    );
    assert_eq!(
        contents[1]["parts"][0]["thoughtSignature"],
        "c2lnLVJFREFDVEVE"
    );
    assert_eq!(
        contents[2]["parts"][0]["functionResponse"],
        json!({"name": "get_weather", "response": {"content": "18°C, cloudy"}})
    );
}

#[tokio::test]
async fn gemini_list_models_and_caps() {
    let srv = serve(vec![
        Reply::json(200, "gemini/models.json"),
        Reply::json(200, "gemini/models.json"),
    ])
    .await;
    let p = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    let m = p.list_models().await.unwrap();
    assert_eq!(m[0].id, "gemini-2.5-flash");
    assert_eq!(m[0].context_window, Some(1_048_576));
    let caps = p.probe_capabilities("gemini-embedding-001").await.unwrap();
    assert!(caps.embedding && !caps.chat);
}

// ---------- config ----------

#[tokio::test]
async fn key_from_async_store() {
    let store = dn_secrets::AsyncSecrets::new(Arc::new(MemoryStore::with([(
        SecretId::provider("gemini"),
        Secret::new(FAKE_KEY),
    )])));
    let c = ProviderConfig::new("gemini", ProviderKind::Gemini)
        .with_key_from_async(&store)
        .await
        .unwrap();
    assert_eq!(c.api_key.unwrap().expose(), FAKE_KEY);
    let missing = ProviderConfig::new("openai", ProviderKind::OpenAi)
        .with_key_from_async(&store)
        .await;
    assert!(matches!(missing, Err(CoreError::ModelUnavailable { .. })));
}

#[test]
fn hosted_provider_without_key_needs_add_provider_key() {
    let store = MemoryStore::new();
    let err = ProviderConfig::new("openai", ProviderKind::OpenAi)
        .with_key_from(&store)
        .unwrap_err();
    assert!(
        matches!(err, CoreError::ModelUnavailable { ref recovery, .. } if recovery == &vec![RecoveryAction::AddProviderKey])
    );
    assert!(build(ProviderConfig::new("openai", ProviderKind::OpenAi)).is_err());
    // Key from the store works; compatible endpoints don't need one.
    let store = MemoryStore::with([(SecretId::provider("openai"), Secret::new(FAKE_KEY))]);
    let c = ProviderConfig::new("openai", ProviderKind::OpenAi)
        .with_key_from(&store)
        .unwrap();
    assert_eq!(c.api_key.unwrap().expose(), FAKE_KEY);
    assert!(
        ProviderConfig::new("lmstudio", ProviderKind::OpenAiCompatible)
            .with_key_from(&MemoryStore::new())
            .is_ok()
    );
    assert!(
        build(ProviderConfig::new(
            "lmstudio",
            ProviderKind::OpenAiCompatible
        ))
        .is_err(),
        "needs base_url"
    );
}

// ---------- review: robustness ----------

fn assert_retryable_unavailable(err: CoreError) {
    match err {
        CoreError::ModelUnavailable { recovery, .. } => {
            assert!(
                matches!(recovery[0], RecoveryAction::Retry { .. }),
                "{recovery:?}"
            )
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn openai_parallel_tool_calls_keep_order_and_ids() {
    let srv = serve(vec![
        Reply::sse("openai/parallel_tool_calls.sse"),
        Reply::sse("openai_compat/parallel_tool_calls.sse"),
    ])
    .await;
    let oa = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let cp = build(chat_completions(&srv.base)).unwrap();
    for (p, model) in [(&oa, "byok:openai:gpt-4o-mini"), (&cp, COMPAT_MODEL)] {
        let mut req = request(model, "chat.reply");
        req.tools = vec![weather_tool()];
        let evs = collect(&**p, req).await.unwrap();
        let c = calls(&evs);
        let got: Vec<(&str, &serde_json::Value)> =
            c.iter().map(|c| (c.id.as_str(), &c.arguments)).collect();
        assert_eq!(
            got,
            [
                ("call_REDACTED_A", &json!({"city": "Berlin"})),
                ("call_REDACTED_B", &json!({"city": "Paris"}))
            ],
            "{model}"
        );
        assert_eq!(done(&evs).0, FinishReason::ToolCalls);
    }
}

#[tokio::test]
async fn missing_call_ids_get_unique_ids_across_calls() {
    let srv = serve(vec![
        Reply::sse("openai_compat/no_ids_tool_calls.sse"),
        Reply::sse("openai_compat/no_ids_tool_calls.sse"),
        Reply::sse("gemini/parallel_tool_calls.sse"),
        Reply::sse("gemini/parallel_tool_calls.sse"),
    ])
    .await;
    let compat = build(
        ProviderConfig::new("ollama", ProviderKind::OpenAiCompatible).with_base_url(&srv.base),
    )
    .unwrap();
    let gem = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    let mut ids = Vec::new();
    for _ in 0..2 {
        let evs = collect(&*compat, request("remote:ollama:qwen3:8b", "chat.reply"))
            .await
            .unwrap();
        ids.extend(calls(&evs).into_iter().map(|c| c.id));
    }
    for _ in 0..2 {
        let evs = collect(&*gem, request("byok:gemini:gemini-2.0-flash", "chat.reply"))
            .await
            .unwrap();
        let c = calls(&evs);
        assert_eq!(c.len(), 2);
        assert_eq!(c[1].arguments, json!({"city": "Paris"}));
        ids.extend(c.into_iter().map(|c| c.id));
    }
    assert_eq!(ids.len(), 6);
    let unique: std::collections::HashSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), 6, "ids repeat: {ids:?}");
    assert!(
        ids[0].starts_with("call_") && ids[2].starts_with("gm_"),
        "{ids:?}"
    );
}

#[tokio::test]
async fn mid_stream_errors_surface_after_partial_text() {
    let srv = serve(vec![
        Reply::sse("openai/midstream_error.sse"),
        Reply::sse("openai_compat/midstream_error.sse"),
        Reply::sse("gemini/midstream_error.sse"),
    ])
    .await;
    let oa = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let cp = build(chat_completions(&srv.base)).unwrap();
    let gm = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    for (p, model) in [
        (&oa, "byok:openai:gpt-4o-mini"),
        (&cp, COMPAT_MODEL),
        (&gm, "byok:gemini:gemini-2.5-flash"),
    ] {
        let mut s = p.chat(request(model, "chat.reply"));
        assert_eq!(
            next_event(&mut s).await.unwrap().unwrap(),
            StreamEvent::TextDelta { text: "Hel".into() }
        );
        assert_retryable_unavailable(next_event(&mut s).await.unwrap().unwrap_err());
        assert!(next_event(&mut s).await.is_none());
    }
}

/// #2102: a failed Responses stream says what went wrong, not only "stopped with an error";
/// a mid-stream `error` event does too.
#[tokio::test]
async fn a_failed_openai_stream_says_what_went_wrong() {
    let srv = serve(vec![
        Reply::sse("openai/response_failed.sse"),
        Reply::sse("openai/midstream_error.sse"),
    ])
    .await;
    let oa = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    for _ in 0..2 {
        let mut s = oa.chat(request("byok:openai:gpt-4o-mini", "chat.reply"));
        let err = loop {
            match next_event(&mut s).await.expect("an error before the end") {
                Ok(_) => continue,
                Err(e) => break e,
            }
        };
        let dn_core::CoreError::ModelUnavailable {
            user_message,
            developer_message,
            ..
        } = &err
        else {
            panic!("{err:?}");
        };
        assert_eq!(
            user_message,
            "openai had a problem on its side. Try again shortly."
        );
        assert!(
            developer_message.contains("server_error"),
            "{developer_message}"
        );
        assert!(!format!("{err:?}").contains("invalid content"));
        assert!(!format!("{err:?}").contains("Sorry"));
    }
}

#[tokio::test]
async fn clean_eof_without_end_marker_is_an_error_for_every_provider() {
    let srv = serve(vec![
        Reply::sse("openai/truncated.sse"),
        Reply::sse("openai_compat/truncated.sse"),
        Reply::sse("anthropic/truncated.sse"),
        Reply::sse("gemini/truncated.sse"),
    ])
    .await;
    for (id, kind, model) in [
        ("openai", ProviderKind::OpenAi, "byok:openai:gpt-4o-mini"),
        ("ollama", ProviderKind::OpenAiCompatible, COMPAT_MODEL),
        (
            "anthropic",
            ProviderKind::Anthropic,
            "byok:anthropic:claude-3-5-haiku-latest",
        ),
        (
            "gemini",
            ProviderKind::Gemini,
            "byok:gemini:gemini-2.5-flash",
        ),
    ] {
        let p = build(cfg(id, kind, &srv.base)).unwrap();
        let mut s = p.chat(request(model, "chat.title"));
        let mut got_text = false;
        let err = loop {
            match next_event(&mut s).await {
                Some(Ok(StreamEvent::TextDelta { .. })) => got_text = true,
                Some(Ok(StreamEvent::Done { .. })) => {
                    panic!("{id}: truncated stream reported Done")
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => break e,
                None => panic!("{id}: stream ended without error"),
            }
        };
        assert!(got_text, "{id}");
        assert_retryable_unavailable(err);
    }
}

#[tokio::test]
async fn length_finish_keeps_length_and_drops_partial_tool_calls() {
    let srv = serve(vec![
        Reply::sse("openai/length_tool_call.sse"),
        Reply::sse("openai_compat/length_tool_call.sse"),
    ])
    .await;
    let oa = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let cp = build(chat_completions(&srv.base)).unwrap();
    for (p, model) in [(&oa, "byok:openai:gpt-4o-mini"), (&cp, COMPAT_MODEL)] {
        let evs = collect(&**p, request(model, "chat.reply")).await.unwrap();
        assert!(calls(&evs).is_empty(), "{model}");
        assert_eq!(done(&evs).0, FinishReason::Length, "{model}");
    }
}

#[tokio::test]
async fn gemini_malformed_function_call_is_error_finish() {
    let srv = serve(vec![Reply::sse("gemini/malformed_call.sse")]).await;
    let p = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    let evs = collect(&*p, request("byok:gemini:gemini-2.5-flash", "chat.reply"))
        .await
        .unwrap();
    assert_eq!(done(&evs).0, FinishReason::Error);
}

#[tokio::test]
async fn a_rejected_response_schema_is_a_clear_error_and_never_retried_without_it() {
    let srv = serve(vec![
        Reply::json(400, "openai/schema_unsupported.json"),
        Reply::json(400, "gemini/schema_unsupported.json"),
        Reply::inline(
            400,
            "application/json",
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"output_config.format: structured output is not supported for this model"}}"#,
        ),
    ])
    .await;
    let schema = json!({"type": "object", "properties": {"title": {"type": "string"}}, "additionalProperties": false});
    let cases = [
        (ProviderKind::OpenAi, "openai", "byok:openai:gpt-4o-mini"),
        (
            ProviderKind::Gemini,
            "gemini",
            "byok:gemini:gemini-2.5-flash",
        ),
        (
            ProviderKind::Anthropic,
            "anthropic",
            "byok:anthropic:claude-haiku-5-5",
        ),
    ];
    for (kind, id, model) in cases {
        let p = build(cfg(id, kind, &srv.base)).unwrap();
        let mut r = request(model, "chat.title");
        r.response_schema = Some(schema.clone());
        match collect(&*p, r).await {
            Err(CoreError::ModelUnavailable {
                user_message,
                recovery,
                developer_message,
            }) => {
                assert!(
                    user_message.contains("structured output"),
                    "{id}: {user_message}"
                );
                assert!(recovery.is_empty(), "{id}: not retryable: {recovery:?}");
                assert!(!developer_message.contains(FAKE_KEY));
            }
            other => panic!("{id}: {other:?}"),
        }
    }
    // One request per provider: none was retried without the schema.
    let reqs = srv.requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0].body["text"]["format"]["type"], "json_schema");
    assert!(reqs[1].body["generationConfig"]["responseJsonSchema"].is_object());
    assert_eq!(
        reqs[2].body["output_config"]["format"]["type"],
        "json_schema"
    );
    assert_eq!(reqs[2].body["output_config"]["format"]["schema"], schema);
    // No prompt-only copy of the schema anywhere.
    for r in &reqs {
        assert!(
            !r.body.to_string().contains("Reply with only a JSON value"),
            "{}",
            r.body
        );
    }
}

#[tokio::test]
async fn reasoning_on_with_schema_does_not_think() {
    let srv = serve(vec![Reply::sse("gemini/text.sse")]).await;
    let p = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    let mut r = request("byok:gemini:gemini-2.5-flash", "chat.reply");
    r.reasoning = Reasoning::On;
    r.response_schema = Some(json!({"type": "object"}));
    collect(&*p, r).await.unwrap();
    assert_eq!(
        srv.requests()[0].body["generationConfig"]["thinkingConfig"]["thinkingBudget"],
        0
    );
}

// ---------- Stream timeouts (T-PRV-04) ----------

fn compat(srv: &common::Server) -> ProviderConfig {
    ProviderConfig::new("local", ProviderKind::OpenAiCompatible).with_base_url(&srv.base)
}

fn retryable_unavailable(e: &CoreError, needle: &str) {
    match e {
        CoreError::ModelUnavailable {
            developer_message,
            recovery,
            ..
        } => {
            assert!(developer_message.contains(needle), "{developer_message}");
            assert!(
                recovery
                    .iter()
                    .any(|r| matches!(r, RecoveryAction::Retry { .. })),
                "{recovery:?}"
            );
        }
        other => panic!("expected ModelUnavailable, got {other:?}"),
    }
}

#[tokio::test]
async fn stream_that_goes_silent_ends_with_retryable_error() {
    use std::time::Duration;
    let mut r = Reply::sse("openai_compat/reasoning_text.sse");
    // Two events, then silence forever.
    r.gate = Some(Arc::new(tokio::sync::Notify::new()));
    let srv = serve(vec![r]).await;
    let p = build(
        compat(&srv).with_stream_timeouts(Duration::from_secs(5), Duration::from_millis(200)),
    )
    .unwrap();
    let t0 = std::time::Instant::now();
    let err = collect(&*p, request("remote:local:qwen3:8b", "chat.reply"))
        .await
        .unwrap_err();
    retryable_unavailable(&err, "idle timeout");
    assert!(t0.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn no_first_byte_within_first_byte_timeout_is_retryable() {
    use std::time::Duration;
    let mut r = Reply::sse("openai_compat/reasoning_text.sse");
    r.hold = Some(Duration::from_secs(5));
    let srv = serve(vec![r]).await;
    let p = build(
        compat(&srv).with_stream_timeouts(Duration::from_millis(200), Duration::from_secs(5)),
    )
    .unwrap();
    let err = collect(&*p, request("remote:local:qwen3:8b", "chat.reply"))
        .await
        .unwrap_err();
    retryable_unavailable(&err, "first-byte timeout");
}

#[tokio::test]
async fn slow_first_token_is_allowed_longer_than_idle() {
    use std::time::Duration;
    // A reasoning model that thinks for 400 ms before its first byte: fine with a 2 s
    // first-byte allowance even though the idle timeout is only 100 ms.
    let mut r = Reply::sse("openai_compat/reasoning_text.sse");
    r.hold = Some(Duration::from_millis(400));
    let srv = serve(vec![r]).await;
    let p = build(
        compat(&srv).with_stream_timeouts(Duration::from_secs(2), Duration::from_millis(100)),
    )
    .unwrap();
    let evs = collect(&*p, request("remote:local:qwen3:8b", "chat.reply"))
        .await
        .unwrap();
    assert_eq!(text(&evs), "Hi there!");
}

// ---------- Thinking switch per local server family (T-PRV-04) ----------

async fn body_sent(family: dn_providers::ServerFamily, caller: &str) -> serde_json::Value {
    let srv = serve(vec![Reply::sse("openai_compat/reasoning_text.sse")]).await;
    let p = build(compat(&srv).with_server_family(family)).unwrap();
    collect(&*p, request("remote:local:qwen3:8b", caller))
        .await
        .unwrap();
    srv.requests()[0].body.clone()
}

#[tokio::test]
async fn thinking_switch_follows_policy_per_server_family() {
    use dn_providers::ServerFamily::*;
    // `chat.reply` is a prose caller (thinking on under Auto); `extract.fields` is not.
    for fam in [LlamaCpp, Vllm, Strata] {
        let on = body_sent(fam, "chat.reply").await;
        assert_eq!(
            on["chat_template_kwargs"],
            json!({"enable_thinking": true}),
            "{fam:?}"
        );
        assert!(on.get("reasoning_effort").is_none() && on.get("think").is_none());
        let off = body_sent(fam, "extract.fields").await;
        assert_eq!(
            off["chat_template_kwargs"],
            json!({"enable_thinking": false}),
            "{fam:?}"
        );
    }
    let on = body_sent(Ollama, "chat.reply").await;
    assert_eq!(on["think"], true);
    assert!(on.get("chat_template_kwargs").is_none() && on.get("reasoning_effort").is_none());
    assert_eq!(body_sent(Ollama, "extract.fields").await["think"], false);
    // LM Studio gets nothing server-specific.
    let b = body_sent(LmStudio, "chat.reply").await;
    assert!(b.get("chat_template_kwargs").is_none() && b.get("think").is_none());
    // A server we don't recognise (#696) gets the same switch as llama.cpp.
    assert_eq!(
        body_sent(Unknown, "chat.reply").await["chat_template_kwargs"],
        json!({"enable_thinking": true})
    );
    assert_eq!(
        body_sent(Unknown, "extract.fields").await["chat_template_kwargs"],
        json!({"enable_thinking": false})
    );
}

#[tokio::test]
async fn response_schema_turns_thinking_off_on_local_servers() {
    let srv = serve(vec![Reply::sse("openai_compat/reasoning_text.sse")]).await;
    let p = build(compat(&srv).with_server_family(dn_providers::ServerFamily::LlamaCpp)).unwrap();
    let mut req = request("remote:local:qwen3:8b", "chat.reply");
    req.response_schema = Some(json!({"type": "object"}));
    collect(&*p, req).await.unwrap();
    assert_eq!(
        srv.requests()[0].body["chat_template_kwargs"]["enable_thinking"],
        false
    );
}

#[tokio::test]
async fn ollama_model_without_thinking_drops_the_switch_and_retries() {
    let srv = serve(vec![
        Reply::json(400, "openai_compat/think_unsupported.json"),
        Reply::sse("openai_compat/reasoning_text.sse"),
    ])
    .await;
    let p = build(compat(&srv).with_server_family(dn_providers::ServerFamily::Ollama)).unwrap();
    collect(&*p, request("remote:local:llama3.2", "chat.reply"))
        .await
        .unwrap();
    let reqs = srv.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].body["think"], true);
    assert!(reqs[1].body.get("think").is_none());
}

#[tokio::test]
async fn detects_server_family() {
    use dn_providers::{ServerFamily, detect_server_family};
    let models = |owner: &str| {
        Reply::inline(
            200,
            "application/json",
            &format!(
                r#"{{"object":"list","data":[{{"id":"m","object":"model","owned_by":"{owner}"}}]}}"#
            ),
        )
    };
    let srv = serve(vec![models("llamacpp")]).await;
    assert_eq!(
        detect_server_family(&compat(&srv)).await,
        ServerFamily::LlamaCpp
    );
    let srv = serve(vec![models("vllm")]).await;
    assert_eq!(
        detect_server_family(&compat(&srv)).await,
        ServerFamily::Vllm
    );
    // Ollama: unhelpful owner, but its native /api/version answers.
    let srv = serve(vec![
        models("someone"),
        Reply::inline(200, "application/json", r#"{"version":"0.12.0"}"#),
    ])
    .await;
    let cfg = ProviderConfig::new("o", ProviderKind::OpenAiCompatible)
        .with_base_url(format!("{}/v1", srv.base));
    assert_eq!(detect_server_family(&cfg).await, ServerFamily::Ollama);
    assert_eq!(srv.requests()[1].path, "/api/version");
    let srv = serve(vec![
        models("someone"),
        Reply::inline(404, "application/json", "{}"),
    ])
    .await;
    assert_eq!(
        detect_server_family(&compat(&srv)).await,
        ServerFamily::Unknown
    );
}

#[tokio::test]
async fn detects_strata_by_owner_and_by_health_when_a_key_is_needed() {
    use dn_providers::{ServerFamily, detect_server_family};
    // Its model list names it.
    let srv = serve(vec![Reply::json(200, "strata/models.json")]).await;
    assert_eq!(
        detect_server_family(&compat(&srv)).await,
        ServerFamily::Strata
    );
    // With a key set and none given, `/v1/models` is refused and Ollama's version call
    // finds nothing; `/health` needs no key and says what the server is.
    let srv = serve(vec![
        Reply::json(401, "strata/unauthorized.json"),
        Reply::inline(404, "application/json", "{}"),
        Reply::json(200, "strata/health.json"),
    ])
    .await;
    assert_eq!(
        detect_server_family(&compat(&srv)).await,
        ServerFamily::Strata
    );
    let paths: Vec<_> = srv.requests().iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths, ["/v1/models", "/api/version", "/health"]);
    // Another server's `/health` does not make it Strata.
    let srv = serve(vec![
        Reply::json(401, "strata/unauthorized.json"),
        Reply::inline(404, "application/json", "{}"),
        Reply::inline(200, "application/json", r#"{"status":"ok"}"#),
    ])
    .await;
    assert_eq!(
        detect_server_family(&compat(&srv)).await,
        ServerFamily::Unknown
    );
}

#[tokio::test]
async fn server_withholding_headers_hits_first_byte_timeout() {
    use std::time::Duration;
    // Ollama-style: nothing at all (not even the status line) until the first token.
    let mut r = Reply::sse("openai_compat/reasoning_text.sse");
    r.hold_head = Some(Duration::from_secs(5));
    let srv = serve(vec![r]).await;
    let p = build(
        compat(&srv).with_stream_timeouts(Duration::from_millis(200), Duration::from_secs(5)),
    )
    .unwrap();
    let t0 = std::time::Instant::now();
    let err = collect(&*p, request("remote:local:qwen3:8b", "chat.reply"))
        .await
        .unwrap_err();
    retryable_unavailable(&err, "first-byte timeout");
    assert!(t0.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn idle_timer_resets_on_every_chunk() {
    use std::time::Duration;
    // Pieces 80 ms apart for well over 150 ms in total, with a 150 ms idle timeout.
    let mut r = Reply::sse("openai_compat/reasoning_text.sse");
    r.pace = Some(Duration::from_millis(80));
    let srv = serve(vec![r]).await;
    let p = build(
        compat(&srv).with_stream_timeouts(Duration::from_secs(2), Duration::from_millis(150)),
    )
    .unwrap();
    let t0 = std::time::Instant::now();
    let evs = collect(&*p, request("remote:local:qwen3:8b", "chat.reply"))
        .await
        .unwrap();
    assert_eq!(text(&evs), "Hi there!");
    assert!(
        t0.elapsed() > Duration::from_millis(150),
        "stream must outlast one idle period"
    );
}

#[tokio::test]
async fn official_openai_never_gets_a_local_thinking_switch() {
    let srv = serve(vec![Reply::sse("openai/text.sse")]).await;
    let p = build(
        cfg("openai", ProviderKind::OpenAi, &srv.base)
            .with_server_family(dn_providers::ServerFamily::LlamaCpp),
    )
    .unwrap();
    collect(&*p, request("byok:openai:gpt-4o-mini", "chat.reply"))
        .await
        .unwrap();
    let b = &srv.requests()[0].body;
    assert!(b.get("chat_template_kwargs").is_none(), "{b}");
    assert!(b.get("think").is_none(), "{b}");
}

#[tokio::test]
async fn detection_skips_non_compatible_providers() {
    use dn_providers::{ServerFamily, detect_server_family};
    let srv = serve(vec![]).await;
    let c = cfg("openai", ProviderKind::OpenAi, &srv.base);
    assert_eq!(detect_server_family(&c).await, ServerFamily::Unknown);
    assert!(srv.requests().is_empty());
}

/// #369: Anthropic's own web search. The request carries the web_search tool; its search
/// runs on Anthropic's side (no tool call for us); the pages the answer cited come once
/// each, web addresses only, before `Done`.
#[tokio::test]
async fn anthropic_native_web_search_sends_the_tool_and_returns_citations() {
    let srv = serve(vec![Reply::sse("anthropic/web_search.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-sonnet-4-5", "chat.reply");
    req.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
    let evs = collect(&*p, req).await.unwrap();
    assert_eq!(text(&evs), "Rust 1.99 is out.");
    assert!(
        !evs.iter()
            .any(|e| matches!(e, StreamEvent::ToolCall { .. }))
    );
    let cites: Vec<_> = evs
        .iter()
        .filter_map(|e| match e {
            StreamEvent::WebCitations { citations } => Some(citations.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(cites.len(), 1, "one event");
    assert_eq!(
        cites[0],
        vec![dn_core::chat::WebCitation {
            url: "https://example.org/rust".into(),
            title: Some("Rust release".into()),
            cited_text: Some("Rust 1.99 is out.".into()),
        }]
    );
    assert!(
        evs.iter().any(|e| matches!(e, StreamEvent::WebSearchRan)),
        "the search is reported, cited or not"
    );
    let at = |f: fn(&StreamEvent) -> bool| evs.iter().position(f).unwrap();
    assert!(
        at(|e| matches!(e, StreamEvent::WebCitations { .. }))
            < at(|e| matches!(e, StreamEvent::Done { .. }))
    );
    let b = &srv.requests()[0].body;
    let tool = b["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "web_search")
        .expect("the web_search tool");
    assert_eq!(tool["type"], "web_search_20250305");
    assert_eq!(tool["max_uses"], 3);
}

#[tokio::test]
async fn without_native_search_no_search_tool_is_sent() {
    let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    collect(
        &*p,
        request("byok:anthropic:claude-sonnet-4-5", "chat.reply"),
    )
    .await
    .unwrap();
    assert!(srv.requests()[0].body.get("tools").is_none());
}

/// A search that paused can't be resumed from a chat: it fails clearly, never ends
/// mid-answer as if complete.
#[tokio::test]
async fn a_paused_anthropic_search_fails_clearly() {
    let srv = serve(vec![Reply::sse("anthropic/web_search_paused.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-sonnet-4-5", "chat.reply");
    req.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
    match collect(&*p, req).await {
        Err(CoreError::ModelUnavailable { user_message, .. }) => {
            assert!(
                user_message.contains("web search took too long"),
                "{user_message}"
            )
        }
        other => panic!("{other:?}"),
    }
}

/// A compatible server has no search of its own: asked for, the request is refused before
/// anything is sent, never answered without searching.
#[tokio::test]
async fn native_search_on_a_provider_without_it_is_refused_before_sending() {
    for (kind, id, model) in [(
        ProviderKind::OpenAiCompatible,
        "local",
        "byok:local:some-model",
    )] {
        let srv = serve(vec![]).await;
        let p = build(cfg(id, kind, &srv.base)).unwrap();
        let mut req = request(model, "chat.reply");
        req.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
        match collect(&*p, req).await {
            Err(CoreError::ModelUnavailable { user_message, .. }) => {
                assert!(
                    user_message.contains("can't search the web"),
                    "{user_message}"
                )
            }
            other => panic!("{id}: {other:?}"),
        }
        assert!(srv.requests().is_empty(), "{id}: nothing sent");
    }
}

/// A search Anthropic reports as failed ends the call with a clear error, never an
/// unsearched answer.
#[tokio::test]
async fn a_failed_anthropic_search_fails_clearly() {
    let srv = serve(vec![Reply::sse("anthropic/web_search_failed.sse")]).await;
    let p = build(cfg("anthropic", ProviderKind::Anthropic, &srv.base)).unwrap();
    let mut req = request("byok:anthropic:claude-sonnet-4-5", "chat.reply");
    req.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
    match collect(&*p, req).await {
        Err(CoreError::ModelUnavailable { user_message, .. }) => assert!(
            user_message.contains("web search failed (too_many_requests)"),
            "{user_message}"
        ),
        other => panic!("{other:?}"),
    }
}

/// #369, #699: OpenAI's own web search, on any current model. The request carries the
/// `web_search` tool with the search limit; the pages its annotations cite come once each,
/// web addresses only, with the passage they point at, before `Done`.
#[tokio::test]
async fn openai_native_web_search_asks_for_search_and_returns_citations() {
    let srv = serve(vec![Reply::sse("openai/web_search.sse")]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let mut req = request("byok:openai:gpt-5-mini", "chat.title");
    req.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
    let evs = collect(&*p, req).await.unwrap();
    assert_eq!(text(&evs), "Rust 1.99 is out.");
    let cites: Vec<_> = evs
        .iter()
        .filter_map(|e| match e {
            StreamEvent::WebCitations { citations } => Some(citations.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        cites,
        vec![vec![dn_core::chat::WebCitation {
            url: "https://example.org/rust".into(),
            title: Some("Rust release".into()),
            cited_text: Some("Rust 1.99 is out.".into()),
        }]]
    );
    assert!(
        evs.iter().any(|e| matches!(e, StreamEvent::WebSearchRan)),
        "the search is reported, cited or not"
    );
    let at = |f: fn(&StreamEvent) -> bool| evs.iter().position(f).unwrap();
    assert!(
        at(|e| matches!(e, StreamEvent::WebCitations { .. }))
            < at(|e| matches!(e, StreamEvent::Done { .. }))
    );
    let b = &srv.requests()[0].body;
    assert_eq!(b["tools"], json!([{"type": "web_search"}]));
    assert_eq!(b["max_tool_calls"], 3);
    // gpt-5 can't search at `minimal`, so thinking off is `low` here.
    assert_eq!(b["reasoning"], json!({"effort": "low"}));
}

#[tokio::test]
async fn openai_without_native_search_sends_no_search_tool() {
    let srv = serve(vec![Reply::sse("openai/text.sse")]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    collect(&*p, request("byok:openai:gpt-test", "chat.reply"))
        .await
        .unwrap();
    let b = &srv.requests()[0].body;
    assert!(b.get("tools").is_none(), "{b}");
    assert!(b.get("max_tool_calls").is_none(), "{b}");
}

/// Pages that aren't web addresses don't count toward the cap: after 60 of them, a real
/// page is still kept (#699).
#[tokio::test]
async fn openai_invalid_citations_dont_crowd_out_a_real_one() {
    let ann = |url: &str| {
        let a = json!({"type": "response.output_text.annotation.added", "item_id": "msg_1",
            "output_index": 0, "content_index": 0,
            "annotation": {"type": "url_citation", "url": url, "title": "t",
                "start_index": 0, "end_index": 4}});
        format!("data: {a}\n\n")
    };
    let mut body = String::from(
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_1\",\"output_index\":0,\"delta\":\"Rust\"}\n\n",
    );
    for i in 0..60 {
        body.push_str(&ann(&format!("javascript:alert({i})")));
    }
    body.push_str(&ann("https://example.org/rust"));
    body.push_str("data: {\"type\":\"response.completed\",\"response\":{\"usage\":{}}}\n\n");
    let srv = serve(vec![Reply::inline(200, "text/event-stream", &body)]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let mut req = request("byok:openai:gpt-5-mini", "chat.reply");
    req.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
    let evs = collect(&*p, req).await.unwrap();
    let urls: Vec<String> = evs
        .iter()
        .filter_map(|e| match e {
            StreamEvent::WebCitations { citations } => Some(citations.clone()),
            _ => None,
        })
        .flatten()
        .map(|c| c.url)
        .collect();
    assert_eq!(urls, ["https://example.org/rust"]);
}

/// A reasoning effort OpenAI refuses fails clearly, naming the model and the effort; it's
/// never retried without it, where OpenAI's default could turn thinking back on (#699).
#[tokio::test]
async fn openai_refused_reasoning_effort_fails_clearly_without_a_retry() {
    let srv = serve(vec![Reply::inline(
        400,
        "application/json",
        r#"{"error":{"message":"Unsupported value: 'reasoning.effort' does not support 'low' with this model.","type":"invalid_request_error","param":"reasoning.effort","code":"unsupported_value"}}"#,
    )])
    .await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    match collect(&*p, request("byok:openai:gpt-5-mini", "chat.title")).await {
        Err(CoreError::ModelUnavailable { user_message, .. }) => assert!(
            user_message.contains("gpt-5-mini") && user_message.contains("`low`"),
            "{user_message}"
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(srv.requests().len(), 1, "not retried");
}

/// A search OpenAI reports as failed ends the call with a clear error, never an
/// unsearched answer.
#[tokio::test]
async fn a_failed_openai_search_fails_clearly() {
    let srv = serve(vec![Reply::sse("openai/web_search_failed.sse")]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let mut req = request("byok:openai:gpt-5-mini", "chat.reply");
    req.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
    match collect(&*p, req).await {
        Err(CoreError::ModelUnavailable { user_message, .. }) => {
            assert!(user_message.contains("web search failed"), "{user_message}")
        }
        other => panic!("{other:?}"),
    }
}

/// #369: Gemini's grounding with Google Search. The request carries the google_search
/// tool; each cited page comes once, with the first passage citing it, before `Done`.
#[tokio::test]
async fn gemini_native_web_search_grounds_and_returns_citations() {
    let srv = serve(vec![Reply::sse("gemini/web_search.sse")]).await;
    let p = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    let mut req = request("byok:gemini:gemini-2.5-flash", "chat.reply");
    req.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
    let evs = collect(&*p, req).await.unwrap();
    assert_eq!(text(&evs), "Rust 1.99 is out.");
    let cites: Vec<_> = evs
        .iter()
        .filter_map(|e| match e {
            StreamEvent::WebCitations { citations } => Some(citations.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        cites,
        vec![vec![dn_core::chat::WebCitation {
            url: "https://example.org/rust".into(),
            title: Some("example.org".into()),
            cited_text: Some("Rust 1.99 is out.".into()),
        }]]
    );
    assert!(
        evs.iter().any(|e| matches!(e, StreamEvent::WebSearchRan)),
        "the search is reported, cited or not"
    );
    let at = |f: fn(&StreamEvent) -> bool| evs.iter().position(f).unwrap();
    assert!(
        at(|e| matches!(e, StreamEvent::WebCitations { .. }))
            < at(|e| matches!(e, StreamEvent::Done { .. }))
    );
    assert_eq!(
        srv.requests()[0].body["tools"],
        json!([{"google_search": {}}])
    );
    // #707: Google's Search Suggestions come unchanged, before `Done`.
    let html: Vec<_> = evs
        .iter()
        .filter_map(|e| match e {
            StreamEvent::SearchSuggestions { html } => Some(html.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        html,
        [
            "<style>.chip{color:#1f1f1f}</style><div class=\"chip\"><a href=\"https://www.google.com/search?q=rust+release\">rust release</a></div>"
        ]
    );
    assert!(
        at(|e| matches!(e, StreamEvent::SearchSuggestions { .. }))
            < at(|e| matches!(e, StreamEvent::Done { .. }))
    );
}

#[tokio::test]
async fn gemini_without_native_search_sends_no_search_tool() {
    let srv = serve(vec![Reply::sse("gemini/text.sse")]).await;
    let p = build(cfg("gemini", ProviderKind::Gemini, &srv.base)).unwrap();
    collect(&*p, request("byok:gemini:gemini-test", "chat.reply"))
        .await
        .unwrap();
    assert!(srv.requests()[0].body.get("tools").is_none());
}

// ---------- Per-chat thinking level ----------

/// A chosen level is sent as the vendor spells it, and beats the caller policy.
#[tokio::test]
async fn a_chosen_thinking_level_is_sent_as_it_is() {
    use dn_core::chat::ThinkingLevel::*;
    let cases = [
        (
            ProviderKind::Anthropic,
            "anthropic/text.sse",
            "claude-opus-4-7",
            Max,
            "/thinking",
            json!({"type": "adaptive", "display": "summarized"}),
        ),
        (
            ProviderKind::Anthropic,
            "anthropic/text.sse",
            "claude-opus-4-7",
            Max,
            "/output_config/effort",
            json!("max"),
        ),
        (
            ProviderKind::Anthropic,
            "anthropic/text.sse",
            "claude-opus-4-7",
            Off,
            "/thinking",
            json!({"type": "disabled"}),
        ),
        (
            ProviderKind::Anthropic,
            "anthropic/text.sse",
            "claude-sonnet-4-5",
            Low,
            "/thinking/budget_tokens",
            json!(1024),
        ),
        (
            ProviderKind::Anthropic,
            "anthropic/text.sse",
            "claude-sonnet-4-5",
            High,
            "/thinking/budget_tokens",
            json!(8192),
        ),
        (
            ProviderKind::OpenAi,
            "openai/text.sse",
            "gpt-5.1",
            Low,
            "/reasoning/effort",
            json!("low"),
        ),
        (
            ProviderKind::OpenAi,
            "openai/text.sse",
            "o3",
            High,
            "/reasoning/effort",
            json!("high"),
        ),
        (
            ProviderKind::Gemini,
            "gemini/text.sse",
            "gemini-3-flash-preview",
            Minimal,
            "/generationConfig/thinkingConfig/thinkingLevel",
            json!("minimal"),
        ),
        (
            ProviderKind::Gemini,
            "gemini/text.sse",
            "gemini-2.5-flash",
            High,
            "/generationConfig/thinkingConfig/thinkingBudget",
            json!(24576),
        ),
    ];
    for (kind, fixture, model, level, path, want) in cases {
        let srv = serve(vec![Reply::sse(fixture)]).await;
        let id = match kind {
            ProviderKind::Anthropic => "anthropic",
            ProviderKind::OpenAi => "openai",
            _ => "gemini",
        };
        let p = build(cfg(id, kind, &srv.base)).unwrap();
        // A caller that would not think on its own.
        let mut req = request(&format!("byok:{id}:{model}"), "chat.title");
        req.thinking = Some(level);
        let _ = collect(&*p, req).await;
        let b = &srv.requests()[0].body;
        assert_eq!(b.pointer(path), Some(&want), "{model} {level:?}");
    }
}

/// A level the model doesn't take is refused before anything is sent.
#[tokio::test]
async fn a_thinking_level_the_model_does_not_take_is_refused() {
    use dn_core::chat::ThinkingLevel::*;
    for (kind, id, model, level) in [
        (ProviderKind::Anthropic, "anthropic", "claude-opus-5-5", Off),
        (ProviderKind::OpenAi, "openai", "o3", Off),
        (
            ProviderKind::Gemini,
            "gemini",
            "gemini-3-pro-preview",
            Medium,
        ),
        (ProviderKind::OpenAi, "openai", "gpt-5-pro", Low),
        (ProviderKind::OpenAi, "openai", "o1-mini", Low),
        (ProviderKind::OpenAi, "openai", "gpt-5-chat-latest", Medium),
    ]
    .into_iter()
    .chain(
        // A compatible server has no thinking control: every level is refused, and no
        // reasoning field (or anything else) is sent.
        [Off, Minimal, Low, Medium, High, Max]
            .map(|l| (ProviderKind::OpenAiCompatible, "local", "qwen3", l)),
    ) {
        let srv = serve(vec![]).await;
        let p = build(cfg(id, kind, &srv.base)).unwrap();
        let mut req = request(&format!("byok:{id}:{model}"), "chat.reply");
        req.thinking = Some(level);
        let err = collect(&*p, req).await.unwrap_err();
        let CoreError::ModelUnavailable { user_message, .. } = err else {
            panic!("{model}: {err:?}");
        };
        let empty = dn_providers::thinking_levels(kind, model).is_empty();
        if empty {
            assert!(
                user_message.contains("has no thinking control"),
                "{user_message}"
            );
        } else {
            assert!(user_message.contains("it takes "), "{user_message}");
        }
        assert!(srv.requests().is_empty(), "{model}: nothing sent");
    }
}

/// The efforts OpenAI models take: none for the chat and older o1 models, only high for
/// gpt-5-pro (also when the policy would ask for less), and what the level map reports.
#[tokio::test]
async fn openai_effort_only_where_the_model_takes_it() {
    for (model, effort, level) in [
        ("gpt-5-chat-latest", None, None),
        ("o1-mini", None, None),
        (
            "gpt-5-pro",
            Some("high"),
            Some(dn_core::chat::ThinkingLevel::High),
        ),
        (
            "gpt-5",
            Some("low"),
            Some(dn_core::chat::ThinkingLevel::Low),
        ),
    ] {
        let srv = serve(vec![Reply::sse("openai/text.sse")]).await;
        let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
        let evs = collect(&*p, request(&format!("byok:openai:{model}"), "chat.title"))
            .await
            .unwrap();
        let b = &srv.requests()[0].body;
        assert_eq!(b["reasoning"]["effort"].as_str(), effort, "{model}");
        assert_eq!(done(&evs).1.thinking, level, "{model}");
    } // The run cut off at the token limit reports its level too.
    let srv = serve(vec![Reply::sse("openai/length_tool_call.sse")]).await;
    let p = build(cfg("openai", ProviderKind::OpenAi, &srv.base)).unwrap();
    let mut req = request("byok:openai:gpt-5", "chat.reply");
    req.thinking = Some(dn_core::chat::ThinkingLevel::High);
    let evs = collect(&*p, req).await.unwrap();
    assert_eq!(done(&evs).0, FinishReason::Length);
    assert_eq!(
        done(&evs).1.thinking,
        Some(dn_core::chat::ThinkingLevel::High)
    );
}
