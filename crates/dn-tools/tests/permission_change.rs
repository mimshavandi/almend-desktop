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

use dn_core::capability::{ApprovalPolicy, RiskTier};
use dn_tools::{ApprovalRequest, Executor};
use std::time::Duration;
use tokio::sync::mpsc::Receiver;

const NOTE: &str = "mcp.fixture.write_note";

async fn fixture() -> (Arc<Executor>, Receiver<ApprovalRequest>) {
    let (ex, rx) = executor();
    let c = McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap();
    ex.add_server(c).await.unwrap();
    (ex, rx)
}

fn note(n: u32) -> dn_core::chat::ToolCall {
    call(
        &format!("n{n}"),
        NOTE,
        serde_json::json!({"note": format!("note {n}")}),
    )
}

/// Runs the call; returns whether a card was shown (it is then denied) or it ran without.
async fn asked(
    ex: &Arc<Executor>,
    rx: &mut Receiver<ApprovalRequest>,
    tool_call: dn_core::chat::ToolCall,
) -> bool {
    let ex2 = ex.clone();
    let run = dn_core::Id::new();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("conv-1", run), &tool_call).await });
    match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
        Ok(Some(card)) => {
            card.respond(ApprovalDecision::Deny);
            let _ = task.await;
            true
        }
        _ => {
            let _ = task.await;
            false
        }
    }
}

fn stricter() -> HashMap<String, CapabilityOverride> {
    HashMap::from([(
        NOTE.to_owned(),
        CapabilityOverride {
            risk: Some(RiskTier::ExternalWrite),
            approval: Some(ApprovalPolicy::AskOncePerConversation),
            ..Default::default()
        },
    )])
}

/// The risk is raised while the card is open and the person clicks Allow in this chat: the
/// call is refused and the grant isn't kept, so the retry asks.
#[tokio::test]
async fn a_chat_grant_given_for_a_permission_that_changed_isnt_kept() {
    let (ex, mut rx) = fixture().await;
    let ex2 = ex.clone();
    let run = dn_core::Id::new();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("conv-1", run), &note(1)).await });
    let card = rx.recv().await.unwrap();
    ex.set_overrides(stricter());
    card.respond(ApprovalDecision::ApproveForConversation);
    let err = task.await.unwrap().unwrap_err();
    assert!(
        format!("{err:?}").contains("changed while it was waiting"),
        "{err:?}"
    );
    assert!(
        asked(&ex, &mut rx, note(2)).await,
        "the retry ran on the grant"
    );
}

/// A grant that exists is gone once the tool's permission changes, and doesn't come back when
/// the permission changes back.
#[tokio::test]
async fn an_existing_grant_ends_when_the_permission_changes_and_stays_ended() {
    let (ex, mut rx) = fixture().await;
    // Allow in this chat, and run.
    let ex2 = ex.clone();
    let run = dn_core::Id::new();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("conv-1", run), &note(1)).await });
    rx.recv()
        .await
        .unwrap()
        .respond(ApprovalDecision::ApproveForConversation);
    task.await.unwrap().unwrap();
    assert!(
        !asked(&ex, &mut rx, note(2)).await,
        "the grant should apply"
    );
    ex.set_overrides(stricter());
    assert!(
        asked(&ex, &mut rx, note(3)).await,
        "a raised risk keeps the grant"
    );
    ex.set_overrides(HashMap::new());
    assert!(
        asked(&ex, &mut rx, note(4)).await,
        "the old grant came back"
    );
}

/// #904: turning a server's annotation trust on and off changes its tools' risk. A chat grant
/// given before doesn't come back when the risk is the same again.
#[tokio::test]
async fn a_chat_grant_doesnt_come_back_after_annotation_trust_is_changed_and_changed_back() {
    let (ex, mut rx) = executor();
    let untrusted = || {
        let mut cfg = trusted_fixture();
        cfg.trust_annotations = Some(false);
        McpClient::new(cfg, Arc::new(MemorySecretStore::new())).unwrap()
    };
    let echo = |n: u32| {
        call(
            &format!("e{n}"),
            "mcp.fixture.echo",
            serde_json::json!({"text": "x"}),
        )
    };
    // Untrusted, `echo` asks once per chat: allow it for this chat.
    ex.add_server(untrusted()).await.unwrap();
    let ex2 = ex.clone();
    let run = dn_core::Id::new();
    let first = echo(1);
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("conv-1", run), &first).await });
    rx.recv()
        .await
        .unwrap()
        .respond(ApprovalDecision::ApproveForConversation);
    task.await.unwrap().unwrap();
    assert!(!asked(&ex, &mut rx, echo(2)).await, "the grant applies");
    // Trust on: a read-only tool runs on its own. Trust off again: the same risk as before.
    ex.add_server(McpClient::new(trusted_fixture(), Arc::new(MemorySecretStore::new())).unwrap())
        .await
        .unwrap();
    ex.add_server(untrusted()).await.unwrap();
    assert!(
        asked(&ex, &mut rx, echo(3)).await,
        "the old grant came back"
    );
}
