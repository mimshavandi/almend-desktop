//! #897: every call is recorded in the activity list: reads, refusals and failures too, with
//! who asked and how it was allowed, and never a secret or a result's text.

mod common;

use common::{call, ctx_in, executor_with_ledger, trusted_fixture};
use dn_core::capability::RiskTier;
use dn_tools::activity::{self, Approval, Filter, Outcome, Who};
use dn_tools::{
    ApprovalDecision, CallContext, CapabilityOverride, McpClient, MemorySecretStore, PluginCall,
    ValueRef,
};
use std::collections::HashMap;
use std::sync::Arc;

type Db = Arc<std::sync::Mutex<rusqlite::Connection>>;

fn rows(db: &Db) -> Vec<activity::Entry> {
    activity::list(&db.lock().unwrap(), &Filter::default(), 100).unwrap()
}

async fn fixture() -> (
    Arc<dn_tools::Executor>,
    tokio::sync::mpsc::Receiver<dn_tools::ApprovalRequest>,
    Db,
) {
    let (ex, rx, db) = executor_with_ledger();
    let c = McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap();
    ex.add_server(c).await.unwrap();
    (ex, rx, db)
}

fn note(n: u32) -> dn_core::chat::ToolCall {
    call(
        &format!("n{n}"),
        "mcp.fixture.write_note",
        serde_json::json!({"note": format!("note {n}")}),
    )
}

#[tokio::test]
async fn a_read_is_recorded_as_not_asked() {
    let (ex, _rx, db) = fixture().await;
    let ctx = ctx_in("conv-1", dn_core::Id::new());
    ex.execute(
        &ctx,
        &call("e1", "mcp.fixture.echo", serde_json::json!({"text": "hi"})),
    )
    .await
    .unwrap();
    let r = rows(&db);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].capability_id, "mcp.fixture.echo");
    assert_eq!(
        r[0].who,
        Who::Chat {
            id: Some("conv-1".into())
        }
    );
    assert_eq!(r[0].approval, Some(Approval::Read));
    assert_eq!(r[0].outcome, Outcome::Done);
    assert_eq!(r[0].arguments.as_deref(), Some(r#"{"text":"hi"}"#));
}

#[tokio::test]
async fn a_write_records_who_answered_how_and_a_refusal_says_why() {
    let (ex, mut rx, db) = fixture().await;
    let run = dn_core::Id::new();
    // Allow for this chat, then run again with no card, then deny after raising the stakes.
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("conv-1", run), &note(1)).await });
    rx.recv()
        .await
        .unwrap()
        .respond(ApprovalDecision::ApproveForConversation);
    task.await.unwrap().unwrap();
    ex.execute(&ctx_in("conv-1", run), &note(2)).await.unwrap();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("conv-2", run), &note(3)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Deny);
    assert!(task.await.unwrap().is_err());
    let r = rows(&db);
    assert_eq!(r.len(), 3);
    // Newest first.
    assert_eq!((r[0].outcome, r[0].approval), (Outcome::Refused, None));
    assert_eq!(r[0].reason.as_deref(), Some("Not approved"));
    assert_eq!(r[1].approval, Some(Approval::ChatGrant));
    assert_eq!(r[2].approval, Some(Approval::ThisCall));
    assert!(r.iter().all(|e| e.outcome != Outcome::Failed));
}

#[tokio::test]
async fn an_add_ons_call_is_recorded_under_its_name() {
    let (ex, _rx, db) = fixture().await;
    let ctx = CallContext::for_plugin(
        dn_core::Id::new(),
        PluginCall {
            plugin_id: "digest".into(),
            name: "Digest".into(),
            max_tier: RiskTier::Read,
            job: None,
        },
        vec![],
    );
    ex.execute(
        &ctx,
        &call("e1", "mcp.fixture.echo", serde_json::json!({"text": "hi"})),
    )
    .await
    .unwrap();
    assert_eq!(
        rows(&db)[0].who,
        Who::Addon {
            id: "digest".into(),
            name: "Digest".into(),
            job: None
        }
    );
}

#[tokio::test]
async fn a_servers_secret_in_the_arguments_is_redacted() {
    let store = MemorySecretStore::new();
    dn_tools::SecretStore::set(&store, "mcp.fixture.token", "echo-me-secret-value").unwrap();
    let mut cfg = trusted_fixture();
    if let dn_tools::McpTransport::Stdio { env, .. } = &mut cfg.transport {
        env.insert("API_TOKEN".into(), ValueRef::secret("mcp.fixture.token"));
    }
    let (ex, _rx, db) = executor_with_ledger();
    ex.add_server(McpClient::new(cfg, Arc::new(store)).unwrap())
        .await
        .unwrap();
    let ctx = ctx_in("conv-1", dn_core::Id::new());
    ex.execute(
        &ctx,
        &call(
            "e1",
            "mcp.fixture.echo",
            serde_json::json!({"text": "the token is echo-me-secret-value"}),
        ),
    )
    .await
    .unwrap();
    let r = rows(&db);
    let args = r[0].arguments.clone().unwrap();
    assert!(!args.contains("echo-me-secret-value"), "{args}");
    assert!(args.contains("[redacted]"), "{args}");
    let dump: String = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT group_concat(ifnull(arguments,'') || ifnull(reason,'') || title, '|') \
             FROM tool_activity",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!dump.contains("echo-me-secret-value"));
}

#[tokio::test]
async fn a_sensitive_tools_arguments_are_a_fingerprint_unless_full_text_is_on() {
    let (ex, mut rx, db) = fixture().await;
    ex.set_overrides(HashMap::from([(
        "mcp.fixture.write_note".to_owned(),
        CapabilityOverride {
            risk: Some(RiskTier::Sensitive),
            ..Default::default()
        },
    )]));
    let run = dn_core::Id::new();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(1)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    let r = rows(&db);
    assert_eq!(r[0].risk, "Sensitive");
    assert_eq!(r[0].arguments, None);
    assert!(r[0].fingerprint.is_some());
    activity::set_keep_full_text(&db.lock().unwrap(), true).unwrap();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(2)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    assert!(
        rows(&db)[0]
            .arguments
            .as_deref()
            .unwrap()
            .contains("note 2")
    );
}
