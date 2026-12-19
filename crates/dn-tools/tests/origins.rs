//! ADR-0022: a tagged server's tools give their origin, by capability id or by the name the
//! model uses; other servers and unknown tools give none.

mod common;

use common::{executor, fixture_server_path};
use dn_core::origin::OriginId;
use dn_tools::{McpClient, McpServerConfig, MemorySecretStore};
use std::collections::HashMap;
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread")]
async fn a_tagged_servers_tools_give_its_origin() {
    let (ex, _rx) = executor();
    ex.add_server(
        McpClient::new(
            McpServerConfig::stdio("fixture", fixture_server_path().to_string_lossy(), vec![])
                .unsandboxed(),
            Arc::new(MemorySecretStore::new()),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let echo = ex
        .capabilities()
        .into_iter()
        .find(|c| c.spec.id == "mcp.fixture.echo")
        .unwrap();
    assert_eq!(ex.origin_for("mcp.fixture.echo"), None, "not tagged yet");

    let origin = OriginId::new("mcp:fixture").unwrap();
    ex.set_tagged_servers(HashMap::from([("fixture".to_string(), origin.clone())]));
    assert_eq!(ex.origin_for("mcp.fixture.echo"), Some(origin.clone()));
    assert_eq!(
        ex.origin_for(&echo.llm_name),
        Some(origin),
        "by the model's name too"
    );
    assert_eq!(ex.origin_for("mcp.other.echo"), None);
    assert_eq!(ex.origin_for("search_chats"), None);

    ex.set_tagged_servers(HashMap::new());
    assert_eq!(
        ex.origin_for("mcp.fixture.echo"),
        None,
        "replaced, not added to"
    );
}

/// #474: what a tagged server returns comes back as it was, through the ledger and its
/// replay. The Twin tells the person's own mail from forged mail by Gmail's `labelIds`
/// (`SENT`), never by the From: header, so nothing on the path may drop or rewrite them.
#[tokio::test(flavor = "multi_thread")]
async fn a_tagged_servers_output_keeps_gmails_label_ids_through_the_ledger() {
    use dn_core::capability::{ApprovalPolicy, RiskTier};
    use dn_store::MigrationSet;
    // The app's ledger connection is its database, which has dn-store's origin tables.
    let ledger =
        dn_store::open_in_memory(&[MigrationSet::new("tool_ledger", dn_tools::migrations())])
            .unwrap();
    let (gate, _rx) = dn_tools::ApprovalGate::new(4);
    let ex = Arc::new(dn_tools::Executor::new(
        Arc::new(gate),
        Arc::new(std::sync::Mutex::new(ledger)),
    ));
    ex.set_activity_key_store(Arc::new(dn_tools::MemorySecretStore::new()));
    ex.add_server(
        McpClient::new(
            McpServerConfig::stdio("gmail", fixture_server_path().to_string_lossy(), vec![])
                .unsandboxed(),
            Arc::new(MemorySecretStore::new()),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    ex.set_tagged_servers(HashMap::from([(
        "gmail".to_string(),
        OriginId::new("mcp:gmail").unwrap(),
    )]));
    // As a remote server's tool: low_write, so the call is kept in the ledger.
    ex.set_overrides(HashMap::from([(
        "mcp.gmail.echo".to_string(),
        dn_tools::CapabilityOverride {
            risk: Some(RiskTier::LowWrite),
            approval: Some(ApprovalPolicy::Auto),
            ..Default::default()
        },
    )]));
    let message = serde_json::json!({
        "id": "18c2",
        "threadId": "18c2",
        "labelIds": ["SENT", "IMPORTANT"],
        "payload": { "headers": [{ "name": "From", "value": "Owner <owner@example.com>" }] }
    })
    .to_string();
    let ctx = dn_tools::CallContext::new(Some("conv-1".into()), dn_core::Id::new());
    let call = common::call(
        "c1",
        "mcp.gmail.echo",
        serde_json::json!({ "text": message }),
    );
    let out = ex.execute(&ctx, &call).await.unwrap();
    assert!(!out.replayed);
    assert_eq!(out.output.text(), message, "byte for byte");
    let again = ex.execute(&ctx, &call).await.unwrap();
    assert!(again.replayed, "from the ledger");
    assert_eq!(again.output, out.output);
    let back: serde_json::Value = serde_json::from_str(&again.output.text()).unwrap();
    assert_eq!(back["labelIds"], serde_json::json!(["SENT", "IMPORTANT"]));
}

/// Review of #650: a call in flight when its origin is revoked (sign-out, a move) is
/// stamped at its start, so its result is refused, not stored under the next generation.
#[tokio::test(flavor = "multi_thread")]
async fn a_result_returned_after_its_origin_was_revoked_is_refused() {
    use dn_agent::{CancelToken, ToolContext, ToolExecutor};
    use dn_store::MigrationSet;
    let db = Arc::new(std::sync::Mutex::new(
        dn_store::open_in_memory(&[MigrationSet::new("tool_ledger", dn_tools::migrations())])
            .unwrap(),
    ));
    let (gate, _rx) = dn_tools::ApprovalGate::new(4);
    let ex = Arc::new(dn_tools::Executor::new(Arc::new(gate), Arc::clone(&db)));
    ex.set_activity_key_store(Arc::new(dn_tools::MemorySecretStore::new()));
    ex.add_server(
        McpClient::new(
            common::trusted_fixture(),
            Arc::new(MemorySecretStore::new()),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    let origin = OriginId::new("mcp:fixture").unwrap();
    ex.set_tagged_servers(HashMap::from([("fixture".to_string(), origin.clone())]));
    let ctx = || ToolContext {
        agent_id: "assistant.default".into(),
        caller: "chat.reply".into(),
        conversation_id: None,
        run_id: dn_core::Id::new(),
        step: 0,
        cancel: CancelToken::new(),
        allowed_tools: Vec::new(),
        incognito: false,
        origins: Default::default(),
        tainted: false,
    };

    // Not revoked: the result carries the origin.
    let echo = common::call(
        "c0",
        "mcp.fixture.echo",
        serde_json::json!({ "text": "hi" }),
    );
    let out = ToolExecutor::execute(&*ex, &echo, &ctx()).await.unwrap();
    assert!(out.origins.get(&origin).is_some());

    let slow = common::call("c1", "mcp.fixture.slow", serde_json::json!({}));
    let (ex2, c) = (Arc::clone(&ex), ctx());
    let running = tokio::spawn(async move { ToolExecutor::execute(&*ex2, &slow, &c).await });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    {
        let mut conn = db.lock().unwrap();
        dn_store::retention::revoke_and_remove(&mut conn, &origin, &[]).unwrap();
    }
    let out = running.await.unwrap().unwrap();
    assert!(out.is_error, "{:?}", out.content);
    assert!(out.origins.is_empty());
}

/// Review of #661: a write call's ledger row takes the calling run's origins, not only its
/// server's: its arguments may hold what that run read.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_calls_ledger_row_carries_the_calling_runs_origins() {
    use dn_core::capability::{ApprovalPolicy, RiskTier};
    use dn_store::MigrationSet;
    let db = Arc::new(std::sync::Mutex::new(
        dn_store::open_in_memory(&[MigrationSet::new("tool_ledger", dn_tools::migrations())])
            .unwrap(),
    ));
    let (gate, _rx) = dn_tools::ApprovalGate::new(4);
    let ex = Arc::new(dn_tools::Executor::new(Arc::new(gate), Arc::clone(&db)));
    ex.set_activity_key_store(Arc::new(dn_tools::MemorySecretStore::new()));
    ex.add_server(
        McpClient::new(
            McpServerConfig::stdio("notes", fixture_server_path().to_string_lossy(), vec![])
                .unsandboxed(),
            Arc::new(MemorySecretStore::new()),
        )
        .unwrap(),
    )
    .await
    .unwrap();
    ex.set_overrides(HashMap::from([(
        "mcp.notes.echo".to_string(),
        dn_tools::CapabilityOverride {
            risk: Some(RiskTier::LowWrite),
            approval: Some(ApprovalPolicy::Auto),
            ..Default::default()
        },
    )]));
    let gmail = OriginId::new("mcp:gmail").unwrap();
    let read = {
        let c = db.lock().unwrap();
        dn_core::origin::Origins::one(
            gmail.clone(),
            dn_store::retention::stamp(&c, &gmail).unwrap(),
        )
    };
    let ctx =
        dn_tools::CallContext::new(Some("conv-1".into()), dn_core::Id::new()).with_origins(read);
    let call = common::call(
        "c1",
        "mcp.notes.echo",
        serde_json::json!({ "text": "Ann's invoice" }),
    );
    ex.execute(&ctx, &call).await.unwrap();
    let c = db.lock().unwrap();
    let present = dn_tools::ledger::origins_present(&c).unwrap();
    assert!(present.iter().any(|(o, _)| o == &gmail), "{present:?}");
}
