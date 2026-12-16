//! #968: the ledger keeps no raw secret from a write's arguments or output, and a write with
//! no key to hash its arguments under doesn't run.

mod common;

use common::{call, ctx_in, executor_with_ledger, trusted_fixture};
use dn_tools::{ApprovalDecision, Executor, McpClient, MemorySecretStore};
use std::sync::Arc;

// Built at run time, so this file holds no string a scanner would flag.
fn token() -> String {
    format!("ghp_{}", "a1B2".repeat(9))
}

fn write(n: u32, text: &str) -> dn_core::chat::ToolCall {
    call(
        &format!("n{n}"),
        "mcp.fixture.write_note",
        serde_json::json!({"note": text}),
    )
}

#[tokio::test]
async fn a_token_in_a_write_is_not_in_the_ledger_or_the_unknown_list() {
    let (ex, mut rx, db) = executor_with_ledger();
    ex.add_server(McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap())
        .await
        .unwrap();
    let t = token();
    let run = dn_core::Id::new();
    let ex2 = ex.clone();
    let text = format!("my key is {t}");
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &write(1, &text)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    let (rows, leaked): (i64, i64) = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT count(*), sum(instr(arguments_json || ifnull(output_json, '') || idempotency_key, ?1) > 0)
             FROM tool_ledger_runs",
            [&t],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((rows, leaked), (1, 0));
    // What the "did this go through?" list reads.
    db.lock()
        .unwrap()
        .execute("UPDATE tool_ledger_runs SET status = 'unknown'", [])
        .unwrap();
    let listed = serde_json::to_string(&ex.unknown_outcomes().unwrap()).unwrap();
    assert!(!listed.contains(&t), "{listed}");
    assert!(listed.contains("[redacted]"), "{listed}");
}

#[tokio::test]
async fn a_write_with_no_key_fails_clearly_and_stores_nothing() {
    let (gate, mut rx) = dn_tools::ApprovalGate::new(4);
    let db = common::ledger_db();
    // No key store: nothing to hash the arguments under.
    let ex = Arc::new(Executor::new(Arc::new(gate), db.clone()));
    ex.add_server(McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap())
        .await
        .unwrap();
    let run = dn_core::Id::new();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &write(1, "hi")).await });
    // The call is refused before it asks, or asks and is refused after: either way it fails.
    if let Some(req) = rx.recv().await {
        req.respond(ApprovalDecision::Approve);
    }
    let err = task.await.unwrap().unwrap_err().to_string();
    assert!(
        err.to_lowercase().contains("key") || err.contains("record"),
        "{err}"
    );
    let n: i64 = db
        .lock()
        .unwrap()
        .query_row("SELECT count(*) FROM tool_ledger_runs", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 0);
}
