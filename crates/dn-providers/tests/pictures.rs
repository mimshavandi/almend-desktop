//! Pictures in a person's message go to each provider in its own format (#2053), read through
//! the app's `ImageSource`; a request whose pictures can't go fails clearly and sends nothing.

mod common;

use common::{Reply, serve};
use dn_core::CoreError;
use dn_core::chat::{ChatMessage, ChatRequest, ContentPart, Reasoning, Role, StreamEvent};
use dn_providers::{
    ImageSource, Picture, ProviderConfig, ProviderKind, build, next_event, reads_pictures,
};
use dn_secrets::Secret;
use serde_json::{Value, json};
use std::sync::Arc;

/// Answers for a few attachment ids, fails for any other.
#[derive(Debug)]
struct Stored;

fn stored(name: &str, mime: &str, base64: String) -> Result<Picture, CoreError> {
    Ok(Picture {
        name: name.into(),
        mime_type: mime.into(),
        base64,
    })
}

impl ImageSource for Stored {
    fn read(&self, attachment_id: &str) -> Result<Picture, CoreError> {
        // Base64 just under the cap for one picture: four of them are over the cap together.
        let near_cap = "A".repeat(4_900_000);
        match attachment_id {
            "pic-1" => stored("kitchen.png", "image/png", "AAAA".into()),
            "pic-2" => stored("garden.jpg", "image/jpeg", "BBBB".into()),
            "svg" => stored("logo.svg", "image/svg+xml", "CCCC".into()),
            "big" => stored("huge.png", "image/png", "A".repeat(5_000_004)),
            id if id.starts_with("near-") => stored(id, "image/png", near_cap),
            other => Err(CoreError::ModelUnavailable {
                user_message: "That picture is gone.".into(),
                developer_message: other.into(),
                recovery: vec![],
            }),
        }
    }
}

fn cfg(id: &str, kind: ProviderKind, base: &str) -> ProviderConfig {
    ProviderConfig::new(id, kind)
        .with_base_url(base)
        .with_key(Secret::new("test-key-not-real"))
        .with_images(Arc::new(Stored))
}

fn picture(id: &str, mime: &str) -> ContentPart {
    ContentPart::Image {
        attachment_id: id.into(),
        mime_type: mime.into(),
    }
}

fn user(content: Vec<ContentPart>) -> ChatMessage {
    let mut m = ChatMessage::text(Role::User, "");
    m.content = content;
    m
}

/// A first message with one picture, an answer, then a question with a picture between two
/// pieces of text.
fn request(model: &str) -> ChatRequest {
    ChatRequest {
        thinking: None,
        model: model.parse().unwrap(),
        messages: vec![
            ChatMessage::text(Role::System, "Be brief."),
            user(vec![
                ContentPart::Text {
                    text: "My kitchen:".into(),
                },
                picture("pic-1", "image/png"),
            ]),
            ChatMessage::text(Role::Assistant, "Nice kitchen."),
            user(vec![
                ContentPart::Text {
                    text: "And this".into(),
                },
                picture("pic-2", "image/jpeg"),
                ContentPart::Text {
                    text: "one?".into(),
                },
            ]),
        ],
        tools: vec![],
        max_tokens: Some(64),
        temperature: None,
        response_schema: None,
        reasoning: Reasoning::Auto,
        caller: "chat.reply".into(),
        cache_prefix: None,
        adapter: None,
        native_web_search: None,
    }
}

async fn run(cfg: ProviderConfig, req: ChatRequest) -> Result<Vec<StreamEvent>, CoreError> {
    let p = build(cfg).unwrap();
    let mut s = p.chat(req);
    let mut out = Vec::new();
    while let Some(ev) = next_event(&mut s).await {
        out.push(ev?);
    }
    Ok(out)
}

fn message(e: CoreError) -> String {
    match e {
        CoreError::ModelUnavailable { user_message, .. } => user_message,
        other => panic!("not ModelUnavailable: {other:?}"),
    }
}

