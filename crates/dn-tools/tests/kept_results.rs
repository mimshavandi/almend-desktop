//! #510 step 1: long tool results reach the model cut, with the rest kept and readable
//! through `tool_result_more`, only in the same chat (or, incognito, only in the same run).

use dn_agent::{BoxFuture, CancelToken, ToolContext, ToolExecutor};
use dn_core::Id;
use dn_core::capability::RiskTier;
use dn_core::chat::{ContentPart, ToolCall};
use dn_store::MigrationSet;
use dn_tools::results::{self, MODEL_CAP, MORE_TOOL};
use dn_tools::{ApprovalGate, CallContext, Executor, InProcessTool, McpCallOutput, PluginTool};
use std::sync::{Arc, Mutex};

/// Returns `n` characters, numbered so the parts can be told apart.
struct Long(usize);

impl InProcessTool for Long {
    fn call<'a>(
        &'a self,
        _ctx: &'a CallContext,
        _arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<McpCallOutput, dn_tools::error::ToolError>> {
        let text: String = (0..self.0)
            .map(|i| char::from(b'a' + (i % 26) as u8))
            .collect();
        Box::pin(async move {
            Ok(McpCallOutput {
                content: serde_json::json!([{"type": "text", "text": text}]),
                structured_content: None,
                is_error: false,
                origins: Default::default(),
            })
        })
    }
}

fn executor(n: usize) -> (Arc<Executor>, Arc<Mutex<rusqlite::Connection>>) {
    let conn = dn_store::open_in_memory(&[
        MigrationSet::new("tool_ledger", dn_tools::migrations()),
        MigrationSet::new("tool_result", results::migrations()),
    ])
    .unwrap();
    let db = Arc::new(Mutex::new(conn));
    let (gate, _rx) = ApprovalGate::new(8);
    let ex = Arc::new(Executor::new(Arc::new(gate), db.clone()));
    ex.add_plugin(
        "acme.files",
        vec![PluginTool {
            name: "read".into(),
            title: "Read".into(),
            description: "Reads a file".into(),
            input_schema: serde_json::json!({"type": "object"}),
            output_schema: None,
            risk: RiskTier::Read,
            floor: RiskTier::Read,
            idempotency_key_field: None,
            approval_required: false,
            handler: Arc::new(Long(n)),
        }],
    )
    .unwrap();
    (ex, db)
}

/// A chat that exists (a deleted chat keeps nothing).
fn new_chat(db: &Arc<Mutex<rusqlite::Connection>>) -> Id {
    dn_store::chat::create_conversation(&db.lock().unwrap(), "t")
        .unwrap()
        .id
}

fn ctx(conv: Option<Id>, run: Id, incognito: bool) -> ToolContext {
    ToolContext {
        agent_id: "assistant.default".into(),
        caller: "chat.reply".into(),
        conversation_id: conv,
        run_id: run,
        step: 0,
        cancel: CancelToken::new(),
        allowed_tools: Vec::new(),
        incognito,
        origins: Default::default(),
        tainted: false,
    }
}

fn call(name: &str, args: serde_json::Value) -> ToolCall {
    ToolCall {
        id: "c1".into(),
        name: name.into(),
        arguments: args,
    }
}

