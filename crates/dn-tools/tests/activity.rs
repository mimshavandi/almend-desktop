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

/// The rows once the calls so far have been written (rows are written after a call returns).
fn rows(ex: &dn_tools::Executor, db: &Db) -> Vec<activity::Entry> {
    assert!(ex.flush_activity(std::time::Duration::from_secs(10)));
    activity::list(&db.lock().unwrap(), &Filter::default(), 100).unwrap()
}

/// How many rows the activity table holds (read without the ledger, which these tests break).
fn stored(ex: &dn_tools::Executor, db: &Db) -> i64 {
    assert!(ex.flush_activity(std::time::Duration::from_secs(10)));
    db.lock()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM tool_activity", [], |r| r.get(0))
        .unwrap()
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
    let r = rows(&ex, &db);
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
    let r = rows(&ex, &db);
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
        rows(&ex, &db)[0].who,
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
    let r = rows(&ex, &db);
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
    let keys = Arc::new(MemorySecretStore::new());
    ex.set_activity_key_store(keys.clone());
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
    let r = rows(&ex, &db);
    assert_eq!(r[0].risk, "Sensitive");
    assert_eq!(r[0].arguments, None);
    assert!(r[0].fingerprint.is_some());
    activity::set_keep_full_text(&db.lock().unwrap(), true).unwrap();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(2)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    assert!(
        rows(&ex, &db)[0]
            .arguments
            .as_deref()
            .unwrap()
            .contains("note 2")
    );
}

fn sensitive_note(ex: &dn_tools::Executor) {
    ex.set_overrides(HashMap::from([(
        "mcp.fixture.write_note".to_owned(),
        CapabilityOverride {
            risk: Some(RiskTier::Sensitive),
            ..Default::default()
        },
    )]));
}

