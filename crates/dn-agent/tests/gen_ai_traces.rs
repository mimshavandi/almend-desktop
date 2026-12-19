//! Run traces use the OpenTelemetry GenAI names and carry no content (ADR-0020 §8).
//! Its own test binary: the subscriber below must be the only one while it runs.

use dn_agent::{
    BoxFuture, CancelToken, LoopConfig, ToolContext, ToolExecutor, ToolOutput, run_loop,
};
use dn_core::CoreError;
use dn_core::chat::{
    ChatMessage, ChatModel, ChatRequest, EventStream, FinishReason, Role, StreamEvent, ToolCall,
    ToolSpec, Usage,
};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Replays one scripted response per call.
struct Scripted(Mutex<VecDeque<Vec<StreamEvent>>>);

impl ChatModel for Scripted {
    fn chat(&self, _: ChatRequest) -> EventStream {
        let events = self.0.lock().unwrap().pop_front().expect("scripted");
        Box::pin(replay(events))
    }
}

fn replay(
    events: Vec<StreamEvent>,
) -> impl futures_core::Stream<Item = Result<StreamEvent, CoreError>> + Send {
    struct It(std::vec::IntoIter<StreamEvent>);
    impl futures_core::Stream for It {
        type Item = Result<StreamEvent, CoreError>;
        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            std::task::Poll::Ready(self.0.next().map(Ok))
        }
    }
    It(events.into_iter())
}

/// One tool, `search`, whose result is content.
struct Search;

impl ToolExecutor for Search {
    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "search".into(),
            description: "search".into(),
            input_schema: json!({"type": "object"}),
        }]
    }
    fn execute<'a>(
        &'a self,
        _: &'a ToolCall,
        _: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        Box::pin(async { Ok(ToolOutput::text("SECRET-RESULT")) })
    }
}

/// Collects every span and event field as `name=value`, for the trace test below.
#[derive(Clone, Default)]
struct Fields(Arc<Mutex<Vec<String>>>);

struct Push<'a>(&'a Mutex<Vec<String>>);

impl tracing::field::Visit for Push<'_> {
    fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
        self.0.lock().unwrap().push(format!("{}={v:?}", f.name()));
    }
    fn record_str(&mut self, f: &tracing::field::Field, v: &str) {
        self.0.lock().unwrap().push(format!("{}={v}", f.name()));
    }
}

impl tracing::Subscriber for Fields {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, s: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        self.0
            .lock()
            .unwrap()
            .push(format!("span {}", s.metadata().name()));
        s.record(&mut Push(&self.0));
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, r: &tracing::span::Record<'_>) {
        r.record(&mut Push(&self.0));
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, e: &tracing::Event<'_>) {
        e.record(&mut Push(&self.0));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[tokio::test]
async fn traces_use_gen_ai_names_and_carry_no_content() {
    let model = Scripted(Mutex::new(VecDeque::from(vec![
        vec![
            StreamEvent::TextDelta {
                text: "SECRET-ANSWER".into(),
            },
            StreamEvent::ToolCall {
                call: ToolCall {
                    id: "c1".into(),
                    name: "search".into(),
                    arguments: json!({"q": "SECRET-ARG"}),
                },
            },
            StreamEvent::Done {
                finish_reason: FinishReason::ToolCalls,
                usage: Usage::default(),
            },
        ],
        vec![StreamEvent::Done {
            finish_reason: FinishReason::Stop,
            usage: Usage {
                input_tokens: 120,
                output_tokens: 5,
                cached_input_tokens: 90,
                ..Default::default()
            },
        }],
    ])));
    let fields = Fields::default();
    let _guard = tracing::subscriber::set_default(fields.clone());
    let c = LoopConfig::new(
        "assistant.default",
        "byok:gemini:gemini-3-pro".parse().unwrap(),
    );
    run_loop(
        &model,
        &Search,
        &c,
        vec![ChatMessage::text(Role::User, "SECRET-PROMPT")],
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let got = fields.0.lock().unwrap().clone();
    for want in [
        "span chat",
        "gen_ai.operation.name=chat",
        "gen_ai.provider.name=gcp.gemini",
        "gen_ai.request.model=gemini-3-pro",
        "gen_ai.response.finish_reasons=tool_calls",
        "gen_ai.usage.input_tokens=120",
        "gen_ai.usage.cache_read.input_tokens=90",
        "span execute_tool",
        "gen_ai.operation.name=execute_tool",
        "gen_ai.tool.name=search",
        "gen_ai.tool.call.id=c1",
    ] {
        assert!(got.iter().any(|f| f == want), "missing {want} in {got:?}");
    }
    assert!(
        got.iter().all(|f| !f.contains("SECRET")),
        "content in a trace field: {got:?}"
    );

    // A failed model call logs the error's kind, never its text: a provider's or a local
    // model's error can echo the request. (One test, so this subscriber is the only one.)
    fields.0.lock().unwrap().clear();
    let err = run_loop(
        &Failing,
        &Search,
        &c,
        vec![ChatMessage::text(Role::User, "hi")],
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .expect_err("the model failed");
    assert!(
        err.to_string().contains("SECRET-ECHO"),
        "the person still sees it"
    );
    let got = fields.0.lock().unwrap().clone();
    assert!(
        got.iter().any(|f| f == "error=model unavailable"),
        "the kind is logged: {got:?}"
    );
    assert!(
        got.iter().any(|f| f == "error.type=model unavailable"),
        "{got:?}"
    );
    assert!(
        got.iter().all(|f| !f.contains("SECRET")),
        "error text in a trace field: {got:?}"
    );
}

/// A model whose error quotes the request.
struct Failing;

impl ChatModel for Failing {
    fn chat(&self, _: ChatRequest) -> EventStream {
        Box::pin(Once(Some(Err(CoreError::ModelUnavailable {
            user_message: "The model refused the request.".into(),
            developer_message: "HTTP 400: Invalid content: SECRET-ECHO".into(),
            recovery: vec![],
        }))))
    }
}

struct Once(Option<Result<StreamEvent, CoreError>>);

impl futures_core::Stream for Once {
    type Item = Result<StreamEvent, CoreError>;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::task::Poll::Ready(self.0.take())
    }
}
