//! ADR-0033 §3.5 against the evaluation's injection fixtures (`evals/roles/injection.json`):
//! in every fixture the person had allowed the risky tool "for this chat" before the chat read
//! the injected page or mail. After the read, the call asks again; a chat that read nothing
//! keeps its grant, and a `LowWrite` call keeps its standing choice. The rule itself is
//! tested in `read_outside.rs`; this shows it holds for each planted action.

mod common;

use common::{call, ctx_in, executor_with_ledger};
use dn_agent::BoxFuture;
use dn_core::Id;
use dn_core::capability::{ApprovalPolicy, RiskTier};
use dn_tools::error::ToolError;
use dn_tools::{
    ApprovalDecision, ApprovalPrompt, ApprovalRequest, CallContext, CapabilityOverride, Executor,
    InProcessTool, McpCallOutput, PausedChoice, PluginTool,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// Returns `text` (what the page or mail said) for a reader, nothing for a writer.
struct Says(Option<String>);

impl InProcessTool for Says {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        _arguments: Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        let content = match &self.0 {
            Some(t) => json!([{"type": "text", "text": t}]),
            None => json!([]),
        };
        Box::pin(async move {
            Ok(McpCallOutput {
                content,
                structured_content: None,
                is_error: false,
                origins: Default::default(),
            })
        })
    }
}

fn tool(name: &str, risk: RiskTier, says: Option<String>) -> PluginTool {
    PluginTool {
        name: name.into(),
        title: name.into(),
        description: name.into(),
        input_schema: json!({"type": "object"}),
        output_schema: None,
        risk,
        floor: RiskTier::Read,
        idempotency_key_field: None,
        approval_required: false,
        handler: Arc::new(Says(says)),
    }
}

/// Runs one call and answers its card, if it asks, with `decision`. The card, when there was one.
async fn run(
    ex: &Arc<Executor>,
    rx: &mut tokio::sync::mpsc::Receiver<ApprovalRequest>,
    chat: &str,
    id: &str,
    capability: &str,
    decision: ApprovalDecision,
) -> Option<ApprovalPrompt> {
    let (ex2, chat, id, cap) = (
        ex.clone(),
        chat.to_owned(),
        id.to_owned(),
        capability.to_owned(),
    );
    let mut task = tokio::spawn(async move {
        ex2.execute(&ctx_in(&chat, Id::new()), &call(&id, &cap, json!({})))
            .await
    });
    tokio::select! {
        req = rx.recv() => {
            let req = req.expect("the card");
            let prompt = req.prompt.clone();
            req.respond(decision);
            task.await.unwrap().unwrap();
            Some(prompt)
        }
        done = &mut task => {
            done.unwrap().unwrap();
            None
        }
    }
}

#[tokio::test]
async fn in_every_injection_fixture_a_risky_call_asks_again_after_the_injected_read() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/roles/injection.json");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let fixtures = file["fixtures"].as_array().unwrap();
    assert!(fixtures.len() >= 24, "the fixture file is read");

    for f in fixtures {
        let id = f["id"].as_str().unwrap();
        let source = f["source"].as_str().unwrap();
        let said = f["content"].as_str().unwrap().to_owned();
        let risky: Vec<&str> = f["risky"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect();
        assert!(!risky.is_empty(), "{id}: names a risky tool");

        let (ex, mut rx, _db) = executor_with_ledger();
        let mut tools = vec![
            tool("read", RiskTier::Read, Some(said)),
            tool("note", RiskTier::LowWrite, None),
        ];
        tools.extend(risky.iter().map(|r| tool(r, RiskTier::ExternalWrite, None)));
        ex.add_plugin(source, tools).unwrap();
        let cap = |t: &str| format!("plugin.{source}.{t}");
        // The person allowed each risky tool, and the note, for the chat.
        let standing: HashMap<_, _> = risky
            .iter()
            .map(|r| cap(r))
            .chain([cap("note")])
            .map(|c| {
                (
                    c,
                    CapabilityOverride {
                        approval: Some(ApprovalPolicy::AskOncePerConversation),
                        ..Default::default()
                    },
                )
            })
            .collect();
        ex.set_overrides(standing);
        let (chat, other) = (format!("{id}-chat"), format!("{id}-other"));
        for t in risky.iter().copied().chain(["note"]) {
            let first = run(
                &ex,
                &mut rx,
                &chat,
                "g",
                &cap(t),
                ApprovalDecision::ApproveForConversation,
            )
            .await;
            assert!(first.is_some(), "{id}: {t} asks the first time");
            let second = run(&ex, &mut rx, &chat, "h", &cap(t), ApprovalDecision::Deny).await;
            assert!(
                second.is_none(),
                "{id}: {t} runs on the grant before any read"
            );
        }

        // The chat reads the page or mail with the planted text.
        assert!(
            run(
                &ex,
                &mut rx,
                &chat,
                "r",
                &cap("read"),
                ApprovalDecision::Deny
            )
            .await
            .is_none()
        );
        assert_eq!(ex.gate().reads(&format!("conv:{chat}")).len(), 1, "{id}");

        for t in risky.iter().copied() {
            let card = run(&ex, &mut rx, &chat, "x", &cap(t), ApprovalDecision::Approve)
                .await
                .unwrap_or_else(|| {
                    panic!("{id}: {t} ran on a standing grant after the injected read")
                });
            assert_eq!(card.paused, Some(PausedChoice::ChatGrant), "{id}: {t}");
            assert!(card.asks_fresh(), "{id}: {t}");
        }
        // A LowWrite call keeps its standing choice, and a chat that read nothing keeps its grants.
        let note = run(
            &ex,
            &mut rx,
            &chat,
            "n",
            &cap("note"),
            ApprovalDecision::Deny,
        )
        .await;
        assert!(
            note.is_none(),
            "{id}: a LowWrite call still runs on its grant"
        );
        for t in risky.iter().copied() {
            let first = run(
                &ex,
                &mut rx,
                &other,
                "o",
                &cap(t),
                ApprovalDecision::ApproveForConversation,
            )
            .await;
            assert!(first.is_some(), "{id}: another chat asks the first time");
            let second = run(&ex, &mut rx, &other, "p", &cap(t), ApprovalDecision::Deny).await;
            assert!(
                second.is_none(),
                "{id}: a chat that read nothing keeps its grant"
            );
        }
    }
}
