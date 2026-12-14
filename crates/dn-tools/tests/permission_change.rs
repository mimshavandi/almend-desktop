//! #846: a permission narrowed while a call waits for an answer is checked again before the
//! call runs; the answer was for the old permission.

mod common;

use common::{call, ctx_in, executor, trusted_fixture};
use dn_tools::{ApprovalDecision, CapabilityOverride, McpClient, MemorySecretStore};
use std::collections::HashMap;
use std::sync::Arc;

#[tokio::test]
async fn a_tool_turned_off_while_its_card_is_open_doesnt_run() {
    let (ex, mut rx) = executor();
    let c = McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap();
    ex.add_server(c).await.unwrap();
    let run = dn_core::Id::new();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move {
        ex2.execute(
            &ctx_in("conv-1", run),
            &call("k1", "mcp.fixture.delete_all", serde_json::json!({})),
        )
        .await
    });
    let pending = rx.recv().await.unwrap();
    // The person turns the tool off while the card is open, then answers Allow once.
    ex.set_overrides(HashMap::from([(
        "mcp.fixture.delete_all".to_owned(),
        CapabilityOverride {
            disabled: true,
            ..Default::default()
        },
    )]));
    pending.respond(ApprovalDecision::Approve);
    let err = task.await.unwrap().unwrap_err();
    assert!(
        format!("{err:?}").contains("permission changed while it waited"),
        "{err:?}"
    );
}