#[tokio::test]
async fn anthropic_gets_image_blocks_in_place() {
    let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
    run(
        cfg("anthropic", ProviderKind::Anthropic, &srv.base),
        request("byok:anthropic:claude-sonnet-5-5"),
    )
    .await
    .unwrap();
    let m = &srv.requests()[0].body["messages"];
    assert_eq!(
        m[0]["content"],
        json!([
            {"type": "text", "text": "My kitchen:"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}}
        ])
    );
    assert_eq!(
        m[2]["content"],
        json!([
            {"type": "text", "text": "And this"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": "BBBB"}},
            {"type": "text", "text": "one?"}
        ])
    );
}

#[tokio::test]
async fn openai_gets_input_images_as_data_urls() {
    let srv = serve(vec![Reply::sse("openai/text.sse")]).await;
    run(
        cfg("openai", ProviderKind::OpenAi, &srv.base),
        request("byok:openai:gpt-4o-mini"),
    )
    .await
    .unwrap();
    let input = &srv.requests()[0].body["input"];
    assert_eq!(input[0], json!({"role": "system", "content": "Be brief."}));
    assert_eq!(
        input[1],
        json!({"role": "user", "content": [
            {"type": "input_text", "text": "My kitchen:"},
            {"type": "input_image", "image_url": "data:image/png;base64,AAAA"}
        ]})
    );
    assert_eq!(
        input[3]["content"][1],
        json!({"type": "input_image", "image_url": "data:image/jpeg;base64,BBBB"})
    );
}

#[tokio::test]
async fn a_compatible_server_gets_image_url_parts() {
    let srv = serve(vec![Reply::sse("openai_compat/text.sse")]).await;
    run(
        ProviderConfig::new("ollama", ProviderKind::OpenAiCompatible)
            .with_base_url(&srv.base)
            .with_images(Arc::new(Stored)),
        request("remote:ollama:gemma3:4b"),
    )
    .await
    .unwrap();
    let m = &srv.requests()[0].body["messages"];
    assert_eq!(
        m[1]["content"],
        json!([
            {"type": "text", "text": "My kitchen:"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}
        ])
    );
    // A message without pictures keeps its plain text content.
    assert_eq!(
        m[2],
        json!({"role": "assistant", "content": "Nice kitchen."})
    );
}

#[tokio::test]
async fn gemini_gets_inline_data_parts() {
    let srv = serve(vec![Reply::sse("gemini/text.sse")]).await;
    run(
        cfg("gemini", ProviderKind::Gemini, &srv.base),
        request("byok:gemini:gemini-2.5-flash"),
    )
    .await
    .unwrap();
    let c = &srv.requests()[0].body["contents"];
    assert_eq!(
        c[2]["parts"],
        json!([
            {"text": "And this"},
            {"inlineData": {"mimeType": "image/jpeg", "data": "BBBB"}},
            {"text": "one?"}
        ])
    );
}