#[tokio::test]
async fn the_fingerprint_key_is_in_the_key_store_and_delete_activity_and_delete_all_remove_it() {
    let (ex, mut rx, db) = fixture().await;
    let keys = Arc::new(MemorySecretStore::new());
    ex.set_activity_key_store(keys.clone());
    sensitive_note(&ex);
    let run = dn_core::Id::new();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(1)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    assert_eq!(
        rows(&ex, &db)[0].fingerprint.as_ref().map(String::len),
        Some(16)
    );
    assert!(
        dn_tools::SecretStore::get(&*keys, "activity.fingerprint_key")
            .unwrap()
            .is_some()
    );
    let dump: String = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT group_concat(key || value) FROM tool_activity_settings",
            [],
            |r| r.get::<_, Option<String>>(0),
        )
        .unwrap()
        .unwrap_or_default();
    assert!(
        !dump.contains("fingerprint"),
        "the key is not in the database: {dump}"
    );
    ex.delete_activity().unwrap();
    assert!(rows(&ex, &db).is_empty());
    assert!(
        dn_tools::SecretStore::get(&*keys, "activity.fingerprint_key")
            .unwrap()
            .is_none()
    );
    // Delete all local data: rows, settings and the key.
    activity::set_keep_full_text(&db.lock().unwrap(), true).unwrap();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(2)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    assert!(
        dn_tools::SecretStore::get(&*keys, "activity.fingerprint_key")
            .unwrap()
            .is_some()
    );
    // The write made the key that hashes its arguments in the ledger; Delete activity leaves
    // it (the ledger's hashes must keep matching), delete-all removes it.
    let has_ledger_key = || {
        dn_tools::SecretStore::get(&*keys, "ledger.arguments_key")
            .unwrap()
            .is_some()
    };
    assert!(has_ledger_key());
    ex.delete_activity().unwrap();
    assert!(has_ledger_key());
    ex.forget_all().unwrap();
    assert!(!has_ledger_key());
    assert!(rows(&ex, &db).is_empty());
    assert!(!activity::keep_full_text(&db.lock().unwrap()).unwrap());
    assert!(
        dn_tools::SecretStore::get(&*keys, "activity.fingerprint_key")
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn delete_all_removes_the_ledger_key_even_when_the_ledger_delete_fails() {
    let (ex, mut rx, db) = fixture().await;
    let keys = Arc::new(MemorySecretStore::new());
    ex.set_activity_key_store(keys.clone());
    let ex2 = ex.clone();
    let task = tokio::spawn(async move {
        ex2.execute(&ctx_in("c", dn_core::Id::new()), &note(1))
            .await
    });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    assert!(
        dn_tools::SecretStore::get(&*keys, "ledger.arguments_key")
            .unwrap()
            .is_some()
    );
    db.lock()
        .unwrap()
        .execute("DROP TABLE tool_ledger_runs", [])
        .unwrap();
    assert!(ex.forget_all().is_err());
    assert_eq!(stored(&ex, &db), 0);
    assert!(
        dn_tools::SecretStore::get(&*keys, "ledger.arguments_key")
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_deleted_chat_takes_its_activity_rows() {
    let (ex, _rx, db) = fixture().await;
    let run = dn_core::Id::new();
    for conv in ["conv-1", "conv-2"] {
        ex.execute(
            &ctx_in(conv, run),
            &call("e", "mcp.fixture.echo", serde_json::json!({"text": "hi"})),
        )
        .await
        .unwrap();
    }
    ex.forget_conversation("conv-1").unwrap();
    let r = rows(&ex, &db);
    assert_eq!(r.len(), 1);
    assert_eq!(
        r[0].who,
        Who::Chat {
            id: Some("conv-2".into())
        }
    );
}

#[tokio::test]
async fn a_chat_loses_its_activity_rows_even_when_the_ledger_delete_fails() {
    let (ex, _rx, db) = fixture().await;
    ex.execute(
        &ctx_in("conv-1", dn_core::Id::new()),
        &call("e", "mcp.fixture.echo", serde_json::json!({"text": "hi"})),
    )
    .await
    .unwrap();
    db.lock()
        .unwrap()
        .execute("DROP TABLE tool_ledger_runs", [])
        .unwrap();
    let err = ex.forget_conversation("conv-1").unwrap_err();
    assert!(err.to_string().to_lowercase().contains("ledger"), "{err}");
    assert_eq!(stored(&ex, &db), 0);
}

#[tokio::test]
async fn a_call_to_an_unknown_tool_is_listed_with_no_arguments() {
    let (ex, _rx, db) = fixture().await;
    let r = ex
        .execute(
            &ctx_in("c", dn_core::Id::new()),
            &call("e", "mcp.nope.nothing", serde_json::json!({"secret": "x"})),
        )
        .await;
    assert!(r.is_err());
    let r = rows(&ex, &db);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].outcome, Outcome::Failed);
    assert_eq!(r[0].arguments, None);
    assert_eq!(r[0].risk, "Unknown");
}

#[tokio::test]
async fn a_write_that_fails_is_counted_and_the_call_still_runs() {
    let (ex, _rx, db) = fixture().await;
    db.lock()
        .unwrap()
        .execute("DROP TABLE tool_activity", [])
        .unwrap();
    assert_eq!(ex.activity_unrecorded(), 0);
    ex.execute(
        &ctx_in("c", dn_core::Id::new()),
        &call("e", "mcp.fixture.echo", serde_json::json!({"text": "hi"})),
    )
    .await
    .unwrap();
    assert!(ex.flush_activity(std::time::Duration::from_secs(10)));
    assert_eq!(ex.activity_unrecorded(), 1);
}

#[tokio::test]
async fn a_tool_that_becomes_sensitive_loses_the_arguments_kept_before() {
    let (ex, mut rx, db) = fixture().await;
    let run = dn_core::Id::new();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(1)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    assert!(rows(&ex, &db)[0].arguments.is_some());
    sensitive_note(&ex);
    assert_eq!(rows(&ex, &db)[0].arguments, None);
}

/// Counts reads of the activity key on top of a memory store.
struct CountingKeys {
    inner: MemorySecretStore,
    reads: std::sync::atomic::AtomicUsize,
}

impl dn_tools::SecretStore for CountingKeys {
    fn get(&self, id: &str) -> Result<Option<String>, dn_tools::secrets::SecretError> {
        if id == "activity.fingerprint_key" {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.inner.get(id)
    }
    fn set(&self, id: &str, value: &str) -> Result<(), dn_tools::secrets::SecretError> {
        self.inner.set(id, value)
    }
    fn delete(&self, id: &str) -> Result<(), dn_tools::secrets::SecretError> {
        self.inner.delete(id)
    }
}

#[tokio::test]
async fn the_fingerprint_key_is_read_from_the_key_store_once_for_many_sensitive_calls() {
    let (ex, mut rx, _db) = fixture().await;
    let keys = Arc::new(CountingKeys {
        inner: MemorySecretStore::new(),
        reads: Default::default(),
    });
    ex.set_activity_key_store(keys.clone());
    sensitive_note(&ex);
    let run = dn_core::Id::new();
    for n in 1..=3 {
        let ex2 = ex.clone();
        let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(n)).await });
        rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
        task.await.unwrap().unwrap();
    }
    assert_eq!(keys.reads.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn after_delete_activity_the_next_call_uses_a_new_key_not_the_one_kept_in_memory() {
    let (ex, mut rx, db) = fixture().await;
    let keys = Arc::new(MemorySecretStore::new());
    ex.set_activity_key_store(keys.clone());
    sensitive_note(&ex);
    let run = dn_core::Id::new();
    let ex2 = ex.clone();
    let task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(1)).await });
    rx.recv().await.unwrap().respond(ApprovalDecision::Approve);
    task.await.unwrap().unwrap();
    let old_fp = rows(&ex, &db)[0].fingerprint.clone().unwrap();
    let old_key = dn_tools::SecretStore::get(&*keys, "activity.fingerprint_key")
        .unwrap()
        .unwrap();
    ex.delete_activity().unwrap();
    let ex2 = ex.clone();
    let run = dn_core::Id::new();
    let mut task = tokio::spawn(async move { ex2.execute(&ctx_in("c", run), &note(1)).await });
    tokio::select! {
        r = &mut task => { r.unwrap().unwrap(); }
        a = rx.recv() => {
            a.unwrap().respond(ApprovalDecision::Approve);
            task.await.unwrap().unwrap();
        }
    }
    let new_key = dn_tools::SecretStore::get(&*keys, "activity.fingerprint_key")
        .unwrap()
        .expect("a new key was made");
    assert_ne!(new_key, old_key);
    // Same arguments, new key: the earlier fingerprint can't be matched.
    assert_ne!(rows(&ex, &db)[0].fingerprint.clone().unwrap(), old_fp);
}

