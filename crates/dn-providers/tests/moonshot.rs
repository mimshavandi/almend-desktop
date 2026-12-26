//! Moonshot (Kimi) through the adapter, against the fixture server: the key, the model list
//! and context size, tool calls, thinking settings, and the reasoning sent back with a
//! turn's tool calls. The fixtures follow Moonshot's documented format (not captured).

mod common;

use common::{Reply, serve};
use dn_core::chat::{
    ChatMessage, ChatRequest, ContentPart, FinishReason, LimitSource, ProviderState, Reasoning,
    Role, StreamEvent, ThinkingLevel, ToolCall, ToolSpec,
};
use dn_providers::{ProviderConfig, ProviderKind, build, next_event, thinking_levels};
use dn_secrets::Secret;
use serde_json::{Value, json};

fn cfg(base: &str) -> ProviderConfig {
    ProviderConfig::new("moonshot", ProviderKind::Moonshot)
        .with_base_url(base)
        .with_key(Secret::new("test-key-not-real"))
}

fn request(model: &str) -> ChatRequest {
    ChatRequest {
        thinking: None,
        model: format!("byok:moonshot:{model}").parse().unwrap(),
        messages: vec![ChatMessage::text(Role::User, "Weather in Berlin?")],
        tools: vec![ToolSpec {
            name: "get_weather".into(),
            description: "Current weather for a city".into(),
            input_schema: json!({"type": "object", "properties": {"city": {"type": "string"}}}),
        }],
        max_tokens: Some(256),
        temperature: Some(0.2),
        response_schema: None,
        reasoning: Reasoning::Auto,
        caller: "chat.reply".into(),
        cache_prefix: None,
        adapter: None,
        native_web_search: None,
    }
}

fn message(role: Role) -> ChatMessage {
    ChatMessage {
        role,
        content: vec![],
        tool_calls: vec![],
        tool_call_id: None,
        web_citations: vec![],
        search_suggestions: None,
        provider_state: None,
    }
}

/// `req` after one tool call, its assistant turn carrying `state`.
fn continued(mut req: ChatRequest, state: Option<ProviderState>) -> ChatRequest {
    let mut call = message(Role::Assistant);
    call.tool_calls = vec![ToolCall {
        id: "get_weather:0".into(),
        name: "get_weather".into(),
        arguments: json!({"city": "Berlin"}),
    }];
    call.provider_state = state;
    let mut result = message(Role::Tool);
    result.tool_call_id = Some("get_weather:0".into());
    result.content = vec![ContentPart::Text {
        text: "18°C".into(),
    }];
    req.messages.extend([call, result]);
    req
}

async fn run(base: &str, req: ChatRequest) -> Result<Vec<StreamEvent>, dn_core::CoreError> {
    let p = build(cfg(base)).unwrap();
    let mut s = p.chat(req);
    let mut out = Vec::new();
    while let Some(ev) = next_event(&mut s).await {
        out.push(ev?);
    }
    Ok(out)
}

async fn body_for(req: ChatRequest) -> Value {
    let srv = serve(vec![Reply::sse("moonshot/text.sse")]).await;
    run(&srv.base, req).await.unwrap();
    srv.requests()[0].body.clone()
}

#[tokio::test]
async fn lists_the_keys_models_and_reads_their_context_size() {
    let srv = serve(vec![
        Reply::json(200, "moonshot/models.json"),
        Reply::json(200, "moonshot/models.json"),
    ])
    .await;
    let p = build(cfg(&srv.base)).unwrap();
    let models = p.list_models().await.unwrap();
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["kimi-k3", "kimi-k3.1-pro", "kimi-k2.6"]);
    assert_eq!(
        models[0].thinking_levels,
        [ThinkingLevel::Low, ThinkingLevel::High, ThinkingLevel::Max]
    );
    let limits = p.limits(&"byok:moonshot:kimi-k2.6".parse().unwrap()).await;
    assert_eq!(limits.context_tokens, Some(262_144));
    assert_eq!(limits.source, Some(LimitSource::Provider));
    for r in srv.requests() {
        assert_eq!(r.path, "/models");
        assert_eq!(r.header("authorization"), Some("Bearer test-key-not-real"));
    }
}

