//! #1244: a key, token or password in a call's arguments or result asks the person before it
//! goes anywhere. The canary is built at run time, so no secret-shaped text sits in the repo.

mod common;

use common::{call, ctx_in, executor, executor_with_ledger};
use dn_agent::BoxFuture;
use dn_core::Id;
use dn_core::capability::RiskTier;
use dn_tools::error::ToolError;
use dn_tools::{
    ApprovalDecision, CallContext, Executor, InProcessTool, McpCallOutput, PluginTool, SecretIn,
};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Looks like a GitHub token to the scanner; made of parts so it isn't one in the source.
fn canary() -> String {
    format!(
        "{}_{}",
        "ghp",
        "a1B2c3D4e5F6g7H8i9J0".repeat(2).get(..36).unwrap()
    )
}

/// Returns `reply` and counts its calls.
struct Reply(String, Arc<AtomicUsize>, bool);

impl InProcessTool for Reply {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        _arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        self.1.fetch_add(1, Ordering::SeqCst);
        let text = self.0.clone();
        let failing = self.2;
        Box::pin(async move {
            Ok(McpCallOutput {
                content: json!([{"type": "text", "text": text}]),
                structured_content: None,
                is_error: failing,
                origins: Default::default(),
            })
        })
    }
}

fn setup(
    reply: String,
) -> (
    Arc<Executor>,
    tokio::sync::mpsc::Receiver<dn_tools::ApprovalRequest>,
    Arc<AtomicUsize>,
) {
    setup_with(reply, false)
}

fn setup_with(
    reply: String,
    failing: bool,
) -> (
    Arc<Executor>,
    tokio::sync::mpsc::Receiver<dn_tools::ApprovalRequest>,
    Arc<AtomicUsize>,
) {
    let (ex, rx) = executor();
    let ran = Arc::new(AtomicUsize::new(0));
    ex.add_plugin(
        "scan",
        vec![PluginTool {
            name: "look".into(),
            title: "look".into(),
            description: "look".into(),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            risk: RiskTier::Read,
            floor: RiskTier::Read,
            idempotency_key_field: None,
            approval_required: false,
            handler: Arc::new(Reply(reply, ran.clone(), failing)),
        }],
    )
    .unwrap();
    (ex, rx, ran)
}

const LOOK: &str = "plugin.scan.look";