fn echo(text: &str) -> dn_core::chat::ToolCall {
    call("e", "mcp.fixture.echo", serde_json::json!({ "text": text }))
}

#[tokio::test]
async fn a_calls_result_is_listed_only_with_full_text_on_and_never_for_an_incognito_chat() {
    let (ex, _rx, db) = fixture().await;
    let run = dn_core::Id::new();
    // Off: nothing kept.
    ex.execute(&ctx_in("c", run), &echo("one")).await.unwrap();
    assert_eq!(rows(&ex, &db)[0].output, None);
    // On: the result is kept.
    activity::set_keep_full_text(&db.lock().unwrap(), true).unwrap();
    ex.execute(&ctx_in("c", run), &echo("two")).await.unwrap();
    assert!(rows(&ex, &db)[0].output.as_deref().unwrap().contains("two"));
    // On, but an incognito chat: the row is listed, its result is not.
    let mut incognito = ctx_in("c", run);
    incognito.incognito = true;
    ex.execute(&incognito, &echo("three")).await.unwrap();
    let r = rows(&ex, &db);
    assert_eq!(r.len(), 3);
    assert_eq!(r[0].output, None);
    // Off again: every kept result goes.
    activity::set_keep_full_text(&db.lock().unwrap(), false).unwrap();
    assert!(rows(&ex, &db).iter().all(|e| e.output.is_none()));
}

#[tokio::test]
async fn a_deleted_chat_and_delete_activity_take_the_kept_results_too() {
    let (ex, _rx, db) = fixture().await;
    activity::set_keep_full_text(&db.lock().unwrap(), true).unwrap();
    let run = dn_core::Id::new();
    for conv in ["conv-1", "conv-2"] {
        ex.execute(&ctx_in(conv, run), &echo(conv)).await.unwrap();
    }
    assert!(rows(&ex, &db).iter().all(|e| e.output.is_some()));
    ex.forget_conversation("conv-1").unwrap();
    let r = rows(&ex, &db);
    assert_eq!(r.len(), 1);
    assert!(r[0].output.as_deref().unwrap().contains("conv-2"));
    activity::delete_everything(&db.lock().unwrap()).unwrap();
    let left: i64 = db
        .lock()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM tool_activity WHERE result_text IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}
