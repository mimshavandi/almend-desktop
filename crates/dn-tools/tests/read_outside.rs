//! ADR-0033 §3.5: once a chat has read content from outside, its next call above `LowWrite`
//! asks again, whatever the person allowed for the chat.

mod common;

use common::{call, ctx_in, executor};
use dn_agent::BoxFuture;
use dn_core::Id;
use dn_core::capability::{ApprovalPolicy, RiskTier};
use dn_tools::error::ToolError;
use dn_tools::{
    ApprovalDecision, CallContext, CapabilityOverride, Executor, InProcessTool, McpCallOutput,
    PluginTool,
};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Count(Arc<AtomicUsize>);

impl InProcessTool for Count {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        _arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(McpCallOutput {
                content: json!([{"type": "text", "text": "ok"}]),
                structured_content: None,
                is_error: false,
                origins: Default::default(),
            })
        })
    }
}

fn tool(name: &str, risk: RiskTier, h: Arc<dyn InProcessTool>) -> PluginTool {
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
        handler: h,
    }
}

const READ: &str = "plugin.web.read";
const POST: &str = "plugin.web.post";
const NOTE: &str = "plugin.web.note";

/// A reader, a send (`ExternalWrite`, allowed for chats) and a note (`LowWrite`).
fn setup() -> (
    Arc<Executor>,
    tokio::sync::mpsc::Receiver<dn_tools::ApprovalRequest>,
    Arc<AtomicUsize>,
) {
    let (ex, rx) = executor();
    let ran = Arc::new(AtomicUsize::new(0));
    let h = Arc::new(Count(ran.clone()));
    ex.add_plugin(
        "web",
        vec![
            tool("read", RiskTier::Read, h.clone()),
            tool("post", RiskTier::ExternalWrite, h.clone()),
            tool("note", RiskTier::LowWrite, h),
        ],
    )
    .unwrap();
    ex.set_overrides(HashMap::from([(
        POST.to_owned(),
        CapabilityOverride {
            approval: Some(ApprovalPolicy::AskOncePerConversation),
            ..Default::default()
        },
    )]));
    (ex, rx, ran)
}

#[tokio::test]
async fn a_chat_grant_is_paused_after_the_chat_reads_from_outside() {
    let (ex, mut rx, ran) = setup();
    let run = Id::new();
    // Before any reading: allow for this chat, and the next call runs without a card.
    let ex2 = ex.clone();
    let first = tokio::spawn(async move {
        ex2.execute(&ctx_in("c", run), &call("1", POST, json!({})))
            .await
    });
    let req = rx.recv().await.unwrap();
    assert!(req.prompt.read.is_empty() && !req.prompt.grant_paused);
    req.respond(ApprovalDecision::ApproveForConversation);
    first.await.unwrap().unwrap();
    ex.execute(&ctx_in("c", run), &call("2", POST, json!({})))
        .await
        .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 2, "the grant works");

    // The chat reads outside content. The grant is paused: a card, naming what was read.
    ex.execute(&ctx_in("c", run), &call("3", READ, json!({})))
        .await
        .unwrap();
    assert_eq!(ex.gate().reads("conv:c").len(), 1, "the read is recorded");
    for id in ["4", "5"] {
        let (ex2, id) = (ex.clone(), id.to_owned());
        let next = tokio::spawn(async move {
            ex2.execute(&ctx_in("c", run), &call(&id, POST, json!({})))
                .await
        });
        let req = rx.recv().await.expect("it asks again");
        assert_eq!(req.prompt.read.len(), 1);
        assert_eq!(req.prompt.read[0].server_id, "plugin:web");
        assert!(req.prompt.grant_paused);
        assert!(req.prompt.asks_fresh());
        req.respond(ApprovalDecision::Approve);
        next.await.unwrap().unwrap();
    }
    // Allowing once didn't bring the grant back; "always allow" isn't accepted.
    let (ex2, id) = (ex.clone(), "6".to_owned());
    let last = tokio::spawn(async move {
        ex2.execute(&ctx_in("c", run), &call(&id, POST, json!({})))
            .await
    });
    rx.recv()
        .await
        .unwrap()
        .respond(ApprovalDecision::ApproveForConversation);
    assert!(last.await.unwrap().is_err());
    assert_eq!(ran.load(Ordering::SeqCst), 5);
}