#[tokio::test]
async fn a_k3_tool_call_shows_its_reasoning_and_keeps_it_for_the_continuation() {
    let srv = serve(vec![Reply::sse("moonshot/tool_call.sse")]).await;
    let evs = run(&srv.base, request("kimi-k3")).await.unwrap();
    let reasoning: String = evs
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ReasoningDelta { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        reasoning,
        "The user wants the weather. I'll call get_weather."
    );
    let call = evs
        .iter()
        .find_map(|e| match e {
            StreamEvent::ToolCall { call } => Some(call.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(call.id, "get_weather:0");
    assert_eq!(call.arguments, json!({"city": "Berlin"}));
    let state = evs
        .iter()
        .find_map(|e| match e {
            StreamEvent::ProviderState { state } => Some(state.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        (state.provider_id.as_str(), state.model_id.as_str()),
        ("moonshot", "kimi-k3")
    );
    assert_eq!(state.data["reasoning_content"], reasoning);
    let (finish, usage) = evs
        .iter()
        .find_map(|e| match e {
            StreamEvent::Done {
                finish_reason,
                usage,
            } => Some((*finish_reason, *usage)),
            _ => None,
        })
        .unwrap();
    assert_eq!(finish, FinishReason::ToolCalls);
    assert_eq!(usage.thinking, Some(ThinkingLevel::Max));

    // Kimi refuses sampling settings other than its own, and takes the newer limit field.
    let r = &srv.requests()[0];
    assert_eq!(r.path, "/chat/completions");
    assert_eq!(r.header("authorization"), Some("Bearer test-key-not-real"));
    let b = &r.body;
    assert!(b.get("temperature").is_none() && b.get("max_tokens").is_none());
    assert_eq!(b["max_completion_tokens"], 256);
    assert!(b.get("thinking").is_none() && b.get("reasoning_effort").is_none());
    assert_eq!(b["tools"][0]["function"]["name"], "get_weather");
}

#[tokio::test]
async fn the_continuation_sends_the_turns_reasoning_back_with_its_tool_call() {
    let state = ProviderState {
        provider_id: "moonshot".into(),
        model_id: "kimi-k3".into(),
        data: json!({"reasoning_content": "I'll call get_weather."}),
    };
    let b = body_for(continued(request("kimi-k3"), Some(state.clone()))).await;
    let assistant = &b["messages"][1];
    assert_eq!(assistant["role"], "assistant");
    assert_eq!(assistant["reasoning_content"], "I'll call get_weather.");
    assert_eq!(assistant["tool_calls"][0]["id"], "get_weather:0");
    assert_eq!(b["messages"][2]["tool_call_id"], "get_weather:0");

    // Another model's state isn't sent, and a tool call without state (an earlier answer,
    // or after a restart) still carries the field Moonshot requires.
    let other = ProviderState {
        model_id: "kimi-k3.1-pro".into(),
        ..state
    };
    for s in [Some(other), None] {
        let b = body_for(continued(request("kimi-k3"), s)).await;
        assert_eq!(b["messages"][1]["reasoning_content"], "");
    }
    // A model that doesn't think gets no reasoning field.
    let b = body_for(continued(request("moonshot-v1-8k"), None)).await;
    assert!(b["messages"][1].get("reasoning_content").is_none());
}

#[tokio::test]
async fn k3_thinking_levels_set_its_effort_and_it_cant_turn_thinking_off() {
    let mut req = request("kimi-k3");
    req.thinking = Some(ThinkingLevel::High);
    assert_eq!(body_for(req).await["reasoning_effort"], "high");

    // A caller that wants no thinking gets the lowest effort: K3 always thinks.
    let mut req = request("kimi-k3");
    req.reasoning = Reasoning::Off;
    assert_eq!(body_for(req).await["reasoning_effort"], "low");

    let srv = serve(vec![]).await;
    let mut req = request("kimi-k3");
    req.thinking = Some(ThinkingLevel::Off);
    let err = run(&srv.base, req).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("thinking level off not accepted by kimi-k3"),
        "{err}"
    );
    assert!(srv.requests().is_empty());
}

#[tokio::test]
async fn k2_6_has_an_instant_mode() {
    let mut req = request("kimi-k2.6");
    req.thinking = Some(ThinkingLevel::Off);
    let b = body_for(req).await;
    assert_eq!(b["thinking"], json!({"type": "disabled"}));
    assert!(b.get("reasoning_effort").is_none());
    assert_eq!(
        body_for(request("kimi-k2.6")).await["thinking"],
        json!({"type": "enabled"})
    );
}

#[test]
fn thinking_levels_per_kimi_model() {
    use ThinkingLevel::*;
    let l = |m| thinking_levels(ProviderKind::Moonshot, m);
    assert_eq!(l("kimi-k3"), [Low, High, Max]);
    assert_eq!(l("kimi-k3.1-pro-highspeed"), [Low, High, Max]);
    assert_eq!(l("kimi-k3.2-flash"), [Low, Medium, High, Max]);
    assert_eq!(l("kimi-k2.6"), [Off, High]);
    assert!(l("kimi-k2.7-code").is_empty());
    assert!(l("moonshot-v1-8k").is_empty());
}

/// A refused effort fails clearly: never dropped and sent again at Moonshot's default (max).
#[tokio::test]
async fn a_refused_effort_is_not_retried_without_it() {
    let srv = serve(vec![Reply::inline(
        400,
        "application/json",
        r#"{"error":{"message":"invalid reasoning_effort for this model","type":"invalid_request_error"}}"#,
    )])
    .await;
    let mut req = request("kimi-k3");
    req.thinking = Some(ThinkingLevel::Low);
    assert!(run(&srv.base, req).await.is_err());
    assert_eq!(srv.requests().len(), 1);
}
