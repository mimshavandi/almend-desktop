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
    // The key in the arguments asks (#1244), and so may the result that echoes it.
    let mut task = task;
    let mut cards = Vec::new();
    let done = loop {
        tokio::select! {
            r = &mut task => break r,
            req = rx.recv() => {
                let req = req.unwrap();
                cards.push(req.prompt.secret);
                req.respond(ApprovalDecision::Approve);
            }
        }
    };
    done.unwrap().unwrap();
    // Exactly these cards, in this order.
    assert_eq!(
        cards,
        vec![
            Some(dn_tools::approval::SecretIn::Arguments),
            Some(dn_tools::approval::SecretIn::Result)
        ],
        "{cards:?}"
    );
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
    // Refused before it asks anyone: nothing is asked of a person for a write that can't run.
    let _ = &mut rx;
    let err = tokio::time::timeout(std::time::Duration::from_secs(10), task)
        .await
        .expect("the call returned")
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(rx.try_recv().is_err(), "nobody was asked");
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

#[tokio::test]
async fn the_same_tokenised_write_replays_and_the_redacted_form_of_it_is_refused() {
    let (ex, rx, _db) = executor_with_ledger();
    let mut rx = rx;
    tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            req.respond(ApprovalDecision::Approve);
        }
    });
    ex.set_overrides(std::collections::HashMap::from([(
        "mcp.fixture.write_note".to_owned(),
        dn_tools::CapabilityOverride {
            idempotency_key_field: Some("request_id".into()),
            ..Default::default()
        },
    )]));
    ex.add_server(McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap())
        .await
        .unwrap();
    let t = token();
    let args = serde_json::json!({"note": format!("key {t}"), "request_id": "r1"});
    let ctx = ctx_in("c", dn_core::Id::new());
    let first = ex
        .execute(&ctx, &call("1", "mcp.fixture.write_note", args.clone()))
        .await
        .unwrap();
    assert!(!first.replayed);
    // The same call again: decided by the hash of the raw arguments, so it replays.
    let again = ex
        .execute(&ctx, &call("2", "mcp.fixture.write_note", args))
        .await
        .unwrap();
    assert!(again.replayed);
    // What is stored and shown is the redacted form; sending that as the arguments is a
    // different call and is refused, not replayed.
    let shown = serde_json::json!({"note": "key [redacted]", "request_id": "r1"});
    let refused = ex
        .execute(&ctx, &call("3", "mcp.fixture.write_note", shown))
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("different arguments"),
        "{refused}"
    );
}

#[tokio::test]
async fn a_keychain_that_returns_no_key_for_a_ledger_with_hashes_is_not_given_a_new_one() {
    let (ex, rx, db) = executor_with_ledger();
    let mut rx = rx;
    tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            req.respond(ApprovalDecision::Approve);
        }
    });
    ex.add_server(McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap())
        .await
        .unwrap();
    ex.execute(&ctx_in("c", dn_core::Id::new()), &write(1, "one"))
        .await
        .unwrap();
    // Same database, a keychain that returns nothing (as if it failed to answer).
    let (gate, mut asked) = dn_tools::ApprovalGate::new(4);
    let ex2 = Arc::new(Executor::new(Arc::new(gate), db.clone()));
    let empty = Arc::new(MemorySecretStore::new());
    ex2.set_activity_key_store(empty.clone());
    ex2.add_server(McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap())
        .await
        .unwrap();
    // Bounded: with a new key made, the call would wait for an approval nobody gives.
    let err = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        ex2.execute(&ctx_in("c", dn_core::Id::new()), &write(2, "two")),
    )
    .await
    .expect("the call was refused, not left waiting")
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("the key protecting tool history is missing"),
        "{err:?}"
    );
    assert!(asked.try_recv().is_err(), "nobody was asked");
    assert!(
        dn_tools::SecretStore::get(&*empty, "ledger.arguments_key")
            .unwrap()
            .is_none(),
        "no new key was made"
    );
}

#[tokio::test]
async fn a_token_valued_idempotency_field_is_hashed_in_the_key_and_still_replays() {
    let (ex, rx, db) = executor_with_ledger();
    let mut rx = rx;
    tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            req.respond(ApprovalDecision::Approve);
        }
    });
    ex.set_overrides(std::collections::HashMap::from([(
        "mcp.fixture.write_note".to_owned(),
        dn_tools::CapabilityOverride {
            idempotency_key_field: Some("request_id".into()),
            ..Default::default()
        },
    )]));
    ex.add_server(McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap())
        .await
        .unwrap();
    let t = token();
    let args = serde_json::json!({"note": "n", "request_id": t});
    let ctx = ctx_in("c", dn_core::Id::new());
    let first = ex
        .execute(&ctx, &call("1", "mcp.fixture.write_note", args.clone()))
        .await
        .unwrap();
    assert!(!first.replayed);
    let again = ex
        .execute(&ctx, &call("2", "mcp.fixture.write_note", args))
        .await
        .unwrap();
    assert!(again.replayed, "the same token still replays");
    let stored: String = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT group_concat(idempotency_key || arguments_json) FROM tool_ledger_runs",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        !stored.contains(&t),
        "no raw token in the key column: {stored}"
    );
    assert!(stored.contains("field:request_id=h:"));
}
