//! A tool call is checked against the schemas its server declared (#1245): the arguments
//! before the call runs, `structuredContent` after it.

mod common;

use common::{call, executor};
use dn_agent::{BoxFuture, CancelToken, ToolContext, ToolExecutor};
use dn_core::Id;
use dn_core::capability::RiskTier;
use dn_core::chat::ContentPart;
use dn_tools::error::ToolError;
use dn_tools::{CallContext, InProcessTool, McpCallOutput, PluginTool};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Counts its calls and answers with `structured`.
struct Scripted {
    calls: AtomicUsize,
    structured: Option<serde_json::Value>,
}

impl InProcessTool for Scripted {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        _arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let structured = self.structured.clone();
        Box::pin(async move {
            Ok(McpCallOutput {
                content: serde_json::json!([{"type": "text", "text": "done"}]),
                structured_content: structured,
                is_error: false,
                origins: Default::default(),
            })
        })
    }
}

fn tool(
    risk: RiskTier,
    input: serde_json::Value,
    output: Option<serde_json::Value>,
    h: Arc<Scripted>,
) -> PluginTool {
    PluginTool {
        name: "t".into(),
        title: "t".into(),
        description: "test tool".into(),
        input_schema: input,
        output_schema: output,
        risk,
        floor: risk,
        idempotency_key_field: None,
        approval_required: false,
        handler: h,
    }
}

fn scripted(structured: Option<serde_json::Value>) -> Arc<Scripted> {
    Arc::new(Scripted {
        calls: AtomicUsize::new(0),
        structured,
    })
}

fn input() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {"n": {"type": "integer"}},
        "required": ["n"],
        "additionalProperties": false
    })
}

/// What the model reads from the call: `Err` for an error result.
async fn run(ex: &Arc<dn_tools::Executor>, args: serde_json::Value) -> Result<String, String> {
    let ctx = ToolContext {
        agent_id: "assistant.default".into(),
        caller: "chat.reply".into(),
        conversation_id: Some(Id::new()),
        run_id: Id::new(),
        step: 0,
        cancel: CancelToken::new(),
        allowed_tools: Vec::new(),
        incognito: false,
        tainted: false,
        origins: Default::default(),
    };
    let exec: Arc<dyn ToolExecutor> = ex.clone();
    let out = exec
        .execute(&call("c1", "plugin__acme__t", args), &ctx)
        .await
        .unwrap();
    let text = out
        .content
        .iter()
        .map(|c| match c {
            ContentPart::Text { text } => text.clone(),
            _ => String::new(),
        })
        .collect::<String>();
    if out.is_error { Err(text) } else { Ok(text) }
}

#[tokio::test]
async fn arguments_that_dont_fit_the_schema_are_refused_before_the_tool_runs() {
    let (ex, _rx) = executor();
    let h = scripted(None);
    ex.add_plugin("acme", vec![tool(RiskTier::Read, input(), None, h.clone())])
        .unwrap();
    for bad in [
        serde_json::json!({"n": "seven"}),
        serde_json::json!({"n": 1, "extra": true}),
    ] {
        let m = run(&ex, bad).await.unwrap_err();
        assert!(m.contains("the arguments don't match"), "{m}");
    }
    assert_eq!(h.calls.load(Ordering::SeqCst), 0);
    run(&ex, serde_json::json!({"n": 3})).await.unwrap();
    assert_eq!(h.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_schema_that_cant_be_checked_refuses_the_call() {
    let (ex, _rx) = executor();
    let h = scripted(None);
    let huge = serde_json::json!({"type": "object", "description": "x".repeat(20_000)});
    ex.add_plugin("acme", vec![tool(RiskTier::Read, huge, None, h.clone())])
        .unwrap();
    let m = run(&ex, serde_json::json!({})).await.unwrap_err();
    // Which tool and server, and why, in the tool's words only.
    assert!(
        m.contains("`t`")
            && m.contains("`plugin:acme`")
            && m.contains("because its schema is too large, so its input can't be checked"),
        "{m}"
    );
    assert_eq!(h.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn structured_content_is_checked_against_the_output_schema() {
    let out = serde_json::json!({"type": "object", "properties": {"ok": {"type": "boolean"}},
        "required": ["ok"]});
    // A matching result passes.
    let (ex, _rx) = executor();
    ex.add_plugin(
        "acme",
        vec![tool(
            RiskTier::Read,
            input(),
            Some(out.clone()),
            scripted(Some(serde_json::json!({"ok": true}))),
        )],
    )
    .unwrap();
    assert!(run(&ex, serde_json::json!({"n": 1})).await.is_ok());
    // One that doesn't is not used; a read can simply be asked again.
    let (ex, _rx) = executor();
    ex.add_plugin(
        "acme",
        vec![tool(
            RiskTier::Read,
            input(),
            Some(out.clone()),
            scripted(Some(serde_json::json!({"ok": "yes"}))),
        )],
    )
    .unwrap();
    let m = run(&ex, serde_json::json!({"n": 1})).await.unwrap_err();
    assert!(m.contains("didn't match"), "{m}");
    // No structured content, nothing to check.
    let (ex, _rx) = executor();
    ex.add_plugin(
        "acme",
        vec![tool(RiskTier::Read, input(), Some(out), scripted(None))],
    )
    .unwrap();
    assert!(run(&ex, serde_json::json!({"n": 1})).await.is_ok());
}