/// Each way a picture can't go is an error before any request: no source, a provider that
/// can't take pictures here, a picture that can't be read, a picture outside a person's
/// message.
#[tokio::test]
async fn pictures_that_cant_go_fail_before_anything_is_sent() {
    let srv = serve(vec![]).await;
    let no_source = ProviderConfig::new("anthropic", ProviderKind::Anthropic)
        .with_base_url(&srv.base)
        .with_key(Secret::new("test-key-not-real"));
    let e = run(no_source, request("byok:anthropic:claude-sonnet-5-5"))
        .await
        .unwrap_err();
    assert_eq!(message(e), "Pictures can't be sent from here.");

    let e = run(
        cfg("moonshot", ProviderKind::Moonshot, &srv.base),
        request("byok:moonshot:kimi-k2"),
    )
    .await
    .unwrap_err();
    assert!(message(e).starts_with("Kimi can't read pictures"));

    let mut gone = request("byok:anthropic:claude-sonnet-5-5");
    gone.messages
        .push(user(vec![picture("pic-3", "image/png")]));
    let e = run(cfg("anthropic", ProviderKind::Anthropic, &srv.base), gone)
        .await
        .unwrap_err();
    assert_eq!(message(e), "That picture is gone.");

    let mut answer = request("byok:gemini:gemini-2.5-flash");
    answer.messages[2]
        .content
        .push(picture("pic-1", "image/png"));
    let e = run(cfg("gemini", ProviderKind::Gemini, &srv.base), answer)
        .await
        .unwrap_err();
    assert_eq!(message(e), "Only your own messages can carry pictures.");

    // The type is the stored copy's, checked whatever the message says.
    let mut svg = request("byok:anthropic:claude-sonnet-5-5");
    svg.messages.push(user(vec![picture("svg", "image/png")]));
    let e = run(cfg("anthropic", ProviderKind::Anthropic, &srv.base), svg)
        .await
        .unwrap_err();
    assert_eq!(
        message(e),
        "“logo.svg” isn't a JPEG, PNG, GIF or WebP picture, so it can't be sent."
    );

    let mut big = request("byok:openai:gpt-4o-mini");
    big.messages.push(user(vec![picture("big", "image/png")]));
    let e = run(cfg("openai", ProviderKind::OpenAi, &srv.base), big)
        .await
        .unwrap_err();
    assert_eq!(
        message(e),
        "“huge.png” is too large to send (the most is 3.75 MB a picture)."
    );

    let mut together = request("byok:gemini:gemini-2.5-flash");
    for i in 0..4 {
        together
            .messages
            .push(user(vec![picture(&format!("near-{i}"), "image/png")]));
    }
    let e = run(cfg("gemini", ProviderKind::Gemini, &srv.base), together)
        .await
        .unwrap_err();
    assert!(message(e).starts_with("The pictures in this chat are too large to send together"),);

    assert!(srv.requests().is_empty());
}

/// Without pictures nothing changes: no source needed, the same plain text sent.
#[tokio::test]
async fn a_request_without_pictures_needs_no_source() {
    let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
    let mut req = request("byok:anthropic:claude-sonnet-5-5");
    req.messages = vec![ChatMessage::text(Role::User, "Say hello.")];
    run(
        ProviderConfig::new("anthropic", ProviderKind::Anthropic)
            .with_base_url(&srv.base)
            .with_key(Secret::new("test-key-not-real")),
        req,
    )
    .await
    .unwrap();
    let m: &Value = &srv.requests()[0].body["messages"][0];
    assert_eq!(m["content"][0]["text"], "Say hello.");
}

/// A message that is only a picture sends no empty text block (Anthropic refuses one).
#[tokio::test]
async fn a_picture_alone_sends_no_empty_text() {
    let srv = serve(vec![Reply::sse("anthropic/text.sse")]).await;
    let mut req = request("byok:anthropic:claude-sonnet-5-5");
    req.messages = vec![user(vec![
        ContentPart::Text { text: "".into() },
        picture("pic-1", "image/png"),
    ])];
    run(cfg("anthropic", ProviderKind::Anthropic, &srv.base), req)
        .await
        .unwrap();
    assert_eq!(
        srv.requests()[0].body["messages"][0]["content"],
        json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AAAA"}}])
    );
}

/// OpenAI's reasoning models read pictures, except the text-only o1-mini, o1-preview and
/// o3-mini (#2079); those are refused before a send instead of by OpenAI.
#[test]
fn openai_text_only_reasoning_models_do_not_read_pictures() {
    for m in [
        "o1",
        "o1-pro",
        "o3",
        "o3-pro",
        "o4-mini",
        "gpt-4o",
        "gpt-5",
        "gpt-6.3-astra",
    ] {
        assert!(
            reads_pictures(ProviderKind::OpenAi, m, None),
            "{m} reads pictures"
        );
    }
    for m in [
        "o1-mini",
        "o1-mini-2024-09-12",
        "o1-preview",
        "o3-mini",
        "O3-Mini-2025-01-31",
    ] {
        assert!(
            !reads_pictures(ProviderKind::OpenAi, m, None),
            "{m} doesn't read pictures"
        );
    }
}
