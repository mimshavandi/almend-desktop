//! #484, ADR-0022 §5: a provider's error body never reaches a log line. A 400 can quote the
//! prompt back, and the prompt can hold mail. The failing call goes through the agent loop,
//! which logs `model call failed` with the error's kind, and every span and event is captured.

mod common;

use common::{Reply, serve};
use dn_agent::{CancelToken, LoopConfig, NoTools, run_loop};
use dn_core::chat::{ChatMessage, Role};
use dn_providers::{ProviderConfig, ProviderKind, build};
use dn_secrets::Secret;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

const SENTINEL: &str = "SENTINEL-MAIL-9c41 Dear Ana, the signed contract is attached";

/// Every span's and event's fields, at every level, as text.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<String>>>);

struct Text<'a>(&'a mut String);

impl Visit for Text<'_> {
    fn record_debug(&mut self, f: &Field, v: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {}={v:?}", f.name()));
    }
    fn record_str(&mut self, f: &Field, v: &str) {
        self.0.push_str(&format!(" {}={v}", f.name()));
    }
}

impl Lines {
    fn push(&self, meta: &Metadata<'_>, fields: impl FnOnce(&mut Text<'_>)) {
        let mut line = format!("{} {}", meta.level(), meta.name());
        fields(&mut Text(&mut line));
        self.0.lock().unwrap().push(line);
    }
}

impl Subscriber for Lines {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, a: &Attributes<'_>) -> Id {
        self.push(a.metadata(), |t| a.record(t));
        Id::from_u64(1 + self.0.lock().unwrap().len() as u64)
    }
    fn record(&self, _: &Id, r: &Record<'_>) {
        let mut line = String::from("record");
        r.record(&mut Text(&mut line));
        self.0.lock().unwrap().push(line);
    }
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, e: &Event<'_>) {
        self.push(e.metadata(), |t| e.record(t));
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

fn echoing(status: u16, body: String) -> Reply {
    let mut r = Reply::json(status, "openai/unauthorized.json");
    r.body = body.into_bytes();
    r
}

#[test]
fn a_failed_model_call_through_the_agent_loop_logs_no_body_text() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let lines = Lines::default();
    let _guard = tracing::subscriber::set_default(lines.clone());
    for (kind, id, model, body) in [
        (
            ProviderKind::OpenAi,
            "openai",
            "byok:openai:gpt-test",
            format!(
                r#"{{"error":{{"message":"Invalid content: {SENTINEL}","type":"invalid_request_error","code":"bad_prompt"}}}}"#
            ),
        ),
        (
            ProviderKind::Anthropic,
            "anthropic",
            "byok:anthropic:claude-test",
            format!(
                r#"{{"type":"error","error":{{"type":"invalid_request_error","message":"messages.0: {SENTINEL}"}}}}"#
            ),
        ),
    ] {
        let err = rt.block_on(async {
            let srv = serve(vec![echoing(400, body)]).await;
            let p = build(
                ProviderConfig::new(id, kind)
                    .with_base_url(&srv.base)
                    .with_key(Secret::new("test-key-not-real")),
            )
            .unwrap();
            let cfg = LoopConfig::new("assistant.default", model.parse().unwrap());
            let history = vec![ChatMessage::text(
                Role::User,
                format!("Summarise: {SENTINEL}"),
            )];
            run_loop(
                &*p,
                &NoTools,
                &cfg,
                history,
                &CancelToken::new(),
                &mut |_| {},
            )
            .await
            .expect_err("the provider refused the call")
        });
        // What the caller gets, and may log, holds no body text either.
        assert!(!format!("{err} {err:?}").contains("SENTINEL"), "{err:?}");
    }
    let all = lines.0.lock().unwrap();
    assert!(
        all.iter().any(|l| l.contains("model call failed")),
        "the failure was logged: {all:#?}"
    );
    let leaked: Vec<&String> = all.iter().filter(|l| l.contains("SENTINEL")).collect();
    assert!(leaked.is_empty(), "body text in log lines: {leaked:#?}");
    // The error's kind, and on the diagnostics target (the app's log file, #2107) its
    // cleaned detail: status, error type and code. Never the body.
    assert!(
        all.iter()
            .any(|l| l.contains("error.type=model unavailable")
                || l.contains("error=model unavailable")),
        "the error kind is logged: {all:#?}"
    );
    assert!(
        all.iter()
            .any(|l| l.contains("HTTP 400") && l.contains("invalid_request_error")),
        "the status and the error type are logged: {all:#?}"
    );
}
