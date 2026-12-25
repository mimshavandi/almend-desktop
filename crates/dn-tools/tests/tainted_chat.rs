//! ADR-0033 §3.5: in a chat that holds attached third-party text, a write by a connected
//! server's or an add-on's tool needs a fresh approval each time, whatever "allow for this
//! chat" or a stored "run without asking" says. Without such text nothing changes. Reads still
//! run on the person's standing choice.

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
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Ran(Mutex<u32>);

impl InProcessTool for Ran {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        _arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        *self.0.lock().unwrap() += 1;
        // Returns nothing: a result with text would itself count as outside content read by
        // the chat (#1263), and these tests are about attached documents alone.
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

fn tools(ex: &Executor, list: &[(&str, RiskTier)], ran: Arc<Ran>) {
    ex.add_plugin(
        "p",
        list.iter()
            .map(|(name, risk)| PluginTool {
                name: (*name).into(),
                title: (*name).into(),
                description: "does something".into(),
                input_schema: json!({"type": "object"}),
                output_schema: None,
                risk: *risk,
                floor: RiskTier::Read,
                idempotency_key_field: None,
                approval_required: false,
                handler: ran.clone(),
            })
            .collect(),
    )
    .unwrap();
}

fn tainted(run: Id) -> CallContext {
    let mut c = ctx_in("chat", run);
    c.tainted = true;
    c
}

/// Runs `id` and answers its card, if one comes, with `answer`; says whether one came.
async fn run_with(
    ex: &Arc<Executor>,
    rx: &mut tokio::sync::mpsc::Receiver<dn_tools::ApprovalRequest>,
    ctx: CallContext,
    id: &str,
    answer: ApprovalDecision,
) -> (bool, bool) {
    let (ex2, name) = (ex.clone(), format!("plugin.p.{id}"));
    let task = tokio::spawn(async move { ex2.execute(&ctx, &call("1", &name, json!({}))).await });
    let asked = match tokio::time::timeout(std::time::Duration::from_millis(300), rx.recv()).await {
        Ok(Some(req)) => {
            req.respond(answer);
            true
        }
        _ => false,
    };
    (asked, task.await.unwrap().is_ok())
}

#[tokio::test]
async fn a_chat_grant_no_longer_covers_a_risky_call_once_the_chat_holds_a_document() {
    let (ex, mut rx) = executor();
    let ran = Arc::new(Ran::default());
    tools(&ex, &[("send", RiskTier::ExternalWrite)], ran.clone());
    // The person's standing choice: ask once for the chat.
    let mut ov = HashMap::new();
    ov.insert(
        "plugin.p.send".to_owned(),
        CapabilityOverride {
            approval: Some(ApprovalPolicy::AskOncePerConversation),
            ..Default::default()
        },
    );
    ex.set_overrides(ov);
    // First call: asked, and "allow for this chat" is given.
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        ctx_in("chat", Id::new()),
        "send",
        ApprovalDecision::ApproveForConversation,
    )
    .await;
    assert!((asked, ok) == (true, true));
    // Without a document the grant holds: no card.
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        ctx_in("chat", Id::new()),
        "send",
        ApprovalDecision::Approve,
    )
    .await;
    assert!(
        (asked, ok) == (false, true),
        "no document: the grant covers it"
    );
    // With a document in the chat, the same call asks again, and runs only when allowed once.
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        tainted(Id::new()),
        "send",
        ApprovalDecision::Approve,
    )
    .await;
    assert!(
        (asked, ok) == (true, true),
        "document: asks despite the grant"
    );
    // ...and "allow for this chat" isn't accepted there: it doesn't run.
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        tainted(Id::new()),
        "send",
        ApprovalDecision::ApproveForConversation,
    )
    .await;
    assert!((asked, ok) == (true, false));
    // A denial stops it.
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        tainted(Id::new()),
        "send",
        ApprovalDecision::Deny,
    )
    .await;
    assert!((asked, ok) == (true, false));
    assert_eq!(
        *ran.0.lock().unwrap(),
        3,
        "first, grant-covered, allowed once"
    );
}

#[tokio::test]
async fn a_tool_set_to_run_without_asking_asks_in_a_chat_with_a_document() {
    let (ex, mut rx) = executor();
    let ran = Arc::new(Ran::default());
    tools(&ex, &[("wipe", RiskTier::Destructive)], ran.clone());
    let mut ov = HashMap::new();
    ov.insert(
        "plugin.p.wipe".to_owned(),
        CapabilityOverride {
            approval: Some(ApprovalPolicy::Auto),
            ..Default::default()
        },
    );
    ex.set_overrides(ov);
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        tainted(Id::new()),
        "wipe",
        ApprovalDecision::Approve,
    )
    .await;
    assert!(
        (asked, ok) == (true, true),
        "asks, and runs when allowed once"
    );
}

#[tokio::test]
async fn reads_keep_their_standing_choice_and_small_writes_ask() {
    let (ex, mut rx) = executor();
    let ran = Arc::new(Ran::default());
    tools(
        &ex,
        &[("look", RiskTier::Read), ("note", RiskTier::LowWrite)],
        ran.clone(),
    );
    let mut ov = HashMap::new();
    ov.insert(
        "plugin.p.note".to_owned(),
        CapabilityOverride {
            approval: Some(ApprovalPolicy::Auto),
            ..Default::default()
        },
    );
    ex.set_overrides(ov);
    // A read runs without a card.
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        tainted(Id::new()),
        "look",
        ApprovalDecision::Approve,
    )
    .await;
    assert!((asked, ok) == (false, true), "a read runs without a card");
    // A small write, set to run without asking, asks in a tainted chat (a third-party tool can
    // declare a lower tier than it deserves), and not otherwise.
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        ctx_in("chat", Id::new()),
        "note",
        ApprovalDecision::Approve,
    )
    .await;
    assert!((asked, ok) == (false, true), "no document: no card");
    let (asked, ok) = run_with(
        &ex,
        &mut rx,
        tainted(Id::new()),
        "note",
        ApprovalDecision::Approve,
    )
    .await;
    assert!((asked, ok) == (true, true), "document: asks");
}

#[test]
fn an_add_on_call_made_from_a_tainted_run_is_tainted() {
    let run = Id::new();
    let call = dn_tools::PluginCall {
        plugin_id: "p".into(),
        name: "P".into(),
        max_tier: RiskTier::ExternalWrite,
        job: None,
    };
    let plain = CallContext::for_plugin(run, call.clone(), Vec::new());
    assert!(!plain.tainted);
    assert!(plain.with_tainted(true).tainted);
}
