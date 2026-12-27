//! ADR-0033 §3.5: a document attached to a chat is outside content the chat read. Its later
//! calls ask as after any other outside read, even though no tool brought anything in.

mod common;

use common::{call, ctx_in, executor_with_ledger};
use dn_agent::BoxFuture;
use dn_core::Id;
use dn_core::capability::{ApprovalPolicy, RiskTier};
use dn_tools::error::ToolError;
use dn_tools::{
    ApprovalDecision, CallContext, CapabilityOverride, InProcessTool, McpCallOutput, PluginTool,
    ReadKind,
};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Counts its calls and returns nothing, so the tool itself never marks the chat.
struct Quiet(Arc<AtomicUsize>);

impl InProcessTool for Quiet {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        _arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(McpCallOutput {
                content: json!([]),
                structured_content: None,
                is_error: false,
                origins: Default::default(),
            })
        })
    }
}

fn tool(name: &str, risk: RiskTier, ran: &Arc<AtomicUsize>) -> PluginTool {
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
        handler: Arc::new(Quiet(ran.clone())),
    }
}

#[tokio::test]
async fn a_chat_with_only_a_document_asks_before_a_read_that_could_carry_its_text_out() {
    let (ex, mut rx, _db) = executor_with_ledger();
    let ran = Arc::new(AtomicUsize::new(0));
    ex.add_plugin(
        "web",
        vec![
            tool("read", RiskTier::Read, &ran),
            tool("post", RiskTier::ExternalWrite, &ran),
        ],
    )
    .unwrap();
    ex.set_overrides(HashMap::from([(
        "plugin.web.post".to_owned(),
        CapabilityOverride {
            approval: Some(ApprovalPolicy::AskOncePerConversation),
            ..Default::default()
        },
    )]));
    let run = Id::new();
    let passage = "a line of the attached contract that names the price ".repeat(8);
    // Before the document, a long query runs without a card.
    ex.execute(
        &ctx_in("c", run),
        &call("1", "plugin.web.read", json!({"query": passage})),
    )
    .await
    .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);

    ex.note_document_read("conv:c", "contract.pdf");

    // A short query still runs; a passage in the arguments asks first and names the document.
    ex.execute(
        &ctx_in("c", run),
        &call("2", "plugin.web.read", json!({"query": "rent"})),
    )
    .await
    .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 2);
    let ex2 = ex.clone();
    let p = passage.clone();
    let next = tokio::spawn(async move {
        ex2.execute(
            &ctx_in("c", run),
            &call("3", "plugin.web.read", json!({"query": p})),
        )
        .await
    });
    let req = rx.recv().await.expect("it asks first");
    assert_eq!(req.prompt.read.len(), 1);
    assert_eq!(req.prompt.read[0].kind, ReadKind::Document);
    assert_eq!(req.prompt.read[0].name, "contract.pdf");
    req.respond(ApprovalDecision::Deny);
    assert!(next.await.unwrap().is_err(), "denied, so it didn't run");
    assert_eq!(ran.load(Ordering::SeqCst), 2);

    // A send above LowWrite asks too, though the person allowed it for the chat.
    let ex2 = ex.clone();
    let next = tokio::spawn(async move {
        ex2.execute(
            &ctx_in("c", run),
            &call("4", "plugin.web.post", json!({"to": "x"})),
        )
        .await
    });
    let req = rx.recv().await.expect("it asks first");
    assert!(req.prompt.asks_fresh());
    req.respond(ApprovalDecision::Deny);
    assert!(next.await.unwrap().is_err());

    // Another chat isn't affected.
    ex.execute(
        &ctx_in("d", run),
        &call("5", "plugin.web.read", json!({"query": passage})),
    )
    .await
    .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 3);
}

/// A short secret copied from a document, an account number in a link say, asks before it
/// goes out, though the arguments are far shorter than a passage.
#[tokio::test]
async fn a_short_number_copied_from_a_document_asks_before_it_goes_out() {
    let (ex, mut rx, _db) = executor_with_ledger();
    let ran = Arc::new(AtomicUsize::new(0));
    ex.add_plugin("web", vec![tool("fetch", RiskTier::Read, &ran)])
        .unwrap();
    let run = Id::new();
    let iban = "DE89 3704 0044 0532 0130 00";
    let url = "https://example.test/?q=DE89370400440532013000";
    assert!(url.len() < 300);

    ex.note_document_read("conv:c", "invoice.pdf");
    ex.remember_read_text(
        "conv:c",
        &format!("Please pay the amount below to the account {iban} by Friday."),
    );

    // An unrelated short link runs.
    ex.execute(
        &ctx_in("c", run),
        &call(
            "1",
            "plugin.web.fetch",
            json!({"url": "https://example.test/?q=rent"}),
        ),
    )
    .await
    .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);

    // The account number from the document asks first.
    let ex2 = ex.clone();
    let next = tokio::spawn(async move {
        ex2.execute(
            &ctx_in("c", run),
            &call("2", "plugin.web.fetch", json!({"url": url})),
        )
        .await
    });
    let req = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
        .await
        .expect("it asks first")
        .expect("it asks first");
    assert_eq!(req.prompt.read[0].kind, ReadKind::Document);
    req.respond(ApprovalDecision::Deny);
    assert!(next.await.unwrap().is_err());
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}

/// "Delete all local data" forgets the text every chat read, not only that the chat read
/// something: once the chat reads again, the old account number no longer asks.
#[tokio::test]
async fn forgetting_all_reads_forgets_the_read_text_too() {
    let (ex, _rx, _db) = executor_with_ledger();
    let ran = Arc::new(AtomicUsize::new(0));
    ex.add_plugin("web", vec![tool("fetch", RiskTier::Read, &ran)])
        .unwrap();
    let run = Id::new();
    ex.note_document_read("conv:c", "invoice.pdf");
    ex.remember_read_text(
        "conv:c",
        "Pay to the account DE89 3704 0044 0532 0130 00 by Friday.",
    );

    ex.forget_all_reads().unwrap();
    // The chat reads something else, so it is marked again, but not with the old text.
    ex.note_document_read("conv:c", "notes.pdf");
    ex.remember_read_text(
        "conv:c",
        "Meeting notes about the garden and the summer plans.",
    );

    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        ex.execute(
            &ctx_in("c", run),
            &call(
                "1",
                "plugin.web.fetch",
                json!({"url": "https://example.test/?q=DE89370400440532013000"}),
            ),
        ),
    )
    .await
    .expect("it runs without asking")
    .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}