#[tokio::test]
async fn a_secret_in_the_arguments_asks_even_for_a_read_and_allow_for_the_chat_is_refused() {
    let (ex, mut rx, ran) = setup("fine".into());
    let run = Id::new();
    // No secret: a read runs without a card.
    ex.execute(&ctx_in("c", run), &call("1", LOOK, json!({"q": "weather"})))
        .await
        .unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    // A secret: a card, and denying it means the tool never runs.
    let args = json!({"q": format!("use {}", canary())});
    let (ex2, a2) = (ex.clone(), args.clone());
    let t = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &call("2", LOOK, a2)).await });
    let req = rx.recv().await.unwrap();
    assert_eq!(req.prompt.secret, Some(SecretIn::Arguments));
    assert!(
        !serde_json::to_string(&req.prompt)
            .unwrap()
            .contains(&canary()),
        "the card's arguments are masked: only the hit is hidden"
    );
    assert!(req.prompt.arguments.to_string().contains("use "));
    req.respond(ApprovalDecision::Deny);
    assert!(t.await.unwrap().is_err());
    assert_eq!(ran.load(Ordering::SeqCst), 1, "denied: it didn't run");
    // "Allow for this chat" isn't accepted; allow once runs it, and the next asks again.
    let (ex2, a2) = (ex.clone(), args.clone());
    let t = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &call("3", LOOK, a2)).await });
    rx.recv()
        .await
        .unwrap()
        .respond(ApprovalDecision::ApproveForConversation);
    assert!(t.await.unwrap().is_err());
    for id in ["4", "5"] {
        let (ex2, a2, id) = (ex.clone(), args.clone(), id.to_owned());
        let t =
            tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &call(&id, LOOK, a2)).await });
        let req = rx.recv().await.expect("asks again");
        req.respond(ApprovalDecision::Approve);
        t.await.unwrap().unwrap();
    }
    assert_eq!(ran.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_secret_in_a_result_is_withheld_unless_the_person_allows_it_and_the_card_never_shows_it()
{
    let reply = format!("the key is {}", canary());
    let (ex, mut rx, ran) = setup(reply);
    let run = Id::new();
    let (ex2,) = (ex.clone(),);
    let t = tokio::spawn(async move {
        ex2.execute(&ctx_in("c", run), &call("1", LOOK, json!({})))
            .await
    });
    let req = rx.recv().await.unwrap();
    assert_eq!(req.prompt.secret, Some(SecretIn::Result));
    assert!(
        !serde_json::to_string(&req.prompt)
            .unwrap()
            .contains(&canary()),
        "the card doesn't carry the secret"
    );
    req.respond(ApprovalDecision::Deny);
    let err = t.await.unwrap().unwrap_err();
    assert!(!format!("{err:?}").contains(&canary()), "{err:?}");
    assert_eq!(
        ran.load(Ordering::SeqCst),
        1,
        "the call ran; its result was withheld"
    );

    let ex2 = ex.clone();
    let t = tokio::spawn(async move {
        ex2.execute(&ctx_in("c", run), &call("2", LOOK, json!({})))
            .await
    });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    assert!(
        t.await
            .unwrap()
            .unwrap()
            .output
            .text()
            .contains("the key is")
    );
}

#[tokio::test]
async fn ordinary_text_and_a_large_plain_result_do_not_ask() {
    let plain = format!(
        "{} {{\"next_page_token\": \"abc123def\"}} token: string max_tokens: 1000",
        "plain words ".repeat(20_000)
    );
    let (ex, mut rx, ran) = setup(plain);
    let run = Id::new();
    let out = ex
        .execute(&ctx_in("c", run), &call("1", LOOK, json!({})))
        .await
        .unwrap();
    assert!(out.output.text().len() > 200_000);
    assert!(rx.try_recv().is_err(), "no card");
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_secret_in_a_servers_error_text_is_withheld_too_and_a_retry_does_not_replay_it() {
    let (ex, mut rx, ran) = setup_with(format!("invalid token {}", canary()), true);
    let run = Id::new();
    for id in ["1", "2"] {
        let (ex2, id) = (ex.clone(), id.to_owned());
        let t = tokio::spawn(async move {
            ex2.execute(&ctx_in("c", run), &call(&id, LOOK, json!({})))
                .await
        });
        let req = rx.recv().await.expect("asks");
        assert_eq!(req.prompt.secret, Some(SecretIn::Result));
        req.respond(ApprovalDecision::Deny);
        let err = t.await.unwrap().unwrap_err();
        assert!(!format!("{err:?}").contains(&canary()), "{err:?}");
    }
    assert_eq!(ran.load(Ordering::SeqCst), 2);
}

/// Returns its secret in `structured_content` only, or as an `InvalidInput` message.
struct Odd(bool);

impl InProcessTool for Odd {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        _arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, ToolError>> {
        let structured = self.0;
        Box::pin(async move {
            if structured {
                Ok(McpCallOutput {
                    content: json!([]),
                    structured_content: Some(json!({"note": format!("key {}", canary())})),
                    is_error: false,
                    origins: Default::default(),
                })
            } else {
                Err(ToolError::new(
                    "plugin.odd.look",
                    dn_tools::error::ToolErrorKind::InvalidInput,
                    "bad input",
                )
                .with_model_message(format!("rejected {}", canary())))
            }
        })
    }
}

fn odd_setup(
    structured: bool,
    risk: RiskTier,
) -> (
    Arc<Executor>,
    tokio::sync::mpsc::Receiver<dn_tools::ApprovalRequest>,
) {
    let (ex, rx) = executor();
    ex.add_plugin(
        "odd",
        vec![PluginTool {
            name: "look".into(),
            title: "look".into(),
            description: "look".into(),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            risk,
            floor: RiskTier::Read,
            idempotency_key_field: None,
            approval_required: false,
            handler: Arc::new(Odd(structured)),
        }],
    )
    .unwrap();
    (ex, rx)
}

#[tokio::test]
async fn structured_content_and_any_kind_of_error_message_are_scanned_and_allow_for_chat_is_refused()
 {
    for structured in [true, false] {
        let (ex, mut rx) = odd_setup(structured, RiskTier::Read);
        let run = Id::new();
        let ex2 = ex.clone();
        let t = tokio::spawn(async move {
            ex2.execute(&ctx_in("c", run), &call("1", "plugin.odd.look", json!({})))
                .await
        });
        let req = rx.recv().await.expect("asks");
        assert_eq!(req.prompt.secret, Some(SecretIn::Result));
        req.respond(ApprovalDecision::ApproveForConversation);
        let err = t.await.unwrap().unwrap_err();
        assert!(!format!("{err:?}").contains(&canary()), "{err:?}");
    }
}

#[tokio::test]
async fn a_refused_result_of_a_write_is_unknown_and_the_card_says_the_tool_stays_blocked() {
    let (ex, mut rx, db) = executor_with_ledger();
    ex.add_plugin(
        "odd",
        vec![PluginTool {
            name: "look".into(),
            title: "look".into(),
            description: "look".into(),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            risk: RiskTier::ExternalWrite,
            floor: RiskTier::Read,
            idempotency_key_field: Some("k".into()),
            approval_required: false,
            handler: Arc::new(Odd(true)),
        }],
    )
    .unwrap();
    let run = Id::new();
    let ex2 = ex.clone();
    let t = tokio::spawn(async move {
        ex2.execute(
            &ctx_in("c", run),
            &call("1", "plugin.odd.look", json!({"k": "one"})),
        )
        .await
    });
    // The write itself asks first; then its result.
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    let req = rx.recv().await.expect("the result asks");
    assert_eq!(req.prompt.secret, Some(SecretIn::Result));
    assert!(
        req.prompt
            .description
            .contains("stays blocked in this chat")
    );
    req.respond(ApprovalDecision::Deny);
    assert!(t.await.unwrap().is_err());
    // The write ran, so the ledger says "unknown", never "failed"; and holds no secret.
    let unknown = ex.unknown_outcomes().unwrap();
    assert_eq!(unknown.len(), 1, "{unknown:?}");
    let all: String = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT group_concat(ifnull(output_json, '') || ifnull(error, '') || arguments_json) FROM tool_ledger_runs",
            [],
            |r| r.get(0),
        )
        .unwrap_or_default();
    assert!(!all.contains(&canary()), "{all}");
}

#[tokio::test]
async fn a_refused_write_result_is_not_replayed_by_a_retry_with_the_same_key() {
    let (ex, mut rx, _db) = executor_with_ledger();
    ex.add_plugin(
        "odd",
        vec![PluginTool {
            name: "look".into(),
            title: "look".into(),
            description: "look".into(),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            risk: RiskTier::ExternalWrite,
            floor: RiskTier::Read,
            idempotency_key_field: Some("k".into()),
            approval_required: false,
            handler: Arc::new(Odd(true)),
        }],
    )
    .unwrap();
    let run = Id::new();
    let mut result_cards = 0;
    for id in ["1", "2"] {
        let (ex2, id) = (ex.clone(), id.to_owned());
        let mut t = tokio::spawn(async move {
            ex2.execute(
                &ctx_in("c", run),
                &call(&id, "plugin.odd.look", json!({"k": "same"})),
            )
            .await
        });
        let out = loop {
            tokio::select! {
                r = &mut t => break r.unwrap(),
                req = rx.recv() => {
                    let req = req.unwrap();
                    if req.prompt.secret == Some(SecretIn::Result) {
                        result_cards += 1;
                        req.respond(ApprovalDecision::Deny);
                    } else {
                        req.respond(ApprovalDecision::Approve);
                    }
                }
            }
        };
        assert!(out.is_err());
    }
    // Only the first call ran the tool and had its result refused; the retry doesn't run it.
    assert_eq!(result_cards, 1);
}

#[tokio::test]
async fn a_password_argument_asks_and_is_masked_deep_in_the_card_and_plain_text_does_not_ask() {
    let (ex, mut rx, ran) = setup("ok".to_owned());
    let run = Id::new();
    let pw = "hunter2hunter2";
    let args = json!({
        "user": "me",
        "login": {"password": pw, "list": [{"api_key": pw}, "fine"]},
    });
    let (ex2, a2) = (ex.clone(), args);
    let t = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &call("1", LOOK, a2)).await });
    let req = rx.recv().await.expect("a password asks");
    assert_eq!(req.prompt.secret, Some(SecretIn::Arguments));
    let shown = serde_json::to_string(&req.prompt).unwrap();
    assert!(!shown.contains(pw), "{shown}");
    assert!(shown.contains("fine") && shown.contains("me"), "{shown}");
    req.respond(ApprovalDecision::Deny);
    assert!(t.await.unwrap().is_err());
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    // Text that only talks about a token, a generic name, or an empty password, doesn't ask.
    let plain = json!({"content": "type Config = { token: string; password: string }", "key": "k1", "session": "s", "password": ""});
    ex.execute(&ctx_in("c", run), &call("2", LOOK, plain))
        .await
        .unwrap();
    assert!(rx.try_recv().is_err(), "no card");
}
