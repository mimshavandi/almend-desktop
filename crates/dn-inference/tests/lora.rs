//! LoRA adapters against real GGUFs (#589). Ignored by default so CI never downloads a
//! model. Run locally with a base model, a GGUF LoRA adapter trained on it, and a model of
//! another architecture:
//!
//! ```sh
//! DN_TEST_LORA_BASE_GGUF=/path/to/Llama-3.2-3B-Instruct-Q8_0.gguf \
//! DN_TEST_LORA_GGUF=/path/to/a-lora-for-it-f16.gguf \
//! DN_TEST_OTHER_GGUF=/path/to/qwen3-0.6b.gguf \
//!   cargo test -p dn-inference --release --test lora -- --ignored --test-threads=1
//! ```
#![cfg(feature = "llamacpp")]

use dn_core::chat::{AdapterRef, ChatMessage, ChatModel, ChatRequest, Role, StreamEvent, Usage};
use dn_inference::{
    AdapterFile, LlamaCppBackend, LoadOptions, LoadedModel, ModelSpec, PromptCache, next_event,
};
use std::sync::Arc;

fn env_path(var: &str) -> std::path::PathBuf {
    std::env::var(var)
        .unwrap_or_else(|_| panic!("set {var}"))
        .into()
}

/// The adapter at `path`, held open, with the sha256 of its bytes now.
fn adapter(path: std::path::PathBuf) -> AdapterFile {
    use sha2::{Digest, Sha256};
    let sha = Sha256::digest(std::fs::read(&path).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    AdapterFile::new("sql".into(), std::fs::File::open(&path).unwrap(), sha, path)
}

async fn load(
    path: std::path::PathBuf,
    prompt_cache: bool,
) -> dn_inference::Result<LoadedModel<LlamaCppBackend>> {
    let opts = LoadOptions {
        n_ctx: Some(4096),
        prompt_cache: PromptCache {
            enabled: prompt_cache,
            ram_bytes: 1 << 30,
        },
        adapters: vec![adapter(env_path("DN_TEST_LORA_GGUF"))].into(),
        ..Default::default()
    };
    LoadedModel::load(
        Arc::new(LlamaCppBackend::new()),
        &ModelSpec::gguf(path),
        &opts,
    )
    .await
}

/// A prompt long enough (over 256 tokens) for the cache to save it when it's replaced.
fn ask(adapter: Option<f32>) -> ChatRequest {
    let schema = (0..40)
        .map(|i| format!("CREATE TABLE t{i} (id INTEGER PRIMARY KEY, name TEXT, amount REAL);"))
        .collect::<Vec<_>>()
        .join("\n");
    ChatRequest {
        thinking: None,
        model: "local:test".parse().unwrap(),
        messages: vec![
            ChatMessage::text(Role::System, schema),
            ChatMessage::text(
                Role::User,
                "Write the SQL for: the total amount in t7 for names starting with A.",
            ),
        ],
        tools: vec![],
        max_tokens: Some(48),
        temperature: Some(0.0),
        response_schema: None,
        reasoning: Default::default(),
        caller: "test".into(),
        cache_prefix: None,
        adapter: adapter.map(|scale| AdapterRef {
            id: "sql".into(),
            scale,
        }),
        native_web_search: None,
    }
}

/// Runs `r` to the end: (text, usage), or the stream's error.
async fn run(
    m: &LoadedModel<LlamaCppBackend>,
    r: ChatRequest,
) -> Result<(String, Usage), dn_core::CoreError> {
    let mut s = m.chat(r);
    let (mut text, mut usage) = (String::new(), None);
    while let Some(ev) = next_event(&mut s).await {
        match ev? {
            StreamEvent::TextDelta { text: t } | StreamEvent::ReasoningDelta { text: t } => {
                text.push_str(&t)
            }
            StreamEvent::Done { usage: u, .. } => usage = Some(u),
            StreamEvent::ToolCall { .. }
            | StreamEvent::ToolCallProgress { .. }
            | StreamEvent::ToolCallRefused { .. }
            | StreamEvent::WebCitations { .. }
            | StreamEvent::WebSearchRan
            | StreamEvent::SearchSuggestions { .. }
            | StreamEvent::ProviderState { .. } => {}
        }
    }
    Ok((text, usage.expect("done")))
}

#[tokio::test]
#[ignore = "needs DN_TEST_LORA_BASE_GGUF and DN_TEST_LORA_GGUF"]
async fn the_adapter_applies_only_when_asked_and_its_cache_stays_its_own() {
    let base = env_path("DN_TEST_LORA_BASE_GGUF");
    let m = load(base.clone(), true).await.expect("load");
    let (plain, _) = run(&m, ask(None)).await.unwrap();
    let (lora, u) = run(&m, ask(Some(1.0))).await.unwrap();
    assert_ne!(plain, lora, "the adapter changes the answer");
    assert_eq!(
        u.cached_input_tokens, 0,
        "a prefix without the adapter isn't reused"
    );
    // Back without it: the prompt computed without the adapter comes back, same answer.
    let (again, u) = run(&m, ask(None)).await.unwrap();
    assert_eq!(again, plain);
    assert!(u.cached_input_tokens > 0, "{u:?}");
    let (lora_again, u) = run(&m, ask(Some(1.0))).await.unwrap();
    assert_eq!(lora_again, lora);
    assert!(u.cached_input_tokens > 0, "{u:?}");
    // Another strength is another cache.
    let (_, u) = run(&m, ask(Some(0.5))).await.unwrap();
    assert_eq!(u.cached_input_tokens, 0);
    m.unload().await.unwrap();

    // The same answers with no prompt reuse at all.
    let fresh = load(base, false).await.expect("load");
    assert_eq!(run(&fresh, ask(Some(1.0))).await.unwrap().0, lora);
    assert_eq!(run(&fresh, ask(None)).await.unwrap().0, plain);
}

#[tokio::test]
#[ignore = "needs DN_TEST_LORA_BASE_GGUF and DN_TEST_LORA_GGUF"]
async fn an_adapter_not_loaded_or_out_of_range_is_refused() {
    let m = load(env_path("DN_TEST_LORA_BASE_GGUF"), true)
        .await
        .expect("load");
    let mut other = ask(Some(1.0));
    other.adapter.as_mut().unwrap().id = "cve".into();
    let e = run(&m, other).await.unwrap_err();
    assert!(e.to_string().contains("wasn't loaded"), "{e}");
    for scale in [1.6, -0.1, f32::NAN] {
        let e = run(&m, ask(Some(scale))).await.unwrap_err();
        assert!(e.to_string().contains("outside"), "{scale}: {e}");
    }
    // The model still answers after a refusal.
    assert!(run(&m, ask(None)).await.is_ok());
}

#[tokio::test]
#[ignore = "needs DN_TEST_LORA_GGUF and DN_TEST_OTHER_GGUF"]
async fn an_adapter_for_another_model_fails_the_load() {
    let Err(e) = load(env_path("DN_TEST_OTHER_GGUF"), true).await else {
        panic!("an adapter for another architecture loaded");
    };
    assert!(e.to_string().contains("doesn't fit this model"), "{e}");
}

#[tokio::test]
#[ignore = "needs DN_TEST_LORA_BASE_GGUF and DN_TEST_LORA_GGUF"]
async fn an_adapter_whose_bytes_dont_hash_to_its_sha256_fails_the_load() {
    let path = env_path("DN_TEST_LORA_GGUF");
    let opts = LoadOptions {
        n_ctx: Some(4096),
        adapters: vec![AdapterFile::new(
            "sql".into(),
            std::fs::File::open(&path).unwrap(),
            "0".repeat(64),
            path,
        )]
        .into(),
        ..Default::default()
    };
    let Err(e) = LoadedModel::load(
        Arc::new(LlamaCppBackend::new()),
        &ModelSpec::gguf(env_path("DN_TEST_LORA_BASE_GGUF")),
        &opts,
    )
    .await
    else {
        panic!("an adapter with other bytes loaded");
    };
    let e = e.to_string();
    assert!(e.contains("adapter sql") && e.contains("hash to"), "{e}");
}