#[tokio::test]
async fn own_data_writes_and_other_chats_keep_their_standing_choice() {
    let (ex, mut rx, ran) = setup();
    let run = Id::new();
    // A chat that read from outside still runs a `LowWrite` call on its standing choice.
    ex.execute(&ctx_in("c", run), &call("1", READ, json!({})))
        .await
        .unwrap();
    let ex2 = ex.clone();
    let note = tokio::spawn(async move {
        ex2.execute(&ctx_in("c", run), &call("2", NOTE, json!({})))
            .await
    });
    let mut note = note;
    let req = tokio::select! {
        r = rx.recv() => r.unwrap(),
        done = &mut note => panic!("no card: {done:?}"),
    };
    assert!(req.prompt.read.is_empty(), "a LowWrite call isn't marked");
    req.respond(ApprovalDecision::ApproveForConversation);
    note.await.unwrap().unwrap();
    ex.execute(&ctx_in("c", run), &call("3", NOTE, json!({})))
        .await
        .unwrap();
    // Another chat has read nothing: its own grant works as before.
    let ex2 = ex.clone();
    let other = tokio::spawn(async move {
        ex2.execute(&ctx_in("d", run), &call("4", POST, json!({})))
            .await
    });
    let req = rx.recv().await.unwrap();
    assert!(req.prompt.read.is_empty());
    req.respond(ApprovalDecision::ApproveForConversation);
    other.await.unwrap().unwrap();
    ex.execute(&ctx_in("d", run), &call("5", POST, json!({})))
        .await
        .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 5);
}

#[tokio::test]
async fn the_activity_row_says_asked_first_even_for_a_tool_set_to_run_without_asking() {
    let (ex, mut rx, ran) = setup();
    ex.set_overrides(HashMap::from([(
        POST.to_owned(),
        CapabilityOverride {
            approval: Some(ApprovalPolicy::Auto),
            ..Default::default()
        },
    )]));
    let run = Id::new();
    ex.execute(&ctx_in("c", run), &call("1", READ, json!({})))
        .await
        .unwrap();
    let ex2 = ex.clone();
    let post = tokio::spawn(async move {
        ex2.execute(&ctx_in("c", run), &call("2", POST, json!({})))
            .await
    });
    let req = rx.recv().await.unwrap();
    assert!(req.prompt.grant_paused);
    req.respond(ApprovalDecision::Approve);
    post.await.unwrap().unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 2);
    assert!(ex.flush_activity(std::time::Duration::from_secs(10)));
}

#[tokio::test]
async fn reads_survive_a_grant_reset_and_are_seeded_from_stored_calls() {
    let (ex, _rx, _ran) = setup();
    ex.gate().note_read(
        "conv:c",
        dn_tools::ReadSource {
            server_id: "plugin:web".into(),
            tool: "read".into(),
        },
    );
    ex.gate().clear_conversation("conv:c");
    assert_eq!(
        ex.gate().reads("conv:c").len(),
        1,
        "a reset keeps the record"
    );
    ex.gate().forget_reads("conv:c");
    assert!(
        ex.gate().reads("conv:c").is_empty(),
        "deleting the chat clears it"
    );

    // Stored calls: a write doesn't taint, a reader does, a missing tool is unknown.
    ex.seed_reads("conv:d", [POST, NOTE]);
    assert!(ex.gate().reads("conv:d").is_empty());
    ex.seed_reads("conv:d", [READ, READ, "gone_tool"]);
    let r = ex.gate().reads("conv:d");
    assert_eq!(r.len(), 2);
    assert_eq!(r[0].server_id, "plugin:web");
    assert_eq!(r[1].server_id, "unknown");
    assert_eq!(r[1].tool, "unknown tool");
}