fn text(out: &dn_agent::ToolOutput) -> String {
    out.content
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// The ref in a cut result's note.
fn ref_in(t: &str) -> String {
    let i = t.find("ref tr_").expect("a ref") + 4;
    t[i..i + 35].to_owned()
}

fn kept_rows(db: &Arc<Mutex<rusqlite::Connection>>) -> i64 {
    db.lock()
        .unwrap()
        .query_row("SELECT count(*) FROM tool_result_full", [], |r| r.get(0))
        .unwrap()
}

#[tokio::test]
async fn a_long_result_is_cut_and_the_rest_read_on_in_the_same_chat_only() {
    let (ex, db) = executor(40_000);
    let exec: &dyn ToolExecutor = &*ex;
    assert!(exec.tools().iter().any(|t| t.name == MORE_TOOL));
    let conv = new_chat(&db);
    let c = ctx(Some(conv), Id::new(), false);
    let out = exec
        .execute(&call("plugin__acme_files__read", serde_json::json!({})), &c)
        .await
        .unwrap();
    let t = text(&out);
    assert!(t.starts_with("abc"));
    assert!(
        t.contains("24000 more characters: call tool_result_more"),
        "{}",
        &t[MODEL_CAP..]
    );
    assert_eq!(
        t.chars().take_while(|c| c.is_ascii_lowercase()).count(),
        MODEL_CAP
    );
    assert_eq!(kept_rows(&db), 1);
    let r = ref_in(&t);
    // Read on, from the offset the note gave, in a later run of the same chat.
    let later = ctx(Some(conv), Id::new(), false);
    let more = exec
        .execute(
            &call(
                MORE_TOOL,
                serde_json::json!({"ref": r, "offset": MODEL_CAP}),
            ),
            &later,
        )
        .await
        .unwrap();
    assert!(!more.is_error, "{}", text(&more));
    let m = text(&more);
    assert_eq!(
        m.chars().next(),
        Some(char::from(b'a' + (MODEL_CAP % 26) as u8))
    );
    assert!(
        m.contains("8000 more characters"),
        "{}",
        &m[m.len() - 120..]
    );
    // Another chat: not found.
    let other = ctx(Some(Id::new()), Id::new(), false);
    let nope = exec
        .execute(
            &call(MORE_TOOL, serde_json::json!({"ref": r, "offset": 0})),
            &other,
        )
        .await
        .unwrap();
    assert!(
        nope.is_error && text(&nope).contains("isn't available in this chat"),
        "{}",
        text(&nope)
    );
    // Bad arguments: a clear error, not a read.
    let bad = exec
        .execute(
            &call(MORE_TOOL, serde_json::json!({"ref": "../x", "offset": 0})),
            &later,
        )
        .await
        .unwrap();
    assert!(bad.is_error);
}

#[tokio::test]
async fn a_short_result_is_left_alone() {
    let (ex, db) = executor(100);
    let out = ToolExecutor::execute(
        &*ex,
        &call("plugin__acme_files__read", serde_json::json!({})),
        &ctx(Some(Id::new()), Id::new(), false),
    )
    .await
    .unwrap();
    assert_eq!(text(&out).len(), 100);
    assert_eq!(kept_rows(&db), 0);
}

#[tokio::test]
async fn an_incognito_chat_keeps_nothing_beyond_the_run() {
    let (ex, db) = executor(40_000);
    let exec: &dyn ToolExecutor = &*ex;
    let conv = Some(Id::new());
    let run = Id::new();
    let c = ctx(conv, run, true);
    let out = exec
        .execute(&call("plugin__acme_files__read", serde_json::json!({})), &c)
        .await
        .unwrap();
    let r = ref_in(&text(&out));
    assert_eq!(kept_rows(&db), 0, "never stored");
    // Readable in the same run...
    let more = exec
        .execute(
            &call(
                MORE_TOOL,
                serde_json::json!({"ref": r, "offset": MODEL_CAP}),
            ),
            &c,
        )
        .await
        .unwrap();
    assert!(!more.is_error, "{}", text(&more));
    // ...and gone when it ends.
    exec.run_finished(run);
    let gone = exec
        .execute(
            &call(
                MORE_TOOL,
                serde_json::json!({"ref": r, "offset": MODEL_CAP}),
            ),
            &c,
        )
        .await
        .unwrap();
    assert!(gone.is_error);
    // A later run of the chat can't read it either.
    let later = ctx(conv, Id::new(), true);
    let nope = exec
        .execute(
            &call(MORE_TOOL, serde_json::json!({"ref": r, "offset": 0})),
            &later,
        )
        .await
        .unwrap();
    assert!(nope.is_error);
}

#[tokio::test]
async fn reading_on_in_a_removed_result_says_its_no_longer_available() {
    let (ex, db) = executor(40_000);
    let exec: &dyn ToolExecutor = &*ex;
    let c = ctx(Some(new_chat(&db)), Id::new(), false);
    let out = exec
        .execute(&call("plugin__acme_files__read", serde_json::json!({})), &c)
        .await
        .unwrap();
    let r = ref_in(&text(&out));
    // Removed (here as Delete all does; revocation and expiry remove the same row).
    results::delete_all(&db.lock().unwrap()).unwrap();
    let gone = exec
        .execute(
            &call(
                MORE_TOOL,
                serde_json::json!({"ref": r, "offset": MODEL_CAP}),
            ),
            &c,
        )
        .await
        .unwrap();
    assert!(gone.is_error);
    let t = text(&gone);
    assert!(t.contains("no longer kept") && !t.trim().is_empty(), "{t}");
}

/// #526: a tool that answers outside the executor (the app's built-in tools) is cut the same
/// way through `cap_output`; its kept copy carries the origins it gives, and the executor's
/// `tool_result_more` reads it on.
#[tokio::test]
async fn a_result_capped_outside_the_executor_is_kept_with_its_origins_and_read_on() {
    use dn_core::origin::{OriginId, Origins};
    let (ex, db) = executor(10);
    let exec: &dyn ToolExecutor = &*ex;
    let conv = new_chat(&db);
    let mail = OriginId::mcp("gmail").unwrap();
    let tag = Origins::one(
        mail.clone(),
        dn_store::retention::stamp(&db.lock().unwrap(), &mail).unwrap(),
    );
    let long: String = (0..30_000)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let c = ctx(Some(conv), Id::new(), false);
    let search = call("search_chats", serde_json::json!({"query": "x"}));
    let out = dn_tools::agent::cap_output(
        &db,
        &search,
        &c,
        dn_agent::ToolOutput::text(long.clone()),
        &tag,
    );
    let t = text(&out);
    assert!(
        t.contains("14000 more characters: call tool_result_more"),
        "{}",
        &t[MODEL_CAP..]
    );
    let r = ref_in(&t);
    let kept = results::get(&db.lock().unwrap(), &conv.to_string(), &r)
        .unwrap()
        .expect("kept for the chat");
    assert_eq!(
        kept.origins, tag,
        "the kept copy carries the found rows' origins"
    );
    let more = exec
        .execute(
            &call(
                MORE_TOOL,
                serde_json::json!({"ref": r, "offset": MODEL_CAP}),
            ),
            &ctx(Some(conv), Id::new(), false),
        )
        .await
        .unwrap();
    assert!(!more.is_error);
    assert!(text(&more).starts_with(&long[MODEL_CAP..MODEL_CAP + 100]));

    // A short result goes through unchanged and keeps nothing.
    let short =
        dn_tools::agent::cap_output(&db, &search, &c, dn_agent::ToolOutput::text("hi"), &tag);
    assert_eq!(text(&short), "hi");
    assert_eq!(kept_rows(&db), 1);
}

#[tokio::test]
async fn an_incognito_result_capped_outside_the_executor_keeps_nothing_after_the_run() {
    let (ex, db) = executor(10);
    let exec: &dyn ToolExecutor = &*ex;
    let conv = new_chat(&db);
    let run = Id::new();
    let c = ctx(Some(conv), run, true);
    let out = dn_tools::agent::cap_output(
        &db,
        &call("data_profile", serde_json::json!({})),
        &c,
        dn_agent::ToolOutput::text("y".repeat(20_000)),
        &dn_core::origin::Origins::new(),
    );
    let r = ref_in(&text(&out));
    assert_eq!(kept_rows(&db), 0, "nothing written for an incognito chat");
    let read = |c: ToolContext| {
        let r = r.clone();
        async move {
            exec.execute(
                &call(
                    MORE_TOOL,
                    serde_json::json!({"ref": r, "offset": MODEL_CAP}),
                ),
                &c,
            )
            .await
            .unwrap()
        }
    };
    assert!(
        !read(ctx(Some(conv), run, true)).await.is_error,
        "readable in the run"
    );
    exec.run_finished(run);
    assert!(
        read(ctx(Some(conv), run, true)).await.is_error,
        "gone after the run"
    );
}
